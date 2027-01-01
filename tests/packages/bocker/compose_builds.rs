//! The `build` settings of a Compose service, and `compose build`. The
//! expected values are those of Docker 29.10.2 with Compose 5.8.1.

mod stand_in;

use std::fs;

use serde_json::{Value, json};
use stand_in::Engine;

const DOCKERFILE: &str = "FROM fixture AS one
COPY Dockerfile /copied
ARG A=none
ARG B=none
ARG HOME_OF
LABEL seen=\"$A $B $HOME_OF\"
FROM one AS two
LABEL stage=two
";

struct Project {
    engine: Engine,
}

impl Project {
    fn new(services: &[(&str, &str)]) -> Self {
        let engine = Engine::new();
        fs::create_dir(engine.path("app")).unwrap();
        fs::write(engine.path("app/Dockerfile"), DOCKERFILE).unwrap();
        let project = Self { engine };
        project.write("compose.yaml", services);
        project
    }

    fn write(&self, file: &str, services: &[(&str, &str)]) {
        let mut text = "name: shop\nservices:\n".to_owned();
        for (name, settings) in services {
            text += &format!("  {name}: {{network_mode: none, {settings}}}\n");
        }
        text += "secrets: {token: {environment: NOT_SET_ANYWHERE}, file: {file: ./none}}\n";
        fs::write(self.engine.path(file), text).unwrap();
    }

    fn build(&self, options: &[&str]) -> String {
        let result = self.engine.run(&[&["compose", "build"], options].concat());
        let errors = String::from_utf8_lossy(&result.stderr).into_owned();
        assert!(result.status.success(), "{options:?}: {errors}");
        String::from_utf8(result.stdout).unwrap() + &errors
    }

    /// The labels of an image, without those of its base.
    fn labels(&self, image: &str) -> Value {
        let document: Value =
            serde_json::from_str(&self.engine.ok(&["image", "inspect", image])).unwrap();
        document[0]["Config"]["Labels"].clone()
    }

    fn exists(&self, image: &str) -> bool {
        self.engine
            .run(&["image", "inspect", image])
            .status
            .success()
    }

    fn forget(&self, images: &[&str]) {
        for image in images {
            self.engine.run(&["rmi", "-f", image]);
        }
    }

    fn refused(&self, settings: &str) -> String {
        self.write("compose.yaml", &[("web", settings)]);
        self.engine.error(&["compose", "config"]).1
    }
}

#[test]
fn a_build_has_the_settings_of_bocker_build() {
    let project = Project::new(&[(
        "web",
        r#"image: "shop-web:1", build: {context: app, target: one,
           args: {A: 1, B: , HOME_OF: "${WHO:-me}"}, labels: [a=b, c],
           tags: ["shop-web:2", other], network: default, extra_hosts: {h: 1.2.3.4},
           shm_size: 1m, ulimits: {nofile: {soft: 5, hard: 9}}, no_cache: "${NO:-true}",
           ssh: {k: ./agent}, platforms: [], isolation: default, provenance: false, x-a: 1}"#,
    )]);
    fs::write(project.engine.path(".env"), "B=from .env\n").unwrap();
    for _ in 0..2 {
        let output = project.build(&[]);
        assert!(!output.contains("Using cache"), "{output}");
        assert!(output.contains("Built shop-web:1"), "{output}");
    }
    let labels = json!({"seen": "1 from .env me", "a": "b", "c": ""});
    for image in ["shop-web:1", "shop-web:2", "other"] {
        assert_eq!(project.labels(image), labels, "{image}");
    }

    // An argument that is set nowhere keeps its default.
    fs::remove_file(project.engine.path(".env")).unwrap();
    project.build(&[]);
    assert_eq!(project.labels("other")["seen"], "1 none me");
}

#[test]
fn a_dockerfile_can_be_in_the_compose_file() {
    let project = Project::new(&[]);
    // Without a context, it is the folder of the project.
    project.write(
        "app/compose.yaml",
        &[
            (
                "web",
                r#"build: {dockerfile_inline: "FROM fixture\nCOPY Dockerfile /f\nLABEL cost=$$5\n"}"#,
            ),
            ("api", "build: {context: ., dockerfile: ../app/Dockerfile}"),
        ],
    );
    project
        .engine
        .ok(&["compose", "-f", "app/compose.yaml", "build"]);
    // The Dockerfile's own `$5` is an unset variable.
    assert_eq!(project.labels("shop-web"), json!({"cost": ""}));
    assert_eq!(project.labels("shop-api")["stage"], "two");
}

