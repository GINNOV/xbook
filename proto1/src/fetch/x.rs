use super::{dedup_candidates, extract_urls_from_text, find_duplicate_asset, truncate_str};
use crate::debug_log::log_debug;
use crate::model::{RunState, extract_x_status_id};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::fs;

#[derive(Debug, Deserialize)]
pub struct Post {
    #[serde(default)]
    pub hidden: bool,
    pub language: Option<String>,
    id: String,
    handle: String,
    author_name: String,
    created_at: String,
    text: String,
    article_title: Option<String>,
    article_body: Option<String>,
    quote: Option<String>,
    likes: Option<u64>,
    retweets: Option<u64>,
    replies: Option<u64>,
    paid_partnership: bool,
    external_urls: Vec<String>,
    pub photo_urls: Vec<String>,
    video_thumb_urls: Vec<String>,
    alt: Vec<String>,
}

impl Post {
    pub fn title(&self) -> String {
        self.article_title
            .clone()
            .unwrap_or_else(|| truncate_str(self.text.lines().next().unwrap_or("X post"), 80))
    }

    pub fn markdown(&self) -> String {
        let mut md = format!(
            "[@{}](https://x.com/{}/status/{}) · {}\n\n{}\n\n",
            self.handle, self.handle, self.id, self.created_at, self.text
        );
        if let Some(lang) = &self.language {
            md.push_str(&format!("Language: {lang}\n\n"));
        }
        if self.paid_partnership {
            md.push_str("Paid partnership\n\n");
        }
        if let Some(article) = &self.article_body {
            md.push_str(&format!(
                "### {}\n\n{article}\n\n",
                self.article_title.as_deref().unwrap_or("Attached article")
            ));
        }
        if let Some(quote) = &self.quote {
            md.push_str(&format!(
                "> Quoted post\n> {}\n\n",
                quote.replace('\n', "\n> ")
            ));
        }
        for alt in &self.alt {
            md.push_str(&format!("Image description: {alt}\n\n"));
        }
        for url in &self.external_urls {
            md.push_str(&format!("- {url}\n"));
        }
        md.push('\n');
        md
    }
}

#[derive(Deserialize)]
struct Conversation {
    tweets: Vec<Post>,
    boundary: String,
}

fn capture(
    state: &mut RunState,
    url: &str,
    id: &str,
    limit: Option<usize>,
) -> Result<Conversation> {
    let target = match url::Url::parse(url)?.host_str() {
        Some("x.com" | "www.x.com" | "mobile.x.com") => url.to_owned(),
        _ => format!("https://x.com/i/status/{id}"),
    };
    let data: Conversation = state.jobs.read(
        &state.run_dir,
        &target,
        json!({"type":"x","id":id,"limit":limit.unwrap_or_default(),"single":limit.is_none()}),
    )?;
    ensure!(
        data.tweets.iter().any(|p| p.id == id),
        "Requested X post was not visible"
    );
    Ok(data)
}

pub fn single_post(state: &mut RunState, url: &str, id: &str) -> Result<Post> {
    capture(state, url, id, None)?
        .tweets
        .into_iter()
        .find(|t| t.id == id)
        .context("Post unavailable")
}

pub struct XIngestSummary {
    pub thread_posts: usize,
    pub replies_captured: usize,
    pub media_count: usize,
}

// Timeline order is evidence of proximity, not proof of parentage.
fn split(posts: Vec<Post>, root_id: &str, handle: &str, limit: usize) -> (Vec<Post>, Vec<Post>) {
    let mut thread = Vec::new();
    let mut comments = Vec::new();
    let mut past_root = false;
    let mut replies = 0;
    for post in posts {
        let author = post.handle.eq_ignore_ascii_case(handle);
        if !past_root || (author && replies == 0) {
            past_root |= post.id == root_id;
            thread.push(post);
        } else {
            if !author {
                replies += 1;
            }
            if replies > limit {
                break;
            }
            comments.push(post);
        }
    }
    (thread, comments)
}

