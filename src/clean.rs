use crate::Progress;
use crate::audit::{OUTPUTS, Report, git};
use crate::platform::{self, OpenFiles, ReadCommand, TRASH, Trash};
use crate::unity;
use anyhow::{Context, Result, bail, ensure};
use console::style;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn check_contents(dir: &Path, dev: u64) -> Result<()> {
    check_tree(dir, dev, stage_group(dir).is_some())
}

fn check_tree(dir: &Path, dev: u64, stage: bool) -> Result<()> {
    for entry in fs::read_dir(dir)
        .map_err(|error| anyhow::anyhow!("Cannot inspect {}: {error}", dir.display()))?
    {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_lowercase();
        ensure!(
            !matches!(
                name.as_str(),
                ".git" | ".hg" | ".svn" | ".ssh" | ".npmrc" | ".aws"
            ) && !name.starts_with(".env")
                && ![".pem", ".p12", ".p8", ".key", ".tfstate", ".sqlite", ".db"]
                    .iter()
                    .any(|s| name.ends_with(s))
                || unity::is_cache_database(&entry.path()),
            "Protected entry: {}",
            entry.path().display()
        );
        let kind = entry.file_type()?;
        if stage {
            ensure!(
                kind.is_file() || kind.is_dir(),
                "Unexpected staging entry: {}",
                entry.path().display()
            );
        } else {
            ensure!(
                stage_group(&entry.path()).is_none(),
                "Protected rollback: {}",
                entry.path().display()
            );
        }
        ensure!(
            !platform::mounted_link(&entry)?,
            "Another filesystem is mounted inside the directory"
        );
        if kind.is_dir() {
            ensure!(
                platform::device(&entry.path())? == dev,
                "Another filesystem is mounted inside the directory"
            );
            check_tree(&entry.path(), dev, stage)?;
        }
    }
    Ok(())
}

pub fn validate(input: &Path) -> Result<PathBuf> {
    let name = input.file_name().context("Expected a build directory")?;
    ensure!(!input.is_symlink(), "Refusing a directory symlink");
    let absolute = platform::canonicalize(input)?;
    ensure!(
        absolute.is_dir() && absolute.file_name() == Some(name),
        "Expected a real build directory"
    );
    let project = check_project(&absolute)?;
    validate_filesystem(&absolute, platform::device(project)?)?;
    if let Some(group) = stage_group(&absolute) {
        check_rollback(&absolute, group)?;
    }
    Ok(absolute)
}

// Only explicit paths qualify. Never add staging folders to batch discovery.
fn stage_group(path: &Path) -> Option<&str> {
    if path.parent()?.file_name()? != ".build" {
        return None;
    }
    let (group, id) = path.file_name()?.to_str()?.split_once('-')?;
    (matches!(group, "mac" | "install")
        && id.len() == 6
        && id.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then_some(group)
}

fn verified_app(stage: &Path) -> Result<Vec<u8>> {
    ensure!(!cfg!(windows), "App verification requires macOS");
    let app = stage.join("Previous.app");
    let mut entries = fs::read_dir(stage)?;
    ensure!(
        entries
            .next()
            .transpose()?
            .is_some_and(|e| e.file_name() == "Previous.app")
            && entries.next().is_none()
            && app.symlink_metadata()?.is_dir(),
        "Expected only Previous.app"
    );
    let verify = Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&app)
        .read_output()?;
    ensure!(verify.status.success(), "Cannot verify {}", app.display());
    let id = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleIdentifier", "raw"])
        .arg(app.join("Contents/Info.plist"))
        .read_output()?;
    ensure!(
        id.status.success() && !id.stdout.trim_ascii().is_empty(),
        "Missing bundle identifier"
    );
    Ok(id.stdout)
}

fn check_rollback(path: &Path, group: &str) -> Result<()> {
    let modified = path.metadata()?.modified()?;
    let device = platform::device(path)?;
    let id = verified_app(path)?;
    for entry in fs::read_dir(path.parent().context("Missing staging parent")?)? {
        let entry = entry?;
        if stage_group(&entry.path()) == Some(group)
            && entry.file_type()?.is_dir()
            && entry.metadata()?.modified()? > modified
            && validate_filesystem(&entry.path(), device).is_ok()
            && verified_app(&entry.path()).is_ok_and(|other| other == id)
        {
            return Ok(());
        }
    }
    bail!("Keeping rollback: no newer verified {group} backup of the same app")
}

