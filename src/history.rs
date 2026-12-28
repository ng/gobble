//! Best-effort local diagnostics. A logging failure must never change a cleanup result.
use serde_json::{Value, json};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: u64 = 4 * 1024 * 1024;

fn directory() -> Option<PathBuf> {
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

pub fn record(
    cli: &crate::Cli,
    report: Option<&crate::audit::Report>,
    result: &anyhow::Result<()>,
) {
    if std::env::var_os("GOBBLE_LOG").as_deref() == Some("0".as_ref()) {
        return;
    }
    let Some(dir) = directory().filter(|p| p.is_absolute()) else {
        return;
    };
    let mut entry = json!({
        "time_unix": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        "version": env!("CARGO_PKG_VERSION"),
        "cwd": std::env::current_dir().ok().map(|p| p.display().to_string()),
        "args": std::env::args_os().skip(1).map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>(),
        "command": cli.action.as_ref().map_or(if cli.number.is_some() {"preview"} else {"scan"}, |a| a.name()),
        "error": result.as_ref().err().map(|e| format!("{e:#}")),
    });
    if let Some(report) = report {
        entry["report"] = serde_json::to_value(report).unwrap_or(Value::Null);
    }
    let _ = append(dir, entry);
}

fn append(dir: PathBuf, mut entry: Value) -> anyhow::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let meta = dir.symlink_metadata()?;
    anyhow::ensure!(
        meta.is_dir() && meta.mode() & 0o077 == 0,
        "Expected private log directory"
    );
    let lock = File::open(&dir)?;
    lock.try_lock()?;
    let mut line = entry.to_string();
    if line.len() as u64 >= LIMIT {
        entry["report"] = json!({"truncated": true});
        line = entry.to_string();
    }
    line.push('\n');
    anyhow::ensure!(line.len() as u64 <= LIMIT, "Log entry too large");
    let path = dir.join("history.jsonl");
    if let Ok(meta) = path.symlink_metadata() {
        anyhow::ensure!(
            meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o077 == 0,
            "Expected private log file"
        );
        if meta.len() + line.len() as u64 > LIMIT {
            fs::rename(&path, dir.join("history.previous.jsonl"))?;
        }
    }
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?
        .write_all(line.as_bytes())?;
    Ok(())
}
