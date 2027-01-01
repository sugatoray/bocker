//! `network create --ip-range`, `--aux-address` and `--ipam-opt`, and
//! `network connect --gw-priority`. The expected addresses, documents and
//! statuses are those of Docker 29.10.2 for the same command lines.

mod stand_in;

use serde_json::{Value, json};
use stand_in::Engine;

fn inspect(engine: &Engine, name: &str) -> Value {
    let documents = engine.ok(&["inspect", name]);
    serde_json::from_str::<Value>(&documents).unwrap()[0].take()
}

/// Runs `network create`, and returns the `IPAM` part of the new network.
fn create(engine: &Engine, line: &str) -> Value {
    let mut args = vec!["network", "create"];
    args.extend(line.split_whitespace());
    engine.ok(&args);
    inspect(engine, args.last().unwrap())["IPAM"].take()
}

/// The address of a new container on `network`.
fn join(engine: &Engine, network: &str, name: &str) -> String {
    engine.ok(&["create", "--name", name, "--network", network, "fixture"]);
    let endpoint = inspect(engine, name)["NetworkSettings"]["Networks"][network].take();
    endpoint["IPAddress"].as_str().unwrap().to_owned()
}

#[test]
fn containers_get_their_addresses_from_the_ip_range() {
    let engine = Engine::new();
    let ipam = create(
        &engine,
        "--subnet 10.50.0.0/16 --ip-range 10.50.5.7/24 ranged",
    );
    // The gateway is the first address of the range, and the range is
    // written without its host part.
    assert_eq!(
        ipam,
        json!({"Driver": "default", "Options": {}, "Config": [{
            "Subnet": "10.50.0.0/16", "IPRange": "10.50.5.0/24", "Gateway": "10.50.5.0"}]})
    );
    assert_eq!(join(&engine, "ranged", "one"), "10.50.5.1");
    assert_eq!(join(&engine, "ranged", "two"), "10.50.5.2");

    // --ip can choose an address outside the range.
    engine.ok(&[
        "create",
        "--name",
        "chosen",
        "--network",
        "ranged",
        "--ip",
        "10.50.9.9",
        "fixture",
    ]);
}

#[test]
fn a_gateway_of_your_own_leaves_the_rest_of_the_range() {
    let engine = Engine::new();
    let ipam = create(
        &engine,
        "--subnet 10.50.0.0/16 --ip-range 10.50.5.0/24 --gateway 10.50.5.1 inside",
    );
    assert_eq!(ipam["Config"][0]["Gateway"], "10.50.5.1");
    assert_eq!(join(&engine, "inside", "a1"), "10.50.5.0");
    assert_eq!(join(&engine, "inside", "a2"), "10.50.5.2");
}

#[test]
fn a_range_at_an_end_of_the_subnet_leaves_out_the_reserved_address() {
    let engine = Engine::new();
    // The first address is the subnet's own, and the last is its broadcast
    // address.
    let low = create(&engine, "--subnet 10.50.0.0/24 --ip-range 10.50.0.0/30 low");
    assert_eq!(low["Config"][0]["Gateway"], "10.50.0.1");
    let high = create(
        &engine,
        "--subnet 10.51.0.0/24 --ip-range 10.51.0.254/31 high",
    );
    assert_eq!(high["Config"][0]["Gateway"], "10.51.0.254");
    let (code, error) = engine.error(&["create", "--network", "high", "fixture"]);
    assert_ne!(code, 0);
    assert!(error.contains("no free IP address"), "{error}");
}

#[test]
fn auxiliary_addresses_are_not_given_to_containers() {
    let engine = Engine::new();
    let ipam = create(
        &engine,
        "--subnet 10.50.0.0/16 --ip-range 10.50.0.0/29 --aux-address router=10.50.0.2 \
         --aux-address nas=10.50.9.9 aux",
    );
    assert_eq!(
        ipam["Config"][0],
        json!({"Subnet": "10.50.0.0/16", "IPRange": "10.50.0.0/29", "Gateway": "10.50.0.1",
            "AuxiliaryAddresses": {"router": "10.50.0.2", "nas": "10.50.9.9"}})
    );
    assert_eq!(join(&engine, "aux", "one"), "10.50.0.3");
    let (_, error) = engine.error(&["create", "--network", "aux", "--ip", "10.50.9.9", "fixture"]);
    assert!(error.contains("already in use"), "{error}");
}

#[test]
fn auxiliary_addresses_with_the_same_name_or_none() {
    let engine = Engine::new();
    let last = create(
        &engine,
        "--subnet 10.50.0.0/24 --aux-address x=10.50.0.4 --aux-address x=10.50.0.5 last",
    );
    assert_eq!(
        last["Config"][0]["AuxiliaryAddresses"],
        json!({"x": "10.50.0.5"})
    );
    // Docker ignores an entry without an address.
    let none = create(
        &engine,
        "--subnet 10.51.0.0/24 --aux-address x= --aux-address y empty",
    );
    assert_eq!(
        none["Config"][0],
        json!({"Subnet": "10.51.0.0/24", "Gateway": "10.51.0.1"})
    );
}

