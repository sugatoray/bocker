# The bocker cloud environment

Claude Code cloud sessions on this repository run in a personal cloud environment named **bocker**. This note explains what the environment allows, and why. [`bocker-cloud-env.yml`](bocker-cloud-env.yml) beside it is the machine-readable record.

The environment started as a copy of `devx`, which has the hosts that the build scripts need. Sessions then needed more: package registries, CDNs, model hubs and container registries.

## What the environment holds

- **Network access:** limited. Sessions can reach only:
  - The listed hosts.
  - The common public package registries: npm, PyPI, crates.io, the Go module proxy and apt mirrors. The environment allows these without a list.
  - MCP servers, also without a list.
- **Allowed hosts:** 78, in the groups below. The environment stores only host names: no comments, no groups and no wildcards. The YAML file has their groups and reasons.
- **Setup script:** `rustup update stable --no-self-update`. `Cargo.toml` needs a newer Rust than the base image has. The script runs when a fresh container starts on the environment. In the repository, rustup now uses the version in `rust-toolchain.toml`, and downloads it from `static.rust-lang.org` at the first `cargo` command.
- **Variables and secrets:** none.

## Groups

| Group | Hosts | What for |
|---|---|---|
| `build-downloads` | 9 | Alpine packages and sources, GitHub source archives, release assets and raw files that the build scripts and `licenses.py` download |
| `npm-js-cdn` | 10 | The npm registry, site and docs, jsDelivr, unpkg, cdnjs and shields.io badges |
| `nvidia` | 8 | CUDA downloads and repositories, documentation, the NGC catalogue and `nvcr.io` |
| `huggingface` | 7 | The Hub (`huggingface.co`, `hf.co`) and its large-file and Xet download hosts |
| `github` | 9 | `ghcr.io` and its CDN, the GitHub Packages registries, release uploads, gists and web assets |
| `gitlab` | 4 | `gitlab.com`, its container registry and CDN, and `packages.gitlab.com` |
| `pypi` | 3 | PyPI, its file host and TestPyPI |
| `docker-hub` | 9 | The Docker Hub registry, tokens, site, its three layer CDNs, and Docker's package downloads |
| `quay` | 5 | `quay.io` and its layer CDNs |
| `google` | 5 | `gcr.io`, its regional registries and `us-docker.pkg.dev` |
| `kubernetes` | 3 | `registry.k8s.io` and the Artifact Registry mirror and CDN it redirects to |
| `microsoft` | 2 | `mcr.microsoft.com` and its regional data host |
| `aws` | 1 | `public.ecr.aws` |
| `redhat` | 1 | `registry.access.redhat.com` (its layers come from the Quay CDNs) |
| `fedora` | 2 | `registry.fedoraproject.org` and its layer CDN |

In the YAML file:

- Every host has a `description` (what it serves) and a `justification` (why the environment needs it).
- The `excluded` list records hosts that were considered and left out, with the reason. Do not propose one of these again without a new reason.

## Container registries redirect

A registry seldom serves image layers itself. It answers the manifest, and redirects the layer download to a CDN or storage host. If you allow only the registry, pulls fail at the layer. Thus each registry group lists the hosts that a real test pull used.

Some of those hosts depend on where the request comes from. `registry.k8s.io` and `mcr.microsoft.com` select a regional host, so a session that starts in another region can get a host that is not listed. The pull is then refused, with the name of the host. To repair this:

1. Add that exact host to the environment.
2. Add it to the YAML file.

The layer CDN of `public.ecr.aws` is not listed yet. That registry rate-limited the test pulls before they reached the CDN.

## Keeping the file and the environment in step

The YAML file does not change the environment. You edit the environment in its settings, or a session edits it with the environment tools of Claude Code. A person approves each change there.

When you add or remove a host, make the same change in `bocker-cloud-env.yml` in the same piece of work. Include its description and justification.

### Check the file

[`scripts/check_cloud_env.py`](../../../scripts/check_cloud_env.py) checks the file and compares it with the environment. It needs PyYAML, which [uv](../../MAINTAINERS.md#python-tools) installs. Run it from the repository root:

```bash
uv run scripts/check_cloud_env.py
```

With no argument, it checks only the file:

- Host names are exact and lowercase, with no wildcards, schemes or ports.
- No host is listed twice.
- Every host has a description and a justification.
- No host is both allowed and excluded.

### Compare it with the environment

```bash
uv run scripts/check_cloud_env.py hosts.txt
```

`hosts.txt` can hold one of these. To read from standard input, give `-`.

- The hosts, one per line. The script ignores blank lines and `#` comments.
- The JSON of the environment, as the environment tools of Claude Code report it (`{"network": {"allowed_hosts": [...], "allow_package_managers": ...}}`). The script then compares the network settings also.

The script reports:

- Each host that is recorded but not allowed.
- Each host that is allowed but not recorded, or that is recorded as excluded.
- Each network setting that differs.

### Print the hosts

```bash
uv run scripts/check_cloud_env.py --list
```

This prints the recorded hosts, one per line (`--json` for a JSON array). Use it to make the list for a new environment.

### Exit status

| Status | Meaning |
|---|---|
| 0 | Everything matches |
| 1 | Something differs, or the file is inconsistent |
| 2 | The script cannot read an input |

`uv run pytest tests/scripts/test_check_cloud_env.py` tests the script.

## File format

`bocker-cloud-env.yml` has these keys:

| Key | What it holds |
|---|---|
| `version` | The format version, now 1 |
| `environment` | The name, the scope, the environment it was based on, its repositories, network settings and setup script |
| `groups` | Each group has an `id`, `title`, `description` and `hosts`. Each host has `host`, `description` and `justification`. |
| `excluded` | Each entry has `host` and `reason` |

Host names are exact, lowercase DNS names, because the environment requires this. Only `excluded` holds wildcards, to record that you cannot use them.
