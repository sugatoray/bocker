//! `docker stats` and `docker ps -s` through Bocker's Engine API. The
//! expected documents are those of Docker 29.10.2.

use std::{
    fs,
    process::{Child, Command},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

mod stand_in;
use stand_in::Engine;
#[path = "stand_in/api.rs"]
mod api;
use api::Api;

const NEVER: &str = "0001-01-01T00:00:00Z";

/// A busy process of this computer that a container reports as its own.
struct Workload(Child);

impl Workload {
    fn new(engine: &Engine, name: &str, script: &str) -> Self {
        engine.ok(&["create", "--name", name, "fixture"]);
        let child = Command::new("/bin/sh")
            .args(["-c", script])
            .spawn()
            .unwrap();
        let workload = Self(child);
        // The kernel counts CPU time in ticks of 10 ms. On a busy computer, a
        // new process can wait longer than that for its first one.
        let deadline = Instant::now() + Duration::from_secs(20);
        while workload.ticks() == 0 {
            assert!(Instant::now() < deadline, "{name} used no CPU time");
            std::thread::sleep(Duration::from_millis(5));
        }
        workload.report(engine, name, "running");
        workload
    }

    /// The CPU time in user mode and in the kernel, as the statistics read it.
    fn ticks(&self) -> u64 {
        let stat = fs::read_to_string(format!("/proc/{}/stat", self.0.id())).unwrap();
        let fields = stat.rsplit_once(')').unwrap().1.split_whitespace();
        let used = fields.skip(11).take(2);
        used.map(|ticks| ticks.parse::<u64>().unwrap()).sum()
    }

    fn report(&self, engine: &Engine, name: &str, status: &str) {
        let folder = engine.path("store/runtime").join(name);
        fs::create_dir_all(&folder).unwrap();
        let state = json!({"status": status, "pid": self.0.id()});
        fs::write(folder.join("new"), state.to_string()).unwrap();
        fs::rename(folder.join("new"), folder.join("state")).unwrap();
    }
}

impl Drop for Workload {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn used(stats: &Value, which: &str) -> u64 {
    stats[which]["cpu_usage"]["total_usage"].as_u64().unwrap()
}

/// What Docker answers for a container that doesn't run.
fn assert_empty(stats: &Value, name: &str) {
    assert_eq!(stats["name"], format!("/{name}"));
    assert_eq!(stats["os_type"], "linux");
    assert_eq!(stats["id"].as_str().unwrap().len(), 64);
    for key in ["read", "preread"] {
        assert_eq!(stats[key], NEVER, "{stats}");
    }
    let cpu = json!({
        "cpu_usage": {"total_usage": 0, "usage_in_kernelmode": 0, "usage_in_usermode": 0},
        "throttling_data": {"periods": 0, "throttled_periods": 0, "throttled_time": 0},
    });
    assert_eq!(stats["cpu_stats"], cpu);
    assert_eq!(stats["precpu_stats"], cpu);
    assert_eq!(stats["memory_stats"], json!({}));
    assert_eq!(stats["pids_stats"], json!({}));
    let disk = stats["blkio_stats"].as_object().unwrap();
    assert_eq!(disk.len(), 8);
    assert!(disk.values().all(Value::is_null), "{stats}");
    assert_eq!(stats["num_procs"], 0);
    assert_eq!(stats["storage_stats"], json!({}));
    assert!(stats.get("networks").is_none());
}

#[test]
fn one_sample_has_the_sample_of_a_second_before() {
    let engine = Engine::new();
    let _busy = Workload::new(&engine, "busy", "while :; do :; done");
    let api = Api::new(&engine);

    let asked = Instant::now();
    let stats = api.get("/v1.47/containers/busy/stats?stream=false");
    assert!(asked.elapsed() >= Duration::from_secs(1));
    assert_eq!(stats["name"], "/busy");
    assert!(stats["read"].as_str() > stats["preread"].as_str());
    assert_ne!(stats["preread"], NEVER);
    // One busy process: the client shows about 100% of a CPU.
    let share = (used(&stats, "cpu_stats") - used(&stats, "precpu_stats")) as f64;
    let system = |which: &str| stats[which]["system_cpu_usage"].as_u64().unwrap();
    let cpus = stats["cpu_stats"]["online_cpus"].as_u64().unwrap();
    let percent =
        share * 100.0 * cpus as f64 / (system("cpu_stats") - system("precpu_stats")) as f64;
    assert!(percent > 1.0 && percent < 130.0, "{percent}% in {stats}");
    assert!(stats["memory_stats"]["usage"].as_u64().unwrap() > 0);
    assert!(stats["memory_stats"]["limit"].as_u64() > stats["memory_stats"]["usage"].as_u64());
    assert_eq!(stats["pids_stats"]["current"], 1);
    // A container on the host's network has no numbers of its own.
    assert!(stats.get("networks").is_none());

    let asked = Instant::now();
    let stats = api.get("/v1.47/containers/busy/stats?stream=0&one-shot=true");
    assert!(asked.elapsed() < Duration::from_secs(1));
    assert!(used(&stats, "cpu_stats") > 0);
    assert_eq!(stats["preread"], NEVER);
    assert_eq!(used(&stats, "precpu_stats"), 0);
}

#[test]
fn a_stream_follows_the_container_until_it_is_removed() {
    let engine = Engine::new();
    let workload = Workload::new(&engine, "web", "while :; do :; done");
    let api = Api::new(&engine);
    let mut stream = api.open("/containers/web/stats");
    assert_eq!(stream.status, 200);
    assert!(stream.head.contains("chunked"), "{}", stream.head);

    let first = stream.next().unwrap();
    assert_eq!(first["preread"], NEVER);
    // The kernel counts in steps of 10 ms, so a new process can still have 0.
    let second = stream.next().unwrap();
    assert!(used(&second, "cpu_stats") > 0);
    assert_eq!(second["preread"], first["read"]);
    assert_eq!(second["precpu_stats"], first["cpu_stats"]);

    // A stopped container gives empty samples, and a new start new ones.
    workload.report(&engine, "web", "stopped");
    let empty = (0..3).map(|_| stream.next().unwrap());
    assert_empty(&empty.last().unwrap(), "web");
    workload.report(&engine, "web", "running");
    let again = (0..3).map(|_| stream.next().unwrap()).last().unwrap();
    assert!(used(&again, "cpu_stats") > 0);

    workload.report(&engine, "web", "stopped");
    engine.ok(&["rm", "web"]);
    assert!((0..3).any(|_| stream.next().is_none()));
}

#[test]
fn stopped_and_missing_containers() {
    let engine = Engine::new();
    engine.ok(&["create", "--name", "idle", "fixture"]);
    let api = Api::new(&engine);
    for query in ["stream=false", "stream=no&one-shot=1", "stream=NONE"] {
        let asked = Instant::now();
        assert_empty(&api.get(&format!("/containers/idle/stats?{query}")), "idle");
        assert!(asked.elapsed() < Duration::from_secs(1), "{query}");
    }
    let mut missing = api.open("/containers/nope/stats");
    assert_eq!(missing.status, 404);
    assert_eq!(
        missing.next().unwrap(),
        json!({"message": "No such container: nope"})
    );
    assert_eq!(api.send("POST", "/containers/idle/stats", "").status, 404);
}

#[test]
fn the_list_has_sizes_on_request() {
    let engine = Engine::new();
    engine.ok(&["create", "--name", "web", "fixture"]);
    let api = Api::new(&engine);
    for query in ["size=1", "size=true", "size=TRUE", "size=yes"] {
        let listed = &api.get(&format!("/containers/json?all=1&{query}"))[0];
        // "fixture", the only file of the image.
        assert_eq!(listed["SizeRw"].as_u64(), Some(0), "{query}: {listed}");
        assert_eq!(listed["SizeRootFs"].as_u64(), Some(7), "{query}: {listed}");
        let one = api.get(&format!("/containers/web/json?{query}"));
        assert_eq!(one["SizeRootFs"], listed["SizeRootFs"], "{query}");
    }
    for query in ["", "size=0", "size=false", "size=no", "size="] {
        let listed = &api.get(&format!("/containers/json?all=1&{query}"))[0];
        assert!(listed.get("SizeRw").is_none(), "{query}: {listed}");
        assert!(listed.get("SizeRootFs").is_none(), "{query}: {listed}");
    }
}

#[test]
fn the_docker_client_shows_stats_and_sizes() {
    let engine = Engine::new();
    let _busy = Workload::new(&engine, "busy", "while :; do :; done");
    engine.ok(&["create", "--name", "idle", "fixture"]);
    let api = Api::new(&engine);
    let run = |args: &[&str]| {
        let output = api.docker(args)?.output().unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {error}");
        Some(String::from_utf8(output.stdout).unwrap())
    };
    let Some(stats) = run(&["stats", "--no-stream", "--format", "json"]) else {
        eprintln!("skipped: no docker CLI");
        return;
    };
    let stats: Value = serde_json::from_str(stats.trim()).unwrap();
    assert_eq!(stats["Name"], "busy");
    assert_eq!(stats["PIDs"], "1");
    assert_ne!(stats["CPUPerc"], "0.00%");
    let all = run(&["stats", "--no-stream", "-a", "--format", "{{.Name}}"]).unwrap();
    assert_eq!(all.lines().count(), 2, "{all}");
    let sizes = run(&["ps", "-a", "--format", "{{.Size}}"]).unwrap();
    assert_eq!(sizes, "0B (virtual 7B)\n".repeat(2));
}
