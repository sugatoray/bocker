//! Docker Hub for the browser interface: finds repositories and reads their
//! details and tags. The page's Content-Security-Policy keeps the browser on
//! its own address, so the server asks Docker Hub for it. Requests carry no
//! credentials, and only public data comes back.
//!
//! Builds without the engine: on macOS and Windows the client serves the page.

use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, anyhow};
use serde::Deserialize;
use serde_json::{Value, json};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig},
};
use url::Url;

const API: &str = "https://hub.docker.com/";
/// Docker's v1 search, which `bocker search` uses too.
const INDEX: &str = "https://index.docker.io/";
const PAGE_SIZE: u32 = 24;
const MAX_PAGE: u32 = 100;
const MAX_QUERY: usize = 128;
const MAX_RESPONSE: u64 = 4 * 1024 * 1024;

struct Failure {
    status: u16,
    message: String,
}

impl Failure {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

type Reply = Result<Value, Failure>;

/// Answers `GET path?query`: an HTTP status and a JSON body, or `None` when
/// the path isn't one of these. The caller has already checked the request's
/// Host, Origin and session token.
pub fn route(path: &str, query: &str) -> Option<(u16, Value)> {
    Hub::new(API, INDEX).route(path, query)
}

struct Hub {
    api: Url,
    index: Url,
    agent: Agent,
}

#[derive(Deserialize)]
struct SearchPage {
    num_pages: u32,
    results: Vec<Found>,
}

#[derive(Deserialize)]
struct Found {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    star_count: u64,
    #[serde(default)]
    pull_count: u64,
    #[serde(default)]
    is_official: bool,
}

#[derive(Deserialize)]
struct Repository {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    full_description: Option<String>,
    #[serde(default)]
    star_count: u64,
    #[serde(default)]
    pull_count: u64,
    last_updated: Option<String>,
}

#[derive(Deserialize)]
struct TagPage {
    count: u64,
    next: Option<String>,
    results: Vec<Tag>,
}

#[derive(Deserialize)]
struct Tag {
    name: String,
    digest: Option<String>,
    last_updated: Option<String>,
    #[serde(default)]
    images: Vec<Image>,
}

#[derive(Deserialize)]
struct Image {
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    architecture: Option<String>,
    variant: Option<String>,
    digest: Option<String>,
    #[serde(default)]
    size: u64,
}

impl Hub {
    fn new(api: &str, index: &str) -> Self {
        let api = Url::parse(api).expect("a valid Docker Hub address");
        let mut config = Agent::config_builder()
            .http_status_as_error(false)
            // Docker Hub answers these addresses directly.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            );
        if api.host_str() == Some("127.0.0.1") {
            config = config.proxy(None);
        }
        Self {
            index: Url::parse(index).expect("a valid Docker Hub address"),
            api,
            agent: config.build().into(),
        }
    }

    fn route(&self, path: &str, query: &str) -> Option<(u16, Value)> {
        let action = match path {
            "/api/hub/search" => Self::search,
            "/api/hub/repository" => Self::repository,
            "/api/hub/tags" => Self::tags,
            _ => return None,
        };
        let query = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        Some(match action(self, &query) {
            Ok(body) => (200, body),
            Err(failure) => (failure.status, json!({"message": failure.message})),
        })
    }

    fn search(&self, query: &BTreeMap<String, String>) -> Reply {
        let term = text(query, "q")?;
        if term.is_empty() {
            return Err(Failure::new(400, "enter a search term"));
        }
        let mut url = self.index.join("v1/search").expect("a fixed path");
        url.query_pairs_mut()
            .append_pair("q", term)
            .append_pair("n", &PAGE_SIZE.to_string())
            .append_pair("page", &page(query)?.to_string());
        let found: SearchPage = self.get(&url)?;
        let results: Vec<_> = found
            .results
            .into_iter()
            .map(|found| {
                json!({
                    "name": found.name,
                    "description": found.description.unwrap_or_default(),
                    "stars": found.star_count,
                    "pulls": found.pull_count,
                    "official": found.is_official,
                })
            })
            .collect();
        Ok(json!({"pages": found.num_pages.min(MAX_PAGE), "results": results}))
    }

