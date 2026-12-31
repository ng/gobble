use super::*;
use crate::common::Fixture;

#[test]
fn output_on_another_device_is_rejected_before_traversal() {
    let f = Fixture::new("root-mount");
    let output = f.0.join("target");
    fs::create_dir(&output).unwrap();
    f.write("target/.env", "keep");
    // Simulate a mount boundary without mounting a disk on the developer's Mac.
    let other_device = platform::device(&output).unwrap().wrapping_add(1);
    let error = validate_filesystem(&output, other_device).unwrap_err();
    assert_eq!(error.to_string(), "Refusing a mounted directory");
    assert!(output.join(".env").exists());
}

#[test]
fn nested_mount_is_rejected() {
    let f = Fixture::new("mount");
    let dir = f.0.join("target");
    fs::create_dir_all(dir.join("mount")).unwrap();
    let foreign = platform::device(&dir).unwrap().wrapping_add(1);
    assert!(
        check_contents(&dir, foreign)
            .unwrap_err()
            .to_string()
            .contains("Another filesystem")
    );
}

#[cfg(target_os = "macos")]
#[test]
fn apply_requires_a_working_trash_utility_and_confirms_the_move() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new("apply");
    let path = f.0.join("target");
    fs::create_dir(&path).unwrap();
    f.write("target/sample", "payload");
    let tool = f.0.join("trash");
    let trash = Trash::with_tool(&tool);
    for script in [None, Some("echo unavailable >&2; exit 1"), Some("exit 0")] {
        if let Some(body) = script {
            f.write("trash", &format!("#!/bin/sh\n{body}\n"));
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert!(run_with_trash(&path, true, &trash, &Progress::Hidden).is_err());
        assert!(path.join("sample").exists());
    }
    f.write("trash", "#!/bin/sh\n/bin/mv \"$1\" \"$1.moved\"\n");
    let report = run_with_trash(&path, true, &trash, &Progress::Hidden).unwrap();
    report.print_terminal(
        &crate::Action::Clean {
            path: path.clone(),
            apply: true,
        },
        &f.0,
        Progress::Hidden,
    );
    assert!(report.action.unwrap().starts_with("Moved to Trash"));
    assert!(!path.exists());
    assert_eq!(
        fs::read_to_string(f.0.join("target.moved/sample")).unwrap(),
        "payload"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn batch_rechecks_each_approved_path_and_skips_newly_protected_files() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new("batch");
    let target = f.0.join("target");
    let next = f.0.join(".next");
    f.write("package.json", "{}");
    f.write(".gitignore", "/target/\n/.next/\n");
    fs::create_dir(&target).unwrap();
    fs::create_dir(&next).unwrap();
    let preview = crate::audit::scan(&f.0, false, true, &Progress::Hidden)
        .unwrap()
        .preview_all(&Progress::Hidden)
        .unwrap();
    assert_eq!(preview.passed_paths().len(), 2);
    f.write(".next/.env", "keep");
    let tool = f.0.join("trash");
    let trash = Trash::with_tool(&tool);
    f.write("trash", "#!/bin/sh\n/bin/mv \"$1\" \"$1.moved\"\n");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(apply_batch(&preview.passed_paths(), &trash).is_err());
    assert!(f.0.join("target.moved").is_dir());
    assert!(next.join(".env").exists());
    fs::remove_file(next.join(".env")).unwrap();
    crate::confirm_batch("yes", &[(&next, 0)], &trash).unwrap();
    assert!(f.0.join(".next.moved").is_dir());
}

#[cfg(target_os = "macos")]
#[test]
fn explicit_stage_needs_a_newer_matching_verified_rollback() {
    use std::time::{Duration, SystemTime};
    let f = Fixture::new("stage");
    f.write("Package.swift", "");
    f.write(".gitignore", "/.build/\n");
    let build = f.0.join(".build");
    let make = |name: &str, id: &str| {
        let stage = build.join(name);
        let app = stage.join("Previous.app");
        let contents = app.join("Contents");
        fs::create_dir_all(contents.join("MacOS")).unwrap();
        fs::copy("/usr/bin/true", contents.join("MacOS/Test")).unwrap();
        fs::write(
            contents.join("Info.plist"),
            format!(
                r#"<plist version="1.0"><dict>
            <key>CFBundleIdentifier</key><string>{id}</string>
            <key>CFBundleExecutable</key><string>Test</string>
            <key>CFBundlePackageType</key><string>APPL</string>
            </dict></plist>"#
            ),
        )
        .unwrap();
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(app)
                .status()
                .unwrap()
                .success()
        );
        stage
    };
    let old = make("mac-abc123", "example.test");
    fs::File::open(&old)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(7200))
        .unwrap();
    make("install-abc123", "example.test");
    make("mac-def456", "example.other");
    assert!(
        validate(&old)
            .unwrap_err()
            .to_string()
            .contains("Keeping rollback")
    );
    let new = make("mac-xyz123", "example.test");
    assert_eq!(validate(&old).unwrap(), old);
    assert!(validate(&new).is_err());
    assert!(validate(&build).is_err());
    f.write(".build/mac-xyz123/extra", "keep");
    assert!(validate(&old).is_err());
    f.write(".build/mac-abc123/.env", "keep");
    assert!(
        validate(&old)
            .unwrap_err()
            .to_string()
            .contains("Protected entry")
    );
    f.git(&["add", "-f", ".build/mac-abc123/.env"]);
    assert!(
        check_project(&old)
            .unwrap_err()
            .to_string()
            .contains("untracked")
    );
}

