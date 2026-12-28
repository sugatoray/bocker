# Maintaining update-banners

For people developing this skill — not read as part of answering an
`/update-banners` request (that's `../SKILL.md`).

## Layout

- `../SKILL.md` — the only file read at invocation time.
- `../README.md` — human-facing pointer; not read at invocation time.
- `../CHANGELOG.md` — version history; update it alongside `metadata.version` in `SKILL.md`.
- `../tests/` — checks that the files, commands and messages `SKILL.md` names still exist in the repository.
- `../assets/EXAMPLES.md` — worked examples (ASD-STE100, about 80%); keep their output true to what the builder prints.
- `../agents/openai.yaml` — OpenAI-agent interface metadata.

The skill has no script. The builder is `src/packages/bocker/scripts/create-banner.cjs`, with its own tests in `tests/packages/bocker/create_banner.cjs`. Put new behavior there, not here. The people-facing guide is `src/packages/bocker/docs/banner/README.md`.

## Running tests

```
uv run pytest tests/test_update_banners.py
```

When the builder's files, commands or messages change, change `SKILL.md`, the examples and the test together.

## Versioning

Bump `metadata.version` in `../SKILL.md` when something visible to an invocation changes (an option, a default, a step), not for documentation or test-only changes.
