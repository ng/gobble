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
        assert!(run_with_trash(&path, true, &tool).is_err());
        assert!(path.join("sample").exists());
    }
    f.write("trash", "#!/bin/sh\n/bin/mv \"$1\" \"$1.moved\"\n");
    let report = run_with_trash(&path, true, &tool).unwrap();
    assert!(report.action.unwrap().starts_with("Moved to Trash"));
    assert!(!path.exists());
    assert_eq!(
        fs::read_to_string(f.0.join("target.moved/sample")).unwrap(),
        "payload"
    );
}
