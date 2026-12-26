#!/bin/sh
set -eu
binary=$1
archive=$2
work=$(mktemp -d)
export BOCKER_HOME="$work/store"
run() { PATH=/no-external-engine "$binary" "$@"; }
cleanup() {
    run kill work >/dev/null 2>&1 || true
    run rm work >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
run load -i "$archive"
run run -d --name work alpine:3.22 sh -c 'sleep 300 & wait'
run stats --no-stream --format json work | tee "$work/sample"
grep -F '"PIDs":"2"' "$work/sample"
run container stats --no-stream --format '{{.Name}} {{.PIDs}}' | grep -Fx 'work 2'
run kill work
run wait work
run stats --no-stream -a --format '{{.Name}} {{.PIDs}}' | grep -Fx 'work 0'
