#!/bin/bash
# The steps of the Mac acceptance test in meta/UAT.md that scripts/uat_mac.sh
# leaves out because they need a restart, sleep or a day: 21 to 23, 29 and 30.
#
#   bash scripts/uat_mac_more.sh VERSION             do the next steps, and go on after a restart
#   bash scripts/uat_mac_more.sh VERSION PKGS_DIR    the same, with the .tgz files of the CI runs
#   bash scripts/uat_mac_more.sh VERSION STEP        do one step again: 21, 22, 23, 29 or 30
#
# Run the same command until it says that every step is done. It keeps its
# place in .trash/tmp/uat-more-VERSION, with a Bocker and a VM of its own, so
# the Bocker on this Mac, its VM and the VM of uat_mac.sh stay as they are. Run
# it in a real terminal window, from the top folder of the repository.
#
# The step functions follow the guide. Change both together.
set -u

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
[ -f "$ROOT/scripts/uat_mac.sh" ] || ROOT=$PWD
if [ ! -f "$ROOT/scripts/uat_mac.sh" ]; then
  echo "Run this from the top folder of the Bocker repository: it uses scripts/uat_mac.sh."; exit 2
fi
# For b, step, record, evidence, and the steps 03, 09, 10 and 11.
# shellcheck source=scripts/uat_mac.sh
. "$ROOT/scripts/uat_mac.sh"

ORDER="29 30 22 21 23"
SLEEP_S=540  # of the 10 minutes, because a Mac wakes for moments by itself
LONG_H=20    # a day of use

# want TEXT CMD...: say which part of a step isn't as the guide expects.
want() {
  local text=$1; shift
  "$@" || { echo "   not as expected: $text"; BAD=1; }
}
# The output of a step has parts, each below a line "-- PART".
after() { awk -v part="-- $1" '/^-- /{on = $0 == part; next} on' "$LOG"; }
# is PART TEXT: PART is exactly TEXT. like PART REGEX: a line of it matches.
is() { [ "$(after "$1")" = "$2" ]; }
like() { after "$1" | grep -qE -- "$2"; }
fewer() { local n; n=$(after "$1"); [ "${n:-0}" -gt 0 ] && [ "$n" -lt "$2" ]; }

# keys: run the expect script on stdin. It types in a terminal of its own. The
# colors of ls are left out.
keys() {
  { echo 'set timeout 90'
    # shellcheck disable=SC2028 # the newlines are for expect
    echo 'proc ends {} { expect { eof {} timeout { puts "\nFAILED: still running"; exit 99 } }; puts "\nexit [lindex [wait] 3]" }'
    cat; } > keys.exp
  expect -f keys.exp | tr -d '\r' | sed $'s/\x1b\\[[0-9;]*m//g'
}

s_29() {
  local id
  b rm -f one two > /dev/null 2>&1
  echo "-- nosuch"; b run --rm busybox:1.37 nosuch; echo "exit $?"
  echo "-- folder"; b run --rm busybox:1.37 /etc; echo "exit $?"
  echo "-- ghost"; b stop ghost; echo "exit $?"
  echo "-- flag"; b ps --nosuch; echo "exit $?"
  id=$(b run -d busybox:1.37 sh -c 'echo first; echo second; sleep 600')
  echo "-- id"; echo "$id"
  sleep 2
  echo "-- logs"; b logs -t --tail 1 "$id"
  # shellcheck disable=SC2016 # the shell in the container expands it
  echo "-- exec"; b exec -e A=1 -w /tmp "$id" sh -c 'echo $A; pwd'
  echo "-- ps"; b ps | grep "^$(echo "$id" | cut -c1-12)"
  echo "-- rm"; b rm -f "$id"
  echo "-- hostname"; b run --rm -h box busybox:1.37 hostname
  echo "-- no terminal"; echo x | bocker run -it --rm busybox:1.37 cat; echo "exit $?"
  echo "-- two"; b run -d --name one --label app=uat --label part=api busybox:1.37 sleep 600
  b run -d --name two --label app=uat --label part=db busybox:1.37 sleep 600
  echo "-- labels"; b ps --filter label=app=uat --filter label=part=api --format '{{.Names}}'
  echo "-- end"; b rm -f one two
}
c_29() {
  BAD=0
  want "a missing command gives 127" like nosuch '^exit 127$'
  want "a folder as the command gives 126" like folder '^exit 126$'
  want "stop of an unknown container gives 1" like ghost '^exit 1$'
  want "an unknown flag gives 125" like flag '^exit 125$'
  want "run -d prints an ID of 64 characters" like id '^[0-9a-f]{64}$'
  want "ps shows a name of two words" like ps ' [a-z]+_[a-z]+[0-9]*$'
  want "logs prints one line" [ "$(after logs | lines)" = 1 ]
  want "logs prints a time, and second" like logs '^20[0-9-]+T[0-9:.]+Z second$'
  want "exec prints 1 and /tmp" is exec $'1\n/tmp'
  want "hostname prints box" is hostname box
  want "run -it without a terminal says so" like 'no terminal' '[Tt][Tt][Yy]|terminal'
  want "run -it without a terminal gives 1" like 'no terminal' '^exit 1$'
  want "two labels find only one" is labels one
  [ $BAD = 0 ]
}

