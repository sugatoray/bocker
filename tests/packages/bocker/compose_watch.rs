//! `compose watch`, `up --watch` and the setting `develop.watch`. The
//! expected results are those of Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    process::Child,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use stand_in::Engine;

const LIMIT: Duration = Duration::from_secs(30);

struct Shop {
    engine: Engine,
}

impl Shop {
    /// A project with these services, and a folder `src` with a file `a`.
    fn new(services: &[(&str, &str)]) -> Self {
        let shop = Self {
            engine: Engine::new(),
        };
        shop.write("src/a", "one");
        shop.services(services);
        shop
    }

    fn services(&self, services: &[(&str, &str)]) {
        let mut text = "name: shop\nservices:\n".to_owned();
        for (name, settings) in services {
            text +=
                &format!("  {name}: {{network_mode: none, stop_grace_period: 0s, {settings}}}\n");
        }
        self.write("compose.yaml", &text);
    }

    fn path(&self, name: &str) -> PathBuf {
        self.engine.path(name)
    }

    fn write(&self, name: &str, content: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let output = self.engine.run(&[&["compose"], args].concat());
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn fails(&self, args: &[&str], message: &str) {
        let (code, messages) = self.run(args);
        assert_eq!(code, 1, "{args:?}: {messages}");
        assert!(messages.contains(message), "{args:?}: {messages}");
    }

    /// Starts a command that goes on until it is interrupted, and waits until
    /// it watches.
    fn watch(&self, args: &[&str]) -> Watch<'_> {
        let log = self.path("output");
        let file = fs::File::create(&log).unwrap();
        let child = self
            .engine
            .command(&[&["compose"], args].concat())
            .stdout(file.try_clone().unwrap())
            .stderr(file)
            .spawn()
            .unwrap();
        let mut watch = Watch {
            shop: self,
            child,
            log,
        };
        watch.says("Watch enabled");
        watch
    }

    fn running(&self) -> String {
        self.engine.ok(&["compose", "ps", "--format", "{{.Name}}"])
    }

    fn id(&self, container: &str) -> String {
        self.engine
            .ok(&["container", "inspect", "-f", "{{.Id}}", container])
    }

    fn started(&self, container: &str) -> String {
        let format = "{{.State.StartedAt}}";
        self.engine
            .ok(&["container", "inspect", "-f", format, container])
    }

    /// The names and content of what is in a folder of a container.
    fn files(&self, container: &str, folder: &str) -> Vec<String> {
        let copy = tempfile::tempdir().unwrap();
        let source = format!("{container}:{folder}/.");
        let target = copy.path().to_str().unwrap();
        if !self.engine.run(&["cp", &source, target]).status.success() {
            return Vec::new();
        }
        let mut found = Vec::new();
        let mut folders = vec![copy.path().to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(copy.path()).unwrap().display();
                if let Ok(link) = fs::read_link(&path) {
                    found.push(format!("{name} -> {}", link.display()));
                } else if path.is_dir() {
                    found.push(format!("{name}/"));
                    folders.push(path);
                } else {
                    found.push(format!("{name}={}", fs::read_to_string(&path).unwrap()));
                }
            }
        }
        found.sort();
        found
    }
}

struct Watch<'a> {
    shop: &'a Shop,
    child: Child,
    log: PathBuf,
}

