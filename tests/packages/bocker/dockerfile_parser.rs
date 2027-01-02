//! What the Dockerfile parser reads as Docker does: heredocs, the `escape`
//! directive, continued lines and `MAINTAINER`. Every expected result here
//! comes from `docker build` 29.10.2 with the same Dockerfile.
use std::fs;

use serde_json::Value;

mod build_fixture;
use build_fixture::*;

/// Builds `dockerfile` with a context that holds the file `ctx`.
fn build(f: &Fixture, tag: &str, dockerfile: &str) {
    f.ok(&["build", "-t", tag, &context(f, dockerfile)]);
}

fn refused(f: &Fixture, dockerfile: &str) -> String {
    f.fails(&["build", "-t", "refused:1", &context(f, dockerfile)])
}

fn context(f: &Fixture, dockerfile: &str) -> String {
    let context = f.path("context");
    fs::create_dir_all(&context).unwrap();
    fs::write(context.join("ctx"), "ctx\n").unwrap();
    fs::write(context.join("Dockerfile"), dockerfile).unwrap();
    context.to_str().unwrap().to_owned()
}

fn raw(files: &std::collections::BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8(
        files
            .get(name)
            .unwrap_or_else(|| panic!("{name} not in layer: {:?}", files.keys()))
            .clone(),
    )
    .unwrap()
}

fn inspected(f: &Fixture, image: &str) -> Value {
    let images: Value = serde_json::from_str(&f.ok(&["image", "inspect", image])).unwrap();
    images[0].clone()
}

#[test]
fn copy_and_add_write_heredocs() {
    let f = Fixture::new();
    build(
        &f,
        "app:1",
        r#"# syntax=docker/dockerfile:1
FROM tools:1
ARG A=aval
ENV E="e val"
COPY <<EOF /r/plain
  a=$A e=${E} u=$UNSET d=${UNSET:-def} esc=\$A bs=\\ q="x $A" 's $A' \n `t` ${U:-"q r"} \
next #c $ $1
# not a comment

'
EOF
COPY <<"EOF" /r/quoted
$A \$A "q"
EOF
COPY <<E"O"F /r/part
$A
EOF
COPY <<-EOF /r/chomp
		two tabs
	  tab sp $A
	EOF
COPY <<a.txt <<b.txt ctx /r/dir/
in a
a.txt
in b
b.txt
COPY --chown=5:6 --chmod=640 <<x /r/own
own
 x
x 
x
ADD <<x /r/added
added
x
COPY <<x /r/empty
x
WORKDIR /w
COPY <<named .
in the working directory
named
COPY <<E$OF /r/dollar
x
E$OF
"#,
    );
    let files = f.layer("app:1");
    assert_eq!(
        raw(&files, "r/plain"),
        "  a=aval e=e val u= d=def esc=$A bs=\\ q=\"x aval\" 's aval' n `t` \"q r\" \n\
         next #c $ \n# not a comment\n\n'\n"
    );
    assert_eq!(raw(&files, "r/quoted"), "$A \\$A \"q\"\n");
    assert_eq!(raw(&files, "r/part"), "$A\n");
    assert_eq!(raw(&files, "r/chomp"), "two tabs\n  tab sp aval\n");
    assert_eq!(raw(&files, "r/dir/a.txt"), "in a\n");
    assert_eq!(raw(&files, "r/dir/b.txt"), "in b\n");
    assert_eq!(raw(&files, "r/dir/ctx"), "ctx\n");
    assert_eq!(raw(&files, "r/own"), "own\n x\nx \n");
    assert_eq!(raw(&files, "r/added"), "added\n");
    assert_eq!(raw(&files, "r/empty"), "");
    assert_eq!(raw(&files, "w/named"), "in the working directory\n");
    assert_eq!(raw(&files, "r/dollar"), "x\n");
    let headers = f.headers("app:1");
    assert_eq!(headers["r/plain"], (0o644, 0, 0));
    assert_eq!(headers["r/own"], (0o640, 5, 6));
}

