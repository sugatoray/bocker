#!/bin/sh
# Run the Dockerfile, TCP publishing, and Compose workflows without an engine.
set -eu
bocker=${1:?Bocker binary path required}
archive=${2:?Docker archive path required}
temporary=$(mktemp -d)
export BOCKER_HOME="$temporary/store"
run() { PATH=/no-external-engine "$bocker" "$@"; }
cleanup() {
    if [ -f "$temporary/app/compose.yaml" ]; then
        run compose -p workflow -f "$temporary/app/compose.yaml" down || true
    fi
    run stop --time 1 published || true
    run rm published || true
    rm -rf "$temporary"
}
trap cleanup EXIT
run load -i "$archive"
mkdir "$temporary/app"
cat > "$temporary/app/Dockerfile" <<'DOCKERFILE'
FROM alpine:3.22 AS base
WORKDIR /srv
COPY respond respond
RUN chmod 755 respond && printf built > content
FROM base
ENV MESSAGE=hello
CMD ["nc", "-lk", "-p", "8080", "-e", "/srv/respond"]
DOCKERFILE
cat > "$temporary/app/respond" <<'SERVER'
#!/bin/sh
cr=$(printf '\r')
while IFS= read -r header; do
    [ "$header" != "$cr" ] || break
done
printf 'HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n'
printf '%s:' "$MESSAGE"
cat /srv/content
SERVER
run build -t workflow:web "$temporary/app"
if ! run run -d --name published -p 0:8080 workflow:web; then
    run logs published || true
    cat "$BOCKER_HOME/containers/published/ports.log" 2>/dev/null || true
    exit 1