impl Watch<'_> {
    fn output(&self) -> String {
        fs::read_to_string(&self.log).unwrap()
    }

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let began = Instant::now();
        while !done(self) {
            assert!(
                began.elapsed() < LIMIT && self.child.try_wait().unwrap().is_none(),
                "no {what}: {}",
                self.output()
            );
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Waits for a message, and returns what came before it since the start.
    fn says(&mut self, text: &str) {
        self.until(text, |watch| watch.output().contains(text));
    }

    /// Waits until a message was there this many times.
    fn says_times(&mut self, text: &str, times: usize) {
        self.until(text, |watch| watch.output().matches(text).count() >= times);
    }

    fn has_files(&mut self, container: &str, folder: &str, files: &[&str]) {
        let shop = self.shop;
        self.until(&format!("{files:?} in {container}"), |_| {
            shop.files(container, folder) == files
        });
    }

    fn interrupt(mut self) -> (i32, String) {
        unsafe { libc::kill(self.child.id() as i32, libc::SIGINT) };
        let began = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return (status.code().unwrap(), self.output());
            }
            assert!(began.elapsed() < LIMIT, "it goes on: {}", self.output());
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn watch_copies_what_changes_into_every_container() {
    let web =
        "image: fixture, scale: 2, develop: {watch: [{action: sync, path: src, target: /new/app}]}";
    let shop = Shop::new(&[("web", web), ("db", "image: fixture")]);
    let mut watch = shop.watch(&["watch"]);
    assert_eq!(shop.running(), "shop-db-1\nshop-web-1\nshop-web-2\n");
    // What was there before is not copied.
    assert!(shop.files("shop-web-1", "/new/app").is_empty());

    shop.write("src/b", "two");
    watch.has_files("shop-web-1", "/new/app", &["b=two"]);
    watch.has_files("shop-web-2", "/new/app", &["b=two"]);
    watch.says("Syncing service \"web\" after 1 changes were detected");

    shop.write("src/a", "changed");
    fs::set_permissions(shop.path("src/a"), fs::Permissions::from_mode(0o750)).unwrap();
    shop.write("src/deep/er/c", "three");
    fs::create_dir(shop.path("src/empty")).unwrap();
    symlink("../b", shop.path("src/deep/link")).unwrap();
    let all = [
        "a=changed",
        "b=two",
        "deep/",
        "deep/er/",
        "deep/er/c=three",
        "deep/link -> ../b",
        "empty/",
    ];
    watch.has_files("shop-web-1", "/new/app", &all);
    watch.has_files("shop-web-2", "/new/app", &all);
    let copy = shop.path("copy");
    shop.engine
        .ok(&["cp", "shop-web-1:/new/app/a", copy.to_str().unwrap()]);
    let mode = fs::metadata(&copy).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o750);

    // A file that takes the place of a folder, and the other way around.
    fs::remove_dir_all(shop.path("src/deep")).unwrap();
    fs::remove_file(shop.path("src/b")).unwrap();
    shop.write("src/deep", "file");
    shop.write("src/b/c", "folder");
    watch.has_files(
        "shop-web-1",
        "/new/app",
        &["a=changed", "b/", "b/c=folder", "deep=file", "empty/"],
    );

    // The services go on without it.
    let (code, messages) = watch.interrupt();
    assert_eq!(code, 130, "{messages}");
    assert_eq!(shop.running(), "shop-db-1\nshop-web-1\nshop-web-2\n");
}

#[test]
fn watch_copies_a_single_file_and_into_volumes() {
    let rules = "{action: sync, path: ./src/a, target: /etc/app.conf}, {action: sync, path: src, target: /data/src}";
    let web = format!("image: fixture, volumes: ['files:/data'], develop: {{watch: [{rules}]}}");
    let shop = Shop::new(&[("web", &web)]);
    let text = fs::read_to_string(shop.path("compose.yaml")).unwrap();
    shop.write("compose.yaml", &(text + "volumes: {files: {}}\n"));
    let mut watch = shop.watch(&["watch"]);
    shop.write("src/a", "new");
    watch.has_files("shop-web-1", "/etc", &["app.conf=new"]);
    let volume = shop
        .engine
        .ok(&["volume", "inspect", "-f", "{{.Mountpoint}}", "shop_files"]);
    let file = PathBuf::from(volume.trim()).join("src/a");
    watch.until("file in the volume", |_| {
        fs::read_to_string(&file).is_ok_and(|text| text == "new")
    });
    fs::remove_file(shop.path("src/a")).unwrap();
    watch.has_files("shop-web-1", "/etc", &[]);
    watch.until("removal from the volume", |_| !file.exists());
}

#[test]
fn watch_leaves_out_what_the_patterns_say() {
    let rule = "{action: sync, path: src, target: /app, ignore: [node_modules, '*.log']}";
    let only = "{action: sync, path: src, target: /only, include: ['*.py', keep/]}";
    let web = format!("build: ., image: fixture, develop: {{watch: [{rule}, {only}]}}");
    let shop = Shop::new(&[("web", &web)]);
    shop.write(".dockerignore", "src/secret\n**/deep.txt\n");
    shop.engine.ok(&["compose", "up", "-d"]);
    let mut watch = shop.watch(&["watch", "--no-up"]);
    for name in [
        "node_modules/x",
        "a.log",
        "secret",
        "sub/deep.txt",
        "b~",
        ".b.swp",
        "#b#",
        ".git/index",
        "x.py",
        "keep/y",
        "z",
    ] {
        shop.write(&format!("src/{name}"), "1");
    }
    let wanted = ["keep/", "keep/y=1", "sub/", "x.py=1", "z=1"];
    watch.has_files("shop-web-1", "/app", &wanted);
    watch.has_files("shop-web-1", "/only", &["keep/", "keep/y=1", "x.py=1"]);
    // Nothing else comes later.
    shop.write("src/z", "2");
    let wanted = ["keep/", "keep/y=1", "sub/", "x.py=1", "z=2"];
    watch.has_files("shop-web-1", "/app", &wanted);
}

