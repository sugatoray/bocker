//! The options of `bocker compose` itself: `--dry-run`, `--progress`,
//! `--ansi` and `--parallel`, and `config --hash`. The expected results are
//! those of Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::{collections::BTreeMap, fs, path::Path, time::SystemTime};

use stand_in::Engine;

const PROJECT: &str = "name: shop
services:
  web: {image: fixture, network_mode: none, depends_on: [db], volumes: ['data:/data']}
  db: {image: fixture, network_mode: none, stop_grace_period: 0s}
volumes: {data: , more: }
";

struct Shop {
    engine: Engine,
}

type Files = BTreeMap<String, (u64, SystemTime)>;

/// The size and time of each file below a folder.
fn files(folder: &Path, found: &mut Files) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let about = path.symlink_metadata().unwrap();
        if about.is_dir() {
            files(&path, found);
        }
        let changed = about.modified().unwrap();
        found.insert(path.display().to_string(), (about.len(), changed));
    }
}

impl Shop {
    fn new() -> Self {
        let shop = Self {
            engine: Engine::new(),
        };
        shop.write(PROJECT);
        shop
    }

    fn write(&self, text: &str) {
        fs::write(self.engine.path("compose.yaml"), text).unwrap();
    }

    /// The exit status, output and messages of a command.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let output = self.engine.run(&[&["compose"], args].concat());
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn ok(&self, args: &[&str]) -> (String, String) {
        let (code, out, messages) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {messages}");
        (out, messages)
    }

    /// What a dry run says, which must leave every file as it is.
    fn dry(&self, args: &[&str]) -> (i32, String, String) {
        let now = || {
            let mut found = Files::new();
            files(&self.engine.path(""), &mut found);
            found
        };
        let before = now();
        let result = self.run(&[&["--dry-run"], args].concat());
        let after = now();
        let changed: Vec<_> = before
            .keys()
            .chain(after.keys())
            .filter(|path| before.get(*path) != after.get(*path))
            .collect();
        assert!(changed.is_empty(), "{args:?} changed {changed:?}");
        result
    }

    /// The messages of a dry run that must work.
    fn says(&self, args: &[&str]) -> String {
        let (code, _, messages) = self.dry(args);
        assert_eq!(code, 0, "{args:?}: {messages}");
        messages
    }
}

fn lines(text: &[&str]) -> String {
    text.iter().map(|line| format!("{line}\n")).collect()
}

#[test]
fn a_dry_run_says_what_up_would_create() {
    let shop = Shop::new();
    shop.ok(&["config", "-q"]);
    shop.write(
        "name: shop
services:
  web: {image: fixture, depends_on: [db], volumes: ['data:/data'], networks: [front]}
  db: {image: fixture}
  made: {build: context}
volumes: {data: , more: }
networks: {front: }
",
    );
    let created = [
        "Image shop-made:latest Built",
        "Volume shop_data Created",
        "Network shop_default Created",
        "Network shop_front Created",
        "Container shop-db-1 Created",
        "Container shop-db-1 Started",
        "Container shop-made-1 Created",
        "Container shop-made-1 Started",
        "Container shop-web-1 Created",
        "Container shop-web-1 Started",
    ];
    let sorted = |text: &str| {
        let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
        lines.sort();
        lines
    };
    assert_eq!(shop.says(&["build"]), "Image shop-made:latest Built\n");
    assert_eq!(
        sorted(&shop.says(&["up", "-d"])),
        sorted(&created.join("\n"))
    );
    // In the foreground there is nothing to follow.
    let attached = shop.says(&["up", "db"]);
    assert!(
        attached.ends_with(
            "Container shop-db-1 Started\nend of 'compose up' output, interactive run is not supported in dry-run mode\n"
        ),
        "{attached}"
    );
    assert!(
        !shop.says(&["create"]).contains("Started"),
        "create starts nothing"
    );

    // What fails on its own also fails here.
    let (code, _, error) = shop.dry(&["up", "nope"]);
    assert_eq!(code, 1);
    assert!(error.contains("no such service: nope"), "{error}");
    let (code, _, error) = shop.dry(&["start"]);
    assert_eq!(code, 1);
    assert!(error.contains("has no container to start"), "{error}");
    let (code, _, error) = shop.dry(&["up", "--no-build", "-d"]);
    assert_eq!(code, 1, "{error}");
}

