#!/bin/sh
set -eu
binary=$1
archive=$2
work=$(mktemp -d)
export BOCKER_HOME="$work/store"
run() { PATH=/no-external-engine "$binary" "$@"; }
trap 'rm -rf -- "$work"' EXIT
run load -i "$archive"
run run --name changed alpine:3.22 sh -c 'printf abcde >/changed; ln /changed /hard; rm /etc/alpine-release'
id=$(run inspect changed | sed -n 's/.*"Id": "\([a-f0-9]\{64\}\)".*/\1/p')
test "${#id}" = 64
run container prune -f >"$work/report"
cat "$work/report"
grep -Fx "$id" "$work/report"
grep -Fx 'Total reclaimed space: 5B' "$work/report"
