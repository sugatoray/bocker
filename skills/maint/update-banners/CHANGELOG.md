# Changelog

All notable changes to the `update-banners` skill are documented here.
Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [1.0.0] - 2026-12-27

### Added

- Initial release: turns a request into an edit of the banner sources, rebuilds the changed pages and PNGs with `npm run banner:png`, looks at each new image and runs the banner tests. `--package` limits the change, `--theme` sets the colours and `--check` only reports what is out of date. Covers adding a banner for a new companion package.
