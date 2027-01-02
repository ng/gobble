use super::*;
use crate::common::Fixture;
use crate::{Progress, clean, platform};

fn project(name: &str) -> Fixture {
    let f = Fixture::new(name);
    fs::create_dir_all(f.0.join("game/ProjectSettings")).unwrap();
    f.write("game/ProjectSettings/ProjectVersion.txt", "");
    f.write(".gitignore", "/game/*/\n!/game/ProjectSettings/\n");
    f
}

fn busy(folder: &Path) -> anyhow::Result<()> {
    clean::check_busy(folder, &platform::open_files(&[folder])?)
}

#[test]
fn projects_are_found_below_the_checkout_but_not_inside_other_checkouts() {
    let f = project("unity-find");
    for dir in ["a/b/c", "a/b/c/d", "node_modules/x", ".hidden", "other"] {
        fs::create_dir_all(f.0.join(dir).join("ProjectSettings")).unwrap();
        f.write(&format!("{dir}/{MARKER}"), "");
    }
    f.write("other/.git", "gitdir: elsewhere");
    let (mut found, mut warnings) = (Vec::new(), Vec::new());
    projects(&f.0, 3, &mut found, &mut warnings);
    found.sort();
    assert_eq!(found, [f.0.join("a/b/c"), f.0.join("game")]);
    projects(&f.0.join("missing"), 3, &mut found, &mut warnings);
    assert!(warnings.is_empty());
}

#[test]
fn only_generated_folders_beside_the_marker_qualify() {
    let f = project("unity-rules");
    let reason = |name: &str| {
        let path = f.0.join("game").join(name);
        fs::create_dir_all(&path).unwrap();
        clean::check_project(&path).map(|_| ()).err()
    };
    for name in ["Library", "Temp", "obj"] {
        assert!(reason(name).is_none(), "{name}");
    }
    for name in ["Assets", "Packages", "ProjectSettings", "UserSettings"] {
        let error = reason(name).unwrap().to_string();
        assert_eq!(error, "Unsupported output directory", "{name}");
    }
    assert!(reason("Logs").unwrap().to_string().contains("old logs"));
    fs::remove_file(f.0.join("game").join(MARKER)).unwrap();
    assert!(reason("Library").unwrap().to_string().contains("Missing"));
}

#[test]
fn tracked_and_unignored_folders_are_refused() {
    let f = project("unity-git");
    let library = f.0.join("game/Library");
    fs::create_dir(&library).unwrap();
    f.write("game/Library/data", "keep");
    f.git(&["add", "-f", "game/Library/data"]);
    let error = clean::check_project(&library).unwrap_err().to_string();
    assert!(error.contains("untracked"));
    f.git(&["reset", "--", "game/Library/data"]);
    f.write(".gitignore", "");
    let error = clean::check_project(&library).unwrap_err().to_string();
    assert!(error.contains("does not ignore"));
}

#[test]
fn an_open_editor_blocks_every_folder_of_the_project() {
    let f = project("unity-open");
    for name in ["Library", "Temp", "obj"] {
        fs::create_dir(f.0.join("game").join(name)).unwrap();
    }
    let obj = f.0.join("game/obj");
    for lock in LOCKS {
        f.write(&format!("game/{lock}"), "");
        busy(&obj).unwrap();
        let editor = fs::File::open(f.0.join("game").join(lock)).unwrap();
        let error = busy(&obj).unwrap_err().to_string();
        assert!(error.starts_with("In use: Unity"), "{error}");
        drop(editor);
    }
    busy(&obj).unwrap();
}

#[test]
fn cache_databases_pass_but_other_databases_stay_protected() {
    let f = project("unity-databases");
    let library = f.0.join("game/Library");
    for name in ["Search", "DataStore", "PackageManager", "Other"] {
        fs::create_dir_all(library.join(name)).unwrap();
    }
    for name in [
        "ShaderCache.db",
        "Search/propertyDatabase.db",
        "DataStore/uds.db",
        "PackageManager/install.db",
    ] {
        f.write(&format!("game/Library/{name}"), "");
    }
    clean::validate(&library).unwrap();
    for name in [
        "Search/.env.db",
        "Search/id.key",
        "notes.db",
        "uds.db",
        "DataStore/notes.db",
        "PackageManager/uds.db",
        "Other/uds.db",
    ] {
        let path = format!("game/Library/{name}");
        f.write(&path, "keep");
        let error = clean::validate(&library).unwrap_err().to_string();
        assert!(error.contains("Protected entry"), "{name}: {error}");
        fs::remove_file(f.0.join(path)).unwrap();
    }
}

#[test]
fn scans_mention_the_slow_start_only_for_library() {
    let f = project("unity-scan");
    for name in ["Library", "Logs"] {
        fs::create_dir(f.0.join("game").join(name)).unwrap();
    }
    let report = crate::audit::scan(&f.0, false, true, &Progress::Hidden).unwrap();
    assert_eq!(report.passed_paths().len(), 2);
    let text = serde_json::to_string(&report).unwrap();
    assert_eq!(text.matches("next start is slow").count(), 1);
}
