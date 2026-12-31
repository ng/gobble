mod disk;
mod terminal;

use crate::{
    Progress, clean,
    platform::{self, ReadCommand},
    unity,
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::io::{self, IsTerminal};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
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
impl Tree {
    fn state(&self) -> &'static str {
        if self.prunable {
            "stale registration"
        } else if self.locked {
            "locked"
        } else {
            match self.dirty {
                Some(true) => "changed",
                Some(false) => "clean",
                None => "unknown",
            }
        }
    }
}
#[derive(Serialize)]
struct Size {
    path: PathBuf,
    bytes: u64,
    /// Newest change of the directory or an entry directly in it, in Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_used_unix: Option<u64>,
    /// What a cleanup of this directory costs later.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'static str>,
}
impl Size {
    fn age(&self) -> Option<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        Some(age(now.as_secs().saturating_sub(self.last_used_unix?)))
    }
}

fn age(seconds: u64) -> String {
    match seconds / 86400 {
        0 => "today".into(),
        1 => "1 day ago".into(),
        days => format!("{days} days ago"),
    }
}

// Writing a file doesn't change the time of its directory, so look at the entries too.
// Read each entry itself, because Windows directory listings can hold outdated times.
fn last_used(path: &Path) -> Option<u64> {
    let entries = fs::read_dir(path).ok()?.flatten().map(|e| e.path());
    std::iter::once(path.to_owned())
        .chain(entries)
        .filter_map(|p| p.symlink_metadata().ok()?.modified().ok())
        .max()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

#[derive(Default, Serialize)]
/// The JSON report shared by terminal output and automation.
///
/// Directory sizes are allocated bytes. Hard links and
/// filesystem clones can share storage across entries. Check `warnings`
/// before treating an empty result as evidence that nothing was found.
pub struct Report {
    #[serde(skip_serializing_if = "Option::is_none")]
    disk: Option<disk::Disk>,
    trees: Vec<Tree>,
    directories: Vec<Size>,
    warnings: Vec<String>,
    #[serde(skip)]
    skips: std::collections::BTreeMap<&'static str, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}
impl Report {
    fn candidates<'a>(
        &'a self,
        progress: &'a Progress,
    ) -> impl Iterator<Item = (&'a Size, Result<()>)> {
        let checks = progress.parallel(
            &self.directories,
            "Checking Git rules",
            |d| &d.path,
            |path| clean::check_project(path).map(|_| ()),
        );
        self.directories.iter().zip(checks)
    }

    pub fn passed_paths(&self) -> Vec<(&Path, u64)> {
        self.directories
            .iter()
            .map(|d| (d.path.as_path(), d.bytes))
            .collect()
    }

    pub fn preview_all(mut self, progress: &Progress) -> Result<Self> {
        let total = self.directories.len();
        let mut passed = Vec::new();
        let checks = progress.parallel(
            &self.directories,
            "Validating build directory",
            |d| &d.path,
            |path| {
                ensure!(clean::validate(path)? == path, "Path changed during scan");
                Ok(())
            },
        );
        // A read-only batch shares one snapshot. Applying always checks again.
        let files = if checks.iter().any(Result::is_ok) {
            progress.show("Checking open files", Path::new(""));
            let passed = self.directories.iter().zip(&checks);
            let passed = passed.filter(|(_, check)| check.is_ok());
            Some(platform::open_files(
                &passed.map(|(d, _)| d.path.as_path()).collect::<Vec<_>>(),
            )?)
        } else {
            None
        };
        for (d, check) in self.directories.into_iter().zip(checks) {
            let result = check.and_then(|_| {
                let files = files.as_ref().context("Cannot check open files")?;
                clean::check_busy(&d.path, files)
            });
            match result {
                Ok(()) => passed.push(d),
                Err(error) => {
                    let category = skip_reason(&error.to_string());
                    *self.skips.entry(category).or_default() += 1;
                    self.warnings
                        .push(format!("Skipped {} · {error}", d.path.display()));
                }
            }
        }
        self.action = Some(if total == 0 && self.warnings.is_empty() {
            "No build folders found.".into()
        } else if total == 0 {
            "No build folders were measured. Check the warnings.".into()
        } else if passed.is_empty() {
            "No build folders passed cleanup checks.".into()
        } else {
            let bytes = passed.iter().map(|d| d.bytes).sum::<u64>();
            format!(
                "Preview only. {} of {total} passed checks ({}). Nothing moved. Space freed: 0 B.",
                passed.len(),
                indicatif::HumanBytes(bytes)
            )
        });
        self.directories = passed;
        Ok(self)
    }

    pub fn preview_path(
        &self,
        number: std::num::NonZeroUsize,
        progress: &Progress,
    ) -> Result<PathBuf> {
        self.candidates(progress)
            .filter(|(_, check)| check.is_ok())
            .nth(number.get() - 1)
            .map(|(d, _)| d.path.clone())
            .with_context(|| {
                format!("No candidate #{number}. Run gobble again to see the current list.")
            })
    }

    pub fn print(&self, action: &crate::Action, root: &Path, progress: Progress) {
        if io::stdout().is_terminal() {
            return self.print_terminal(action, root, progress);
        }
        println!("🦛 Gobble");
        if let Some(disk) = &self.disk {
            println!(
                "Disk  {} available of {}",
                indicatif::HumanBytes(disk.available_bytes),
                indicatif::HumanBytes(disk.total_bytes)
            );
        }
        for t in &self.trees {
            let state = t.state();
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
                "{:>10.1} MiB  {}{}",
                d.bytes as f64 / 1048576.,
                d.path.display(),
                d.age()
                    .map(|age| format!("  last used {age}"))
                    .unwrap_or_default()
            );
        }
        for (name, note) in self.notes() {
            println!("{name}: {note}.");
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
    }
    /// Each cleanup note once, with the folder name it applies to.
    fn notes(&self) -> BTreeSet<(String, &'static str)> {
        let named = |d: &Size| {
            let name = d.path.file_name()?.to_string_lossy().into_owned();
            Some((name, d.note?))
        };
        self.directories.iter().filter_map(named).collect()
    }
    pub fn print_warnings(&self, compact: bool) {
        // Batch skips are appended after discovery and measurement warnings.
        let skipped: usize = if compact {
            self.skips.values().sum()
        } else {
            0
        };
        if skipped > 0 {
            let reasons = self
                .skips
                .iter()
                .map(|(reason, count)| format!("{count} {reason}"))
                .collect::<Vec<_>>()
                .join(" · ");
            eprintln!(
                "{}  {reasons}  (use -v for paths)",
                console::style("Skipped").for_stderr().yellow()
            );
        }
        for w in &self.warnings[..self.warnings.len() - skipped] {
            if io::stderr().is_terminal() {
                eprintln!("Warning: {}", platform::printable(w));
            } else {
                eprintln!("Warning: {w}");
            }
        }
    }
    pub fn measure(&mut self, path: &Path, progress: &Progress) -> Result<()> {
        progress.show("Measuring", path);
        self.directories.push(Self::size(path)?);
        Ok(())
    }
    fn size(path: &Path) -> Result<Size> {
        Ok(Size {
            path: path.into(),
            bytes: platform::measure(path)?,
            last_used_unix: last_used(path),
            note: unity::note(path),
        })
    }

    fn measure_all(&mut self, paths: &[PathBuf], progress: &Progress) {
        for result in progress.parallel(paths, "Measuring", PathBuf::as_path, Self::size) {
            match result {
                Ok(size) => self.directories.push(size),
                Err(error) => self.warnings.push(error.to_string()),
            }
        }
    }
    fn finish(mut self) -> Self {
        self.directories.sort_by_key(|s| std::cmp::Reverse(s.bytes));
        self.trees.sort_by(|a, b| a.path.cmp(&b.path));
        self
    }
}

fn skip_reason(reason: &str) -> &'static str {
    if reason.starts_with("Protected entry:") {
        "protected"
    } else if reason.contains("Permission denied")
        || reason.contains("Operation not permitted")
        // Windows translates its message, but not the number.
        || cfg!(windows) && reason.contains("(os error 5)")
    {
        "permission denied"
    } else if reason.contains("Timed out") {
        "timed out"
    } else if reason.starts_with("In use:") {
        "in use"
    } else {
        "other checks failed"
    }
}

