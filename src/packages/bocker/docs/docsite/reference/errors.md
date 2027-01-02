# Errors and exit codes reference

What each exit code of `bocker` means, and the common errors with their cause and fix.

Bocker's own errors go to standard error and start with `bocker:`. Command-line errors start with `error:`. Parts in `<angle brackets>` vary.

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Success. |
| `1` | A failure that Docker also reports with 1: `inspect` of an object that doesn't exist, an error from `ps`, a Compose dependency that failed or became unhealthy, detaching from `attach`, or an unsupported filter combination in `system prune`. |
| `2` | The command line is wrong: an unknown command or option, or a missing argument. Nothing ran. |
| `125` | Bocker itself failed, before or instead of running the workload. The reason follows `bocker:` on standard error. |
| `130` | An attached `compose up` stopped on Ctrl+C (SIGINT) or SIGTERM. |
| any other | The workload's own exit status, passed through by `run`, `start -a`, `exec` and `compose run`. |

```bash
bocker stop ghost; echo "status $?"
```

```text
bocker: ghost: container ghost does not exist
status 125
```

## Command line

### Unrecognized subcommand

```text
error: unrecognized subcommand '<name>'
```

**Cause:** a typo, or a command that Bocker doesn't have. Exit code 2. **Fix:** check the spelling; `bocker --help` lists the commands, and the [CLI reference](cli.md) has them all.

### Unexpected argument

```text
error: unexpected argument '<option>' found

  tip: a similar argument exists: '<option>'
```

**Cause:** an option that this command doesn't take, often a typo, such as `--memroy`. Exit code 2. **Fix:** use the option that the tip suggests, or check the command's entry in the [CLI reference](cli.md).

### Missing build context

```text
error: the following required arguments were not provided:
  <CONTEXT>

  tip: <CONTEXT> is the folder with the files for the build; to use the current folder, add '.' to the end of the command
```

**Cause:** `bocker build` without a folder. Exit code 2. **Fix:** add the folder, usually `.`.

## Host setup

### Running as root

```text
bocker: run Bocker as a regular, non-root user
```

**Cause:** you ran Bocker as root or with `sudo`. **Fix:** run it as your own user. Rootless operation is Bocker's security model, so there is no way around this.

### cgroup v1

```text
need cgroup v2, but <path> is not a cgroup v2 mount on this host (cgroup v1 is unsupported; on systemd hosts, boot with systemd.unified_cgroup_hierarchy=1)
```

**Cause:** the Linux host uses cgroup v1. **Fix:** boot with cgroup v2, as the message says.

### No subordinate ID range

```text
user <id> needs a subordinate UID range; add one for <you> to /etc/subuid (for example: sudo usermod --add-subuids 100000-165535 <you>)
```

**Cause:** the container runs as a user other than root, and your account has no subordinate range that covers it. The same message names `group`, `GID` and `/etc/subgid` for groups. **Fix:** run the `usermod` command that the message shows, and install the `uidmap` package for `newuidmap` and `newgidmap`.

### Bundled runtime missing

```text
bocker: bundled OCI runtime missing: <path>/youki
```

**Cause:** the native package is incomplete, or `bocker` was copied away from the `youki` next to it. **Fix:** reinstall with `npm install --global @sugatoray-ai/bocker`, with optional dependencies turned on.

### No CA certificates

```text
bocker: registry request failed: rustls: unexpected error: No CA certificates were loaded from the system
```

**Cause:** the host has no CA certificate bundle that Bocker can find. **Fix:** install the system's CA certificates package, or point `SSL_CERT_FILE` at a PEM bundle.

### Can't start the VM

```text
bocker: can't start the Bocker VM: <reason>
```

**Cause:** on macOS or Windows, the VM didn't start; the reason follows. **Fix:** on Windows, check that WSL2 is installed (`wsl --install` as an administrator). If the image can't be downloaded, see [Install behind a firewall](../guides/install-behind-a-firewall.md). `bocker machine status` shows the VM's state.

### No machine on Linux

```text
bocker: Bocker runs containers directly on Linux, so it has no machine to manage; `bocker machine` is for macOS and Windows
```

**Cause:** `bocker machine` on Linux. **Fix:** nothing to do: on Linux, Bocker needs no VM.

## Images and registries

### HTTP 401 from a registry

```text
bocker: registry returned HTTP 401 Unauthorized for manifests/<tag>
```

**Cause:** the image doesn't exist, or it's private and you aren't logged in. Registries such as Docker Hub answer 401 for both. **Fix:** check the image's name and tag; for a private image, run `bocker login` first.

### Registry store in use

```text
bocker: this Bocker registry store is already in use
```

**Cause:** another `bocker registry serve` or `bocker registry gc` uses the same `BOCKER_HOME`. **Fix:** stop it first.

### BuildKit not installed

```text
bocker: BuildKit is not installed: no buildkitd found.
Install it with: npm install --global @bocker/buildkit
or set BOCKER_BUILDKITD_PATH and BOCKER_ROOTLESSKIT_PATH to the binaries.
```

**Cause:** `bocker buildkit` found no `buildkitd`. **Fix:** do what the message says. See [Build with BuildKit](../guides/build-with-buildkit.md).

## Containers and networks

### Container does not exist

```text
bocker: <name>: container <name> does not exist
```

**Cause:** no container has that name, ID or ID prefix. **Fix:** `bocker ps -a` lists every container, stopped ones included.

### No such object

```text
bocker: no such object: <name>
```

**Cause:** `bocker inspect` found no container, image, network or volume with that name. It prints `[]` and exits with 1, as Docker does. **Fix:** check the name, or pass `--type`.

### IP address in use

```text
bocker: IP address <ip> is already in use
```

**Cause:** `--ip` named an address that another member of the network has. **Fix:** pick another address, or leave `--ip` out.

### Privileged container on a user-defined network

```text
bocker: a privileged container, or one with CAP_SYS_ADMIN or CAP_NET_ADMIN, cannot join network <name>: Bocker runs the members of a user-defined network in a shared user namespace
```

**Cause:** members of a user-defined network share one user namespace. **Fix:** run the container with `--network none` or `--network host`, or without those capabilities.

### Detached from attach

```text
read escape sequence
```

**Cause:** you pressed the detach keys (Ctrl+P, Ctrl+Q) in `bocker attach`. Exit code 1. **Fix:** nothing: the container keeps running. `run -it` and `start -ai` exit with 0 when you detach.

The outputs of `stop ghost`, the command-line errors, the 401, BuildKit, machine, root and CA errors were recorded with Bocker 0.36.0 on Linux; the others are quoted from the source code.

See also: [FAQ and troubleshooting](../faq.md) · [Use Bocker from an AI agent or a script](../guides/use-from-an-agent.md) · [CLI reference](cli.md)
