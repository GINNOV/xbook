use crate::debug_log::log_debug;
use crate::fetch::{dedup_candidates, download_binary, extract_urls_from_text, http_client};
use crate::model::{format_timestamp, RunState};
use anyhow::{Context, Result};
use regex::Regex;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct YouTubeIngestSummary {
    pub title: String,
    pub channel: String,
    pub duration_sec: u64,
    pub comment_count: usize,
    pub transcript_lines: usize,
    pub chapter_count: usize,
    pub candidate_url_count: usize,
}

pub fn ingest_youtube(state: &mut RunState) -> Result<YouTubeIngestSummary> {
    fs::create_dir_all(&state.assets_dir)?;

    let max_comments = state.budget.max_comments;
    let extractor_arg = format!(
        "youtube:max_comments={},{},0,0;comment_sort=top",
        max_comments, max_comments
    );

    log_debug(
        state,
        "Stage 1: Ingest",
        "Fetching YouTube metadata, description, and top comments via yt-dlp",
        format!(
            "Command: `yt-dlp --dump-single-json --skip-download --no-warnings --write-comments --extractor-args \"{}\" \"{}\"`",
            extractor_arg, state.input
        ),
    );

    let output = Command::new("yt-dlp")
        .args([
            "--dump-single-json",
            "--skip-download",
            "--no-warnings",
            "--write-comments",
            "--extractor-args",
            &extractor_arg,
            &state.input,
        ])
        .output()
        .context("failed to execute yt-dlp — is it installed in PATH?")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("yt-dlp metadata fetch failed: {}", stderr.trim());
    }

    let json_str = String::from_utf8_lossy(&output.stdout);
    let data: Value =
        serde_json::from_str(&json_str).context("failed to parse yt-dlp JSON output")?;

    let title = data["title"].as_str().unwrap_or("Untitled Video").to_string();
    let channel = data["channel"]
        .as_str()
        .or_else(|| data["uploader"].as_str())
        .unwrap_or("Unknown Channel")
        .to_string();
    let upload_date = data["upload_date"].as_str().unwrap_or("unknown");
    let duration_sec = data["duration"].as_u64().unwrap_or(0);
    let view_count = data["view_count"].as_u64().unwrap_or(0);
    let like_count = data["like_count"].as_u64().unwrap_or(0);
    let webpage_url = data["webpage_url"].as_str().unwrap_or(&state.input);
    let description = data["description"].as_str().unwrap_or("");
    let thumbnail_url = data["thumbnail"].as_str();

    state.title = Some(title.clone());
    state.author = Some(channel.clone());
    state.duration_sec = Some(duration_sec);

    // Download thumbnail as a reference asset
    let mut thumb_note = "not downloaded".to_string();
    if let Some(turl) = thumbnail_url {
        if let Ok(client) = http_client() {
            let thumb_path = state.assets_dir.join("thumbnail.jpg");
            if let Ok(bytes) = download_binary(&client, turl, &thumb_path, 10_000_000) {
                thumb_note = format!("assets/thumbnail.jpg ({} bytes)", bytes);
            }
        }
    }

    // Parse chapters
    let mut chapters: Vec<(u64, String)> = Vec::new();
    if let Some(arr) = data["chapters"].as_array() {
        for ch in arr {
            let start = ch["start_time"].as_f64().unwrap_or(0.0) as u64;
            let ch_title = ch["title"].as_str().unwrap_or("").trim().to_string();
            if !ch_title.is_empty() {
                chapters.push((start, ch_title));
            }
        }
    }

    // Parse tags
    let tags: Vec<String> = data["tags"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .take(20)
                .collect()
        })
        .unwrap_or_default();

    // 1. Write <link_id>_metadata.md
    let mut meta_md = String::new();
    meta_md.push_str(&format!("# Metadata — `{}`\n\n", state.link_id));
    meta_md.push_str(&format!("- **Source URL:** {}\n", webpage_url));
    meta_md.push_str(&format!(
        "- **Captured At:** {}\n",
        chrono::Utc::now().format("%Y-%m-%d")
    ));
    meta_md.push_str(&format!("- **Type:** YouTube Video\n"));
    meta_md.push_str(&format!("- **Title:** {}\n", title));
    meta_md.push_str(&format!("- **Channel:** {}\n", channel));
    meta_md.push_str(&format!("- **Upload Date:** {}\n", upload_date));
    meta_md.push_str(&format!(
        "- **Duration:** {} ({}s)\n",
        format_timestamp(duration_sec),
        duration_sec
    ));
    meta_md.push_str(&format!("- **Views:** {}\n", view_count));
    meta_md.push_str(&format!("- **Likes:** {}\n", like_count));
    meta_md.push_str(&format!("- **Thumbnail:** {}\n", thumb_note));
    if !tags.is_empty() {
        meta_md.push_str(&format!("- **Tags:** {}\n", tags.join(", ")));
    }
    if !chapters.is_empty() {
        meta_md.push_str("\n## Chapters\n\n| Timestamp | Seconds | Chapter |\n|---|---|---|\n");
        for (sec, ch_title) in &chapters {
            meta_md.push_str(&format!(
                "| `[{}]` | {} | {} |\n",
                format_timestamp(*sec),
                sec,
                ch_title.replace('|', "/")
            ));
        }
    }
    fs::write(state.artifact_path("metadata"), meta_md)?;

    // 2. Write <link_id>_description.md + collect candidate URLs
    let desc_urls = extract_urls_from_text(description, "Desc");
    let mut desc_md = String::new();
    desc_md.push_str(&format!("# Creator Description — `{}`\n\n", state.link_id));
    desc_md.push_str("## Raw Description\n\n");
    if description.trim().is_empty() {
        desc_md.push_str("_(No description provided by creator.)_\n");
    } else {
        desc_md.push_str(description);
        desc_md.push('\n');
    }
    desc_md.push_str("\n## Extracted Links from Description\n\n");
    if desc_urls.is_empty() {
        desc_md.push_str("_(No URLs found in description.)_\n");
    } else {
        for u in &desc_urls {
            desc_md.push_str(&format!("- `{}` — {}\n", u.url, u.context));
        }
    }
    fs::write(state.artifact_path("description"), desc_md)?;

    // 3. Write <link_id>_comments.md (top 30) + collect URLs in comments
    let mut comment_urls = Vec::new();
    let mut comments_md = String::new();
    comments_md.push_str(&format!(
        "# Top Comments (cap: {}) — `{}`\n\n",
        max_comments, state.link_id
    ));
    let mut comment_count = 0usize;
    if let Some(comments) = data["comments"].as_array() {
        // Prefer pinned / uploader comments first, then sort by like_count desc
        let mut sorted: Vec<&Value> = comments.iter().collect();
        sorted.sort_by(|a, b| {
            let a_pin = a["is_pinned"].as_bool().unwrap_or(false);
            let b_pin = b["is_pinned"].as_bool().unwrap_or(false);
            let a_up = a["author_is_uploader"].as_bool().unwrap_or(false);
            let b_up = b["author_is_uploader"].as_bool().unwrap_or(false);
            let a_likes = a["like_count"].as_i64().unwrap_or(0);
            let b_likes = b["like_count"].as_i64().unwrap_or(0);
            b_pin
                .cmp(&a_pin)
                .then(b_up.cmp(&a_up))
                .then(b_likes.cmp(&a_likes))
        });

        for (idx, c) in sorted.into_iter().take(max_comments).enumerate() {
            let author = c["author"].as_str().unwrap_or("anonymous");
            let likes = c["like_count"].as_i64().unwrap_or(0);
            let pinned = c["is_pinned"].as_bool().unwrap_or(false);
            let uploader = c["author_is_uploader"].as_bool().unwrap_or(false);
            let text = c["text"].as_str().unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            comment_count += 1;
            let mut badges = Vec::new();
            if pinned {
                badges.push("PINNED");
            }
            if uploader {
                badges.push("CREATOR");
            }
            let badge_str = if badges.is_empty() {
                String::new()
            } else {
                format!(" [{}]", badges.join(", "))
            };
            comments_md.push_str(&format!(
                "### {}. {}{} ({} likes)\n\n{}\n\n",
                idx + 1,
                author,
                badge_str,
                likes,
                text
            ));
            let tag = format!("Comment {}", author);
            comment_urls.extend(extract_urls_from_text(text, &tag));
        }
    }
    if comment_count == 0 {
        comments_md.push_str("_(No comments available or comments are disabled on this video.)_\n");
    }
    fs::write(state.artifact_path("comments"), comments_md)?;

    // 4. Fetch & parse transcript
    let (transcript_md, transcript_lines, sub_note) =
        fetch_youtube_transcript(&state.input, &state.run_dir, &state.link_id, &chapters)?;
    fs::write(state.artifact_path("transcript"), transcript_md)?;

    // Combine candidate URLs
    let mut all_urls = Vec::new();
    all_urls.extend(desc_urls);
    all_urls.extend(comment_urls);
    state.candidates = dedup_candidates(all_urls);

    log_debug(
        state,
        "Stage 1: Ingest",
        "YouTube ingestion complete",
        format!(
            "- Title: **{}**\n- Channel: **{}**\n- Duration: `{}`\n- Chapters: {}\n- Comments captured: {}\n- Transcript: {} ({} timestamped blocks)\n- Candidate URLs discovered: {}",
            title,
            channel,
            format_timestamp(duration_sec),
            chapters.len(),
            comment_count,
            sub_note,
            transcript_lines,
            state.candidates.len()
        ),
    );

    Ok(YouTubeIngestSummary {
        title,
        channel,
        duration_sec,
        comment_count,
        transcript_lines,
        chapter_count: chapters.len(),
        candidate_url_count: state.candidates.len(),
    })
}

