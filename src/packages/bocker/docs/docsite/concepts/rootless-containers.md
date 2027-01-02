# Rootless containers

In Bocker, a container's root user is you: containers run in a user namespace owned by your user, so they can never do more than you can.

## How users map

| In the container | On the host |
| --- | --- |
| `root` (UID 0, GID 0) | Your own user and group |
| Any other user or group | One of your subordinate IDs, from `/etc/subuid` and `/etc/subgid` |

Bocker refuses to run as root (`run Bocker as a regular, non-root user`), so this mapping always holds. Users other than root need subordinate ID ranges and the `newuidmap` and `newgidmap` tools (the `uidmap` package). You can see the mapping in `bocker top`: in the [tutorial](../tutorial/03-run-a-service.md), nginx's master process runs as the recording user, and its workers as a subordinate ID.

## What it means for files

- **Image files** belong to you on the host, so inside the container they look owned by root. A non-root container user can read them, and write to world-writable paths such as `/tmp`.
- **Bind mounts** are your files. Container root can change them, as you can. A non-root container user can write only where the host permissions allow its mapped ID.
- **Volumes** are folders in your store, owned by you.
- **`bocker exec -u`** accepts users inside the container's existing mapping.

## What it means for security

Each container starts with:

- seven capabilities: `CHOWN`, `DAC_OVERRIDE`, `FOWNER`, `KILL`, `NET_BIND_SERVICE`, `SETGID` and `SETUID`, where Docker gives fourteen;
- no-new-privileges;
- a seccomp filter.

That's enough for images such as nginx, Apache and Redis to start as root, take over their folders and switch to another user. `--cap-add`, `--privileged` and `--security-opt seccomp=unconfined` relax this, but all of them stay inside your user namespace.

## Why it works this way

Rootless operation is Bocker's security model. A container escape, a wrong mount or a harmful image can reach only what your user can reach. It also means Bocker needs no installation as root and no group membership like `docker`, which on Docker is equal to root.

## Trade-offs and limits

- **No host bridge.** A rootless user can't create network bridges on the host, so the default network is isolated and user-defined networks use a helper process. See [Networking](networking.md).
- **cgroup limits need delegation.** Memory, CPU and process limits need cgroup v2 controllers delegated to your user, and Bocker needs cgroup v2 itself.
- **`RUN` steps can't `chown` or switch users** in `bocker build`.
- **Files closed to you.** `export`, `diff`, `commit` and `cp` can't read files that a container made unreadable to your user, such as nginx's cache folders.

See also: [Limit and secure a container](../guides/limit-and-secure-a-container.md) · [How Bocker works](how-it-works.md) · [Differences from Docker](docker-differences.md)
