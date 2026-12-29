use crate::Progress;
use crate::audit::{OUTPUTS, Report, git};
use crate::command::ReadCommand;
use anyhow::{Context, Result, bail, ensure};
use console::style;
use std::{
    fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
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
                    .any(|s| name.ends_with(s)),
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
        if kind.is_dir() {
            ensure!(
                entry.metadata()?.dev() == dev,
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
    let absolute = input.canonicalize()?;
    ensure!(
        absolute.is_dir() && absolute.file_name() == Some(name),
        "Expected a real build directory"
    );
    let project = check_project(&absolute)?;
    validate_filesystem(&absolute, project.metadata()?.dev())?;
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
    let metadata = path.metadata()?;
    let modified = metadata.modified()?;
    let id = verified_app(path)?;
    for entry in fs::read_dir(path.parent().context("Missing staging parent")?)? {
        let entry = entry?;
        if stage_group(&entry.path()) == Some(group)
            && entry.file_type()?.is_dir()
            && entry.metadata()?.modified()? > modified
            && validate_filesystem(&entry.path(), metadata.dev()).is_ok()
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
    ensure!(
        project.join(".git").try_exists()?,
        "Expected a Git checkout root"
    );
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
    let files = git(project)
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
        output.metadata()?.dev() == project_device,
        "Refusing a mounted directory"
    );
    check_contents(output, project_device)
}

pub fn open_files() -> Result<Vec<u8>> {
    let uid = Command::new("id").arg("-u").read_output()?;
    let uid = std::str::from_utf8(&uid.stdout)?.trim().parse::<u32>()?;
    let out = Command::new("lsof")
        .args(["-nP", "-u", &uid.to_string(), "-F0n"])
        .read_output()?;
    ensure!(
        out.status.success() && out.stderr.is_empty() && !out.stdout.is_empty(),
        "Cannot check open files with lsof"
    );
    Ok(out.stdout)
}

pub fn check_busy(path: &Path, files: &[u8]) -> Result<()> {
    for field in files.split(|b| *b == 0) {
        if let Some(bytes) = field.strip_prefix(b"n") {
            let file = Path::new(std::ffi::OsStr::from_bytes(bytes));
            if file.starts_with(path) {
                bail!("In use: {}", file.display())
            }
        }
    }
    Ok(())
}

/// Preview the selected build directory or send it to the macOS Trash.
///
/// Both modes validate the project, inspect the contents and look for
/// open files belonging to the current user. Apply mode repeats path
/// validation before invoking the system Trash utility. These checks do
/// not lock the directory against concurrent changes.
///
/// Returns an error if a safety check fails or Trash does not move the path.
pub fn run(input: &Path, apply: bool, progress: &Progress) -> Result<Report> {
    run_with_trash(input, apply, Path::new("/usr/bin/trash"), progress)
}

// Only revisit the exact absolute paths displayed in the confirmed preview.
pub fn apply_batch(paths: &[(&Path, u64)], trash: &Path) -> Result<()> {
    let mut moved = 0;
    let mut bytes = 0;
    for &(path, size) in paths {
        let name = path.to_string_lossy().escape_debug().to_string();
        println!("{}      {name}", style("Rechecking").blue().bright());
        match move_checked(path, path, trash, &Progress::Hidden) {
            Ok(()) => {
                moved += 1;
                bytes += size;
                println!("{}  {name}", style("Moved to Trash").green());
            }
            Err(error) => eprintln!(
                "{}         {name} · {}",
                style("Skipped").for_stderr().yellow(),
                error.to_string().escape_debug()
            ),
        }
    }
    let summary = style(format!(
        "Moved {moved} of {} to Trash · {} measured before cleanup.",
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
        println!("Files in Trash still use disk space until permanently deleted.");
    }
    ensure!(moved == paths.len(), "Some directories could not be moved");
    Ok(())
}

fn run_with_trash(input: &Path, apply: bool, trash: &Path, progress: &Progress) -> Result<Report> {
    progress.show("Validating build directory", input);
    let path = validate(input)?;
    let mut report = Report::default();
    report.measure(&path, progress)?;
    if apply {
        move_checked(input, &path, trash, progress)?;
        report.action =
            Some("Moved to Trash. Space is reclaimed when the item is deleted from Trash.".into());
    } else {
        progress.show("Checking open files", &path);
        check_busy(&path, &open_files()?)?;
        report.action = Some("Preview only. Add --apply to move this directory to Trash.".into());
    }
    Ok(report)
}

fn move_checked(input: &Path, path: &Path, trash: &Path, progress: &Progress) -> Result<()> {
    ensure!(
        cfg!(target_os = "macos") && trash.is_file(),
        "Apply requires macOS with /usr/bin/trash"
    );
    progress.show("Checking open files", path);
    check_busy(path, &open_files()?)?;
    progress.show("Rechecking build directory", path);
    ensure!(validate(input)? == path, "Path changed since preview");
    progress.show("Moving to Trash", path);
    let status = Command::new(trash).arg(path).output()?;
    ensure!(
        status.status.success() && !path.try_exists()?,
        "Trash failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/clean.rs"]
mod tests;