s_29keys() {
  b rm -f slow keys > /dev/null 2>&1
  echo "-- head"
  keys <<'X'
spawn sh -c "bocker run -it --rm busybox:1.37 ls -1 / | head -3"
ends
X
  echo "-- ctrl-c"
  keys <<'X'
spawn bocker run --name slow busybox:1.37 sh -c {bye() { echo bye; exit 3; }; trap bye INT; while :; do sleep 1; done}
sleep 5
send "\003"
ends
X
  echo "-- slow"; b logs slow
  echo "-- leave"; b run -dit --name keys busybox:1.37 sh
  keys <<'X'
spawn bocker exec -it keys sh
expect "# "
sleep 1
send "\020"
sleep 1
send "\021"
ends
X
  echo "-- top"; b top keys
  echo "-- end"; b rm -f slow keys
}
c_29keys() {
  BAD=0
  want "ls -1 / | head -3 prints three names" [ "$(after head | grep -cE '^[a-z0-9]+$')" = 3 ]
  want "Ctrl+C prints bye" like ctrl-c '^(\^C)?bye$'
  want "Ctrl+C gives 3" like ctrl-c '^exit 3$'
  want "the log has bye" is slow bye
  want "Ctrl+P Ctrl+Q leaves the exec" like leave 'read escape sequence'
  want "both shells still run" [ "$(after top | grep -cE '(^|[ /])sh$')" = 2 ]
  [ $BAD = 0 ]
}

s_29compose() {
  local socket=$LINK.sock service
  mkdir -p pair && cd pair || return
  cat > compose.yaml <<'Y'
services:
  api: {image: "busybox:1.37", command: sleep 600}
  db: {image: "busybox:1.37", command: sleep 600}
Y
  rm -f "$socket"
  bocker system service --host "unix://$socket" & service=$!
  sleep 5
  (
    export DOCKER_HOST=unix://$socket
    compose() { perl -e 'alarm shift; exec @ARGV' 120 docker compose "$@"; }
    compose up -d
    echo "-- hostnames"; compose exec -T api hostname; compose exec -T db hostname
    echo "-- end"; compose down
  )
  kill $service; rm -f "$socket"; cd ..
}
c_29compose() {
  BAD=0
  want "each service answers for itself" is hostnames $'pair-api-1\npair-db-1'
  [ $BAD = 0 ]
}

