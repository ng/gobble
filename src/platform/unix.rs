//! macOS and Linux services, based on the standard system tools.
mod process;
pub(super) use process::run;

use super::ReadCommand;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, DirBuilder, DirEntry, File, Metadata, OpenOptions},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Command,
};

/// What users call the place where removed folders go.
pub const TRASH: &str = "Trash";

pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    path.canonicalize()
}

/// Paths from Git are already in the form the rest of the scan uses.
pub fn git_path(path: &Path) -> PathBuf {
    path.to_owned()
}

/// Identify the filesystem that holds a path.
pub fn device(path: &Path) -> io::Result<u64> {
    Ok(path.metadata()?.dev())
}

/// Unix mounts are plain directories, which [device] already tells apart.
pub fn mounted_link(_: &DirEntry) -> io::Result<bool> {
    Ok(false)
}

/// Total and available bytes of the volume that holds `root`.
pub fn disk_space(root: &Path) -> Option<(u64, u64)> {
    let output = Command::new("df")
        .arg("-Pk")
        .arg(root)
        .env("LC_ALL", "C")
        .read_output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_df(&String::from_utf8_lossy(&output.stdout))
}

fn parse_df(text: &str) -> Option<(u64, u64)> {
    // POSIX df -Pk. Locate the numeric columns even if the device or mount name has spaces.
    let fields: Vec<_> = text.lines().nth(1)?.split_whitespace().collect();
    fields.windows(4).find_map(|cols| {
        cols[3].strip_suffix('%')?.parse::<u64>().ok()?;
        cols[1].parse::<u64>().ok()?;
        Some((
            cols[0].parse::<u64>().ok()?.checked_mul(1024)?,
            cols[2].parse::<u64>().ok()?.checked_mul(1024)?,
        ))
    })
}

/// Allocated bytes below a directory, without crossing filesystems.
pub fn measure(path: &Path) -> Result<u64> {
    let out = Command::new("du").args(["-skx"]).arg(path).read_output()?;
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        let reason = message.lines().next().unwrap_or("du failed");
        bail!("Could not measure {}: {reason}", path.display());
    }
    let kb: u64 = std::str::from_utf8(&out.stdout)?
        .split_whitespace()
        .next()
        .context("Missing size")?
        .parse()?;
    Ok(kb * 1024)
}

fn user_id() -> Result<u32> {
    let id = Command::new("id").arg("-u").read_output()?;
    Ok(std::str::from_utf8(&id.stdout)?.trim().parse()?)
}

/// Where Claude Code keeps the current user's scratchpads.
pub fn scratch_root() -> Result<PathBuf> {
    Ok(PathBuf::from(format!("/tmp/claude-{}", user_id()?)))
}

/// One `lsof` listing for the current user, shared by a read-only batch.
pub struct OpenFiles(Vec<u8>);

pub fn open_files(_: &[&Path]) -> Result<OpenFiles> {
    let uid = user_id()?;
    let out = Command::new("lsof")
        .args(["-nP", "-u", &uid.to_string(), "-F0n"])
        .read_output()?;
    ensure!(
        out.status.success() && out.stderr.is_empty() && !out.stdout.is_empty(),
        "Cannot check open files with lsof"
    );
    Ok(OpenFiles(out.stdout))
}

/// Fail if the snapshot contains a file at or below `path`.
pub fn check_busy(path: &Path, files: &OpenFiles) -> Result<()> {
    for field in files.0.split(|b| *b == 0) {
        // Each record ends with a newline. Some versions of lsof start the next one with the name.
        let field = field.strip_prefix(b"\n").unwrap_or(field);
        if let Some(bytes) = field.strip_prefix(b"n") {
            let file = Path::new(std::ffi::OsStr::from_bytes(bytes));
            if file.starts_with(path) {
                bail!("In use: {}", file.display())
            }
        }
    }
    Ok(())
}

/// Whether a process holds this lock file open.
pub fn lock_held(lock: &Path, files: &OpenFiles) -> Result<bool> {
    Ok(check_busy(lock, files).is_err())
}

/// The macOS command that moves a path to Trash.
pub struct Trash(PathBuf);

impl Trash {
    pub fn system() -> Self {
        Self("/usr/bin/trash".into())
    }

    #[cfg(all(test, target_os = "macos"))]
    pub fn with_tool(tool: &Path) -> Self {
        Self(tool.into())
    }

    pub fn require(&self) -> Result<()> {
        ensure!(
            cfg!(target_os = "macos") && self.0.is_file(),
            "Moving to Trash requires macOS with /usr/bin/trash"
        );
        Ok(())
    }

    pub fn send(&self, path: &Path) -> Result<()> {
        let out = Command::new(&self.0).arg(path).output()?;
        ensure!(
            out.status.success(),
            "Trash failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(())
    }
}

/// Directory for the local diagnostic history.
pub fn log_directory() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    if cfg!(target_os = "macos") {
        Some(home.join("Library/Logs/Gobble"))
    } else {
        Some(
            std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".local/state"))
                .join("gobble"),
        )
    }
}

/// Create the log directory for this user only and open its lock.
pub fn private_log_directory(dir: &Path) -> Result<File> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.mode() & 0o077 == 0,
        "Expected private log directory"
    );
    Ok(File::open(dir)?)
}

pub fn is_private_log(meta: &Metadata) -> bool {
    meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o077 == 0
}

pub fn append_log(path: &Path) -> io::Result<fs::File> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)
}

/// Quote a path as one shell argument, or `None` if that is not possible.
pub fn shell_quote(text: &str) -> Option<String> {
    if text
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
    {
        return Some(text.to_owned());
    }
    Some(format!("'{}'", text.replace('\'', "'\\''")))
}

#[test]
fn reads_volume_capacity_and_available_blocks_independently() {
    let disk = parse_df("header\nMy Disk 1000 600 350 63% /mount point\n");
    assert_eq!(disk, Some((1024000, 358400)));
    assert!(parse_df("header\nmissing data").is_none());
}

#[test]
fn open_files_are_found_with_and_without_descriptor_fields() {
    let path = Path::new("/repo/target");
    for listing in [
        &b"p1\0\nf3\0n/tmp/a\0\nf4\0n/repo/target/data\0\n"[..],
        b"p1\0\nn/tmp/a\0\nn/repo/target/data\0\n",
    ] {
        assert!(check_busy(path, &OpenFiles(listing.into())).is_err());
    }
    let other = OpenFiles(b"p1\0\nn/repo/target-2/data\0\n"[..].into());
    assert!(check_busy(path, &other).is_ok());
}
