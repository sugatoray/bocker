# simple-docs

Rewrites Markdown guides in simple language: ASD-STE100 at about 80%, with lists and tables in place of long paragraphs, and no lost facts. Run it with `/simple-docs FILE...`; see [SKILL.md](SKILL.md) for the rules and [assets/EXAMPLES.md](assets/EXAMPLES.md) for examples.

## Layout

```
simple-docs/
├── agents/
│   └── openai.yaml
├── assets/
│   └── EXAMPLES.md
├── meta/
│   └── MAINTAINERS.md
├── scripts/
│   └── check_docs.py
├── tests/
│   └── test_check_docs.py
├── CHANGELOG.md
├── README.md
└── SKILL.md
```

Codex finds it through `.agents/skills/simple-docs` and Claude Code through `.claude/skills/simple-docs`; both are symlinks to this folder.

License: Apache-2.0