fn fetch_youtube_transcript(
    url: &str,
    run_dir: &Path,
    link_id: &str,
    chapters: &[(u64, String)],
) -> Result<(String, usize, String)> {
    let tmp_dir = run_dir.join("_subs_tmp");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)?;

    let out_template = tmp_dir.join("sub").to_string_lossy().to_string();

    // Try English manual/auto subs first
    let _ = Command::new("yt-dlp")
        .args([
            "--skip-download",
            "--no-warnings",
            "--write-subs",
            "--write-auto-subs",
            "--sub-langs",
            "en.*,en",
            "--sub-format",
            "json3/vtt/srt",
            "-o",
            &out_template,
            url,
        ])
        .output();

    let mut sub_file = find_best_sub_file(&tmp_dir);

    // Fallback: try any available language if English wasn't present
    if sub_file.is_none() {
        let _ = Command::new("yt-dlp")
            .args([
                "--skip-download",
                "--no-warnings",
                "--write-subs",
                "--write-auto-subs",
                "--sub-langs",
                "it.*,es.*,fr.*,de.*,all",
                "--sub-format",
                "json3/vtt/srt",
                "-o",
                &out_template,
                url,
            ])
            .output();
        sub_file = find_best_sub_file(&tmp_dir);
    }

    let mut md = String::new();
    md.push_str(&format!("# Transcript — `{}`\n\n", link_id));

    let (segments, sub_note) = match sub_file {
        Some(path) => {
            let fname = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let raw = fs::read_to_string(&path).unwrap_or_default();
            let segs = if fname.ends_with(".json3") {
                parse_json3_transcript(&raw)
            } else {
                parse_vtt_or_srt_transcript(&raw)
            };
            (segs, format!("parsed `{}`", fname))
        }
        None => (Vec::new(), "no captions/subtitles available".to_string()),
    };

    let _ = fs::remove_dir_all(&tmp_dir);

    if segments.is_empty() {
        md.push_str("_(No subtitles or auto-captions were available for this video.)_\n");
        return Ok((md, 0, sub_note));
    }

    // Group segments into ~15s readable blocks and interleave chapter headers
    let grouped = group_segments(&segments, 15);
    let mut next_chapter_idx = 0usize;

    for (sec, text) in &grouped {
        while next_chapter_idx < chapters.len() && chapters[next_chapter_idx].0 <= *sec {
            let (ch_sec, ch_title) = &chapters[next_chapter_idx];
            md.push_str(&format!(
                "\n## [{}] {}\n\n",
                format_timestamp(*ch_sec),
                ch_title
            ));
            next_chapter_idx += 1;
        }
        md.push_str(&format!("- `[{}]` {}\n", format_timestamp(*sec), text));
    }

    Ok((md, grouped.len(), sub_note))
}

