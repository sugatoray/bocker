# Acceptance test on macOS and Windows

This guide tests a Bocker release on a real Mac and on a real Windows computer. CI cannot do this, because its Macs and Windows computers cannot start the VM.

- Do the test after the VM images are built from the final commit, and before you publish to npm.
- Each part takes about 30 minutes, without the downloads.
- Write the result of each step in the [report](#report). If a step fails, continue with the next one.
- Build the VM images after all pull requests of the release are merged. Older images fail some steps.
- The commands use version 0.40.0. Change it for a later release.

> **Caution:** step 2 of each part deletes the Bocker VM on that computer, with its images, containers and volumes. Save what you want to keep first, with `bocker save -o FILE IMAGE`.

## Get the packages

You need two successful runs from the same commit: **Bocker VM image release**, and **Bocker npm publish** with `mode=stage` or `mode=dry-run`. The files of a `stage` run are the ones that npm holds for approval. See [Running it](PUBLISH.md#running-it). Neither needs a published release.

Set `VM_RUN` and `NPM_RUN` to their run IDs. Then download the packages. You need the GitHub CLI.

**Mac.** For an Intel Mac, replace `arm64` with `x64`, here and in the steps.

```sh
mkdir -p ~/bocker-uat && cd ~/bocker-uat
gh run download "$NPM_RUN" -R sugatoray/bocker -n npm-linux -D pkgs
gh run download "$NPM_RUN" -R sugatoray/bocker -n npm-darwin-arm64 -D pkgs
gh run download "$VM_RUN" -R sugatoray/bocker -n bocker-vm-npm -D pkgs
```

**Windows (PowerShell).** Set `$VM_RUN` and `$NPM_RUN`.

```powershell
mkdir ~\bocker-uat; cd ~\bocker-uat
gh run download $NPM_RUN -R sugatoray/bocker -n npm-linux -D pkgs
gh run download $VM_RUN -R sugatoray/bocker -n bocker-vm-npm -D pkgs
```

`npm-linux` also contains the launcher and the Windows packages.

## Part 1: Mac

**With the script.** [`scripts/uat_mac.sh`](../scripts/uat_mac.sh) does steps 3 to 20 and step 24, and prints `PASS` or `FAIL` for each one. It installs Bocker in `.trash/tmp/` and uses a VM of its own, so you don't need steps 1 and 2, and your own VM stays as it is. Ports 18081 to 18084, 8000, 3000 and 8080 must be free. Run it in a real terminal window from the top folder of this repository, because the last steps ask you to type and to resize the window:

```sh
bash scripts/uat_mac.sh 0.40.0 ~/bocker-uat/pkgs   # the packages from above
bash scripts/uat_mac.sh 0.40.0                     # after the release, from npm
```

The script stops its isolated VM when it finishes.

**The steps that need time or a restart.** [`scripts/uat_mac_more.sh`](../scripts/uat_mac_more.sh) does steps 21 to 23, 29 and 30, with another VM of its own. Run it in the same way, with the packages or without. It lets the Mac sleep, asks you to restart it, and waits for a day of use, so run the same command again until it says that every step is done. To do one step again, add its number.

```sh
bash scripts/uat_mac_more.sh 0.40.0        # the next steps
bash scripts/uat_mac_more.sh 0.40.0 22     # only step 22
```

Steps 25 to 28, 31 and 32 require the manual setup below.

**By hand.** Use a new terminal window. No `BOCKER_*` variable must be set: `env | grep BOCKER` prints nothing.

| Step | Do this | Expected result |
| --- | --- | --- |
| 1 | `sw_vers; uname -m; node --version` | Write them in the report. |
| 2 | `bocker machine rm --force` (only if Bocker is installed) | `Bocker VM removed` |
| 3 | `npm install --global ./pkgs/sugatoray-ai-bocker-0.40.0.tgz ./pkgs/bocker-darwin-arm64-0.40.0.tgz ./pkgs/bocker-vm-darwin-arm64-0.40.0.tgz` | No error |
| 4 | `bocker --version; bocker --help` | `bocker 0.40.0`. The help lists `run`, `ps` and `compose`, and does not start the VM. |
| 5 | `time bocker run --rm busybox:1.37 echo hello` | `Starting the Bocker VM...`, then `hello`. Write down the time. |
| 6 | `bocker machine status` | `State: running` |

**7. Shared folder.** Expect `from the Mac`, then `from Linux`.

```sh
echo 'from the Mac' > in.txt
bocker run --rm -v "$PWD:/work" busybox:1.37 sh -c 'cat /work/in.txt; echo from Linux > /work/out.txt'
cat out.txt
```

**8. Terminal.** Run `bocker run -it --rm busybox:1.37 sh`.

- Each line of output and each prompt starts at the left edge of the window.
- Type `stty size`, change the size of the window, and type it again. The numbers change.
- Run `sleep 60` and press Ctrl+C. The shell stays open.
- Type `exit`. The terminal works normally.

**9. Published port, and the end of input.** The server answers only after the client ends its input. Expect `5`. vfkit alone loses that end, and then nothing comes back.

```sh
bocker run -d --name count -p 18081:8081 busybox:1.37 nc -lk -p 8081 -e wc -c
sleep 2
node -e 'require("net").connect({port:18081,host:"127.0.0.1"}).on("data",d=>process.stdout.write(d)).setTimeout(10000,function(){console.log("FAILED: no answer");this.destroy()}).end("hello")'
```

**10. Connections do not collect.** Expect these results:

- The two numbers are almost equal. If the second is higher by hundreds, the step failed.
- `bocker ps` shows the container `count`, five times. If a command says that the guest agent did not respond, the step failed.
- The last command prints `5`, and `grep` prints `0`.

```sh
VFKIT=$(cat ~/.local/share/bocker/machine/vfkit.pid)
lsof -p "$VFKIT" | wc -l
node -e 'const n=require("net");let i=0;(function f(){if(i++<400)n.connect({port:18081,host:"127.0.0.1"},function(){this.destroy();f()}).on("error",e=>{console.log(e.message);f()})})()'
for i in 1 2 3 4 5; do bocker ps; done
node -e 'require("net").connect({port:18081,host:"127.0.0.1"}).on("data",d=>process.stdout.write(d)).setTimeout(10000,function(){console.log("FAILED: no answer");this.destroy()}).end("hello")'
sleep 35
lsof -p "$VFKIT" | wc -l
grep -c "can't relay" ~/.local/share/bocker/machine/ports.log
```

**11. One port forwarder.** Expect ten times `ok`, and then exactly one process.

```sh
for i in 1 2 3 4 5 6 7 8 9 10; do bocker ps >/dev/null && echo ok & done; wait
pgrep -fl internal-port-forwarder
```

**12. Docker tools.** Do this step only if the `docker` command is installed. Expect `hello`, and the prompt comes back immediately.

```sh
bocker system service --host unix:///tmp/bocker-uat.sock &
sleep 5
echo hello | docker -H unix:///tmp/bocker-uat.sock run -i --rm busybox:1.37 cat
kill %1
```

**13. Named network and restart policy.** Expect `ok`, and then three times `tick`.

```sh
bocker network create uat
bocker run -d --name web --network uat --user 1000 -p 18082:8080 busybox:1.37 sh -c 'echo ok > /tmp/index.html; exec httpd -f -p 8080 -h /tmp'
sleep 2; curl -s http://127.0.0.1:18082/
bocker run -d --name again --restart on-failure:2 busybox:1.37 sh -c 'echo tick; exit 3'
sleep 10; bocker logs again
```

**14. Compose with two files.** Expect the output of both services with their names in front. It contains `v1` and `mode=override`. Then Compose stops both services, and the last line is `exit 5`.

```sh
mkdir -p stack/site && cd stack
echo v1 > site/index.html
cat > compose.yaml <<'Y'
services:
  web:
    image: nginx:1.29-alpine
    ports: ["18083:80"]
    volumes: ["./site:/usr/share/nginx/html:ro"]
  job:
    image: busybox:1.37
    command: ["sh", "-c", "sleep 3; wget -qO- http://web/; echo mode=$$MODE; exit 5"]
    depends_on: [web]
Y
cat > compose.override.yaml <<'Y'
services:
  job:
    environment: {MODE: override}
Y
bocker compose up --exit-code-from job; echo "exit $?"
```

**15. Compose commands.** Stay in the folder `stack`. Expect `v1`, `v2`, `one-off`, `v2`, and then a list in which both containers are `Exited`.

```sh
bocker compose up -d web; sleep 3; curl -s http://127.0.0.1:18083/
echo v2 > site/index.html
bocker compose exec web cat /usr/share/nginx/html/index.html
bocker compose run --rm job echo one-off
bocker compose restart web; sleep 3; curl -s http://127.0.0.1:18083/
bocker compose stop; bocker compose ps -a
```

Then run `bocker compose up web`, and press Ctrl+C after 5 seconds. Expect `Gracefully stopping...`, and then the prompt. Last, run `bocker compose down; cd ..`. `bocker ps -a` shows no container with `stack` in its name.

**16. nginx on port 80, `exec` and removal.** Expect `<title>Welcome to nginx!</title>`, then `1000`, then `gone`. nginx starts as root, and its workers use another user.

```sh
bocker run -d --name p80 -p 18084:80 nginx:1.29-alpine
sleep 3; curl -s http://127.0.0.1:18084/ | grep title
bocker exec web id -u
bocker rm -f p80 && echo gone
```

**17. Build cache.** The first build takes more than 10 seconds. The second build shows `Using cache` for steps 2 to 4, and takes about a second. The third build shows `Using cache` only for step 2, and prints the same date as the first one, and `two`.

```sh
mkdir -p cache && cd cache
printf 'FROM busybox:1.37\nRUN sleep 10; date > /built\nCOPY note.txt /note.txt\nRUN cat /built /note.txt\n' > Dockerfile
echo one > note.txt
time bocker build -t uat-cache .
time bocker build -t uat-cache .
echo two > note.txt
time bocker build -t uat-cache .
cd ..
```

**18. Information commands.** Expect a macOS client and a Linux server from the first command, then disk usage, then `running`.

```sh
bocker version
bocker system df
bocker inspect --format '{{.State.Status}}' web
```

**19. Stop and start.** Expect the stop to take a few seconds, or about 10 more if a container ignores its stop signal, with no message that the power was cut. Expect no `vfkit` and no `internal-port-forwarder` after the stop. After the start, expect the containers in the list.

```sh
time bocker machine stop
pgrep -fl 'vfkit|internal-port-forwarder'
bocker machine start
bocker ps -a
```

**20. Start after Ctrl+C.** Expect the list of images, and not a message to stop the VM.

```sh
bocker machine stop
bocker images      # press Ctrl+C after 2 seconds
bocker images
```

**21. Start after a restart of the Mac.** Leave the VM running, restart the Mac, then run `bocker images`. Expect `Starting the Bocker VM...` and the list.

**22. Sleep.** Let the Mac sleep for 10 minutes with the VM running. Then run `bocker ps`. Expect the list.

**23. Long run.** Leave the VM running for a day of normal use. Then do steps 9 to 11 again. The cause of an earlier outage is not confirmed, so this step matters.

**24. Example Dockerfiles.** You can do this step before the long run. It builds and runs the five [examples](../dockerfiles/README.md). Ports 8000, 3000 and 8080 must be free. Expect these results:

- The five builds succeed.
- The workspace prints `workspace`, and then `ok`.
- The Rust program prints `Hello, Ferris, from Rust in Bocker!`.
- The three servers answer with `Hello from Python in Bocker!`, `Hello from Node.js in Bocker!` and `<h1>Hello from nginx in Bocker!</h1>`.
- `bocker ps` shows `(healthy)` for `ex-web`.

```sh
gh repo clone sugatoray/bocker src -- --depth 1 && cd src
bocker build -f dockerfiles/Dockerfile.workspace -t workspace-example dockerfiles
bocker build -f dockerfiles/Dockerfile.python --network host -t python-example dockerfiles/python
bocker build -f dockerfiles/Dockerfile.node --network host -t node-example dockerfiles/node
bocker build -f dockerfiles/Dockerfile.rust -t rust-example dockerfiles/rust
bocker build -f dockerfiles/Dockerfile.web -t web-example dockerfiles/web
echo 'id -un; touch new && echo ok' | bocker run -i --rm workspace-example
bocker run --rm rust-example Ferris
bocker run -d --name ex-python -p 8000:8000 python-example
bocker run -d --name ex-node -p 3000:3000 node-example
bocker run -d --name ex-web -p 8080:80 web-example
sleep 10
for port in 8000 3000 8080; do curl -s "http://127.0.0.1:$port/" | grep Hello; done
bocker ps
bocker rm -f ex-python ex-node ex-web; cd ..
```

**25. Fixes of 0.34.0.** You can do this step before the long run. Expect these results:

- The build fails, and its error has a `tip:` that says to add `.` to the end of the command.
- The columns of `bocker images` line up.
- `kill` prints `brief` five times, without an error, and the last list has no container `brief`.

```sh
bocker build -t app
bocker images
for i in 1 2 3 4 5; do
  bocker run --rm --name brief busybox:1.37 sleep 60 &
  sleep 3; bocker kill brief; wait
done
bocker ps -a
```

**26. Browser interface in 0.35.0.** Run `bocker ui` with the test VM running. Check that the browser opens on the dashboard and that Images lists the same images as `bocker images` in a second terminal. Open **VM shell**, accept the prompt and run `uname -s`. Expect `Linux`. Type `exit`, stop and start the test VM from the dashboard, then close the page. Check that `bocker ps` still works. From 0.37.0, also choose **CLI reference** and expect a new tab with the help of every command. Then press the version beside the name, which must be the version of `bocker --version`. Choose **Copy report** and paste it in a text editor. Expect your macOS version and the text of `bocker info`, without your computer's name or your user name. Stop the VM, and expect a shorter report that says so. End `bocker ui` with Ctrl+C.

**27. Logins in the keychain (0.36.0).** Copy an access token of a registry such as `ghcr.io`, for a private image there. Expect these results:

- `login` prints `Login succeeded` without a warning.
- Keychain Access has an entry `Bocker` with the account `https://ghcr.io`.
- The pull succeeds, and so does a pull of the same image in `bocker ui`.
- After `logout`, the entry is gone and the pull fails.

```sh
pbpaste | bocker login ghcr.io -u USER --password-stdin
bocker pull ghcr.io/USER/IMAGE
bocker logout ghcr.io
bocker pull ghcr.io/USER/IMAGE
```

**28. HTTPS for the local registry (0.36.0).** Make an account with `bocker registry user add` first. Expect these results:

- `setup` lists the login keychain and asks. macOS then asks for your password.
- `status` shows `trusted: your login keychain`.
- Safari, Chrome and Firefox open `https://127.0.0.1:5000` without a warning. Restart them first.
- **My registry** in `bocker ui` shows the address with `https://`.
- `login` works without `--insecure-registry`.
- After `remove`, Keychain Access has no entry `Bocker on this computer`, and the browsers show a warning again.

```sh
bocker registry https setup
bocker registry https status
bocker registry serve --https    # Leave it open, and use another terminal
bocker login 127.0.0.1:5000 -u USER --password-stdin
bocker registry https remove
```

**29. Docker parity (0.37.0).** Use the VM image of the same version. Expect these results:

- The first four commands print `127`, `126`, `1` and `125` on their last line.
- `run -d` prints an ID of 64 characters. `bocker ps` shows the same container with a name of two words, such as `dreamy_saha`.
- `logs` prints one line: a time, and `second`. `exec` prints `1` and `/tmp`.
- `hostname` prints `box`.
- `ls -1 / | head -3` prints three names. The next command stops with an error about the terminal, and `1`.

```sh
bocker run --rm busybox:1.37 nosuch; echo $?
bocker run --rm busybox:1.37 /etc; echo $?
bocker stop ghost; echo $?
bocker ps --nosuch; echo $?
id=$(bocker run -d busybox:1.37 sh -c 'echo first; echo second; sleep 600'); echo "$id"
sleep 2; bocker logs -t --tail 1 "$id"
bocker exec -e A=1 -w /tmp "$id" sh -c 'echo $A; pwd'
bocker ps
bocker rm -f "$id"
bocker run --rm -h box busybox:1.37 hostname
bocker run -it --rm busybox:1.37 ls -1 / | head -3
echo x | bocker run -it --rm busybox:1.37 cat; echo $?
```

Then test the keys:

- **Ctrl+C.** Start the first command, and press Ctrl+C after 3 seconds. Expect `bye`, and then `3`. `bocker logs slow` also prints `bye`.
- **Leave an `exec`.** Start the last block, and press Ctrl+P and then Ctrl+Q in the shell. Expect `read escape sequence` and the prompt of your Mac. `bocker top keys` still lists two shells.

```sh
bocker run --name slow busybox:1.37 sh -c 'bye() { echo bye; exit 3; }; trap bye INT; while :; do sleep 1; done'; echo $?
bocker logs slow; bocker rm slow
```

```sh
bocker run -dit --name keys busybox:1.37 sh
bocker exec -it keys sh
bocker top keys; bocker rm -f keys
```

Then test two labels. Both must match, or Docker Compose enters the wrong container. Expect only `one`:

```sh
bocker run -d --name one --label app=uat --label part=api busybox:1.37 sleep 600
bocker run -d --name two --label app=uat --label part=db busybox:1.37 sleep 600
bocker ps --filter label=app=uat --filter label=part=api --format '{{.Names}}'
bocker rm -f one two
```

Do the last block only if `docker compose` is installed. Expect `pair-api-1`, and then `pair-db-1`:

```sh
mkdir pair && cd pair
cat > compose.yaml <<'Y'
services:
  api: {image: "busybox:1.37", command: sleep 600}
  db: {image: "busybox:1.37", command: sleep 600}
Y
bocker system service --host unix:///tmp/bocker-uat.sock &
sleep 5; export DOCKER_HOST=unix:///tmp/bocker-uat.sock
docker compose up -d
docker compose exec -T api hostname
docker compose exec -T db hostname
docker compose down; unset DOCKER_HOST; kill %1; cd ..
```

**30. Builds and more of `run` (0.38.0).** Use the VM image of the same version. Expect these results:

- `build -q` prints one line, which starts with `sha256:`. The stage `unused` would fail, but it doesn't run.
- The new image prints `one`, `two`, `a.txt` and `b.txt`.
- `images` prints the columns IMAGE, ID, DISK USAGE, CONTENT SIZE and EXTRA.
- The next commands print `99`, then `0077` and `lo`, then `uid=1000 gid=1000 groups=1000`.
- The log has fewer than 2000 lines, and the last one is `2000`.
- The container on the network has the MAC address `02:42:ac:11:00:0b`, and an address from `10.38.0.129` on.
- `cat /data/x` prints `shared`.

```sh
mkdir uat38 && cd uat38
echo a > a.txt; echo b > b.txt
cat > Dockerfile <<'X'
FROM busybox:1.37 AS base
RUN <<EOF
echo one > /out.txt
echo two >> /out.txt
EOF
FROM busybox:1.37 AS unused
RUN exit 1
FROM busybox:1.37
COPY --from=base --chmod=u+x /out.txt /out.txt
COPY *.txt /notes/
CMD cat /out.txt; ls /notes
X
bocker build -q -t uat38 .
bocker run --rm uat38
bocker images uat38
bocker run --rm --sysctl net.core.somaxconn=99 busybox:1.37 cat /proc/sys/net/core/somaxconn
bocker run --rm --umask 077 busybox:1.37 sh -c 'umask; ls /sys/class/net'
bocker run --rm --user 1000:1000 busybox:1.37 id
bocker run -d --name counter --log-opt max-size=1k --log-opt max-file=2 busybox:1.37 sh -c 'seq 1 2000; sleep 600'
sleep 2; bocker logs counter | wc -l; bocker logs --tail 1 counter
bocker network create --subnet 10.38.0.0/24 --ip-range 10.38.0.128/25 uat38
bocker run --rm --network name=uat38,mac-address=02:42:ac:11:00:0b busybox:1.37 ip addr show eth0
bocker run -d --name data -v /data busybox:1.37 sh -c 'echo shared > /data/x; sleep 600'
sleep 2; bocker run --rm --volumes-from data busybox:1.37 cat /data/x
bocker rm -f -v counter data; bocker network rm uat38; cd ..
```

Then test a container that ignores Ctrl+C. Start the first command, and press Ctrl+C three times after 3 seconds. Expect `got 3 SIGTERM/SIGINTs, forcefully exiting`, and then the prompt. The second command shows no container `deaf` after a few seconds, because `--rm` removes it when it ends.

```sh
bocker run --rm --name deaf busybox:1.37 sh -c 'trap "" INT; sleep 20'
sleep 20; bocker ps -a
```

Last, run `bocker ui`, open **Diagnostics** and press `c` or **Copy report** at once. Expect the whole report in a text editor, not an empty one.

**31. Compose (0.39.0).** Use the VM image of the same version. Expect these results:

- `config --services` prints `clock` and `web`. `clock` comes from the included file.
- `--dry-run up` names the image, the network and both containers, and `ps -a` after it shows no container.
- `up --wait` ends with `exit 0`. `ps` then shows `uat39-web-1`, `uat39-web-2` and `uat39-clock-1`, both of `web` as `(healthy)`, on the ports 18090 and 18091.
- Both `curl` commands print `v1`.
- `exec --index 2` prints `uat` and `secret39`.
- `cat copy.html` prints `v1`, `logs` prints `clock-1  | tick`, and `ls` shows `running(3)`.

```sh
mkdir -p uat39/src uat39/tools && cd uat39
echo v1 > src/index.html
cat > Dockerfile <<'X'
FROM busybox:1.37
COPY src /www
CMD ["httpd", "-f", "-p", "8080", "-h", "/www"]
X
cat > base.yaml <<'Y'
services:
  base: {init: true, hostname: uat, stop_grace_period: 2s}
Y
cat > tools/compose.yaml <<'Y'
services:
  clock: {image: "busybox:1.37", command: [sh, -c, "echo tick; sleep 600"]}
Y
cat > compose.yaml <<'Y'
include: [tools/compose.yaml]
services:
  web:
    extends: {file: base.yaml, service: base}
    build: .
    ports: ["18090-18091:8080"]
    secrets: [token]
    healthcheck: {test: "wget -qO- http://127.0.0.1:8080/", interval: 1s}
    develop:
      watch:
        - {action: sync, path: ./src, target: /www}
        - {action: rebuild, path: Dockerfile}
secrets:
  token: {environment: UAT_TOKEN}
Y
export UAT_TOKEN=secret39
bocker compose config --services
bocker compose --dry-run up -d; bocker compose ps -a
bocker compose up -d --wait --scale web=2; echo "exit $?"
bocker compose ps
curl -s http://127.0.0.1:18090/; curl -s http://127.0.0.1:18091/
bocker compose exec --index 2 web sh -c 'hostname; cat /run/secrets/token; echo'
bocker compose cp web:/www/index.html copy.html; cat copy.html
bocker compose logs clock; bocker compose ls
```

Then follow the files. `watch` also sets `web` back to one container. Expect `v2`, `new`, `404`, and then two different IDs, because the change of the `Dockerfile` makes a new container.

```sh
bocker compose watch > watch.log 2>&1 &
sleep 10; echo v2 > src/index.html; echo new > src/new.txt; sleep 4
curl -s http://127.0.0.1:18090/; curl -s http://127.0.0.1:18090/new.txt
rm src/new.txt; sleep 4; curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:18090/new.txt
bocker compose ps -q web; echo 'LABEL again=yes' >> Dockerfile; sleep 15; bocker compose ps -q web
kill %1; cat watch.log
```

Last, run `bocker compose watch` once more in this terminal. Change `src/index.html` in an editor, and save it several times in a row. In another terminal, `curl -s http://127.0.0.1:18090/` prints the last version after a second or two. Press Ctrl+C: `bocker compose ps` still shows the containers. Then run `bocker compose down --rmi local; cd ..`.

**32. Owners, platforms and the Engine API (0.40.0).** Use the VM image of the same version. Expect these results:

- The container runs as `app`, and its volume holds `built` and `run`, without a `chown` at the start. Files of `app` go out and in with `cp`, and the last `cat` prints `copied`.
- `top` shows `sleep 600`. `/data` in the new image belongs to `app`.

```sh
mkdir uat40 && cd uat40
cat > Dockerfile <<'X'
FROM busybox:1.37
RUN adduser -D app && mkdir -m 700 /data && echo built > /data/file && chown -R app /data
USER app
CMD ["sh", "-c", "echo run >> /data/file; sleep 600"]
X
bocker build -t uat40 .
bocker run -d --name own -v uat40:/data uat40; sleep 2
bocker exec own sh -c 'id -un; cat /data/file'
bocker cp own:/data/file out.txt; cat out.txt
echo copied > in.txt; bocker cp in.txt own:/data/in.txt; bocker exec own cat /data/in.txt
bocker top own -o pid,args
bocker commit --no-pause own uat40:copy; bocker run --rm uat40:copy ls -ld /data
bocker rm -f own; bocker volume rm uat40
```

Then test the platforms of an image. The first tree shows a size for the platform of your Mac (`linux/arm64/v8`) and for `linux/s390x`, and `0B` for the others. The second shows `0B` for `linux/s390x` too, and the third is like the first. The last command prints `aarch64`, or `x86_64` on an Intel Mac.

```sh
bocker pull -q alpine:3.22; bocker pull -q --platform linux/s390x alpine:3.22
bocker images --tree alpine:3.22
bocker save -o both.tar alpine:3.22
bocker rmi --platform linux/s390x -f alpine:3.22; bocker images --tree alpine:3.22
bocker load -i both.tar; bocker images --tree alpine:3.22
bocker run --rm alpine:3.22 uname -m
```

Do the next block only if `docker compose` is installed. Expect `2` networks and `reached`, then the numbers and the sizes of both containers, and last `unsupported log driver "syslog"` with `exit 125`.

```sh
mkdir nets && cd nets
cat > compose.yaml <<'Y'
services:
  web: {image: "busybox:1.37", command: sleep 600, networks: [front, back]}
  db: {image: "busybox:1.37", command: 'sh -c "echo reached > /index.html; httpd -f -h / -p 80"', networks: [back]}
networks: {front: {}, back: {}}
Y
bocker system service --host unix:///tmp/bocker-uat.sock &
sleep 5; export DOCKER_HOST=unix:///tmp/bocker-uat.sock
docker compose up -d
docker compose exec -T web sh -c 'ip -o -4 addr | grep -c eth; wget -qO- http://db/'
docker stats --no-stream
docker ps -s --format '{{.Names}} {{.Size}}'
docker run --rm --log-driver syslog busybox:1.37 true; echo "exit $?"
docker compose down; unset DOCKER_HOST; kill %1; cd ../..
```

Test the start of the VM five times. Each line must print `hello`, and none may say `failed to lookup address information`. `rmi` says `No such image` the first time:

```sh
for i in 1 2 3 4 5; do bocker rmi -f busybox:1.36; bocker machine stop; bocker run --rm busybox:1.36 echo hello; done
```

Last, start `bocker run -d --name ui busybox:1.37 sleep 600`, and run `bocker ui`:

1. **Containers** shows the CPU and memory of `ui` after a few seconds.
2. On the page of `ui`, open **Terminal**. Type `top`, and resize the window. Open another section and come back: `top` still runs. Close the page, and check that `bocker top ui` shows only `sleep 600` after a few seconds.
3. Create a volume in **Volumes**, and a network with the subnet `10.40.0.0/24` in **Networks**. `bocker volume ls` and `bocker network inspect NAME` show them. Remove both, and then `bocker rm -f ui`.

### If the VM stops answering

Do this **before** `bocker machine stop`, because the stop removes the evidence. It writes `bocker-outage.txt`.

```sh
cd ~/.local/share/bocker/machine
{ date; sw_vers; bocker --version; bocker machine status
  PID=$(cat vfkit.pid); ps -ww -o pid,etime,rss,command -p "$PID"
  echo "open files of vfkit:"; lsof -p "$PID" | wc -l; lsof -p "$PID" | awk '{print $5}' | sort | uniq -c
  echo "forwarders:"; pgrep -fl internal-port-forwarder
  for s in agent relay docker buildkit; do echo "$s:"; nc -U -z -w 3 "$s.sock"; echo "exit $?"; done
  for f in vfkit.log ports.log console.log; do echo "== $f"; tail -n 100 "$f"; done
} > ~/bocker-outage.txt 2>&1
```

Read the file before you share it. It contains your user name and paths.

## Part 2: Windows with WSL2

Use PowerShell in Windows Terminal. No `BOCKER_*` variable must be set: `Get-ChildItem env:BOCKER*` prints nothing. On Windows, Bocker starts containers in a WSL distribution with the name `bocker`.

| Step | Do this | Expected result |
| --- | --- | --- |
| 1 | `winver; wsl --version; node --version` | Write them in the report. If WSL is missing, run `wsl --install --no-distribution` as an administrator, and restart. |
| 2 | `bocker machine rm --force` (only if Bocker is installed) | The distribution is removed. An older one stays in use without this step. |
| 3 | `npm install --global (Get-Item pkgs\sugatoray-ai-bocker-0.40.0.tgz, pkgs\bocker-win32-x64-0.40.0.tgz, pkgs\bocker-vm-win32-x64-0.40.0.tgz).FullName` | No error |
| 4 | `bocker --version; bocker --help` | `bocker 0.40.0`. The help lists `run`, `ps` and `compose`. `wsl --list` does not show `bocker` yet. |
| 5 | `Measure-Command { bocker run --rm busybox:1.37 echo hello \| Out-Default }` | `Starting the Bocker VM...`, then `hello`. Write down the time. |
| 6 | `bocker machine status; wsl --list --verbose` | The machine runs. `bocker` has version 2. |

**7. Shared folder.** Expect `from Windows`, then `from Linux`.

```powershell
Set-Content -Encoding ascii in.txt 'from Windows'
bocker run --rm -v "${PWD}:/work" busybox:1.37 sh -c 'cat /work/in.txt; echo from Linux > /work/out.txt'
Get-Content out.txt
```

**8. Terminal.** Do step 8 of the Mac part in Windows Terminal. Then do it again in the old console (`conhost.exe powershell`). Also press the arrow keys and Tab in the shell. Nobody has tested this code interactively, so look carefully.

**9. Published port.** Expect `5`.

```powershell
bocker run -d --name count -p 18081:8081 busybox:1.37 nc -lk -p 8081 -e wc -c
Start-Sleep 2
@'
require("net").connect({port:18081,host:"127.0.0.1"})
  .on("data", d => process.stdout.write(d))
  .setTimeout(10000, function () { console.log("FAILED: no answer"); this.destroy(); })
  .end("hello");
'@ | node -
```

**10. Many commands at the same time.** Expect ten times `0`.

```powershell
1..10 | ForEach-Object { Start-Job { bocker ps | Out-Null; $LASTEXITCODE } } | Wait-Job | Receive-Job
```

**11. Docker tools.** Do this step only if `docker.exe` is installed. Run the first command in a second window. Expect `hello`, and the prompt comes back immediately.

```powershell
bocker system service
```

```powershell
'hello' | docker -H npipe:////./pipe/bocker_engine run -i --rm busybox:1.37 cat
docker -H npipe:////./pipe/bocker_engine run --rm -v "${PWD}:/work" busybox:1.37 cat /work/in.txt
```

The second command prints `from Windows`.

**12. Named network and restart policy.** Expect `ok`, and then three times `tick`.

```powershell
bocker network create uat
bocker run -d --name web --network uat --user 1000 -p 18082:8080 busybox:1.37 sh -c 'echo ok > /tmp/index.html; exec httpd -f -p 8080 -h /tmp'
Start-Sleep 2; curl.exe -s http://127.0.0.1:18082/
bocker run -d --name again --restart on-failure:2 busybox:1.37 sh -c 'echo tick; exit 3'
Start-Sleep 10; bocker logs again
```

**13. Compose with two files.** Expect the same as in step 14 of the Mac part. The last line is `exit 5`.

```powershell
mkdir stack\site; cd stack
Set-Content -Encoding ascii site\index.html 'v1'
@'
services:
  web:
    image: nginx:1.29-alpine
    ports: ["18083:80"]
    volumes: ["./site:/usr/share/nginx/html:ro"]
  job:
    image: busybox:1.37
    command: ["sh", "-c", "sleep 3; wget -qO- http://web/; echo mode=$$MODE; exit 5"]
    depends_on: [web]
'@ | Set-Content -Encoding ascii compose.yaml
@'
services:
  job:
    environment: {MODE: override}
'@ | Set-Content -Encoding ascii compose.override.yaml
bocker compose up --exit-code-from job; "exit $LASTEXITCODE"
```

**14. Compose commands.** Stay in the folder `stack`. Expect `v1`, `v2`, `one-off`, `v2`, and then a list in which both containers are `Exited`.

```powershell
bocker compose up -d web; Start-Sleep 3; curl.exe -s http://127.0.0.1:18083/
Set-Content -Encoding ascii site\index.html 'v2'
bocker compose exec web cat /usr/share/nginx/html/index.html
bocker compose run --rm job echo one-off
bocker compose restart web; Start-Sleep 3; curl.exe -s http://127.0.0.1:18083/
bocker compose stop; bocker compose ps -a
```

Then do the Ctrl+C test at the end of step 15 of the Mac part.

**15. nginx on port 80, `exec` and removal.** Expect `<title>Welcome to nginx!</title>`, then `1000`, then `gone`.

```powershell
bocker run -d --name p80 -p 18084:80 nginx:1.29-alpine
Start-Sleep 3; curl.exe -s http://127.0.0.1:18084/ | Select-String title
bocker exec web id -u
bocker rm -f p80; if ($LASTEXITCODE -eq 0) { 'gone' }
```

**16. Build cache.** Expect the same as in step 17 of the Mac part.

```powershell
mkdir cache; cd cache
@'
FROM busybox:1.37
RUN sleep 10; date > /built
COPY note.txt /note.txt
RUN cat /built /note.txt
'@ | Set-Content -Encoding ascii Dockerfile
Set-Content -Encoding ascii note.txt 'one'
Measure-Command { bocker build -t uat-cache . | Out-Default }
Measure-Command { bocker build -t uat-cache . | Out-Default }
Set-Content -Encoding ascii note.txt 'two'
Measure-Command { bocker build -t uat-cache . | Out-Default }
cd ..
```

**17. Information commands.** Expect a Windows client and a Linux server from the first command, then disk usage, then `running`.

```powershell
bocker version
bocker system df
bocker inspect --format '{{.State.Status}}' web
```

**18. Stop and start.** Expect the containers in the list.

```powershell
bocker machine stop
bocker machine start
bocker ps -a
```

**19. WSL shutdown.** Run `wsl --shutdown`, then `bocker images`. Expect the list.

**20. Idle.** Start `bocker run -d --name idle busybox:1.37 sleep 3600`. Do nothing with WSL for 10 minutes, then run `bocker ps`. Write down if `idle` still runs. WSL can stop an idle distribution, and this is a known limit.

**21. Example Dockerfiles.** Expect the same as in step 24 of the Mac part. The `git` command prints nothing, because the examples keep Linux line endings.

```powershell
gh repo clone sugatoray/bocker src -- --depth 1 --config core.autocrlf=true; cd src
git ls-files --eol dockerfiles | Select-String 'w/crlf'
bocker build -f dockerfiles/Dockerfile.workspace -t workspace-example dockerfiles
bocker build -f dockerfiles/Dockerfile.python --network host -t python-example dockerfiles/python
bocker build -f dockerfiles/Dockerfile.node --network host -t node-example dockerfiles/node
bocker build -f dockerfiles/Dockerfile.rust -t rust-example dockerfiles/rust
bocker build -f dockerfiles/Dockerfile.web -t web-example dockerfiles/web
'id -un; touch new && echo ok' | bocker run -i --rm workspace-example
bocker run --rm rust-example Ferris
bocker run -d --name ex-python -p 8000:8000 python-example
bocker run -d --name ex-node -p 3000:3000 node-example
bocker run -d --name ex-web -p 8080:80 web-example
Start-Sleep 10
8000, 3000, 8080 | ForEach-Object { curl.exe -s "http://127.0.0.1:$_/" | Select-String Hello }
bocker ps
bocker rm -f ex-python ex-node ex-web
```

Then build one example from a file with Windows line endings and a byte order mark. Expect `Built crlf-example:latest`.

```powershell
$text = (Get-Content -Raw dockerfiles\Dockerfile.web) -replace "`r?`n", "`r`n"
[IO.File]::WriteAllText("$PWD\Dockerfile.crlf", $text, [Text.UTF8Encoding]::new($true))
bocker build -f Dockerfile.crlf -t crlf-example dockerfiles/web
cd ..
```

**22. Fixes of 0.34.0.** Expect the same as in step 25 of the Mac part.

```powershell
bocker build -t app
bocker images
1..5 | ForEach-Object {
  $run = Start-Job { bocker run --rm --name brief busybox:1.37 sleep 60 }
  Start-Sleep 5; bocker kill brief; $run | Wait-Job | Remove-Job
}
bocker ps -a
```

**23. Browser interface in 0.35.0.** Repeat step 26 of the Mac part in Windows Terminal with the WSL2 test VM.

**24. Logins in the Credential Manager (0.36.0).** Repeat step 27 of the Mac part. The entry is `bocker:https://ghcr.io`, under **Windows Credentials**, **Generic Credentials**. Use `Get-Clipboard` in place of `pbpaste`.

**25. HTTPS for the local registry (0.36.0).** Repeat step 28 of the Mac part. Windows shows the certificate and asks if you are sure. `status` shows `trusted: your trusted root certificates`. After `remove`, `certmgr.msc` has no entry `Bocker on this computer` under **Trusted Root Certification Authorities**.

**26. Docker parity (0.37.0).** Repeat step 29 of the Mac part. In PowerShell, use these commands:

```powershell
bocker run --rm busybox:1.37 nosuch; $LASTEXITCODE
bocker run --rm busybox:1.37 /etc; $LASTEXITCODE
bocker stop ghost; $LASTEXITCODE
bocker ps --nosuch; $LASTEXITCODE
$id = bocker run -d busybox:1.37 sh -c 'echo first; echo second; sleep 600'; $id
Start-Sleep 2; bocker logs -t --tail 1 $id
bocker exec -e A=1 -w /tmp $id sh -c 'echo $A; pwd'
bocker ps
bocker rm -f $id
bocker run --rm -h box busybox:1.37 hostname
bocker run -it --rm busybox:1.37 ls -1 / | Select-Object -First 3
'x' | bocker run -it --rm busybox:1.37 cat; $LASTEXITCODE
bocker run --name slow busybox:1.37 sh -c 'bye() { echo bye; exit 3; }; trap bye INT; while :; do sleep 1; done'; $LASTEXITCODE
bocker logs slow; bocker rm slow
bocker run -dit --name keys busybox:1.37 sh
bocker exec -it keys sh
bocker rm -f keys
bocker run -d --name one --label app=uat --label part=api busybox:1.37 sleep 600
bocker run -d --name two --label app=uat --label part=db busybox:1.37 sleep 600
bocker ps --filter label=app=uat --filter label=part=api --format '{{.Names}}'
bocker rm -f one two
```

Do the last block only if `docker compose` is installed. Run `bocker system service` in a second window first, and stop it with Ctrl+C at the end. Expect `pair-api-1`, and then `pair-db-1`:

```powershell
mkdir pair; cd pair
@'
services:
  api: {image: "busybox:1.37", command: sleep 600}
  db: {image: "busybox:1.37", command: sleep 600}
'@ | Set-Content -Encoding ascii compose.yaml
$env:DOCKER_HOST = 'npipe:////./pipe/bocker_engine'
docker compose up -d
docker compose exec -T api hostname
docker compose exec -T db hostname
docker compose down; Remove-Item Env:DOCKER_HOST; cd ..
```

**27. Builds and more of `run` (0.38.0).** Repeat step 30 of the Mac part. In PowerShell, use these commands:

```powershell
mkdir uat38; cd uat38
Set-Content -Encoding ascii a.txt a; Set-Content -Encoding ascii b.txt b
@'
FROM busybox:1.37 AS base
RUN <<EOF
echo one > /out.txt
echo two >> /out.txt
EOF
FROM busybox:1.37 AS unused
RUN exit 1
FROM busybox:1.37
COPY --from=base --chmod=u+x /out.txt /out.txt
COPY *.txt /notes/
CMD cat /out.txt; ls /notes
'@ | Set-Content -Encoding ascii Dockerfile
bocker build -q -t uat38 .
bocker run --rm uat38
bocker images uat38
bocker run --rm --sysctl net.core.somaxconn=99 busybox:1.37 cat /proc/sys/net/core/somaxconn
bocker run --rm --umask 077 busybox:1.37 sh -c 'umask; ls /sys/class/net'
bocker run --rm --user 1000:1000 busybox:1.37 id
bocker run -d --name counter --log-opt max-size=1k --log-opt max-file=2 busybox:1.37 sh -c 'seq 1 2000; sleep 600'
Start-Sleep 2; (bocker logs counter).Count; bocker logs --tail 1 counter
bocker network create --subnet 10.38.0.0/24 --ip-range 10.38.0.128/25 uat38
bocker run --rm --network name=uat38,mac-address=02:42:ac:11:00:0b busybox:1.37 ip addr show eth0
bocker run -d --name data -v /data busybox:1.37 sh -c 'echo shared > /data/x; sleep 600'
Start-Sleep 2; bocker run --rm --volumes-from data busybox:1.37 cat /data/x
bocker rm -f -v counter data; bocker network rm uat38; cd ..
bocker run --rm --name deaf busybox:1.37 sh -c 'trap "" INT; sleep 20'
Start-Sleep 20; bocker ps -a
```

**28. Compose (0.39.0).** Repeat step 31 of the Mac part. In PowerShell, use these commands:

```powershell
mkdir uat39\src, uat39\tools; cd uat39
Set-Content -Encoding ascii src\index.html v1
@'
FROM busybox:1.37
COPY src /www
CMD ["httpd", "-f", "-p", "8080", "-h", "/www"]
'@ | Set-Content -Encoding ascii Dockerfile
@'
services:
  base: {init: true, hostname: uat, stop_grace_period: 2s}
'@ | Set-Content -Encoding ascii base.yaml
@'
services:
  clock: {image: "busybox:1.37", command: [sh, -c, "echo tick; sleep 600"]}
'@ | Set-Content -Encoding ascii tools\compose.yaml
@'
include: [tools/compose.yaml]
services:
  web:
    extends: {file: base.yaml, service: base}
    build: .
    ports: ["18090-18091:8080"]
    secrets: [token]
    healthcheck: {test: "wget -qO- http://127.0.0.1:8080/", interval: 1s}
    develop:
      watch:
        - {action: sync, path: ./src, target: /www}
        - {action: rebuild, path: Dockerfile}
secrets:
  token: {environment: UAT_TOKEN}
'@ | Set-Content -Encoding ascii compose.yaml
$env:UAT_TOKEN = 'secret39'
bocker compose config --services
bocker compose --dry-run up -d; bocker compose ps -a
bocker compose up -d --wait --scale web=2; "exit $LASTEXITCODE"
bocker compose ps
curl.exe -s http://127.0.0.1:18090/; curl.exe -s http://127.0.0.1:18091/
bocker compose exec --index 2 web sh -c 'hostname; cat /run/secrets/token; echo'
bocker compose cp web:/www/index.html copy.html; Get-Content copy.html
bocker compose logs clock; bocker compose ls
```

Then run `bocker compose watch` in a second window, in the same folder and with `$env:UAT_TOKEN` set there too. When it prints `Watch enabled`, run these commands in the first window:

```powershell
Set-Content -Encoding ascii src\index.html v2; Set-Content -Encoding ascii src\new.txt new; Start-Sleep 4
curl.exe -s http://127.0.0.1:18090/; curl.exe -s http://127.0.0.1:18090/new.txt
Remove-Item src\new.txt; Start-Sleep 4; curl.exe -s -o NUL -w '%{http_code}' http://127.0.0.1:18090/new.txt
bocker compose ps -q web; Add-Content -Encoding ascii Dockerfile 'LABEL again=yes'; Start-Sleep 15; bocker compose ps -q web
```

Do the test with the editor too, in your home folder and in another folder on `C:`. Press Ctrl+C in the second window, and then run `bocker compose down --rmi local; cd ..`.

**29. Owners, platforms and the Engine API (0.40.0).** Repeat step 32 of the Mac part. The last command of the first block prints `x86_64`, or `aarch64` on Arm. In PowerShell, use these commands:

```powershell
mkdir uat40; cd uat40
@'
FROM busybox:1.37
RUN adduser -D app && mkdir -m 700 /data && echo built > /data/file && chown -R app /data
USER app
CMD ["sh", "-c", "echo run >> /data/file; sleep 600"]
'@ | Set-Content -Encoding ascii Dockerfile
bocker build -t uat40 .
bocker run -d --name own -v uat40:/data uat40; Start-Sleep 2
bocker exec own sh -c 'id -un; cat /data/file'
bocker cp own:/data/file out.txt; Get-Content out.txt
Set-Content -Encoding ascii in.txt copied; bocker cp in.txt own:/data/in.txt; bocker exec own cat /data/in.txt
bocker top own -o pid,args
bocker commit --no-pause own uat40:copy; bocker run --rm uat40:copy ls -ld /data
bocker rm -f own; bocker volume rm uat40
bocker pull -q alpine:3.22; bocker pull -q --platform linux/s390x alpine:3.22
bocker images --tree alpine:3.22
bocker save -o both.tar alpine:3.22
bocker rmi --platform linux/s390x -f alpine:3.22; bocker images --tree alpine:3.22
bocker load -i both.tar; bocker images --tree alpine:3.22
bocker run --rm alpine:3.22 uname -m
```

Do the next block only if `docker compose` is installed. Run `bocker system service` in a second window first, and stop it with Ctrl+C at the end.

```powershell
mkdir nets; cd nets
@'
services:
  web: {image: "busybox:1.37", command: sleep 600, networks: [front, back]}
  db: {image: "busybox:1.37", command: 'sh -c "echo reached > /index.html; httpd -f -h / -p 80"', networks: [back]}
networks: {front: {}, back: {}}
'@ | Set-Content -Encoding ascii compose.yaml
$env:DOCKER_HOST = 'npipe:////./pipe/bocker_engine'
docker compose up -d
docker compose exec -T web sh -c 'ip -o -4 addr | grep -c eth; wget -qO- http://db/'
docker stats --no-stream
docker ps -s --format '{{.Names}} {{.Size}}'
docker run --rm --log-driver syslog busybox:1.37 true; "exit $LASTEXITCODE"
docker compose down; Remove-Item Env:DOCKER_HOST; cd ../..
```

Then start the VM five times, and do the part with `bocker ui` as on the Mac.

```powershell
1..5 | ForEach-Object { bocker rmi -f busybox:1.36; bocker machine stop; bocker run --rm busybox:1.36 echo hello }
```

**If a step fails,** add the output of these commands to the report:

```powershell
wsl --list --verbose
bocker machine status
wsl -d bocker -u root -- /bin/busybox sh -c 'ls -la /run/bocker; tail -n 50 /run/bocker/*.log'
```

## Clean up

**After a test by hand,** on both systems: run `bocker machine rm --force`. Then delete the folder `bocker-uat`.

**After a test with the scripts:** don't run `bocker machine rm`, because it deletes your own VM. Each script stops its VM after its last step. In the top folder of this repository, delete the folder of each test and the link to its VM, and then the folder `bocker-uat` if you downloaded the packages:

```sh
rm -rf .trash/tmp/uat-0.40.0
rm /tmp/bocker-uat-0.40.0
rm -rf .trash/tmp/uat-more-0.40.0
rm /tmp/bocker-more-0.40.0
```

## Report

Copy this into the release issue or the project chat.

```text
Bocker version:            VM run:            npm run:
Computer (OS version, CPU, Node, WSL version):
First start (step 5):      seconds
Steps that passed:
Steps that failed (step, command, output):
Anything that surprised you:
```

If all steps pass on both systems, change `[u]` to `[x]` for the acceptance tickets in [`PLAN.md`](../docs/.scrolls/PLAN.md).
