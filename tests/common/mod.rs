use std::{fs, path::PathBuf, process::Command};
pub struct Fixture(pub PathBuf);
impl Fixture {
    pub fn new(name: &str) -> Self {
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
    pub fn write(&self, p: &str, data: &str) {
        fs::write(self.0.join(p), data).unwrap()
    }
    pub fn git(&self, args: &[&str]) {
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
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
