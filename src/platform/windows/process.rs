//! Drain and time out read-only subprocesses with reader threads and a job object.
use anyhow::{Context, Result};
use std::{
    io::{self, Read},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::{Child, Command, Output, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
};

pub fn run(command: &mut Command, timeout: Duration) -> Result<Output> {
    let deadline = Instant::now() + timeout;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Could not start {command:?}"))?;
    let job = job_for(&child);
    let result = collect(&mut child, deadline);
    if let Ok(Some(output)) = result {
        return Ok(output);
    }
    if let Ok(job) = job {
        // SAFETY: the job handle is open. Only this command and its children belong to it.
        unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
    }
    let _ = child.kill();
    let _ = child.wait();
    result?.with_context(|| format!("Timed out after {timeout:?} running {command:?}"))
}

// A job also ends the processes that the command started.
fn job_for(child: &Child) -> io::Result<OwnedHandle> {
    // SAFETY: null arguments ask for an unnamed job with default security. The new
    // handle is checked before OwnedHandle takes it over.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        if AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}

// Threads are detached, because a descendant can keep a pipe open after a timeout.
fn drain(mut pipe: impl Read + Send + 'static) -> Receiver<io::Result<Vec<u8>>> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = sender.send(pipe.read_to_end(&mut bytes).map(|_| bytes));
    });
    receiver
}

fn collect(child: &mut Child, deadline: Instant) -> Result<Option<Output>> {
    let pipes = [
        drain(child.stdout.take().unwrap()),
        drain(child.stderr.take().unwrap()),
    ];
    let mut outputs = Vec::new();
    for pipe in pipes {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match pipe.recv_timeout(remaining) {
            Ok(bytes) => outputs.push(bytes?),
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            Err(error) => return Err(error).context("Could not read command output"),
        }
    }
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            let stderr = outputs.pop().unwrap();
            let stdout = outputs.pop().unwrap();
            return Ok(Some(Output {
                status,
                stdout,
                stderr,
            }));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(None)
}
