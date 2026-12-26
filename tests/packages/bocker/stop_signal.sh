#!/bin/sh
set -eu
binary=$1
archive=$2
work=$(mktemp -d)
export BOCKER_HOME="$work/store"
run() { PATH=/no-external-engine "$binary" "$@"; }
cleanup() {
    run rm -f worker >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
run load -i "$archive"
run run -d --name worker --stop-signal SIGUSR1 --stop-timeout 3 alpine:3.22 sh -c 'trap "exit 42" USR1; echo ready; while :; do sleep 0.1; done'
for i in 1 2 3 4 5; do
    if run logs worker | grep -q ready; then break; fi
    sleep 1
done
run logs worker | grep -Fx ready
run stop worker
run wait worker | grep -Fx 42