fi
address=$(run port published 8080)
[ "$(wget -qO- "http://$address/")" = 'hello:built' ]
run stop --time 1 published
run rm published

cat > "$temporary/app/compose.yaml" <<'COMPOSE'
services:
  worker:
    image: alpine:3.22
    command: ["sh", "-c", "printf persistent > /data/message; echo saved; exec sleep 300"]
    volumes: ["work:/data"]
  web:
    image: workflow:web
    build: .
    depends_on: [worker]
    environment:
      MESSAGE: world
    ports: ["0:8080"]
volumes:
  work: {}
COMPOSE
project() { run compose -p workflow -f "$temporary/app/compose.yaml" "$@"; }
project config | grep -F "published: '0'"
project up -d --build web
project ps | grep -F workflow-worker-1
project ps | grep -F workflow-web-1
address=$(run port workflow-web-1 8080)
[ "$(wget -qO- "http://$address/")" = 'world:built' ]
project logs worker | grep -F 'worker-1  | saved'
# What `config` prints is the same project, and a dry run changes nothing.
project config -o "$temporary/printed.yaml"
run compose -f "$temporary/printed.yaml" --project-directory "$temporary/app" config | diff "$temporary/printed.yaml" -
project --dry-run down --volumes 2>&1 | grep -F 'Volume workflow_work Removed'
project --dry-run up -d web 2>&1 | grep -F 'Container workflow-web-1 Running'
project down
[ "$(project ps | wc -l)" -eq 1 ]
volume="$BOCKER_HOME/volumes/workflow_work"
[ "$(cat "$volume/_data/message")" = 'persistent' ]
project down --volumes
[ ! -e "$volume" ]
# The settings that are also options of `run`, and sharing with a service.
cat > "$temporary/app/compose.yaml" <<'COMPOSE'
services:
  side:
    image: alpine:3.22
    command: ["sh", "-c", "ps -o args; cat /dev/shm/file"]
    network_mode: none
    pid: "service:main"
    ipc: "service:main"
    depends_on: {main: {condition: service_healthy}}
  main:
    image: alpine:3.22
    command: ["sh", "-c", "echo shared > /dev/shm/file; umask; hostname; ulimit -n; cat /sys/class/net/eth0/address; exec sleep 300"]
    hostname: here
    labels: {kind: test}
    ipc: shareable
    umask: 027
    ulimits: {nofile: 300}
    tmpfs: /scratch
    networks: {first: {priority: 2, mac_address: "02:42:ac:11:00:0b"}, second: }
    healthcheck:
      test: ["CMD", "test", "-s", "/dev/shm/file"]
      start_period: 20s
      start_interval: 200ms
networks: {first: , second: }
COMPOSE
project up -d
[ "$(run wait workflow-side-1)" = 0 ]
run logs workflow-side-1 | grep -Fx 'sleep 300'
run logs workflow-side-1 | grep -Fx shared
run logs workflow-main-1 > "$temporary/main.log"
printf '0027\nhere\n300\n02:42:ac:11:00:0b\n' > "$temporary/expected.log"
cmp "$temporary/expected.log" "$temporary/main.log"
run exec workflow-main-1 grep -F ' /scratch tmpfs ' /proc/mounts
[ "$(run ps -q --filter label=kind=test | wc -l)" -eq 1 ]
project down
# Volumes, networks, secrets and configs of their own.
mkdir "$temporary/app/site"
echo page > "$temporary/app/site/index"
echo from-file > "$temporary/app/key.txt"
run volume create theirs
run network create --subnet 10.98.0.0/24 shared-net
cat > "$temporary/app/compose.yaml" <<'COMPOSE'
services:
  app:
    image: alpine:3.22
    read_only: true
    command:
      - sh
      - -c
      - |
        cat /run/secrets/file /run/secrets/variable /etc/app/app.conf /site/index
        stat -c '%a %u' /run/secrets/variable /run/secrets/closed
        touch /site/new 2>/dev/null || echo read-only
        grep -c ' /scratch tmpfs .*size=1024k' /proc/mounts
        ip -4 -o addr show | grep -o '10\.9[78]\.[0-9.]*/' | sort
    networks: {own: {ipv4_address: 10.97.0.9}, shared: {ipv4_address: 10.98.0.9}}
    volumes:
      - {type: bind, source: ./site, target: /site, read_only: true}
      - {type: volume, source: theirs, target: /theirs}
      - {type: volume, source: named, target: /named}
      - {type: tmpfs, target: /scratch, tmpfs: {size: 1m}}
    secrets:
      - file
      - variable
      - {source: variable, target: closed, mode: 0400}
    configs: [{source: text, target: /etc/app/app.conf}]
volumes:
  theirs: {external: true}
  named: {name: chosen, labels: {kind: test}}
networks:
  own: {name: own-net, ipam: {config: [{subnet: 10.97.0.0/24, gateway: 10.97.0.5}]}}
  shared: {external: true, name: shared-net}
secrets:
  file: {file: ./key.txt}
  variable: {environment: APP_TOKEN}
configs:
  text: {content: "for ${APP_NAME:-nobody}\n"}
COMPOSE
export APP_TOKEN='from-variable
'
project up -d
[ "$(run wait workflow-app-1)" = 0 ]
run logs workflow-app-1 > "$temporary/app.log"
cat > "$temporary/expected.log" <<'OUTPUT'
from-file
from-variable
for nobody
page
444 0
400 0
read-only
1
10.97.0.9/
10.98.0.9/
OUTPUT
diff "$temporary/expected.log" "$temporary/app.log"
[ "$(run volume ls -q --filter label=kind=test)" = chosen ]
project down --volumes
[ "$(run volume ls -q)" = theirs ]
run network inspect shared-net > /dev/null
if run network inspect own-net 2> /dev/null; then exit 1; fi
run network rm shared-net
run volume rm theirs
# The settings of a build.
mkdir "$temporary/app/image"
cat > "$temporary/app/image/Dockerfile" <<'DOCKERFILE'
FROM alpine:3.22 AS wanted
ARG NAME=nobody
RUN --mount=type=secret,id=variable --mount=type=secret,id=key \
    cat /run/secrets/variable /run/secrets/key > /made; \
    echo "$NAME" >> /made; grep -o '1.2.3.4.*' /etc/hosts >> /made; ulimit -n >> /made; \
    df -k /dev/shm | tail -n 1 | tr -s ' ' | cut -d ' ' -f 2 >> /made
CMD ["cat", "/made"]
FROM wanted
RUN false
DOCKERFILE
cat > "$temporary/app/compose.yaml" <<'COMPOSE'
services:
  app:
    network_mode: none
    build:
      context: image
      target: wanted
      args: {NAME: }
      secrets: [variable, {source: file, target: key}]
      extra_hosts: {somewhere: 1.2.3.4}
      ulimits: {nofile: 100}
      shm_size: 2m
      tags: ["workflow:built"]
secrets:
  file: {file: ./key.txt}
  variable: {environment: APP_TOKEN}
COMPOSE
NAME=somebody project build app
[ "$(project build -q --build-arg NAME=quiet)" = '' ]
run run --rm --network none workflow:built > "$temporary/app.log"
printf 'from-variable\nfrom-file\nquiet\n1.2.3.4\tsomewhere\n100\n2048\n' > "$temporary/expected.log"
diff "$temporary/expected.log" "$temporary/app.log"
# A project with an included file, and a service that extends one of it.
mkdir "$temporary/app/part"
echo 'FROM_PART=hello' > "$temporary/app/part/.env"
echo 'part-file' > "$temporary/app/part/key.txt"
cat > "$temporary/app/part/compose.yaml" <<'COMPOSE'
services:
  base:
    image: alpine:3.22
    network_mode: none
    environment: [FROM_PART]
    volumes: ["./key.txt:/key.txt:ro"]
    command: [cat, /key.txt]
COMPOSE
cat > "$temporary/app/compose.yaml" <<'COMPOSE'
include: [part/compose.yaml]
services:
  app:
    extends: base
    command: [sh, -c, 'cat /key.txt; echo "$$FROM_PART"']
COMPOSE
project run --rm app > "$temporary/app.log"
printf 'part-file\nhello\n' > "$temporary/expected.log"
diff "$temporary/expected.log" "$temporary/app.log"

# What `watch` copies belongs to the user of the container, and so it can
# change what that user made.
mkdir "$temporary/app/watched"
cat > "$temporary/app/compose.yaml" <<'COMPOSE'
services:
  app:
    image: alpine:3.22
    network_mode: none
    user: nobody
    stop_grace_period: 0s
    command: [sh, -c, 'mkdir -p /tmp/own/old && echo old > /tmp/own/new && exec sleep 1000']
    develop: {watch: [{action: sync, path: watched, target: /tmp/own}]}
COMPOSE
mkdir "$temporary/app/watched/old"
# Not through `run`: another user needs `newuidmap`, and `$!` is Bocker itself.
export COMPOSE_PROJECT_NAME=workflow COMPOSE_FILE="$temporary/app/compose.yaml"
"$bocker" compose watch > "$temporary/watch.log" 2>&1 &
watch=$!
waits() {
    tries=0
    until "$@"; do
        tries=$((tries + 1))
        if [ "$tries" = 100 ]; then
            cat "$temporary/watch.log"
            exit 1
        fi
        sleep 0.2
    done
}
waits grep -q 'Watch enabled' "$temporary/watch.log"
rmdir "$temporary/app/watched/old"
echo new > "$temporary/app/watched/new"
chmod 600 "$temporary/app/watched/new"
synced() { [ "$("$bocker" compose exec -T app sh -c 'cat /tmp/own/new; ls /tmp/own; stat -c %U /tmp/own/new')" = 'new
new
nobody' ]; }
waits synced
kill "$watch"
wait "$watch" || true
"$bocker" compose down
echo 'Bocker build, publish, and Compose workflows passed'
