# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0](https://github.com/ng/gobble/compare/v0.2.0...v0.3.0) - 2026-12-31

### Added

- support Windows and Unity projects ([#8](https://github.com/ng/gobble/pull/8))
- verify older Swift app rollbacks for individual cleanup ([#7](https://github.com/ng/gobble/pull/7))
- keep local diagnostic history and inspect missed build outputs ([#4](https://github.com/ng/gobble/pull/4))

### Other

- limit routine agent audits to substantial build batches ([#6](https://github.com/ng/gobble/pull/6))
- update Homebrew formula for v0.2.0

## [0.2.0](https://github.com/ng/gobble/compare/v0.1.0...v0.2.0) - 2026-12-28

### Added

- show live workspace scans and preview batch cleanup before moving to Trash ([#2](https://github.com/ng/gobble/pull/2))

### Other

- explain binary downloads and the release process
- update Homebrew formula for v0.1.0
- automate version PRs, native GitHub releases and binary Homebrew upgrades
- Test the output mount guard separately from nested mount detection
- Exercise scratchpad discovery, worktree edge cases and fail-closed cleanup
- Verify installed version, help and a real checkout in brew test
- Exercise the published Homebrew install on a fresh macOS runner
- Document the scan and cleanup APIs and cover nested and missing worktrees
- Measure Rust coverage, build documentation in CI and show CLI examples
- Use the Node 24 checkout action on macOS runners
- Document formula-specific trust for current Homebrew
- Distribute Gobble 0.1.0 through the project Homebrew tap