s_30() {
  b rm -f -v counter data > /dev/null 2>&1; b network rm uat38 > /dev/null 2>&1
  mkdir -p uat38 && cd uat38 || return
  echo a > a.txt; echo b > b.txt
  cat > Dockerfile <<'X'
FROM busybox:1.37 AS base
RUN <<EOT
echo one > /out.txt
echo two >> /out.txt
EOT
FROM busybox:1.37 AS unused
RUN exit 1
FROM busybox:1.37
COPY --from=base --chmod=u+x /out.txt /out.txt
COPY *.txt /notes/
CMD cat /out.txt; ls /notes
X
  echo "-- build"; b build -q -t uat38 .
  echo "-- image"; b run --rm uat38
  echo "-- images"; b images uat38
  echo "-- sysctl"; b run --rm --sysctl net.core.somaxconn=99 busybox:1.37 cat /proc/sys/net/core/somaxconn
  echo "-- umask"; b run --rm --umask 077 busybox:1.37 sh -c 'umask; ls /sys/class/net'
  echo "-- user"; b run --rm --user 1000:1000 busybox:1.37 id
  echo "-- counter"; b run -d --name counter --log-opt max-size=1k --log-opt max-file=2 busybox:1.37 sh -c 'seq 1 2000; sleep 600'
  sleep 2
  echo "-- log lines"; b logs counter | lines
  echo "-- last line"; b logs --tail 1 counter
  echo "-- network"; b network create --subnet 10.38.0.0/24 --ip-range 10.38.0.128/25 uat38
  echo "-- address"; b run --rm --network name=uat38,mac-address=02:42:ac:11:00:0b busybox:1.37 ip addr show eth0
  echo "-- data"; b run -d --name data -v /data busybox:1.37 sh -c 'echo shared > /data/x; sleep 600'
  sleep 2
  echo "-- volume"; b run --rm --volumes-from data busybox:1.37 cat /data/x
  echo "-- end"; b rm -f -v counter data; b network rm uat38; cd ..
}
c_30() {
  BAD=0
  want "build -q prints one line" [ "$(after build | lines)" = 1 ]
  want "build -q prints the image's ID" like build '^sha256:[0-9a-f]{64}$'
  want "the new image prints one, two, a.txt and b.txt" is image $'one\ntwo\na.txt\nb.txt'
  want "images prints its five columns" like images '^IMAGE +ID +DISK USAGE +CONTENT SIZE +EXTRA'
  want "--sysctl sets 99" is sysctl 99
  want "--umask gives 0077" like umask '^0077$'
  want "the container has lo" like umask '^lo$'
  want "--user prints uid, gid and groups 1000" is user 'uid=1000 gid=1000 groups=1000'
  want "the log has fewer than 2000 lines" fewer 'log lines' 2000
  want "the last line of the log is 2000" is 'last line' 2000
  want "the container has its MAC address" like address '02:42:ac:11:00:0b'
  want "the address is 10.38.0.129 or higher" like address 'inet 10\.38\.0\.(129|1[3-9][0-9]|2[0-9][0-9])/'
  want "--volumes-from prints shared" is volume shared
  [ $BAD = 0 ]
}

s_30keys() {
  b rm -f deaf > /dev/null 2>&1
  echo "-- deaf"
  keys <<'X'
spawn bocker run --rm --name deaf busybox:1.37 sh -c {trap "" INT; sleep 20}
sleep 5
send "\003"
sleep 1
send "\003"
sleep 1
send "\003"
ends
X
  sleep 20
  echo "-- left over"; b ps -a; echo "exit $?"
  echo "-- end"
}
c_30keys() {
  BAD=0
  want "three times Ctrl+C ends the command" like deaf 'got 3 SIGTERM/SIGINTs, forcefully exiting'
  want "ps -a works" like 'left over' '^exit 0$'
  want "the container deaf is removed" [ "$(after 'left over' | grep -cw deaf)" = 0 ]
  [ $BAD = 0 ]
}

# The report that the browser copied. Nothing else from the clipboard is kept.
is_report() { [[ $1 == *"$VERSION"* && $1 == *macOS* && $1 == *"Server Version"* ]]; }
ui_report() {
  local page answer text result=FAIL
  echo; echo "== step 30, by hand: the report of bocker ui"
  echo "  1. The browser opens. Choose Diagnostics, and press c or Copy report at once."
  echo "  2. Come back here."
  # In a process group of its own, so that it gets Ctrl+C as in a terminal.
  perl -e 'setpgrp; $SIG{INT} = "DEFAULT"; exec @ARGV' bocker ui --port 0 > "$U/logs/step30ui.log" 2>&1 < /dev/null & page=$!
  while :; do
    read -r -p "Press Enter when you have copied it. [Enter = copied, n = it doesn't work, s = skip] " answer || answer=s
    case $answer in n) break ;; s) result=SKIP; break ;; esac
    text=$(pbpaste)
    if is_report "$text"; then echo "$text" > "$U/logs/step30-report.txt"; result=PASS; break; fi
    echo "The clipboard doesn't have the whole report. Copy it again."
  done
  kill -INT -- "-$page" 2> /dev/null; wait "$page" 2> /dev/null
  record "$result step 30 report of bocker ui"
}

s_21() { time b images; echo "exit $?"; }
c_21() {
  BAD=0
  want "the VM starts" has 'Starting the Bocker VM'
  want "the list has busybox" has busybox
  [ $BAD = 0 ]
}

s_22() { echo "slept $SLEPT s"; b ps; echo "exit $?"; }
c_22() {
  BAD=0
  want "ps works" has '^exit 0$'
  want "the container still runs" has '\bcount$'
  want "the VM was not started again" [ "$(count 'Starting the Bocker VM')" = 0 ]
  [ $BAD = 0 ]
}

