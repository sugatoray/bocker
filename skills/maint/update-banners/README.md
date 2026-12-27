# update-banners

Changes the README banners of Bocker's npm packages: edits the source file, rebuilds the pages and images, and checks the result. Run it with `/update-banners` and say what to change; see [SKILL.md](SKILL.md) for the options and [assets/EXAMPLES.md](assets/EXAMPLES.md) for examples.

## Layout

```
update-banners/
├── agents/
│   └── openai.yaml
├── assets/
│   └── EXAMPLES.md
├── meta/
│   └── MAINTAINERS.md
├── tests/
│   └── test_update_banners.py
├── CHANGELOG.md
├── README.md
└── SKILL.md
```

Codex finds it through `.agents/skills/update-banners` and Claude Code through `.claude/skills/update-banners`; both are symlinks to this folder.

License: Apache-2.0
