//! A fast parallel directory walk that never follows links.
//!
//! One Win32 call returns names, allocated sizes and file IDs for hundreds of
//! entries, so no file has to be opened. All walks in the process share
//! [MAX_WORKERS] slots. A walk that runs alone borrows the slots that scans of
//! other folders don't need.
use super::verbatim;
use crate::progress::MAX_WORKERS;
use anyhow::{Result, anyhow};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs::OpenOptions,
    io,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES},
    Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO, FILE_LIST_DIRECTORY,
        FileIdBothDirectoryInfo, GetFileInformationByHandleEx,
    },
};

/// Tags with this bit stand for another path, such as symlinks and junctions.
const NAME_SURROGATE: u32 = 0x2000_0000;
/// Start a helper only if enough directories wait to pay for the thread.
const BACKLOG: usize = 4;

pub(super) struct File {
    pub name: OsString,
    pub id: i64,
    pub length: u64,
    pub allocated: u64,
}

struct Slots {
    /// Walkers that run now and walks that wait for a slot.
    state: Mutex<(usize, usize)>,
    freed: Condvar,
}

static SLOTS: Slots = Slots {
    state: Mutex::new((0, 0)),
    freed: Condvar::new(),
};

struct Slot;

impl Slot {
    /// Wait for a slot. Helpers of other walks give theirs up.
    fn wait() -> Self {
        let mut state = SLOTS.state.lock().unwrap();
        state.1 += 1;
        while state.0 >= MAX_WORKERS {
            state = SLOTS.freed.wait(state).unwrap();
        }
        state.1 -= 1;
        state.0 += 1;
        Self
    }

    fn spare() -> Option<Self> {
        let mut state = SLOTS.state.lock().unwrap();
        (state.0 < MAX_WORKERS && state.1 == 0).then(|| {
            state.0 += 1;
            Self
        })
    }

    fn wanted() -> bool {
        SLOTS.state.lock().unwrap().1 > 0
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        SLOTS.state.lock().unwrap().0 -= 1;
        SLOTS.freed.notify_one();
    }
}

#[derive(Default)]
struct Queue {
    directories: Vec<PathBuf>,
    /// Directories that wait or are being read.
    pending: usize,
    error: Option<anyhow::Error>,
}

struct Walk<V, D> {
    queue: Mutex<Queue>,
    changed: Condvar,
    visit: V,
    done: D,
}

/// Visit all files below `root` on its volume.
///
/// Each thread collects into its own state and hands it to `done` at the end.
/// The first error stops the walk, so a partial result never looks complete.
pub(super) fn walk<S: Default>(
    root: &Path,
    visit: impl Fn(&mut S, &Path, File) -> Result<()> + Sync,
    done: impl Fn(S) -> Result<()> + Sync,
) -> Result<()> {
    let root = verbatim(root);
    root.metadata()?;
    let _slot = Slot::wait();
    let walk = Walk {
        queue: Mutex::new(Queue {
            directories: vec![root],
            pending: 1,
            error: None,
        }),
        changed: Condvar::new(),
        visit,
        done,
    };
    std::thread::scope(|scope| walk.work(Some(scope)));
    walk.queue.into_inner().unwrap().error.map_or(Ok(()), Err)
}

impl<V, D> Walk<V, D> {
    // Only the first worker has a scope. It starts helpers and waits for the last directory.
    fn work<'scope, 'env, S: Default>(
        &'scope self,
        scope: Option<&'scope std::thread::Scope<'scope, 'env>>,
    ) where
        V: Fn(&mut S, &Path, File) -> Result<()> + Sync,
        D: Fn(S) -> Result<()> + Sync,
        Self: Sync,
    {
        let mut state = S::default();
        let mut buffer = vec![0_u64; 8192];
        while let Some(directory) = self.next(scope.is_some()) {
            let mut children = Vec::new();
            let result = read(&directory, &mut buffer, |file| match file {
                Found::Directory(name) => {
                    children.push(directory.join(name));
                    Ok(())
                }
                Found::File(file) => (self.visit)(&mut state, &directory, file),
            });
            let waiting = {
                let mut queue = self.queue.lock().unwrap();
                queue.pending += children.len();
                queue.pending -= 1;
                queue.directories.append(&mut children);
                if let Err(error) = result {
                    queue.error.get_or_insert(error);
                }
                queue.directories.len()
            };
            self.changed.notify_all();
            match scope {
                Some(scope) if waiting >= BACKLOG => {
                    if let Some(slot) = Slot::spare() {
                        scope.spawn(move || {
                            let _slot = slot;
                            self.work::<S>(None);
                        });
                    }
                }
                None if Slot::wanted() => break,
                _ => {}
            }
        }
        if let Err(error) = (self.done)(state) {
            self.queue.lock().unwrap().error.get_or_insert(error);
        }
    }

