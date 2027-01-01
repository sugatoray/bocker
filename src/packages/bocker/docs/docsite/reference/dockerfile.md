# Dockerfile reference

The Dockerfile instructions, options and variable forms that `bocker build` supports; anything not listed here isn't supported by Bocker's own builder.

`bocker build` is Bocker's own builder, not BuildKit. For BuildKit, use `docker build` with [`@bocker/buildkit`](../guides/build-with-buildkit.md).

## Instructions

| Instruction | Supported forms and options |
| --- | --- |
| `FROM` | Named stages (`FROM image AS name`); missing base images are pulled |
| `ARG` | Before and after `FROM`; set with `--build-arg NAME=value` |
| `RUN` | Shell and JSON forms; `--mount` (below); `--network` |
| `COPY` | `--from=<stage>`, `--chown`, `--chmod`, `--link` |
| `ADD` | Local tar archives (unpacked), URLs; `--chown`, `--chmod`, `--link` |
| `WORKDIR` | |
| `ENV` | |
| `CMD`, `ENTRYPOINT` | Shell and JSON forms |
| `SHELL` | |
| `USER` | |
| `EXPOSE` | Used by `run -P` |
| `VOLUME` | Becomes an anonymous volume when a container is created |
| `HEALTHCHECK` | Run by the container's monitor |
| `STOPSIGNAL` | |
| `LABEL` | Also `--label` on the command line |
| `ONBUILD` | |

## `RUN --mount`

| Type | What it mounts |
| --- | --- |
| `bind` | Files from the build context or another stage |
| `cache` | A cache folder kept between builds under `BOCKER_HOME/build-cache` |
| `tmpfs` | A memory-backed folder |
| `secret` | A secret given with `--secret id=ID,src=PATH` or `--secret id=ID,env=VAR` |
| `ssh` | An SSH agent given with `--ssh default` |

Secrets and what a cache mount holds don't count towards the step cache.

## Variable substitution

| Form | Result |
| --- | --- |
| `$NAME`, `${NAME}` | The value |
| `${NAME:-default}` | The value, or `default` when unset or empty |
| `${NAME:+value}` | `value` when set and not empty, else nothing |
| `${NAME:?message}` | The value, or an error with `message` |
| `${NAME#pattern}`, `${NAME##pattern}` | The value without the shortest or longest matching prefix |
| `${NAME%pattern}`, `${NAME%%pattern}` | The value without the shortest or longest matching suffix |
| `${NAME/pattern/text}`, `${NAME//pattern/text}` | The first or every match replaced |

## Build options

| Option | Effect |
| --- | --- |
| `-t NAME[:TAG]` | Name the image; repeat it for several tags, or leave it out for an untagged image |
| `-f FILE` | Use another Dockerfile |
| `--build-arg NAME=value` | Set an `ARG` |
| `--target STAGE` | Build up to a named stage |
| `--label KEY=value` | Add a label |
| `--no-cache` | Run every step again |
| `--network host` | Give `RUN` steps the host's network (the default is none) |
| `--secret`, `--ssh` | Give `RUN --mount=type=secret` and `type=ssh` their sources |

Every option is in the [CLI reference](cli.md#bocker-build).

## The build context and `.dockerignore`

The last argument is the build context: the folder whose files `COPY` and `ADD` read. Basic `.dockerignore` patterns leave files out. If a `COPY` or `ADD` reads 1 GB or more from the context, the builder warns before it starts and names the largest part; list what the image doesn't need, such as `.git` or `node_modules`, in `.dockerignore`.

## The step cache

The builder reuses the result of each `RUN`, `COPY`, `ADD` and `WORKDIR` step while the step and everything before it stay the same, and prints `Using cache: Step …`. It compares file contents and permissions, not times. `RUN` depends on `ENV`, `USER`, `WORKDIR`, `SHELL` and declared build arguments, but not on `LABEL` or `CMD`.

## Not supported

- BuildKit's cache import and export (`--cache-from`, `--cache-to`), remote contexts, output types and attestations.
- `COPY --from` with an image instead of a stage (`RUN --mount=from=` takes both).
- `chown` or switching users in `RUN` steps.
- `uid` and `gid` on cache mounts.

See also: [2. Build an image](../tutorial/02-build-an-image.md) · [Build with BuildKit](../guides/build-with-buildkit.md) · [Storage](../concepts/storage.md)
