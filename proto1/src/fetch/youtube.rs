use super::{dedup_candidates, extract_urls_from_text};
use crate::debug_log::log_debug;
use crate::evidence::comments::{Conversation, Role, Status};
use crate::model::{RunState, extract_youtube_id, format_timestamp};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
struct Comment {
    author: String,
    text: String,
    likes: Option<String>,
    pinned: bool,
    url: Option<String>,
}

#[derive(Deserialize)]
struct Video {
    #[serde(default)]
    missing_intervals: Vec<String>,
    #[serde(default)]
    hidden_description: bool,
    comments_status: Option<Status>,
    transcript_language: Option<String>,
    title: String,
    channel: String,
    date: Option<String>,
    views: Option<String>,
    likes: Option<String>,
    duration: Option<u64>,
    thumbnail: Option<String>,
    description: String,
    transcript: Vec<String>,
    comments: Vec<Comment>,
}

pub struct YouTubeIngestSummary {
    pub comment_count: usize,
    pub transcript_lines: usize,
    pub candidate_url_count: usize,
}

fn video_id(state: &RunState) -> Result<String> {
    extract_youtube_id(&state.input).context("Expected a YouTube video link")
}

pub fn retry_captions(state: &mut RunState) -> Result<Vec<String>> {
    let id = video_id(state)?;
    state.jobs.read(
        &state.run_dir,
        &format!("https://www.youtube.com/watch?v={id}"),
        json!({"type":"youtube","id":id,"limit":0,"captionsOnly":true}),
    )
}

pub fn ingest_youtube(state: &mut RunState) -> Result<YouTubeIngestSummary> {
    let id = video_id(state)?;
    let url = format!("https://www.youtube.com/watch?v={id}");
    let video: Video = state.jobs.read(
        &state.run_dir,
        &url,
        json!({"type":"youtube","id":id,"limit":state.budget.max_comments}),
    )?;
    state.title = Some(video.title.clone());
    state.author = Some(video.channel.clone());
    state.duration_sec = video.duration;
    let mut meta = format!(
        "# {}\n\n- Source: {url}\n- Channel: {}\n- Captured in Ego Lite on {}\n",
        video.title,
        video.channel,
        chrono::Utc::now().date_naive()
    );
    for (name, value) in [
        ("Published", video.date),
        ("Duration", video.duration.map(format_timestamp)),
        ("Views", video.views),
        ("Likes", video.likes),
    ] {
        if let Some(value) = value {
            meta.push_str(&format!("- {name}: {value}\n"));
        }
    }
    if let Some(thumb) = video.thumbnail {
        let path = state.assets_dir.join("thumbnail.jpg");
        match state.jobs.image(&thumb, &path) {
            Ok(_) => meta.push_str("- Video thumbnail: assets/thumbnail.jpg\n"),
            Err(e) => log_debug(state, "Ego Lite", "Thumbnail unavailable", e.to_string()),
        }
    }
    use crate::evidence::Gap;
    if let Some(language) = video.transcript_language {
        meta.push_str(&format!("- Transcript language: {language}\n"));
    }
    let gaps = &mut state.capture_gaps;
    if video.transcript.is_empty() {
        gaps.push(Gap::MissingCaptions);
    }
    if video.hidden_description {
        gaps.push(Gap::HiddenSection("Description".into()));
    }
    if video.description.is_empty() {
        gaps.push(Gap::Unavailable("Description".into()));
    }
    gaps.extend(
        video
            .missing_intervals
            .into_iter()
            .map(Gap::MissingInterval),
    );
    let status = if state.budget.max_comments == 0 {
        Status::Disabled
    } else if video.comments.is_empty() {
        video.comments_status.unwrap_or(Status::Unavailable)
    } else {
        Status::Collected
    };
    match status {
        Status::Disabled => gaps.push(Gap::CommentsDisabled),
        Status::Unavailable => gaps.push(Gap::Unavailable("No visible comments".into())),
        Status::Empty => (),
        Status::Collected => gaps.push(Gap::ExtractionLimit(format!(
            "{} visible top-level comments only",
            video.comments.len()
        ))),
    }
    state.conversation = Some(Conversation::new(
        status,
        "YouTube top-level comments in display order",
    ));
    fs::write(state.artifact_path("metadata"), meta)?;
    save_evidence(
        state,
        &video.description,
        &video.transcript,
        &video.comments,
    )
}

