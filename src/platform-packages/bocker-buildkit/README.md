# @sugatoray-ai/bocker-buildkit

Rootless BuildKit and RootlessKit for [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker) on Linux, so `docker build` and `docker compose build` use BuildKit against Bocker. Install it next to Bocker when you build images:

```sh
npm install --global @sugatoray-ai/bocker-buildkit
```

npm adds the package for your machine (`@sugatoray-ai/bocker-buildkit-linux-x64` or `-linux-arm64`). It comes from the npm registry, so it installs where `github.com` is blocked. BuildKit needs cgroup v2 and subordinate user IDs. The versions it carries are in each platform package's `bocker` field and in [`THIRD_PARTY.md`](THIRD_PARTY.md).