#[test]
fn a_dry_run_leaves_the_containers_alone() {
    let shop = Shop::new();
    shop.ok(&["up", "-d"]);
    assert_eq!(
        shop.says(&["up", "-d"]),
        lines(&[
            "Container shop-db-1 Running",
            "Container shop-web-1 Running"
        ])
    );
    assert_eq!(
        shop.says(&["up", "-d", "--force-recreate", "web"]),
        lines(&[
            "Container shop-db-1 Running",
            "Container shop-web-1 Recreated",
            "Container shop-web-1 Started",
        ])
    );
    let both = |state: &str| {
        lines(&[
            &format!("Container shop-web-1 {state}"),
            &format!("Container shop-db-1 {state}"),
        ])
    };
    assert_eq!(shop.says(&["stop"]), both("Stopped"));
    assert_eq!(shop.says(&["pause"]), both("Paused"));
    assert_eq!(shop.says(&["restart"]), both_reversed("Started"));
    assert_eq!(shop.says(&["kill"]), both("Killed"));
    assert_eq!(
        shop.says(&["rm", "-sf"]),
        both("Stopped") + &both("Removed")
    );
    assert_eq!(shop.says(&["start"]), "");
    assert_eq!(
        shop.says(&["down", "-v", "--rmi", "all"]),
        both("Removed") + "Volume shop_data Removed\nImage fixture Removed\n"
    );

    // A command of its own would be somebody's work.
    let (code, _, error) = shop.dry(&["exec", "web", "ls"]);
    assert_eq!(code, 1);
    assert!(
        error.contains("interactive exec is not supported in dry-run mode"),
        "{error}"
    );
    assert_eq!(shop.says(&["exec", "-d", "web", "ls"]), "");
    let (code, out, messages) = shop.dry(&["run", "-d", "web", "ls"]);
    assert_eq!(code, 0);
    assert_eq!(
        messages,
        format!(
            "Container shop-db-1 Running\nContainer {} Created\n",
            out.trim()
        )
    );
    assert!(out.starts_with("shop-web-run-"), "{out}");
    let (code, _, error) = shop.dry(&["run", "web", "ls"]);
    assert_eq!(code, 1);
    assert!(
        error.contains("interactive run is not supported in dry-run mode"),
        "{error}"
    );
    for command in [&["attach", "web"][..], &["wait", "web"]] {
        let (code, _, error) = shop.dry(command);
        assert_eq!(code, 1);
        assert!(error.contains("not supported in dry-run mode"), "{error}");
    }
    let copy = shop.engine.path("copy").display().to_string();
    assert_eq!(
        shop.says(&["cp", "web:/payload", &copy]),
        lines(&[
            &format!("shop-web-1 Copying shop-web-1:/payload to {copy}"),
            &format!("shop-web-1 Copied shop-web-1:/payload to {copy}"),
        ])
    );
    shop.says(&["export", "web", "-o", &copy]);
    shop.says(&["commit", "web", "mine"]);

    // Commands that only look work as ever, and so does the next real one.
    assert_eq!(shop.dry(&["ps", "--services"]).1, "db\nweb\n");
    shop.ok(&["--dry-run", "stop"]);
    shop.ok(&["down", "-v"]);
}

#[test]
fn a_dry_run_scales_nothing() {
    let shop = Shop::new();
    let fresh = lines(&[
        "Container shop-db-1 Created",
        "Container shop-db-1 Started",
        "Container shop-web-1 Created",
        "Container shop-web-2 Created",
        "Container shop-web-1 Started",
        "Container shop-web-2 Started",
    ]);
    for args in [&["scale", "web=2"][..], &["up", "-d", "--scale", "web=2"]] {
        let messages = shop.says(args);
        assert!(messages.ends_with(&fresh), "{messages}");
    }
    let messages = shop.says(&["create", "--scale", "web=2"]);
    assert!(messages.contains("Container shop-web-2 Created"));
    assert!(!messages.contains("Started"), "{messages}");

    shop.ok(&["up", "-d", "--scale", "web=3"]);
    let fewer = lines(&[
        "Container shop-web-3 Removed",
        "Container shop-web-2 Removed",
        "Container shop-web-1 Running",
    ]);
    assert!(shop.says(&["scale", "web=1"]).ends_with(&fewer));
    assert!(shop.says(&["up", "-d"]).ends_with(&fewer));
    assert!(
        shop.says(&["scale", "web=4"])
            .contains("Container shop-web-4 Created")
    );
}

fn both_reversed(state: &str) -> String {
    lines(&[
        &format!("Container shop-db-1 {state}"),
        &format!("Container shop-web-1 {state}"),
    ])
}