// The scan can rule out unsuitable projects without traversing their contents.
// A preview or apply must still run the complete validation above.
pub fn check_project(absolute: &Path) -> Result<&Path> {
    let (project, suffix, marker) = if stage_group(absolute).is_some() {
        let root = absolute
            .parent()
            .and_then(Path::parent)
            .context("Invalid staging path")?;
        (root, absolute.strip_prefix(root)?, "Package.swift")
    } else if unity::is_folder(absolute) {
        let root = absolute.parent().context("Invalid project path")?;
        (root, absolute.strip_prefix(root)?, unity::MARKER)
    } else {
        let &(suffix, marker) = OUTPUTS
            .iter()
            .find(|(s, _)| absolute.ends_with(s))
            .context("Unsupported output directory")?;
        let suffix = Path::new(suffix);
        let root = absolute
            .ancestors()
            .nth(suffix.components().count())
            .context("Invalid project path")?;
        (root, suffix, marker)
    };
    if marker == unity::MARKER {
        // Unity projects often live in a subfolder of the checkout.
        ensure!(
            project.ancestors().any(|dir| dir.join(".git").exists()),
            "Expected a Git checkout"
        );
    } else {
        ensure!(
            project.join(".git").try_exists()?,
            "Expected a Git checkout root"
        );
    }
    if marker == "*.tf" {
        ensure!(
            fs::read_dir(project)?
                .filter_map(Result::ok)
                .any(|e| e.path().is_file() && e.path().extension().is_some_and(|s| s == "tf")),
            "Missing Terraform project"
        );
    } else {
        ensure!(project.join(marker).is_file(), "Missing {marker}");
    }
    ensure!(
        marker != unity::MARKER || unity::can_rebuild(absolute),
        "Unity cannot restore old logs"
    );
    let mut files = git(project);
    if cfg!(windows) {
        // The name on disk can differ in case from the tracked one.
        files.arg("--icase-pathspecs");
    }
    let files = files
        .args(["ls-files", "-z", "--"])
        .arg(suffix)
        .read_output()?;
    ensure!(
        files.status.success() && files.stdout.is_empty(),
        "Cannot establish that the directory is untracked"
    );
    let ignored = git(project)
        .args(["check-ignore", "-q", "--"])
        .arg(suffix)
        .read_output()?;
    ensure!(
        ignored.status.success(),
        "Git does not ignore this directory"
    );
    Ok(project)
}

fn validate_filesystem(output: &Path, project_device: u64) -> Result<()> {
    ensure!(
        platform::device(output)? == project_device,
        "Refusing a mounted directory"
    );
    check_contents(output, project_device)
}

pub fn check_busy(path: &Path, files: &OpenFiles) -> Result<()> {
    for lock in unity::locks(path) {
        ensure!(
            !platform::lock_held(&lock, files)?,
            "In use: Unity has this project open ({})",
            lock.display()
        );
    }
    platform::check_busy(path, files)
}

/// Preview the selected build directory or send it to the Trash or Recycle Bin.
///
/// Both modes validate the project, inspect the contents and look for
/// open files belonging to the current user. Apply mode repeats path
/// validation before invoking the system Trash utility. These checks do
/// not lock the directory against concurrent changes.
///
/// Returns an error if a safety check fails or Trash does not move the path.
pub fn run(input: &Path, apply: bool, progress: &Progress) -> Result<Report> {
    run_with_trash(input, apply, &Trash::system(), progress)
}

// Only revisit the exact absolute paths displayed in the confirmed preview.
pub fn apply_batch(paths: &[(&Path, u64)], trash: &Trash) -> Result<()> {
    let mut moved = 0;
    let mut bytes = 0;
    for &(path, size) in paths {
        let name = platform::printable(&path.to_string_lossy());
        println!("{}      {name}", style("Rechecking").blue().bright());
        match move_checked(path, path, trash, &Progress::Hidden) {
            Ok(()) => {
                moved += 1;
                bytes += size;
                println!("{}  {name}", style(format!("Moved to {TRASH}")).green());
            }
            Err(error) => eprintln!(
                "{}         {name} · {}",
                style("Skipped").for_stderr().yellow(),
                platform::printable(&error.to_string())
            ),
        }
    }
    let summary = style(format!(
        "Moved {moved} of {} to {TRASH} · {} measured before cleanup.",
        paths.len(),
        indicatif::HumanBytes(bytes)
    ))
    .bold();
    println!(
        "{}",
        if moved == paths.len() {
            summary.green()
        } else {
            summary.red()
        }
    );
    if moved > 0 {
        println!("Files in {TRASH} still use disk space until permanently deleted.");
    }
    ensure!(moved == paths.len(), "Some directories could not be moved");
    Ok(())
}

fn run_with_trash(input: &Path, apply: bool, trash: &Trash, progress: &Progress) -> Result<Report> {
    progress.show("Validating build directory", input);
    let path = validate(input)?;
    let mut report = Report::default();
    report.measure(&path, progress)?;
    if apply {
        move_checked(input, &path, trash, progress)?;
        report.action = Some(format!(
            "Moved to {TRASH}. Space is reclaimed when the item is deleted from {TRASH}."
        ));
    } else {
        progress.show("Checking open files", &path);
        check_busy(&path, &platform::open_files(&[&path])?)?;
        report.action = Some(format!(
            "Preview only. Add --apply to move this directory to {TRASH}."
        ));
    }
    Ok(report)
}

fn move_checked(input: &Path, path: &Path, trash: &Trash, progress: &Progress) -> Result<()> {
    trash.require()?;
    progress.show("Checking open files", path);
    check_busy(path, &platform::open_files(&[path])?)?;
    progress.show("Rechecking build directory", path);
    ensure!(validate(input)? == path, "Path changed since preview");
    progress.show(&format!("Moving to {TRASH}"), path);
    trash.send(path)?;
    ensure!(
        !path.try_exists()?,
        "The folder is still there after moving it to {TRASH}"
    );
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/clean.rs"]
mod tests;
