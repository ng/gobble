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

## Quick start

| Command | What happens |
| --- | --- |
| `gobble` | See what’s taking up space. |
| `gobble clean ./target` | Check one folder by path. |
| `gobble all` | Check all build folders without moving anything. |
| `gobble!` | Review the passing folders and confirm before moving them to Trash on macOS. |

For automated reports, see [Using Gobble with coding agents](docs/agents.md).

## Explore

```sh
# Start in a repository or a directory of projects
gobble
gobble trees --root ~/Documents/GitHub
gobble caches --root ~/Documents/GitHub
gobble scratch
gobble all
gobble scan --root ~/Documents/GitHub --json
```

- **trees** asks Git for linked worktrees, including checkouts outside the scan root. It reports locks, stale registrations, local changes and whether a common base branch contains the commit. It leaves branches and worktrees alone.
- **caches** measures checkout-level `target`, `.next`, `node_modules`, `.build` and `.terraform/providers` directories. The largest appear first.
- **scan** combines both reports. It is the default. Use `trees` alone for a faster check on large projects.
- **all** previews all measured build directories. It lists those that pass cleanup checks, totals their size and reports skips as warnings. Nothing moves to Trash.
- **scratch** measures Claude Code scratchpads under `/tmp/claude-<uid>/<project>/<session>/scratchpad`. These can contain real work, including linked checkouts. Scratchpads are reported separately to avoid adding their sizes to the workspace total.

Green **READ ONLY** marks scans and previews. Red **WRITE** marks a Trash confirmation or a command that can move files. The hippo and percentage follow completed folders in the current phase. Each folder counts once regardless of size. A spinner indicates work without a known total. During workspace scans, `[3/12]` means the third of 12 discovered checkout roots. The report shows worktrees and measured directories in separate sections. On wide terminals, bars compare each directory with the largest one. Set `NO_COLOR=1` to disable color. The live display clears before the report and stays off for `--json` or redirected output.

- `-v` or `--verbose` logs each operation and path to stderr. Use `gobble -v --json > report.json` to follow a scan while saving the report.
- `-q`, `--quiet` or `--silent` suppresses progress and the text report. Warnings and errors remain visible. An explicit `--json` still produces the JSON report.

Use trusted repositories. Discovery starts at the current directory or `--root`, goes three levels deep, skips hidden and common build directories, and stops at a Git checkout. Git can still find linked worktrees inside hidden folders. Gobble uses local refs without fetching. Squash merges may not show as contained. A clean status excludes ignored files.

The scan summary shows the size of all measured build folders alongside available space and total capacity on the scan root’s volume (`df -Pk`). The build total includes skipped folders. Use `gobble all` to see the size that passed cleanup checks. Linked worktrees can live on other volumes. Directory sizes come from `du -skx`. Shared files and filesystem clones can make the measured total larger than the space you would recover.

## Preview or clean a workspace

Use `gobble all` for a read-only preview. On macOS, `gobble!` runs `gobble all --apply`. It lists the paths that passed, then asks once before moving them to Trash. Press Enter to cancel. Gobble rechecks each approved path before moving it and reports any failed moves. Linked worktrees can be outside the scan root. Review the whole list first.

To install the shortcut from source, copy `scripts/gobble!` beside the installed `gobble` executable. If your shell expands exclamation marks, use `gobble all --apply`.

Gobble runs up to four measurements or directory checks concurrently. One hippo moves above the current operation and a folder path. The path stays visible until that task finishes. `+2 more` means two other folders are being checked at the same time. Use `gobble -v` to keep a scrolling log instead. Trash moves run one at a time. Arbitrary temporary folders are outside the cleanup list.

## Clean one directory

Run `gobble` and look under **Build folders to check**. Start with a large output from a project you can rebuild. A Git worktree marked `clean` has no reported changes. It is never a cleanup target.

Run `gobble clean <path>` to check a specific folder. Paths are relative to your current directory when possible. **Skipped** lists directories that failed project or Git checks and explains why. The preview also checks the contents and open files. Review the path and anything you need to keep before running the separate `--apply` command shown on macOS.

For example, in a Rust checkout, `target` contains build outputs that Cargo can regenerate.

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
