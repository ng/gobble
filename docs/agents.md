# Using Gobble with coding agents

Let the agent check disk use once after a substantial build or batch of builds. Keep the decision to move files with whoever owns the workspace.

## Set up

Install Gobble on the machine that runs the build. From the agent’s shell, run `gobble all --json` in a trusted checkout. The command needs Git, and on macOS and Linux also du, id and lsof. A remote agent sees the disk in its own environment.

## Repository instructions

Copy this section into the repository’s `AGENTS.md` or equivalent instructions file.

```md
## Build cleanup

Run `gobble all --json` once from the repository root when a task or batch of
related builds has finished and likely created substantial new disk usage
(e.g. a clean build, simulator build, release archive or staged install).
Wait for builds and tests to finish. Skip routine turns, incremental edits,
small test runs and follow-ups with no substantial new output. Skip the
entire audit, including staging checks, when these conditions don't apply.
An explicit disk audit request or low disk space also warrants a check.

- Report the largest paths in `directories` and sum their `bytes`. Treat the
  total as an estimate. Flag paths outside the checkout separately.
- Mention how long ago `last_used_unix` was, and any `note` on a directory,
  such as the slow next start after removing a Unity `Library`.
- Include `disk.available_bytes` and `disk.total_bytes` when present.
- Summarize `warnings`. If the command fails, say which check failed.
- For missed build outputs, run `gobble inspect PATH --json` on each known
  directory. Report these sizes separately to avoid double counting.
- Keep outputs needed for ongoing work. Ask before moving files.
  Never pipe approval into Gobble or run unattended batch cleanup.
```

## Review the result

`gobble --json` lists measured directories. `gobble all --json` lists only those that passed the cleanup checks. The latter can still contain work you want to keep. In particular, Git ignores many files it cannot restore.

For example, an agent might report “Two build folders passed checks, totaling 1.8 GiB. The largest is `client/node_modules`. Gobble skipped `server/target` because a process has a file open. Nothing moved.”

On macOS, use `gobble clean <path>` to check a specific folder. For a batch, run `gobble!` in an interactive terminal and review the fresh list before answering. On Windows, use `gobble all --apply` instead of `gobble!`. Press Enter to cancel. Items in Trash or the Recycle Bin continue using disk space.
