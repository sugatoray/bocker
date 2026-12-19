# The bocker cloud environment

Claude Code cloud sessions on this repository run in a personal cloud environment named **bocker**. It started as a copy of the `devx` environment (the hosts the build scripts need) and grew as sessions needed more: package registries, CDNs, model hubs and container registries. This note explains what it allows and why. [`bocker-cloud-env.yml`](bocker-cloud-env.yml) beside it is the machine-readable record.

## What the environment holds

- **Network access:** limited. Only the listed hosts are reachable, plus the common public package registries (npm, PyPI, crates.io, the Go module proxy, apt mirrors) and MCP servers, which the environment allows without listing.
- **Allowed hosts:** 76, grouped below. The environment stores bare host names only: no comments, no groups and no wildcards. Their grouping and reasons live in the YAML file.
- **Setup script:** `rustup update stable --no-self-update`, because `Cargo.toml` requires a newer Rust than the base image ships. It runs when a fresh container starts on the environment.
- **Variables and secrets:** none.

## Groups

| Group | Hosts | What for |
|---|---|---|
| `build-downloads` | 9 | Alpine packages and sources, GitHub source archives, release assets and raw files that the build scripts and `licenses.py` download |
| `npm-js-cdn` | 8 | The npm registry and site, jsDelivr, unpkg and cdnjs |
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

Every host in the YAML file has a `description` (what it serves) and a `justification` (why the environment needs it). The `excluded` list records hosts that were considered and left out, with the reason, so they aren't proposed again without a new one.

## Container registries redirect

A registry seldom serves image layers itself: it answers the manifest and redirects the layer download to a CDN or storage host. Allowing only the registry makes pulls fail at the layer. Each registry group therefore lists the hosts a real test pull went to. Some of those hosts depend on where the request comes from: `registry.k8s.io` and `mcr.microsoft.com` pick a regional host, so sessions starting elsewhere can be sent to one that isn't listed. Such a pull is refused with the host's name; add that exact host to the environment and to the YAML file.

`public.ecr.aws` rate-limited the test pulls before they reached its layer CDN, so that CDN isn't listed yet.

## Keeping the file and the environment in step

The YAML file doesn't change the environment: the environment is edited in its settings, or by a session with Claude Code's environment tools, and each change is approved there. Whenever a host is added or removed, make the same change in `bocker-cloud-env.yml` in the same piece of work, with its description and justification.

List the hosts the file records:

```bash
python3 -c "import yaml; print('\n'.join(h['host'] for g in yaml.safe_load(open('meta/notes/envs/bocker-cloud-env.yml'))['groups'] for h in g['hosts']))"
```

Compare that list with the environment's allowed hosts (in its settings, or as a session's environment tools report them) to find drift. A later pipeline can read the same file to check the list, or to produce it for a new environment.

## File format

`bocker-cloud-env.yml` has `version` (the format version, now 1), `environment` (name, scope, the environment it was based on, its repositories, network settings and setup script), `groups` (each with an `id`, `title`, `description` and `hosts`, each host with `host`, `description` and `justification`) and `excluded` (each with `host` and `reason`). Host names are exact, lowercase DNS names, as the environment requires; only `excluded` holds wildcards, to record that they can't be used.
