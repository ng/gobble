//! Find open files with the Restart Manager, which doesn't disturb running builds.
use super::{walk, wide};
use anyhow::{Result, bail, ensure};
use std::{
    fs::OpenOptions,
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_LOCK_VIOLATION, ERROR_MORE_DATA, ERROR_SHARING_VIOLATION, ERROR_SUCCESS, MAX_PATH,
    },
    System::RestartManager::{
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
        RmStartSession,
    },
};

/// Files per query. The cost of a session is small next to this many files.
const BATCH: usize = 1000;

/// The result for each requested folder. An error means that a check failed.
pub struct OpenFiles(Vec<(PathBuf, Result<Option<String>, String>)>);

pub fn open_files(paths: &[&Path]) -> Result<OpenFiles> {
    Ok(OpenFiles(
        paths
            .iter()
            .map(|path| {
                (
                    path.to_path_buf(),
                    users_below(path).map_err(|e| e.to_string()),
                )
            })
            .collect(),
    ))
}

/// Fail if a process has a file below `path` open or if that is unknown.
pub fn check_busy(path: &Path, files: &OpenFiles) -> Result<()> {
    match files.0.iter().find(|(checked, _)| checked == path) {
        Some((_, Ok(None))) => Ok(()),
        Some((_, Ok(Some(app)))) => bail!("In use: {} by {app}", path.display()),
        Some((_, Err(error))) => bail!("Cannot check open files: {error}"),
        None => bail!("Cannot check open files: {} not scanned", path.display()),
    }
}

/// Whether a process holds this lock file open.
///
/// Asking for exclusive access also detects processes that the Restart Manager
/// can't see. The file is only opened, never changed.
pub fn lock_held(lock: &Path, _: &OpenFiles) -> Result<bool> {
    opened_elsewhere(lock)
}

// Another program can fail to open the file during this call. Use it for few files only.
fn opened_elsewhere(file: &Path) -> Result<bool> {
    match OpenOptions::new().read(true).share_mode(0).open(file) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error)
            if matches!(
                error.raw_os_error().map(|code| code as u32),
                Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
            ) =>
        {
            Ok(true)
        }
        Err(error) => bail!("Cannot check {}: {error}", file.display()),
    }
}

// Stop at the first process. One open file is enough to refuse the folder.
fn users_below(path: &Path) -> Result<Option<String>> {
    let found = std::sync::Mutex::new(None);
    let ask = |files: &mut Vec<Vec<u16>>| {
        if let Some(app) = users(files)? {
            found.lock().unwrap().get_or_insert(app);
            bail!("Stop at the first process");
        }
        files.clear();
        Ok(())
    };
    let result = walk::walk(
        path,
        |files: &mut Vec<Vec<u16>>, directory, file| {
            let name = directory.join(file.name);
            let text = wide(&name);
            if text.len() > MAX_PATH as usize {
                // The Restart Manager doesn't support long paths.
                if opened_elsewhere(&name)? {
                    found
                        .lock()
                        .unwrap()
                        .get_or_insert("another process".into());
                    bail!("Stop at the first process");
                }
                return Ok(());
            }
            files.push(text);
            if files.len() == BATCH {
                ask(files)?;
            }
            Ok(())
        },
        |mut files| ask(&mut files),
    );
    let found = found.into_inner().unwrap();
    if found.is_none() {
        result?;
    }
    Ok(found)
}

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session was started and is ended once.
        unsafe { RmEndSession(self.0) };
    }
}

/// Name a process that uses one of the files, given as null-terminated paths.
fn users(files: &[Vec<u16>]) -> Result<Option<String>> {
    if files.is_empty() {
        return Ok(None);
    }
    let mut handle = 0;
    let mut key = [0; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the key buffer has the documented length.
    let status = unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) };
    ensure!(
        status == ERROR_SUCCESS,
        "Restart Manager unavailable (error {status})"
    );
    let session = Session(handle);
    let names: Vec<_> = files.iter().map(|name| name.as_ptr()).collect();
    // SAFETY: `names` holds as many null-terminated strings as declared. Nothing else is registered.
    let status = unsafe {
        RmRegisterResources(
            session.0,
            names.len() as u32,
            names.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "Restart Manager rejected the files (error {status})"
    );
    let mut apps = [RM_PROCESS_INFO::default(); 1];
    let (mut needed, mut count, mut reason) = (0, apps.len() as u32, 0);
    // SAFETY: `count` states the capacity of `apps`, and all results are writable.
    let status = unsafe {
        RmGetList(
            session.0,
            &mut needed,
            &mut count,
            apps.as_mut_ptr(),
            (&raw mut reason).cast(),
        )
    };
    match status {
        ERROR_SUCCESS if count == 0 => Ok(None),
        ERROR_SUCCESS | ERROR_MORE_DATA => {
            let name = &apps[0].strAppName;
            let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            let name = String::from_utf16_lossy(&name[..end]);
            Ok(Some(if count == 0 || name.is_empty() {
                "another process".into()
            } else {
                name
            }))
        }
        _ => bail!("Restart Manager failed (error {status})"),
    }
}