#[test]
fn a_dry_run_sees_changes_orphans_and_stopped_containers() {
    let shop = Shop::new();
    shop.ok(&["up", "-d"]);
    shop.ok(&["stop"]);
    assert_eq!(shop.says(&["start"]), both_reversed("Started"));
    assert_eq!(shop.says(&["kill"]), "No container to kill\n");
    shop.write(
        "name: shop\nservices:\n  db: {image: fixture, network_mode: none, hostname: other}\n",
    );
    assert_eq!(
        shop.says(&["up", "-d", "--remove-orphans"]),
        lines(&[
            "Container shop-web-1 Removed",
            "Container shop-db-1 Recreated",
            "Container shop-db-1 Started",
        ])
    );
    // The orphan keeps its image, and the image stays.
    assert_eq!(
        shop.says(&["down", "--rmi", "all"]),
        "Container shop-db-1 Removed\nImage fixture Resource is still in use\n"
    );
}

#[test]
fn quiet_progress_prints_no_steps() {
    let shop = Shop::new();
    for command in [
        &["create"][..],
        &["up", "-d"],
        &["stop"],
        &["start"],
        &["down"],
    ] {
        let printed = shop.ok(&[&["--progress", "quiet"], command].concat());
        assert_eq!(printed, Default::default(), "{command:?}");
    }
    for kind in ["auto", "tty", "plain"] {
        let (_, messages) = shop.ok(&["--progress", kind, "create", "db"]);
        assert_eq!(messages, "Container shop-db-1 Created\n");
        shop.ok(&["down"]);
    }
    let (code, _, error) = shop.run(&["--progress", "x", "ps"]);
    assert_eq!(code, 1);
    assert!(error.contains("auto, tty, plain, quiet"), "{error}");
}

#[test]
fn ansi_decides_on_colors() {
    let shop = Shop::new();
    shop.write(
        "name: shop
services:
  db: {image: fixture, network_mode: none, entrypoint: [/bin/sh, -c, echo hi]}
",
    );
    shop.ok(&["up", "-d"]);
    shop.ok(&["wait", "db"]);
    let logs = |options: &[&str]| shop.ok(&[options, &["logs", "db"]].concat()).0;
    let plain = logs(&[]);
    assert_eq!(plain, "db-1  | hi\n");
    assert_eq!(logs(&["--ansi", "never"]), plain);
    let colored = logs(&["--ansi=always"]);
    assert_eq!(colored, "\x1b[36mdb-1  | \x1b[0mhi\n");
    let (colorless, _) = shop.ok(&["--ansi=always", "logs", "--no-color", "db"]);
    assert_eq!(colorless, plain);
    shop.ok(&["down"]);
}

#[test]
fn parallel_takes_a_limit() {
    let shop = Shop::new();
    for number in ["-1", "0", "4"] {
        shop.ok(&["--parallel", number, "config", "-q"]);
    }
    for number in ["-5", "x"] {
        assert_eq!(shop.run(&["--parallel", number, "config", "-q"]).0, 1);
    }
}

#[test]
fn config_prints_the_hash_that_up_compares() {
    let shop = Shop::new();
    fs::write(shop.engine.path("one.env"), "A=1\n").unwrap();
    let text = PROJECT.replace("depends_on: [db],", "depends_on: [db], env_file: one.env,");
    shop.write(&text);
    shop.ok(&["create"]);
    let label = |service: &str| {
        let format = "{{index .Config.Labels \"com.docker.compose.config-hash\"}}";
        let container = format!("shop-{service}-1");
        let hash = shop.engine.ok(&["inspect", "-f", format, &container]);
        format!("{service} {}\n", hash.trim())
    };
    assert_eq!(shop.ok(&["config", "--hash", "web"]).0, label("web"));
    let all = label("db") + &label("web");
    assert_eq!(shop.ok(&["config", "--hash", "*"]).0, all);
    assert_eq!(shop.ok(&["config", "--hash", "web,db"]).0, all);
    let (code, _, error) = shop.run(&["config", "--hash", "nope"]);
    assert_eq!(code, 1);
    assert!(error.contains("no such service: nope"), "{error}");
}

#[test]
fn a_dry_run_does_not_watch() {
    let shop = Shop::new();
    shop.write(
        "name: shop
services:
  web: {build: context, network_mode: none, develop: {watch: [{action: rebuild, path: context}]}}
",
    );
    for (args, command) in [(&["watch"][..], "watch"), (&["up", "--watch"], "up")] {
        let started = lines(&[
            "Image shop-web:latest Built",
            "Container shop-web-1 Created",
            "Container shop-web-1 Started",
            &format!(
                "end of 'compose {command}' output, interactive run is not supported in dry-run mode"
            ),
        ]);
        assert_eq!(shop.says(args), started);
    }
}