#[test]
fn the_options_of_build_apply_to_the_chosen_services() {
    let project = Project::new(&[
        ("base", "build: app"),
        (
            "web",
            "build: {context: app, args: [A=1]}, depends_on: [base]",
        ),
        ("plain", "image: fixture"),
        ("extra", "build: app, profiles: [more]"),
    ]);
    let all = ["shop-base", "shop-web", "shop-extra"];
    let built = |options: &[&str]| {
        project.forget(&all);
        let output = project.build(options);
        let found: Vec<&str> = all
            .into_iter()
            .filter(|image| project.exists(image))
            .collect();
        (found, output)
    };
    assert_eq!(built(&[]).0, ["shop-base", "shop-web"]);
    assert_eq!(built(&["web"]).0, ["shop-web"]);
    assert_eq!(
        built(&["--with-dependencies", "web"]).0,
        ["shop-base", "shop-web"]
    );
    assert_eq!(built(&["extra"]).0, ["shop-extra"]);
    let (found, output) = built(&["plain"]);
    assert!(found.is_empty());
    assert!(output.contains("no services to build"), "{output}");
    let error = project.engine.error(&["compose", "build", "nothing"]).1;
    assert!(error.contains("no such service: nothing"), "{error}");

    let output = built(&["--build-arg", "A=2", "--build-arg", "B=3", "web"]).1;
    assert!(output.contains("Built shop-web"), "{output}");
    assert_eq!(project.labels("shop-web")["seen"], "2 3 ");
    assert!(built(&["web"]).1.contains("Using cache"));
    assert!(!built(&["--no-cache", "web"]).1.contains("Using cache"));
    assert_eq!(built(&["--quiet"]).1, "");
    // There is no registry for the base image here.
    let error = project
        .engine
        .error(&["compose", "build", "--pull", "web"])
        .1;
    assert!(error.contains("pull fixture"), "{error}");
    project.write(
        "compose.yaml",
        &[("web", "build: {context: app, pull: true}")],
    );
    let error = project.engine.error(&["compose", "build"]).1;
    assert!(error.contains("pull fixture"), "{error}");
}

#[test]
fn later_files_change_the_build() {
    let project = Project::new(&[(
        "web",
        r#"build: {context: app, args: {A: 1, B: 2}, labels: [a=1, b], tags: [a, b],
           secrets: [token, {source: token, target: x}], ssh: [default, a=/b],
           extra_hosts: ["h:1.1.1.1"], ulimits: {nofile: 1, nproc: 5}, no_cache: true}"#,
    )]);
    project.write(
        "more.yaml",
        &[(
            "web",
            r#"build: {args: [A=3, C=4], labels: {a: 2}, tags: [b, c], secrets: [file, token],
               ssh: {a: /c}, extra_hosts: {h: 2.2.2.2}, ulimits: {nofile: {soft: 1, hard: 2}},
               no_cache: false}"#,
        )],
    );
    let text = project
        .engine
        .ok(&["compose", "-f", "compose.yaml", "-f", "more.yaml", "config"]);
    let config: Value = serde_yaml_ng::from_str(&text).unwrap();
    let context = project.engine.path("app");
    assert_eq!(
        config["services"]["web"]["build"],
        json!({
            "context": context, "dockerfile": "Dockerfile",
            "args": {"A": "3", "B": "2", "C": "4"},
            "labels": {"a": "2", "b": ""},
            "tags": ["a", "b", "c"],
            "secrets": [{"source": "token"}, {"source": "token", "target": "x"}, {"source": "file"}],
            "ssh": ["a=/c", "default"],
            "extra_hosts": ["h=1.1.1.1", "h=2.2.2.2"],
            "ulimits": {"nofile": {"soft": 1, "hard": 2}, "nproc": 5},
        })
    );
}

#[test]
fn what_a_build_cannot_have_is_refused() {
    let project = Project::new(&[("web", "image: fixture")]);
    for (settings, expected) in [
        (
            "{dockerfile: a, dockerfile_inline: b}",
            "dockerfile and dockerfile_inline exclude each other",
        ),
        ("{secrets: [nope]}", r#"undefined secret "nope""#),
        ("{network: mine}", r#"unsupported network "mine""#),
        ("{privileged: true}", "privileged is not supported"),
        (
            "{additional_contexts: {a: b}}",
            "additional_contexts is not supported",
        ),
        (
            "{platforms: [linux/s390x]}",
            "this computer builds only for linux/",
        ),
        ("{ulimits: {nothing: 1}}", "nothing"),
        ("{extra_hosts: [h]}", "h"),
        ("{no: 1}", "unknown field `no`"),
        (
            r#""https://github.com/x/y.git""#,
            "builds only from folders",
        ),
        ("5", "expected a folder or a mapping"),
    ] {
        let error = project.refused(&format!("build: {settings}"));
        assert!(error.contains(expected), "{settings}: {error}");
    }
    for (secret, expected) in [
        (
            "token",
            r#"the variable "NOT_SET_ANYWHERE" of secret token is not set"#,
        ),
        ("file", "the file of secret file does not exist"),
    ] {
        let settings = format!("build: {{context: app, secrets: [{secret}]}}");
        project.write("compose.yaml", &[("web", &settings)]);
        let error = project.engine.error(&["compose", "build"]).1;
        assert!(error.contains(expected), "{error}");
    }
    // Only makes builds faster, or adds what nobody reads here.
    project.write(
        "compose.yaml",
        &[("web", "build: {context: app, cache_from: [a], sbom: true}")],
    );
    let output = project.build(&[]);
    assert!(output.contains("build.cache_from is ignored"), "{output}");
    assert!(output.contains("build.sbom is ignored"), "{output}");
}
