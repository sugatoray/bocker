# gh-create-milestone

Creates or updates the GitHub release milestones `Release-v<VERSION>`, one version or a range, with the description `Release milestone for v<VERSION>` and an optional due date, and checks that nothing was added to the description. Run it with `/gh-create-milestone VERSIONS [--due YYYY-MM-DD] [-w gh|api|action]`; see [SKILL.md](SKILL.md) for the options and [assets/EXAMPLES.md](assets/EXAMPLES.md) for examples.

## Layout

```
gh-create-milestone/
├── agents/
│   └── openai.yaml
├── assets/
│   └── EXAMPLES.md
├── meta/
│   └── MAINTAINERS.md
├── scripts/
│   └── gh_create_milestone.py
├── tests/
│   └── test_gh_create_milestone.py
├── CHANGELOG.md
├── README.md
└── SKILL.md
```

The workflow for `-w action` is [`.github/workflows/gh-create-milestone.yml`](../../../.github/workflows/gh-create-milestone.yml).

Codex finds it through `.agents/skills/gh-create-milestone` and Claude Code through `.claude/skills/gh-create-milestone`; both are symlinks to this folder.

License: Apache-2.0
