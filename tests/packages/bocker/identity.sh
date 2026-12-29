#!/bin/sh
# Run with a rootless Linux user, an absolute CLI path, and an Alpine Docker archive.
set -eu
binary=$1
archive=$2
work=$(mktemp -d)
export BOCKER_HOME="$work/store"
run() { PATH=/no-external-engine "$binary" "$@"; }
container_id() { run inspect "$1" | sed -n 's/.*"Id": "\([a-f0-9]\{64\}\)".*/\1/p'; }
cleanup() {
    run kill "${id:-original}" >/dev/null 2>&1 || true
    run rm "${id:-original}" >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
run load -i "$archive"
run create --name original alpine:3.22 sh -c 'echo ready; exec sleep 300'
id=$(run inspect original | sed -n 's/.*"Id": "\([a-f0-9]\{64\}\)".*/\1/p')
test "${#id}" = 64
short=$(printf '%.12s' "$id")
run start "$short"
run ps | grep -F "$short" | grep -F original
run exec "$id" sh -c 'echo persistent >/data'
run container rename "$short" renamed
run create --name original alpine:3.22 true
replacement=$(container_id original)
run container prune --force | grep -Fx "$replacement"
run exec renamed sh -c 'test "$(cat /data)" = persistent'
run ps | grep -F "$short" | grep -F renamed
run cp "$short:/data" "$work/content"
grep -Fx persistent "$work/content"
run logs "$id" | grep -Fx ready
run stop -t 1 "$short"
run wait "$id"
run rm "$short"