fn find_best_sub_file(dir: &Path) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();

    // Prefer json3 > vtt > srt, and en > others
    files.sort_by_key(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let lang_rank = if name.contains(".en.") || name.contains(".en-") {
            0
        } else {
            1
        };
        let ext_rank = if name.ends_with(".json3") {
            0
        } else if name.ends_with(".vtt") {
            1
        } else {
            2
        };
        (lang_rank, ext_rank, name)
    });

    files.into_iter().next()
}

fn parse_json3_transcript(raw: &str) -> Vec<(u64, String)> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(events) = val["events"].as_array() else {
        return Vec::new();
    };

    let mut out: Vec<(u64, String)> = Vec::new();
    let mut last_line = String::new();

    for ev in events {
        let start_ms = ev["tStartMs"].as_u64().unwrap_or(0);
        let Some(segs) = ev["segs"].as_array() else {
            continue;
        };
        let text: String = segs
            .iter()
            .filter_map(|s| s["utf8"].as_str())
            .collect::<String>();
        let clean = normalize_caption_text(&text);
        if clean.is_empty() || clean == last_line {
            continue;
        }
        last_line = clean.clone();
        out.push((start_ms / 1000, clean));
    }
    out
}

fn parse_vtt_or_srt_transcript(raw: &str) -> Vec<(u64, String)> {
    let ts_re = Regex::new(r"(\d{1,2}:)?(\d{2}):(\d{2})[.,]\d{3}\s*-->").expect("ts regex");
    let tag_re = Regex::new(r"<[^>]+>").expect("tag regex");

    let mut out: Vec<(u64, String)> = Vec::new();
    let mut cur_sec: Option<u64> = None;
    let mut last_line = String::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(cap) = ts_re.captures(trimmed) {
            let h: u64 = cap
                .get(1)
                .map(|m| m.as_str().trim_end_matches(':').parse().unwrap_or(0))
                .unwrap_or(0);
            let m: u64 = cap[2].parse().unwrap_or(0);
            let s: u64 = cap[3].parse().unwrap_or(0);
            cur_sec = Some(h * 3600 + m * 60 + s);
            continue;
        }
        if trimmed.is_empty()
            || trimmed == "WEBVTT"
            || trimmed.starts_with("Kind:")
            || trimmed.starts_with("Language:")
            || trimmed.chars().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        if let Some(sec) = cur_sec {
            let stripped = tag_re.replace_all(trimmed, "");
            let clean = normalize_caption_text(&stripped);
            if clean.is_empty() || clean == last_line {
                continue;
            }
            // Skip partial prefix repetitions common in YouTube rolling auto-captions
            if !last_line.is_empty() && clean.starts_with(&last_line) {
                if let Some(prev) = out.last_mut() {
                    prev.1 = clean.clone();
                    last_line = clean;
                    continue;
                }
            }
            last_line = clean.clone();
            out.push((sec, clean));
        }
    }
    out
}

