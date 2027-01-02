# Contributing to Bocker

Thank you for your interest in Bocker. Only collaborators can open issues and pull requests in this repository. Everyone else can take part in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions).

## Where to go

| You want to | Go to |
| --- | --- |
| Report a bug | [Discussions](https://github.com/sugatoray/bocker/discussions) |
| Report a gap, such as a Docker feature that is missing or works differently | [Discussions](https://github.com/sugatoray/bocker/discussions) |
| Ask a question, or suggest an idea or a fix | [Discussions](https://github.com/sugatoray/bocker/discussions) |
| Report a vulnerability | The private form in [`SECURITY.md`](SECURITY.md). Do not use Discussions. |
| Read about new versions | [Announcements](https://github.com/sugatoray/bocker/discussions/categories/announcements). Each release typically has one. |

## Before you report

1. Update Bocker to the [latest release](https://github.com/sugatoray/bocker/releases/latest), and check that the problem is still there.
2. Search [Discussions](https://github.com/sugatoray/bocker/discussions) for the same report.
3. For a gap, look at the [feature list](meta/FEATURES.md), the [differences from Docker](meta/DOCKER_DEVIATION.md) and the [planned work](docs/.scrolls/PLAN.md). It may be known.

## What to include in a bug report

- The output of `bocker --version`.
- Your operating system and its architecture, such as macOS on Apple silicon.
- The command that you ran, and its full output.
- The smallest image, Dockerfile or Compose file that shows the problem.
- What you expected. If Docker behaves differently, say how.

Remove passwords, tokens and other private data first. Discussions are public.

## For collaborators

Read the [maintainer guide](meta/MAINTAINERS.md) before you open a pull request. It describes the layout, the [tests](meta/MAINTAINERS.md#docker-compatibility-and-tests), the [commit messages](meta/MAINTAINERS.md#commit-messages) and how to [start CI](meta/MAINTAINERS.md#continuous-integration).

Run `make hooks` once in your clone. Git then [checks the formatting](meta/MAINTAINERS.md#git-hook) of your Rust and JavaScript code before each commit.
