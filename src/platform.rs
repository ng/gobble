//! Operating system services behind one interface.
//!
//! Each platform provides the same functions. Unix uses the system tools `du`,
//! `df`, `id` and `lsof`. Windows calls the Win32 API because it has no
//! equivalent tools. Only this module may depend on the operating system.
use anyhow::Result;
use std::{
    process::{Command, Output},
    time::Duration,
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// Escape control characters for display. Windows paths keep their backslashes.
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\\' if cfg!(windows) => c.to_string(),
            _ => c.escape_debug().to_string(),
        })
        .collect()
}

/// Bound read-only subprocesses. Never interrupt a Trash move mid-operation.
pub trait ReadCommand {
    fn read_output(&mut self) -> Result<Output>;
}

impl ReadCommand for Command {
    fn read_output(&mut self) -> Result<Output> {
        run(self, Duration::from_secs(60))
    }
}