# The container of the first hour still runs and answers.
s_23() { b ps; echo "exit $?"; ask_port; }
c_23() {
  BAD=0
  want "ps works" has '^exit 0$'
  want "the container still runs" has '\bcount$'
  want "its port still answers" has '^answer 5$'
  [ $BAD = 0 ]
}
s_23_09() { s_09; }
c_23_09() { c_09; }
s_23_10() { s_10; }
c_23_10() { c_10; }
s_23_11() { s_11; }
c_23_11() { c_11; }

boot() { sysctl -n kern.bootsessionuuid; }
# Seconds since the start of the Mac, without the time asleep (CLOCK_UPTIME_RAW).
awake() { perl -MTime::HiRes=clock_gettime -e 'printf "%d", clock_gettime(8)' 2> /dev/null; }
now() { date +%s; }
vm_pid() { cat "$M/vfkit.pid" 2> /dev/null; }
again() { echo "  $AGAIN"; }

# A part returns 1 to stop here until the next run of the command.
part_29() {
  step 29
  if command -v expect > /dev/null; then step 29keys; else record "SKIP step 29keys (no expect command)"; fi
  if docker compose version > /dev/null 2>&1; then step 29compose; else record "SKIP step 29compose (no docker compose)"; fi
}

part_30() {
  step 30
  if command -v expect > /dev/null; then step 30keys; else record "SKIP step 30keys (no expect command)"; fi
  ui_report
}

part_22() {
  local began up answer end
  echo; echo "== step 22, sleep"
  LOG=$U/logs/step22-before.log; s_09 > "$LOG" 2>&1 < /dev/null
  echo "When you press Enter, this Mac goes to sleep. Leave it for at least 10 minutes,"
  echo "wake it, and come back to this window."
  read -r -p "[Enter = sleep now, l = later] " answer || return 1
  if [ "$answer" = l ]; then echo "To do it later:"; again; return 1; fi
  began=$(now); up=$(awake)
  sleep 2; pmset sleepnow > /dev/null
  read -r -p "Press Enter when you are back. " answer || return 1
  end=$(awake)
  if [ -n "$up" ] && [ -n "$end" ]; then
    SLEPT=$(($(now) - began - (end - up)))
  else
    read -r -p "How many minutes did it sleep? " answer
    [[ $answer =~ ^[0-9]+$ ]] || answer=0
    SLEPT=$((answer * 60))
  fi
  if [ "$SLEPT" -lt "$SLEEP_S" ]; then
    echo "The Mac slept for $((SLEPT / 60)) minutes, and the step needs 10. Try again:"; again; return 1
  fi
  step 22
}

part_21() {
  if [ ! -s "$U/boot" ]; then
    { b machine start && b run --rm busybox:1.37 true; } || { echo "The VM doesn't start."; return 1; }
    boot > "$U/boot"
  fi
  if [ "$(cat "$U/boot")" = "$(boot)" ]; then
    echo; echo "== step 21, restart"
    echo "Restart this Mac now, or when it suits you. The VM runs: leave it so."
    echo "Then open a terminal in the same folder, and run the same command:"; again
    return 1
  fi
  rm -f "${U:?}/boot"
  step 21
}

# The line in $U/long: when the day began, the start of the Mac, and the VM.
begin_day() {
  b machine start || return
  LOG=$U/logs/step23-before.log; s_09 > "$LOG" 2>&1 < /dev/null
  c_09 || { echo "The port doesn't answer, so the day can't begin. See $LOG"; return; }
  : > "$U/uses.txt"
  echo "$(now) $(boot) $(vm_pid)" > "$U/long"
  echo; echo "== step 23, a day of use. It begins now."
  echo "The VM runs: leave it so, and don't restart the Mac. Use this Bocker now and then:"
  echo "  $U/bocker"
  echo "For example, in a terminal window for the day:  alias bocker='$U/bocker'"
  echo "After a day, run the same command again:"; again
}

