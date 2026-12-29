# Starting Bocker on desktop systems

On Apple silicon, install the CLI and the optional matching VM image together to avoid a GitHub download.

```sh
npm install --global @sugatoray-ai/bocker @bocker/vm-darwin-arm64
bocker run --rm busybox:1.37 echo hello
```

The first command installs the native client and vfkit with the launcher. The second starts Linux on demand, shares the home directory and pulls BusyBox from Docker Hub. Container registry access is independent of the VM image source.

## Image selection on macOS and Windows

| BOCKER_VM_IMAGE_SOURCE_TYPE | Source for missing or invalid files |
| --- | --- |
| Unset | Prefer the installed VM package for this host. Download if absent. |
| default or download | GitHub Releases, or the mirror specified by BOCKER_VM_IMAGE_URL, even with a package installed. |
| npm | Require the installed VM package. Show the versioned install command if absent. |

The launcher discovers packages. The client verifies version, Linux architecture and the pinned manifest. An incompatible package fails locally so a configuration error cannot silently trigger network access. Explicit download remains available. Bocker neither detects firewalls nor runs npm.

Both sources share a cache keyed by version and architecture. Normal fetches reuse verified files. Use `bocker machine fetch --force` to read every file from the selected source again. Verify replacements before installing them. The writable VM disk is separate from these boot assets.

## macOS lifecycle

Automatic startup and `machine start` check readiness with a guest command. A live vfkit process alone cannot establish readiness. Retry briefly for an existing VM, then explain how to restart manually. Containers may still be running while the agent is unavailable. An explicit BOCKER_HOST selects an external agent and bypasses automatic startup.

Serialize startup and reuse one TCP/UDP forwarder per VM across concurrent clients. Check ownership before stopping a process because a stale PID can be reused. macOS lacks Linux procfs. Duplicate forwarders were observed on macOS, though their role in the agent outage remains unconfirmed. vfkit's accept loop for `agent.sock` can end for good in a burst of connections (confirmed on a Mac with 0.33.0), so the forwarder and the commands share one connection.

See [desktop platforms](desktop-platforms.md) for the VM architecture.
