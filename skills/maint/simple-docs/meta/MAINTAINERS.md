# Maintaining simple-docs

For people developing this skill — not read as part of answering a
`/simple-docs` request (that's `../SKILL.md`).

## Layout

- `../SKILL.md` — the only file read at invocation time.
- `../README.md` — human-facing pointer; not read at invocation time.
- `../CHANGELOG.md` — version history; update it alongside `metadata.version` in `SKILL.md`.
- `../scripts/check_docs.py` — the check. It splits Markdown into blocks, counts words, and compares sets of facts with `git show REV:FILE`.
- `../tests/` — Red/Green suite; each test writes its own files or scratch repository.
- `../assets/EXAMPLES.md` — worked examples (ASD-STE100, about 80%); keep their output true to what the script prints.
- `../agents/openai.yaml` — OpenAI-agent interface metadata.

## Running tests

```
uv run pytest tests/test_check_docs.py
```

Write the failing test first for any change in behavior. The limits are `MAX_WORDS` and `MAX_SENTENCES` in the script. When you change one, change the rules in `SKILL.md` also.

## Versioning

Bump `metadata.version` in `../SKILL.md` when something visible to an invocation changes (a rule, an option, a limit), not for documentation or test-only changes.
