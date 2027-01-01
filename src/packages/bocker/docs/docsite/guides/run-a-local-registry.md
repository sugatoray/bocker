# How to run a local registry

Serve an OCI registry from Bocker, with accounts, per-repository grants, HTTPS and a dashboard.

## Steps

1. Create an account:

   ```bash
   printf '%s\n' "$REGISTRY_PASSWORD" | bocker registry user add alice --password-stdin
   ```

2. Start the server in the foreground:

   ```bash
   bocker registry serve
   ```

   It listens on `127.0.0.1:5000` over HTTP and keeps its data in `BOCKER_HOME/registry`. Passwords are stored as Argon2id hashes. Stop it with Ctrl+C.

3. From a second terminal, log in and push:

   ```bash
   registry=127.0.0.1:5000
   printf '%s\n' "$REGISTRY_PASSWORD" | bocker login "$registry" --username alice --password-stdin --insecure-registry
   bocker tag my-app:local "$registry/team/my-app:dev"
   bocker push --insecure-registry "$registry/team/my-app:dev"
   ```

4. Open `http://127.0.0.1:5000` and sign in. The dashboard searches repositories, shows platform, size, labels and digests, copies pull commands and deletes tags.

On HTTP, an account that has never had a grant can use every repository.

## Variations

### Another port

```bash
BOCKER_REGISTRY_PORT=5500 bocker registry serve
```

`--port` wins over the variable. If you use `bocker ui` too, set `BOCKER_REGISTRY_PORT` for both commands.

### HTTPS on this computer

```bash
bocker registry https setup
bocker registry serve --https
```

`setup` makes a certificate for `localhost`, `127.0.0.1` and `::1`, valid for 820 days, and asks before it adds it to your system's trusted certificates (and on Linux, to Chrome, Chromium and Firefox, which needs `certutil`). Bocker's own commands trust it even if you say no, and need no `--insecure-registry`. The signing key is used once and never written to disk.

- `bocker registry https status` shows what trusts the certificate, and where `ca.pem` is.
- `bocker registry https remove` stops trusting it and deletes it.
- `--yes` agrees without a question; `--no-trust` only makes the certificate.

Containers don't trust the certificate, and can't reach `127.0.0.1` on your computer. To share the registry with them or with other computers, use the next variation.

### Share it over HTTPS

```bash
bocker registry user grant alice team/my-app --role admin
bocker registry serve --listen 0.0.0.0 --tls-cert server-chain.pem --tls-key server.key
```

The certificate chain starts with the server certificate and must match the address that clients use. The server requires TLS outside loopback, and HTTPS requires an explicit grant for every repository:

| Role | Can |
| --- | --- |
| `read` | Browse and pull |
| `write` | Browse, pull and push |
| `admin` | Browse, pull, push and delete tags |

`bocker registry user revoke alice team/my-app` removes a grant.

### Reset a password

```bash
printf '%s\n' "$REGISTRY_PASSWORD" | bocker registry user password alice --password-stdin
```

The old password stops working at once; images and grants stay.

### Reclaim storage

Stop the server first, then run with the same `BOCKER_HOME`:

```bash
bocker registry gc --dry-run
bocker registry gc
```

The dry run reports how many files and bytes would go. Garbage collection keeps everything that a remaining tag reaches, and unfinished uploads.

## Troubleshooting

- **`this Bocker registry store is already in use`**: another `registry serve`, or a `registry gc`, uses the same store. Stop it first.
- **A tool refuses HTTP**: use `bocker registry https setup` and `--https`.

See also: [Push images to a registry](push-to-a-registry.md) · [`bocker registry`](../reference/cli.md#bocker-registry) · [Use the browser interface](use-the-browser-interface.md)
