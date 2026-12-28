//! Bound read-only subprocesses. Never interrupt a Trash move mid-operation.
use anyhow::{Context, Result};
use process_control::{ChildExt, Control, Output};
use std::{
    process::{Command, Stdio},
    time::Duration,
};

pub trait ReadCommand {
    fn read_output(&mut self) -> Result<Output>;
}

impl ReadCommand for Command {
    fn read_output(&mut self) -> Result<Output> {
        run(self, Duration::from_secs(60))
    }
}

fn run(command: &mut Command, timeout: Duration) -> Result<Output> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Could not start {command:?}"))?;
    child
        .controlled_with_output()
        .time_limit(timeout)
        .terminate_for_timeout()
        .wait()?
        .with_context(|| format!("Timed out after {timeout:?} running {command:?}"))
}

#[test]
fn stalled_checks_fail_without_returning_partial_output() {
    let err = run(
        Command::new("sh").args(["-c", "echo partial; exec sleep 10"]),
        Duration::from_millis(100),
    )
    .unwrap_err();
    assert!(err.to_string().contains("Timed out"));
    assert!(
        run(
            &mut Command::new("/nonexistent/gobble-missing"),
            Duration::from_secs(1)
        )
        .is_err()
    );
}
