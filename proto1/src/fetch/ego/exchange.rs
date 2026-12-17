//! Single writer per direction. The reader opens only the next published file.
use crate::model::v1::{RunId, V1};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    version: V1,
    run: RunId,
    operation: u64,
    attempt: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    id: Identity,
    seq: u64,
    event: Event,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    Running {},
    Heartbeat {
        player: Option<crate::supervisor::dashboard::Player>,
    },
    Paused {
        command: usize,
    },
    Saved {
        value: Value,
    },
    Completed {},
    Failed {
        error: String,
        stopped: bool,
    },
    Cancelled {
        command: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Pause,
    Stop,
}

#[derive(PartialEq)]
enum Phase {
    Starting,
    Running,
    Paused,
    Saved,
    Terminal,
}

pub struct Exchange {
    dir: PathBuf,
    id: Identity,
    commands: Vec<Control>,
    received: u64,
    phase: Phase,
}

impl Exchange {
    pub(super) fn new(archive: &Path, run: RunId, operation: u64) -> Result<Self> {
        let root = std::env::temp_dir().canonicalize()?;
        ensure!(
            !root.starts_with(archive.canonicalize()?),
            "Temporary directory inside archive"
        );
        let attempt = String::from(RunId::new()?);
        let dir = root.join(format!("xbook-ego-{attempt}"));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(Self {
            dir,
            id: Identity {
                version: V1,
                run,
                operation,
                attempt,
            },
            commands: Vec::new(),
            received: 0,
            phase: Phase::Starting,
        })
    }

    pub fn media(&self) -> PathBuf {
        self.dir.join("media")
    }

    pub(super) fn script(&self, name: &str, create: bool, url: &str, action: Value) -> String {
        let request = json!({
            "id":self.id, "dir":self.dir, "name":name, "create":create,
            "url":url, "action":action
        });
        format!(
            "const request = {request};\n{}\n{}",
            super::OWNERSHIP,
            super::SCRIPT
        )
    }

    pub fn send(&mut self, command: Control) -> Result<()> {
        ensure!(
            self.phase != Phase::Terminal
                && matches!(
                    (self.commands.as_slice(), command),
                    ([], _) | ([Control::Pause], Control::Stop)
                ),
            "Invalid browser control transition"
        );
        let seq = self.commands.len() + 1;
        let temp = self.dir.join("command.tmp");
        fs::write(
            &temp,
            serde_json::to_vec(&json!({"id":self.id,"seq":seq,"command":command}))?,
        )?;
        fs::rename(temp, self.dir.join(format!("command-{seq}.json")))?;
        self.commands.push(command);
        Ok(())
    }

    pub fn next_event(&mut self) -> Result<Option<Event>> {
        if self.phase == Phase::Terminal {
            return Ok(None);
        }
        let seq = self.received + 1;
        let bytes = match fs::read(self.dir.join(format!("event-{seq}.json"))) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        let message: Envelope =
            serde_json::from_slice(&bytes).context("Malformed Ego Lite event")?;
        ensure!(
            message.id == self.id && message.seq == seq,
            "Unexpected Ego Lite event"
        );
        match &message.event {
            Event::Running {} if self.phase == Phase::Starting => self.phase = Phase::Running,
            Event::Heartbeat { .. } if matches!(self.phase, Phase::Running | Phase::Paused) => {}
            Event::Paused { command: 1 }
                if matches!(self.phase, Phase::Running | Phase::Saved)
                    && self.commands.first() == Some(&Control::Pause) =>
            {
                self.phase = Phase::Paused;
            }
            Event::Saved { .. } if self.phase == Phase::Running => self.phase = Phase::Saved,
            Event::Completed {} if self.phase == Phase::Saved && self.commands.is_empty() => {
                self.phase = Phase::Terminal;
            }
            Event::Failed { .. } => self.phase = Phase::Terminal,
            Event::Cancelled { command }
                if self.phase != Phase::Starting
                    && self.commands.last() == Some(&Control::Stop)
                    && *command == self.commands.len() =>
            {
                self.phase = Phase::Terminal;
            }
            _ => anyhow::bail!("Unexpected Ego Lite event transition"),
        }
        self.received = seq;
        Ok(Some(message.event))
    }
}

impl Drop for Exchange {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests;
