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
run run -dit --name worker alpine:3.22 sh -c 'test -t 0 && test -t 1 || exit 17; echo ready; read -r msg; echo "reply $msg"'
for step in run start restart; do
    case "$step" in
        start) run start worker ;;
        restart) run restart worker ;;
    esac
    printf '%s\n' "$step" | run attach worker >"$work/result"
    tr -d '\r' <"$work/result" | grep -Fx "reply $step"
    run wait worker | grep -Fx 0
done
run logs worker | tr -d '\r' | grep -Fx 'reply restart'
