use crate::model::{DebugEntry, RunState};
use anyhow::Result;
use chrono::Utc;
use std::fs;

/// Append a structured trace entry to memory and immediately flush `<link_id>_debug.md`.
/// Writing incrementally guarantees that even aborted or failing runs stay debuggable.
pub fn log_debug(state: &mut RunState, stage: &str, title: &str, body: impl Into<String>) {
    let entry = DebugEntry {
        timestamp: Utc::now(),
        stage: stage.to_string(),
        title: title.to_string(),
        body: body.into(),
    };
    state.debug_entries.push(entry);
    let _ = flush_debug_file(state);
}

pub fn flush_debug_file(state: &RunState) -> Result<()> {
    fs::create_dir_all(&state.run_dir)?;
    let path = state.artifact_path("debug");

    let mut out = String::new();
    out.push_str(&format!("# Debug Trace — `{}`\n\n", state.link_id));
    out.push_str("## Run Configuration\n\n");
    out.push_str(&format!("- **Input:** `{}`\n", state.input));
    out.push_str(&format!("- **Detected Kind:** `{}`\n", state.kind.as_str()));
    out.push_str(&format!("- **AI Backend:** `{}`\n", state.backend.as_str()));
    out.push_str(&format!("- **Profile:** {:?}\n", state.budget.profile));
    out.push_str(&format!(
        "- **Budgets:** max_comments={}, max_links={}, max_depth={}, max_frames={}, analysis_bytes={}\n",
        state.budget.max_comments,
        state.budget.max_links,
        state.budget.profile.limits().depth,
        state.budget.max_frames,
        state.budget.analysis_bytes
    ));
    if !state.extra_urls.is_empty() {
        out.push_str(&format!(
            "- **Extra URLs:** {}\n",
            state.extra_urls.join(", ")
        ));
    }
    out.push('\n');

    out.push_str("## Stage Status\n\n");
    out.push_str("| # | Stage | Status |\n|---|---|---|\n");
    for (stage, status) in &state.stages {
        out.push_str(&format!(
            "| {} | {} | {} {} |\n",
            stage.number(),
            stage.label(),
            status.symbol(),
            status.detail().replace('|', "/")
        ));
    }
    out.push('\n');

    out.push_str("## Chronological Decision Log\n\n");
    for (idx, entry) in state.debug_entries.iter().enumerate() {
        out.push_str(&format!(
            "### {}. [{}] {} — {}\n\n",
            idx + 1,
            entry.timestamp.format("%H:%M:%S UTC"),
            entry.stage,
            entry.title
        ));
        out.push_str(entry.body.trim());
        out.push_str("\n\n");
    }

    fs::write(path, out)?;
    Ok(())
}
