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
run run -dit --name worker alpine:3.22 sh -c 'read -r answer; echo "reply $answer"'
status=0
printf 'one-\020\021discard' | run attach worker 2>"$work/escape" || status=$?
test "$status" = 1
grep -Fx "read escape sequence" "$work/escape"
status=0
printf 'two-\001\002discard' | run container attach --detach-keys ctrl-a,ctrl-b worker 2>"$work/escape" || status=$?
test "$status" = 1
grep -Fx "read escape sequence" "$work/escape"
printf 'three\n' | run attach worker > "$work/result"
tr -d '\r' < "$work/result" | grep -Fx 'reply one-two-three'
run wait worker | grep -Fx 0
