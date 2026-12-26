use std::{
    fs,
    os::unix::fs::symlink,
    path::PathBuf,
    process::{Command, Output},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("gobble test {} {name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let f = Self(dir);
        f.git(&["init", "-b", "main"]);
        f.write("Cargo.toml", "");
        f.write(".gitignore", "/target/\n");
        f.git(&["add", "."]);
        f.git(&["commit", "-m", "fixture"]);
        f
    }
    fn write(&self, p: &str, data: &str) {
        fs::write(self.0.join(p), data).unwrap()
    }
    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(&self.0)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.org",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_gobble"))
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
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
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
    symlink("notes", f.0.join("target")).unwrap();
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
    assert!(String::from_utf8_lossy(&output.stdout).contains("demo/target"));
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
