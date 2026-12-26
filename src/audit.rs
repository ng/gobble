use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Pairs of checkout-relative build paths and the project markers required for cleanup.
pub const OUTPUTS: &[(&str, &str)] = &[
    ("target", "Cargo.toml"),
    (".next", "package.json"),
    ("node_modules", "package.json"),
    (".build", "Package.swift"),
    (".terraform/providers", "*.tf"),
];

#[derive(Serialize)]
struct Tree {
    path: PathBuf,
    branch: Option<String>,
    head: String,
    locked: bool,
    prunable: bool,
    dirty: Option<bool>,
    contained_in: Option<String>,
}
#[derive(Serialize)]
struct Size {
    path: PathBuf,
    bytes: u64,
}

#[derive(Default, Serialize)]
/// The JSON report shared by terminal output and automation.
///
/// Directory sizes are allocated bytes measured by `du`. Hard links and
/// filesystem clones can share storage across entries. Check `warnings`
/// before treating an empty result as evidence that nothing was found.
pub struct Report {
    trees: Vec<Tree>,
    directories: Vec<Size>,
    warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}
impl Report {
    pub fn print(&self) {
        println!("🦛 Gobble");
        for t in &self.trees {
            let state = if t.prunable {
                "stale registration"
            } else if t.locked {
                "locked"
            } else {
                match t.dirty {
                    Some(true) => "changed",
                    Some(false) => "clean",
                    None => "unknown",
                }
            };
            let label = t.branch.as_deref().unwrap_or("detached");
            println!(
                "{state:>18}  {label}  {}  {}",
                t.path.display(),
                t.contained_in
                    .as_deref()
                    .map(|r| format!("in {r}"))
                    .unwrap_or_default()
            );
        }
        for d in &self.directories {
            println!(
                "{:>10.1} MiB  {}",
                d.bytes as f64 / 1048576.,
                d.path.display()
            );
        }
        if let Some(msg) = &self.action {
            println!("{msg}");
        } else {
            println!(
                "{} linked worktrees · {} measured directories · {:.2} GiB on disk",
                self.trees.len(),
                self.directories.len(),
                self.directories.iter().map(|d| d.bytes).sum::<u64>() as f64 / 1073741824.
            );
        }
        for w in &self.warnings {
            eprintln!("Warning: {w}");
        }
    }
    pub fn measure(&mut self, path: &Path) -> Result<()> {
        let out = Command::new("du").args(["-skx"]).arg(path).output()?;
        ensure!(out.status.success(), "Could not measure {}", path.display());
        let kb: u64 = std::str::from_utf8(&out.stdout)?
            .split_whitespace()
            .next()
            .context("Missing size")?
            .parse()?;
        self.directories.push(Size {
            path: path.into(),
            bytes: kb * 1024,
        });
        Ok(())
    }
    fn add(&mut self, path: &Path) {
        if path.is_dir()
            && path.canonicalize().as_deref().ok() == Some(path)
            && let Err(e) = self.measure(path)
        {
            self.warnings.push(e.to_string());
        }
    }
    fn finish(mut self) -> Self {
        self.directories.sort_by_key(|s| std::cmp::Reverse(s.bytes));
        self.trees.sort_by(|a, b| a.path.cmp(&b.path));
        self
    }
}

pub fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.args(["--no-optional-locks", "-C"]).arg(root);
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        cmd.env_remove(var);
    }
    cmd.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
    ]);
    cmd
}
fn read_git(root: &Path, args: &[&str]) -> Result<String> {
    let out = git(root).args(args).output()?;
    ensure!(
        out.status.success(),
        "Git failed in {}: {}",
        root.display(),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?)
}
fn discover(dir: &Path, depth: usize, roots: &mut BTreeSet<PathBuf>) -> Result<()> {
    if dir.join(".git").try_exists()? {
        roots.insert(dir.to_owned());
        return Ok(());
    }
    if depth == 0 {
        return Ok(());
    }
    for ent in fs::read_dir(dir)? {
        let ent = ent?;
        let name = ent.file_name();
        let n = name.to_string_lossy();
        if ent.file_type()?.is_dir()
            && !n.starts_with('.')
            && !matches!(&*n, "node_modules" | "target" | "vendor" | "build" | "dist")
        {
            discover(&ent.path(), depth - 1, roots)?;
        }
    }
    Ok(())
}

