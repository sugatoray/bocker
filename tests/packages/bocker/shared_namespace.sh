#!/bin/sh
# Verification for networks slice B2b, on a Linux machine where the bundled
# runtime works (not the Cloud host). It answers two questions:
#   1. Does youki accept a spec that joins the network holder's user namespace
#      and an endpoint network namespace by path, with no ID mappings of its own?
#   2. Does that still work when the holder's namespace denies setgroups, which
#      happens when newuidmap/newgidmap are missing?
# Usage: shared_namespace.sh /abs/path/to/bocker alpine-docker-archive.tar
# Needs python3 to edit config.json. Run as a regular user. Prints one result
# line per case; send them back with the youki output shown for failures.
set -eu
bocker=${1:?Bocker binary path required}
archive=${2:?Docker archive path required}
youki=$(dirname "$bocker")/youki
test -x "$youki" || { echo "bundled runtime missing: $youki" >&2; exit 2; }
command -v python3 >/dev/null || { echo "python3 is required" >&2; exit 2; }
temporary=$(mktemp -d)
chmod 700 "$temporary"
export BOCKER_HOME="$temporary/store"
runtime_root="$temporary/runtime"
run() { PATH=/no-external-engine "$bocker" "$@"; }
request() { "$bocker" internal-network-request "$1"; }
field() { python3 -c 'import json,sys; print(json.loads(sys.argv[1])[sys.argv[2]])' "$1" "$2"; }

stop_holder() {
    if [ -S "$BOCKER_HOME/network/holder.sock" ]; then
        pid=$(field "$(request '{"op":"status"}')" pid)
        kill -9 "$pid" 2>/dev/null || true
        rm -f "$BOCKER_HOME/network/holder.sock"
    fi
}
cleanup() {
    for id in b2check-denied b2check-mapped; do
        "$youki" --root "$runtime_root" delete --force "$id" >/dev/null 2>&1 || true
    done
    stop_holder
    rm -rf "$temporary"
}
trap cleanup EXIT

run load -i "$archive" >/dev/null

# check NAME CONTAINER_HEX ADDRESS PATH_FOR_THE_CLIENT
check() {
    name=$1 hex=$2 address=$3 client_path=$4
    stop_holder
    run create --pull=never --name "$name" docker.io/library/alpine:3.22 >/dev/null
    bundle="$BOCKER_HOME/containers/$name"
    reply=$(PATH="$client_path" request "{\"op\":\"attach\",\"container\":\"$hex\",\"endpoints\":[{\"network_id\":\"1111111111111111111111111111111111111111111111111111111111111111\",\"address\":\"$address\",\"prefix_len\":16,\"gateway\":\"172.30.0.1\"}]}")
    if [ "$(field "$reply" ok)" != True ]; then
        echo "$name: holder attach failed: $reply"
        return
    fi
    holder=$(field "$(request '{"op":"status"}')" pid)
    setgroups=$(cat "/proc/$holder/setgroups")
    python3 - "$bundle/config.json" "$(field "$reply" userns_path)" "$(field "$reply" netns_path)" <<'PY'
import json, sys
path, user, net = sys.argv[1:]
spec = json.load(open(path))
linux = spec["linux"]
linux.pop("uidMappings", None)
linux.pop("gidMappings", None)
spaces = [ns for ns in linux["namespaces"] if ns["type"] not in ("user", "network")]
spaces += [{"type": "user", "path": user}, {"type": "network", "path": net}]
linux["namespaces"] = spaces
spec["process"]["terminal"] = False
spec["process"]["args"] = ["/bin/sh", "-c",
    "echo uid_map: $(cat /proc/self/uid_map); ip -4 -o addr show eth0; id"]
json.dump(spec, open(path, "w"), indent=2)
PY
    log="$temporary/$name.log"
    if "$youki" --root "$runtime_root" run -b "$bundle" "$name" >"$log" 2>&1 </dev/null; then
        if grep -q "inet $address/16" "$log"; then
            echo "$name: STARTED, joined the holder namespaces (holder setgroups=$setgroups)"
        else
            echo "$name: STARTED but eth0 lacks $address (holder setgroups=$setgroups)"
        fi
    else
        hint=no
        grep -qi setgroups "$log" && hint=yes
        echo "$name: FAILED (holder setgroups=$setgroups, output mentions setgroups: $hint)"
    fi
    sed 's/^/    /' "$log"
}

# Case 1: no newuidmap/newgidmap for the client, so the holder maps only this
# user and denies setgroups.
check b2check-denied aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa 172.30.0.2 /no-uidmap

# Case 2: the client's own PATH, which maps subordinate ranges when the tools
# and /etc/subuid entries exist.
if command -v newuidmap >/dev/null && command -v newgidmap >/dev/null; then
    check b2check-mapped bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb 172.30.0.3 "$PATH"
else
    echo "b2check-mapped: SKIPPED (newuidmap/newgidmap not installed; install the uidmap package)"
fi
