use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
pub struct Fixture(pub PathBuf);
impl Fixture {
    pub fn new(name: &str) -> Self {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        // Gobble reports Windows paths without the prefix that canonicalize adds.
        let temp = temp.to_str().unwrap();
        let dir = Path::new(temp.strip_prefix(r"\\?\").unwrap_or(temp))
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
    /// Link to a directory. Windows junctions need no special rights.
    #[allow(dead_code)]
    pub fn link(&self, target: &str, link: &str) {
        let (target, link) = (self.0.join(target), self.0.join(link));
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let plain = |p: PathBuf| p.to_str().unwrap().replace('/', "\\");
            let args = format!(r#"/c mklink /J "{}" "{}""#, plain(link), plain(target));
            let out = Command::new("cmd").raw_arg(args).output().unwrap();
            assert!(out.status.success(), "{out:?}");
        }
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
