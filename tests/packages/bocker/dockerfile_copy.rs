//! `COPY` and `ADD`: sources, wildcards, links, `--from=IMAGE`, `--exclude`,
//! `--parents` and `ADD --checksum`. Every expected result here comes from
//! `docker build` 29.10.2 with the same Dockerfile and context.
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    os::unix::fs::{PermissionsExt, symlink},
};

mod build_fixture;
use build_fixture::*;

const LINE: &str = "FROM tools:1\n";

/// A context with files in nested folders, whose content is their path.
fn context(f: &Fixture, dockerfile: &str) -> String {
    let context = f.path("context");
    if !context.exists() {
        for directory in ["a/b/c", "a/d", "e"] {
            fs::create_dir_all(context.join(directory)).unwrap();
        }
        for file in [
            "top.txt",
            "top.md",
            "a/1.txt",
            "a/1.md",
            "a/b/2.txt",
            "a/b/2.md",
            "a/b/c/3.txt",
            "a/d/4.txt",
            "a/d/4.md",
            "e/5.txt",
        ] {
            fs::write(context.join(file), format!("{file}\n")).unwrap();
            fs::set_permissions(context.join(file), fs::Permissions::from_mode(0o644)).unwrap();
        }
        for directory in ["a", "a/b/c", "a/d", "e"] {
            fs::set_permissions(context.join(directory), fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        fs::set_permissions(context.join("a/b"), fs::Permissions::from_mode(0o750)).unwrap();
        symlink("1.txt", context.join("a/link")).unwrap();
        symlink("a/b", context.join("linked")).unwrap();
    }
    fs::write(context.join("Dockerfile"), dockerfile).unwrap();
    context.to_str().unwrap().to_owned()
}

fn build(f: &Fixture, tag: &str, dockerfile: &str) -> String {
    let result = f.run(&["build", "-t", tag, &context(f, dockerfile)], &[]);
    let error = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(result.status.success(), "{dockerfile}: {error}");
    error
}

fn refused(f: &Fixture, line: &str, expected: &str) {
    let error = f.fails(&["build", &context(f, &format!("{LINE}{line}\n"))]);
    assert!(error.contains(expected), "{line}: {error}");
}

/// Builds the lines, each of which copies to a folder `/rN` of its own, and
/// compares what is there. `b:750` names a folder that kept its mode.
fn copies(f: &Fixture, cases: &[(&str, &str)]) {
    let mut dockerfile = LINE.to_owned();
    for (number, (line, _)) in cases.iter().enumerate() {
        dockerfile.push_str(&format!("{}\n", line.replace("/r", &format!("/r{number}"))));
    }
    build(f, "copies:1", &dockerfile);
    let headers = f.headers("copies:1");
    for (number, (line, expected)) in cases.iter().enumerate() {
        let top = format!("r{number}");
        let found: Vec<String> = headers
            .iter()
            .filter_map(|(path, (mode, _, _))| {
                let path = path.trim_end_matches('/');
                let name = path.strip_prefix(&top)?;
                let name = match name.strip_prefix('/') {
                    Some(name) => name,
                    None if name.is_empty() => return None,
                    None => return None,
                };
                Some(match mode {
                    0o644 | 0o755 | 0o777 => name.to_owned(),
                    mode => format!("{name}:{mode:o}"),
                })
            })
            .collect();
        assert_eq!(found.join(" "), *expected, "{line}");
    }
}

#[test]
fn wildcards_choose_sources() {
    let f = Fixture::new();
    copies(
        &f,
        &[
            ("COPY a/?.txt e /r/", "1.txt 5.txt"),
            ("COPY [a]/1.txt top.* /r/", "1.txt top.md top.txt"),
            // The content of folders, and the file behind a link.
            (
                "COPY a/* /r/",
                "1.md 1.txt 2.md 2.txt 4.md 4.txt c c/3.txt link",
            ),
            ("COPY [\"a/b*\", \"/r\"]", "2.md 2.txt c c/3.txt"),
            // Only a path before the first wildcard goes through a link.
            ("COPY **/*.txt /r/", "1.txt 5.txt"),
            ("COPY linked/*.txt /r/", "2.txt"),
            ("ADD a/b/../1.* ./e /r/", "1.md 1.txt 5.txt"),
            ("COPY ../top.txt *.nope /r/", "top.txt"),
        ],
    );
    assert_eq!(text(&f.layer("copies:1"), "r2/link"), "a/1.txt");
    let error = build(&f, "none:1", &format!("{LINE}COPY *.nope /none/\n"));
    assert!(
        error.contains("[Warning] COPY *.nope matches no files"),
        "{error}"
    );
    refused(&f, "COPY nope.txt top.txt /r/", "COPY source nope.txt");
    refused(
        &f,
        "COPY a/*.* /file",
        "COPY with multiple sources requires a directory destination",
    );
    // A new file that a wildcard matches runs the step again.
    let line = format!("{LINE}COPY e/* /r/\n");
    build(&f, "cached:1", &line);
    assert!(build(&f, "cached:1", &line).contains("Using cache"));
    fs::write(f.path("context/e/6.txt"), "x").unwrap();
    build(&f, "cached:1", &line);
    assert!(f.layer("cached:1").contains_key("r/6.txt"));
}

#[test]
fn exclude_leaves_out_files_below_a_source() {
    let f = Fixture::new();
    copies(
        &f,
        &[
            (
                "COPY --exclude=*.md a /r/",
                "1.txt b:750 b/2.md b/2.txt b/c b/c/3.txt d d/4.md d/4.txt link",
            ),
            (
                "COPY --exclude=**/*.md --exclude=b a /r/",
                "1.txt d d/4.txt link",
            ),
            (
                "COPY --exclude=b --exclude=!b/c a /r/",
                "1.md 1.txt b:750 b/c b/c/3.txt d d/4.md d/4.txt link",
            ),
            // Patterns are for what is below a source, not for the source.
            ("COPY --exclude=*.md top* /r/", "top.md top.txt"),
            (
                "COPY --exclude=/b --exclude=d/ a /r/",
                "1.md 1.txt b:750 b/2.md b/2.txt b/c b/c/3.txt link",
            ),
            ("ADD --exclude=[bd] --exclude= a /r/", "1.md 1.txt link"),
            (
                "COPY --exclude=\"b\" --exclude='d' a /r/",
                "1.md 1.txt link",
            ),
            (
                "COPY --parents --exclude=**/2.* --exclude=d a /r/",
                "a a/1.md a/1.txt a/b:750 a/b/c a/b/c/3.txt a/d a/d/4.md a/d/4.txt a/link",
            ),
            // With a pivot point, patterns start there.
            ("COPY --parents --exclude=d/*.md a/./d /r/", "d d/4.txt"),
        ],
    );
    refused(
        &f,
        "COPY --exclude a /r/",
        "missing a value on flag: --exclude",
    );
    refused(
        &f,
        "COPY --exclude=! a /r/",
        "illegal exclusion pattern: \"!\"",
    );
    refused(
        &f,
        "COPY --parents --exclude=**/*.md a/1.md /r/",
        "COPY source a/1.md",
    );
    // Only what is copied counts for the cache.
    let line = format!("{LINE}COPY --exclude=*.md a /r/\n");
    build(&f, "cached:1", &line);
    fs::write(f.path("context/a/1.md"), "changed").unwrap();
    assert!(build(&f, "cached:1", &line).contains("Using cache"));
    let other = format!("{LINE}COPY --exclude=*.txt a /r/\n");
    build(&f, "cached:1", &other);
    assert!(!f.layer("cached:1").contains_key("r/1.txt"));
}

#[test]
fn parents_keeps_the_folders_of_a_source() {
    let f = Fixture::new();
    copies(
        &f,
        &[
            (
                "COPY --parents a/b/2.txt e/5.txt /r/",
                "a a/b:750 a/b/2.txt e e/5.txt",
            ),
            (
                "COPY --parents a/b /r/",
                "a a/b:750 a/b/2.md a/b/2.txt a/b/c a/b/c/3.txt",
            ),
            ("COPY --parents ./a/./b/c /r/", "b:750 b/c b/c/3.txt"),
            (
                "COPY --parents a/**/*.txt /r/",
                "a a/1.txt a/b:750 a/b/2.txt a/b/c a/b/c/3.txt a/d a/d/4.txt",
            ),
            (
                "COPY --parents **/*.txt /r/",
                "a a/1.txt a/b:750 a/b/2.txt a/b/c a/b/c/3.txt a/d a/d/4.txt e e/5.txt top.txt",
            ),
            (
                "COPY --parents **/b /r/",
                "a a/b:750 a/b/2.md a/b/2.txt a/b/c a/b/c/3.txt",
            ),
            ("COPY --parents a/./*/*.txt /r/", "b:750 b/2.txt d d/4.txt"),
            // The destination is a folder, also without a slash.
            ("COPY --parents top.txt /r", "top.txt"),
            ("COPY --parents=false a/1.txt /r/", "1.txt"),
            // A link stays a link.
            ("COPY --parents a/link /r/", "a a/link"),
            (
                "COPY --parents a/b/../1.txt ../top.txt /r/",
                "a a/1.txt top.txt",
            ),
            ("COPY --parents <<EOF a/1.txt /r/\nhi\nEOF", "EOF a a/1.txt"),
        ],
    );
    assert_eq!(f.headers("copies:1")["r9/a/link"].0, 0o777);
    build(
        &f,
        "owned:1",
        &format!("{LINE}COPY --parents --chown=3:4 --chmod=700 a/b/c /r/\n"),
    );
    let headers = f.headers("owned:1");
    for name in ["r", "r/a", "r/a/b", "r/a/b/c", "r/a/b/c/3.txt"] {
        let header = headers.get(name).or(headers.get(&format!("{name}/")));
        assert_eq!(header, Some(&(0o700, 3, 4)), "{name}");
    }
    refused(
        &f,
        "COPY --parents=x top.txt /r/",
        "expecting boolean value for flag --parents, not: x",
    );
    refused(
        &f,
        "ADD --parents top.txt /r/",
        "unsupported ADD option --parents",
    );
}

#[test]
fn from_takes_a_stage_by_name_or_number_and_an_image() {
    let f = Fixture::new();
    build(
        &f,
        "source:1",
        "FROM tools:1 AS build\nCOPY a /usr/lib/a\nCOPY <<'X' /make\nX\nFROM scratch\nCOPY --from=0 /usr/lib/a /usr/lib/a\n",
    );
    // A link to a folder on the way to a file, as `/lib` in many images.
    let links = f.path("links.tar");
    let mut archive = tar::Builder::new(fs::File::create(&links).unwrap());
    for (name, target) in [("lib", "usr/lib"), ("abs", "/usr/lib/a/1.txt")] {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        archive.append_link(&mut header, name, target).unwrap();
    }
    archive.finish().unwrap();
    context(&f, "");
    fs::copy(&links, f.path("context/links.tar")).unwrap();
    build(&f, "source:2", "FROM source:1\nADD links.tar /\n");
    build(
        &f,
        "app:1",
        r#"FROM tools:1 AS One
COPY top.txt /s/1
FROM scratch
COPY --from=0 /s/1 /by/number
COPY --from=one /s/1 /by/name
COPY --from=ONE s/* /by/wildcard
COPY --from=source:2 --exclude=b /lib/a /image/
COPY --from=source:2 /abs /image/abs
COPY --from=source:2 --parents /usr/lib/a/d /image/
COPY --from= top.md /context.md
"#,
    );
    let files = f.layer("app:1");
    for name in ["number", "name", "wildcard"] {
        assert_eq!(text(&files, &format!("by/{name}")), "top.txt");
    }
    assert_eq!(text(&files, "image/1.txt"), "a/1.txt");
    assert!(!files.contains_key("image/b"));
    assert_eq!(text(&files, "image/abs"), "a/1.txt");
    assert_eq!(text(&files, "image/usr/lib/a/d/4.txt"), "a/d/4.txt");
    assert_eq!(text(&files, "context.md"), "top.md");

    // The image is part of the cache key.
    let line = "FROM scratch\nCOPY --from=source:2 /usr/lib/a/1.txt /x\n";
    build(&f, "app:1", line);
    assert!(build(&f, "app:1", line).contains("Using cache"));
    build(
        &f,
        "source:2",
        "FROM scratch\nCOPY top.md /usr/lib/a/1.txt\n",
    );
    build(&f, "app:1", line);
    assert_eq!(text(&f.layer("app:1"), "x"), "top.md");

    refused(&f, "COPY --from=5 /x /y", "invalid stage index 5");
    refused(&f, "COPY --from=0 /x /y", "invalid stage index 0");
    let lines = "COPY --from=later /x /y\nFROM scratch AS later\n";
    let context = context(&f, &format!("FROM tools:1 AS first\n{lines}"));
    let error = f.fails(&["build", "--target", "first", &context]);
    assert!(
        error.contains("build stage later must come before"),
        "{error}"
    );
}

#[test]
fn destinations_follow_links_and_keep_folders() {
    let f = Fixture::new();
    build(
        &f,
        "app:1",
        r#"FROM tools:1
COPY --parents a /base/
COPY a/link /base/
WORKDIR /w
COPY top.txt ../up/./x
COPY top.txt ../../../up2/
COPY a/b /fresh
COPY a/d a/b /merged
COPY --chmod=700 --chown=3:4 top.txt /deep/er/file
COPY --chmod=700 a/d /base/a/d/
COPY --chmod=644 a/d /plain/d
"#,
    );
    let headers = f.headers("app:1");
    let mode = |name: &str| {
        headers
            .get(name)
            .or(headers.get(&format!("{name}/")))
            .copied()
            .unwrap_or_else(|| panic!("{name}: {:?}", headers.keys()))
    };
    assert_eq!(mode("up/x").0, 0o644);
    assert_eq!(mode("up2/top.txt").0, 0o644);
    // The folder's own mode isn't copied with its content.
    assert_eq!(mode("fresh").0, 0o755);
    assert_eq!(mode("merged/c/3.txt").0, 0o644);
    assert_eq!(mode("merged/4.txt").0, 0o644);
    // New folders on the way get the options too, existing ones don't.
    assert_eq!(mode("deep"), (0o700, 3, 4));
    assert_eq!(mode("deep/er"), (0o700, 3, 4));
    // Bocker builds as a regular user, who needs to get into the folders.
    assert_eq!(mode("plain/d").0, 0o755);
    assert_eq!(mode("plain/d/4.txt").0, 0o644);
    assert_eq!(mode("base/a/d").0, 0o755);
    assert_eq!(mode("base/a/d/4.txt").0, 0o700);

    let links = f.path("context/links.tar");
    let mut archive = tar::Builder::new(fs::File::create(&links).unwrap());
    for (name, target) in [
        ("lib", "usr/lib"),
        ("to-file", "/usr/lib/file"),
        ("new", "gone"),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        archive.append_link(&mut header, name, target).unwrap();
    }
    archive.finish().unwrap();
    build(
        &f,
        "app:1",
        "FROM tools:1\nADD links.tar /l/\nCOPY e /l/usr/lib/\nCOPY top.txt /l/lib/\nCOPY a/d /l/lib\nCOPY top.md /l/to-file\nCOPY top.md /l/new\n",
    );
    let files = f.layer("app:1");
    for (name, content) in [
        ("l/usr/lib/top.txt", "top.txt"),
        ("l/usr/lib/4.txt", "a/d/4.txt"),
        ("usr/lib/file", "top.md"),
        ("l/gone", "top.md"),
    ] {
        assert_eq!(text(&files, name), content);
    }
    for (lines, expected) in [
        (
            "COPY top.txt /o/b\nCOPY a /o",
            "cannot copy to non-directory: /o/b",
        ),
        (
            "COPY top.txt /o/1.txt/x\nCOPY a/1.txt /o/",
            "cannot replace directory /o/1.txt with a file",
        ),
        (
            "COPY top.txt /file\nCOPY top.txt /file/",
            "cannot copy to non-directory: /file",
        ),
    ] {
        refused(&f, lines, expected);
    }
}

/// Serves `body` to every request.
fn serve(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file.txt", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    url
}

#[test]
fn add_checks_a_download() {
    let f = Fixture::new();
    let url = serve("hello\n");
    let sum = "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";
    build(
        &f,
        "app:1",
        &format!("{LINE}ARG SUM={sum}\nADD --checksum=sha256:$SUM {url} /x\n"),
    );
    assert_eq!(text(&f.layer("app:1"), "x"), "hello");
    let wrong = "0".repeat(64);
    for (line, expected) in [
        (
            format!("ADD --checksum=sha256:{wrong} {url} /x"),
            format!("digest mismatch sha256:{sum}: sha256:{wrong}"),
        ),
        (
            format!("ADD --checksum=sha256:{wrong} top.txt /x"),
            "checksum requires HTTP(S) or Git sources".into(),
        ),
        (
            format!("ADD --checksum=sha256:{sum} {url} {url} /x/"),
            "checksum can't be specified for multiple sources".into(),
        ),
        (
            format!("ADD --checksum=md5:0 {url} /x"),
            "unsupported digest algorithm".into(),
        ),
        (
            format!("ADD --checksum=sha256:00 {url} /x"),
            "invalid checksum digest".into(),
        ),
        (
            format!("COPY --checksum=sha256:{sum} top.txt /x"),
            "unsupported COPY option --checksum".into(),
        ),
    ] {
        refused(&f, &line, &expected);
    }
}
