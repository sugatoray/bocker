//! `POST /containers/create` with several networks, as `docker compose up`
//! and `docker run` with more than one `--network` send it.

use serde_json::{Value, json};

mod stand_in;
use stand_in::Engine;
#[path = "stand_in/api.rs"]
mod api;
use api::Api;

fn engine() -> Engine {
    let engine = Engine::new();
    for (name, subnet) in [("back", "10.89.1.0/24"), ("front", "10.89.2.0/24")] {
        engine.ok(&["network", "create", "--subnet", subnet, name]);
    }
    engine
}

fn create(api: &Api, name: &str, mode: &str, endpoints: Value) -> (u16, Value) {
    let body = json!({
        "Image": "fixture",
        "HostConfig": {"NetworkMode": mode},
        "NetworkingConfig": {"EndpointsConfig": endpoints},
    });
    let path = format!("/v1.47/containers/create?name={name}");
    let mut answer = api.send("POST", &path, &body.to_string());
    (answer.status, answer.next().unwrap())
}

/// Creates a container, and returns its networks.
fn created(api: &Api, name: &str, mode: &str, endpoints: Value) -> Value {
    let (status, answer) = create(api, name, mode, endpoints);
    assert_eq!(status, 201, "{answer}");
    api.get(&format!("/containers/{name}/json"))["NetworkSettings"]["Networks"].clone()
}

fn names(networks: &Value) -> Vec<&str> {
    let networks = networks.as_object().unwrap();
    networks.keys().map(String::as_str).collect()
}

#[test]
fn a_container_joins_every_network_of_the_request() {
    let engine = engine();
    let api = Api::new(&engine);
    let networks = created(
        &api,
        "web",
        "front",
        json!({
            "back": {
                "Aliases": ["web", "api"],
                "GwPriority": 7,
                "IPAMConfig": {"IPv4Address": "10.89.1.77"},
                "MacAddress": "02:42:ac:11:00:02",
            },
            "front": {"Aliases": ["web"], "IPAMConfig": {}},
        }),
    );
    assert_eq!(names(&networks), ["back", "front"]);
    let back = &networks["back"];
    assert_eq!(back["Aliases"], json!(["web", "api"]));
    assert_eq!(back["GwPriority"], 7);
    assert_eq!(back["IPAddress"], "10.89.1.77");
    assert_eq!(back["MacAddress"], "02:42:ac:11:00:02");
    assert_eq!(networks["front"]["Aliases"], json!(["web"]));
    assert_eq!(networks["front"]["GwPriority"], 0);
    let shown = api.get("/containers/web/json");
    assert_eq!(shown["HostConfig"]["NetworkMode"], "front");
    for network in ["back", "front"] {
        let members = &api.get(&format!("/networks/{network}"))["Containers"];
        assert_eq!(members.as_object().unwrap().len(), 1, "{network}");
    }
}

#[test]
fn a_network_can_have_its_id_as_its_name() {
    let engine = engine();
    let api = Api::new(&engine);
    let id = |name: &str| {
        let network = api.get(&format!("/networks/{name}"));
        network["Id"].as_str().unwrap().to_owned()
    };
    let (back, front) = (id("back"), id("front"));
    let networks = created(
        &api,
        "web",
        "front",
        json!({&front: {"Aliases": ["first"]}, &back: {"Aliases": ["second"]}}),
    );
    assert_eq!(names(&networks), ["back", "front"]);
    assert_eq!(networks["front"]["Aliases"], json!(["first"]));
    assert_eq!(networks["back"]["Aliases"], json!(["second"]));
    let networks = created(&api, "other", &front, json!({"front": {"GwPriority": 2}}));
    assert_eq!(names(&networks), ["front"]);
    assert_eq!(networks["front"]["GwPriority"], 2);
}

#[test]
fn networks_without_a_mode_are_joined() {
    let engine = engine();
    let api = Api::new(&engine);
    for (name, mode) in [("one", "default"), ("two", ""), ("three", "none")] {
        let networks = created(&api, name, mode, json!({"back": {}, "front": null}));
        assert_eq!(names(&networks), ["back", "front"], "{mode:?}");
    }
    // What the client sends for them without a network of the user's.
    for (name, mode) in [("four", "default"), ("five", "none"), ("six", "host")] {
        let networks = created(&api, name, mode, json!({mode: {"Aliases": null}}));
        assert!(names(&networks).is_empty(), "{mode:?}: {networks}");
    }
}

#[test]
fn a_wrong_network_leaves_no_container() {
    let engine = engine();
    let api = Api::new(&engine);
    let back = api.get("/networks/back")["Id"].clone();
    for (mode, endpoints, expected) in [
        ("front", json!({"front": {}, "nope": {}}), "nope"),
        ("host", json!({"front": {}}), "host"),
        ("front", json!({"front": {}, "none": {}}), "none"),
        (
            "front",
            json!({"back": {}, back.as_str().unwrap(): {}}),
            "back",
        ),
        (
            "front",
            json!({"back": {"IPAMConfig": {"IPv4Address": "10.1.1.1"}}}),
            "10.1.1.1",
        ),
        ("front", json!({"back": {"MacAddress": "bad"}}), "bad"),
    ] {
        let (status, answer) = create(&api, "web", mode, endpoints.clone());
        assert_eq!(status, 400, "{endpoints}: {answer}");
        let message = answer["message"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
        assert_eq!(api.open("/containers/web/json").status, 404, "{endpoints}");
    }
}

#[test]
fn the_docker_client_gives_several_networks() {
    let engine = engine();
    let api = Api::new(&engine);
    let Some(mut docker) = api.docker(&[
        "create",
        "--name=web",
        "--network=name=front,alias=a",
        "--network=name=back,alias=b,gw-priority=3",
        "fixture",
    ]) else {
        eprintln!("skipped: no docker CLI");
        return;
    };
    let output = docker.output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let shown = api.get("/containers/web/json");
    let networks = &shown["NetworkSettings"]["Networks"];
    assert_eq!(names(networks), ["back", "front"]);
    assert_eq!(networks["front"]["Aliases"], json!(["a"]));
    assert_eq!(networks["back"]["Aliases"], json!(["b"]));
}