    fn next(&self, wait: bool) -> Option<PathBuf> {
        let mut queue = self.queue.lock().unwrap();
        loop {
            if queue.error.is_some() {
                return None;
            }
            let next = queue.directories.pop();
            if next.is_some() || !wait || queue.pending == 0 {
                return next;
            }
            queue = self.changed.wait(queue).unwrap();
        }
    }
}

enum Found {
    Directory(OsString),
    File(File),
}

fn read(
    directory: &Path,
    buffer: &mut [u64],
    mut found: impl FnMut(Found) -> Result<()>,
) -> Result<()> {
    let failed = |error: io::Error| {
        let shown = super::simplify(directory);
        if error.kind() == io::ErrorKind::PermissionDenied {
            anyhow!("Permission denied: {}", shown.display())
        } else {
            anyhow!("{}: {error}", shown.display())
        }
    };
    let handle = match OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(directory)
    {
        Ok(handle) => handle,
        // A build removed the directory after its parent was read.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(failed(error)),
    };
    loop {
        // SAFETY: the handle is open and the buffer is aligned and valid for its whole length.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle.as_raw_handle(),
                FileIdBothDirectoryInfo,
                buffer.as_mut_ptr().cast(),
                size_of_val(buffer) as u32,
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error().map(|code| code as u32) {
                Some(ERROR_NO_MORE_FILES | ERROR_FILE_NOT_FOUND) => Ok(()),
                _ => Err(failed(error)),
            };
        }
        let mut entry = buffer.as_ptr().cast::<FILE_ID_BOTH_DIR_INFO>();
        loop {
            // SAFETY: the successful call filled the buffer with a chain of aligned entries.
            // Each offset leads to the next one and each name follows its own entry.
            let (info, name) = unsafe {
                let name = std::slice::from_raw_parts(
                    (&raw const (*entry).FileName).cast::<u16>(),
                    (*entry).FileNameLength as usize / 2,
                );
                (&*entry, OsString::from_wide(name))
            };
            if name != "." && name != ".." {
                // The structure reuses this field for the tag of a reparse point.
                let link = info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
                    && info.EaSize & NAME_SURROGATE != 0;
                if info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
                    found(Found::File(File {
                        name,
                        id: info.FileId,
                        length: info.EndOfFile as u64,
                        allocated: info.AllocationSize as u64,
                    }))?;
                } else if !link {
                    found(Found::Directory(name))?;
                }
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            // SAFETY: a nonzero offset stays within the buffer, as explained above.
            entry = unsafe { entry.byte_add(info.NextEntryOffset as usize) };
        }
    }
}

fn total(path: &Path, size: fn(&File) -> u64) -> Result<u64> {
    // Count files with several hard links once, as `du` does.
    let seen = Mutex::new((HashSet::new(), 0_u64));
    walk(
        path,
        |files: &mut Vec<(i64, u64)>, _, file| {
            files.push((file.id, size(&file)));
            Ok(())
        },
        |files| {
            let mut seen = seen.lock().unwrap();
            for (id, bytes) in files {
                // Some filesystems report no ID.
                if id == 0 || seen.0.insert((id, bytes)) {
                    seen.1 += bytes;
                }
            }
            Ok(())
        },
    )
    .map_err(|error| anyhow!("Could not measure {}: {error}", path.display()))?;
    Ok(seen.into_inner().unwrap().1)
}

/// Allocated bytes below a directory, without following links.
pub fn measure(path: &Path) -> Result<u64> {
    total(path, |file| file.allocated)
}

/// The larger of the file length and its allocation, which the Recycle Bin must hold.
pub(super) fn length(path: &Path) -> Result<u64> {
    total(path, |file| file.length.max(file.allocated))
}
