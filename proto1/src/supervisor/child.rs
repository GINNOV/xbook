//! The handle, never a saved PID, is the authority to terminate a child.
use anyhow::{Result, ensure};
use std::io::{self, Read, Write};
use std::process::{Child, Command, Output, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_millis(650);
const POLL: Duration = Duration::from_millis(15);

struct Owned(Child);

impl Drop for Owned {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn drain(mut pipe: impl Read + Send + 'static) -> JoinHandle<io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        (&mut pipe).take(16 * 1024 * 1024).read_to_end(&mut bytes)?;
        if io::copy(&mut pipe, &mut io::sink())? != 0 {
            return Err(io::Error::other("Child output limit exceeded"));
        }
        Ok(bytes)
    })
}

fn join<T>(handle: JoinHandle<io::Result<T>>) -> Result<T> {
    Ok(handle
        .join()
        .map_err(|_| anyhow::anyhow!("Pipe worker failed"))??)
}

pub(super) fn run(
    command: &mut Command,
    input: String,
    mut poll: impl FnMut() -> Result<bool>,
) -> Result<Output> {
    let mut child = Owned(
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?,
    );
    let stdout = drain(child.0.stdout.take().unwrap());
    let stderr = drain(child.0.stderr.take().unwrap());
    let mut stdin = child.0.stdin.take().unwrap();
    let writer = thread::spawn(move || stdin.write_all(input.as_bytes()));
    let mut cancelling = None;
    let mut exited = None;
    loop {
        if poll()? {
            let since = cancelling.get_or_insert_with(Instant::now);
            ensure!(since.elapsed() < GRACE, "Cancellation grace expired");
        }
        if let Some(status) = child.0.try_wait()? {
            // A descendant can inherit the pipes. Never wait indefinitely for it.
            if stdout.is_finished() && stderr.is_finished() && writer.is_finished() {
                join(writer)?;
                return Ok(Output {
                    status,
                    stdout: join(stdout)?,
                    stderr: join(stderr)?,
                });
            }
            ensure!(
                exited.get_or_insert_with(Instant::now).elapsed() < GRACE,
                "Child exited with open pipes"
            );
        }
        thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_bounds_blocked_stdin_without_touching_a_sibling() -> Result<()> {
        let mut sibling = Owned(
            Command::new("node")
                .args(["-e", "setTimeout(()=>{}, 10000)"])
                .spawn()?,
        );
        let start = Instant::now();
        let result = run(
            Command::new("node").args(["-e", "setTimeout(()=>{}, 10000)"]),
            "x".repeat(4 * 1024 * 1024),
            || Ok(start.elapsed() >= Duration::from_millis(100)),
        );
        assert!(result.unwrap_err().to_string().contains("grace"));
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(sibling.0.try_wait()?.is_none());
        Ok(())
    }
}
