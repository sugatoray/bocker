# Changelog

All notable changes to the `gh-create-milestone` skill are documented here.
Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [1.0.0] - 2027-01-01

### Added

- Initial release: `scripts/gh_create_milestone.py` creates the milestone `Release-v<VERSION>` with the description `Release milestone for v<VERSION>` and no due date unless `--due YYYY-MM-DD` is given, or updates the milestone with that title (`--clear-due` removes its date). It sends the body to `gh api` on stdin, reads the milestone back, writes the template line again if text was added, and stops with an error if GitHub still holds other text. `--dry-run` only reports.
