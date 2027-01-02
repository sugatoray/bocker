//! `bocker top` with the options of `ps`. Docker runs the `ps` of the host,
//! so most tests compare Bocker's own table with the output of `ps`.

mod stand_in;

use std::{
    fs,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

use stand_in::Engine;

/// A container whose workload is a shell of this test with one child.
struct Workload {
    engine: Engine,
    shell: Child,
    child: String,
}

impl Workload {
    fn start() -> Self {
        let engine = Engine::new();
        engine.start("worker");
        let mut shell = Command::new("/bin/sh")
            .args(["-c", "nice -n 5 sleep 60 & echo $!; wait"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut child = String::new();
        BufReader::new(shell.stdout.take().unwrap())
            .read_line(&mut child)
            .unwrap();
        let state = serde_json::json!({"status": "running", "pid": shell.id()});
        fs::write(engine.path("store/runtime/worker/state"), state.to_string()).unwrap();
        let child = child.trim().to_owned();
        Self {
            engine,
            shell,
            child,
        }
    }

    fn top(&self, options: &[&str]) -> Vec<String> {
        let args = [&["top", "worker"], options].concat();
        rows(&self.engine.ok(&args))
    }

    /// What `ps` prints for the same processes.
    fn ps(&self, options: &[&str]) -> Vec<String> {
        let pids = format!("-q{},{}", self.shell.id(), self.child);
        let result = Command::new("ps").args(options).arg(pids).output().unwrap();
        assert!(result.status.success(), "{options:?}: {result:?}");
        rows(&String::from_utf8(result.stdout).unwrap())
    }

    fn assert_as_in_ps(&self, options: &[&str]) {
        // The time goes on between the two, and `sh` may not have started
        // `nice`, and `nice` not `sleep`.
        for _ in 0..40 {
            if self.top(options) == self.ps(options) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(self.top(options), self.ps(options), "{options:?}");
    }
}

impl Drop for Workload {
    fn drop(&mut self) {
        let _ = Command::new("/bin/kill").arg(&self.child).status();
        let _ = self.shell.wait();
    }
}

/// The lines, with one space between the columns. Docker shows them so too.
fn rows(table: &str) -> Vec<String> {
    table
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

#[test]
fn the_usual_options_show_the_columns_of_ps() {
    let workload = Workload::start();
    assert_eq!(workload.top(&[]), workload.top(&["-ef"]));
    for options in [
        &["-ef"][..],
        &["aux"],
        &["u"],
        &["ax"],
        &["-e"],
        &["-el"],
        &["-elf"],
        &["-l", "-y"],
        &["-eF"],
        &["-ej"],
        &["-ejf"],
        &["j"],
        &["lax"],
        &["auxww"],
    ] {
        workload.assert_as_in_ps(options);
    }
    assert_eq!(
        workload.top(&["-aux"])[0],
        "USER PID %CPU %MEM VSZ RSS TTY STAT START TIME COMMAND"
    );
}

#[test]
fn columns_have_the_names_and_values_of_ps() {
    let workload = Workload::start();
    for columns in [
        "pid,user,comm",
        "pid,uid,ruser,euser,uname,group,gid,rgroup,egroup",
        "pid,ppid,pgid,sid,sess,tpgid,nlwp,lwp",
        "pid,vsz,rss,sz,%mem,pmem",
        "pid,%cpu,pcpu,c,time,cputime,bsdtime",
        "pid,start,lstart,start_time,stime,etime,etimes",
        "pid,stat,state,s,f,ni,nice,pri,psr,cls,rtprio,wchan",
        "pid,tty,tt,tname,cgroup",
        "pid,ucmd,ucomm,fname,args",
        "pid,user:3,command",
        "pid=ID,args=",
    ] {
        workload.assert_as_in_ps(&["-o", columns]);
    }
    for options in [
        &["-eo", "pid,args"][..],
        &["-o", "pid", "-o", "ppid"],
        &["-opid,comm"],
        &["axo", "pid,comm"],
        &["--format", "pid,comm"],
        &["--format=pid,comm"],
    ] {
        workload.assert_as_in_ps(options);
    }
}

#[test]
fn a_tree_shows_the_children_below_their_parents() {
    let workload = Workload::start();
    for options in [
        &["axf"][..],
        &["-e", "--forest"],
        &["-ef", "f", "--sort=-pid"],
    ] {
        let rows = workload.top(options);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(!rows[1].contains("\\_"), "{rows:?}");
        assert!(rows[2].contains(" \\_ "), "{rows:?}");
        assert!(rows[2].contains(&workload.child), "{rows:?}");
    }
}

#[test]
fn sort_orders_the_processes() {
    let workload = Workload::start();
    let (shell, child) = (workload.shell.id().to_string(), &workload.child);
    for (options, first) in [
        (&["aux", "--sort=ni"][..], &shell),
        (&["aux", "--sort=-ni"], child),
        (&["aux", "--sort", "-ni,pid"], child),
        (&["-o", "pid,comm", "--sort=+ni"], &shell),
    ] {
        let rows = workload.top(options);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(
            rows[1].split(' ').any(|cell| cell == first),
            "{options:?}: {rows:?}"
        );
    }
}

/// Docker needs the process ID to find the container's processes in the
/// output of `ps`. Bocker knows them, so the column is optional.
#[test]
fn the_process_id_is_optional() {
    let workload = Workload::start();
    let rows = workload.top(&["-o", "ni"]);
    assert_eq!(rows[0], "NI");
    assert_eq!(rows.len(), 3, "{rows:?}");
}

#[test]
fn wrong_options_are_refused() {
    let workload = Workload::start();
    for (options, message) in [
        (
            &["-o", "pid,bogus"][..],
            "unknown user-defined format specifier \"bogus\"",
        ),
        (&["-eo"], "format specification must follow -o"),
        (&["aux", "-o", "pid"], "conflicting format options"),
        (&["-ef", "u"], "conflicting format options"),
        (&["aux", "--sort=bogus"], "unknown sort specifier"),
        (&["-C", "sleep"], "unsupported option -C"),
        (&["auxe"], "unsupported option e"),
        (&["--bogus"], "unsupported option --bogus"),
    ] {
        let args = [&["top", "worker"], options].concat();
        let (status, error) = workload.engine.error(&args);
        assert_eq!(status, 1, "{options:?}");
        assert!(error.contains(message), "{options:?}: {error}");
    }
}
