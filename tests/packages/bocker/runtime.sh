#!/bin/sh
# Use an exported Alpine image and an absolute path to the Bocker binary.
set -eu
bocker=${1:?Bocker binary path required}
archive=${2:?Docker archive path required}
temporary=$(mktemp -d)
export BOCKER_HOME="$temporary/store"
# Prove the bundled runtime can start even if neither Docker nor Podman is on PATH.
run() { PATH=/no-external-engine "$bocker" "$@"; }
cleanup() {
    run stop --time 1 smoke >/dev/null 2>&1 || true
    run rm smoke >/dev/null 2>&1 || true
    run stop --time 1 stream >/dev/null 2>&1 || true
    run rm stream >/dev/null 2>&1 || true
    run rm exits >/dev/null 2>&1 || true
    rm -rf "$temporary"
}
trap cleanup EXIT
run load -i "$archive"
run images | grep -F alpine:3.22
run create --pull=never --name import-source docker.io/library/alpine:3.22
tar -cf "$temporary/rootfs.tar" -C "$BOCKER_HOME/containers/import-source/rootfs" .
run rm import-source
image_id=$(run import -m 'runtime snapshot' -c 'ENV IMPORTED="running from imported rootfs"' \
    -c 'WORKDIR /from-import/nested' \
    -c 'CMD ["/bin/sh","-c","test \"$PWD\" = /from-import/nested && printf %s \"$IMPORTED\""]' \
    "$temporary/rootfs.tar" smoke/imported)
short_id=$(printf '%.12s' "${image_id#sha256:}")
test "$(run run --pull=always --rm "$short_id")" = 'running from imported rootfs'
run image history --format json smoke/imported | grep -F '"Comment":"runtime snapshot"'
run rmi smoke/imported
test "$(run run --rm alpine:3.22 sh -c 'test "$$" -eq 1 && printf "container PID is 1"')" = 'container PID is 1'
set +e
run run --pull=never --rm alpine:3.22 sh -c 'exit 37'
status=$?
set -e
test "$status" -eq 37
if [ -t 0 ] && [ -t 1 ]; then
    run run --rm -it alpine:3.22 sh -c 'test -t 0 && test -t 1'
fi
mkdir "$temporary/project"
(
    cd "$temporary/project"
    printf 'written from Linux\n' | run workspace -- alpine:3.22 sh -c 'cat > output.txt'
    test "$(cat output.txt)" = 'written from Linux'
    run workspace --read-only -- alpine:3.22 sh -c 'if touch blocked 2>/dev/null; then exit 50; fi'
)
run run -d --name smoke -e SMOKE=yes alpine:3.22 sh -c 'echo ready; exec sleep 300'
run ps | grep -F smoke
test "$(run exec smoke sh -c 'printf "%s" "$SMOKE"')" = 'yes'
run logs smoke | grep -Fx ready
run stop --time 1 smoke
run ps -a | grep -F Exited
run image prune --all --force | grep -Fx 'Total reclaimed space: 0B'
run image inspect alpine:3.22 >/dev/null
run restart --time 1 smoke | grep -Fx smoke
run ps | grep -F smoke
run restart --time 1 --signal KILL smoke | grep -Fx smoke
run ps | grep -F smoke
run kill smoke | grep -Fx smoke
test "$(run wait smoke)" = 137
run rm smoke
run run -d --name stream alpine:3.22 sh -c 'echo first; sleep 3; echo second'
timeout 20 env PATH=/no-external-engine "$bocker" logs --follow stream > "$temporary/stream.log"
printf 'first\nsecond\n' > "$temporary/expected.log"
cmp "$temporary/expected.log" "$temporary/stream.log"
test "$(run wait stream)" = 0
run rm stream
run run -d --name exits alpine:3.22 sh -c 'exit 37'
test "$(run wait exits)" = 37
run rm exits
# What a container shares with the host or another container.
run run -d --name shares --ipc shareable --umask 027 alpine:3.22 sh -c 'echo shared > /dev/shm/file; exec sleep 300'
test "$(run exec shares sh -c umask)" = 0027
run run -d --name joins --ipc container:shares --pid container:shares alpine:3.22 \
    sh -c 'cat /dev/shm/file; sleep 301 & sleep 1'
test "$(run wait joins)" = 0
run logs joins | grep -Fx shared
# Nothing of it is left in the namespace.
test -z "$(run exec shares ps -o args | grep -F 'sleep 301' || true)"
run stop --time 1 shares
run rm joins shares
test "$(run run --rm --uts host alpine:3.22 hostname)" = "$(cat /proc/sys/kernel/hostname)"
run run --rm --pid host --ipc host alpine:3.22 test -d "/proc/$$"
test "$(run run --rm --sysctl net.core.somaxconn=99 alpine:3.22 cat /proc/sys/net/core/somaxconn)" = 99
# A device of the host, and the volumes of another container.
run run --rm --device /dev/null:/dev/more/null alpine:3.22 sh -c 'test -c /dev/more/null && echo lost > /dev/more/null'
run run --name gives -v /data alpine:3.22 sh -c 'echo given > /data/file'
test "$(run run --rm --volumes-from gives alpine:3.22 cat /data/file)" = given
run run --rm --volumes-from gives:ro alpine:3.22 sh -c '! touch /data/file 2>/dev/null'
run rm -v gives
# A limit for the kept output, and only one of the streams.
run run -d --name limited --log-opt max-size=2k --log-opt max-file=2 alpine:3.22 seq 1 2000
test "$(run wait limited)" = 0
test "$(run logs limited | tail -n 1)" = 2000
test "$(run logs limited | wc -l)" -lt 1000
run rm limited
test -z "$(run run --rm -a stderr alpine:3.22 echo hidden)"
# The kernel's view of the container, read-only.
test "$(run run --rm alpine:3.22 ls /sys/class/net)" = lo
run run --rm alpine:3.22 sh -c 'test -e /sys/fs/cgroup/cgroup.controllers && ! touch /sys/fs/cgroup/x 2>/dev/null'
run run --rm --network host alpine:3.22 sh -c 'test -d /sys/class/net/lo && ! mkdir /sys/fs/cgroup/x 2>/dev/null'
run network create long
run run --rm --network name=long,alias=one,mac-address=02:42:ac:11:00:0b alpine:3.22 \
    sh -c 'grep -Fx 02:42:ac:11:00:0b /sys/class/net/eth0/address'
run network rm long
run image rm alpine:3.22
test "$(run images | wc -l)" -eq 1
