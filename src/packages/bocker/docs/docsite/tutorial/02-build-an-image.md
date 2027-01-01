# 2. Build an image

Write a Dockerfile, build an image from it, and see Bocker reuse the steps that didn't change.

**You'll need:** the previous step.

## Write a Dockerfile

Make an empty folder, and save this in it as `Dockerfile`:

```dockerfile
FROM alpine:3.22
RUN echo "hello from bocker" > /hello.txt
CMD ["cat", "/hello.txt"]
```

## Build it

From that folder:

```bash
bocker build -t hello .
```

```text
Pulled alpine:3.22
Built hello:latest
```

`-t hello` names the image (`hello:latest`), and `.` is the build context: the folder whose files `COPY` and `ADD` can read. Bocker pulled the base image, ran the `RUN` step with its bundled runtime, and stored the result.

## Build it again

```bash
bocker build -t hello .
```

```text
Using cache: Step 2/3 : RUN echo "hello from bocker" > /hello.txt
Built hello:latest
```

Nothing changed, so Bocker reused the stored result of the `RUN` step. It reuses a step while the step and everything before it stay the same, comparing file contents and permissions, not times. `--no-cache` runs every step again.

## Run it

```bash
bocker run --rm hello
```

```text
hello from bocker
```

## See how it was built

```bash
bocker history hello
```

```text
IMAGE          CREATED                  CREATED BY                                      SIZE      COMMENT
e76de28daf0a   Less than a second ago   Bocker filesystem snapshot                      8.3MB
<missing>      Less than a second ago   CMD ["cat", "/hello.txt"]                       0B
<missing>      Less than a second ago   RUN echo "hello from bocker" > /hello.txt       0B
<missing>      8 weeks ago              CMD ["/bin/sh"]                                 0B        buildkit.dockerfile.v0
<missing>      8 weeks ago              ADD alpine-minirootfs-3.22.8-x86_64.tar.gz /…   0B        buildkit.dockerfile.v0
```

Bocker's builder stores one flattened layer, so its whole size shows on the snapshot row, and the step rows show the instructions with zero bytes.

> [!NOTE]
> `RUN` steps have no network by default. If a step downloads something, build with `--network host`.

The output on this page was recorded by the [CLI tour](../../cli-tour/README.md) with Bocker 0.36.0.

## Recap

- `bocker build -t NAME FOLDER` builds the `Dockerfile` in the folder; `-f` picks another file.
- Unchanged steps come from the cache (`Using cache: Step …`).
- `bocker history` shows the steps of an image.

Reference: [Dockerfile](../reference/dockerfile.md) · [`bocker build`](../reference/cli.md#bocker-build) · Next: [3. Run a service](03-run-a-service.md) · Previous: [1. Run a container](01-run-a-container.md)
