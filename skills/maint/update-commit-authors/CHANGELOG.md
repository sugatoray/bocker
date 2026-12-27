# Changelog

All notable changes to the `update-commit-authors` skill are documented here.
Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [1.0.0] - 2026-12-26

### Added

- Initial release: `scripts/update_commit_authors.py` rewrites `BASE..BRANCH` to Sugato Ray as author and committer, with `Co-authored-by` trailers for Sugato Ray and the agent (`--agent claude|codex|devin`, or `--author`/`--co-author`). It drops `Co-authored-by` and `Claude-Session` trailers, keeps trees, dates and merges, keeps commits that are already right, writes a backup ref, and refuses commits already on the upstream without `--allow-pushed`. Dry run unless `--apply`.
