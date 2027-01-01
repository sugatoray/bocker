# Changelog

All notable changes to the `gh-create-milestone` skill are documented here.
Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [1.0.0] - 2027-01-01

### Added

- Initial release: `scripts/gh_create_milestone.py` creates the milestones `Release-v<VERSION>` with the description `Release milestone for v<VERSION>` and no due date unless `--due YYYY-MM-DD` is given, for one version, a range such as `0.42.0..0.45.0` or a list, or updates the milestones with those titles (`--clear-due` removes their dates). `-w`/`--workflow` picks how it writes: `gh` (`gh api` with the body on stdin, the default), `api` (the REST API with a token) or `action` (starts `.github/workflows/gh-create-milestone.yml`, which writes with the repository's own token, and waits for it). It reads each milestone back; with `gh` or `api` it writes the template line again if text was added, and it stops with an error if GitHub still holds other text. `--dry-run` only reports.
