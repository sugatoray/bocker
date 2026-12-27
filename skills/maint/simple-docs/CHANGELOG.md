# Changelog

All notable changes to the `simple-docs` skill are documented here.
Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [1.0.0] - 2026-12-27

### Added

- Initial release: rules for words, sentences, structure and facts, based on ASD-STE100 at about 80%.
- `scripts/check_docs.py` reports sentences over 25 words and paragraphs and list items that are too long. With `--against REV` it lists code, links, numbers and headings that a rewrite lost.
