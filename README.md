# 🦛 Gobble

[![CI](https://github.com/ng/gobble/actions/workflows/ci.yml/badge.svg)](https://github.com/ng/gobble/actions/workflows/ci.yml) [![Codecov](https://codecov.io/gh/ng/gobble/branch/main/graph/badge.svg)](https://app.codecov.io/github/ng/gobble)

**Hungry for disk space.** Gobble finds Git worktrees, build directories and Claude Code scratchpads on macOS and Linux. Start with a report, then pick a build directory to move to Trash.

![Gobble scan showing locked, changed and clean worktrees and their build sizes](docs/images/scan.png)

## Install

On macOS, install the prebuilt Apple Silicon or Intel binary with Homebrew.

```sh
brew tap ng/gobble https://github.com/ng/gobble
brew trust --formula ng/gobble/gobble
brew install ng/gobble/gobble
```

The trust command authorizes this formula only. Skip that line on older Homebrew versions without the trust command.

**Direct downloads.** [GitHub Releases](https://github.com/ng/gobble/releases/latest) has archives for Apple Silicon, Intel Macs and Linux x86-64 (glibc). Check your archive against `SHA256SUMS` with `shasum -a 256` or `sha256sum`, then extract `gobble` into a directory on your PATH. Scans use Git, du and id. Previewing a cleanup also requires lsof. Applying it requires macOS.

**From source.** To build directly with a recent stable Rust toolchain, run `cargo install --locked --path .` from this checkout.

## Explore

```sh
# Start in a repository or a directory of projects
gobble
gobble trees --root ~/Documents/GitHub
gobble caches --root ~/Documents/GitHub
gobble scratch
gobble scan --root ~/Documents/GitHub --json
```

- **trees** asks Git for linked worktrees, including checkouts outside the scan root. It reports locks, stale registrations, local changes and whether a common base branch contains the commit. It leaves branches and worktrees alone.
- **caches** measures checkout-level `target`, `.next`, `node_modules`, `.build` and `.terraform/providers` directories. The largest appear first.
- **scan** combines both reports. It is the default. Use `trees` alone for a faster check on large projects.
- **scratch** measures Claude Code scratchpads under `/tmp/claude-<uid>/<project>/<session>/scratchpad`. These can contain real work, including linked checkouts. Scratchpads are reported separately to avoid adding their sizes to the workspace total.

Use trusted repositories. Discovery starts at the current directory or `--root`, goes three levels deep, skips hidden and common build directories, and stops at a Git checkout. Git can still find linked worktrees inside hidden folders. Gobble uses local refs without fetching. Squash merges may not show as contained. A clean status excludes ignored files.

Sizes come from `du -skx`. Shared files and filesystem clones can make the measured total larger than the space you would recover.

## Clean one directory

From a Rust checkout, for example, preview the exact path first.

```sh
gobble clean ./target
gobble clean ./target --apply
```

![A cleanup preview for a six MiB Rust target directory](docs/images/clean.png)

Only the second command moves anything. It uses macOS `/usr/bin/trash`. Restore the item from Trash if needed. Disk space returns after the item is removed from Trash. Gobble never empties it.

The path is relative to your shell, independent of `--root`. Gobble checks the directory name, project marker, Git ignore rules, tracked files, open files for your user via `lsof`, and selected sensitive names such as `.env`, private keys and nested Git checkouts. It refuses directory symlink targets and mounted filesystems with a different device ID. These checks are best effort. Stop builds first and review ignored files for anything you need. Gobble cannot detect every active process or custom file.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo doc --locked --no-deps --document-private-items
```

Tests use temporary repositories and never empty Trash or remove real worktrees.

The [CI workflow](https://github.com/ng/gobble/actions/workflows/ci.yml) saves Rust documentation and an LCOV report for 14 days. Open `gobble/index.html` in the extracted documentation. To reproduce coverage locally, install `cargo-llvm-cov` and the Rust `llvm-tools-preview` component, then run `cargo llvm-cov --locked`.

Screenshots show CLI output from disposable sample repositories with the temporary directory abbreviated to `~/sample`.

## Releases

Use Conventional Commits. A `fix:` or `perf:` change requests a patch release. A `feat:` change requests a minor release, including before 1.0. Breaking changes bump the minor version during 0.x and the major version after 1.0. Documentation, CI and test changes alone do not start a release.

Once CI passes on main, release-plz maintains a version and changelog PR using Git tags. Review and merge that PR to release. The workflow builds the version in Cargo.toml on three native runners, publishes the archives and checksums on GitHub, updates the Homebrew formula and checks the installed CLI. No crates.io credentials are required.
