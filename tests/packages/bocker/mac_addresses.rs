//! `--mac-address` of `run` and `create`. `container_networks.rs` has
//! containers with real interfaces, and tests the address there.

mod stand_in;

use serde_json::Value;
use stand_in::Engine;

fn inspect(engine: &Engine, name: &str) -> Value {
    serde_json::from_str::<Value>(&engine.ok(&["inspect", name])).unwrap()[0].take()
}

fn mac(engine: &Engine, name: &str, network: &str) -> String {
    let networks = inspect(engine, name)["NetworkSettings"]["Networks"].take();
    networks[network]["MacAddress"].as_str().unwrap().to_owned()
}

#[test]
fn a_container_has_the_mac_address_that_was_asked_for() {
    let engine = Engine::new();
    engine.ok(&["network", "create", "net"]);
    let options = ["create", "--network", "net", "--mac-address"];
    for (name, given) in [("one", "02:42:ac:11:00:0a"), ("two", "02-42-AC-11-00-0A")] {
        engine.ok(&[&options[..], &[given, "--name", name, "fixture"]].concat());
        assert_eq!(mac(&engine, name, "net"), "02:42:ac:11:00:0a");
    }
    let network = inspect(&engine, "net");
    for member in network["Containers"].as_object().unwrap().values() {
        assert_eq!(member["MacAddress"], "02:42:ac:11:00:0a");
    }
}

#[test]
fn others_get_one_of_their_own_on_each_network() {
    let engine = Engine::new();
    engine.ok(&["network", "create", "net"]);
    engine.ok(&["network", "create", "other"]);
    engine.ok(&["create", "--network", "net", "--name", "one", "fixture"]);
    engine.ok(&["create", "--network", "net", "--name", "two", "fixture"]);
    engine.ok(&["network", "connect", "other", "one"]);
    let all = [("one", "net"), ("one", "other"), ("two", "net")];
    let mut all = all.map(|(name, network)| mac(&engine, name, network));
    all.sort();
    assert!(all[0] != all[1] && all[1] != all[2], "{all:?}");
    for text in all {
        let first = u8::from_str_radix(&text[..2], 16).unwrap();
        assert_eq!((text.len(), first & 3), (17, 2), "{text}");
    }
}

#[test]
fn an_address_that_no_interface_can_have_is_refused() {
    let engine = Engine::new();
    engine.ok(&["network", "create", "net"]);
    for wrong in [
        "bad",
        "02:42:ac:11:00",
        "02:42:ac:11:00:09:01:02",
        "03:42:ac:11:00:09",
        "00:00:00:00:00:00",
    ] {
        let (status, error) =
            engine.error(&["run", "--network", "net", "--mac-address", wrong, "fixture"]);
        assert_eq!(status, 125, "{wrong}");
        assert!(error.contains("MAC address"), "{error}");
    }
    // Docker accepts it where there is no interface for it.
    engine.ok(&["create", "--mac-address", "02:42:ac:11:00:0a", "fixture"]);
}
