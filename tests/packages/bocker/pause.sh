#!/bin/sh
# Run as an unprivileged user with a delegated cgroup v2 subtree.
set -eu
bocker=${1:?absolute Bocker path required}
archive=${2:?Alpine archive required}
work=$(mktemp -d)
export BOCKER_HOME="$work/store"
run() { PATH=/no-external-engine "$bocker" "$@"; }
cleanup() {
    run unpause clock >/dev/null 2>&1 || true
    run kill clock >/dev/null 2>&1 || true
    run rm clock >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
mkdir "$work/data"
run load -i "$archive"
run run -d --name clock -v "$work/data:/data" alpine:3.22 sh -c 'while :; do echo tick >> /data/log; sleep 0.1; done'
sleep 1
test -s "$work/data/log"
run pause clock
run ps | grep clock | grep paused
cp "$work/data/log" "$work/frozen"
sleep 1
cmp "$work/frozen" "$work/data/log"
run container unpause clock
sleep 1
test "$(wc -l < "$work/data/log")" -gt "$(wc -l < "$work/frozen")"
run container pause clock
run stop -t 1 clock
run rm clock
