# gh-create-milestone

Creates or updates the GitHub release milestone `Release-v<VERSION>`, with the description `Release milestone for v<VERSION>` and an optional due date, and checks that nothing was added to the description. Run it with `/gh-create-milestone VERSION [--due YYYY-MM-DD]`; see [SKILL.md](SKILL.md) for the options and [assets/EXAMPLES.md](assets/EXAMPLES.md) for examples.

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

Codex finds it through `.agents/skills/gh-create-milestone` and Claude Code through `.claude/skills/gh-create-milestone`; both are symlinks to this folder.

License: Apache-2.0
