#!/bin/sh
# Run with a Skopeo OCI archive of Alpine whose reference is alpine-smoke.
set -eu
bocker=${1:?Bocker binary path required}
archive=${2:?OCI archive path required}
temporary=$(mktemp -d)
trap 'rm -rf "$temporary"' EXIT
export BOCKER_HOME="$temporary/source"
run() { PATH=/no-external-engine "$bocker" "$@"; }

run load -i "$archive"
run images | grep -F 'alpine-smoke:latest'
test "$(run run --pull=never --rm alpine-smoke sh -c 'printf "running from an OCI archive"')" = 'running from an OCI archive'
run image inspect alpine-smoke > "$temporary/original.json"
run save --format oci -o "$temporary/exported.tar" alpine-smoke

export BOCKER_HOME="$temporary/restored"
run load -i "$temporary/exported.tar"
run image inspect alpine-smoke > "$temporary/restored.json"
cmp "$temporary/original.json" "$temporary/restored.json"
test "$(run run --pull=never --rm alpine-smoke sh -c 'printf "running from a Bocker OCI export"')" = 'running from a Bocker OCI export'
echo 'Bocker OCI archive runtime checks passed'
