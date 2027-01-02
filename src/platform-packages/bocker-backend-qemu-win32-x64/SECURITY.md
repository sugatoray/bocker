# Security policy

This policy covers [Bocker](https://github.com/sugatoray/bocker) and its npm packages: `@sugatoray-ai/bocker` and the `@bocker/*` packages.

## Report a vulnerability

**Do not report a vulnerability in a public issue, pull request or discussion.**

Use the [private report form](https://github.com/sugatoray/bocker/security/advisories/new) on GitHub. You need a GitHub account. Only you and the maintainers can read the report.

Include what you know of these:

- The output of `bocker --version`, your operating system and its architecture.
- What an attacker can do, and what access they need first.
- The steps, image, Dockerfile or Compose file that show the problem.
- A fix or workaround, if you have one.

Remove passwords, tokens and other private data from logs and files first.

## Supported versions

Security fixes go into a new release. Check that the problem is still in the [latest release](https://github.com/sugatoray/bocker/releases/latest) before you report it.

All the packages have the same version number. Update them together.

## Bundled programs

Some packages include programs from other projects, such as youki, BuildKit, RootlessKit, vfkit and Alpine Linux packages. The `THIRD_PARTY.md` file in those packages lists them.

- **The flaw is in the program itself:** report it to that project.
- **The flaw is in how Bocker builds, patches or uses the program, or Bocker needs a fixed version:** report it here.

## Other bugs

For a bug that is not a security problem, use [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). The [contributing guide](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md) tells you what to include.
