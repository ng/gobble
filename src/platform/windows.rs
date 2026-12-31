//! Windows services, based on the Win32 API.
//!
//! Paths are kept in the usual `C:\folder` form because Git and users expect
//! it. The directory walk adds the `\\?\` prefix itself to support long paths.
mod busy;
mod process;
mod recycle;
mod walk;

pub use busy::{OpenFiles, check_busy, lock_held, open_files};
pub(super) use process::run;
pub use recycle::Trash;
pub use walk::measure;

use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsStr,
    fs::{self, DirEntry, File, Metadata, OpenOptions},
    io,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, GetDiskFreeSpaceExW, GetFileInformationByHandle,
};

/// What users call the place where removed folders go.
pub const TRASH: &str = "the Recycle Bin";

/// A null-terminated UTF-16 string for the Win32 API.
fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// Resolve links like the standard library, without the `\\?\` prefix.
pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    path.canonicalize().map(|p| simplify(&p))
}

// Win32 drops trailing dots and spaces from ordinary paths and redirects device
// names. Keep the prefix for those names, so they can't resolve to another file.
fn simplify(path: &Path) -> PathBuf {
    let mut parts = path.components();
    let root = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:\\", drive as char)),
            Prefix::VerbatimUNC(server, share) => {
                let mut root = std::ffi::OsString::from(r"\\");
                root.push(server);
                root.push(r"\");
                root.push(share);
                root.push(r"\");
                root.into()
            }
            _ => return path.to_owned(),
        },
        _ => return path.to_owned(),
    };
    let unusual = path.components().any(|part| match part {
        Component::Normal(name) => {
            let name = name.to_string_lossy().to_ascii_uppercase();
            let stem = name.split('.').next().unwrap_or_default().trim_end();
            let numbered = stem.len() > 3
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.chars().count() == 4;
            name.ends_with(['.', ' '])
                || numbered
                || matches!(stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        }
        _ => false,
    });
    if unusual {
        return path.to_owned();
    }
    root.join(
        parts
            .filter(|p| *p != Component::RootDir)
            .collect::<PathBuf>(),
    )
}

/// Add the prefix that lifts the 260 character limit but allows only backslashes.
fn verbatim(path: &Path) -> PathBuf {
    let text: PathBuf = path.components().collect();
    let mut long = std::ffi::OsString::new();
    match path.components().next() {
        Some(Component::Prefix(prefix)) if prefix.kind().is_verbatim() => return path.to_owned(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(..)) => {
            long.push(r"\\?\UNC\");
            long.push(text.to_string_lossy().trim_start_matches('\\'));
        }
        _ => {
            long.push(r"\\?\");
            long.push(text);
        }
    }
    long.into()
}

/// Git prints `C:/folder`. Use the spelling on disk, so paths can be compared.
pub fn git_path(path: &Path) -> PathBuf {
    canonicalize(path).unwrap_or_else(|_| path.components().collect())
}

/// Identify the volume that holds a file or directory.
pub fn device(path: &Path) -> io::Result<u64> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open and `info` is a writable structure of the expected type.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.dwVolumeSerialNumber.into())
}

/// A volume mounted in a folder looks like a link to `\\?\Volume{...}`.
pub fn mounted_link(entry: &DirEntry) -> io::Result<bool> {
    if !entry.file_type()?.is_symlink() {
        return Ok(false);
    }
    let target = fs::read_link(entry.path())?;
    Ok(target.to_string_lossy().contains("Volume{"))
}

/// Total and available bytes of the volume that holds `root`.
pub fn disk_space(root: &Path) -> Option<(u64, u64)> {
    let (mut available, mut total) = (0, 0);
    // SAFETY: the path is null-terminated and both results are valid for writes.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide(root).as_ptr(),
            &mut available,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some((total, available))
}

/// Where Claude Code keeps the current user's scratchpads.
pub fn scratch_root() -> Result<PathBuf> {
    Ok(std::env::temp_dir().join("claude"))
}

/// Directory for the local diagnostic history.
pub fn log_directory() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Gobble"))
}

/// Create the log directory and open its lock.
///
/// Folders below `LOCALAPPDATA` inherit permissions that keep other users out.
pub fn private_log_directory(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir)?;
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "Expected private log directory"
    );
    // Windows can't lock a directory.
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir.join("history.lock"))
        .context("Cannot open the history lock")
}

pub fn is_private_log(meta: &Metadata) -> bool {
    meta.is_file()
}

pub fn append_log(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// Quote a path for both PowerShell and cmd, or `None` if that is not possible.
pub fn shell_quote(text: &str) -> Option<String> {
    if text
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || br"\/:._-".contains(&c))
    {
        return Some(text.to_owned());
    }
    // These expand or end a double-quoted string in one of the shells.
    let unsafe_char = |c| matches!(c, '"' | '$' | '`' | '%' | '!' | '“' | '”' | '„');
    (!text.contains(unsafe_char) && !text.ends_with('\\')).then(|| format!("\"{text}\""))
}

#[cfg(test)]
#[path = "../../tests/unit/windows.rs"]
mod tests;
