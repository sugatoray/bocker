# update-commit-authors

Rewrites the authorship of a range of local commits to this repository's convention: Sugato Ray as author and committer, and `Co-authored-by` trailers for Sugato Ray and the agent. Run it with `/update-commit-authors BASE`; see [SKILL.md](SKILL.md) for the options and [assets/EXAMPLES.md](assets/EXAMPLES.md) for examples.

## Layout

```
update-commit-authors/
├── agents/
│   └── openai.yaml
├── assets/
│   └── EXAMPLES.md
├── meta/
│   └── MAINTAINERS.md
├── scripts/
│   └── update_commit_authors.py
├── tests/
│   └── test_update_commit_authors.py
├── CHANGELOG.md
├── README.md
└── SKILL.md
```

Codex finds it through `.agents/skills/update-commit-authors` and Claude Code through `.claude/skills/update-commit-authors`; both are symlinks to this folder.

License: Apache-2.0