#[test]
fn only_exact_stage_names_are_recognized() {
    for path in [
        "mac-abc123",
        ".build/mac-current",
        ".build/install-12345!",
        ".build/other-123456",
        ".build/audit/run-123456",
    ] {
        assert!(stage_group(Path::new(path)).is_none());
    }
}

#[cfg(unix)]
#[test]
fn staging_paths_reject_links_and_protect_the_parent() {
    let f = Fixture::new("stage-links");
    f.write("Package.swift", "");
    f.write(".gitignore", "/.build/\n");
    let build = f.0.join(".build");
    let stage = build.join("install-aB3456");
    fs::create_dir_all(&stage).unwrap();
    std::os::unix::fs::symlink(&f.0, stage.join("Previous.app")).unwrap();
    assert!(
        validate(&stage)
            .unwrap_err()
            .to_string()
            .contains("Unexpected staging entry")
    );
    assert!(
        validate(&build)
            .unwrap_err()
            .to_string()
            .contains("Protected rollback")
    );
}

#[cfg(windows)]
fn move_aside(path: &Path) -> Result<()> {
    Ok(fs::rename(path, path.with_extension("moved"))?)
}

#[cfg(windows)]
#[test]
fn apply_confirms_that_the_folder_left_its_place() {
    let f = Fixture::new("apply");
    let path = f.0.join("target");
    fs::create_dir(&path).unwrap();
    f.write("target/sample", "payload");
    for mover in [
        (|_: &Path| bail!("unavailable")) as fn(&Path) -> Result<()>,
        |_| Ok(()),
    ] {
        let trash = Trash::with_mover(mover);
        assert!(run_with_trash(&path, true, &trash, &Progress::Hidden).is_err());
        assert!(path.join("sample").exists());
    }
    let trash = Trash::with_mover(move_aside);
    let report = run_with_trash(&path, true, &trash, &Progress::Hidden).unwrap();
    assert!(
        report
            .action
            .unwrap()
            .starts_with("Moved to the Recycle Bin")
    );
    assert!(!path.exists());
    assert!(f.0.join("target.moved/sample").exists());
}

#[cfg(windows)]
#[test]
fn batch_moves_only_confirmed_paths_that_still_pass() {
    let f = Fixture::new("batch");
    let (target, next) = (f.0.join("target"), f.0.join(".next"));
    f.write("package.json", "{}");
    f.write(".gitignore", "/target/\n/.next/\n");
    fs::create_dir(&target).unwrap();
    fs::create_dir(&next).unwrap();
    let preview = crate::audit::scan(&f.0, false, true, &Progress::Hidden)
        .unwrap()
        .preview_all(&Progress::Hidden)
        .unwrap();
    let paths = preview.passed_paths();
    assert_eq!(paths.len(), 2);
    let trash = Trash::with_mover(move_aside);
    for answer in ["", "n", "maybe"] {
        crate::confirm_batch(answer, &paths, &trash).unwrap();
        assert!(target.is_dir() && next.is_dir());
    }
    f.write(".next/.env", "keep");
    assert!(crate::confirm_batch("yes", &paths, &trash).is_err());
    assert!(!target.exists() && f.0.join("target.moved").is_dir());
    assert!(next.join(".env").exists());
}
