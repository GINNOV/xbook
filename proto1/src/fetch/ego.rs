pub mod exchange;

use crate::supervisor::{Cancel, Supervisor};
use anyhow::{Context, Result, ensure};
use exchange::{Control, Event, Exchange};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use url::{Host, Url};

const SCRIPT: &str = concat!(
    include_str!("destination.mjs"),
    "\n",
    include_str!("ego.mjs")
);

const OWNERSHIP: &str = include_str!("ego/ownership.mjs");

#[derive(serde::Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SpaceAction {
    Check,
    Replace,
    Finish,
}

#[derive(PartialEq)]
pub enum Space {
    Owned,
    Missing,
}

pub struct Round {
    exchange: Exchange,
    saved: Option<Value>,
    completed: bool,
    failure: Option<(String, bool)>,
    sent: Option<Control>,
    pub cancelled: bool,
}

impl Round {
    fn new(exchange: Exchange) -> Self {
        Self {
            exchange,
            saved: None,
            completed: false,
            failure: None,
            sent: None,
            cancelled: false,
        }
    }

    pub fn terminal(&self) -> bool {
        self.failure.is_some() || self.completed || self.cancelled
    }

    pub fn poll(
        &mut self,
        cancel: Cancel,
        observation: &mut Option<crate::supervisor::dashboard::Player>,
    ) -> Result<()> {
        if self.terminal() {
            return Ok(());
        }
        let command = match cancel {
            Cancel::Pause if self.sent.is_none() => Some(Control::Pause),
            Cancel::Stop if self.sent != Some(Control::Stop) => Some(Control::Stop),
            _ => None,
        };
        if let Some(command) = command {
            self.exchange.send(command)?;
            self.sent = Some(command);
        }
        // Bound each turn so even a stream of heartbeats cannot starve stop.
        for _ in 0..64 {
            let Some(event) = self.exchange.next_event()? else {
                break;
            };
            match event {
                Event::Paused { .. } => {
                    eprintln!("Pause acknowledged");
                    // v1 has no resume command. Retire this attempt cooperatively.
                    if self.sent != Some(Control::Stop) {
                        self.exchange.send(Control::Stop)?;
                        self.sent = Some(Control::Stop);
                    }
                }
                Event::Saved { value } => self.saved = Some(value),
                Event::Completed {} => self.completed = true,
                Event::Failed { error, stopped } => self.failure = Some((error, stopped)),
                Event::Cancelled { .. } => self.cancelled = true,
                Event::Heartbeat {
                    player: Some(player),
                } => *observation = Some(player),
                Event::Running {} | Event::Heartbeat { .. } => {}
            }
        }
        Ok(())
    }
}

fn ego() -> Command {
    let mut cmd = Command::new("ego-browser");
    cmd.arg("nodejs");
    cmd
}

pub fn public_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return false;
    }
    // Evidence (including OCR and comments) must not point the signed-in browser
    // at literal IP addresses, machine names or local service domains.
    let Some(Host::Domain(domain)) = url.host() else {
        return false;
    };

    domain.contains('.')
        && domain.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && ![
            ".localhost",
            ".local",
            ".internal",
            ".lan",
            ".home",
            ".arpa",
            ".onion",
            ".invalid",
            ".test",
            ".ts.net",
        ]
        .iter()
        .any(|suffix| domain.ends_with(suffix) || domain == &suffix[1..])
}

impl Supervisor {
    fn space_name(&self) -> String {
        format!("XBook {}", String::from(self.progress().run))
    }

    pub fn read<T: DeserializeOwned>(&mut self, run: &Path, url: &str, action: Value) -> Result<T> {
        let (response, _) = self.capture(run, url, action)?;
        Ok(response)
    }

