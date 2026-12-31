use std::{
    fs,
    process::{Command, Output},
};
#[cfg(unix)]
use std::{os::unix::fs::symlink, path::PathBuf};
mod common;
use common::Fixture;
impl Fixture {
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_gobble"))
            .env("GOBBLE_LOG", "0")
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
    fn report(&self, args: &[&str]) -> serde_json::Value {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
}
#[test]
fn linked_checkouts() {
    let f = Fixture::new("linked");
    f.git(&["worktree", "add", "-b", "topic", "nested checkout"]);
    f.git(&["worktree", "lock", "nested checkout"]);
    f.write("nested checkout/untracked", "keep");
    let r = f.report(&["trees", "--json"]);
    assert_eq!(r["trees"].as_array().unwrap().len(), 1);
    let t = &r["trees"][0];
    assert_eq!(t["dirty"], true);
    assert_eq!(t["locked"], true);
    assert_eq!(t["contained_in"], "main");
    assert_eq!(t["branch"], "topic");
    assert!(r["warnings"].as_array().unwrap().is_empty());
}
#[test]
fn preview_and_guards() {
    let f = Fixture::new("preview");
    fs::create_dir(f.0.join("target")).unwrap();
    f.write("target/data", "build");
    let r = f.report(&["scan", "--json"]);
    assert_eq!(r["directories"].as_array().unwrap().len(), 1);
    let p = f.report(&["clean", "target", "--json"]);
    assert!(p["action"].as_str().unwrap().contains("Preview"));
    assert!(f.0.join("target/data").exists());
    f.write("target/.env.local", "private");
    assert!(!f.run(&["clean", "target"]).status.success());
    fs::remove_file(f.0.join("target/.env.local")).unwrap();
    f.git(&["add", "-f", "target/data"]);
    assert!(!f.run(&["clean", "target"]).status.success());
}
#[test]
fn refuse_symlink_and_unknown_directory() {
    let f = Fixture::new("link");
    fs::create_dir(f.0.join("notes")).unwrap();
    f.link("notes", "target");
    for path in ["target", "notes"] {
        assert!(!f.run(&["clean", path]).status.success());
    }
}
#[test]
fn refuses_open_file() {
    let f = Fixture::new("busy");
    fs::create_dir(f.0.join("target")).unwrap();
    let _file = fs::File::create(f.0.join("target/data")).unwrap();
    let out = f.run(&["clean", "target"]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("In use"),
        "{out:?}"
    );
}

#[test]
fn missing_checkout_is_reported_without_pruning() {
    let f = Fixture::new("stale");
    f.git(&["worktree", "add", "--detach", "temporary"]);
    fs::remove_dir_all(f.0.join("temporary")).unwrap();
    for _ in 0..2 {
        let report = f.report(&["trees", "--json"]);
        let tree = &report["trees"][0];
        assert_eq!(tree["prunable"], true);
        assert!(tree["dirty"].is_null());
        assert!(tree["branch"].is_null());
    }
}

#[test]
fn caches_measure_projects_without_reporting_trees() {
    let f = Fixture::new("caches");
    f.git(&["worktree", "add", "--detach", ".claude/worktrees/demo"]);
    fs::create_dir_all(f.0.join(".claude/worktrees/demo/target")).unwrap();
    let report = f.report(&["caches", "--json"]);
    assert!(report["trees"].as_array().unwrap().is_empty());
    assert_eq!(report["directories"].as_array().unwrap().len(), 1);
    let output = f.run(&["caches"]);
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .replace('\\', "/")
            .contains("demo/target")
    );
}

#[test]
fn cleanup_requires_project_marker_and_ignore_rule() {
    let f = Fixture::new("terraform");
    fs::create_dir_all(f.0.join(".terraform/providers")).unwrap();
    let args = ["clean", ".terraform/providers"];
    assert!(!f.run(&args).status.success());
    f.write("main.tf", "");
    f.write(".gitignore", "!/.terraform/providers/");
    assert!(!f.run(&args).status.success());
    f.write(".gitignore", "/.terraform/");
    let preview = f.run(&args);
    assert!(preview.status.success(), "{preview:?}");
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Preview only"));
    assert!(f.0.join(".terraform/providers").exists());
}

