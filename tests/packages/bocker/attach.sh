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
run run -di --name worker alpine:3.22 sh -c 'echo before; read -r answer; echo "after $answer"'
run logs worker | grep -Fx before
printf 'hello\n' | run container attach worker >"$work/result"
cat "$work/result"
test "$(cat "$work/result")" = 'after hello'
run container wait worker | grep -Fx 0
run logs worker | grep -Fx 'after hello'
