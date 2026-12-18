use super::*;
use crate::{model::v1::RunId, supervisor::Supervisor};
use anyhow::Context;
use serde_json::Value;
use std::{path::PathBuf, process::Command, time::Duration};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Response {
    pub text: String,
    pub tokens: Option<(u64, u64)>,
}

fn usage(value: &Value) -> Option<(u64, u64)> {
    let u = &value["usage"];
    let mut input = u["input_tokens"].as_u64()?;
    for field in ["cache_creation_input_tokens", "cache_read_input_tokens"] {
        input = input.saturating_add(u[field].as_u64().unwrap_or_default());
    }
    Some((input, u["output_tokens"].as_u64()?))
}

pub fn invoke(
    jobs: &mut Supervisor,
    backend: AiBackend,
    model: Option<&str>,
    input: String,
    image: Option<(&Path, Vec<u8>)>,
) -> Result<Response> {
    let dir = std::env::temp_dir().join(format!("xbook-{}", String::from(RunId::new()?)));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir)?;
    let scratch = Scratch(dir);
    let answer = scratch.0.join("answer");
    let mut cmd = Command::new(backend.as_str());
    cmd.current_dir(&scratch.0).env_clear();
    for var in ["PATH", "HOME", "USER", "LANG"] {
        if let Some(value) = std::env::var_os(var) {
            cmd.env(var, value);
        }
    }
    match backend {
        AiBackend::Codex => {
            cmd.args([
                "exec",
                "--ignore-user-config",
                "--ignore-rules",
                "--ephemeral",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--json",
                "-c",
                "web_search=\"disabled\"",
                "-c",
                "mcp_servers={}",
                "-c",
                "project_doc_max_bytes=0",
                "--enable",
                "skip_host_skill_discovery",
                "-o",
            ])
            .arg(&answer);
            for feature in [
                "shell_tool",
                "unified_exec",
                "apps",
                "plugins",
                "multi_agent",
                "view_image",
                "image_generation",
                "computer_use",
                "in_app_browser",
                "browser_use",
                "browser_use_external",
                "hooks",
                "remote_plugin",
                "sleep_tool",
                "skill_mcp_dependency_install",
                "memories",
            ] {
                cmd.args(["--disable", feature]);
            }
            if let Some((path, bytes)) = image {
                let file = scratch
                    .0
                    .join(path.file_name().context("Missing image name")?);
                fs::write(&file, bytes)?;
                cmd.arg("-i").arg(file);
            }
        }
        AiBackend::Claude => {
            cmd.args([
                "-p",
                "--bare",
                "--no-session-persistence",
                "--tools",
                "",
                "--strict-mcp-config",
                "--mcp-config",
                "{\"mcpServers\":{}}",
                "--disable-slash-commands",
                "--output-format",
                "json",
            ]);
            if let Some(key) = std::env::var_os("ANTHROPIC_API_KEY") {
                cmd.env("ANTHROPIC_API_KEY", key);
            }
        }
        AiBackend::Gemini => anyhow::bail!("Unsupported tool permissions"),
    }
    if let Some(model) = model {
        cmd.args(["--model", model]);
    }
    if backend == AiBackend::Codex {
        cmd.arg("-");
    }
    let out = jobs.execute(&mut cmd, input, Duration::from_secs(300), None)?;
    ensure!(
        out.status.success(),
        "{} CLI failed ({})",
        backend.as_str(),
        out.status
    );
    // Never use the CLI event stream or diagnostics as a model answer.
    let (text, tokens) = if backend == AiBackend::Codex {
        let tokens = out
            .stdout
            .split(|b| *b == b'\n')
            .rev()
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
            .find(|event| event["type"] == "turn.completed")
            .and_then(|event| usage(&event));
        ensure!(
            answer
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 65536),
            "Missing or oversized Codex answer"
        );
        (fs::read_to_string(answer)?, tokens)
    } else {
        let response: Value =
            serde_json::from_slice(&out.stdout).context("Invalid Claude response")?;
        ensure!(response["is_error"] == false, "Claude request failed");
        (
            response["result"]
                .as_str()
                .context("Missing Claude result")?
                .to_owned(),
            usage(&response),
        )
    };
    ensure!(
        !text.trim().is_empty() && text.len() <= 65536,
        "Empty or oversized model answer"
    );
    Ok(Response {
        text: text.trim().into(),
        tokens,
    })
}
