//! Bound read-only subprocesses. Never interrupt a Trash move mid-operation.
use anyhow::{Context, Result};
use rustix::{
    event::{PollFd, PollFlags, poll},
    io::{Errno, read},
    process::{Pid, Signal, kill_process_group},
};
use std::{
    os::unix::process::CommandExt,
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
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
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Could not start {command:?}"))?;
    let result = collect(&mut child, Instant::now() + timeout);
    if let Ok(Some(output)) = result {
        return Ok(output);
    }
    // collect only reaps the group leader on success, so its ID cannot be reused here.
    let group = Pid::from_raw(child.id() as i32).unwrap();
    if kill_process_group(group, Signal::KILL).is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    result?.with_context(|| format!("Timed out after {timeout:?} running {command:?}"))
}

// A descendant may inherit either pipe even when the command has already exited.
// Drain both under the same deadline before waiting for the group leader.
fn collect(child: &mut Child, deadline: Instant) -> Result<Option<Output>> {
    let stdout_pipe = child.stdout.take().unwrap();
    let stderr_pipe = child.stderr.take().unwrap();
    let mut pipes = vec![
        PollFd::new(&stdout_pipe, PollFlags::IN),
        PollFd::new(&stderr_pipe, PollFlags::IN),
    ];
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut buffers = vec![&mut stdout, &mut stderr];
    let mut chunk = [0; 16384];
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if pipes.is_empty() {
            if let Some(status) = child.try_wait()? {
                return Ok(Some(Output {
                    status,
                    stdout,
                    stderr,
                }));
            }
            std::thread::sleep(remaining.min(Duration::from_millis(2)));
            continue;
        }
        match poll(&mut pipes, Some(&remaining.try_into()?)) {
            Err(Errno::INTR) => continue,
            other => other?,
        };
        for i in (0..pipes.len()).rev() {
            if pipes[i].revents().is_empty() {
                continue;
            }
            let n = rustix::io::retry_on_intr(|| read(&pipes[i], &mut chunk[..]))?;
            if n == 0 {
                pipes.remove(i);
                buffers.remove(i);
            } else {
                buffers[i].extend_from_slice(&chunk[..n]);
            }
        }
    }
    Ok(None)
}

#[test]
fn stalled_checks_fail_without_returning_partial_output() {
    for script in [
        "echo partial; exec sleep 10",
        "echo partial; sleep 10 & exit 0",
        "exec 1>&- 2>&-; exec sleep 10",
    ] {
        let start = Instant::now();
        let err = run(
            Command::new("sh").args(["-c", script]),
            Duration::from_millis(150),
        )
        .unwrap_err();
        assert!(err.to_string().contains("Timed out"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert!(
        run(
            &mut Command::new("/nonexistent/gobble-missing"),
            Duration::from_secs(1)
        )
        .is_err()
    );
}

#[test]
fn drains_both_pipes_before_reading_exit_status() {
    let out = Command::new("sh")
        .args(["-c", "head -c 131072 /dev/zero; echo warning >&2; exit 7"])
        .read_output()
        .unwrap();
    assert_eq!(out.stdout.len(), 131072);
    assert_eq!(out.stderr, b"warning\n");
    assert_eq!(out.status.code(), Some(7));
}
