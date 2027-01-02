//! Recognize Unity projects and the folders that Unity generates in them.
//!
//! A project can live below the checkout root, unlike the outputs in
//! [crate::audit::OUTPUTS]. Assets, Packages, ProjectSettings and UserSettings
//! hold work that Unity cannot restore, so no function here ever returns them.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Unity writes this file into every project.
pub const MARKER: &str = "ProjectSettings/ProjectVersion.txt";

/// Generated folders beside `ProjectSettings`. Unity uses both cases of `obj`.
pub const FOLDERS: &[&str] = &["Library", "Temp", "Obj", "obj", "Logs"];

/// The editor and its batch mode keep these files open while a project is loaded.
const LOCKS: &[&str] = &[
    "Temp/UnityLockfile",
    "Library/ArtifactDB-lock",
    "Library/SourceAssetDB-lock",
];

/// Databases that Unity recreates, relative to `Library`.
const CACHE_DATABASES: &[&str] = &[
    "ShaderCache.db",
    "DataStore/uds.db",
    "PackageManager/install.db",
];

/// Whether the name alone could be a generated Unity folder.
pub fn is_folder(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| FOLDERS.iter().any(|folder| name == *folder))
}

/// The Unity project that generated this folder.
pub fn project_of(folder: &Path) -> Option<&Path> {
    let project = folder.parent()?;
    (is_folder(folder) && project.join(MARKER).is_file()).then_some(project)
}

/// Unity recreates an empty Logs folder but not the old logs in it.
pub fn can_rebuild(folder: &Path) -> bool {
    folder.file_name().is_none_or(|name| name != "Logs")
}

/// A consequence of the cleanup that the owner should know first.
pub fn note(folder: &Path) -> Option<&'static str> {
    (project_of(folder).is_some() && folder.ends_with("Library"))
        .then_some("Unity imports all assets again, so the next start is slow")
}

/// Lock files to check before cleaning any folder of the project.
pub fn locks(folder: &Path) -> Vec<PathBuf> {
    project_of(folder)
        .map(|project| LOCKS.iter().map(|lock| project.join(lock)).collect())
        .unwrap_or_default()
}

/// Caches in `Library` whose names look like user databases.
pub fn is_cache_database(file: &Path) -> bool {
    let (Some(parent), Some(name)) = (file.parent(), file.file_name()) else {
        return false;
    };
    let name = name.to_string_lossy();
    if name.starts_with('.') || !name.ends_with(".db") {
        return false;
    }
    let library = if parent.ends_with("Library") {
        parent
    } else {
        parent.parent().unwrap_or(parent)
    };
    let known = parent.ends_with("Library/Search")
        || CACHE_DATABASES
            .iter()
            .any(|database| file == library.join(database));
    known && project_of(library).is_some()
}

/// Find projects in a checkout, up to `depth` levels below it.
///
/// Nested checkouts are skipped because Git lists them separately.
pub fn projects(dir: &Path, depth: usize, found: &mut Vec<PathBuf>, warnings: &mut Vec<String>) {
    if dir.join(MARKER).is_file() {
        found.push(dir.to_owned());
        return;
    }
    if depth == 0 {
        return;
    }
    let children = match child_directories(dir) {
        Ok(children) => children,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                warnings.push(format!("Could not scan {}: {error}", dir.display()));
            }
            return;
        }
    };
    for child in children {
        projects(&child, depth - 1, found, warnings);
    }
}

fn child_directories(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut children = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let path = entry.path();
        if entry.file_type()?.is_dir()
            && !name.starts_with('.')
            && !matches!(
                &*name,
                "node_modules" | "target" | "vendor" | "build" | "dist"
            )
            && path.join(".git").symlink_metadata().is_err()
        {
            children.push(path);
        }
    }
    Ok(children)
}

#[cfg(test)]
#[path = "../tests/unit/unity.rs"]
mod tests;
