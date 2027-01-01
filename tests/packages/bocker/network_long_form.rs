//! `run --network name=NETWORK,alias=NAME,...`. The expected settings and
//! statuses are those of Docker 29.10.2.

mod stand_in;

use serde_json::{Value, json};
use stand_in::Engine;

fn engine() -> Engine {
    let engine = Engine::new();
    engine.ok(&["network", "create", "--subnet", "10.77.0.0/24", "net"]);
    engine
}

fn endpoint(engine: &Engine, options: &[&str]) -> Value {
    let id = engine.ok(&[&["create"], options, &["fixture"]].concat());
    let document: Value = serde_json::from_str(&engine.ok(&["inspect", id.trim()])).unwrap();
    assert_eq!(document[0]["HostConfig"]["NetworkMode"], "net");
    document[0]["NetworkSettings"]["Networks"]["net"].clone()
}

#[test]
fn a_network_can_have_its_settings_with_it() {
    let engine = engine();
    let long =
        "name=net,alias=one,Alias=TWO,ip=10.77.0.9,mac-address=02:42:ac:11:00:0b,gw-priority=3";
    let found = endpoint(&engine, &["--network", long]);
    assert_eq!(found["Aliases"], json!(["one", "two"]));
    assert_eq!(found["IPAddress"], "10.77.0.9");
    assert_eq!(found["MacAddress"], "02:42:ac:11:00:0b");
    assert_eq!(found["GwPriority"], 3);
    // Other settings can still come from their own options.
    let found = endpoint(
        &engine,
        &["--network=alias=x,name=net", "--ip", "10.77.0.10"],
    );
    assert_eq!(found["Aliases"], json!(["x"]));
    assert_eq!(found["IPAddress"], "10.77.0.10");
    engine.ok(&["create", "--network", "name=host", "fixture"]);
}

#[test]
fn wrong_settings_are_refused_with_the_reason() {
    let engine = engine();
    for (network, more, reason) in [
        ("ip=10.77.0.9", "", "no name="),
        ("name=,alias=x", "", "no name="),
        ("name=net,bad=1", "", "invalid field key \"bad\""),
        ("name=net,bad", "", "invalid field \"bad\""),
        ("name=net,ip=x", "", "invalid IP address"),
        ("name=net,mac-address=bad", "", "not a MAC address"),
        ("name=net,gw-priority=x", "", "invalid gw-priority"),
        ("name=net,ip6=::1", "", "not supported"),
        ("name=none,alias=x", "", "user-defined networks"),
        (
            "name=net,alias=x",
            "--network-alias=y",
            "both --network-alias",
        ),
        ("name=net,ip=10.77.0.9", "--ip=10.77.0.8", "both --ip"),
        (
            "name=net,mac-address=02:42:ac:11:00:0b",
            "--mac-address=02:42:ac:11:00:0b",
            "both --mac-address",
        ),
    ] {
        let more: &[&str] = if more.is_empty() { &[] } else { &[more] };
        let (status, error) =
            engine.error(&[&["run", "--network", network], more, &["fixture"]].concat());
        assert_eq!(status, 125, "{network}");
        assert!(error.contains(reason), "{network}: {error}");
    }
    assert_eq!(engine.ok(&["ps", "-aq"]), "");
}
