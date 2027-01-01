# Maintaining gh-create-milestone

For people developing this skill — not read as part of answering a
`/gh-create-milestone` request (that's `../SKILL.md`).

## Layout

- `../SKILL.md` — the only file read at invocation time.
- `../README.md` — human-facing pointer; not read at invocation time.
- `../CHANGELOG.md` — version history; update it alongside `metadata.version` in `SKILL.md`.
- `../scripts/gh_create_milestone.py` — expands the versions, finds the milestones by title (all pages, open and closed), and sends only the fields that differ: with `gh api -X POST|PATCH --input -` (`GhClient`) or `urllib` (`ApiClient`), or by starting the workflow (`run_workflow`). Then it reads each one back and checks the title, the description and the due date.
- `../../../../.github/workflows/gh-create-milestone.yml` — the `workflow_dispatch` workflow for `-w action`. It runs the script with `-w gh` and the repository's token. Keep its inputs (`versions`, `due`, `clear_due`) and `WORKFLOW` in the script in step; a test checks both.
- `../tests/` — Red/Green suite; each test puts a fake `gh` on `PATH` that keeps milestones in a JSON file, and can append a footer to test the read-back. The same fake runs behind a local HTTP server for `-w api` (`GH_CREATE_MILESTONE_API_URL`), and acts as the workflow for `-w action`.
- `../assets/EXAMPLES.md` — worked examples (ASD-STE100, about 80%); keep their output true to what the script prints.
- `../agents/openai.yaml` — OpenAI-agent interface metadata.

## Running tests

```
uv run pytest tests/test_gh_create_milestone.py
```

Write the failing test first for any change in behavior. The template lives in `template()` in the script; when it changes, change the script, the tests, `SKILL.md` and the examples together.

## Versioning

Bump `metadata.version` in `../SKILL.md` when something visible to an invocation changes (a flag, a default, the template), not for documentation or test-only changes.
