# How to limit and secure a container

Set memory, CPU and process limits, run as another user, and add or drop capabilities.

## Limit resources

```bash
bocker run -d -m 256m --cpus 1.5 --pids-limit 100 --ulimit nofile=1024:2048 --name api my-image
bocker update --memory 512m --restart always api
```

Sizes use binary units such as `64m` and `1g`; the memory limit must be at least 6 MB. Also available: `--memory-reservation`, `--memory-swap` (`-1` for unlimited swap), `-c` (`--cpu-shares`), `--cpu-period`, `--cpu-quota`, `--cpuset-cpus`, `--cpuset-mems` and `--shm-size`. `bocker update` applies new limits to a running container.

> [!IMPORTANT]
> Limits need cgroup v2 controllers delegated to your user. Without them, the container fails to start, and `bocker logs` shows the runtime's error.

## Run as another user

```bash
bocker run -u app --group-add audio my-image id
```

`--user` takes `USER[:GROUP]`, by name or number, and overrides the image's `USER`. Names come from the image's `/etc/passwd` and `/etc/group`. Without it, the container runs as `0:0`, which is your own user on the host.

Any user other than root maps through your subordinate ranges in `/etc/subuid` and `/etc/subgid`, and needs `newuidmap` and `newgidmap` (the `uidmap` package). To add a range:

```bash
sudo usermod --add-subuids 100000-165535 --add-subgids 100000-165535 $USER
```

## Change the security defaults

Each container starts with seven capabilities (`CHOWN`, `DAC_OVERRIDE`, `FOWNER`, `KILL`, `NET_BIND_SERVICE`, `SETGID`, `SETUID`), no-new-privileges and a seccomp filter. Servers can listen on ports below 1024 as any user, except with `--network host`.

| To | Use |
| --- | --- |
| Drop one or all capabilities | `--cap-drop NET_BIND_SERVICE`, `--cap-drop ALL` |
| Add capabilities | `--cap-add SYS_CHROOT`, `--cap-add ALL` |
| Make the root filesystem read-only | `--read-only` |
| Allow gaining privileges | `--security-opt no-new-privileges=false` |
| Turn off the seccomp filter | `--security-opt seccomp=unconfined` |
| Grant everything: all capabilities, no seccomp, no `/proc` masks | `--privileged` |

All of these stay inside the rootless user namespace, so a container never gets more access than the user who started it.

## Troubleshooting

- **`user <ID> needs a subordinate UID range; add one for <you> to /etc/subuid`**: add a range with the `usermod` command above.
- **`a privileged container, or one with CAP_SYS_ADMIN or CAP_NET_ADMIN, cannot join network <name>`**: members of a user-defined network share one user namespace. Use `--network none` or `--network host` for such a container.
- **Other `--security-opt` values**: only `no-new-privileges` and `seccomp=unconfined` are accepted. Seccomp profile files, AppArmor, SELinux labels, `--device` and `--sysctl` aren't supported.

See also: [Rootless containers](../concepts/rootless-containers.md) · [`bocker run`](../reference/cli.md#bocker-run) · [`bocker update`](../reference/cli.md#bocker-update)