    fn repository(&self, query: &BTreeMap<String, String>) -> Reply {
        let (namespace, name) = repository_name(query)?;
        let found: Repository = self.get(&self.address(&namespace, &name, &[]))?;
        let official = namespace == "library";
        Ok(json!({
            "name": if official { name } else { format!("{namespace}/{name}") },
            "official": official,
            "description": found.description.unwrap_or_default(),
            // Markdown from whoever owns the repository: never HTML to insert.
            "readme": found.full_description.unwrap_or_default(),
            "stars": found.star_count,
            "pulls": found.pull_count,
            "updated": found.last_updated,
        }))
    }

    fn tags(&self, query: &BTreeMap<String, String>) -> Reply {
        let (namespace, name) = repository_name(query)?;
        let mut url = self.address(&namespace, &name, &["tags"]);
        url.query_pairs_mut()
            .append_pair("page_size", &PAGE_SIZE.to_string())
            .append_pair("page", &page(query)?.to_string());
        let filter = text(query, "filter")?;
        if !filter.is_empty() {
            url.query_pairs_mut().append_pair("name", filter);
        }
        let found: TagPage = self.get(&url)?;
        let tags: Vec<_> = found
            .results
            .into_iter()
            .map(|tag| {
                let platforms: Vec<_> = tag.images.into_iter().filter_map(platform).collect();
                json!({
                    "name": tag.name,
                    "digest": tag.digest,
                    "updated": tag.last_updated,
                    "platforms": platforms,
                })
            })
            .collect();
        Ok(json!({"count": found.count, "more": found.next.is_some(), "tags": tags}))
    }

    fn address(&self, namespace: &str, name: &str, rest: &[&str]) -> Url {
        let mut url = self.api.clone();
        url.path_segments_mut()
            .expect("an HTTP address has a path")
            .pop_if_empty()
            .extend(["v2", "repositories", namespace, name])
            .extend(rest)
            .push("");
        url
    }

    fn get<T: serde::de::DeserializeOwned>(&self, url: &Url) -> Result<T, Failure> {
        let unreachable =
            |error: anyhow::Error| Failure::new(502, format!("can't reach Docker Hub: {error:#}"));
        let mut response = self
            .agent
            .get(url.as_str())
            .header("Accept", "application/json")
            .call()
            .map_err(|error| unreachable(anyhow!(error)))?;
        match response.status().as_u16() {
            200 => {}
            404 => {
                return Err(Failure::new(
                    404,
                    "Docker Hub has no public repository with this name",
                ));
            }
            429 => {
                return Err(Failure::new(
                    429,
                    "Docker Hub received too many requests from your network; try again later",
                ));
            }
            status => {
                return Err(Failure::new(
                    502,
                    format!("Docker Hub returned HTTP {status}"),
                ));
            }
        }
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE)
            .read_to_vec()
            .map_err(|error| unreachable(anyhow!(error)))?;
        serde_json::from_slice(&body)
            .context("unexpected answer")
            .map_err(|error| Failure::new(502, format!("can't read Docker Hub: {error:#}")))
    }
}

/// A platform of a tag. Attestations have the platform `unknown/unknown`.
fn platform(image: Image) -> Option<Value> {
    let known = |value: Option<String>| value.filter(|value| !value.is_empty());
    let (os, architecture) = (known(image.os)?, known(image.architecture)?);
    if os == "unknown" || architecture == "unknown" {
        return None;
    }
    let mut platform = format!("{os}/{architecture}");
    if let Some(variant) = known(image.variant) {
        platform = format!("{platform}/{variant}");
    }
    Some(json!({"platform": platform, "digest": image.digest, "size": image.size}))
}

fn text<'a>(query: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, Failure> {
    let value = query.get(key).map(|value| value.trim()).unwrap_or_default();
    if value.len() > MAX_QUERY {
        return Err(Failure::new(400, format!("{key} is too long")));
    }
    Ok(value)
}

fn page(query: &BTreeMap<String, String>) -> Result<u32, Failure> {
    query.get("page").map_or(Ok(1), |value| {
        value
            .parse()
            .ok()
            .filter(|page| (1..=MAX_PAGE).contains(page))
            .ok_or_else(|| Failure::new(400, format!("page must be from 1 to {MAX_PAGE}")))
    })
}

