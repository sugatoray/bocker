# How to move images as files

Save images to archives and load them elsewhere, import a root filesystem as an image, and export a container's filesystem.

## Save and load an image

```bash
bocker save -o alpine.tar alpine:3.22
bocker load -i alpine.tar
```

```text
Loaded image: alpine:3.22
```

`save` writes a Docker archive by default; without `-o` it writes to standard output. `load` reads a Docker archive or an OCI image layout, plain or compressed with gzip or Zstandard, from a file or standard input. The image must match the host's architecture to run.

## Use OCI archives

```bash
bocker save --format oci -o alpine-oci.tar alpine:3.22
bocker load -i alpine-oci.tar
bocker load --platform linux/arm64 -i multi-platform-oci.tar
```

`save --format oci` keeps the original image config bytes and ID. `load` picks the host's platform from an OCI index, or the one `--platform` names. It checks every size and SHA-256 digest before it records any tag. An OCI reference annotation that is a valid image name becomes a local tag.

## Import a root filesystem

```bash
bocker import --message "Local snapshot" rootfs.tar my-image:local
bocker import -c 'ENV MODE=dev' -c 'CMD ["/app/start"]' rootfs.tar my-image:dev
cat rootfs.tar.gz | bocker image import - my-image:stream
```

`import` reads a root filesystem tar from a file, standard input (`-`) or an HTTP(S) URL, and prints the new image ID. It makes one layer, for the host's platform unless `--platform` says otherwise. `-c` (`--change`) sets `CMD`, `ENTRYPOINT`, `ENV`, `EXPOSE`, `HEALTHCHECK`, `LABEL`, `ONBUILD`, `STOPSIGNAL`, `USER`, `VOLUME` or `WORKDIR`. An imported image often has no command, so give one when you run it.

Use `load`, not `import`, for archives made with `docker save`.

## Export a container

```bash
bocker export --output app.tar app
bocker import app.tar recovery:local
```

`export` archives a container's stored filesystem, with its changes, but without external mounts or the image's configuration. To keep the configuration too, make an image with `bocker commit app dev:local` instead.

## Troubleshooting

- **The loaded image won't run**: it's for another architecture. Bocker bundles no emulation.
- **An image ID changed after a round trip**: an image from an older Bocker store may have its config written again on save. Load it again from its original archive.

The `save` and `load` output was recorded with Bocker 0.36.0 on Linux.

See also: [`bocker save`](../reference/cli.md#bocker-save) · [`bocker load`](../reference/cli.md#bocker-load) · [`bocker import`](../reference/cli.md#bocker-import) · [Storage](../concepts/storage.md)
