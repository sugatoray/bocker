# HANDOFF.md — Change of Guard

## Current state

Bocker Registry and its dashboard can share an HTTPS listener with `registry serve --listen --tls-cert --tls-key`. The default is HTTP on `127.0.0.1:5000`, and `BOCKER_REGISTRY_PORT` still controls the port. Non-loopback listeners require TLS. Use `registry user grant` and `registry user revoke` to manage exact-repository `read`, `write`, and `admin` roles. HTTPS uses explicit grants. HTTP on loopback preserves full access for accounts with no grant history. Revoking the last grant keeps an account restricted. See the [package instructions](../../src/packages/bocker/README.md#share-a-registry-over-https).

## Verification

- The HTTPS Red tests failed on missing listener flags. The permissions Red test failed on the missing grant subcommand. All 48 Rust tests now pass.
- Regression tests cover trusted and untrusted certificates, malformed and mismatched keys, refusal of plaintext non-loopback listeners, repository visibility, read and write authorization, tag deletion, and live revocation.
- The static Linux x86-64 binary installed from an offline npm tarball passed the Chromium dashboard test, including read-only visibility, tag deletion, and cleanup.
- Bocker and Skopeo 1.20.0 exchanged Alpine over verified HTTPS in a disposable container. They preserved the image config digest, and Skopeo confirmed a read-only user could pull only from its granted repository.

## Open work

See the [checklist](PLAN.md) and [known gaps](GAP_ANALYSIS.md) for remaining Docker parity work.