#[test]
fn skipped_reasons_keep_paths_out_of_the_summary() {
    assert_eq!(skip_reason("Protected entry: /repo/.env"), "protected");
    assert_eq!(skip_reason("In use: /repo/output"), "in use");
    assert_eq!(
        skip_reason("Permission denied (os error 13)"),
        "permission denied"
    );
    assert_eq!(skip_reason("Timed out after 60s"), "timed out");
    assert_eq!(skip_reason("Missing Cargo.toml"), "other checks failed");
}

fn collect_output(paths: &mut Vec<PathBuf>, path: PathBuf, warnings: &mut Vec<String>) {
    match platform::canonicalize(&path) {
        Ok(real) if real == path && real.is_dir() => paths.push(path),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            warnings.push(format!("Could not inspect {}: {error}", path.display()))
        }
        _ => {}
    }
}

pub fn inspect_output(input: &Path, progress: &Progress) -> Result<Report> {
    ensure!(!input.is_symlink(), "Refusing a directory symlink");
    let path = platform::canonicalize(input)?;
    ensure!(path.is_dir(), "Expected a directory");
    let mut report = Report::default();
    report.measure(&path, progress)?;
    report.action = Some(match clean::check_project(&path) {
        Ok(_) => "Project checks passed. Run gobble clean on this path for a full preview.".into(),
        Err(error) => format!("Cleanup unavailable for {} · {error}", path.display()),
    });
    Ok(report)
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
    let out = git(root).args(args).read_output()?;
    ensure!(
        out.status.success(),
        "Git failed in {}: {}",
        root.display(),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?)
}
fn discover(
    dir: &Path,
    depth: usize,
    roots: &mut BTreeSet<PathBuf>,
    warnings: &mut Vec<String>,
) -> Result<()> {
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
            let path = ent.path();
            if let Err(error) = discover(&path, depth - 1, roots, warnings) {
                warnings.push(format!("Could not scan {}: {error}", path.display()));
            }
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
fn inspect(t: &mut Tree, repo: &Path, progress: &Progress) -> Result<()> {
    if t.prunable {
        return Ok(());
    }
    progress.show("Checking Git status", &t.path);
    t.dirty = Some(
        !read_git(
            &t.path,
            &["status", "--porcelain", "--untracked-files=normal"],
        )?
        .is_empty(),
    );
    progress.show("Checking containing branches", &t.path);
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
/// worktrees. `caches` measures [OUTPUTS] and generated Unity folders for all
/// checkouts, including the primary one. Paths outside the search root can appear in either report.
/// No network fetch is requested, so remote-tracking refs may be stale.
pub fn scan(root: &Path, trees: bool, caches: bool, progress: &Progress) -> Result<Report> {
    progress.show("Finding repositories", root);
    let root = platform::canonicalize(root)?;
    let mut report = Report {
        disk: disk::Disk::at(&root),
        ..Report::default()
    };
    let mut paths = Vec::new();
    let mut roots = BTreeSet::new();
    discover(&root, 3, &mut roots, &mut report.warnings)
        .with_context(|| format!("Could not scan {}", root.display()))?;
    let mut seen = BTreeSet::new();
    let total = roots.len();
    for (index, repo) in roots.into_iter().enumerate() {
        if seen.contains(&repo) {
            continue;
        }
        progress.counted(index + 1, total, "Listing worktrees", &repo);
        let list = match read_git(&repo, &["worktree", "list", "--porcelain", "-z"]) {
            Ok(v) => v,
            Err(e) => {
                report.warnings.push(e.to_string());
                continue;
            }
        };
        for (i, record) in list.split("\0\0").filter(|s| !s.is_empty()).enumerate() {
            let mut t = parse(record)?;
            t.path = platform::git_path(&t.path);
            if !seen.insert(t.path.clone()) {
                continue;
            }
            if caches && !t.prunable {
                for (name, _) in OUTPUTS {
                    collect_output(&mut paths, t.path.join(name), &mut report.warnings);
                }
                let mut projects = Vec::new();
                unity::projects(&t.path, 3, &mut projects, &mut report.warnings);
                for project in projects {
                    for name in unity::FOLDERS {
                        collect_output(&mut paths, project.join(name), &mut report.warnings);
                    }
                }
            }
            if trees && i != 0 {
                if let Err(e) = inspect(&mut t, &repo, progress) {
                    report.warnings.push(e.to_string())
                }
                report.trees.push(t);
            }
        }
    }
    report.measure_all(&paths, progress);
    Ok(report.finish())
}
/// Measure Claude scratchpads owned by the current user's temporary namespace.
///
/// An absent namespace is a successful, empty result.
pub fn scratch(progress: &Progress) -> Result<Report> {
    let mut report = Report::default();
    let mut paths = Vec::new();
    let root = platform::scratch_root()?;
    progress.show("Finding scratchpads", &root);
    if !root.try_exists()? {
        return Ok(report);
    }
    ensure!(!root.is_symlink(), "Unexpected scratchpad symlink");
    for project in fs::read_dir(platform::canonicalize(&root)?)? {
        let project = project?;
        if !project.file_type()?.is_dir() {
            continue;
        }
        for session in fs::read_dir(project.path())? {
            collect_output(
                &mut paths,
                session?.path().join("scratchpad"),
                &mut report.warnings,
            );
        }
    }
    report.measure_all(&paths, progress);
    Ok(report.finish())
}

#[test]
fn parses_locked_detached() {
    let t = parse("worktree /tmp/a b\0HEAD 123\0detached\0locked in use").unwrap();
    assert!(t.locked && t.branch.is_none());
    assert_eq!(t.path, Path::new("/tmp/a b"));
}

#[test]
fn age_is_given_in_whole_days() {
    for (seconds, expected) in [
        (0, "today"),
        (86399, "today"),
        (86400, "1 day ago"),
        (30 * 86400, "30 days ago"),
    ] {
        assert_eq!(age(seconds), expected);
    }
}

#[test]
fn last_use_includes_files_written_after_the_directory_changed() {
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!("gobble-last-used-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = fs::File::create(dir.join("cache")).unwrap();
    let later = SystemTime::now() + Duration::from_secs(5 * 86400);
    file.set_modified(later).unwrap();
    drop(file);
    let expected = later.duration_since(UNIX_EPOCH).unwrap().as_secs();
    assert_eq!(last_used(&dir), Some(expected));
    fs::remove_dir_all(&dir).unwrap();
    assert!(last_used(&dir).is_none());
}
