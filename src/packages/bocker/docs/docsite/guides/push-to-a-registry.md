# How to push images to a registry

Log in to a registry, push an image, and publish a multi-platform image.

## Steps

1. Log in. Pass the password or access token on standard input:

   ```bash
   printf '%s\n' "$REGISTRY_PASSWORD" | bocker login registry.example.org --username "$REGISTRY_USER" --password-stdin
   ```

2. Tag the image with the registry's name, and push it:

   ```bash
   bocker tag my-app:local registry.example.org/team/my-app:1.0
   bocker push registry.example.org/team/my-app:1.0
   ```

3. Pull it elsewhere, and log out when you're done:

   ```bash
   bocker pull registry.example.org/team/my-app:1.0
   bocker logout registry.example.org
   ```

`push` publishes a tagged, single-platform OCI image. It keeps the image ID, skips blobs that the repository already has, and publishes the manifest after all blobs are there.

## Where the password goes

`login` saves the password in your system's credential store, as Git does:

| System | Store |
| --- | --- |
| macOS | Keychain, entry `Bocker` |
| Windows | Credential Manager, under **Generic Credentials**, entry `bocker:` and the registry's address |
| Linux desktop | Secret Service (GNOME Keyring, KWallet) through `secret-tool` |

With no store, as on a server or over SSH, `login` warns and saves the password as readable text in the owner-only `registry-auth.json` in Bocker's data folder. `BOCKER_CREDENTIAL_STORE=file` chooses that file without a warning.

When Bocker has no login for a registry, it reads Docker's configuration (`$DOCKER_CONFIG/config.json` or `~/.docker/config.json`): `credHelpers`, then `credsStore`, then plaintext `auths`. `login` and `logout` never change Docker's logins.

## Variations

### Publish a multi-platform image

Push each platform's image to the same repository, then combine them:

```bash
bocker push registry.example.org/team/app:amd64
bocker push registry.example.org/team/app:arm64
bocker manifest create registry.example.org/team/app:1.0 \
  registry.example.org/team/app:amd64 registry.example.org/team/app:arm64
bocker manifest annotate --variant v8 registry.example.org/team/app:1.0 registry.example.org/team/app:arm64
bocker manifest push --purge registry.example.org/team/app:1.0
```

`manifest push` prints the published digest. Every entry must be in the list's own repository.

### A plain HTTP registry on this computer

```bash
bocker push --insecure-registry 127.0.0.1:5000/team/my-app:dev
```

`--insecure-registry` works with `login`, `pull` and `push`, for a loopback registry only.

### A registry with a private CA

On Linux, point `SSL_CERT_FILE` at the CA's PEM file:

```bash
export SSL_CERT_FILE=/path/to/registry-ca.pem
```

## Troubleshooting

- **`registry returned HTTP 401 Unauthorized`**: you aren't logged in, or the image doesn't exist (registries answer 401 for both). Check the name, then log in.
- **`login` fails with a locked keyring**: the store refused, and nothing was saved. Unlock it, or set `BOCKER_CREDENTIAL_STORE=file`.
- **macOS asks for keychain access after an update**: the keychain sees a changed program. Choose **Always Allow**.

See also: [Run a local registry](run-a-local-registry.md) · [`bocker push`](../reference/cli.md#bocker-push) · [`bocker manifest`](../reference/cli.md#bocker-manifest)