/// `name` or `namespace/name`, as Docker Hub writes them. Nothing else may
/// reach the address of the request.
fn repository_name(query: &BTreeMap<String, String>) -> Result<(String, String), Failure> {
    let name = text(query, "name")?;
    let (namespace, name) = name.split_once('/').unwrap_or(("library", name));
    let valid = |part: &str| {
        part.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
    };
    if !valid(namespace) || !valid(name) {
        return Err(Failure::new(400, "invalid Docker Hub repository name"));
    }
    Ok((namespace.to_owned(), name.to_owned()))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread::{self, JoinHandle},
    };

    use super::*;

    /// Asks a stand-in Docker Hub that gives one answer. Returns the reply and
    /// the head of the request that the stand-in received.
    fn ask(path: &str, query: &str, status: &str, body: &str) -> (u16, Value, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let answer = format!(
            "HTTP/1.1 {status}\r\nLocation: /elsewhere\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let server: JoinHandle<String> = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let head = BufReader::new(&stream)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            stream.write_all(answer.as_bytes()).unwrap();
            head
        });
        let (status, body) = Hub::new(&base, &base).route(path, query).unwrap();
        (status, body, server.join().unwrap())
    }

    /// The status of a request that must not reach Docker Hub: port 9 of
    /// loopback refuses, which would give 502.
    fn refused(path: &str, query: &str) -> u16 {
        let base = "http://127.0.0.1:9/";
        Hub::new(base, base).route(path, query).unwrap().0
    }

    #[test]
    fn search_returns_what_a_result_card_shows() {
        let (status, body, head) = ask(
            "/api/hub/search",
            "q=my+db%26n%3D9&page=2",
            "200 OK",
            r#"{"num_pages":3,"results":[{"name":"postgres","description":null,"star_count":7,"pull_count":9,"is_official":true,"is_automated":false}]}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(
            body,
            json!({"pages": 3, "results": [
                {"name": "postgres", "description": "", "stars": 7, "pulls": 9, "official": true}
            ]})
        );
        assert!(
            head.starts_with("GET /v1/search?q=my+db%26n%3D9&n=24&page=2 "),
            "{head}"
        );
        assert!(!head.to_lowercase().contains("authorization"), "{head}");
    }

    #[test]
    fn official_repositories_live_under_library() {
        let answer = r##"{"description":"d","full_description":"# r","star_count":1,"pull_count":2,"last_updated":"2026-12-26T19:07:34Z"}"##;
        let (status, body, head) = ask("/api/hub/repository", "name=postgres", "200 OK", answer);
        assert_eq!(status, 200);
        assert!(
            head.starts_with("GET /v2/repositories/library/postgres/ "),
            "{head}"
        );
        assert_eq!(body["official"], true);
        assert_eq!(body["name"], "postgres");
        assert_eq!(body["readme"], "# r");
        let (_, body, head) = ask("/api/hub/repository", "name=cimg/go", "200 OK", answer);
        assert!(head.starts_with("GET /v2/repositories/cimg/go/ "), "{head}");
        assert_eq!(
            (&body["name"], &body["official"]),
            (&json!("cimg/go"), &json!(false))
        );
    }

    #[test]
    fn tags_list_platforms_without_attestations() {
        let (status, body, head) = ask(
            "/api/hub/tags",
            "name=redis&filter=8",
            "200 OK",
            r#"{"count":30,"next":"https://x/","results":[{"name":"8","digest":"sha256:a","last_updated":"t","images":[
                {"os":"linux","architecture":"arm64","variant":"v8","digest":"sha256:b","size":5},
                {"os":"linux","architecture":"amd64","variant":null,"digest":"sha256:c","size":6},
                {"os":"unknown","architecture":"unknown","variant":null,"digest":"sha256:d","size":1}]}]}"#,
        );
        assert_eq!(status, 200);
        assert!(
            head.starts_with(
                "GET /v2/repositories/library/redis/tags/?page_size=24&page=1&name=8 "
            ),
            "{head}"
        );
        assert_eq!(body["more"], true);
        assert_eq!(
            body["tags"][0]["platforms"],
            json!([
                {"platform": "linux/arm64/v8", "digest": "sha256:b", "size": 5},
                {"platform": "linux/amd64", "digest": "sha256:c", "size": 6},
            ])
        );
    }

    #[test]
    fn docker_hub_errors_keep_their_meaning() {
        for (answer, expected) in [
            ("404 Not Found", 404),
            ("429 Too Many Requests", 429),
            ("503 Service Unavailable", 502),
            // Redirects aren't followed.
            ("302 Found", 502),
        ] {
            let (status, body, _) = ask("/api/hub/repository", "name=redis", answer, "{}");
            assert_eq!(status, expected, "{answer}");
            assert!(body["message"].is_string());
        }
        let (status, _, _) = ask("/api/hub/tags", "name=redis", "200 OK", "<html>");
        assert_eq!(status, 502);
        assert_eq!(refused("/api/hub/repository", "name=redis"), 502);
    }

    #[test]
    fn bad_input_never_reaches_docker_hub() {
        for name in [
            "", "..", "../x", "a/../b", "a/b/c", "a/", "/a", "A", "a%3Fb", "a%23", "a%2F..",
            "a%5Cb",
        ] {
            assert_eq!(
                refused("/api/hub/repository", &format!("name={name}")),
                400,
                "{name:?}"
            );
            assert_eq!(
                refused("/api/hub/tags", &format!("name={name}")),
                400,
                "{name:?}"
            );
        }
        for query in ["", "q=", "q=+", "q=a&page=0", "q=a&page=101", "q=a&page=x"] {
            assert_eq!(refused("/api/hub/search", query), 400, "{query:?}");
        }
        assert_eq!(
            refused("/api/hub/search", &format!("q={}", "a".repeat(129))),
            400
        );
    }

    #[test]
    fn answers_are_limited() {
        let (_, body, _) = ask(
            "/api/hub/search",
            "q=a",
            "200 OK",
            r#"{"num_pages":5000,"results":[]}"#,
        );
        assert_eq!(body["pages"], MAX_PAGE);
        // JSON may end in spaces, so only the limit refuses this one.
        let long = format!(
            "{{\"count\":0,\"results\":[]}}{}",
            " ".repeat(MAX_RESPONSE as usize)
        );
        let (status, _, _) = ask("/api/hub/tags", "name=redis", "200 OK", &long);
        assert_eq!(status, 502);
        let filter = "a".repeat(MAX_QUERY + 1);
        let query = format!("name=redis&filter={filter}");
        assert_eq!(refused("/api/hub/tags", &query), 400);
    }

    #[test]
    fn tags_may_lack_details() {
        let (status, body, _) = ask(
            "/api/hub/tags",
            "name=redis",
            "200 OK",
            r#"{"count":1,"next":null,"results":[{"name":"old","images":[
                {"os":"","architecture":"amd64"},{"os":"windows","architecture":"amd64"}]}]}"#,
        );
        assert_eq!(status, 200);
        assert_eq!(body["more"], false);
        assert_eq!(
            body["tags"][0]["platforms"],
            json!([{"platform": "windows/amd64", "digest": null, "size": 0}])
        );
    }

    #[test]
    fn other_paths_belong_to_someone_else() {
        for path in ["/", "/api/hub", "/api/hub/", "/api/hub/search/x"] {
            assert!(route(path, "").is_none(), "{path}");
        }
    }

    #[test]
    #[ignore = "asks the real Docker Hub"]
    fn the_real_docker_hub_answers() {
        for (path, query, list) in [
            ("/api/hub/search", "q=postgres", "results"),
            ("/api/hub/tags", "name=postgres&filter=alpine", "tags"),
        ] {
            let (status, body) = route(path, query).unwrap();
            assert_eq!(status, 200, "{body}");
            assert!(!body[list].as_array().unwrap().is_empty());
        }
        let (status, body) = route("/api/hub/repository", "name=postgres").unwrap();
        assert_eq!(status, 200, "{body}");
        assert!(body["readme"].as_str().unwrap().len() > 100);
    }
}