fn save_evidence(
    state: &mut RunState,
    description: &str,
    transcript: &[String],
    comments: &[Comment],
) -> Result<YouTubeIngestSummary> {
    let desc = if description.is_empty() {
        "No description visible."
    } else {
        description
    };
    fs::write(
        state.artifact_path("description"),
        format!("# Creator description\n\n{desc}\n"),
    )?;
    let text = if transcript.is_empty() {
        "Transcript unavailable in the YouTube player.".into()
    } else {
        transcript.join("\n\n")
    };
    fs::write(
        state.artifact_path("transcript"),
        format!("# Transcript\n\n{text}\n"),
    )?;

    let mut leads = extract_urls_from_text(description, "Description");
    let limit = state.budget.max_comments;
    let count = comments.len().min(limit);
    let mut md = format!(
        "# Top comments\n\nCaptured {count} of up to {limit} in YouTube display order.\n\n"
    );
    let conversation = state
        .conversation
        .as_mut()
        .context("Missing comment capture")?;
    for (i, c) in comments.iter().take(limit).enumerate() {
        let id = c
            .url
            .as_deref()
            .and_then(|u| url::Url::parse(u).ok())
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == "lc")
                    .map(|(_, v)| v.into_owned())
            })
            .filter(|id| {
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            })
            .unwrap_or_else(|| format!("local:{}", i + 1));
        conversation.record("comments", md.len(), id, Role::Comment, c.author.clone());
        let tag = format!("Comment {}", c.author);
        let pin = if c.pinned { " · pinned" } else { "" };
        let likes = c
            .likes
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| format!(" · {s} likes"))
            .unwrap_or_default();
        let link = c
            .url
            .as_ref()
            .map(|u| format!(" · [source]({u})"))
            .unwrap_or_default();
        md.push_str(&format!(
            "## {}. {}{pin}{likes}{link}\n\n{}\n\n",
            i + 1,
            c.author,
            c.text
        ));
        leads.extend(extract_urls_from_text(&c.text, &tag));
    }
    fs::write(state.artifact_path("comments"), md)?;
    leads.retain(|c| extract_youtube_id(&c.url) != extract_youtube_id(&state.input));
    state.candidates = dedup_candidates(leads);
    let n = transcript.len();
    log_debug(
        state,
        "Ego Lite",
        "YouTube capture",
        format!(
            "{n} transcript segments, {count}/{limit} comments, {} links. Description {}.",
            state.candidates.len(),
            if description.is_empty() {
                "unavailable"
            } else {
                "captured"
            }
        ),
    );
    Ok(YouTubeIngestSummary {
        comment_count: count,
        transcript_lines: n,
        candidate_url_count: state.candidates.len(),
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameStatus {
    Captured,
    Stalled,
    AdTimeout,
    Exhausted,
    Unavailable,
}

#[derive(Deserialize)]
struct FrameResult {
    status: FrameStatus,
    wait_ms: u64,
    actual: Option<f64>,
}

pub fn extract_youtube_frame(
    state: &mut RunState,
    seconds: u64,
    path: &Path,
    reserved: Duration,
) -> Result<(FrameStatus, Option<f64>)> {
    let id = video_id(state)?;
    let url = format!("https://www.youtube.com/watch?v={id}");
    let start = Instant::now();
    let result = state.jobs.capture::<FrameResult>(
        &state.run_dir,
        &url,
        json!({"type":"frame","id":id,"seconds":seconds,"duration":state.duration_sec,"recoveryMs":reserved.as_millis()}),
    );
    // Failed or cancelled children cannot provide a trusted wait receipt.
    let spent = match &result {
        Ok((frame, _)) => Duration::from_millis(frame.wait_ms),
        Err(_) => start.elapsed(),
    };
    state.jobs.settle_frame(reserved, spent)?;
    let (frame, exchange) = result?;
    anyhow::ensure!(spent <= reserved, "Invalid recovery duration");
    if matches!(frame.status, FrameStatus::Captured) {
        let actual = frame.actual.context("Missing frame time")?;
        anyhow::ensure!(
            actual >= 0.0 && (actual - seconds as f64).abs() <= 0.5,
            "Wrong frame time"
        );
        state.jobs.gate()?;
        fs::copy(exchange.media(), path)?;
    }
    let actual = frame
        .actual
        .map_or_else(|| "unknown".into(), |t| format!("{t:.2}s"));
    log_debug(
        state,
        "Ego Lite",
        "Frame attempt",
        format!(
            "Target {seconds}s, actual {actual}, {:?}, recovery {}ms",
            frame.status, frame.wait_ms
        ),
    );
    Ok((frame.status, frame.actual))
}