#[test]
fn watch_starts_nothing_with_no_up() {
    let rule = "{action: sync, path: src, target: /app}";
    let web = format!("image: fixture, develop: {{watch: [{rule}]}}");
    let shop = Shop::new(&[("web", &web)]);
    let mut watch = shop.watch(&["watch", "--no-up"]);
    shop.write("src/a", "two");
    watch.says("Syncing service \"web\"");
    assert_eq!(shop.running(), "");
    // It finds containers that come later.
    shop.engine.ok(&["compose", "up", "-d"]);
    shop.write("src/b", "1");
    watch.has_files("shop-web-1", "/app", &["b=1"]);
}

#[test]
fn watch_can_copy_everything_at_the_start() {
    let rule = "{action: sync, path: src, target: /app, initial_sync: true, ignore: [no]}";
    let web = format!("image: fixture, develop: {{watch: [{rule}]}}");
    let shop = Shop::new(&[("web", &web)]);
    shop.write("src/no", "");
    shop.write("src/sub/c", "three");
    let mut watch = shop.watch(&["watch"]);
    watch.has_files("shop-web-1", "/app", &["a=one", "sub/", "sub/c=three"]);
}

#[test]
fn watch_restarts_services() {
    let rules = "{action: restart, path: conf}, {action: sync+restart, path: src, target: /app}";
    let web = format!("image: fixture, develop: {{watch: [{rules}]}}");
    let shop = Shop::new(&[("web", &web), ("db", "image: fixture")]);
    let mut watch = shop.watch(&["watch"]);
    let [web, db] = ["shop-web-1", "shop-db-1"].map(|name| (shop.id(name), shop.started(name)));
    // The path needn't have been there.
    shop.write("conf", "1");
    watch.says("service(s) [\"web\"] restarted");
    let again = shop.started("shop-web-1");
    assert_ne!(again, web.1);
    shop.write("src/a", "two");
    watch.says_times("service(s) [\"web\"] restarted", 2);
    assert_eq!(shop.files("shop-web-1", "/app"), ["a=two"]);
    assert_ne!(shop.started("shop-web-1"), again);
    assert_eq!(shop.id("shop-web-1"), web.0);
    assert_eq!(shop.started("shop-db-1"), db.1);
}

const BUILT: &str = "build: app, develop: {watch: [{action: rebuild, path: app/src}]}";

fn built(services: &[(&str, &str)]) -> Shop {
    let shop = Shop::new(services);
    shop.write("app/src/a", "one");
    shop.write("app/Dockerfile", "FROM fixture\nCOPY src /src\n");
    shop
}

#[test]
fn watch_builds_again_and_replaces_only_that_service() {
    let other = "image: fixture, depends_on: [web]";
    let shop = built(&[("web", BUILT), ("other", other)]);
    let mut watch = shop.watch(&["watch", "--quiet"]);
    let [web, db] = ["shop-web-1", "shop-other-1"].map(|name| shop.id(name));
    let image = || {
        let id = ["image", "inspect", "-f", "{{.Id}}", "shop-web"];
        shop.engine.ok(&id).trim().to_owned()
    };
    let old = image();
    shop.write("app/src/a", "two");
    watch.says("Rebuilding service(s) [\"web\"] after changes were detected...");
    watch.says("service(s) [\"web\"] successfully built");
    watch.has_files("shop-web-1", "/src", &["a=two"]);
    watch.until("new container", |_| {
        shop.running() == "shop-other-1\nshop-web-1\n"
    });
    assert_ne!(shop.id("shop-web-1"), web);
    assert_eq!(shop.id("shop-other-1"), db);
    // The image that nothing uses any more is gone.
    assert_ne!(image(), old);
    watch.until("removal of the image", |_| {
        !shop
            .engine
            .run(&["image", "inspect", &old])
            .status
            .success()
    });

    // A build that fails changes nothing, and the next change counts.
    let second = shop.id("shop-web-1");
    shop.write("app/Dockerfile", "FROM fixture\nCOPY none /src\n");
    shop.write("app/src/a", "three");
    watch.says("Build failed");
    assert_eq!(shop.id("shop-web-1"), second);
    shop.write("app/Dockerfile", "FROM fixture\nCOPY src /src\n");
    shop.write("app/src/a", "four");
    watch.has_files("shop-web-1", "/src", &["a=four"]);
    let (code, messages) = watch.interrupt();
    assert_eq!(code, 130, "{messages}");
    assert_eq!(shop.running(), "shop-other-1\nshop-web-1\n");
}

