#!/bin/bash
# The Mac part of the acceptance test in meta/UAT.md: steps 3 to 20, and 24.
#
#   bash scripts/uat_mac.sh VERSION            the packages of VERSION on npm
#   bash scripts/uat_mac.sh VERSION PKGS_DIR   the .tgz files of the CI runs, before a release
#
# It installs Bocker in .trash/tmp/uat-VERSION and starts a VM of its own, so
# the Bocker on this Mac, its VM and its containers stay as they are. Run it in
# a real terminal window: the last steps need you to type, and to resize the
# window. Steps 21 to 23 (restart, sleep, long run) are not here.
#
# The step functions follow the guide. Change both together.
set -u

# b ARGS...: run bocker, but not for longer than LIMIT seconds: a command that
# hangs must not stop the test. The npm launcher runs Bocker as a child, and
# that child can pass SIGTERM on to a VM that doesn't answer, so the whole
# process group is killed in the end.
b() {
  perl -e '$t = shift; $p = fork;
    if (!$p) { setpgrp; exec @ARGV or exit 127 }
    sub stop { $SIG{ALRM} = sub { kill "KILL", -$p }; kill "TERM", $p; alarm 5; waitpid $p, 0; kill "KILL", -$p; exit shift }
    $SIG{ALRM} = sub { print STDERR "FAILED: still running after $t s\n"; stop(124) };
    $SIG{INT} = sub { stop(130) };
    alarm $t; waitpid $p, 0; exit($? & 127 ? 128 + ($? & 127) : $? >> 8)' "${LIMIT:-240}" bocker "$@"
}
# ctrlc SECONDS CMD...: start CMD and interrupt it after SECONDS. Only CMD gets
# the signal: the npm launcher passes it on when it has no terminal, and a
# second one would mean "stop at once".
ctrlc() {
  perl -e '$s = shift; $p = fork;
    if (!$p) { setpgrp; $SIG{INT} = "DEFAULT"; open STDIN, "<", "/dev/null"; exec @ARGV or exit 127 }
    sleep $s; kill "INT", $p;
    $SIG{ALRM} = sub { print "FAILED: still running 60 s after Ctrl+C\n"; kill "KILL", -$p; exit 99 };
    alarm 60; waitpid $p, 0; print "ended after Ctrl+C\n"' "$@"
}
ask_port() {
  node -e 'require("net").connect({port:18081,host:"127.0.0.1"}).on("error",e=>console.log(e.message)).on("data",d=>process.stdout.write("answer "+d)).setTimeout(10000,function(){console.log("FAILED: no answer");this.destroy()}).end("hello")'
}
get() { curl -s -m 20 "$1"; }
lines() { wc -l | tr -d ' '; }
has() { grep -qE -- "$1" "$LOG"; }
count() { grep -cE -- "$1" "$LOG"; }
between() { sed -n "/^$1/,/^$2/p" "$LOG"; }
record() { echo "$1" | tee -a "$U/results.txt"; }