part_23() {
  local began uuid pid hours answer
  if [ ! -s "$U/long" ]; then begin_day; return 1; fi
  read -r began uuid pid < "$U/long"
  hours=$((($(now) - began) / 3600))
  if [ "$uuid" != "$(boot)" ]; then
    echo "The Mac was restarted after the day began, so it begins again."; begin_day; return 1
  fi
  if [ "$pid" != "$(vm_pid)" ] || ! kill -0 "$pid" 2> /dev/null; then
    cp "$M"/*.log "$U/logs/" 2> /dev/null
    record "FAIL step 23: the VM of the first hour no longer runs, $hours h after the start"
    echo "If you stopped it yourself, begin the day again:  bash $0 $VERSION 23"
    rm -f "${U:?}/long"; return 0
  fi
  if [ $hours -lt "$LONG_H" ]; then
    echo; echo "== step 23, a day of use. $hours hours have passed."
    read -r -p "Do the last checks now? [y = yes, Enter = after a day] " answer || answer=
    if [ "$answer" != y ]; then echo "Then run this after a day:"; again; return 1; fi
  fi
  record "NOTE step 23 after $hours h, with $(lines < "$U/uses.txt") commands of yours"
  step 23; step 23_09; step 23_10; step 23_11
  rm -f "${U:?}/long"
}

report() {
  local n left=
  for n in $ORDER; do [ -e "$U/done/$n" ] || left="$left $n"; done
  echo; echo "Bocker $VERSION. Results in $U"
  cat "$U/logs/step01.log" "$U/results.txt"
  if [ -n "$left" ]; then echo "Still to do: steps$left"; else echo "Every step is done."; fi
}

# tests/scripts/test_uat_mac_more.py loads this file to test the functions above.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0

usage() { sed -n '5,7s/^# *//p' "$0"; exit 2; }
[ $# -ge 1 ] && [ $# -le 2 ] || usage
VERSION=$1 PKGS='' ONLY=''
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || usage
[ "$(uname -s)" = Darwin ] || { echo "This test is for a Mac."; exit 2; }
if [ ! -t 0 ] || [ ! -t 1 ]; then echo "Run this in a terminal window: it asks you to do things."; exit 2; fi
case "${2:-}" in
  '') ;;
  21 | 22 | 23 | 29 | 30) ONLY=$2 ;;
  *) PKGS=$(cd "$2" && pwd) || exit 2 ;;
esac
# shellcheck disable=SC2034 # s_03 in uat_mac.sh reads it
case "$(uname -m)" in arm64) ARCH=arm64 ;; *) ARCH=x64 ;; esac
AGAIN="bash $0 $VERSION${ONLY:+ $ONLY}"

U=$ROOT/.trash/tmp/uat-more-$VERSION
mkdir -p "$U/work" "$U/logs" "$U/done"
[ -e "$ROOT/.trash/.gitignore" ] || echo '*' > "$ROOT/.trash/.gitignore"
[ -d "$U/vm" ] || mkdir -m 700 "$U/vm"

# The real path is too long for a macOS socket (104 bytes), so use a short
# link. A restart of the Mac empties /tmp, so make it each time.
LINK=/tmp/bocker-more-$VERSION
if [ -e "$LINK" ] && [ ! -L "$LINK" ]; then echo "$LINK exists and is not a link"; exit 1; fi
ln -sfn "$U/vm" "$LINK"
for v in $(env | sed -n 's/^\(BOCKER_[A-Z0-9_]*\)=.*/\1/p'); do unset "$v"; done
export BOCKER_HOME=$LINK PATH="$U/npm/bin:$PATH"
M=$BOCKER_HOME/machine SAVED=
cd "$U/work" || exit 1

# The test's Bocker, for the day of use in step 23.
cat > "$U/bocker" <<X
#!/bin/bash
date >> '$U/uses.txt'
[ -e '$LINK' ] || ln -s '$U/vm' '$LINK'
export BOCKER_HOME='$LINK' PATH='$U/npm/bin':"\$PATH"
exec bocker "\$@"
X
chmod +x "$U/bocker"

if [ ! -x "$U/npm/bin/bocker" ]; then
  : > "$U/results.txt"
  { sw_vers; sysctl -n machdep.cpu.brand_string; echo "Node $(node --version)"; } > "$U/logs/step01.log"
  step 03
fi
[ "$(bocker --version)" = "bocker $VERSION" ] || { echo "Bocker $VERSION is not installed, so the test stops here."; exit 1; }

# A finished step begins anew. One that waits for a restart or a day goes on.
if [ -n "$ONLY" ] && [ -e "$U/done/$ONLY" ]; then
  rm -f "${U:?}/done/$ONLY"
  [ "$ONLY" != 21 ] || rm -f "${U:?}/boot"
  [ "$ONLY" != 23 ] || rm -f "${U:?}/long"
fi
PAUSED=
for n in ${ONLY:-$ORDER}; do
  [ -e "$U/done/$n" ] && continue
  # A step that runs again replaces its old results.
  grep -vE "^[A-Z]+ step $n" "$U/results.txt" > "$U/results.new"; mv "$U/results.new" "$U/results.txt"
  "part_$n" || { PAUSED=1; break; }
  : > "$U/done/$n"
done
[ -n "$PAUSED" ] || [ -s "$U/long" ] || b machine stop
report
! grep -q '^FAIL' "$U/results.txt"