#[test]
fn run_takes_heredocs() {
    let f = Fixture::new();
    build(
        &f,
        "app:1",
        r#"FROM tools:1
ARG A=aval
RUN <<EOF
echo "run $A" > /run
echo two \
 three >> /run
EOF
RUN <<-EOF
	#!/bin/sh
	echo "$0 $A" > /shebang
EOF
RUN read -r a <<ONE ; read -r b <<-'TWO' ; echo "$a|$b" > /both
one $A
ONE
	two $A
	TWO
RUN read -r a 3<<EOF <&3; echo "$a" > /descriptor
three
EOF
RUN [ -e /run ] && echo ok > /bracket
RUN --mount=type=tmpfs,target=/t <<EOF
echo x > /t/x && echo ok > /mounted
EOF
RUN echo $((1<<2)) "<<EOF" > /shift
"#,
    );
    let files = f.layer("app:1");
    assert_eq!(raw(&files, "run"), "run aval\ntwo three\n");
    assert_eq!(raw(&files, "shebang"), "/dev/pipes/EOF aval\n");
    assert_eq!(raw(&files, "both"), "one aval|two $A\n");
    assert_eq!(raw(&files, "descriptor"), "three\n");
    assert_eq!(raw(&files, "mounted"), "ok\n");
    // Not a command in the JSON form.
    assert_eq!(raw(&files, "bracket"), "ok\n");
    assert_eq!(raw(&files, "shift"), "4 <<EOF\n");
    assert!(!files.keys().any(|name| name.starts_with("dev")));
    let history = f.ok(&[
        "history",
        "--no-trunc",
        "--format",
        "{{.CreatedBy}}",
        "app:1",
    ]);
    assert!(history.contains("echo \"run $A\" > /run"), "{history}");

    // The shell runs the script as one command, so a failure can go on, as
    // in Docker, unless the shell is told to stop.
    let error = refused(
        &f,
        "FROM tools:1\nSHELL [\"/bin/sh\", \"-e\", \"-c\"]\nRUN <<EOF\nfalse\necho no\nEOF\n",
    );
    assert!(error.contains("RUN failed"), "{error}");
}

#[test]
fn heredoc_content_is_part_of_the_cache_key() {
    let f = Fixture::new();
    let mut ids = Vec::new();
    for (text, arg) in [("one", "1"), ("two", "1"), ("two", "2"), ("two", "2")] {
        build(
            &f,
            "app:1",
            &format!(
                "FROM tools:1\nENV V={arg}\nCOPY <<EOF /x\n{text} $V\nEOF\nRUN <<EOF\necho {text} > /y\nEOF\n"
            ),
        );
        let files = f.layer("app:1");
        assert_eq!(raw(&files, "x"), format!("{text} {arg}\n"));
        assert_eq!(raw(&files, "y"), format!("{text}\n"));
        ids.push(inspected(&f, "app:1")["Id"].clone());
    }
    assert_eq!(ids[2], ids[3], "nothing changed");
}

#[test]
fn onbuild_keeps_heredocs_for_the_child_build() {
    let f = Fixture::new();
    build(
        &f,
        "parent:1",
        "FROM tools:1\nENV A=parent\nONBUILD COPY <<EOF /on\na $A\nEOF\nONBUILD RUN <<EOF\necho x > /onrun\nEOF\n",
    );
    assert_eq!(
        inspected(&f, "parent:1")["Config"]["OnBuild"],
        serde_json::json!([
            "COPY <<EOF /on\na $A\nEOF",
            "RUN <<EOF\necho x > /onrun\nEOF"
        ])
    );
    build(&f, "child:1", "FROM parent:1\n");
    let files = f.layer("child:1");
    assert_eq!(raw(&files, "on"), "a parent\n");
    assert_eq!(raw(&files, "onrun"), "x\n");
}

