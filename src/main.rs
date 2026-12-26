//! Gobble inspects development workspaces on macOS.
//!
//! [Workspace scans](audit::scan) combine Git metadata with per-directory
//! disk usage. [Scratchpad scans](audit::scratch) stay separate because a
//! scratchpad can itself contain a linked checkout.
//!
//! All commands are read-only unless the caller explicitly requests
//! `clean PATH --apply`. See [the cleanup checks](clean::run) for limits.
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

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "gobble",
    version,
    about = "🦛 Hungry for disk space. Inspect Git worktrees and build outputs."
)]
struct Cli {
    #[command(subcommand)]
    action: Option<Action>,
    /// Directory containing projects, searched up to three levels deep
    #[arg(long, default_value = ".", global = true)]
    root: PathBuf,
    /// Emit a machine-readable report
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum Action {
    /// List linked worktrees and measure build outputs (default)
    Scan,
    /// Show linked Git worktrees, including missing checkouts
    Trees,
    /// Measure selected project-local build outputs
    Caches,
    /// Inspect Claude scratchpads for the current user
    Scratch,
    /// Preview one explicit build directory. Independent of --root
    Clean {
        path: PathBuf,
        /// Move this directory to the macOS Trash after checking it again
        #[arg(long)]
        apply: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let report = match cli.action.unwrap_or(Action::Scan) {
        Action::Clean { path, apply } => clean::run(&path, apply)?,
        Action::Scratch => audit::scratch()?,
        action => audit::scan(
            &cli.root,
            !matches!(action, Action::Caches),
            !matches!(action, Action::Trees),
        )?,
    };
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        report.print();
    }
    Ok(())
}