#[test]
fn watch_keeps_the_old_images_if_asked_to() {
    let shop = built(&[("web", BUILT)]);
    let mut watch = shop.watch(&["watch", "--quiet", "--prune=false"]);
    let old = shop
        .engine
        .ok(&["image", "inspect", "-f", "{{.Id}}", "shop-web"]);
    shop.write("app/src/a", "two");
    watch.has_files("shop-web-1", "/src", &["a=two"]);
    watch.interrupt();
    shop.engine.ok(&["image", "inspect", old.trim()]);
}

#[test]
fn watch_runs_a_command_in_the_containers() {
    let hook = "{command: /bin/sh -c 'echo from $$WHERE; exit 3', user: '0', working_dir: /tmp, environment: {WHERE: hook}}";
    let rule = format!("{{action: sync+exec, path: src, target: /app, exec: {hook}}}");
    let web = format!("image: fixture, scale: 2, develop: {{watch: [{rule}]}}");
    let shop = Shop::new(&[("web", &web)]);
    let mut watch = shop.watch(&["watch"]);
    shop.write("src/a", "two");
    // A failure is not the end.
    watch.says_times("from hook", 2);
    watch.says("exited with code 3");
    for name in ["shop-web-1", "shop-web-2"] {
        let process = shop.engine.exec_process(name);
        assert_eq!(process["cwd"], "/tmp");
        assert_eq!(process["args"][0], "/bin/sh");
        assert_eq!(shop.files(name, "/app"), ["a=two"]);
    }
    shop.write("src/a", "three");
    watch.says_times("from hook", 4);
}

#[test]
fn watch_is_for_the_named_services_and_their_dependencies() {
    let rule = |target| {
        format!(
            "image: fixture, develop: {{watch: [{{action: sync, path: src, target: {target}}}]}}"
        )
    };
    let web = rule("/web") + ", depends_on: [db]";
    let shop = Shop::new(&[
        ("web", &web),
        ("db", &rule("/db")),
        ("other", &rule("/other")),
    ]);
    let mut watch = shop.watch(&["watch", "web"]);
    assert_eq!(shop.running(), "shop-db-1\nshop-web-1\n");
    shop.write("src/a", "two");
    watch.has_files("shop-web-1", "/web", &["a=two"]);
    watch.has_files("shop-db-1", "/db", &["a=two"]);
    assert!(!watch.output().contains("other"), "{}", watch.output());
}

#[test]
fn watch_needs_something_to_watch() {
    let shop = Shop::new(&[("web", "image: fixture")]);
    let none = "none of the selected services is configured for watch, consider setting a 'develop' section";
    shop.fails(&["watch"], none);
    shop.fails(&["up", "--watch"], none);
    shop.fails(&["watch", "nope"], "no such service: nope");
    shop.services(&[("web", &BUILT.replace("build: app", "image: fixture"))]);
    shop.fails(
        &["watch"],
        "can't watch service \"web\" with action rebuild without a build context",
    );
    assert_eq!(shop.running(), "");
}

#[test]
fn the_settings_are_checked_and_printed_in_the_long_form() {
    let develop = |rule: &str| {
        let shop = Shop::new(&[(
            "web",
            &format!("image: fixture, develop: {{x-note: 1, watch: [{rule}]}}"),
        )]);
        let output = shop.engine.run(&["compose", "config", "--format", "json"]);
        let errors = String::from_utf8(output.stderr).unwrap();
        if !output.status.success() {
            return Err(errors);
        }
        let config: Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut rule = config["services"]["web"]["develop"]["watch"][0].clone();
        let root = shop.path("").display().to_string();
        let path = rule["path"].as_str().unwrap().replace(&root, "ROOT/");
        rule["path"] = path.into();
        Ok(rule)
    };
    assert_eq!(
        develop("{action: rebuild, path: ./src/}"),
        Ok(json!({"path": "ROOT/src", "action": "rebuild"}))
    );
    let hook =
        "{command: 'echo a b', user: 1, environment: [A=b], privileged: \"true\", working_dir: /w}";
    assert_eq!(
        develop(&format!(
            "{{exec: {hook}, initial_sync: \"true\", ignore: x/, include: [y], target: /t, path: src, action: sync+exec}}"
        )),
        Ok(json!({
            "path": "ROOT/src",
            "action": "sync+exec",
            "target": "/t",
            "exec": {
                "command": ["echo", "a", "b"],
                "user": "1",
                "privileged": true,
                "working_dir": "/w",
                "environment": {"A": "b"},
            },
            "include": ["y"],
            "ignore": ["x/"],
            "initial_sync": true,
        }))
    );
    assert!(develop("{action: restart, path: src}").is_ok());
    for (rule, message) in [
        (
            "{action: sync, path: src}",
            "target is required for non-rebuild actions",
        ),
        (
            "{action: sync+restart, path: src}",
            "target is required for non-rebuild actions",
        ),
        ("{action: sync, target: /t}", "path"),
        ("{path: src}", "action"),
        ("{action: nope, path: src}", "sync+exec"),
        ("{action: rebuild, path: src, more: 1}", "more"),
        (
            "{action: rebuild, path: src, ignore: ['[']}",
            "syntax error in pattern",
        ),
    ] {
        let error = develop(rule).unwrap_err();
        assert!(error.contains(message), "{rule}: {error}");
        assert!(error.contains("web"), "{rule}: {error}");
    }
}

