#!/bin/sh
set -eu
binary=$1
archive=$2
work=$(mktemp -d)
export BOCKER_HOME="$work/store"
run() { PATH=/no-external-engine "$binary" "$@"; }
cleanup() {
    run rm -f first second >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
run load -i "$archive"
for name in first second; do
    run create --name "$name" alpine:3.22 sleep 300
done
printf 'first\nsecond\n' >"$work/expected"
if run container start first missing second >"$work/names" 2>"$work/errors"; then exit 1; fi
grep -F missing "$work/errors"
cmp "$work/names" "$work/expected"
run stop --timeout 1 first second >"$work/names"
cmp "$work/names" "$work/expected"
run start first
run container rm --force first second >"$work/names"
cmp "$work/names" "$work/expected"
test "$(run ps -a | wc -l)" -eq 1
