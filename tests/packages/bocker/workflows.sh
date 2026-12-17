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
    command: ["sh", "-c", "printf persistent > /data/message; exec sleep 300"]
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
project config | grep -F '0:8080'
project up -d --build web
project ps | grep -F workflow-worker-1
project ps | grep -F workflow-web-1
address=$(run port workflow-web-1 8080)
[ "$(wget -qO- "http://$address/")" = 'world:built' ]
project logs web | grep -F web
project down
[ "$(project ps | wc -l)" -eq 1 ]
volume="$BOCKER_HOME/volumes/workflow_work"
[ "$(cat "$volume/_data/message")" = 'persistent' ]
project down --volumes
[ ! -e "$volume" ]
echo 'Bocker build, publish, and Compose workflows passed'
