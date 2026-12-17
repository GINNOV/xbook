use anyhow::{Context, Result, ensure};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use url::{Host, Url};

const SCRIPT: &str = include_str!("ego.mjs");

/// Every browser round, including media retrieval, reuses the initial page.
/// Never attach to a user tab or silently change retrieval providers.
#[derive(Debug, Default)]
pub struct Browser {
    name: Option<String>,
    stopped: bool,
}

fn execute(script: &str) -> Result<()> {
    let mut child = Command::new("ego-browser")
        .arg("nodejs")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Start Ego Lite and put ego-browser on PATH")?;
    let write = child.stdin.take().unwrap().write_all(script.as_bytes());
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "Ego Lite failed. Check browser control and sign-in. {}",
        super::truncate_str(&String::from_utf8_lossy(&output.stderr), 360)
    );
    write?;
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
    let domain = domain.trim_end_matches('.');
    domain.contains('.')
        && ![
            ".localhost",
            ".local",
            ".internal",
            ".lan",
            ".home.arpa",
            ".ts.net",
        ]
        .iter()
        .any(|suffix| domain.ends_with(suffix))
}

impl Browser {
    pub fn read<T: DeserializeOwned>(&mut self, run: &Path, url: &str, action: Value) -> Result<T> {
        ensure!(
            public_url(url),
            "Expected a public HTTP(S) link without credentials or a custom port"
        );
        ensure!(
            !self.stopped,
            "Ego Lite session paused. Check browser control before starting another run."
        );
        let run = fs::canonicalize(run)?;
        let output = run.join("_ego_result.json");
        if output.exists() {
            fs::remove_file(&output)?;
        }
        let create = self.name.is_none();
        let name = self.name.get_or_insert_with(|| {
            format!(
                "XBook {}",
                chrono::Utc::now().timestamp_nanos_opt().unwrap()
            )
        });
        let request =
            json!({"create": create,"name":name,"url":url,"output":output,"action":action});
        let script = format!("const request = {request};\n{SCRIPT}");
        if let Err(e) = execute(&script) {
            self.stopped = true;
            return Err(e);
        }
        let bytes = fs::read(&output).context("Ego Lite did not return a capture")?;
        fs::remove_file(output)?;
        let response: Value = serde_json::from_slice(&bytes)?;
        if let Some(message) = response["error"].as_str() {
            self.stopped = response["stopped"] == true;
            anyhow::bail!("Ego Lite: {message}");
        }
        Ok(serde_json::from_value(response)?)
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
        if let Some(name) = self.name.take()
            && !self.stopped
        {
            execute(&format!(
                "const task = await useTaskSpace({}); await task.finish({{keep: []}});",
                json!(name)
            ))?;
        }
        Ok(())
    }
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
            "https://internal.example.com:8080",
            "https://user:pass@example.org",
            "file:///etc/hosts",
            "javascript:alert(0)",
        ] {
            assert!(!public_url(url), "{url}");
        }
    }
}
