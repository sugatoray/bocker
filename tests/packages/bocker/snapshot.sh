#!/bin/sh
set -eu
bocker=$1
archive=$2
work=$(mktemp -d)
export BOCKER_HOME="$work/store"
run() { PATH=/no-external-engine "$bocker" "$@"; }
cleanup() {
    run kill changes >/dev/null 2>&1 || true
    run rm changes >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
run load -i "$archive"
mkdir "$work/bind"
echo private > "$work/bind/private"
run run -d --name changes -e KEEP=yes -v "$work/bind:/mounted" alpine:3.22 sleep 300
run exec changes sh -c 'mkdir -p /root/demo/nested; echo added >/root/demo/nested/example; touch /etc/alpine-release; rm -rf /etc/profile.d'
run container diff changes > "$work/actual"
cat > "$work/expected" <<'EXPECTED'
C /etc
C /etc/alpine-release
D /etc/profile.d
A /mounted
C /root
A /root/demo
A /root/demo/nested
A /root/demo/nested/example
EXPECTED
cat "$work/actual"
cmp "$work/expected" "$work/actual"
run commit --pause=false -c 'ENV ADDED=ok' changes snapshot:live
run run --rm snapshot:live sh -c 'test "$KEEP:$ADDED" = yes:ok && test ! -e /mounted/private && test ! -e /etc/profile.d && test "$(cat /root/demo/nested/example)" = added'
if [ "${BOCKER_TEST_FREEZER:-0}" = 1 ]; then
    run commit changes snapshot:paused
    run exec changes true
fi
run stop -t 1 changes
run container commit changes snapshot:stopped
run run --rm snapshot:stopped sh -c 'test ! -e /etc/profile.d && test -f /root/demo/nested/example'