# Keeps the state of a VM that stopped answering, before a restart removes it.
evidence() {
  local d="$U/evidence/step$1" p
  mkdir -p "$d"; p=$(cat "$M/vfkit.pid")
  ps -ww -o pid,ppid,lstart,etime,rss,command -p "$p" > "$d/processes.txt" 2>&1
  lsof -p "$p" > "$d/lsof.txt" 2>&1
  netstat -an -f unix | grep "$LINK/" > "$d/netstat.txt" 2>&1
  cp -p "$M"/*.log "$M"/*.pid "$M/ports.json" "$d/"
  # Last, vfkit writes the stacks of its goroutines to its log. This ends the
  # test VM. The check of the command line keeps every other VM safe.
  case "$(ps -ww -o command= -p "$p")" in
    *vfkit*"$LINK"/machine/*) kill -QUIT "$p"; sleep 2; cp -p "$M/vfkit.log" "$d/vfkit-stacks.log" ;;
  esac
  echo "   saved the state of the VM in $d"
}

# step NAME: run s_NAME with its output in a log, and judge it with c_NAME.
step() {
  LOG=$U/logs/step$1.log
  local began=$SECONDS result=FAIL
  echo "== step $1"
  "s_$1" > "$LOG" 2>&1 < /dev/null
  "c_$1" && result=PASS
  record "$result step $1 ($((SECONDS - began)) s)"
  [ $result = PASS ] && return
  tail -n 30 "$LOG"
  if [ -z "$SAVED" ] && [ -e "$M/vfkit.pid" ] && ! b ps > /dev/null 2>&1; then SAVED=1; evidence "$1"; fi
}

s_03() {
  if [ -n "$PKGS" ]; then
    npm install --no-audit --no-fund --global --prefix "$U/npm" "$PKGS/sugatoray-ai-bocker-$VERSION.tgz" \
      "$PKGS/bocker-darwin-$ARCH-$VERSION.tgz" "$PKGS/bocker-vm-darwin-$ARCH-$VERSION.tgz"
  else
    npm install --no-audit --no-fund --global --prefix "$U/npm" "@sugatoray-ai/bocker@$VERSION" "@bocker/vm-darwin-$ARCH@$VERSION"
  fi
  echo "npm exit $?"
}
c_03() { has '^npm exit 0$'; }

s_04() { b --version; b --help; }
c_04() { grep -qxF "bocker $VERSION" "$LOG" && has '\brun\b' && has '\bps\b' && has '\bcompose\b' && ! has 'Starting the Bocker VM'; }

s_05() { time b run --rm busybox:1.37 echo hello; }
c_05() { has 'Starting the Bocker VM' && has '^hello$'; }

s_06() { b machine status; }
c_06() { has '^State: running'; }

s_07() {
  echo 'from the Mac' > in.txt
  b run --rm -v "$PWD:/work" busybox:1.37 sh -c 'cat /work/in.txt; echo from Linux > /work/out.txt'
  cat out.txt
}
c_07() { has '^from the Mac$' && has '^from Linux$'; }

s_09() {
  b rm -f count; b run -d --name count -p 18081:8081 busybox:1.37 nc -lk -p 8081 -e wc -c
  sleep 2; ask_port
}
c_09() { has '^answer 5$'; }

s_10() {
  s_09
  local p i; p=$(cat "$M/vfkit.pid")
  echo "before $(lsof -p "$p" | lines)"
  node -e 'const n=require("net");let i=0;(function f(){if(i++<400)n.connect({port:18081,host:"127.0.0.1"},function(){this.destroy();f()}).on("error",e=>{console.log(e.message);f()})})()'
  for i in 1 2 3 4 5; do b ps > /dev/null && echo "ps works"; done
  echo "-- after the burst"; ask_port
  sleep 35
  echo "after $(lsof -p "$p" | lines)"
  echo "failed relays $(grep -c "can't relay" "$M/ports.log")"
}
c_10() {
  [ "$(count '^ps works$')" = 5 ] && between '-- after the burst' after | grep -qx 'answer 5' && has '^failed relays 0$' &&
    awk '/^before/{b=$2}/^after/{a=$2}END{exit !(b>0&&a>0&&a-b<50)}' "$LOG"
}

s_11() {
  local jobs=() i
  for i in 1 2 3 4 5 6 7 8 9 10; do { b ps > /dev/null && echo ok; } & jobs+=("$!"); done
  wait "${jobs[@]}"
  pgrep -fl "internal-port-forwarder $LINK/"
}
c_11() { [ "$(count '^ok$')" = 10 ] && [ "$(count internal-port-forwarder)" = 1 ]; }

s_12() {
  local socket=$LINK.sock service
  rm -f "$socket"
  bocker system service --host "unix://$socket" & service=$!
  sleep 5
  echo hello | perl -e 'alarm shift; exec @ARGV' 60 docker -H "unix://$socket" run -i --rm busybox:1.37 cat
  echo "docker exit $?"
  kill $service; rm -f "$socket"
}
c_12() { has '^hello$' && has '^docker exit 0$'; }

s_13() {
  b network create uat
  b run -d --name web --network uat --user 1000 -p 18082:8080 busybox:1.37 sh -c 'echo ok > /tmp/index.html; exec httpd -f -p 8080 -h /tmp'
  sleep 2; get http://127.0.0.1:18082/
  b run -d --name again --restart on-failure:2 busybox:1.37 sh -c 'echo tick; exit 3'
  sleep 10; b logs again
}
c_13() { has '^ok$' && [ "$(count '^tick$')" = 3 ]; }

s_14() {
  mkdir -p stack/site && cd stack || return
  echo v1 > site/index.html
  cat > compose.yaml <<'Y'
services:
  web:
    image: nginx:1.29-alpine
    ports: ["18083:80"]
    volumes: ["./site:/usr/share/nginx/html:ro"]
  job:
    image: busybox:1.37
    command: ["sh", "-c", "sleep 3; wget -qO- http://web/; echo mode=$$MODE; exit 5"]
    depends_on: [web]
Y
  cat > compose.override.yaml <<'Y'
services:
  job:
    environment: {MODE: override}
Y
  b compose up --exit-code-from job; echo "exit $?"
  cd ..
}
c_14() { has 'v1' && has 'mode=override' && [ "$(tail -n 1 "$LOG")" = "exit 5" ]; }

s_15() {
  cd stack || return
  b compose up -d web; sleep 3; echo "A $(get http://127.0.0.1:18083/)"
  echo v2 > site/index.html
  echo "B $(b compose exec web cat /usr/share/nginx/html/index.html)"
  echo "C $(b compose run --rm job echo one-off)"
  b compose restart web; sleep 3; echo "D $(get http://127.0.0.1:18083/)"
  b compose stop; echo "-- ps"; b compose ps -a; echo "-- end"
  ctrlc 5 bocker compose up web
  b compose down; cd ..
  echo "-- left over"; b ps -a
}
# After Ctrl+C, nginx stops cleanly before the prompt comes back.
c_15() {
  has '^A v1' && has '^B v2' && has '^C .*one-off' && has '^D v2' && [ "$(between '-- ps' '-- end' | grep -c Exited)" -ge 2 ] &&
    awk '/Gracefully stopping/{g=NR}/^web-1 exited with code 0/{x=NR}/^ended after Ctrl/{e=NR}END{exit !(g&&x&&e&&g<e&&x<e)}' "$LOG" &&
    ! sed -n '/^-- left over/,$p' "$LOG" | grep -q stack
}

s_16() {
  b run -d --name p80 -p 18084:80 nginx:1.29-alpine; sleep 3; get http://127.0.0.1:18084/ | grep title
  b exec web id -u
  b rm -f p80 && echo gone
}
c_16() { has 'Welcome to nginx!' && has '^1000$' && has '^gone$'; }

s_17() {
  mkdir -p cache && cd cache || return
  printf 'FROM busybox:1.37\nRUN sleep 10; date > /built\nCOPY note.txt /note.txt\nRUN cat /built /note.txt\n' > Dockerfile
  local i began
  for i in 1 2 3; do
    if [ $i = 3 ]; then echo two > note.txt; else echo one > note.txt; fi
    began=$SECONDS
    echo "-- build $i"; b build -t uat-cache .; echo "build exit $? ($((SECONDS - began)) s)"
  done
  echo "-- end"; cd ..
}
c_17() {
  local date='[A-Z][a-z]+ [A-Z][a-z]+ +[0-9]+ [0-9:]+ UTC [0-9]+' first third
  first=$(between '-- build 1' '-- build 2' | grep -m1 -oE "$date")
  third=$(between '-- build 3' '-- end' | grep -m1 -oE "$date")
  [ "$(count '^build exit 0')" = 3 ] && [ "$(between '-- build 2' '-- build 3' | grep -c 'Using cache')" = 3 ] &&
    [ "$(between '-- build 3' '-- end' | grep -c 'Using cache')" = 1 ] && [ -n "$first" ] && [ "$first" = "$third" ] &&
    between '-- build 3' '-- end' | grep -qx two
}

s_18() { b version; b system df; echo "status $(b inspect --format '{{.State.Status}}' web)"; }
c_18() { has 'darwin/' && has 'linux/' && has '^Images ' && has '^status running$'; }

s_19() {
  time b machine stop
  echo "-- processes"; pgrep -fl "$LINK/" | grep -E 'vfkit|internal-port-forwarder'; echo "-- end"
  b machine start; b ps -a
}
c_19() { ! has 'power was cut' && [ "$(between '-- processes' '-- end' | lines)" = 2 ] && has '\bweb\b' && has '\bcount\b'; }

# Ctrl+C as soon as "Starting the Bocker VM" appears, so that the VM still boots.
s_20() {
  b machine stop
  perl -MPOSIX=WNOHANG -e '$f = shift; $p = fork;
    if (!$p) { setpgrp; $SIG{INT} = "DEFAULT"; open STDIN, "<", "/dev/null"; open STDOUT, ">", $f; open STDERR, ">&STDOUT"; exec @ARGV or exit 127 }
    for (1 .. 400) {
      select undef, undef, undef, 0.05;
      open F, "<", $f; $text = join "", <F>; close F;
      last if $text =~ /Starting the Bocker VM/;
    }
    if (waitpid($p, WNOHANG) == 0) {
      print "interrupted while starting\n"; kill "INT", $p;
      $SIG{ALRM} = sub { print "FAILED: still running 60 s after Ctrl+C\n"; kill "KILL", -$p; exit 99 };
      alarm 60; waitpid $p, 0;
    } else { print "ended before Ctrl+C\n" }' "$U/logs/step20-first.log" bocker images
  cat "$U/logs/step20-first.log"
  echo "-- second"; b images; echo "exit $?"
}
c_20() {
  has '^interrupted while starting$' && ! has FAILED && grep -q 'Starting the Bocker VM' "$U/logs/step20-first.log" &&
    ! grep -q busybox "$U/logs/step20-first.log" &&
    sed -n '/^-- second/,$p' "$LOG" | grep -q busybox && has '^exit 0$'
}

s_24() {
  cd "$ROOT" || return
  local LIMIT=900 port
  b build -f dockerfiles/Dockerfile.workspace -t workspace-example dockerfiles; echo "build exit $?"
  b build -f dockerfiles/Dockerfile.python --network host -t python-example dockerfiles/python; echo "build exit $?"
  b build -f dockerfiles/Dockerfile.node --network host -t node-example dockerfiles/node; echo "build exit $?"
  b build -f dockerfiles/Dockerfile.rust -t rust-example dockerfiles/rust; echo "build exit $?"
  b build -f dockerfiles/Dockerfile.web -t web-example dockerfiles/web; echo "build exit $?"
  echo "-- run"
  echo 'id -un; touch new && echo ok' | b run -i --rm workspace-example
  b run --rm rust-example Ferris
  b run -d --name ex-python -p 8000:8000 python-example
  b run -d --name ex-node -p 3000:3000 node-example
  b run -d --name ex-web -p 8080:80 web-example
  sleep 10
  for port in 8000 3000 8080; do get "http://127.0.0.1:$port/" | grep Hello; done
  b ps
  b rm -f ex-python ex-node ex-web
  cd "$U/work"
}
c_24() {
  [ "$(count '^build exit 0$')" = 5 ] && has '^workspace$' && has '^ok$' && has 'Hello, Ferris, from Rust in Bocker!' &&
    has 'Hello from Python in Bocker!' && has 'Hello from Node.js in Bocker!' && has '<h1>Hello from nginx in Bocker!</h1>' &&
    has '\(healthy\).*ex-web'
}

# Steps for a person and a real window. The output goes to the terminal.
by_hand() {
  # In the container: wait until Bocker has set the size (0 0 before that), then
  # up to 60 seconds for the window to change.
  # shellcheck disable=SC2016 # the shell in the container expands it
  local watch='while [ "$(stty size 2>/dev/null)" = "0 0" ] || ! stty size >/dev/null 2>&1; do sleep 1; done; sleep 1; old=$(stty size); echo "The size is $old. RESIZE THE WINDOW NOW (you have 60 seconds)."
    i=0; while [ $i -lt 60 ]; do new=$(stty size); [ "$new" != "$old" ] && { echo "The size changed to $new."; exit 0; }; sleep 1; i=$((i+1)); done; echo "The size did not change."; exit 1'
  local answer log=$U/logs/step15-window.log
  echo; echo "== step 8, by hand. A shell in a container opens. In it:"
  echo "  1. ls -l /    every line starts at the left edge"
  echo "  2. sleep 60   then press Ctrl+C: the shell stays open"
  echo "  3. exit"
  bocker run -it --rm busybox:1.37 sh
  read -r -p "Did all of it work? [y = yes, n = no, s = skipped] " answer
  case $answer in y) record "PASS step 08 shell" ;; n) record "FAIL step 08 shell" ;; *) record "SKIP step 08 shell" ;; esac

  bocker run -d --name box busybox:1.37 sleep 600 > /dev/null
  bocker run -it --rm busybox:1.37 sh -c "$watch"; resized $? "run -it"
  bocker exec -it box sh -c "$watch"; resized $? "exec -it"
  bocker run -dit --name att busybox:1.37 sh -c "$watch" > /dev/null
  bocker attach att; resized $? "attach"
  bocker rm -f box att > /dev/null

  echo; echo "== step 15, by hand. Press Ctrl+C ONCE, about 5 seconds after nginx starts."
  cd stack || return
  trap : INT # so that this script goes on after Ctrl+C
  bocker compose up web 2>&1 | tee -i "$log"
  trap - INT
  bocker compose down; cd ..
  if grep -q 'Gracefully stopping' "$log" && grep -q '^web-1 exited with code 0' "$log"; then
    record "PASS step 15 in a window"
  else
    record "FAIL step 15 in a window"
  fi
}
resized() { if [ "$1" = 0 ]; then record "PASS step 08 resize, $2"; else record "FAIL step 08 resize, $2"; fi; }

# tests/scripts/test_uat_mac.py loads this file to test the functions above.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

usage() { sed -n '4,5s/^# *//p' "$0"; exit 2; }
[ $# -ge 1 ] && [ $# -le 2 ] || usage
VERSION=$1
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || usage
[ "$(uname -s)" = Darwin ] || { echo "This test is for a Mac."; exit 2; }
case "$(uname -m)" in arm64) ARCH=arm64 ;; *) ARCH=x64 ;; esac
PKGS=
if [ $# = 2 ]; then PKGS=$(cd "$2" && pwd) || exit 2; fi

ROOT=$(cd "$(dirname "$0")/.." && pwd)
U=$ROOT/.trash/tmp/uat-$VERSION
mkdir -p "$U"
[ -e "$ROOT/.trash/.gitignore" ] || echo '*' > "$ROOT/.trash/.gitignore"

# The real path is too long for a macOS socket (104 bytes), so use a short link.
LINK=/tmp/bocker-uat-$VERSION
if [ -e "$LINK" ] && [ ! -L "$LINK" ]; then echo "$LINK exists and is not a link"; exit 1; fi
ln -sfn "$U/vm" "$LINK"
for v in $(env | sed -n 's/^\(BOCKER_[A-Z0-9_]*\)=.*/\1/p'); do unset "$v"; done
export BOCKER_HOME=$LINK PATH="$U/npm/bin:$PATH"
M=$BOCKER_HOME/machine

# An earlier run of this version: remove its test VM, and only that one.
if [ -d "$U/vm/machine" ]; then "$U/npm/bin/bocker" machine rm --force || exit 1; fi
rm -rf "$U/vm" "$U/work" "$U/logs" "$U/evidence"
mkdir -m 700 "$U/vm" && mkdir "$U/work" "$U/logs" && cd "$U/work" || exit 1
: > "$U/results.txt"
SAVED=

{ sw_vers; sysctl -n machdep.cpu.brand_string; echo "Node $(node --version)"; } | tee "$U/logs/step01.log"
step 03
[ "$(bocker --version)" = "bocker $VERSION" ] || { echo "Bocker $VERSION is not installed, so the test stops here."; exit 1; }
STEPS="04 05 06 07 09 11 12 13 14 15 16 17 18 19 20 24 10"
if ! command -v docker > /dev/null; then STEPS=${STEPS/ 12/}; record "SKIP step 12 (no docker command)"; fi
for n in $STEPS; do step "$n"; done
if [ -t 0 ] && [ -t 1 ]; then by_hand; else record "SKIP steps 08 and 15 by hand (no terminal)"; fi
cp "$M"/*.log "$U/logs/" 2> /dev/null
b machine stop

echo; echo "Bocker $VERSION. Results in $U"
cat "$U/logs/step01.log"; echo "First start (step 5): $(awk '$1 == "real" {print $2}' "$U/logs/step05.log")"
cat "$U/results.txt"
echo "Not tested here: steps 21 to 23 (restart, sleep, long run)."
! grep -q '^FAIL' "$U/results.txt"