#[test]
fn the_setting_is_merged_moved_and_replaces_no_container() {
    let shop = Shop::new(&[("web", "image: fixture")]);
    shop.engine.ok(&["compose", "up", "-d"]);
    let id = shop.id("shop-web-1");
    shop.write(
        "base/base.yaml",
        "services: {web: {image: fixture, develop: {watch: [{action: restart, path: conf}]}}}",
    );
    let more = "extends: {file: base/base.yaml, service: web}, develop: {watch: [{action: restart, path: src}]}";
    shop.services(&[("web", more)]);
    shop.write(
        "over.yaml",
        "services: {web: {develop: {watch: [{action: restart, path: third}]}}}",
    );
    let files = ["compose", "-f"];
    let compose = shop.path("compose.yaml");
    let over = shop.path("over.yaml");
    let files = [
        &files[..],
        &[compose.to_str().unwrap(), "-f", over.to_str().unwrap()],
    ]
    .concat();
    let config = shop
        .engine
        .ok(&[&files[..], &["config", "--format", "json"]].concat());
    let config: Value = serde_json::from_str(&config).unwrap();
    let paths: Vec<PathBuf> = config["services"]["web"]["develop"]["watch"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule["path"].as_str().unwrap().into())
        .collect();
    let wanted = ["base/conf", "src", "third"].map(|name| shop.path(name));
    assert_eq!(paths, wanted);
    shop.engine.ok(&[&files[..], &["up", "-d"]].concat());
    assert_eq!(shop.id("shop-web-1"), id);
}

#[test]
fn an_attached_up_can_watch() {
    let sync =
        "image: fixture, develop: {watch: [{action: sync+restart, path: conf, target: /conf}]}";
    let shop = built(&[]);
    // The stand-in ends a shell command only if that looks at the state.
    let state = shop.path("store/runtime/shop-web-1/state");
    let script = format!(
        "echo hello; while grep -q running {}; do sleep 0.05; done",
        state.display()
    );
    let web = format!("{BUILT}, command: [/bin/sh, -c, '{script}']");
    shop.services(&[("web", &web), ("db", sync)]);
    let mut watch = shop.watch(&["up", "--watch", "--abort-on-container-exit"]);
    watch.says_times("hello", 1);
    let id = shop.id("shop-web-1");
    shop.write("app/src/a", "two");
    // It follows the new container.
    watch.says_times("hello", 2);
    assert_ne!(shop.id("shop-web-1"), id);
    shop.write("conf", "1");
    watch.says("service(s) [\"db\"] restarted");
    shop.write("app/src/a", "three");
    watch.says_times("hello", 3);
    thread::sleep(Duration::from_millis(300));
    let (code, messages) = watch.interrupt();
    assert_eq!(code, 130, "{messages}");
    assert!(messages.contains("⦿ Watch enabled"), "{messages}");
    assert!(messages.contains("Gracefully stopping"), "{messages}");
    assert_eq!(shop.running(), "");
}

#[test]
fn an_attached_up_that_watches_ends_with_its_containers() {
    let web = "image: fixture, command: [/bin/sh, -c, 'exit 3'], develop: {watch: [{action: restart, path: src}]}";
    let shop = Shop::new(&[("web", web)]);
    let (code, messages) = shop.run(&["up", "--watch"]);
    assert_eq!(code, 0, "{messages}");
    assert!(messages.contains("⦿ Watch disabled"), "{messages}");
    for other in ["-d", "--wait"] {
        let (code, messages) = shop.run(&["up", "--watch", other]);
        assert_ne!(code, 0, "{messages}");
        assert!(messages.contains("--watch"), "{messages}");
    }
    shop.engine.ok(&["compose", "down"]);
    // Nothing runs that could be watched.
    shop.engine.ok(&["compose", "up", "--watch", "--no-start"]);
}
