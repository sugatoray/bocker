#!/bin/sh
set -eu
bocker=$1
archive=$2
work=$(mktemp -d)
export BOCKER_HOME="$work/store"
run() { PATH=/no-external-engine "$bocker" "$@"; }
container_id() { run inspect "$1" | sed -n 's/.*"id": "\([a-f0-9]\{64\}\)".*/\1/p'; }
cleanup() {
    run unpause source >/dev/null 2>&1 || true
    run kill source >/dev/null 2>&1 || true
    run rm source >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
run load -i "$archive"
mkdir "$work/bind"
echo secret > "$work/bind/private"
echo 'MESSAGE=from_file' > "$work/vars"
echo 'stage=integration' > "$work/labels"
run run -d --name source --env-file "$work/vars" --label-file "$work/labels" -v "$work/bind:/mounted" alpine:3.22 sleep 300
run exec source sh -c 'echo "$MESSAGE" >/msg; rm /etc/alpine-release'
run cp source:/msg "$work/from-container"
grep -x from_file "$work/from-container"
run diff source | grep -x 'D /etc/alpine-release'
run pause source
run commit -m 'preserve labels' source captured
run ps | grep source | grep Paused
run create --name extra --label stage=integration alpine:3.22
extra=$(container_id extra)
run container prune -f --filter label=stage=integration | grep -x "$extra"
run unpause source
run exec source true
run stop -t 1 source
run run --name replay captured sh -c 'test ! -e /mounted/private && test ! -e /etc/alpine-release && test "$(cat /msg)" = from_file'
run export replay -o "$work/replay.tar"
tar -xOf "$work/replay.tar" msg | grep -x from_file
replay=$(container_id replay)
source=$(container_id source)
run container prune -f --filter label=stage=integration > "$work/deleted"
grep -x "$replay" "$work/deleted"
grep -x "$source" "$work/deleted"
run image inspect captured >/dev/null
run run --rm captured sh -c 'test "$(cat /msg)" = from_file'
