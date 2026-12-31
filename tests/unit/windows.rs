use super::*;
use crate::common::Fixture;
use std::{
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn ordinary_paths_lose_the_prefix_and_unusual_names_keep_it() {
    for (input, expected) in [
        (r"\\?\C:\", r"C:\"),
        (r"\\?\C:\code\app", r"C:\code\app"),
        (r"\\?\UNC\server\share\app", r"\\server\share\app"),
        (r"\\?\C:\code\app.", r"\\?\C:\code\app."),
        (r"\\?\C:\code\nul", r"\\?\C:\code\nul"),
        (r"\\?\C:\code\com1.txt", r"\\?\C:\code\com1.txt"),
        (r"\\?\C:\code\common", r"C:\code\common"),
        (r"\\?\Volume{0}\app", r"\\?\Volume{0}\app"),
        (r"C:\code", r"C:\code"),
    ] {
        assert_eq!(simplify(Path::new(input)).as_os_str(), expected);
    }
    for (input, expected) in [
        (r"C:\code", r"\\?\C:\code"),
        (r"\\server\share\app", r"\\?\UNC\server\share\app"),
        (r"\\?\C:\code", r"\\?\C:\code"),
    ] {
        assert_eq!(verbatim(Path::new(input)).as_os_str(), expected);
    }
}

#[test]
fn git_paths_match_the_spelling_on_disk() {
    let f = Fixture::new("git-path");
    fs::create_dir(f.0.join("Checkout")).unwrap();
    let printed = f.0.join("checkout").to_str().unwrap().replace('\\', "/");
    let expected = f.0.join("Checkout");
    assert_eq!(git_path(Path::new(&printed)).as_os_str(), expected);
    // A removed worktree can't be resolved.
    assert_eq!(
        git_path(Path::new("C:/gone/app")).as_os_str(),
        r"C:\gone\app"
    );
}

#[test]
fn quoted_paths_are_safe_in_powershell_and_cmd() {
    for (input, expected) in [
        (r"C:\code\target", Some(r"C:\code\target")),
        (r"my app\target", Some(r#""my app\target""#)),
        (r"it's\target", Some(r#""it's\target""#)),
        (r"$env\target", None),
        (r"%TEMP%\target", None),
        (r"my app\", None),
    ] {
        assert_eq!(shell_quote(input).as_deref(), expected, "{input}");
    }
}

#[test]
fn stalled_checks_fail_without_returning_partial_output() {
    let start = Instant::now();
    let mut command = Command::new("cmd");
    // The child of cmd inherits the pipes.
    command.args(["/c", "echo partial& ping -n 20 127.0.0.1"]);
    let error = run(&mut command, Duration::from_millis(500)).unwrap_err();
    assert!(error.to_string().contains("Timed out"));
    assert!(start.elapsed() < Duration::from_secs(10));
    let mut missing = Command::new("gobble-missing-command");
    assert!(run(&mut missing, Duration::from_secs(1)).is_err());
}

#[test]
fn drains_both_pipes_before_reading_exit_status() {
    let mut command = Command::new("cmd");
    command.args([
        "/v:on",
        "/c",
        "echo warning>&2& (for /l %i in (1,1,9000) do @echo 1234567890123456)& exit 7",
    ]);
    let out = run(&mut command, Duration::from_secs(60)).unwrap();
    assert!(out.stdout.len() > 100_000);
    assert_eq!(out.stderr, b"warning\r\n");
    assert_eq!(out.status.code(), Some(7));
}

#[test]
fn many_folders_are_measured_completely_at_the_same_time() {
    let f = Fixture::new("walk");
    let paths: Vec<_> = (0..6).map(|i| f.0.join(format!("set{i}"))).collect();
    for path in &paths {
        for i in 0..40 {
            let dir = path.join(format!("{i}/deep"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("a"), [1; 5000]).unwrap();
            fs::write(dir.join("b"), [1; 5000]).unwrap();
        }
    }
    let sizes = std::thread::scope(|scope| {
        let threads: Vec<_> = paths
            .iter()
            .map(|p| scope.spawn(|| walk::length(p).unwrap()))
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    let single = sizes[0];
    // The allocation is rounded up to clusters of the volume.
    assert!((80 * 5000..=80 * 65536).contains(&single));
    assert_eq!(sizes, [single; 6]);
    assert!(measure(&paths[0]).unwrap() >= 80 * 5000);
}

#[test]
fn links_are_not_followed_and_hard_links_count_once() {
    let f = Fixture::new("links");
    fs::create_dir_all(f.0.join("outside")).unwrap();
    f.write("outside/large", &"x".repeat(1024 * 1024));
    fs::create_dir(f.0.join("target")).unwrap();
    f.write("target/file", &"x".repeat(100_000));
    let target = f.0.join("target");
    let alone = walk::length(&target).unwrap();
    f.link("outside", "target/junction");
    fs::hard_link(target.join("file"), target.join("same")).unwrap();
    assert_eq!(walk::length(&target).unwrap(), alone);
    let entry = fs::read_dir(&target)
        .unwrap()
        .map(Result::unwrap)
        .find(|e| e.file_name() == "junction")
        .unwrap();
    assert!(!mounted_link(&entry).unwrap());
    assert!(measure(&f.0.join("missing/target")).is_err());
}

#[test]
fn files_beyond_the_old_path_limit_are_measured_and_checked() {
    let f = Fixture::new("long");
    let deep = f.0.join("target").join("long-folder-name\\".repeat(20));
    fs::create_dir_all(&deep).unwrap();
    let path = deep.join("data");
    fs::write(&path, vec![1; 100_000]).unwrap();
    assert!(path.as_os_str().len() > 300);
    let target = f.0.join("target");
    assert!(measure(&target).unwrap() >= 100_000);
    check_busy(&target, &open_files(&[&target]).unwrap()).unwrap();
    let _file = File::open(&path).unwrap();
    let error = check_busy(&target, &open_files(&[&target]).unwrap()).unwrap_err();
    assert!(error.to_string().starts_with("In use:"), "{error}");
}

#[test]
fn unknown_folders_are_never_reported_as_unused() {
    let files = open_files(&[]).unwrap();
    let error = check_busy(Path::new(r"C:\code\target"), &files).unwrap_err();
    assert!(error.to_string().contains("Cannot check open files"));
}

#[test]
fn recycle_bin_refuses_folders_without_room() {
    let bin = |capacity, used, deletes_immediately| recycle::Bin {
        capacity,
        used,
        deletes_immediately,
    };
    assert!(bin(100, 60, false).check_room(40).is_ok());
    for (bin, bytes) in [
        (bin(100, 60, false), 41),
        (bin(100, 0, true), 1),
        (bin(0, 0, false), 1),
        (bin(100, 1, false), u64::MAX),
    ] {
        assert!(bin.check_room(bytes).is_err());
    }
}

// This puts a small folder into the real Recycle Bin, so it only runs on request.
#[test]
#[ignore = "uses the Recycle Bin of the current user"]
fn recycle_bin_takes_a_folder_and_leaves_one_in_use() {
    let f = Fixture::new("recycle");
    let path = f.0.join("target");
    fs::create_dir_all(path.join("deep")).unwrap();
    f.write("target/deep/a", "data");
    f.write("target/deep/b", "data");
    let file = File::open(path.join("deep/b")).unwrap();
    assert!(Trash::system().send(&path).is_err());
    assert!(path.join("deep/a").exists() && path.join("deep/b").exists());
    drop(file);
    Trash::system().send(&path).unwrap();
    assert!(!path.exists());
}

// Windows has no Recycle Bin for network paths and would delete the folder.
// The administrative share of this computer needs an elevated prompt.
#[test]
#[ignore = "needs access to the administrative share"]
fn a_permanent_deletion_is_stopped() {
    let f = Fixture::new("network");
    fs::create_dir(f.0.join("target")).unwrap();
    f.write("target/data", "keep");
    let text = f.0.to_str().unwrap().replacen(':', "$", 1);
    let path = PathBuf::from(format!(r"\\localhost\{text}\target"));
    assert!(path.is_dir());
    assert!(Trash::system().send(&path).is_err());
    let error = recycle::recycle_item(&wide(&path)).unwrap_err();
    assert!(error.to_string().contains("Nothing was deleted"), "{error}");
    assert!(f.0.join("target/data").exists());
}
