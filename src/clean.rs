use crate::audit::{OUTPUTS, Report, git};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::Command,
};

fn check_contents(dir: &Path, dev: u64) -> Result<()> {
    for entry in fs::read_dir(dir)? {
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
        if entry.file_type()?.is_dir() {
            ensure!(
                entry.metadata()?.dev() == dev,
                "Another filesystem is mounted inside the directory"
            );
            check_contents(&entry.path(), dev)?;
        }
    }
    Ok(())
}

fn validate(input: &Path) -> Result<PathBuf> {
    let name = input.file_name().context("Expected a build directory")?;
    ensure!(!input.is_symlink(), "Refusing a directory symlink");
    let absolute = input.canonicalize()?;
    ensure!(
        absolute.is_dir() && absolute.file_name() == Some(name),
        "Expected a real build directory"
    );
    let (suffix, marker) = OUTPUTS
        .iter()
        .find(|(s, _)| absolute.ends_with(s))
        .context("Unsupported output directory")?;
    let mut project = absolute.as_path();
    for _ in Path::new(suffix).components() {
        project = project.parent().context("Invalid project path")?;
    }
    ensure!(
        project.join(".git").try_exists()?,
        "Expected a Git checkout root"
    );
    if *marker == "*.tf" {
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
        .args(["ls-files", "-z", "--", suffix])
        .output()?;
    ensure!(
        files.status.success() && files.stdout.is_empty(),
        "Cannot establish that the directory is untracked"
    );
    let ignored = git(project)
        .args(["check-ignore", "-q", "--", suffix])
        .output()?;
    ensure!(
        ignored.status.success(),
        "Git does not ignore this directory"
    );
    validate_filesystem(&absolute, project.metadata()?.dev())?;
    Ok(absolute)
}

fn validate_filesystem(output: &Path, project_device: u64) -> Result<()> {
    ensure!(
        output.metadata()?.dev() == project_device,
        "Refusing a mounted directory"
    );
    check_contents(output, project_device)
}

fn check_busy(path: &Path) -> Result<()> {
    let uid = Command::new("id").arg("-u").output()?;
    let uid = std::str::from_utf8(&uid.stdout)?.trim().parse::<u32>()?;
    let out = Command::new("lsof")
        .args(["-nP", "-u", &uid.to_string(), "-F0n"])
        .output()?;
    ensure!(
        out.status.success() && out.stderr.is_empty() && !out.stdout.is_empty(),
        "Cannot check open files with lsof"
    );
    for field in out.stdout.split(|b| *b == 0) {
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
pub fn run(input: &Path, apply: bool) -> Result<Report> {
    run_with_trash(input, apply, Path::new("/usr/bin/trash"))
}

fn run_with_trash(input: &Path, apply: bool, trash: &Path) -> Result<Report> {
    let path = validate(input)?;
    let mut report = Report::default();
    report.measure(&path)?;
    check_busy(&path)?;
    if apply {
        ensure!(
            cfg!(target_os = "macos") && trash.is_file(),
            "Apply requires macOS with /usr/bin/trash"
        );
        ensure!(validate(input)? == path, "Path changed since preview");
        let status = Command::new(trash).arg(&path).output()?;
        ensure!(
            status.status.success() && !path.try_exists()?,
            "Trash failed: {}",
            String::from_utf8_lossy(&status.stderr)
        );
        report.action =
            Some("Moved to Trash. Space is reclaimed when the item is deleted from Trash.".into());
    } else {
        report.action = Some("Preview only. Add --apply to move this directory to Trash.".into());
    }
    Ok(report)
}

#[cfg(test)]
#[path = "../tests/unit/clean.rs"]
mod tests;
