use super::*;
#[path = "../common/mod.rs"]
mod common;
use common::Fixture;

#[test]
fn output_on_another_device_is_rejected_before_traversal() {
    let f = Fixture::new("root-mount");
    let output = f.0.join("target");
    fs::create_dir(&output).unwrap();
    f.write("target/.env", "keep");
    // Simulate a mount boundary without mounting a disk on the developer's Mac.
    let other_device = output.metadata().unwrap().dev().wrapping_add(1);
    let error = validate_filesystem(&output, other_device).unwrap_err();
    assert_eq!(error.to_string(), "Refusing a mounted directory");
    assert!(output.join(".env").exists());
}

#[test]
fn nested_mount_is_rejected() {
    let f = Fixture::new("mount");
    let dir = f.0.join("target");
    fs::create_dir_all(dir.join("mount")).unwrap();
    let foreign = dir.metadata().unwrap().dev().wrapping_add(1);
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
    for script in [None, Some("echo unavailable >&2; exit 1"), Some("exit 0")] {
        if let Some(body) = script {
            f.write("trash", &format!("#!/bin/sh\n{body}\n"));
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert!(run_with_trash(&path, true, &tool, &Progress::Hidden).is_err());
        assert!(path.join("sample").exists());
    }
    f.write("trash", "#!/bin/sh\n/bin/mv \"$1\" \"$1.moved\"\n");
    let report = run_with_trash(&path, true, &tool, &Progress::Hidden).unwrap();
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
    f.write("trash", "#!/bin/sh\n/bin/mv \"$1\" \"$1.moved\"\n");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(apply_batch(&preview.passed_paths(), &tool).is_err());
    assert!(f.0.join("target.moved").is_dir());
    assert!(next.join(".env").exists());
    fs::remove_file(next.join(".env")).unwrap();
    crate::confirm_batch("yes", &[(&next, 0)], &tool).unwrap();
    assert!(f.0.join(".next.moved").is_dir());
}