#[test]
fn ipam_options_are_shown_by_inspect() {
    let engine = Engine::new();
    let ipam = create(&engine, "--ipam-opt a=b=c --ipam-opt flag options");
    assert_eq!(ipam["Options"], json!({"a": "b=c", "flag": ""}));
    assert!(ipam["Config"][0].get("IPRange").is_none(), "{ipam}");
    assert!(
        ipam["Config"][0].get("AuxiliaryAddresses").is_none(),
        "{ipam}"
    );
}

#[test]
fn wrong_addresses_are_refused() {
    let engine = Engine::new();
    let subnet = "--subnet 10.50.0.0/24";
    for (code, options, message) in [
        (
            1,
            "--ip-range 10.60.0.0/24".to_owned(),
            "every ip-range or gateway must have a corresponding subnet",
        ),
        (
            1,
            "--gateway 10.60.0.1".into(),
            "every ip-range or gateway must have a corresponding subnet",
        ),
        (
            1,
            "--aux-address x=10.50.0.2".into(),
            "no matching subnet for aux-address 10.50.0.2",
        ),
        (
            1,
            format!("{subnet} --ip-range 10.60.0.0/25"),
            "no matching subnet for range 10.60.0.0/25",
        ),
        // Larger than the subnet.
        (
            1,
            format!("{subnet} --ip-range 0.0.0.0/0"),
            "no matching subnet for range 0.0.0.0/0",
        ),
        (
            1,
            format!("{subnet} --ip-range fd00::/64"),
            "no matching subnet for range fd00::/64",
        ),
        (
            1,
            format!("{subnet} --gateway 10.60.0.1"),
            "no matching subnet for gateway 10.60.0.1",
        ),
        (
            1,
            format!("{subnet} --aux-address x=10.60.0.2"),
            "no matching subnet for aux-address 10.60.0.2",
        ),
        (
            1,
            format!("{subnet} --aux-address x=bad"),
            "unable to parse IP",
        ),
        (
            1,
            format!("{subnet} --aux-address x=10.50.0.1"),
            "failed to allocate secondary ip address (x:10.50.0.1): Address already in use",
        ),
        (
            1,
            format!("{subnet} --aux-address x=10.50.0.0"),
            "failed to allocate secondary ip address (x:10.50.0.0): Address already in use",
        ),
        (
            1,
            format!("{subnet} --aux-address x=10.50.0.255"),
            "failed to allocate secondary ip address (x:10.50.0.255): Address already in use",
        ),
        (
            1,
            format!("{subnet} --aux-address x=10.50.0.4 --aux-address y=10.50.0.4"),
            "10.50.0.4): Address already in use",
        ),
        (
            1,
            format!("{subnet} --gateway 10.50.0.255"),
            "failed to allocate gateway (10.50.0.255): Address already in use",
        ),
        (
            1,
            format!("{subnet} --ip-range 10.50.0.255/32"),
            "failed to allocate gateway (): no available addresses on this pool",
        ),
        (
            125,
            format!("{subnet} --ip-range bad"),
            "invalid string being converted to CIDR: bad",
        ),
        (
            125,
            format!("{subnet} --ip-range 10.50.0.0"),
            "invalid string being converted to CIDR: 10.50.0.0",
        ),
    ] {
        let mut args = vec!["network", "create"];
        args.extend(options.split_whitespace());
        args.push("refused");
        let (status, error) = engine.error(&args);
        assert!(error.contains(message), "{options}: {error}");
        assert_eq!(status, code, "{options}: {error}");
    }
    assert!(!engine.ok(&["network", "ls"]).contains("refused"));
}

#[test]
fn inspect_shows_the_gateway_priority() {
    let engine = Engine::new();
    engine.ok(&["network", "create", "first"]);
    engine.ok(&["network", "create", "second"]);
    engine.ok(&["network", "create", "third"]);
    join(&engine, "first", "box");
    engine.ok(&["network", "connect", "--gw-priority", "-3", "second", "box"]);
    // The largest value that Docker takes.
    let most = "9223372036854775807";
    engine.ok(&["network", "connect", "--gw-priority", most, "third", "box"]);
    let networks = inspect(&engine, "box")["NetworkSettings"]["Networks"].take();
    assert_eq!(networks["first"]["GwPriority"], 0);
    assert_eq!(networks["second"]["GwPriority"], -3);
    assert_eq!(networks["third"]["GwPriority"], i64::MAX);

    for wrong in ["x", "9223372036854775808"] {
        let (code, error) =
            engine.error(&["network", "connect", "--gw-priority", wrong, "third", "box"]);
        assert_eq!(code, 125, "{error}");
        assert!(error.contains("--gw-priority"), "{error}");
    }
}