fn normalize_caption_text(s: &str) -> String {
    s.replace('\n', " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn group_segments(segments: &[(u64, String)], window_sec: u64) -> Vec<(u64, String)> {
    let mut grouped: Vec<(u64, String)> = Vec::new();
    for (sec, text) in segments {
        if let Some((g_sec, g_text)) = grouped.last_mut() {
            if sec.saturating_sub(*g_sec) <= window_sec && g_text.len() < 320 {
                if !g_text.ends_with(text.as_str()) {
                    g_text.push(' ');
                    g_text.push_str(text);
                }
                continue;
            }
        }
        grouped.push((*sec, text.clone()));
    }
    grouped
}

/// Extract a single video frame at `timestamp_sec` reliably using `yt-dlp --download-sections`
/// (downloads only a tiny ~2s clip around the target timestamp with valid YouTube headers, avoiding
/// googlevideo 403 Forbidden errors from raw ffmpeg HTTP requests) followed by local `ffmpeg` frame grab.
pub fn extract_youtube_frame(
    youtube_url: &str,
    timestamp_sec: u64,
    dest_path: &Path,
) -> Result<()> {
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp_dir = dest_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("_clip_{}", timestamp_sec));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)?;

    let start = timestamp_sec;
    let end = timestamp_sec + 2;
    let section = format!("*{}-{}", start, end);
    let out_tmpl = tmp_dir.join("clip.%(ext)s").to_string_lossy().to_string();

    let dl = Command::new("yt-dlp")
        .args([
            "--no-warnings",
            "--no-playlist",
            "--download-sections",
            &section,
            "-f",
            "bestvideo[height<=720][ext=mp4]/best[height<=720][ext=mp4]/best[height<=720]/best",
            "-o",
            &out_tmpl,
            youtube_url,
        ])
        .output()
        .context("failed to execute yt-dlp --download-sections")?;

    let clip_path = fs::read_dir(&tmp_dir)
        .ok()
        .and_then(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .find(|p| p.is_file() && !p.to_string_lossy().ends_with(".part"))
        });

    let Some(clip) = clip_path else {
        let stderr = String::from_utf8_lossy(&dl.stderr);
        let _ = fs::remove_dir_all(&tmp_dir);
        anyhow::bail!(
            "yt-dlp clip download at {}s failed: {}",
            timestamp_sec,
            stderr.trim()
        );
    };

    let ff = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-i",
            &clip.to_string_lossy(),
            "-frames:v",
            "1",
            "-q:v",
            "2",
            &dest_path.to_string_lossy(),
        ])
        .output()
        .context("failed to execute ffmpeg on downloaded clip")?;

    let _ = fs::remove_dir_all(&tmp_dir);

    if !ff.status.success() || !dest_path.exists() {
        let stderr = String::from_utf8_lossy(&ff.stderr);
        anyhow::bail!(
            "ffmpeg frame extraction at {}s failed: {}",
            timestamp_sec,
            stderr.trim()
        );
    }

    Ok(())
}
