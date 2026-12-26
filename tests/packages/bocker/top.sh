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
run top work >"$work/default"
cat "$work/default"
grep -F 'sleep 300' "$work/default"
run container top work -eo pid,ppid,comm >"$work/columns"
cat "$work/columns"
test "$(wc -l <"$work/columns")" -eq 3
grep -E '[[:space:]]sleep$' "$work/columns"
