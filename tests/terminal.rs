// The tests need the pseudo-terminals of Unix.
#![cfg(unix)]
mod common;

use common::Fixture;
use std::{fs, process::Command};

// A pipe would skip all interactive rendering. Use a real terminal and send
// only an empty line, so even a regression in the prompt can't receive "yes".
fn terminal(f: &Fixture, width: u16, args: &[&str]) -> String {
    run_in_terminal(
        f,
        width,
        args,
        std::path::Path::new(env!("CARGO_BIN_EXE_gobble")),
    )
}

fn run_in_terminal(f: &Fixture, width: u16, args: &[&str], binary: &std::path::Path) -> String {
    let out = Command::new("python3")
        .args(["-c", include_str!("terminal.py")])
        .arg(binary)
        .arg(width.to_string())
        .args(args)
        .env("GOBBLE_LOG", "0")
        .env("TERM", "xterm-256color")
        .env("NO_COLOR", "1")
        .env_remove("CLICOLOR_FORCE")
        .current_dir(&f.0)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn scan_shows_progress_and_separates_skipped_paths() {
    let f = Fixture::new("screen");
    let empty = terminal(&f, 40, &["caches"]);
    assert!(empty.contains("No build folders found."));
    f.git(&["worktree", "add", "-b", "feature", "linked"]);
    f.git(&["worktree", "lock", "linked"]);
    for name in ["target", "linked/target", ".build"] {
        fs::create_dir(f.0.join(name)).unwrap();
    }
    f.git(&["worktree", "add", "--detach", "missing"]);
    fs::remove_dir_all(f.0.join("missing")).unwrap();
    f.git(&["worktree", "add", "--detach", "broken"]);
    f.write("broken/.git", "gitdir: missing");
    let report = terminal(&f, 100, &[]);
    for expected in [
        "100%",
        "READ ONLY",
        "locked",
        "feature",
        "linked/target",
        "Skipped",
        "stale registration",
        "unknown",
        "Warning:",
        "Missing Package.swift",
        "gobble all",
    ] {
        assert!(
            report.contains(expected),
            "{expected} missing from {report}"
        );
    }
    let narrow = terminal(&f, 36, &["--verbose", "trees"]);
    assert!(narrow.contains("Listing worktrees") && narrow.contains("gobble caches"));
    let quiet = terminal(&f, 80, &["-q"]);
    assert!(quiet.contains("Warning:") && !quiet.contains("Gobble"));
    let json = terminal(&f, 80, &["--json"]);
    assert!(serde_json::from_str::<serde_json::Value>(&json).is_ok());
}

#[cfg(target_os = "macos")]
#[test]
fn interactive_cleanup_lists_paths_then_defaults_to_cancel() {
    let f = Fixture::new("prompt");
    let empty = terminal(&f, 80, &["all", "--apply"]);
    assert!(!empty.contains("[y/N]"));
    fs::create_dir(f.0.join("target")).unwrap();
    f.write("target/data", "keep");
    let preview = terminal(&f, 100, &["clean", "./target"]);
    assert!(preview.contains("Preview only") && preview.contains("--apply"));
    fs::create_dir(f.0.join(".build")).unwrap();
    let all = terminal(&f, 100, &["all", "--root", f.0.to_str().unwrap()]);
    assert!(all.contains("Passed cleanup checks") && all.contains("--root="));
    assert!(all.contains("use -v for paths") && all.contains("Space freed: 0 B"));
    let batch = terminal(&f, 100, &["all", "--apply"]);
    let (before, after) = batch.split_once("[y/N]").unwrap();
    assert!(before.contains("Move to Trash if you confirm") && before.contains("WRITE"));
    assert!(before.contains("prompt/target") && after.contains("Cancelled"));
    assert!(f.0.join("target/data").exists());
}

#[test]
fn narrow_scans_keep_paths_and_reasons_visible() {
    let f = Fixture::new("small-terminal");
    fs::create_dir(f.0.join(".build")).unwrap();
    let out = terminal(&f, 38, &["scan"]);
    assert!(out.contains("All measured folders were skipped."));
    fs::create_dir(f.0.join("target")).unwrap();
    let out = terminal(&f, 38, &["scan"]);
    assert!(out.contains("target") && !out.contains('━'));
}

#[test]
fn broken_checkout_is_not_an_empty_scan() {
    let f = Fixture::new("broken-terminal");
    fs::create_dir(f.0.join("broken")).unwrap();
    f.write("broken/.git", "gitdir: missing");
    let out = terminal(&f, 80, &["caches", "--root", "broken"]);
    assert!(out.contains("No build folders were measured. Check the warnings."));
    assert!(out.contains("Warning:"));
}

#[test]
fn root_with_control_characters_has_no_pasteable_batch_command() {
    let f = Fixture::new("control");
    let root = "two\nlines";
    fs::create_dir(f.0.join("target")).unwrap();
    std::os::unix::fs::symlink(&f.0, f.0.join(root)).unwrap();
    let out = terminal(&f, 90, &["caches", "--root", root]);
    assert!(out.contains("Build folders to check"));
    assert!(!out.contains("gobble all"));
}

#[cfg(target_os = "macos")]
#[test]
fn packaged_shortcut_is_advertised_and_asks_before_moving_files() {
    let f = Fixture::new("packaged cli");
    let bin = f.0.join("bin");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(f.0.join("target")).unwrap();
    let binary = bin.join("gobble");
    let shortcut = bin.join("gobble!");
    fs::copy(env!("CARGO_BIN_EXE_gobble"), &binary).unwrap();
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/gobble!"),
        &shortcut,
    )
    .unwrap();
    let scan = run_in_terminal(&f, 96, &["caches"], &binary);
    assert!(scan.contains("gobble!  Review and confirm"));
    let review = run_in_terminal(&f, 96, &[], &shortcut);
    assert!(review.contains("[y/N]") && review.contains("Cancelled"));
    assert!(f.0.join("target").is_dir());
}
