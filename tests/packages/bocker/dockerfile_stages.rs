//! Which stages of a Dockerfile a build runs, and files that their owner can't
//! read. The expected results come from `docker build` 29.10.2.
use std::{fs, process::Output};

mod build_fixture;
use build_fixture::*;

fn run(f: &Fixture, dockerfile: &str, options: &[&str]) -> Output {
    let context = f.path("context");
    fs::create_dir_all(&context).unwrap();
    fs::write(context.join("file"), "file").unwrap();
    fs::write(context.join("Dockerfile"), dockerfile).unwrap();
    let mut args = vec!["build", "-t", "stages:1"];
    args.extend(options);
    args.push(context.to_str().unwrap());
    f.run(&args, &[])
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn builds(f: &Fixture, dockerfile: &str, options: &[&str]) -> String {
    let output = run(f, dockerfile, options);
    let error = stderr(&output);
    assert!(output.status.success(), "{dockerfile}: {error}");
    error
}

fn refused(f: &Fixture, dockerfile: &str, options: &[&str], expected: &str) {
    let output = run(f, dockerfile, options);
    let error = stderr(&output);
    assert!(!output.status.success(), "{dockerfile}: it is built");
    assert!(error.contains(expected), "{dockerfile}: {error}");
}

/// A stage that can't be built.
const BAD: &str = "FROM tools:1 AS bad\nRUN exit 9\n";
const FAILED: &str = "RUN failed with exit status: 9";

#[test]
fn stages_that_the_target_does_not_need_are_skipped() {
    let f = Fixture::new();
    for lines in [
        "FROM tools:1\n",
        // The last stage before the instruction counts.
        "FROM tools:1 AS bad\nRUN : >/x\nFROM tools:1\nCOPY --from=BAD /x /x\n",
        // Only a stage that starts from `b` runs the trigger.
        "FROM tools:1 AS b\nONBUILD COPY --from=bad /x /x\n",
        // These are wrong, but only when they run.
        "FROM 127.0.0.1:1/missing:1 AS a\nFROM tools:1\n",
        "FROM tools:1 AS a\nCOPY missing /\nCOPY --chmod=zz file /\nFROM tools:1\n",
        "FROM tools:1 AS a\nSTOPSIGNAL foo\nEXPOSE foo\nENV A=${B!x}\nFROM tools:1\n",
        "FROM tools:1 AS a\nCOPY --from=later /x /\nFROM tools:1 AS later\n",
    ] {
        builds(&f, &format!("{BAD}{lines}"), &[]);
    }
    let dockerfile = format!("{BAD}FROM tools:1 AS t\nRUN :\n{BAD}");
    builds(&f, &dockerfile, &["--target", "T"]);
    // As in Docker, the last stage with the name is the target.
    let dockerfile = "FROM tools:1 AS t\nRUN : >/one\nFROM tools:1 AS t\nRUN : >/two\n";
    builds(&f, dockerfile, &["--target", "t"]);
    let files = f.layer("stages:1");
    assert!(files.contains_key("two") && !files.contains_key("one"));
    // An argument that only a skipped stage declares is no mistake.
    let dockerfile = "FROM tools:1 AS a\nARG X\nFROM tools:1\n";
    let error = builds(&f, dockerfile, &["--build-arg", "X=1"]);
    assert!(!error.contains("not consumed"), "{error}");
}

#[test]
fn stages_that_the_target_needs_are_built() {
    let f = Fixture::new();
    fs::create_dir(f.path("trigger")).unwrap();
    fs::write(
        f.path("trigger/Dockerfile"),
        "FROM tools:1\nONBUILD COPY --from=b /x /x\n",
    )
    .unwrap();
    f.ok(&[
        "build",
        "-t",
        "trigger:1",
        f.path("trigger").to_str().unwrap(),
    ]);
    for lines in [
        "FROM bad\n",
        "FROM tools:1\nCOPY --from=Bad /x /x\n",
        "FROM tools:1\nCOPY --from=0 /x /x\n",
        "FROM tools:1\nARG F=bad\nCOPY --from=$F /x /x\n",
        "FROM tools:1\nRUN --mount=type=bind,from=bad,target=/m :\n",
        "FROM tools:1 AS b\nONBUILD COPY --from=bad /x /x\nFROM b\n",
        "FROM bad AS b\nFROM tools:1 AS c\nCOPY --from=b /x /x\nFROM c\n",
        "FROM bad AS b\nFROM trigger:1\n",
    ] {
        refused(&f, &format!("{BAD}{lines}"), &[], FAILED);
    }
    refused(&f, &format!("ARG B=bad\n{BAD}FROM $B\n"), &[], FAILED);
    // A number counts the skipped stages too.
    let dockerfile = format!(
        "{BAD}FROM tools:1 AS b\nRUN echo b >/x\n{BAD}FROM trigger:1\nCOPY --from=1 /x /y\n"
    );
    builds(&f, &dockerfile, &[]);
    let files = f.layer("stages:1");
    assert_eq!(
        (text(&files, "x"), text(&files, "y")),
        ("b".into(), "b".into())
    );
}

#[test]
fn skipped_stages_need_the_right_form() {
    let f = Fixture::new();
    for (line, expected) in [
        ("FOO x", "unknown instruction: FOO"),
        ("COPY --foo=1 file /", "unsupported COPY option --foo=1"),
        ("COPY file", "COPY needs a source and destination"),
        ("LABEL x", "LABEL requires KEY=VALUE"),
        ("ONBUILD FROM x", "FROM isn't allowed as an ONBUILD trigger"),
        ("SHELL x", "Dockerfile:2: SHELL"),
        ("FROM a:b:c", "invalid image repository"),
        ("FROM a AS b c", "expected FROM image [AS stage]"),
        ("FROM $MISSING", "expected FROM image [AS stage]"),
    ] {
        refused(
            &f,
            &format!("FROM tools:1\n{line}\nFROM tools:1\n"),
            &[],
            expected,
        );
        let dockerfile = format!("FROM tools:1 AS t\nFROM tools:1\n{line}\n");
        let expected = expected.replace(":2:", ":3:");
        refused(&f, &dockerfile, &["--target", "t"], &expected);
    }
}

/// The mode and the owner of the files below `/r`, and the image's layer.
fn listed(f: &Fixture) -> String {
    let files = f.headers("stages:1").into_iter();
    files
        .filter_map(|(path, (mode, ..))| {
            let path = path.strip_prefix("r/")?.trim_end_matches('/');
            (!path.is_empty()).then(|| format!("{path}:{mode:o}"))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn files_that_their_owner_cannot_read_are_kept() {
    let f = Fixture::new();
    // The stand-in image has no `chmod`, `mkdir` or `ln`.
    let tools = f.path("programs");
    let mut dockerfile = String::from("FROM tools:1\n");
    for program in ["chmod", "mkdir", "ln"] {
        for file in program_files(&format!("/bin/{program}")) {
            let target = tools.join(file.strip_prefix("/").unwrap());
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(&file, &target).unwrap();
        }
    }
    for top in fs::read_dir(&tools).unwrap() {
        let name = top.unwrap().file_name().into_string().unwrap();
        dockerfile.push_str(&format!("COPY {name} /{name}\n"));
    }
    fs::write(tools.join("Dockerfile"), dockerfile).unwrap();
    f.ok(&["build", "-t", "programs:1", tools.to_str().unwrap()]);

    let closed = "FROM programs:1 AS a\n\
        RUN mkdir -p /r/d/e && echo f >/r/f && echo g >/r/d/g && ln /r/f /r/h && \
        chmod 000 /r/f /r/d/g /r/d/e /r/d\n";
    let dockerfile = format!("{closed}RUN echo z >/r/z\n");
    let error = builds(&f, &dockerfile, &[]);
    assert!(!error.contains("[Warning]"), "{error}");
    let expected = "d:0 d/e:0 d/g:0 f:0 h:0 z:644";
    assert_eq!(listed(&f), expected);
    let files = f.layer("stages:1");
    assert_eq!(
        (text(&files, "r/f"), text(&files, "r/d/g")),
        ("f".into(), "g".into())
    );
    // The steps come from the cache, and give the same files.
    f.ok(&["rmi", "stages:1"]);
    let error = builds(&f, &dockerfile, &[]);
    assert_eq!(error.matches("Using cache").count(), 2, "{error}");
    assert_eq!(listed(&f), expected);

    // Another stage takes them.
    let copies = "FROM programs:1\n\
        COPY --from=a /r /r\nCOPY --from=a /r/d /r/two\nCOPY --from=a /r/d/g /r/gg\n\
        COPY --from=a --chmod=640 /r/f /r/ff\nCOPY file /r/d/new/\nWORKDIR /r/d/w\n";
    builds(&f, &format!("{closed}{copies}"), &[]);
    assert_eq!(
        listed(&f),
        "d:0 d/e:0 d/g:0 d/new:755 d/new/file:644 d/w:755 f:0 ff:640 gg:0 h:0 \
         two:755 two/e:0 two/g:0"
    );
    assert_eq!(text(&f.layer("stages:1"), "r/two/g"), "g");
    // So does a mount, also of something in a closed folder.
    let mounts = "FROM programs:1\n\
        RUN --mount=from=a,source=/r/d/e,target=/m :\n\
        RUN --mount=from=a,source=/r/d,target=/m,rw chmod 700 /m /m/g && read x </m/g && \
        mkdir /r && echo $x >/r/x\n";
    builds(&f, &format!("{closed}{mounts}"), &[]);
    assert_eq!(text(&f.layer("stages:1"), "r/x"), "g");
}