// Scope command doubles to one child. Parallel tests keep the real PATH.
#[cfg(unix)]
impl Fixture {
    fn with_tool(&self, name: &str, body: &str, args: &[&str]) -> Output {
        use std::os::unix::fs::PermissionsExt;
        let bin = self.0.join(".tools");
        fs::create_dir_all(&bin).unwrap();
        let tool = bin.join(name);
        fs::write(&tool, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(tool, fs::Permissions::from_mode(0o700)).unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let paths = std::iter::once(bin).chain(std::env::split_paths(&path));
        Command::new(env!("CARGO_BIN_EXE_gobble"))
            .current_dir(&self.0)
            .env("GOBBLE_LOG", "0")
            .env("PATH", std::env::join_paths(paths).unwrap())
            .args(args)
            .output()
            .unwrap()
    }
}

#[test]
fn workspace_discovery_deduplicates_siblings_and_skips_hidden_projects() {
    let f = Fixture::new("discovery");
    f.git(&["worktree", "add", "--detach", "workspace/a"]);
    f.git(&["worktree", "add", "-b", "topic", "workspace/b"]);
    f.write("workspace/b/notes", "work in progress");
    f.git(&["worktree", "add", "--detach", "workspace/c"]);
    f.git(&["worktree", "lock", "workspace/c"]);
    f.git(&["worktree", "add", "--detach", "workspace/d"]);
    fs::remove_dir_all(f.0.join("workspace/d")).unwrap();
    for dir in [".hidden", "node_modules", "one/two/three/deeper"] {
        let p = f.0.join("workspace").join(dir);
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join(".git"), "broken").unwrap();
    }
    f.link("workspace/a", "workspace/link");
    let out = f.run(&["--root", "workspace"]);
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    for expected in [
        "clean  detached",
        "changed  topic",
        "locked  detached",
        "stale registration",
        "in main",
        "4 linked worktrees",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn unreadable_checkout_and_invalid_repository_are_warnings() {
    let f = Fixture::new("broken");
    f.git(&["worktree", "add", "--detach", "workspace/good"]);
    f.git(&["worktree", "add", "--detach", "workspace/broken"]);
    f.write("workspace/broken/.git", "gitdir: missing");
    let out = f.run(&["trees", "--root", "workspace"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("unknown  detached"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Warning: Git failed"));
    let r = f.report(&["trees", "--root", "workspace", "--json"]);
    assert_eq!(r["warnings"].as_array().unwrap().len(), 2);
    assert_eq!(r["trees"].as_array().unwrap().len(), 2);
}

#[cfg(unix)]
#[test]
fn measurement_errors_are_visible_and_do_not_fabricate_sizes() {
    let f = Fixture::new("sizes");
    fs::create_dir(f.0.join("target")).unwrap();
    for response in ["exit 1", "echo nonsense", "exit 0"] {
        let out = f.with_tool("du", response, &["caches", "--json"]);
        assert!(out.status.success());
        let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(r["directories"].as_array().unwrap().len(), 0);
        assert_eq!(r["warnings"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn unsafe_targets_and_failed_process_checks_cannot_apply() {
    let f = Fixture::new("guard");
    f.write("target", "file");
    let reject = |path: &str, reason: &str| {
        let out = f.run(&["clean", path, "--apply"]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(reason),
            "{out:?}"
        );
    };
    reject("target", "real build directory");
    fs::remove_file(f.0.join("target")).unwrap();
    fs::create_dir_all(f.0.join("target/deep")).unwrap();
    fs::create_dir_all(f.0.join("sub/target")).unwrap();
    reject("sub/target", "Git checkout root");
    f.write("target/deep/secret.pem", "keep");
    reject("target", "Protected entry");
    fs::remove_file(f.0.join("target/deep/secret.pem")).unwrap();
    f.write("target/deep/data", "keep");
    f.git(&["add", "-f", "target/deep/data"]);
    reject("target", "untracked");
    f.git(&["reset", "--", "target/deep/data"]);
    #[cfg(unix)]
    for response in ["exit 1", "exit 0", "echo warning >&2; echo partial"] {
        // Linux refuses --apply before this check, so test the preview there.
        let args: &[&str] = if cfg!(target_os = "macos") {
            &["clean", "target", "--apply"]
        } else {
            &["clean", "target"]
        };
        let out = f.with_tool("lsof", response, args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("Cannot check open files"));
        assert!(f.0.join("target/deep/data").exists());
    }
}

#[cfg(unix)]
#[test]
fn scratch_scans_only_the_selected_users_session_folders() {
    // Claim a fresh high-numbered temporary namespace, never the real user's.
    let f = Fixture::new("scratch");
    let uid = 4_000_000_000_u32 + std::process::id();
    let root = PathBuf::from(format!("/tmp/claude-{uid}"));
    fs::create_dir(&root).unwrap();
    let sandbox = Fixture(root);
    let scan = || {
        let out = f.with_tool("id", &format!("echo {uid}"), &["scratch", "--json"]);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    sandbox.write("ignored", "file");
    fs::create_dir_all(sandbox.0.join("s/123/scratchpad")).unwrap();
    fs::create_dir_all(sandbox.0.join("s/456/other")).unwrap();
    sandbox.write("s/123/scratchpad/notes", "test");
    symlink("123", sandbox.0.join("s/linked")).unwrap();
    let r = scan();
    assert_eq!(r["directories"].as_array().unwrap().len(), 1);
    assert!(
        r["directories"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("s/123/scratchpad")
    );
    drop(sandbox);
    assert!(scan()["directories"].as_array().unwrap().is_empty());
}

#[test]
fn invalid_scan_root_fails_instead_of_returning_an_empty_report() {
    let f = Fixture::new("no-root");
    let out = f.run(&["scan", "--root", "does-not-exist", "--json"]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(!out.stderr.is_empty());
}

#[test]
fn nested_checkout_blocks_cleanup_even_when_the_parent_is_ignored() {
    let f = Fixture::new("nested");
    fs::create_dir_all(f.0.join("target/package")).unwrap();
    f.write("target/package/.git", "gitdir: elsewhere");
    let out = f.run(&["clean", "target", "--apply"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Protected entry"));
    assert!(f.0.join("target/package/.git").exists());
}

#[test]
fn duplicate_registrations_are_only_counted_once() {
    let f = Fixture::new("duplicates");
    f.git(&["worktree", "add", "--detach", "checkout"]);
    let meta = f.0.join(".git/worktrees");
    fs::create_dir(meta.join("duplicate")).unwrap();
    for name in ["HEAD", "gitdir", "commondir"] {
        fs::copy(
            meta.join("checkout").join(name),
            meta.join("duplicate").join(name),
        )
        .unwrap();
    }
    fs::create_dir(f.0.join("checkout/target")).unwrap();
    let r = f.report(&["scan", "--json"]);
    assert_eq!(r["trees"].as_array().unwrap().len(), 1);
    assert_eq!(r["directories"].as_array().unwrap().len(), 1);
}

#[test]
fn missing_commit_does_not_look_merged() {
    let f = Fixture::new("refs");
    f.git(&["worktree", "add", "--detach", "checkout"]);
    f.git(&["-C", "checkout", "switch", "--orphan", "unborn"]);
    let report = f.report(&["trees", "--json"]);
    let tree = &report["trees"][0];
    assert_eq!(tree["branch"], "unborn");
    assert!(tree["contained_in"].is_null());
    assert!(report["warnings"].as_array().unwrap().len() == 1);
}

#[test]
fn build_outputs_are_sorted_largest_first_and_skip_symlinks() {
    let f = Fixture::new("size-order");
    fs::create_dir(f.0.join("target")).unwrap();
    fs::create_dir(f.0.join(".build")).unwrap();
    f.write(".build/example", &"x".repeat(64 * 1024));
    f.link(".build", "node_modules");
    let r = f.report(&["caches", "--json"]);
    let dirs = r["directories"].as_array().unwrap();
    assert_eq!(dirs.len(), 2);
    assert!(dirs[0]["path"].as_str().unwrap().ends_with(".build"));
    assert!(dirs[0]["bytes"].as_u64() > dirs[1]["bytes"].as_u64());
}

#[cfg(unix)]
#[test]
fn discovery_warns_on_unreadable_child_and_scans_siblings() {
    let f = Fixture::new("partial");
    f.git(&["worktree", "add", "--detach", "workspace/good"]);
    fs::create_dir(f.0.join("workspace/good/target")).unwrap();
    f.write("workspace/good/target/example", "data");
    // A symlink loop makes the metadata lookup fail even when running as root.
    fs::create_dir(f.0.join("workspace/bad")).unwrap();
    symlink(".git", f.0.join("workspace/bad/.git")).unwrap();
    let report = f.report(&["caches", "--root", "workspace", "--json"]);
    assert!(report["directories"].as_array().unwrap().iter().any(|d| {
        d["path"]
            .as_str()
            .unwrap()
            .ends_with("workspace/good/target")
    }));
    let warnings = report["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].as_str().unwrap().contains("workspace/bad"));
    assert!(!f.run(&["--root", "workspace/bad"]).status.success());
}

#[test]
fn quiet_suppresses_normal_output_but_preserves_errors_and_json() {
    let f = Fixture::new("quiet");
    for flag in ["-q", "--quiet", "--silent"] {
        let out = f.run(&["scan", flag]);
        assert!(out.status.success());
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
    }
    let err = f.run(&["-q", "clean", "missing"]);
    assert!(!err.status.success());
    assert!(err.stdout.is_empty() && !err.stderr.is_empty());
    let mut quiet = f.report(&["-q", "--json"]);
    let mut normal = f.report(&["--json"]);
    assert!(normal["disk"]["total_bytes"].as_u64().unwrap() > 0);
    // Available space can change between scans.
    for r in [&mut quiet, &mut normal] {
        assert!(r["disk"]["available_bytes"].is_u64());
        r["disk"]["available_bytes"] = 0.into();
    }
    assert_eq!(quiet, normal);
}

#[test]
fn verbose_logs_operations_separately_from_json() {
    let f = Fixture::new("verbose");
    fs::create_dir(f.0.join("target")).unwrap();
    let out = f.run(&["caches", "--verbose", "--json"]);
    assert!(out.status.success());
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(log.contains("Listing worktrees"));
    assert!(log.contains(&format!("Measuring  {}", f.0.join("target").display())));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["directories"].as_array().unwrap().len(), 1);
}

#[test]
fn numbered_preview_skips_ineligible_outputs_and_never_applies() {
    let f = Fixture::new("numbered");
    f.write("package.json", "{}");
    f.write(".gitignore", "/target/\n/.next/\n");
    for (name, len) in [("node_modules", 256), ("target", 128), (".next", 16)] {
        fs::create_dir(f.0.join(name)).unwrap();
        f.write(&format!("{name}/data"), &"x".repeat(len * 1024));
    }
    for (number, name) in [("1", "target"), ("2", ".next")] {
        let r = f.report(&[number, "--json"]);
        assert_eq!(
            r["directories"][0]["path"],
            f.0.join(name).to_str().unwrap()
        );
        assert!(r["action"].as_str().unwrap().contains("Preview"));
    }
    for args in [
        &["0"][..],
        &["3"],
        &["1", "--apply"],
        &["1", "clean", "target", "--apply"],
    ] {
        assert!(!f.run(args).status.success());
    }
    assert!(f.0.join("target/data").exists());
}

#[test]
fn all_previews_valid_outputs_and_reports_refusals() {
    let f = Fixture::new("all");
    f.write("package.json", "{}");
    f.write(".gitignore", "/target/\n/.next/\n");
    for dir in ["target", ".next"] {
        fs::create_dir(f.0.join(dir)).unwrap();
    }
    f.write("target/example", "keep");
    f.write(".next/.env", "protected");
    let r = f.report(&["all", "--json"]);
    assert_eq!(r["directories"].as_array().unwrap().len(), 1);
    assert_eq!(
        r["directories"][0]["path"],
        f.0.join("target").to_str().unwrap()
    );
    assert!(r["action"].as_str().unwrap().contains("1 of 2"));
    assert!(
        r["warnings"][0]
            .as_str()
            .unwrap()
            .contains("Protected entry")
    );
    assert!(f.0.join("target/example").exists());
    assert!(f.0.join(".next/.env").exists());
}

#[test]
fn batch_apply_requires_visible_interactive_confirmation() {
    let f = Fixture::new("batch-no-tty");
    for args in [
        &["all", "--apply"][..],
        &["all", "--apply", "--json"],
        &["all", "--apply", "-q"],
    ] {
        let out = f.run(args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("interactive terminal"));
    }
}

#[test]
fn empty_batch_omits_stats_and_distinguishes_skipped_folders() {
    let f = Fixture::new("empty-batch");
    let empty = f.run(&["all"]);
    assert!(empty.status.success());
    let text = String::from_utf8(empty.stdout).unwrap();
    assert!(text.contains("No build folders found."));
    assert!(!text.contains("0 of 0") && !text.contains("0 B"));
    fs::create_dir(f.0.join("target")).unwrap();
    f.write("target/.env", "keep");
    let skipped = f.report(&["all", "--json"]);
    assert_eq!(skipped["action"], "No build folders passed cleanup checks.");
    assert!(
        skipped["warnings"][0]
            .as_str()
            .unwrap()
            .contains("Protected entry")
    );
}

#[cfg(unix)]
#[test]
fn failed_measurements_do_not_imply_cleanup_checks_ran() {
    let f = Fixture::new("unmeasured");
    fs::create_dir(f.0.join("target")).unwrap();
    let out = f.with_tool("du", "exit 1", &["all", "--json"]);
    assert!(out.status.success());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["action"],
        "No build folders were measured. Check the warnings."
    );
    assert!(
        report["warnings"][0]
            .as_str()
            .unwrap()
            .contains("Could not measure")
    );
}

#[cfg(unix)]
#[test]
fn denied_measurements_and_unresolvable_outputs_do_not_block_siblings() {
    let f = Fixture::new("partial-measurement");
    fs::create_dir(f.0.join("target")).unwrap();
    fs::create_dir(f.0.join(".next")).unwrap();
    symlink("node_modules", f.0.join("node_modules")).unwrap();
    let out = f.with_tool(
        "du",
        r#"case "$2" in */target) echo "Permission denied" >&2; exit 1;; *) echo 12;; esac"#,
        &["caches", "--json"],
    );
    assert!(out.status.success());
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["directories"].as_array().unwrap().len(), 1);
    assert_eq!(r["directories"][0]["bytes"], 12 * 1024);
    let warnings = r["warnings"].to_string();
    for part in ["Permission denied", "target", "node_modules"] {
        assert!(warnings.contains(part), "{warnings}");
    }
}

#[test]
fn local_history_records_missed_outputs_and_rejections() {
    let f = Fixture::new("history");
    let run = |args: &[&str], enabled: bool| {
        Command::new(env!("CARGO_BIN_EXE_gobble"))
            .current_dir(&f.0)
            .env("HOME", &f.0)
            .env("LOCALAPPDATA", &f.0)
            .env_remove("XDG_STATE_HOME")
            .env("GOBBLE_LOG", if enabled { "1" } else { "0" })
            .args(args)
            .output()
            .unwrap()
    };
    let log =
        f.0.join(if cfg!(windows) {
            "Gobble"
        } else if cfg!(target_os = "macos") {
            "Library/Logs/Gobble"
        } else {
            ".local/state/gobble"
        })
        .join("history.jsonl");
    fs::create_dir_all(f.0.join(".build/simulator")).unwrap();
    f.write(".build/simulator/object", "private contents");
    let args = ["inspect", ".build/simulator", "--json"];
    let off = run(&args, false);
    assert!(!log.exists());
    let out = run(&args, true);
    assert!(out.status.success());
    assert_eq!(out.stdout, off.stdout);
    assert!(out.stderr.is_empty());
    assert!(!run(&["clean", ".build/simulator"], true).status.success());
    assert!(run(&["all", "--json"], true).status.success());
    let history = fs::read_to_string(&log).unwrap();
    assert!(!history.contains("private contents"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(log.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    let entries: Vec<serde_json::Value> = history
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries[0]["report"],
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    );
    assert!(
        entries[0]["report"]["action"]
            .as_str()
            .unwrap()
            .contains("Unsupported output")
    );
    assert!(
        entries[1]["error"]
            .as_str()
            .unwrap()
            .contains("Unsupported output")
    );
    assert!(
        entries[2]["report"]["warnings"][0]
            .as_str()
            .unwrap()
            .contains("Missing Package.swift")
    );
    fs::OpenOptions::new()
        .write(true)
        .open(&log)
        .unwrap()
        .set_len(4194304)
        .unwrap();
    assert!(run(&args, true).status.success());
    assert!(log.with_file_name("history.previous.jsonl").exists());
    assert_eq!(fs::read_to_string(log).unwrap().lines().count(), 1);
}

#[test]
fn reports_say_when_a_folder_was_last_used() {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    let f = Fixture::new("age");
    fs::create_dir(f.0.join("target")).unwrap();
    let file = fs::File::create(f.0.join("target/data")).unwrap();
    // The entry is newer than its directory, as after a write to an existing file.
    let time = SystemTime::now() + Duration::from_secs(3600);
    file.set_modified(time).unwrap();
    drop(file);
    let report = f.report(&["caches", "--json"]);
    let expected = time.duration_since(UNIX_EPOCH).unwrap().as_secs();
    assert_eq!(report["directories"][0]["last_used_unix"], expected);
    let text = String::from_utf8(f.run(&["caches"]).stdout).unwrap();
    assert!(text.contains("last used today"), "{text}");
}

fn unity_project(name: &str) -> Fixture {
    let f = Fixture::new(name);
    for dir in ["Assets", "Library", "Logs", "ProjectSettings", "Temp"] {
        fs::create_dir_all(f.0.join("game").join(dir)).unwrap();
    }
    f.write("game/ProjectSettings/ProjectVersion.txt", "");
    f.write("game/Library/ArtifactDB-lock", "");
    f.write("game/Temp/UnityLockfile", "");
    f.write(
        ".gitignore",
        "/game/Library/\n/game/Logs/\n/game/Temp/\n/game/Assets/\n",
    );
    f
}

#[test]
fn unity_folders_are_offered_except_for_logs_and_sources() {
    let f = unity_project("unity");
    let scan = f.report(&["--json"]);
    assert_eq!(scan["directories"].as_array().unwrap().len(), 3);
    let all = f.report(&["all", "--json"]);
    let mut names: Vec<_> = all["directories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let path = std::path::Path::new(d["path"].as_str().unwrap());
            path.strip_prefix(f.0.join("game")).unwrap().to_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, ["Library", "Temp"].map(std::path::PathBuf::from));
    assert!(all["warnings"].to_string().contains("old logs"));
    let preview = f.run(&["clean", "game/Library"]);
    assert!(preview.status.success(), "{preview:?}");
    assert!(String::from_utf8_lossy(&preview.stdout).contains("next start is slow"));
    assert!(!f.run(&["clean", "game/Assets"]).status.success());
    assert!(f.0.join("game/Library/ArtifactDB-lock").exists());
}

#[test]
fn open_unity_projects_are_refused() {
    let f = unity_project("unity-open");
    let _editor = fs::File::open(f.0.join("game/Temp/UnityLockfile")).unwrap();
    let out = f.run(&["clean", "game/Library", "--json"]);
    assert!(!out.status.success());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("Unity has this project open"), "{error}");
    let all = f.report(&["all", "--json"]);
    assert!(all["directories"].as_array().unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn scratch_measures_session_folders_in_the_temp_directory() {
    let f = Fixture::new("scratch");
    let scan = || {
        let out = Command::new(env!("CARGO_BIN_EXE_gobble"))
            .env("GOBBLE_LOG", "0")
            .env("TEMP", &f.0)
            .env("TMP", &f.0)
            .args(["scratch", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        report["directories"].as_array().unwrap().len()
    };
    assert_eq!(scan(), 0);
    fs::create_dir_all(f.0.join("claude/app/123/scratchpad")).unwrap();
    fs::create_dir_all(f.0.join("claude/app/456/other")).unwrap();
    f.link("claude/app/123", "claude/app/linked");
    assert_eq!(scan(), 1);
}
