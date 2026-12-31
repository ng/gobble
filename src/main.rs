//! Gobble inspects development workspaces on macOS, Linux and Windows.
//!
//! [Workspace scans](audit::scan) combine Git metadata with per-directory
//! disk usage. [Scratchpad scans](audit::scratch) stay separate because a
//! scratchpad can itself contain a linked checkout.
//!
//! All commands are read-only unless the caller explicitly requests
//! `clean PATH --apply` or confirms `all --apply`. See [the cleanup checks](clean::run) for limits.
//!
//! # Examples
//!
//! ```sh
//! gobble scan --root ~/Documents/GitHub
//! gobble trees --json
//! gobble clean ./target
//! ```

mod audit;
mod clean;
mod history;
mod platform;
mod progress;
mod unity;

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

use anyhow::Result;
use clap::{Parser, Subcommand};
use platform::{TRASH, Trash};
use progress::{Mode, Progress};
use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    name = "gobble",
    version,
    about = "🦛 Hungry for disk space. Inspect Git worktrees and build outputs."
)]
struct Cli {
    #[command(subcommand)]
    action: Option<Action>,
    /// Rescan and preview a numbered build directory (1 is the largest candidate)
    #[arg(hide = true)]
    number: Option<std::num::NonZeroUsize>,
    /// Directory containing projects, searched up to three levels deep
    #[arg(long, default_value = ".", global = true)]
    root: PathBuf,
    /// Emit a machine-readable report
    #[arg(long, global = true)]
    json: bool,
    /// Suppress progress and the text report. Keep warnings, errors and requested JSON
    #[arg(
        short,
        long,
        visible_alias = "silent",
        global = true,
        conflicts_with = "verbose"
    )]
    quiet: bool,
    /// Log each operation and path to stderr
    #[arg(short, long, global = true)]
    verbose: bool,
}

#[derive(Clone, Subcommand)]
enum Action {
    /// List linked worktrees and measure build outputs (default)
    Scan,
    /// Show linked Git worktrees, including missing checkouts
    Trees,
    /// Measure selected project-local build outputs
    Caches,
    /// Preview all build directories and report any failed checks
    All {
        /// Ask before moving all directories that pass the preview to the Trash or Recycle Bin
        #[arg(long)]
        apply: bool,
    },
    /// Inspect Claude scratchpads for the current user
    Scratch,
    /// Measure a directory and explain project support without offering cleanup
    Inspect { path: PathBuf },
    /// Preview one explicit build directory. Independent of --root
    Clean {
        path: PathBuf,
        /// Move this directory to the macOS Trash or Windows Recycle Bin after checking it again
        #[arg(long)]
        apply: bool,
    },
}

impl Action {
    fn name(&self) -> &'static str {
        match self {
            Self::Scan => "scan",
            Self::Trees => "trees",
            Self::Caches => "caches",
            Self::All { .. } => "all",
            Self::Scratch => "scratch",
            Self::Inspect { .. } => "inspect",
            Self::Clean { .. } => "clean",
        }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut snapshot = None;
    let result = run(&cli, &mut snapshot);
    history::record(&cli, snapshot.as_ref(), &result);
    result
}

fn run(cli: &Cli, snapshot: &mut Option<audit::Report>) -> Result<()> {
    let progress = Progress::new(cli);
    let action = if let Some(number) = cli.number {
        anyhow::ensure!(
            cli.action.is_none(),
            "Use gobble NUMBER on its own to preview a directory"
        );
        let scan = audit::scan(&cli.root, false, true, &progress)?;
        let path = scan.preview_path(number, &progress)?;
        Action::Clean { path, apply: false }
    } else {
        cli.action.clone().unwrap_or(Action::Scan)
    };
    let report = snapshot.insert(match &action {
        Action::Inspect { path } => audit::inspect_output(path, &progress),
        Action::Clean { path, apply } => clean::run(path, *apply, &progress),
        Action::All { apply } => {
            if *apply {
                anyhow::ensure!(
                    !cli.quiet
                        && !cli.json
                        && io::stdin().is_terminal()
                        && io::stdout().is_terminal(),
                    "Batch cleanup requires an interactive terminal and a visible preview. Use gobble all to preview only."
                );
            }
            audit::scan(&cli.root, false, true, &progress)?.preview_all(&progress)
        }
        Action::Scratch => audit::scratch(&progress),
        action => audit::scan(
            &cli.root,
            !matches!(action, Action::Caches),
            !matches!(action, Action::Trees),
            &progress,
        ),
    }?);
    if cli.json {
        println!("{}", serde_json::to_string_pretty(report)?);
    } else {
        if !cli.quiet {
            report.print(&action, &cli.root, progress);
        }
        if cli.quiet || !io::stdout().is_terminal() || !matches!(action, Action::All { .. }) {
            report.print_warnings(false);
        }
        if matches!(action, Action::All { apply: true }) {
            let paths = report.passed_paths();
            if !paths.is_empty() {
                let trash = Trash::system();
                trash.require()?;
                print!(
                    "\n{}  Move the {} listed folders to {TRASH}? [y/N] ",
                    Mode::Write.label(),
                    paths.len()
                );
                io::stdout().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                confirm_batch(&answer, &paths, &trash)?;
            }
        }
    }
    Ok(())
}

fn confirm_batch(answer: &str, paths: &[(&std::path::Path, u64)], trash: &Trash) -> Result<()> {
    if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        println!(
            "{}  Moving confirmed folders to {TRASH}",
            Mode::Write.label()
        );
        clean::apply_batch(paths, trash)?;
    } else {
        println!("Cancelled. Nothing moved.");
    }
    Ok(())
}