#[test]
fn the_escape_directive_changes_the_escape_character() {
    let f = Fixture::new();
    build(
        &f,
        "app:1",
        r#"# syntax=docker/dockerfile:1
# escape=`
# comment
FROM tools:1
RUN echo a`
  b > /a
RUN echo c`

   # comment
   d > /d
ENV X=a`$b Y=\$b Z="q`"q" W='`$b\'
RUN echo "$X,$Y,$Z,$W" > /env
COPY <<EOF /heredoc
\$X `$X \
EOF
RUN echo done > /done`
"#,
    );
    let files = f.layer("app:1");
    assert_eq!(raw(&files, "a"), "a b\n");
    assert_eq!(raw(&files, "d"), "c d\n");
    assert_eq!(
        f.env("app:1"),
        ["X=a$b", "Y=\\", "Z=q\"q", "W=`$b\\"].map(str::to_owned)
    );
    // A heredoc keeps the backslash as its escape character.
    assert_eq!(raw(&files, "heredoc"), "$X `a$b \n");
    assert_eq!(raw(&files, "done"), "done\n");

    // A comment or an empty line before it makes it a comment.
    for before in ["# comment\n", "\n", "# other=1\n"] {
        build(
            &f,
            "app:1",
            &format!("{before}# escape=`\nFROM tools:1\nRUN echo a\\\nb > /a\n"),
        );
        assert_eq!(raw(&f.layer("app:1"), "a"), "ab\n");
    }
    build(
        &f,
        "app:1",
        " #ESCAPE = `\nFROM tools:1\nRUN echo a`\nb > /a\n",
    );
    assert_eq!(raw(&f.layer("app:1"), "a"), "ab\n");

    let error = refused(&f, "# escape=x\nFROM tools:1\n");
    assert!(
        error.contains("invalid escape token 'x' does not match ` or \\"),
        "{error}"
    );
    let error = refused(&f, "# escape=`\n# escape=`\nFROM tools:1\n");
    assert!(
        error.contains("only one escape parser directive can be used"),
        "{error}"
    );
}

#[test]
fn continued_lines_join_as_in_docker() {
    let f = Fixture::new();
    build(
        &f,
        "app:1",
        "FROM tools:1\nRUN echo foo\\\nbar\\  \n  'x  \\\n  # comment\n  y' > /a\nRUN echo 'b\\\\' > /b\n",
    );
    let files = f.layer("app:1");
    assert_eq!(raw(&files, "a"), "foobar x    y\n");
    // Two escape characters do not continue the line.
    assert!(raw(&files, "b").starts_with("b\\"));
}

#[test]
fn maintainer_sets_the_author() {
    let f = Fixture::new();
    let dir = context(
        &f,
        "FROM tools:1\nMAINTAINER One\nmaintainer Jane \"D\" $Q   <jane@x.y>  \nCOPY ctx /ctx\n",
    );
    let result = f.run(&["build", "-t", "app:1", &dir], &[]);
    let error = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(result.status.success(), "{error}");
    assert!(
        error.contains("[Warning] MAINTAINER is deprecated"),
        "{error}"
    );
    assert_eq!(
        inspected(&f, "app:1")["Author"],
        "Jane \"D\" $Q   <jane@x.y>"
    );
    let history = f.ok(&[
        "history",
        "--no-trunc",
        "--format",
        "{{.CreatedBy}}",
        "app:1",
    ]);
    assert!(history.contains("MAINTAINER One"), "{history}");
    let error = refused(&f, "FROM tools:1\nMAINTAINER\n");
    assert!(error.contains("line 2: MAINTAINER requires"), "{error}");
}

#[test]
fn mistakes_are_found_before_anything_runs() {
    let f = Fixture::new();
    for (dockerfile, expected) in [
        (
            "FROM tools:1\nRUN echo ran >&2\nCOPY <<EOF /x\nfoo\n",
            "line 3: unterminated heredoc",
        ),
        (
            "FROM tools:1\nRUN echo ran >&2\nFOO bar\n",
            "line 3: unknown instruction: FOO",
        ),
        (
            "FROM tools:1\nRUN echo ran >&2\nCOPY ctx <<EOF\na\nEOF\n",
            "line 3: COPY cannot accept a heredoc as a destination",
        ),
        // JSON arguments have no heredocs.
        (
            "FROM tools:1\nRUN echo ran >&2\nCOPY [\"<<EOF\", \"/j\"]\na b\nEOF\n",
            "line 4: unknown instruction: a",
        ),
    ] {
        let error = refused(&f, dockerfile);
        assert!(error.contains(expected), "{dockerfile}: {error}");
        assert!(!error.contains("ran\n"), "{error}");
    }
    let error = refused(&f, "FROM tools:1\nCOPY <<EOF /x\n${N:?bad thing}\nEOF\n");
    assert!(error.contains("N: bad thing"), "{error}");
}

/// Docker takes `CMD` and `ENTRYPOINT` without arguments.
#[test]
fn cmd_and_entrypoint_can_be_empty() {
    let f = Fixture::new();
    build(&f, "app:1", "FROM tools:1\nCMD\nENTRYPOINT\n");
    let config = inspected(&f, "app:1")["Config"].clone();
    let empty = serde_json::json!(["/bin/sh", "-c", ""]);
    assert_eq!(config["Cmd"], empty);
    assert_eq!(config["Entrypoint"], empty);
}
