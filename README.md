# 🦛 Gobble

**Hungry for disk space.** Gobble finds Git worktrees, build directories and Claude Code scratchpads on your Mac. Start with a report, then pick a build directory to move to Trash.

## Install

With Homebrew and the Xcode Command Line Tools installed, run

```sh
brew tap ng/gobble https://github.com/ng/gobble
brew trust --formula ng/gobble/gobble
brew install ng/gobble/gobble
```

The [formula](Formula/gobble.rb) builds from source. The trust command authorizes this formula only. Skip that line on older Homebrew versions without the trust command. To build directly with a recent stable Rust toolchain, run `cargo install --locked --path .` from this checkout.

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

Only the second command moves anything. It uses macOS `/usr/bin/trash`. Restore the item from Trash if needed. Disk space returns after the item is removed from Trash. Gobble never empties it.

The path is relative to your shell, independent of `--root`. Gobble checks the directory name, project marker, Git ignore rules, tracked files, open files for your user via `lsof`, and selected sensitive names such as `.env`, private keys and nested Git checkouts. It refuses directory symlink targets and mounted filesystems with a different device ID. These checks are best effort. Stop builds first and review ignored files for anything you need. Gobble cannot detect every active process or custom file.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Tests use temporary repositories and never empty Trash or remove real worktrees.
