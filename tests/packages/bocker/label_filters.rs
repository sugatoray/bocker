//! Several `label` filters: as in Docker, an object must match all of them.
//! `docker compose exec SERVICE` finds its container with the labels of the
//! project and of the service.

use std::collections::BTreeSet;

use serde_json::Value;

mod stand_in;
use stand_in::Engine;
#[path = "stand_in/api.rs"]
mod api;
use api::Api;

const BOTH: [&str; 2] = ["label=project=shop", "label=service=web"];

/// A container, a network and a volume for each of two services.
fn engine() -> Engine {
    let engine = Engine::new();
    for service in ["web", "db"] {
        let label = format!("service={service}");
        let labels = ["--label", "project=shop", "--label", &label];
        let create = ["create", "--name", service];
        engine.ok(&[&create[..], &labels, &["fixture"]].concat());
        for kind in ["network", "volume"] {
            engine.ok(&[&[kind, "create"], &labels[..], &[service]].concat());
        }
    }
    engine
}

#[test]
fn the_commands_need_every_label() {
    let engine = engine();
    for command in [
        &["ps", "-a", "--format", "{{.Names}}"][..],
        &["network", "ls", "--format", "{{.Name}}"],
        &["volume", "ls", "--format", "{{.Name}}"],
    ] {
        let list = |filters: &[&str]| {
            let filters = filters.iter().flat_map(|filter| ["--filter", *filter]);
            let shown = engine.ok(&[command, &filters.collect::<Vec<_>>()].concat());
            shown.lines().map(str::to_owned).collect::<BTreeSet<_>>()
        };
        assert_eq!(list(&BOTH), BTreeSet::from(["web".into()]), "{command:?}");
        // One label is enough if there is one filter.
        assert_eq!(list(&BOTH[..1]).len(), 2, "{command:?}");
        assert!(list(&["label=project=shop", "label=other"]).is_empty());
    }
}

#[test]
fn events_need_every_label() {
    let engine = engine();
    let mut args = vec!["events", "--since", "1h", "--until", "0s"];
    args.extend(["--format", "{{.Actor.Attributes.name}}"]);
    args.extend(["--filter", "type=container"]);
    args.extend(BOTH.iter().flat_map(|filter| ["--filter", *filter]));
    assert_eq!(engine.ok(&args), "web\n");
}

#[test]
fn the_engine_api_needs_every_label() {
    let engine = engine();
    let api = Api::new(&engine);
    let filters = "filters=%7B%22label%22%3A%5B%22project%3Dshop%22%2C%22service%3Dweb%22%5D%7D";
    let names = |path: &str| -> Value { api.get(&format!("{path}{filters}")) };
    let containers = names("/containers/json?all=1&");
    assert_eq!(containers.as_array().unwrap().len(), 1, "{containers}");
    assert_eq!(containers[0]["Names"][0], "/web");
    let networks = names("/networks?");
    assert_eq!(networks.as_array().unwrap().len(), 1, "{networks}");
    assert_eq!(networks[0]["Name"], "web");
    let volumes = &names("/volumes?")["Volumes"];
    assert_eq!(volumes.as_array().unwrap().len(), 1, "{volumes}");
    assert_eq!(volumes[0]["Name"], "web");
}