    pub(super) fn capture<T: DeserializeOwned>(
        &mut self,
        run: &Path,
        url: &str,
        mut action: Value,
    ) -> Result<(T, Exchange)> {
        ensure!(
            public_url(url),
            "Expected a public HTTP(S) link without credentials or a custom port"
        );
        let operation = self.dispatch()?;
        let exchange = Exchange::new(run, self.progress().run, operation)?;
        if action["type"] == "image" || action["type"] == "frame" {
            action["path"] = json!(exchange.media());
        }
        let create = !self.progress().space;
        if action["type"] == "frame"
            && let Some(seconds) = action["seconds"].as_u64()
        {
            self.target(seconds);
        }
        let script = exchange.script(&self.space_name(), create, url, action);
        let mut round = Round::new(exchange);
        if create {
            self.set_space(true)?;
        }
        let result = self.execute(
            &mut ego(),
            script,
            Duration::from_secs(120),
            Some(&mut round),
        );
        let exited = match result {
            Ok(out) => out.status.success(),
            Err(err) if self.cancel != Cancel::Active => return Err(err),
            Err(_) => false,
        };
        if let Some((error, stopped)) = round.failure {
            // Only known gaps from a clean exit may continue. Never echo
            // arbitrary event text, including details appended to a code.
            if exited && !stopped {
                if error == "unavailable: temporary" {
                    anyhow::bail!("Ego Lite: unavailable: temporary");
                }
                let code = error.split(':').next().unwrap_or_default();
                if matches!(
                    code,
                    "unsupported" | "unavailable" | "wrong_source" | "no_primary" | "invalid_media"
                ) {
                    anyhow::bail!("Ego Lite: {code}");
                }
            }
            return Err(self.halt_browser(&error));
        }
        if !exited || !round.completed {
            return Err(self.halt_browser("unverified_capture"));
        }
        let response = round
            .saved
            .and_then(|value| serde_json::from_value(value).ok())
            .ok_or_else(|| self.halt_browser("unverified_capture"))?;
        self.gate()?;
        Ok((response, round.exchange))
    }

    pub fn image(&mut self, url: &str, dest: &Path) -> Result<usize> {
        let assets = fs::canonicalize(dest.parent().context("missing assets directory")?)?;
        let path = assets.join(dest.file_name().context("missing filename")?);
        let run = assets.parent().context("missing run directory")?;
        let (bytes, exchange) = self.capture(run, url, json!({"type":"image"}))?;
        fs::copy(exchange.media(), &path)?;
        let valid = image::ImageReader::open(&path)?
            .with_guessed_format()?
            .into_dimensions();
        if valid.is_err() {
            fs::remove_file(path)?;
            anyhow::bail!("Browser returned an unsupported image");
        }
        Ok(bytes)
    }

    pub fn verify_space(&mut self, run: &Path, action: SpaceAction) -> Result<Space> {
        if !self.progress().space {
            return Ok(Space::Owned);
        }
        let operation = self.dispatch()?;
        let mut round = Round::new(Exchange::new(run, self.progress().run, operation)?);
        let receipt = round.exchange.media();
        let script = ownership_script(&self.space_name(), &action, &receipt);
        let result = self.execute(
            &mut ego(),
            script,
            Duration::from_secs(10),
            Some(&mut round),
        );
        self.persist()?;
        if !result.is_ok_and(|out| out.status.success()) {
            self.cancel = Cancel::Halt;
            anyhow::bail!("Ego Lite unavailable or interrupted. Browser ownership unconfirmed");
        }
        match fs::read(receipt).ok().as_deref() {
            Some(b"owned") => {
                if action == SpaceAction::Finish {
                    self.set_space(false)?;
                }
                Ok(Space::Owned)
            }
            Some(b"missing") if action == SpaceAction::Check => Ok(Space::Missing),
            other => {
                self.cancel = Cancel::Halt;
                anyhow::bail!(match other {
                    Some(b"ownership") =>
                        "Browser or page ownership lost. Leave reader pages untouched",
                    Some(b"access") => "Ego Lite requires sign-in or consent. Recovery stopped",
                    _ => "Browser ownership or completion unconfirmed. No further actions",
                })
            }
        }
    }
}

fn ownership_script(name: &str, action: &SpaceAction, receipt: &Path) -> String {
    format!(
        "{OWNERSHIP}\nawait checkSpace({}, {}, {});",
        json!(name),
        json!(action),
        json!(receipt)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricts_browser_targets() {
        assert!(public_url("https://docs.example.org/page?param=value"));
        for url in [
            "https://127.0.0.1",
            "http://[::1]",
            "https://localhost",
            "https://server.local",
            "https://ts.net",
            "https://foo.internal.",
            "http://0177.1",
            "https://site..org",
            "https://node.home.arpa",
            "https://internal.example.com:8080",
            "https://user:pass@example.org",
            "file:///etc/hosts",
            "javascript:alert(0)",
        ] {
            assert!(!public_url(url), "{url}");
        }
    }
}
