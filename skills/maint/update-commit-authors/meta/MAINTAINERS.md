# Maintaining update-commit-authors

For people developing this skill — not read as part of answering a
`/update-commit-authors` request (that's `../SKILL.md`).

## Layout

- `../SKILL.md` — the only file read at invocation time.
- `../README.md` — human-facing pointer; not read at invocation time.
- `../CHANGELOG.md` — version history; update it alongside `metadata.version` in `SKILL.md`.
- `../scripts/update_commit_authors.py` — the rewrite. It builds each new commit with `git commit-tree` from the old tree, mapped parents and the old dates, then moves the branch with `git update-ref` against its old value.
- `../tests/` — Red/Green suite; each test builds a scratch repository.
- `../assets/EXAMPLES.md` — worked examples (ASD-STE100, about 80%); keep their output true to what the script prints.
- `../agents/openai.yaml` — OpenAI-agent interface metadata.

## Running tests

```
uv run pytest tests/test_update_commit_authors.py
```

Write the failing test first for any change in behavior. When the convention changes (a new agent, a new trailer to drop), change `AGENTS` or `DROP` in the script, the test, and `SKILL.md` together.

## Versioning

Bump `metadata.version` in `../SKILL.md` when something visible to an invocation changes (a flag, a default, the rewrite), not for documentation or test-only changes.
