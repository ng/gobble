# 🦛 Gobble

[![CI](https://github.com/ng/gobble/actions/workflows/ci.yml/badge.svg)](https://github.com/ng/gobble/actions/workflows/ci.yml) [![Codecov](https://codecov.io/gh/ng/gobble/branch/main/graph/badge.svg)](https://app.codecov.io/github/ng/gobble)

**Find the disk space left behind by coding agents.** Gobble scans Git worktrees and build folders on macOS, Linux and Windows. On macOS and Windows, you can move selected build folders to Trash or the Recycle Bin.

## Why use Gobble?

You give three coding agents three tasks in the same repo. Each agent works in a separate Git worktree, installs dependencies and runs a build. You merge the changes, but each checkout still has its own `node_modules`, `.next` or `target` folder. Git can report a clean worktree while gigabytes of ignored files remain.

Run **`gobble`** after merging a batch of PRs, before starting another round of builds, or when your disk is filling up. It follows Git’s links to checkouts outside the current folder, shows which worktrees have changes, and ranks build folders by size. You can clean up rebuildable outputs while keeping the checkouts, branches and source files.

Working without agents? Run `gobble --root ~/Documents/GitHub` to find large build folders across your projects. For recurring read-only checks, [give your agent these instructions](docs/agents.md).

## What a scan looks like

```text
🦛  Gobble  ·  READ ONLY
  Build folders  3.00 GiB  ·  Available  79.30 GiB  ·  Total  460.43 GiB

  Build folders to check  2.75 GiB
     2.00 GiB  ━━━━━━━━━━━━  today          client/node_modules
   768.00 MiB  ━━━━━───────  12 days ago    docs/.next

  Skipped
   256.00 MiB  3 days ago     api/target  Missing Cargo.toml

  gobble all  Check all folders without moving files
  gobble!  Review and confirm before moving to Trash
```

| I want to… | Run | What happens |
| --- | --- | --- |
| Find large folders | `gobble` | Read-only scan of the current directory and linked worktrees |
| Check one folder | `gobble clean ./target` | Preview that path and check for protected or open files |
| Check everything | `gobble all` | Preview all measured build folders. Nothing moves |
| Clean up on macOS | `gobble!` | Review the exact paths, then type **yes** to move them to Trash. **Enter** cancels |
| Clean up on Windows | `gobble all --apply` | The same review, then a move to the Recycle Bin |

**A preview frees zero bytes.** A confirmed cleanup reports how much it moved to Trash, using the sizes measured during the preview. Those files still take up space until permanently deleted. Gobble never empties Trash.

## Install

### macOS with Homebrew

```sh
brew tap ng/gobble https://github.com/ng/gobble
brew trust --formula ng/gobble/gobble
brew install ng/gobble/gobble
```

The trust command authorizes only this formula. Skip that line on older Homebrew versions without `brew trust`.

### Binary downloads

[GitHub Releases](https://github.com/ng/gobble/releases/latest) includes Apple Silicon, Intel Mac, Linux x86-64 (glibc) and Windows x86-64 archives. Verify the archive against `SHA256SUMS` with `shasum -a 256` or `sha256sum`. Extract `gobble` and the macOS shortcut `gobble!` together into a directory on your PATH. The Windows ZIP contains only `gobble.exe`. Check it with `Get-FileHash`.

### From source

With a recent stable Rust toolchain, run these commands from the checkout.

```sh
cargo install --locked --path .
# Optional macOS shortcut, installed beside the Cargo binary
install -m 755 'scripts/gobble!' "${CARGO_HOME:-$HOME/.cargo}/bin/gobble!"
```

On macOS and Linux, scans use Git, `du`, `df` and `id`. Cleanup checks need `lsof`. Moving files requires macOS with `/usr/bin/trash`. On Windows 10 and later, Gobble needs only Git and uses the Windows API for the rest.

## Scan a workspace

```sh
gobble --root ~/Documents/GitHub
gobble trees          # Git worktrees and their status
gobble caches         # Build folders, largest first
gobble scratch        # Claude Code scratchpads, reported separately
```

- **Build folders** includes every measured checkout-level `target`, `.next`, `node_modules`, `.build` and `.terraform/providers` folder, plus [generated Unity folders](#unity-projects). **Available** and **Total** describe the scan root’s volume. Linked worktrees may be on other volumes.
- **Build folders to check** passed initial project and Git checks. Run `gobble all` to check their contents and open files. Use `gobble all -v` for full paths and individual skip reasons.
- **Last use** is the newest change of the folder itself or of an entry directly in it. Changes in deeper folders may not show, and reading files never does. Treat it as a hint. JSON reports have it as `last_used_unix`.
- **Worktrees** shows locks, stale registrations, local changes and whether a common base branch contains the commit. Git’s `clean` status excludes ignored files. Gobble leaves worktrees and branches alone.

Gobble searches three levels deep, skips hidden and common build directories and stops at a checkout. Git can report linked checkouts **outside your scan root**. Gobble uses local refs without fetching. Squash merges may not show as contained. Use `gobble scratch` to inspect Claude Code scratchpads under `/tmp/claude-<uid>/<project>/<session>/scratchpad`, or below `claude` in the Windows temp folder. They may contain active work. Gobble never targets the scratchpad itself, though a linked checkout inside it can have build folders in the report.

### Unity projects

Gobble looks for `ProjectSettings/ProjectVersion.txt` up to three levels below each checkout and measures the folders that Unity generates beside it.

| Folder | Cleanup |
| --- | --- |
| `Library` | Offered. Unity imports all assets again, so **the next start is slow**. Packages from a registry are downloaded again |
| `Temp`, `obj` or `Obj` | Offered |
| `Logs` | Measured only. Unity can't restore old logs |
| `Assets`, `Packages`, `ProjectSettings`, `UserSettings` | Never listed or offered |

Close the project first. Gobble refuses all folders of a project while the Unity editor or a batch build has `Temp/UnityLockfile` or a database lock in `Library` open. The Git checks apply as usual, so the folder must be ignored and untracked.

### If a check fails

Gobble reports unreadable paths and continues with accessible folders. External read-only commands have a 60-second limit per invocation. An unavailable open-file check blocks cleanup. Gobble never retries with elevated privileges. Use `gobble all -v` to see the affected paths. Stop any active builds before retrying.

General temp folders and Codex session data are outside the cleanup list. Use `gobble scratch` for a separate read-only Claude scratchpad report.

### Follow progress

The hippo and percentage track folders completed in the current phase. Each folder counts once, regardless of size. A spinner appears when the total is unknown. Gobble runs up to four read-only tasks concurrently. The displayed path stays put until that task finishes, and `+2 more` means two other tasks are running.

Green **READ ONLY** marks scans and previews. Red **WRITE** marks a Trash confirmation or a command that can move files. Set `NO_COLOR=1` to disable color.

| Option | Effect |
| --- | --- |
| `-v`, `--verbose` | Keep a scrolling log of operations and paths on stderr |
| `-q`, `--quiet`, `--silent` | Hide progress and the text report. Keep warnings, errors and requested JSON |
| `--json` | Emit a machine-readable report with warnings. Live progress also stays off when output is redirected |

## Local diagnostic history

Gobble saves one JSON line per completed command on this machine. On macOS, review recent runs with

```sh
tail -n 5 ~/Library/Logs/Gobble/history.jsonl
```

On Linux the file is `$XDG_STATE_HOME/gobble/history.jsonl` or `~/.local/state/gobble/history.jsonl`. On Windows it is `%LOCALAPPDATA%\Gobble\history.jsonl`. Set `GOBBLE_LOG=0` to disable logging. Gobble keeps the current and previous files, each up to 4 MiB. It skips logging if the private directory is unavailable or busy. Oversized reports are marked as truncated.

Records include the time, version, working directory, command arguments, report and errors. Reports can include absolute paths, Git branches, commit IDs, sizes and skip reasons. Review them before sharing. For `all --apply`, the report describes the preview. It does not establish which folders moved.

If a scan misses a folder, run `gobble inspect PATH --json` to measure it and record why the project checks accept or reject the path. This command never moves files. Use `gobble clean PATH` for a full preview including protected entries and open files.

## Move files to Trash

Stop builds and review the contents first. Choose folders you can rebuild. **The single-folder command with `--apply` moves the folder immediately after checking it.**

```sh
gobble clean ./target          # Preview only
gobble clean ./target --apply  # Move this folder to Trash or the Recycle Bin
```

On macOS, you can preview an individual Swift package rollback with `gobble clean .build/mac-abc123`. Gobble recognizes `mac-` and `install-` followed by six ASCII letters or digits directly under `.build`. The folder must contain only a signed `Previous.app` with no symlinks. A newer folder in the same group must also pass signature verification and have the same bundle identifier. Gobble compares directory modification times. Check that the retained backup works before approving a move. Gobble skips the enclosing `.build` during cleanup and never selects these rollbacks for batch cleanup.

### Recycle Bin on Windows

Gobble never deletes a folder permanently, not even when Windows would. It leaves the folder in place and reports the reason if

- the folder is on a network or removable drive
- the Recycle Bin is turned off for the drive, or its settings can't be read
- the folder doesn't fit beside the current contents. Windows would otherwise delete the oldest items to make room

Open files are found with the Windows Restart Manager, which checks roughly 10,000 to 30,000 files per second. A preview of a large folder can take several seconds. If a check fails, Gobble refuses the folder.

### Clean up a batch

For a batch, `gobble!` runs `gobble all --apply`. Use the longer command on Windows or if your shell expands exclamation marks. Gobble requires an interactive terminal, shows a fresh list and asks once. It rechecks each approved path before moving it, one at a time. Skipped folders stay in place.

Gobble checks the project marker, Git ignore rules, tracked files, open files for your user, and selected sensitive entries such as `.env`, private keys and nested checkouts. It refuses directory symlink targets and mounts on another device. These checks are best effort. Ignored folders can contain work that Git cannot restore. Shared files and filesystem clones can make measured sizes exceed the space eventually reclaimed.

## Use with coding agents

When a task creates substantial build output, run `gobble all --json` once after the last build to report the folders that passed checks. Skip routine turns and small incremental builds. Read `warnings` before interpreting an empty list. For a full inventory, use `gobble --json`. See [the agent integration guide](docs/agents.md) for a copyable `AGENTS.md` section.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo doc --locked --no-deps --document-private-items
```

Terminal tests use Python 3.9 or newer and run on macOS and Linux only. Code that depends on the operating system belongs in `src/platform`. On Windows, `cargo test -- --ignored` also moves a small folder to your real Recycle Bin and needs an elevated prompt. Tests use temporary repositories and never empty Trash or remove real worktrees.

The [CI workflow](https://github.com/ng/gobble/actions/workflows/ci.yml) saves Rust documentation and an LCOV report for 14 days. Open `gobble/index.html` in the extracted documentation. To reproduce coverage locally, install `cargo-llvm-cov` and the Rust `llvm-tools-preview` component, then run `cargo llvm-cov --locked`.

## Releases

Use Conventional Commits. A `fix:` or `perf:` change requests a patch release. A `feat:` change requests a minor release, including before 1.0. Breaking changes bump the minor version during 0.x and the major version after 1.0. Documentation, CI and test changes alone do not start a release.

Once CI passes on main, release-plz maintains a version and changelog PR using Git tags. Review and merge that PR to release. The workflow builds the version in Cargo.toml on four native runners, publishes the archives and checksums on GitHub, updates the Homebrew formula and checks the installed CLI. No crates.io credentials are required.