pub fn ingest_x(state: &mut RunState) -> Result<XIngestSummary> {
    let id = extract_x_status_id(&state.input).context("Expected an X status link")?;
    let limit = state.budget.max_comments;
    let Conversation { tweets, boundary } = capture(state, &state.input.clone(), &id, Some(limit))?;
    let root = tweets
        .iter()
        .find(|p| p.id == id)
        .context("Missing X post")?;
    let handle = root.handle.clone();
    let author = format!("{} (@{})", root.author_name, handle);
    state.author = Some(author.clone());
    state.title = Some(root.title());
    let mut metadata = format!(
        "# X post\n\n- Source: {}\n- Author: {author}\n- Posted: {}\n- Capture: Ego Lite · {boundary}\n",
        state.input, root.created_at
    );
    for (name, value) in [
        ("Likes", root.likes),
        ("Reposts", root.retweets),
        ("Replies", root.replies),
    ] {
        if let Some(count) = value {
            metadata.push_str(&format!("- {name}: {count}\n"));
        }
    }
    let mut seen: HashSet<_> = tweets.iter().map(|t| t.id.clone()).collect();
    let (mut thread, mut comments) = split(tweets, &id, &handle, limit);
    for url in state.extra_urls.clone() {
        let extra = extract_x_status_id(&url).context("Expected an X status for --extra-url")?;
        if seen.insert(extra.clone()) {
            let post = single_post(state, &url, &extra)?;
            if post.handle.eq_ignore_ascii_case(&handle) {
                thread.push(post);
            } else if comments.len() < limit {
                comments.push(post);
            }
        }
    }

    use crate::evidence::Gap;
    state.capture_gaps.push(Gap::ExtractionLimit(format!(
        "X visible conversation: {boundary}"
    )));
    if limit == 0 {
        state.capture_gaps.push(Gap::CommentsDisabled);
    }
    if comments.len() >= limit && limit > 0 {
        state
            .capture_gaps
            .push(Gap::ExtractionLimit(format!("X replies: {limit}")));
    }
    let mut candidates = Vec::new();
    let mut media = HashSet::new();
    let mut media_count = 0;
    let mut reply_images = 0;
    for (suffix, heading, posts) in [
        ("thread", "Post and visible thread", &thread),
        ("comments", "Visible replies", &comments),
    ] {
        let mut md = format!(
            "# {heading}\n\nCapture stopped at {boundary}. Conversation order does not establish who replied to whom.\n\n"
        );
        for (i, p) in posts.iter().enumerate() {
            let tag = if suffix == "thread" {
                format!("Tweet #{}", i + 1)
            } else if p.handle.eq_ignore_ascii_case(&handle) {
                format!("Author follow-up @{}", p.handle)
            } else {
                format!("Reply @{}", p.handle)
            };
            if p.hidden {
                state
                    .capture_gaps
                    .push(Gap::HiddenSection(format!("X post {}", p.id)));
            }
            let body = p.markdown();
            md.push_str(&format!("## {tag}\n\n{body}"));
            candidates.extend(extract_urls_from_text(&body, &tag));
            if !p.video_thumb_urls.is_empty() {
                log_debug(state, "Ego Lite", "Skipped video poster", tag.clone());
            }
            for url in &p.photo_urls {
                if media.len() >= 8
                    || (suffix == "comments" && reply_images >= 2)
                    || !media.insert(url.clone())
                {
                    continue;
                }
                if suffix == "comments" {
                    reply_images += 1;
                }
                let file = format!(
                    "x_media_{:02}.{}",
                    media.len(),
                    super::image::guess_ext(url)
                );
                let dest = state.assets_dir.join(&file);
                match state.jobs.image(url, &dest) {
                    Ok(_) if find_duplicate_asset(&state.assets_dir, &dest).is_some() => {
                        log_debug(state, "Ego Lite", "Skipped exact duplicate", file);
                        fs::remove_file(dest)?;
                    }
                    Ok(_) => {
                        media_count += 1;
                        md.push_str(&format!("Image from {tag}: \u{60}assets/{file}\u{60}\n\n"));
                    }
                    Err(e) => md.push_str(&format!("Image unavailable: {e}\n\n")),
                }
            }
        }
        fs::write(state.artifact_path(suffix), md)?;
    }
    fs::write(state.artifact_path("metadata"), metadata)?;
    candidates.retain(|c| extract_x_status_id(&c.url).is_none_or(|id| !seen.contains(&id)));
    state.candidates = dedup_candidates(candidates);
    let replies = comments
        .iter()
        .filter(|t| !t.handle.eq_ignore_ascii_case(&handle))
        .count();
    log_debug(
        state,
        "Ego Lite",
        "X conversation",
        format!(
            "{} thread posts, {replies} community replies, {media_count} images. Stopped at {boundary}.",
            thread.len()
        ),
    );
    Ok(XIngestSummary {
        thread_posts: thread.len(),
        replies_captured: replies,
        media_count,
    })
}
