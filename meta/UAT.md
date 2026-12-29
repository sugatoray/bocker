# Acceptance test on macOS and Windows

This guide tests a Bocker release on a real Mac and on a real Windows computer. CI cannot do this, because its Macs and Windows computers cannot start the VM.

- Do the test after the VM images are built from the final commit, and before you publish to npm.
- Each part takes about 20 minutes, without the downloads.
- Write the result of each step in the [report](#report). If a step fails, continue with the next one.
- For 0.33.0, first merge [#104](https://github.com/sugatoray/bocker/pull/104) and the pull requests that build on it: #113 (port 80), #114 (new commands), #115 (container start and restart) and the one with this guide. Without them, some steps fail.
- The commands use version 0.33.0. Change it for a later release.

> **Caution:** step 2 of each part deletes the Bocker VM on that computer, with its images, containers and volumes. Save what you want to keep first, with `bocker save -o FILE IMAGE`.

## Get the packages

You need two successful runs from the same commit: **Bocker VM image release**, and **Bocker npm publish** with `mode=dry-run`. See [Running it](PUBLISH.md#running-it). Neither needs a published release.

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

Use a new terminal window. No `BOCKER_*` variable must be set: `env | grep BOCKER` prints nothing.

| Step | Do this | Expected result |
| --- | --- | --- |
| 1 | `sw_vers; uname -m; node --version` | Write them in the report. |
| 2 | `bocker machine rm --force` (only if Bocker is installed) | `Bocker VM removed` |
| 3 | `npm install --global ./pkgs/sugatoray-ai-bocker-0.33.0.tgz ./pkgs/bocker-darwin-arm64-0.33.0.tgz ./pkgs/bocker-vm-darwin-arm64-0.33.0.tgz` | No error |
| 4 | `bocker --version; bocker --help` | `bocker 0.33.0`. The help lists `run`, `ps` and `compose`, and does not start the VM. |
| 5 | `time bocker run --rm busybox:1.37 echo hello` | `Starting the Bocker VM...`, then `hello`. Write down the time. |
| 6 | `bocker machine status` | `State: running` |

**7. Shared folder.** Expect `from the Mac`, then `from Linux`.

```sh
echo 'from the Mac' > in.txt
bocker run --rm -v "$PWD:/work" busybox:1.37 sh -c 'cat /work/in.txt; echo from Linux > /work/out.txt'
cat out.txt
```

**8. Terminal.** Run `bocker run -it --rm busybox:1.37 sh`.

- Type `stty size`, change the size of the window, and type it again. The numbers change.
- Run `sleep 60` and press Ctrl+C. The shell stays open.
- Type `exit`. The terminal works normally.

**9. Published port, and the end of input.** The server answers only after the client ends its input. Expect `5`. vfkit alone loses that end, and then nothing comes back.

```sh
bocker run -d --name count -p 18081:8081 busybox:1.37 nc -lk -p 8081 -e wc -c
sleep 2
node -e 'require("net").connect({port:18081,host:"127.0.0.1"}).on("data",d=>process.stdout.write(d)).setTimeout(10000,function(){console.log("FAILED: no answer");this.destroy()}).end("hello")'
```

**10. Connections do not collect.** The two numbers must be almost equal. If the second is higher by hundreds, the step failed.

```sh
VFKIT=$(cat ~/.local/share/bocker/machine/vfkit.pid)
lsof -p "$VFKIT" | wc -l
node -e 'const n=require("net");let i=0;(function f(){if(i++<400)n.connect({port:18081,host:"127.0.0.1"},function(){this.destroy();f()}).on("error",e=>{console.log(e.message);f()})})()'
sleep 35
lsof -p "$VFKIT" | wc -l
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

**13. Named network, Compose and restart policy.** Expect `ok` from the first `curl`, `ok` from the second, and three times `tick`.

```sh
bocker network create uat
bocker run -d --name web --network uat --user 1000 -p 18082:8080 busybox:1.37 sh -c 'echo ok > /tmp/index.html; exec httpd -f -p 8080 -h /tmp'
sleep 2; curl -s http://127.0.0.1:18082/
mkdir -p compose && cat > compose/compose.yaml <<'Y'
services:
  web:
    image: busybox:1.37
    command: ["sh", "-c", "echo ok > /tmp/index.html; exec httpd -f -p 8080 -h /tmp"]
    ports: ["18083:8080"]
Y
(cd compose && bocker compose up -d && sleep 2 && curl -s http://127.0.0.1:18083/; bocker compose down)
bocker run -d --name again --restart on-failure:2 busybox:1.37 sh -c 'echo tick; exit 3'
sleep 10; bocker logs again
```

**14. Port 80, `exec` and removal.** Expect `ok`, then `1000`, then `gone`.

```sh
bocker run -d --name p80 -p 18084:80 busybox:1.37 sh -c 'echo ok > /tmp/index.html; exec httpd -f -p 80 -h /tmp'
sleep 2; curl -s http://127.0.0.1:18084/
bocker exec web id -u
bocker rm -f p80 && echo gone
```

**15. Information commands.** Expect a macOS client and a Linux server from the first command, then disk usage, then `running`.

```sh
bocker version
bocker system df
bocker inspect --format '{{.State.Status}}' web
```

**16. Stop and start.** Expect no `vfkit` and no `internal-port-forwarder` after the stop. After the start, expect the containers in the list.

```sh
bocker machine stop
pgrep -fl 'vfkit|internal-port-forwarder'
bocker machine start
bocker ps -a
```

**17. Start after Ctrl+C.** Expect the list of images, and not a message to stop the VM.

```sh
bocker machine stop
bocker images      # press Ctrl+C after 2 seconds
bocker images
```

**18. Start after a restart of the Mac.** Leave the VM running, restart the Mac, then run `bocker images`. Expect `Starting the Bocker VM...` and the list.

**19. Sleep.** Let the Mac sleep for 10 minutes with the VM running. Then run `bocker ps`. Expect the list.

**20. Long run.** Leave the VM running for a day of normal use. Then do steps 9 to 11 again. The cause of an earlier outage is not confirmed, so this step matters.

### If the VM stops answering

Do this **before** `bocker machine stop`, because the stop removes the evidence. It writes `bocker-outage.txt`.

```sh
cd ~/.local/share/bocker/machine
{ date; sw_vers; bocker --version; bocker machine status
  PID=$(cat vfkit.pid); ps -ww -o pid,etime,rss,command -p "$PID"
  echo "open files of vfkit:"; lsof -p "$PID" | wc -l; lsof -p "$PID" | awk '{print $5}' | sort | uniq -c
  echo "forwarders:"; pgrep -fl internal-port-forwarder
  for s in agent docker buildkit; do echo "$s:"; nc -U -z -w 3 "$s.sock"; echo "exit $?"; done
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
| 3 | `npm install --global (Get-Item pkgs\sugatoray-ai-bocker-0.33.0.tgz, pkgs\bocker-win32-x64-0.33.0.tgz, pkgs\bocker-vm-win32-x64-0.33.0.tgz).FullName` | No error |
| 4 | `bocker --version; bocker --help` | `bocker 0.33.0`. The help lists `run`, `ps` and `compose`. `wsl --list` does not show `bocker` yet. |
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

**12. Named network, Compose and restart policy.** Expect `ok`, `ok`, and three times `tick`.

```powershell
bocker network create uat
bocker run -d --name web --network uat --user 1000 -p 18082:8080 busybox:1.37 sh -c 'echo ok > /tmp/index.html; exec httpd -f -p 8080 -h /tmp'
Start-Sleep 2; curl.exe -s http://127.0.0.1:18082/
mkdir compose; @'
services:
  web:
    image: busybox:1.37
    command: ["sh", "-c", "echo ok > /tmp/index.html; exec httpd -f -p 8080 -h /tmp"]
    ports: ["18083:8080"]
'@ | Set-Content -Encoding ascii compose\compose.yaml
cd compose; bocker compose up -d; Start-Sleep 2; curl.exe -s http://127.0.0.1:18083/; bocker compose down; cd ..
bocker run -d --name again --restart on-failure:2 busybox:1.37 sh -c 'echo tick; exit 3'
Start-Sleep 10; bocker logs again
```

**13. Port 80, `exec` and removal.** Expect `ok`, then `1000`, then `gone`.

```powershell
bocker run -d --name p80 -p 18084:80 busybox:1.37 sh -c 'echo ok > /tmp/index.html; exec httpd -f -p 80 -h /tmp'
Start-Sleep 2; curl.exe -s http://127.0.0.1:18084/
bocker exec web id -u
bocker rm -f p80; if ($LASTEXITCODE -eq 0) { 'gone' }
```

**14. Information commands.** Expect a Windows client and a Linux server from the first command, then disk usage, then `running`.

```powershell
bocker version
bocker system df
bocker inspect --format '{{.State.Status}}' web
```

**15. Stop and start.** Expect the containers in the list.

```powershell
bocker machine stop
bocker machine start
bocker ps -a
```

**16. WSL shutdown.** Run `wsl --shutdown`, then `bocker images`. Expect the list.

**17. Idle.** Start `bocker run -d --name idle busybox:1.37 sleep 3600`. Do nothing with WSL for 10 minutes, then run `bocker ps`. Write down if `idle` still runs. WSL can stop an idle distribution, and this is a known limit.

**If a step fails,** add the output of these commands to the report:

```powershell
wsl --list --verbose
bocker machine status
wsl -d bocker -u root -- /bin/busybox sh -c 'ls -la /run/bocker; tail -n 50 /run/bocker/*.log'
```

## Clean up

On both systems, run `bocker machine rm --force`. Then delete the folder `bocker-uat`.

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
