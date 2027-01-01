//! `--format` and `-f`: the text that templates print. The expected text is
//! what Docker 29.10.2 prints for the same template.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};

fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bocker"))
        .env("BOCKER_HOME", home)
        .args(args)
        .output()
        .unwrap()
}

/// The output of a command that must succeed.
fn output(home: &Path, args: &[&str]) -> String {
    let result = cli(home, args);
    assert!(
        result.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

/// The status, stdout and stderr of a command.
fn outcome(home: &Path, args: &[&str]) -> (i32, String, String) {
    let result = cli(home, args);
    (
        result.status.code().unwrap(),
        String::from_utf8(result.stdout).unwrap(),
        String::from_utf8(result.stderr).unwrap(),
    )
}

/// A store with the container `box` of the image `sample:one`, and the
/// volumes `data` and `plain`.
fn store(root: &Path) -> PathBuf {
    let home = root.join("store");
    let archive = root.join("rootfs.tar");
    let mut tar = tar::Builder::new(fs::File::create(&archive).unwrap());
    let mut header = tar::Header::new_gnu();
    header.set_size(5);
    header.set_mode(0o644);
    header.set_cksum();
    tar.append_data(&mut header, "file", &b"hello"[..]).unwrap();
    tar.finish().unwrap();
    let archive = archive.to_str().unwrap();
    output(&home, &["import", archive, "sample:one"]);
    output(
        &home,
        &[
            "create",
            "--name",
            "box",
            "--label",
            "b=2",
            "--label",
            "a=1",
            "sample:one",
            "sh",
            "-c",
            "x",
        ],
    );
    output(&home, &["volume", "create", "--label", "a=b", "data"]);
    output(&home, &["volume", "create", "plain"]);
    home
}

#[test]
fn lists_and_maps_print_as_in_go() {
    let root = tempfile::tempdir().unwrap();
    let home = store(root.path());
    for (format, expected) in [
        ("{{.Config.Cmd}}", "[sh -c x]"),
        ("{{.Config.Labels}}", "map[a:1 b:2]"),
        ("{{- .Config.Cmd -}} end", "[sh -c x]end"),
        ("{{.Mounts}}", "[]"),
        ("{{.Config.Entrypoint}}", "[]"),
        (
            "{{print .Config.Labels .Config.Cmd}}",
            "map[a:1 b:2] [sh -c x]",
        ),
        ("{{println .Config.Cmd}}", "[sh -c x]\n"),
        (
            r#"{{printf "%v|%s|%q|%d%%" .Config.Labels .Config.Cmd .Config.Cmd 3}}"#,
            r#"map[a:1 b:2]|[sh -c x]|["sh" "-c" "x"]|3%"#,
        ),
        (r#"{{split "a b" " "}}"#, "[a b]"),
        (
            "{{with .Config.Cmd}}{{.}}{{end}}{{$x := .Config.Cmd}}{{$x}}{{/* c */}}",
            "[sh -c x][sh -c x]",
        ),
        // Quotes and comments can hold the end of an action.
        (
            r#"{{"}}"}}{{/* }} */}}{{`a"`}}{{if .Name}}y{{end}}"#,
            "}}a\"y",
        ),
        // What takes a list still gets a list.
        (
            r#"{{range .Config.Cmd}}{{.}};{{end}}{{join .Config.Cmd ","}} {{index .Config.Cmd 0}} {{len .Config.Cmd}}{{len .Config.Labels}} {{json .Config.Cmd}} {{.Config.Cmd | json}}"#,
            r#"sh;-c;x;sh,-c,x sh 32 ["sh","-c","x"] ["sh","-c","x"]"#,
        ),
        // `inspect` leaves escapes alone, unlike the lists.
        (r"{{.Name}}\t{{.Config.Tty}}\n", r"/box\tfalse\n"),
    ] {
        assert_eq!(
            output(&home, &["inspect", "-f", format, "box"]),
            format!("{expected}\n"),
            "{format}"
        );
    }
}

#[test]
fn every_list_turns_escapes_into_tabs_and_line_ends() {
    let root = tempfile::tempdir().unwrap();
    let home = store(root.path());
    for (args, expected) in [
        (
            &["volume", "ls", "--format", r"{{.Name}}\t{{.Driver}}\n-"][..],
            "data\tlocal\n-\nplain\tlocal\n-\n",
        ),
        (
            &[
                "network",
                "ls",
                "-f",
                "name=host",
                "--format",
                r"{{.Name}}\t{{.Driver}}\n-",
            ],
            "host\thost\n-\n",
        ),
        (
            &["images", "--format", r"{{.Repository}}\t{{.Tag}}\n-"],
            "sample\tone\n-\n",
        ),
        (
            &["history", "--format", r"{{.Size}}\tx\n-", "sample:one"],
            "5B\tx\n-\n",
        ),
        (
            &["ps", "-a", "--format", r"{{.Names}}\t{{.State}}\n-"],
            "box\tcreated\n-\n",
        ),
        (
            &[
                "stats",
                "-a",
                "--no-stream",
                "--format",
                r"{{.Name}}\t{{.CPUPerc}}\n-",
            ],
            "box\t0.00%\n-\n",
        ),
        (
            &["system", "df", "--format", r"{{.Type}}\t{{.TotalCount}}\n-"],
            "Images\t1\n-\nContainers\t1\n-\nLocal Volumes\t2\n-\nBuild Cache\t0\n-\n",
        ),
        // Only these two escapes, also in an action, and no outer spaces.
        (
            &[
                "volume",
                "ls",
                "-f",
                "name=data",
                "--format",
                r#"  {{.Name}}{{"\t"}}a\rb  "#,
            ],
            "data\ta\\rb\n",
        ),
    ] {
        assert_eq!(output(&home, args), expected, "{args:?}");
    }
}

#[test]
fn tables_have_dockers_columns() {
    let root = tempfile::tempdir().unwrap();
    let home = store(root.path());
    let volumes = |format: &str| output(&home, &["volume", "ls", "--format", format]);
    let table = "DRIVER    VOLUME NAME\nlocal     data\nlocal     plain\n";
    for format in ["table", "", r"table {{.Driver}}\t{{.Name}}"] {
        assert_eq!(volumes(format), table, "{format:?}");
    }
    assert_eq!(volumes("table{{.Name}}"), "VOLUME NAME\ndata\nplain\n");
    assert_eq!(
        volumes(r"table {{.Name}}\t{{.Driver}}\t"),
        "VOLUME NAME   DRIVER    \ndata          local     \nplain         local     \n"
    );
    // A line without the column ends it, so the next lines align anew.
    assert_eq!(
        volumes(r"table {{.Name}}\t{{.Driver}}\n-"),
        "VOLUME NAME   DRIVER\n-\ndata      local\n-\nplain     local\n-\n"
    );
    assert_eq!(
        output(
            &home,
            &["ps", "-a", "--format", r"table{{.Names}}\t{{.State}}"]
        ),
        "NAMES     STATE\nbox       created\n"
    );
    for args in [
        &["network", "ls"][..],
        &["images"],
        &["stats", "-a", "--no-stream"],
        &["ps", "-a"],
    ] {
        let empty = output(&home, &[args, &["--format", ""]].concat());
        assert_eq!(
            empty,
            output(&home, &[args, &["--format", "table"]].concat())
        );
        assert!(empty.lines().count() > 1, "{args:?}: {empty}");
    }
}

#[test]
fn volume_and_network_inspect_take_a_template() {
    let root = tempfile::tempdir().unwrap();
    let home = store(root.path());
    let subnet = ["network", "create", "--subnet", "10.9.0.0/24", "net"];
    let id = output(&home, &subnet);
    for (kind, name, format, expected) in [
        ("volume", "data", "{{.Name}} {{.Labels}}", "data map[a:b]"),
        ("volume", "plain", "{{.Labels}}{{.Options}}", "map[]map[]"),
        (
            "volume",
            "data",
            "{{.Labels.a}}{{.Labels.zz}}",
            "b<no value>",
        ),
        ("volume", "data", r"{{.Name}}\t{{.Driver}}", r"data\tlocal"),
        ("network", "net", "{{.Id}}", id.trim()),
        ("network", "net", "{{.ID}}", id.trim()),
        ("network", "net", "{{.Labels}}{{.Containers}}", "map[]map[]"),
        (
            "network",
            "net",
            "{{range .IPAM.Config}}{{.Subnet}} {{.Gateway}}{{end}}",
            "10.9.0.0/24 10.9.0.1",
        ),
        (
            "network",
            "net",
            "{{(index .IPAM.Config 0).Subnet}} {{.Internal}}",
            "10.9.0.0/24 false",
        ),
        ("network", "host", "{{.IPAM.Config}}", "[]"),
    ] {
        for flag in ["-f", "--format"] {
            assert_eq!(
                output(&home, &[kind, "inspect", flag, format, name]),
                format!("{expected}\n"),
                "{kind} {format}"
            );
        }
    }
    assert_eq!(
        output(
            &home,
            &["volume", "inspect", "-f", "{{.Name}}", "plain", "data"]
        ),
        "plain\ndata\n"
    );
    for (kind, name) in [("volume", "data"), ("network", "net")] {
        let pretty = output(&home, &[kind, "inspect", name]);
        let compact = output(&home, &[kind, "inspect", "-f", "json", name]);
        assert!(pretty.starts_with("[\n    {\n        \""), "{pretty}");
        assert_eq!(compact.lines().count(), 1, "{compact}");
        let [pretty, compact] =
            [pretty, compact].map(|text| serde_json::from_str::<Value>(&text).unwrap());
        assert_eq!(pretty, compact);
        assert_eq!(pretty[0]["Name"], json!(name));
        // `.ID` is only for templates.
        assert!(pretty[0].get("ID").is_none());
    }
    assert_eq!(
        output(&home, &["network", "inspect", "-v", "net"]),
        output(&home, &["network", "inspect", "net"])
    );
}

#[test]
fn inspect_of_an_unknown_name_prints_an_empty_list_first() {
    let root = tempfile::tempdir().unwrap();
    let home = store(root.path());
    for (kind, name, errors) in [
        (
            "volume",
            "data",
            ["get nope: no such volume", "get nah: no such volume"],
        ),
        (
            "network",
            "host",
            ["network nope not found", "network nah not found"],
        ),
    ] {
        let [first, second] = errors.map(|error| format!("bocker: {error}\n"));
        assert_eq!(
            outcome(&home, &[kind, "inspect", "nope", "nah"]),
            (1, "[]\n".into(), format!("{first}{second}"))
        );
        assert_eq!(
            outcome(&home, &[kind, "inspect", "-f", "json", "nope"]),
            (1, "[]\n".into(), first.clone())
        );
        let (status, found, error) = outcome(&home, &[kind, "inspect", "nope", name]);
        let found: Value = serde_json::from_str(&found).unwrap();
        assert_eq!(found.as_array().unwrap().len(), 1);
        assert_eq!((status, error), (1, first.clone()));
        assert_eq!(
            outcome(&home, &[kind, "inspect", "-f", "{{.Name}}", "nope", name]),
            (1, format!("{name}\n"), first.clone())
        );
        // With nothing to print, Docker ends the line that it has not begun.
        assert_eq!(
            outcome(&home, &[kind, "inspect", "-f", "{{.Name}}", "nope"]),
            (1, "\n".into(), first)
        );
        let (status, text, error) = outcome(&home, &[kind, "inspect", "-f", "{{.Nope}}", name]);
        assert_eq!((status, text.as_str()), (1, "\n"));
        assert!(error.contains("no field Nope"), "{error}");
        let (status, text, error) = outcome(&home, &[kind, "inspect", "-f", "{{", name]);
        assert_eq!((status, text.as_str()), (64, ""));
        assert!(error.contains("template parsing error"), "{error}");
    }
}

#[test]
fn events_print_attributes_and_leave_escapes_alone() {
    let root = tempfile::tempdir().unwrap();
    let home = store(root.path());
    let events = |format: &str| {
        let args = [
            "events",
            "--since",
            "1h",
            "--until",
            "0s",
            "-f",
            "type=container",
            "--format",
            format,
        ];
        output(&home, &args)
    };
    assert_eq!(events(r"{{.Type}}\t{{.Action}}"), "container\\tcreate\n");
    let attributes = events("{{.Actor.Attributes}}");
    assert!(
        attributes.starts_with("map[a:1 b:2 image:sample:one"),
        "{attributes}"
    );
    // An event without the attribute does not end the stream.
    assert_eq!(events("{{.Actor.Attributes.zz}}"), "<no value>\n");
}
