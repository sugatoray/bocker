//! A store with a small image, and a stand-in for youki that runs a
//! `/bin/sh` command on this computer instead of in a container. Other
//! containers run until they are stopped. Suites include it with `mod`.
#![allow(dead_code)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::Value;

const RUNTIME: &str = r#"#!/bin/sh
set -eu
# In one step, so that nobody reads half a file.
set_state() {
  printf '{"status":"%s"}\n' "$2" > "$root/$1/state.$$"
  /bin/mv -f "$root/$1/state.$$" "$root/$1/state"
}
SHELL_COMMAND='import json, sys
p = json.load(open(sys.argv[1]))
sys.exit(0 if p.get("process", p)["args"][:1] == ["/bin/sh"] else 1)'
RUN_PROCESS='import json, os, sys
p = json.load(open(sys.argv[1]))
p = p.get("process", p)
env = dict(e.split("=", 1) for e in p.get("env", []))
os.path.isdir(p.get("cwd", "")) and os.chdir(p["cwd"])
os.execve(p["args"][0], p["args"], env)'
# Ends as youki does if it can't start the program or use the folder. On the
# standard error its messages are text, and in a log JSON.
CHECK='import json, os, sys
p = json.load(open(sys.argv[1]))
p = p.get("process", p)
program = p["args"][0]
found = [f for f in (sys.argv[2] + program, program) if os.path.isabs(program) and os.path.exists(f)]
why = None
if p.get("cwd") == "/no-folder":
    why = "failed to unix syscall: ENOENT: No such file or directory"
elif not found:
    why = f"executable {program!r} not found in $PATH"
elif found[0] == program and (os.path.isdir(program) or not os.access(program, os.X_OK)):
    why = f"executable {program!r} at path {program!r} does not have correct permissions"
if why:
    last = "error in executing command: failed to create container: " + why
    if sys.argv[3]:
        first = "failed to chdir, e=ENOENT" if "ENOENT" in why else "failed: " + why
        with open(sys.argv[3], "a") as log:
            for msg in (first, last):
                log.write(json.dumps({"level": "error", "msg": msg}) + "\n")
    else:
        print("ERROR youki: " + last, file=sys.stderr)
    sys.exit(255)'
# As youki does: leaves the process running.
RUN_DETACHED='import json, os, pty, socket, sys
p = json.load(open(sys.argv[1]))
if p["terminal"]:
    master, slave = pty.openpty()
    with socket.socket(socket.AF_UNIX) as console:
        console.connect(sys.argv[3])
        socket.send_fds(console, [b"/dev/ptmx"], [master])
pid = os.fork()
if pid:
    open(sys.argv[2], "w").write(str(pid))
    sys.exit(0)
if p["terminal"]:
    os.close(master)
    os.login_tty(slave)
os.chdir(p["cwd"] if os.path.isdir(p["cwd"]) else "/")
os.execve(p["args"][0], p["args"], dict(e.split("=", 1) for e in p["env"]))'
[ "$1" = "--root" ]
root=$2
shift 2
# Where the runtime writes its messages.
log=
if [ "$1" = "--log" ]; then
  log=$2
  shift 4
fi
command=$1
shift
# Replaces the state of a container in one step, as youki does.
set_state() {
  printf '{"status":"%s"}\n' "$2" > "$root/$1/state.$$"
  /bin/mv "$root/$1/state.$$" "$root/$1/state"
}
case "$command" in
  state) /bin/cat "$root/$1/state" ;;
  kill) set_state "$1" stopped ;;
  delete) /bin/rm -rf "$root/$1" ;;
  run)
    next=
    pid_file=
    bundle=
    for name in "$@"; do
      case "$next" in --pid-file) pid_file=$name ;; --bundle) bundle=$name ;; esac
      next=$name
    done
    /usr/bin/python3 -c "$CHECK" "$bundle/config.json" "$bundle/rootfs" ""
    /bin/mkdir -p "$root/$name"
    set_state "$name" running
    printf '%s\n' "$$" > "$pid_file"
    if /usr/bin/python3 -c "$SHELL_COMMAND" "$bundle/config.json"; then
      set +e
      /usr/bin/python3 -c "$RUN_PROCESS" "$bundle/config.json"
      code=$?
      set_state "$name" stopped
      exit $code
    fi
    while [ -f "$root/$name/state" ] && [ "$(/bin/cat "$root/$name/state")" != '{"status":"stopped"}' ]; do
      /bin/sleep 0.02
    done ;;
  exec)
    # exec --process FILE [--detach --pid-file FILE [--console-socket FILE]] NAME
    process=$2
    for name in "$@"; do :; done
    /bin/cp "$process" "$root/$name/exec.json"
    /usr/bin/python3 -c "$CHECK" "$process" "" "$log"
    if [ "$3" = "--detach" ]; then
      exec /usr/bin/python3 -c "$RUN_DETACHED" "$root/$name/exec.json" "$5" "${7:-}"
    fi
    exec /usr/bin/python3 -c "$RUN_PROCESS" "$process" ;;
  *) exit 99 ;;
esac
"#;

pub struct Engine {
    root: tempfile::TempDir,
}

impl Engine {
    pub fn new() -> Self {
        // On the binary's filesystem, because a hard link, unlike a copy,
        // can't be "busy" when another test starts a process.
        let source = Path::new(env!("CARGO_BIN_EXE_bocker"));
        let root = tempfile::tempdir_in(source.parent().unwrap()).unwrap();
        fs::hard_link(source, root.path().join("bocker")).unwrap();
        let runtime = root.path().join("youki");
        fs::write(&runtime, RUNTIME).unwrap();
        fs::set_permissions(runtime, fs::Permissions::from_mode(0o700)).unwrap();
        let engine = Self { root };
        let context = engine.context();
        fs::create_dir(&context).unwrap();
        fs::write(
            context.join("Dockerfile"),
            "FROM scratch\nCOPY payload /payload\nENV FROM_IMAGE=yes\nCMD [\"/payload\"]\n",
        )
        .unwrap();
        fs::write(context.join("payload"), b"fixture").unwrap();
        engine.ok(&["build", "-t", "fixture", context.to_str().unwrap()]);
        engine
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// The folder of the image's Dockerfile.
    pub fn context(&self) -> PathBuf {
        self.path("context")
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.path("bocker"));
        command
            .args(args)
            .current_dir(self.root.path())
            .env("BOCKER_HOME", self.path("store"))
            .env("PATH", "/no-external-container-engine");
        command
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    pub fn ok(&self, args: &[&str]) -> String {
        let result = self.run(args);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    }

    /// Runs a command that must fail, and returns its exit status and error.
    pub fn error(&self, args: &[&str]) -> (i32, String) {
        let result = self.run(args);
        assert!(!result.status.success(), "{args:?} succeeded");
        (
            result.status.code().unwrap(),
            String::from_utf8(result.stderr).unwrap(),
        )
    }

    /// Starts a container that runs until it is stopped.
    pub fn start(&self, name: &str) {
        self.ok(&["run", "-d", "--name", name, "fixture"]);
    }

    /// The process that the last `exec` in a container asked youki for.
    pub fn exec_process(&self, name: &str) -> Value {
        let path = self.path("store/runtime").join(name).join("exec.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Let the monitors of running containers end.
        for state in fs::read_dir(self.path("store/runtime"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let _ = fs::write(state.path().join("state"), "{\"status\":\"stopped\"}\n");
        }
    }
}
