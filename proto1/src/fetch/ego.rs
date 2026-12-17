pub mod exchange;

use crate::model::v1::RunId;
use anyhow::{Context, Result, ensure};
use exchange::{Event, Exchange};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use url::{Host, Url};

const SCRIPT: &str = concat!(
    include_str!("destination.mjs"),
    "\n",
    include_str!("ego.mjs")
);

/// Every browser round, including media retrieval, reuses the initial page.
/// Never attach to a user tab or silently change retrieval providers.
#[derive(Debug, Default)]
pub struct Browser {
    run_id: Option<RunId>,
    operation: u64,
    stopped: bool,
}

fn start(command: &mut Command, script: &str) -> Result<Child> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Start Ego Lite and put ego-browser on PATH")?;
    let write = child.stdin.take().unwrap().write_all(script.as_bytes());
    if let Err(error) = write {
        let _ = child.wait_with_output();
        return Err(error.into());
    }
    Ok(child)
}

fn launch(script: &str) -> Result<Child> {
    start(Command::new("ego-browser").arg("nodejs"), script)
}

fn wait(child: Child) -> Result<()> {
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "Ego Lite failed. Check browser control and sign-in. {}",
        super::truncate_str(&String::from_utf8_lossy(&output.stderr), 360)
    );

    Ok(())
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

impl Browser {
    /// Returns after stdin closes. Keep the exchange alive until child exit.
    pub fn begin(&mut self, run: &Path, url: &str, mut action: Value) -> Result<(Child, Exchange)> {
        ensure!(
            public_url(url),
            "Expected a public HTTP(S) link without credentials or a custom port"
        );
        ensure!(
            !self.stopped,
            "Ego Lite session paused. Check browser control before starting another run."
        );
        let create = self.run_id.is_none();
        let run_id = match self.run_id {
            Some(id) => id,
            None => RunId::new()?,
        };
        self.operation += 1;
        let exchange = Exchange::new(run, run_id, self.operation)?;
        // A cancelled or superseded child can only write its own private media.
        if action["path"].is_string() {
            action["path"] = json!(exchange.media());
        }
        let name = format!("XBook {}", String::from(run_id));
        let script = exchange.script(&name, create, url, action);
        self.run_id = Some(run_id);
        self.stopped = true;
        Ok((launch(&script)?, exchange))
    }

    pub fn read<T: DeserializeOwned>(&mut self, run: &Path, url: &str, action: Value) -> Result<T> {
        let destination = action["path"].as_str().map(std::path::PathBuf::from);
        let (child, mut exchange) = self.begin(run, url, action)?;
        wait(child)?;
        let mut saved = None;
        while let Some(event) = exchange.next_event()? {
            match event {
                Event::Saved { value } => saved = Some(value),
                Event::Completed {} => {
                    self.stopped = false;
                    let response = serde_json::from_value(saved.context("Missing capture")?)?;
                    if let Some(path) = destination {
                        fs::copy(exchange.media(), path)?;
                    }
                    return Ok(response);
                }
                Event::Cancelled { .. } => anyhow::bail!("Ego Lite: cancelled"),
                Event::Failed { error, stopped } => {
                    self.stopped = stopped;
                    anyhow::bail!("Ego Lite: {error}");
                }
                _ => {}
            }
        }
        anyhow::bail!("Ego Lite exited without a terminal event")
    }

    pub fn image(&mut self, url: &str, dest: &Path) -> Result<usize> {
        let assets = fs::canonicalize(dest.parent().context("missing assets directory")?)?;
        let path = assets.join(dest.file_name().context("missing filename")?);
        let run = assets.parent().context("missing run directory")?;
        let bytes = self.read(run, url, json!({"type":"image","path":path}))?;
        let valid = image::ImageReader::open(&path)?
            .with_guessed_format()?
            .into_dimensions();
        if valid.is_err() {
            fs::remove_file(path)?;
            anyhow::bail!("Browser returned an unsupported image");
        }
        Ok(bytes)
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    pub fn finish(&mut self) -> Result<()> {
        if let Some(id) = self.run_id.take()
            && !self.stopped
        {
            finish_space(&format!("XBook {}", String::from(id)))?;
        }
        Ok(())
    }
}

fn finish_space(name: &str) -> Result<()> {
    wait(launch(&format!(
        "const task = await useTaskSpace({}); await task.finish({{keep: []}});",
        json!(name)
    ))?)
}

impl Drop for Browser {
    fn drop(&mut self) {
        if let Err(e) = self.finish() {
            eprintln!("Could not finish Ego Lite session: {e}");
        }
    }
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
