# Maintaining gh-create-milestone

For people developing this skill — not read as part of answering a
`/gh-create-milestone` request (that's `../SKILL.md`).

## Layout

- `../SKILL.md` — the only file read at invocation time.
- `../README.md` — human-facing pointer; not read at invocation time.
- `../CHANGELOG.md` — version history; update it alongside `metadata.version` in `SKILL.md`.
- `../scripts/gh_create_milestone.py` — finds the milestone by title (all pages, open and closed), sends only the fields that differ with `gh api -X POST|PATCH --input -`, then reads it back and checks the title, the description and the due date.
- `../tests/` — Red/Green suite; each test puts a fake `gh` on `PATH` that keeps milestones in a JSON file, and can append a footer to test the read-back.
- `../assets/EXAMPLES.md` — worked examples (ASD-STE100, about 80%); keep their output true to what the script prints.
- `../agents/openai.yaml` — OpenAI-agent interface metadata.

## Running tests

```
uv run pytest tests/test_gh_create_milestone.py
```

Write the failing test first for any change in behavior. The template lives in `template()` in the script; when it changes, change the script, the tests, `SKILL.md` and the examples together.

## Versioning

Bump `metadata.version` in `../SKILL.md` when something visible to an invocation changes (a flag, a default, the template), not for documentation or test-only changes.