fn parse(record: &str) -> Result<Tree> {
    let fields: Vec<_> = record.split('\0').collect();
    let get = |key: &str| fields.iter().find_map(|l| l.strip_prefix(key));
    Ok(Tree {
        path: get("worktree ")
            .context("Missing Git worktree path")?
            .into(),
        head: get("HEAD ").unwrap_or_default().into(),
        branch: get("branch refs/heads/").map(String::from),
        locked: get("locked").is_some(),
        prunable: get("prunable").is_some(),
        dirty: None,
        contained_in: None,
    })
}
fn inspect(t: &mut Tree, repo: &Path) -> Result<()> {
    if t.prunable {
        return Ok(());
    }
    t.dirty = Some(
        !read_git(
            &t.path,
            &["status", "--porcelain", "--untracked-files=normal"],
        )?
        .is_empty(),
    );
    let refs = read_git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "--contains",
            &t.head,
            "refs/remotes/origin",
            "refs/heads",
        ],
    )?;
    for base in [
        "origin/main",
        "origin/master",
        "origin/develop",
        "origin/dev",
        "main",
        "master",
        "develop",
        "dev",
    ] {
        let prefix = if base.starts_with("origin/") {
            "refs/remotes/"
        } else {
            "refs/heads/"
        };
        if refs.lines().any(|r| r == format!("{prefix}{base}")) && t.branch.as_deref() != Some(base)
        {
            t.contained_in = Some(base.into());
            break;
        }
    }
    Ok(())
}

/// Discover repositories at or below `root` and follow Git's worktree registrations.
///
/// `trees` enables local status and commit containment checks for linked
/// worktrees. `caches` measures [OUTPUTS] for all checkouts, including the
/// primary one. Paths outside the search root can appear in either report.
/// No network fetch is requested, so remote-tracking refs may be stale.
pub fn scan(root: &Path, trees: bool, caches: bool) -> Result<Report> {
    let root = root.canonicalize()?;
    let mut report = Report::default();
    let mut roots = BTreeSet::new();
    discover(&root, 3, &mut roots)?;
    let mut seen = BTreeSet::new();
    for repo in roots {
        if seen.contains(&repo) {
            continue;
        }
        let list = match read_git(&repo, &["worktree", "list", "--porcelain", "-z"]) {
            Ok(v) => v,
            Err(e) => {
                report.warnings.push(e.to_string());
                continue;
            }
        };
        for (i, record) in list.split("\0\0").filter(|s| !s.is_empty()).enumerate() {
            let mut t = parse(record)?;
            if !seen.insert(t.path.clone()) {
                continue;
            }
            if caches && !t.prunable {
                for (name, _) in OUTPUTS {
                    report.add(&t.path.join(name));
                }
            }
            if trees && i != 0 {
                if let Err(e) = inspect(&mut t, &repo) {
                    report.warnings.push(e.to_string())
                }
                report.trees.push(t);
            }
        }
    }
    Ok(report.finish())
}
/// Measure Claude scratchpads owned by the current user's temporary namespace.
///
/// An absent namespace is a successful, empty result.
pub fn scratch() -> Result<Report> {
    let id = Command::new("id").arg("-u").output()?;
    let uid: u32 = std::str::from_utf8(&id.stdout)?.trim().parse()?;
    let mut report = Report::default();
    let root = PathBuf::from(format!("/tmp/claude-{uid}"));
    if !root.try_exists()? {
        return Ok(report);
    }
    ensure!(!root.is_symlink(), "Unexpected scratchpad symlink");
    for project in fs::read_dir(root.canonicalize()?)? {
        let project = project?;
        if !project.file_type()?.is_dir() {
            continue;
        }
        for session in fs::read_dir(project.path())? {
            report.add(&session?.path().join("scratchpad"));
        }
    }
    Ok(report.finish())
}

#[test]
fn parses_locked_detached() {
    let t = parse("worktree /tmp/a b\0HEAD 123\0detached\0locked in use").unwrap();
    assert!(t.locked && t.branch.is_none());
    assert_eq!(t.path, Path::new("/tmp/a b"));
}
