use crate::debug_log::log_debug;
use crate::fetch::{
    dedup_candidates, download_binary, extract_urls_from_text, find_duplicate_asset, http_client,
};
use crate::model::{extract_x_status_id, RunState};
use anyhow::{Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub struct TweetRecord {
    pub id: String,
    pub author_name: String,
    pub handle: String,
    pub created_at: String,
    pub text: String,
    pub article_title: Option<String>,
    pub article_body: Option<String>,
    pub likes: u64,
    pub retweets: u64,
    pub replies: u64,
    pub views: u64,
    pub paid_partnership: bool,
    pub replying_to_status: Option<String>,
    pub photo_urls: Vec<String>,
    pub video_thumb_urls: Vec<String>,
    pub external_urls: Vec<String>,
    pub quote: Option<Box<TweetRecord>>,
    pub source_provider: String,
}

#[derive(Debug, Clone)]
pub struct ReplyCluster {
    pub comment: TweetRecord,
    pub author_followups: Vec<TweetRecord>,
}

#[derive(Debug, Deserialize)]
pub struct EgoXDump {
    pub ok: bool,
    pub error: Option<String>,
    pub login_wall: Option<bool>,
    pub page_url: Option<String>,
    pub scroll_passes: Option<usize>,
    pub article_title: Option<String>,
    pub article_body: Option<String>,
    pub tweets: Vec<EgoTweetItem>,
}

#[derive(Debug, Deserialize)]
pub struct EgoTweetItem {
    pub id: String,
    pub author_name: String,
    pub handle: String,
    pub created_at: String,
    pub text: String,
    pub likes: u64,
    pub retweets: u64,
    pub replies: u64,
    #[serde(default)]
    pub paid_partnership: bool,
    pub photo_urls: Vec<String>,
    pub video_thumb_urls: Vec<String>,
    pub external_urls: Vec<String>,
    pub is_quote_text: Option<String>,
}

pub struct XIngestSummary {
    pub author: String,
    pub thread_posts: usize,
    pub replies_captured: usize,
    pub media_downloaded: Vec<PathBuf>,
    pub candidate_url_count: usize,
    pub provider: String,
}

/// Split ordered X timeline tweets (already truncated at "Discover more") into:
/// 1. `author_thread`: root post + any parent context + contiguous author self-replies BEFORE the first non-author reply.
/// 2. `reply_clusters`: each non-author reply with any immediately-following author reply nested underneath it!
///
/// This prevents author replies to individual commenters (e.g. "Will be released soon." under
/// "@NeuroLeoGarcia: download link?", or "@FishAudio: thank you Tony!" under "@tonysimons")
/// from being flattened into the main author thread without their parent commenter context.
pub fn split_thread_and_conversations(
    ordered: Vec<TweetRecord>,
    root_id: &str,
) -> (Vec<TweetRecord>, Vec<ReplyCluster>) {
    let root_handle = ordered
        .iter()
        .find(|t| t.id == root_id)
        .or_else(|| ordered.first())
        .map(|t| t.handle.clone())
        .unwrap_or_default();

    let root_pos = ordered.iter().position(|t| t.id == root_id).unwrap_or(0);

    let mut author_thread: Vec<TweetRecord> = Vec::new();
    let mut reply_clusters: Vec<ReplyCluster> = Vec::new();
    let mut in_comments = false;

    for (idx, tweet) in ordered.into_iter().enumerate() {
        let is_author = tweet.handle.eq_ignore_ascii_case(&root_handle);

        // Posts up to and including the bookmarked root post belong to the thread context
        if idx <= root_pos {
            author_thread.push(tweet);
            continue;
        }

        // Immediately contiguous author posts right after root are self-reply thread continuations
        if !in_comments && is_author {
            author_thread.push(tweet);
            continue;
        }

        // First non-author tweet transitions us into the community replies section
        in_comments = true;
        if is_author {
            if let Some(last_cluster) = reply_clusters.last_mut() {
                last_cluster.author_followups.push(tweet);
            } else {
                author_thread.push(tweet);
            }
        } else {
            reply_clusters.push(ReplyCluster {
                comment: tweet,
                author_followups: Vec::new(),
            });
        }
    }

    (author_thread, reply_clusters)
}

pub fn ego_item_to_record(
    item: EgoTweetItem,
    article_title: Option<String>,
    article_body: Option<String>,
) -> TweetRecord {
    TweetRecord {
        id: item.id,
        author_name: item.author_name,
        handle: item.handle,
        created_at: item.created_at,
        text: item.text,
        article_title,
        article_body,
        likes: item.likes,
        retweets: item.retweets,
        replies: item.replies,
        views: 0,
        paid_partnership: item.paid_partnership,
        replying_to_status: None,
        photo_urls: item.photo_urls,
        video_thumb_urls: item.video_thumb_urls,
        external_urls: item.external_urls,
        quote: item.is_quote_text.filter(|q| !q.trim().is_empty()).map(|q| {
            Box::new(TweetRecord {
                id: String::new(),
                author_name: "Quoted Post".to_string(),
                handle: "quoted".to_string(),
                created_at: String::new(),
                text: q,
                article_title: None,
                article_body: None,
                likes: 0,
                retweets: 0,
                replies: 0,
                views: 0,
                paid_partnership: false,
                replying_to_status: None,
                photo_urls: Vec::new(),
                video_thumb_urls: Vec::new(),
                external_urls: Vec::new(),
                quote: None,
                source_provider: "ego-browser".to_string(),
            })
        }),
        source_provider: "ego-browser".to_string(),
    }
}

pub fn ingest_x(state: &mut RunState) -> Result<XIngestSummary> {
    fs::create_dir_all(&state.assets_dir)?;
    // Clean any stale x_media_* files from earlier runs on this link_id
    if let Ok(rd) = fs::read_dir(&state.assets_dir) {
        for entry in rd.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("x_media_") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    let client = http_client()?;

    let root_id = extract_x_status_id(&state.input)
        .context("could not extract numeric status ID from X URL")?;

    let mut thread_chain: Vec<TweetRecord> = Vec::new();
    let mut reply_clusters: Vec<ReplyCluster> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut provider_used = String::new();
    let ego_diagnostic;

    log_debug(
        state,
        "Stage 1: Ingest",
        "Navigating X link via ego-browser (Ego Lite)",
        format!(
            "Target URL: `{}` (status `{}`)\nGoal: capture teaser, contiguous author thread, conversation-grouped replies (stopping at `Discover more`), and attached media.",
            state.input, root_id
        ),
    );

    match fetch_x_via_ego_browser(
        &state.input,
        &root_id,
        &state.run_dir,
        state.budget.max_comments,
    ) {
        Ok(dump) if dump.ok && !dump.tweets.is_empty() => {
            provider_used = "ego-browser".to_string();
            ego_diagnostic = format!(
                "Ego Lite extracted {} tweet node(s) across {} scroll pass(es) before `Discover more`.",
                dump.tweets.len(),
                dump.scroll_passes.unwrap_or(0)
            );

            let mut ordered: Vec<TweetRecord> = Vec::new();
            let mut article_attached = false;
            for item in dump.tweets {
                if !item.id.is_empty() && !seen_ids.insert(item.id.clone()) {
                    continue;
                }
                let attach_art = !article_attached
                    && (item.id == root_id || ordered.is_empty())
                    && (dump.article_body.is_some() || dump.article_title.is_some());
                if attach_art {
                    article_attached = true;
                }
                ordered.push(ego_item_to_record(
                    item,
                    if attach_art {
                        dump.article_title.clone()
                    } else {
                        None
                    },
                    if attach_art {
                        dump.article_body.clone()
                    } else {
                        None
                    },
                ));
            }

            let (t_chain, mut clusters) = split_thread_and_conversations(ordered, &root_id);
            thread_chain = t_chain;
            // Prioritize clusters that have author replies or higher engagement, preserving cap
            clusters.sort_by(|a, b| {
                b.author_followups
                    .is_empty()
                    .cmp(&a.author_followups.is_empty())
                    .reverse()
                    .then(b.comment.likes.cmp(&a.comment.likes))
            });
            clusters.truncate(state.budget.max_comments);
            reply_clusters = clusters;
        }
        Ok(dump) => {
            ego_diagnostic = format!(
                "ego-browser returned no tweets (login_wall={:?}, error={:?}, page_url={:?}). Falling back to public FxTwitter/VxTwitter/Syndication.",
                dump.login_wall, dump.error, dump.page_url
            );
            log_debug(
                state,
                "Stage 1: Ingest",
                "ego-browser fallback triggered",
                ego_diagnostic.clone(),
            );
        }
        Err(err) => {
            ego_diagnostic = format!(
                "ego-browser failed ({}). Falling back to public FxTwitter/VxTwitter/Syndication.",
                err
            );
            log_debug(
                state,
                "Stage 1: Ingest",
                "ego-browser unavailable — falling back to public endpoint",
                ego_diagnostic.clone(),
            );
        }
    }

    // Fallback path: public FxTwitter / VxTwitter / Syndication
    let mut parent_steps = 0usize;
    if thread_chain.is_empty() {
        let root_tweet = fetch_tweet_public(&client, &root_id)?;
        provider_used = root_tweet.source_provider.clone();
        seen_ids.insert(root_id.clone());
        let mut cursor = root_tweet.replying_to_status.clone();
        thread_chain.push(root_tweet);

        while let Some(parent_id) = cursor {
            if parent_steps >= 10 || !seen_ids.insert(parent_id.clone()) {
                break;
            }
            match fetch_tweet_public(&client, &parent_id) {
                Ok(parent) => {
                    cursor = parent.replying_to_status.clone();
                    thread_chain.push(parent);
                    parent_steps += 1;
                }
                Err(_) => break,
            }
        }
        thread_chain.reverse();
    }

    let root_tweet = thread_chain
        .iter()
        .find(|t| t.id == root_id)
        .or_else(|| thread_chain.first())
        .context("no tweets captured for X link")?
        .clone();

    let root_handle = root_tweet.handle.clone();
    let root_author = format!("{} (@{})", root_tweet.author_name, root_tweet.handle);
    state.author = Some(root_author.clone());

    let preview_title = root_tweet.article_title.clone().unwrap_or_else(|| {
        let first_line = root_tweet.text.lines().next().unwrap_or("X Post").trim();
        crate::fetch::truncate_str(first_line, 80)
    });
    state.title = Some(preview_title);

    // Optional extra URLs supplied by user via --extra-url or TUI [x]
    let extra_urls = state.extra_urls.clone();
    for extra in &extra_urls {
        if let Some(eid) = extract_x_status_id(extra) {
            if seen_ids.insert(eid.clone()) {
                if let Ok(t) = fetch_tweet_public(&client, &eid) {
                    if t.handle.eq_ignore_ascii_case(&root_handle) {
                        thread_chain.push(t);
                    } else {
                        reply_clusters.push(ReplyCluster {
                            comment: t,
                            author_followups: Vec::new(),
                        });
                    }
                }
            }
        }
    }

    // Resolve t.co shortlinks
    resolve_tco_links(&client, &mut thread_chain, &mut reply_clusters);

    // Download attached media with SHA-256 content deduplication
    let mut downloaded_media: Vec<PathBuf> = Vec::new();
    let mut media_notes: Vec<String> = Vec::new();
    let mut media_idx = 0usize;
    let mut seen_media_urls: HashSet<String> = HashSet::new();

    for (post_idx, post) in thread_chain.iter().enumerate() {
        let mut urls_for_post: Vec<(&str, &String)> = Vec::new();
        for u in &post.photo_urls {
            urls_for_post.push(("photo", u));
        }
        for u in &post.video_thumb_urls {
            urls_for_post.push(("video_thumb", u));
        }
        if let Some(q) = &post.quote {
            for u in &q.photo_urls {
                urls_for_post.push(("quoted_photo", u));
            }
        }

        for (kind_label, media_url) in urls_for_post {
            if !seen_media_urls.insert(media_url.clone()) {
                continue;
            }
            media_idx += 1;
            let ext = guess_image_ext(media_url);
            let fname = format!("x_media_{:02}.{}", media_idx, ext);
            let dest = state.assets_dir.join(&fname);
            match download_binary(&client, media_url, &dest, 15_000_000) {
                Ok(bytes) => {
                    if let Some(dup) = find_duplicate_asset(&state.assets_dir, &dest) {
                        let _ = fs::remove_file(&dest);
                        media_notes.push(format!(
                            "- Skipped duplicate media from Tweet #{} (identical to `{}`)",
                            post_idx + 1,
                            dup
                        ));
                    } else {
                        media_notes.push(format!(
                            "- `assets/{}` ({}, from Tweet #{}, {} bytes)",
                            fname,
                            kind_label,
                            post_idx + 1,
                            bytes
                        ));
                        downloaded_media.push(dest);
                    }
                }
                Err(e) => {
                    media_notes.push(format!("- Failed downloading `{}`: {}", media_url, e));
                }
            }
        }
    }

    // Capture up to 2 photos from community replies (deduplicated)
    let mut reply_media_count = 0usize;
    for cl in &reply_clusters {
        if reply_media_count >= 2 {
            break;
        }
        for media_url in &cl.comment.photo_urls {
            if reply_media_count >= 2 || !seen_media_urls.insert(media_url.clone()) {
                continue;
            }
            media_idx += 1;
            let ext = guess_image_ext(media_url);
            let fname = format!("x_media_{:02}.{}", media_idx, ext);
            let dest = state.assets_dir.join(&fname);
            if let Ok(bytes) = download_binary(&client, media_url, &dest, 15_000_000) {
                if let Some(dup) = find_duplicate_asset(&state.assets_dir, &dest) {
                    let _ = fs::remove_file(&dest);
                    media_notes.push(format!(
                        "- Skipped duplicate media from Reply @{} (identical to `{}`)",
                        cl.comment.handle, dup
                    ));
                } else {
                    reply_media_count += 1;
                    media_notes.push(format!(
                        "- `assets/{}` (reply_photo, from Reply @{}, {} bytes)",
                        fname, cl.comment.handle, bytes
                    ));
                    downloaded_media.push(dest);
                }
            }
        }
    }

    // Write <link_id>_metadata.md, <link_id>_thread.md, <link_id>_comments.md
    let mut candidates = Vec::new();
    let author_reply_count: usize = reply_clusters
        .iter()
        .map(|c| c.author_followups.len())
        .sum();

    let mut meta_md = String::new();
    meta_md.push_str(&format!("# Metadata — `{}`\n\n", state.link_id));
    meta_md.push_str(&format!("- **Source URL:** {}\n", state.input));
    meta_md.push_str(&format!(
        "- **Captured At:** {}\n",
        chrono::Utc::now().format("%Y-%m-%d")
    ));
    meta_md.push_str("- **Type:** X (Twitter) Post / Thread\n");
    meta_md.push_str(&format!("- **Author:** {}\n", root_author));
    meta_md.push_str(&format!("- **Created At:** {}\n", root_tweet.created_at));
    if root_tweet.paid_partnership {
        meta_md.push_str("- **Disclosure:** Paid partnership label present on post\n");
    }
    meta_md.push_str(&format!(
        "- **Engagement (bookmarked post):** {} likes | {} reposts | {} replies\n",
        root_tweet.likes, root_tweet.retweets, root_tweet.replies
    ));
    meta_md.push_str(&format!("- **Extractor Used:** `{}`\n", provider_used));
    meta_md.push_str(&format!(
        "- **Author Thread Posts Captured:** {}\n",
        thread_chain.len()
    ));
    meta_md.push_str(&format!(
        "- **Community Reply Threads Captured:** {} (with {} inline author reply/replies)\n",
        reply_clusters.len(),
        author_reply_count
    ));
    if !media_notes.is_empty() {
        meta_md.push_str("\n## Attached Media Downloaded\n\n");
        for m in &media_notes {
            meta_md.push_str(m);
            meta_md.push('\n');
        }
    }
    fs::write(state.artifact_path("metadata"), meta_md)?;

    // <link_id>_thread.md — strictly root + contiguous author self-thread
    let mut thread_md = String::new();
    thread_md.push_str(&format!("# X Author Thread — `{}`\n\n", state.link_id));
    for (idx, post) in thread_chain.iter().enumerate() {
        let tag = format!("Tweet #{}", idx + 1);
        thread_md.push_str(&format!(
            "## {} — @{} (`{}`)\n\n",
            tag, post.handle, post.id
        ));
        let mut meta_line = format!(
            "_Posted: {} | {} likes, {} reposts, {} replies",
            post.created_at, post.likes, post.retweets, post.replies
        );
        if post.paid_partnership {
            meta_line.push_str(" | Paid partnership");
        }
        meta_line.push('_');
        thread_md.push_str(&meta_line);
        thread_md.push_str("\n\n");
        thread_md.push_str(&post.text);
        thread_md.push_str("\n\n");

        candidates.extend(extract_urls_from_text(&post.text, &tag));
        for ext_url in &post.external_urls {
            if ext_url.starts_with("http") {
                candidates.push(crate::model::CandidateUrl {
                    url: ext_url.clone(),
                    source_tag: tag.clone(),
                    context: format!("Link in {}", tag),
                });
            }
        }

        if let (Some(atitle), Some(abody)) = (&post.article_title, &post.article_body) {
            thread_md.push_str(&format!(
                "### Attached X Article: {}\n\n{}\n\n",
                atitle, abody
            ));
            candidates.extend(extract_urls_from_text(abody, &format!("{} Article", tag)));
        }

        if let Some(q) = &post.quote {
            let qtag = format!("Quoted @{}", q.handle);
            thread_md.push_str("> **Quoted post:**\n>\n");
            for line in q.text.lines() {
                thread_md.push_str(&format!("> {}\n", line));
            }
            thread_md.push('\n');
            candidates.extend(extract_urls_from_text(&q.text, &qtag));
        }
    }
    fs::write(state.artifact_path("thread"), thread_md)?;

    // <link_id>_comments.md — conversation-grouped community replies with nested author follow-ups
    let mut comments_md = String::new();
    comments_md.push_str(&format!(
        "# X Community Replies & Author Exchanges (cap: {}) — `{}`\n\n",
        state.budget.max_comments, state.link_id
    ));
    if reply_clusters.is_empty() && state.extra_notes.is_empty() {
        comments_md.push_str(
            "_(No community replies captured. Make sure Ego Lite is open and signed into X, or attach extra reply URLs via `[x]` / `--extra-url`.)_\n",
        );
    } else {
        for (idx, cl) in reply_clusters.iter().enumerate() {
            let rep = &cl.comment;
            let tag = format!("Reply @{}", rep.handle);
            comments_md.push_str(&format!(
                "### {}. @{} ({} likes, {} replies) — `{}`\n\n{}\n\n",
                idx + 1,
                rep.handle,
                rep.likes,
                rep.replies,
                rep.id,
                rep.text
            ));
            if !rep.external_urls.is_empty() {
                comments_md.push_str("**Links shared:** ");
                comments_md.push_str(&rep.external_urls.join(", "));
                comments_md.push_str("\n\n");
            }
            candidates.extend(extract_urls_from_text(&rep.text, &tag));
            for ext_url in &rep.external_urls {
                if ext_url.starts_with("http") {
                    candidates.push(crate::model::CandidateUrl {
                        url: ext_url.clone(),
                        source_tag: tag.clone(),
                        context: format!("Link shared by @{}", rep.handle),
                    });
                }
            }

            // Nest any immediate author replies directly beneath the commenter they answered
            for af in &cl.author_followups {
                let aftag = format!("Author reply @{} to @{}", af.handle, rep.handle);
                comments_md.push_str(&format!(
                    "> **↳ Author reply directly under @{} — @{} (`{}`, {} likes):**\n>\n",
                    rep.handle, af.handle, af.id, af.likes
                ));
                for line in af.text.lines() {
                    comments_md.push_str(&format!("> {}\n", line));
                }
                if !af.external_urls.is_empty() {
                    comments_md.push_str(&format!(
                        ">\n> **Links:** {}\n",
                        af.external_urls.join(", ")
                    ));
                }
                comments_md.push('\n');
                candidates.extend(extract_urls_from_text(&af.text, &aftag));
                for ext_url in &af.external_urls {
                    if ext_url.starts_with("http") {
                        candidates.push(crate::model::CandidateUrl {
                            url: ext_url.clone(),
                            source_tag: aftag.clone(),
                            context: format!("Link in author reply to @{}", rep.handle),
                        });
                    }
                }
            }
        }

        for (idx, note) in state.extra_notes.iter().enumerate() {
            let tag = format!("Pasted Reply #{}", idx + 1);
            comments_md.push_str(&format!("### Pasted Context #{}\n\n{}\n\n", idx + 1, note));
            candidates.extend(extract_urls_from_text(note, &tag));
        }
    }
    fs::write(state.artifact_path("comments"), comments_md)?;

    // Filter out self-links back to the same X status IDs
    let filtered: Vec<_> = candidates
        .into_iter()
        .filter(|c| {
            if let Some(sid) = extract_x_status_id(&c.url) {
                !seen_ids.contains(&sid)
            } else {
                true
            }
        })
        .collect();
    state.candidates = dedup_candidates(filtered);

    log_debug(
        state,
        "Stage 1: Ingest",
        "X ingestion complete",
        format!(
            "- Author: **{}**\n- Extractor: `{}`\n- Ego Lite note: {}\n- Author self-thread posts: {} (upward parent hops: {})\n- Community reply clusters: {} (with {} inline author reply/replies nested under commenters)\n- Unique media downloaded: {}\n- Candidate URLs discovered: {}",
            root_author,
            provider_used,
            ego_diagnostic,
            thread_chain.len(),
            parent_steps,
            reply_clusters.len(),
            author_reply_count,
            downloaded_media.len(),
            state.candidates.len()
        ),
    );

    Ok(XIngestSummary {
        author: root_author,
        thread_posts: thread_chain.len(),
        replies_captured: reply_clusters.len(),
        media_downloaded: downloaded_media,
        candidate_url_count: state.candidates.len(),
        provider: provider_used,
    })
}

/// Uses Ego Lite (`ego-browser nodejs`) to open the X URL in the user's logged-in browser,
/// click "Show more", scroll through the thread + replies (stopping strictly at X's "Discover more"
/// boundary so algorithmic feed recommendations never contaminate the capture), dump all structured
/// tweet nodes to a JSON file, and close the temporary TaskSpace cleanly.
pub fn fetch_x_via_ego_browser(
    url: &str,
    root_id: &str,
    run_dir: &Path,
    max_comments: usize,
) -> Result<EgoXDump> {
    let abs_run_dir = fs::canonicalize(run_dir).unwrap_or_else(|_| run_dir.to_path_buf());
    let out_file = abs_run_dir.join(format!("_ego_x_dump_{}.json", root_id));
    let _ = fs::remove_file(&out_file);

    let url_json = serde_json::to_string(url)?;
    let root_id_json = serde_json::to_string(root_id)?;
    let out_file_json = serde_json::to_string(&out_file.to_string_lossy().to_string())?;
    let target_total = max_comments + 15;

    let script = format!(
        r#"const fs = await import("node:fs/promises");
const TARGET_URL = {url_json};
const ROOT_ID = {root_id_json};
const OUT_FILE = {out_file_json};
const TARGET_TOTAL = {target_total};

const task = await taskSpace("proto1 x " + ROOT_ID);
const page = task.page("p1");

const dump = {{
  ok: false,
  error: null,
  login_wall: false,
  page_url: null,
  scroll_passes: 0,
  article_title: null,
  article_body: null,
  tweets: [],
}};

try {{
  await page.goto(TARGET_URL, {{ waitUntil: "domcontentloaded", timeout: 30000 }});
  try {{
    await page.waitForSelector("article", {{ timeout: 15000 }});
  }} catch (_e) {{}}
  await page.waitForTimeout(2500);

  const pageUrl = await page.url();
  dump.page_url = pageUrl;
  if (pageUrl.includes("/i/flow/login") || pageUrl.includes("/login")) {{
    dump.login_wall = true;
    dump.error = "X redirected to login flow in Ego Lite";
  }} else {{
    const collected = new Map();

    const extractVisible = async () => {{
      return await page.evaluate(() => {{
        const parseCount = (str) => {{
          if (!str) return 0;
          const m = str.match(/([\d,.]+)\s*([KMB])?/i);
          if (!m) return 0;
          let num = parseFloat(m[1].replace(/,/g, ""));
          const unit = (m[2] || "").toUpperCase();
          if (unit === "K") num *= 1000;
          else if (unit === "M") num *= 1000000;
          else if (unit === "B") num *= 1000000000;
          return Math.round(num);
        }};

        // Expand any "Show more" buttons inside posts
        document.querySelectorAll('[data-testid="tweet-text-show-more-link"], button, span').forEach((el) => {{
          const txt = (el.innerText || "").trim();
          if (txt === "Show more" && el.closest("article")) {{
            try {{ el.click(); }} catch (_e) {{}}
          }}
        }});

        let articleTitle = null;
        let articleBody = null;
        const artView = document.querySelector('[data-testid="twitterArticleReadView"]');
        if (artView) {{
          const t = document.querySelector('[data-testid="twitter-article-title"]');
          articleTitle = t ? t.innerText.trim() : null;
          articleBody = artView.innerText.trim();
        }}

        const isNoiseUrl = (u) => {{
          const l = u.toLowerCase();
          return (
            l.includes("help.x.com/") ||
            l.includes("x.com/hashtag/") ||
            l.includes("twitter.com/hashtag/") ||
            l.includes("x.com/i/") ||
            l.includes("/analytics") ||
            l.includes("/quotes")
          );
        }};

        const escapeRe = (s) => s.replace(/[.*+?^${{}}()|[\]\\]/g, "\\$&");

        const extractArticleData = (art, skipNested) => {{
          const nestedArticles = skipNested ? [...art.querySelectorAll("article")] : [];
          const isInsideNested = (node) => nestedArticles.some((na) => na.contains(node));

          let id = "";
          let handle = "";
          let createdAt = "";

          const statusLinks = [...art.querySelectorAll('a[href*="/status/"]')].filter(
            (a) =>
              !isInsideNested(a) &&
              !(a.getAttribute("href") || "").includes("/analytics") &&
              !(a.getAttribute("href") || "").includes("/quotes")
          );
          for (const a of statusLinks) {{
            const href = a.getAttribute("href") || "";
            const m = href.match(/^\/([^/]+)\/status\/(\d+)/);
            if (m) {{
              handle = m[1];
              id = m[2];
              const timeEl = a.querySelector("time");
              createdAt = (timeEl && (timeEl.getAttribute("datetime") || timeEl.innerText)) || a.innerText.trim() || "";
              if (createdAt) break;
            }}
          }}
          if (!id) return null;

          // Detect paid partnership badge cleanly as metadata
          const paidPartnership = [...art.querySelectorAll('a[href*="paid-partnerships"]')].some(
            (a) => !isInsideNested(a)
          );

          // Author display name & handle
          let authorName = "";
          const userBlock = art.querySelector('[data-testid="User-Name"]');
          if (userBlock && !isInsideNested(userBlock)) {{
            const spans = [...userBlock.querySelectorAll("span")].map((s) => s.innerText.trim()).filter(Boolean);
            authorName = spans[0] || "";
            const at = spans.find((s) => s.startsWith("@"));
            if (at && !handle) handle = at.slice(1);
          }}
          if (!authorName) {{
            const profileLinks = [...art.querySelectorAll(`a[href="/${{handle}}"]`)].filter((a) => !isInsideNested(a));
            for (const pl of profileLinks) {{
              const t = (pl.innerText || "").trim();
              if (t && !t.startsWith("@")) {{
                authorName = t.split("\n")[0].trim();
                break;
              }}
            }}
          }}
          if (!authorName) {{
            const rawLines = (art.innerText || "").split("\n").map((l) => l.trim()).filter(Boolean);
            const atIdx = rawLines.findIndex((l) => l.toLowerCase() === ("@" + handle.toLowerCase()));
            if (atIdx > 0) authorName = rawLines[atIdx - 1];
            else if (rawLines.length > 0 && !rawLines[0].startsWith("@")) authorName = rawLines[0];
          }}

          // Clean body text extraction (no concatenated Author@handleSubscribe or Views footer)
          let text = "";
          const legacyTextNodes = [...art.querySelectorAll('[data-testid="tweetText"]')].filter((n) => !isInsideNested(n));
          if (legacyTextNodes.length > 0) {{
            text = legacyTextNodes[0].innerText.trim();
          }} else {{
            const clone = art.cloneNode(true);
            // Remove nested articles, buttons, action groups, analytics/quotes/paid-partnership links
            clone
              .querySelectorAll(
                'article, script, style, noscript, button, [role="group"], a[href*="/analytics"], a[href*="/quotes"], a[href*="paid-partnerships"]'
              )
              .forEach((el) => el.remove());

            // Remove own profile header links (display name + @handle) and own timestamp links
            clone.querySelectorAll("a[href]").forEach((a) => {{
              const href = a.getAttribute("href") || "";
              const t = (a.innerText || "").trim();
              if (href.toLowerCase() === ("/" + handle.toLowerCase())) {{
                if (t === authorName || t.toLowerCase() === ("@" + handle.toLowerCase()) || t === "") {{
                  a.remove();
                  return;
                }}
              }}
              if (href.includes("/status/" + id) && (t === createdAt || /^\d+[smhd]$/.test(t) || t.includes("·"))) {{
                a.remove();
              }}
            }});

            const lines = (clone.innerText || "")
              .split("\n")
              .map((l) => l.trim())
              .filter((l) => {{
                if (!l) return false;
                if (l === authorName) return false;
                if (l.toLowerCase() === ("@" + handle.toLowerCase())) return false;
                if (l === "Subscribe" || l === "Follow" || l === "Paid partnership" || l === "Views" || l === "View quotes" || l === "·") return false;
                if (/^Replying to\b/i.test(l)) return false;
                if (createdAt && l === createdAt) return false;
                if (/^\d[\d,.]*[KMB]?$/.test(l)) return false;
                return true;
              }});

            text = lines.join("\n").trim();

            // Final cleanup: strip any residual concatenated header/footer fragments on first/last line
            if (handle) {{
              const prefixRe = new RegExp(
                `^(?:${{escapeRe(authorName || "")}}\\s*)?@${{escapeRe(handle)}}(?:\\s*(?:Subscribe|Follow|\\d+[smhd]))?\\s*`,
                "i"
              );
              text = text.replace(prefixRe, "").trim();
            }}
            if (createdAt) {{
              const tsIdx = text.lastIndexOf(createdAt);
              if (tsIdx > 0 && tsIdx >= text.length - createdAt.length - 60) {{
                text = text.slice(0, tsIdx).trim();
              }}
            }}
            text = text
              .replace(/^(?:Subscribe|Follow)(?=[A-Z0-9])/i, "")
              .replace(/Paid partnership\s*$/i, "")
              .replace(/(?:·\s*Post your reply)\s*$/i, "")
              .replace(/(?:·\s*[\d,.]+[KMB]?\s*Views)?(?:\s*View quotes)?(?:\s*Replying to @\w+)?\s*$/i, "")
              .trim();
          }}

          // External URLs
          const externalUrls = [];
          const seenU = new Set();
          const pushUrl = (u) => {{
            if (!u || !u.startsWith("http") || isNoiseUrl(u)) return;
            try {{
              const parsed = new URL(u);
              const host = parsed.hostname.toLowerCase();
              if ((host === "x.com" || host === "twitter.com") && !parsed.pathname.includes("/status/")) return;
              if (parsed.pathname.includes("/status/" + id)) return;
            }} catch (_e) {{}}
            if (!seenU.has(u)) {{
              seenU.add(u);
              externalUrls.push(u);
            }}
          }};
          for (const a of art.querySelectorAll("a[href]")) {{
            if (isInsideNested(a)) continue;
            const href = a.href || "";
            const visible = (a.innerText || "").trim();
            if (href.includes("t.co/") && visible && !visible.includes(" ") && visible.includes(".") && !visible.endsWith("…")) {{
              pushUrl(visible.startsWith("http") ? visible : "https://" + visible);
            }} else if (href.startsWith("http")) {{
              pushUrl(href);
            }}
          }}

          // Attached photos & video posters
          const photoUrls = [];
          const videoThumbUrls = [];
          for (const img of art.querySelectorAll('img[src*="pbs.twimg.com/media/"]')) {{
            if (isInsideNested(img)) continue;
            let src = img.src || "";
            if (src) {{
              src = src.replace(/name=[a-zA-Z0-9_]+/, "name=large");
              if (!photoUrls.includes(src)) photoUrls.push(src);
            }}
          }}
          for (const vid of art.querySelectorAll("video[poster]")) {{
            if (isInsideNested(vid)) continue;
            const p = vid.getAttribute("poster");
            if (p && !videoThumbUrls.includes(p)) videoThumbUrls.push(p);
          }}

          // Engagement metrics
          let likes = 0, retweets = 0, replies = 0;
          for (const btn of art.querySelectorAll("button[aria-label], [data-testid='like'], [data-testid='retweet'], [data-testid='reply']")) {{
            if (isInsideNested(btn)) continue;
            const aria = (btn.getAttribute("aria-label") || "").toLowerCase();
            const tid = btn.getAttribute("data-testid") || "";
            if (tid === "like" || aria.includes("like")) {{
              likes = Math.max(likes, parseCount(aria || btn.innerText));
            }} else if (tid === "retweet" || aria.includes("repost") || aria.includes("retweet")) {{
              retweets = Math.max(retweets, parseCount(aria || btn.innerText));
            }} else if (tid === "reply" || aria.includes("repl")) {{
              replies = Math.max(replies, parseCount(aria || btn.innerText));
            }}
          }}

          // Nested quoted post summary
          let quoteText = null;
          if (nestedArticles.length > 0) {{
            const q = extractArticleData(nestedArticles[0], false);
            if (q && q.text) {{
              quoteText = `@${{q.handle}} (${{q.id}}): ${{q.text}}`;
              for (const u of q.external_urls) pushUrl(u);
              if (q.id) pushUrl(`https://x.com/${{q.handle}}/status/${{q.id}}`);
              for (const p of q.photo_urls) {{
                if (!photoUrls.includes(p)) photoUrls.push(p);
              }}
              for (const vt of q.video_thumb_urls) {{
                if (!videoThumbUrls.includes(vt)) videoThumbUrls.push(vt);
              }}
            }}
          }}

          return {{
            id,
            author_name: authorName || handle || "Unknown",
            handle: handle || "unknown",
            created_at: createdAt,
            text,
            likes,
            retweets,
            replies,
            paid_partnership: paidPartnership,
            photo_urls: photoUrls,
            video_thumb_urls: videoThumbUrls,
            external_urls: externalUrls,
            is_quote_text: quoteText,
          }};
        }};

        const items = [];
        let hitDiscoverMore = false;
        const mainRoot = document.querySelector("main") || document.body;
        const walker = document.createTreeWalker(mainRoot, NodeFilter.SHOW_ELEMENT);
        let node;
        while ((node = walker.nextNode())) {{
          const tag = node.tagName.toLowerCase();
          if (tag === "article") {{
            if (node.parentElement && node.parentElement.closest("article")) continue;
            const parsed = extractArticleData(node, true);
            if (parsed) items.push(parsed);
          }} else if (["span", "h2", "h3", "div"].includes(tag)) {{
            const txt =
              node.childNodes.length === 1 && node.childNodes[0].nodeType === 3
                ? node.textContent.trim()
                : "";
            if (/^(discover more|related posts|more posts)$/i.test(txt)) {{
              hitDiscoverMore = true;
              break;
            }}
          }}
        }}
        return {{ items, articleTitle, articleBody, hitDiscoverMore }};
      }});
    }};

    let stalePasses = 0;
    for (let pass = 0; pass < 10; pass++) {{
      const before = collected.size;
      const res = await extractVisible();
      if (res.articleTitle && !dump.article_title) dump.article_title = res.articleTitle;
      if (res.articleBody && !dump.article_body) dump.article_body = res.articleBody;
      for (const item of res.items) {{
        const prev = collected.get(item.id);
        if (!prev || item.text.length > prev.text.length) {{
          collected.set(item.id, item);
        }}
      }}
      dump.scroll_passes = pass + 1;

      if (res.hitDiscoverMore) break;
      if (collected.size >= TARGET_TOTAL) break;
      if (collected.size === before && pass > 0) {{
        stalePasses++;
        if (stalePasses >= 2) break;
      }} else {{
        stalePasses = 0;
      }}

      await page.evaluate(() => {{
        window.scrollBy(0, Math.round(window.innerHeight * 0.88));
      }});
      await page.waitForTimeout(1200);
    }}

    dump.tweets = [...collected.values()];
    dump.ok = dump.tweets.length > 0;
    if (!dump.ok) {{
      dump.error = "No tweet articles found in DOM";
    }}
  }}
}} catch (err) {{
  dump.error = String(err && err.message ? err.message : err);
}} finally {{
  await fs.writeFile(OUT_FILE, JSON.stringify(dump, null, 2), "utf8");
  try {{
    await task.finish({{ keep: [] }});
  }} catch (_e) {{}}
}}
"#
    );

    let mut child = Command::new("ego-browser")
        .arg("nodejs")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to spawn `ego-browser nodejs` — is ego-browser installed?")?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(script.as_bytes())?;
    }

    let output = child.wait_with_output()?;
    if !out_file.exists() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        anyhow::bail!(
            "ego-browser exited ({}) without writing dump file. stderr: {} stdout: {}",
            output.status,
            stderr.trim(),
            stdout.trim()
        );
    }

    let raw = fs::read_to_string(&out_file)?;
    let _ = fs::remove_file(&out_file);
    let dump: EgoXDump =
        serde_json::from_str(&raw).context("failed parsing ego-browser JSON dump")?;
    Ok(dump)
}

fn resolve_tco_links(
    client: &Client,
    thread_chain: &mut [TweetRecord],
    reply_clusters: &mut [ReplyCluster],
) {
    let mut resolved_count = 0usize;
    let max_resolves = 15usize;

    let mut resolve_vec = |urls: &mut Vec<String>| {
        for u in urls.iter_mut() {
            if resolved_count >= max_resolves {
                break;
            }
            if u.contains("://t.co/") {
                resolved_count += 1;
                if let Ok(resp) = client.get(u.as_str()).send() {
                    let final_url = resp.url().to_string();
                    if final_url.starts_with("http") && !final_url.contains("://t.co/") {
                        *u = final_url;
                    }
                }
            }
        }
    };

    for post in thread_chain.iter_mut() {
        resolve_vec(&mut post.external_urls);
    }
    for cl in reply_clusters.iter_mut() {
        resolve_vec(&mut cl.comment.external_urls);
        for af in cl.author_followups.iter_mut() {
            resolve_vec(&mut af.external_urls);
        }
    }
}

pub fn fetch_tweet_public(client: &Client, status_id: &str) -> Result<TweetRecord> {
    if let Ok(rec) = fetch_via_fxtwitter(client, status_id) {
        return Ok(rec);
    }
    if let Ok(rec) = fetch_via_vxtwitter(client, status_id) {
        return Ok(rec);
    }
    fetch_via_syndication(client, status_id)
}

fn fetch_via_fxtwitter(client: &Client, status_id: &str) -> Result<TweetRecord> {
    let url = format!("https://api.fxtwitter.com/status/{}", status_id);
    let resp = client.get(&url).send()?;
    if !resp.status().is_success() {
        anyhow::bail!("FxTwitter HTTP {}", resp.status());
    }
    let val: Value = resp.json()?;
    let tw = val
        .get("tweet")
        .context("FxTwitter response missing tweet object")?;
    Ok(parse_fxtwitter_tweet(tw, "fxtwitter"))
}

fn parse_fxtwitter_tweet(tw: &Value, provider: &str) -> TweetRecord {
    let id = tw["id"].as_str().unwrap_or("").to_string();
    let author_name = tw["author"]["name"]
        .as_str()
        .unwrap_or("Unknown")
        .to_string();
    let handle = tw["author"]["screen_name"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();
    let created_at = tw["created_at"].as_str().unwrap_or("unknown").to_string();

    let mut text = tw["text"].as_str().unwrap_or("").to_string();
    let mut external_urls = Vec::new();
    if let Some(facets) = tw["raw_text"]["facets"].as_array() {
        for f in facets {
            if let Some(repl) = f["replacement"].as_str() {
                if repl.starts_with("http") {
                    external_urls.push(repl.to_string());
                }
            }
        }
    }

    let mut photo_urls = Vec::new();
    let mut video_thumb_urls = Vec::new();
    if let Some(photos) = tw["media"]["photos"].as_array() {
        for p in photos {
            if let Some(u) = p["url"].as_str() {
                photo_urls.push(u.to_string());
            }
        }
    }
    if let Some(videos) = tw["media"]["videos"].as_array() {
        for v in videos {
            if let Some(u) = v["thumbnail_url"].as_str() {
                video_thumb_urls.push(u.to_string());
            }
        }
    }
    if let Some(ext) = tw["media"]["external"]["url"].as_str() {
        if ext.starts_with("http") {
            external_urls.push(ext.to_string());
        }
    }

    let mut article_title = None;
    let mut article_body = None;
    if let Some(article) = tw.get("article").filter(|a| a.is_object()) {
        article_title = article["title"].as_str().map(|s| s.to_string());
        let mut blocks_text = Vec::new();
        if let Some(blocks) = article["content"]["blocks"].as_array() {
            for b in blocks {
                if let Some(bt) = b["text"].as_str() {
                    if !bt.trim().is_empty() {
                        blocks_text.push(bt.trim().to_string());
                    }
                }
            }
        }
        if !blocks_text.is_empty() {
            article_body = Some(blocks_text.join("\n\n"));
        } else if let Some(prev) = article["preview_text"].as_str() {
            article_body = Some(prev.to_string());
        }
        if let Some(cover) = article["cover_media"]["media_info"]["original_img_url"].as_str() {
            photo_urls.push(cover.to_string());
        }
    }

    if text.trim().is_empty() {
        if let Some(at) = &article_title {
            text = format!("(X Article: {})", at);
        }
    }

    let quote = tw
        .get("quote")
        .filter(|q| q.is_object())
        .map(|q| Box::new(parse_fxtwitter_tweet(q, provider)));

    TweetRecord {
        id,
        author_name,
        handle,
        created_at,
        text,
        article_title,
        article_body,
        likes: tw["likes"].as_u64().unwrap_or(0),
        retweets: tw["retweets"].as_u64().unwrap_or(0),
        replies: tw["replies"].as_u64().unwrap_or(0),
        views: tw["views"].as_u64().unwrap_or(0),
        paid_partnership: false,
        replying_to_status: tw["replying_to_status"].as_str().map(|s| s.to_string()),
        photo_urls,
        video_thumb_urls,
        external_urls,
        quote,
        source_provider: provider.to_string(),
    }
}

fn fetch_via_vxtwitter(client: &Client, status_id: &str) -> Result<TweetRecord> {
    let url = format!("https://api.vxtwitter.com/Twitter/status/{}", status_id);
    let resp = client.get(&url).send()?;
    if !resp.status().is_success() {
        anyhow::bail!("VxTwitter HTTP {}", resp.status());
    }
    let tw: Value = resp.json()?;
    let mut photo_urls = Vec::new();
    let mut video_thumb_urls = Vec::new();
    if let Some(arr) = tw["media_extended"].as_array() {
        for m in arr {
            let kind = m["type"].as_str().unwrap_or("");
            if kind == "image" {
                if let Some(u) = m["url"].as_str() {
                    photo_urls.push(u.to_string());
                }
            } else if let Some(u) = m["thumbnail_url"].as_str() {
                video_thumb_urls.push(u.to_string());
            }
        }
    }
    Ok(TweetRecord {
        id: tw["tweetID"].as_str().unwrap_or(status_id).to_string(),
        author_name: tw["user_name"].as_str().unwrap_or("Unknown").to_string(),
        handle: tw["user_screen_name"]
            .as_str()
            .unwrap_or("unknown")
            .to_string(),
        created_at: tw["date"].as_str().unwrap_or("unknown").to_string(),
        text: tw["text"].as_str().unwrap_or("").to_string(),
        article_title: None,
        article_body: None,
        likes: tw["likes"].as_u64().unwrap_or(0),
        retweets: tw["retweets"].as_u64().unwrap_or(0),
        replies: tw["replies"].as_u64().unwrap_or(0),
        views: 0,
        paid_partnership: false,
        replying_to_status: tw["replyingToID"].as_str().map(|s| s.to_string()),
        photo_urls,
        video_thumb_urls,
        external_urls: Vec::new(),
        quote: None,
        source_provider: "vxtwitter".to_string(),
    })
}

fn fetch_via_syndication(client: &Client, status_id: &str) -> Result<TweetRecord> {
    let url = format!(
        "https://cdn.syndication.twimg.com/tweet-result?id={}&token=x",
        status_id
    );
    let resp = client.get(&url).send()?;
    if !resp.status().is_success() {
        anyhow::bail!("Syndication HTTP {}", resp.status());
    }
    let tw: Value = resp.json()?;
    let mut photo_urls = Vec::new();
    if let Some(photos) = tw["photos"].as_array() {
        for p in photos {
            if let Some(u) = p["url"].as_str() {
                photo_urls.push(u.to_string());
            }
        }
    }
    let mut external_urls = Vec::new();
    if let Some(urls) = tw["entities"]["urls"].as_array() {
        for u in urls {
            if let Some(exp) = u["expanded_url"].as_str() {
                external_urls.push(exp.to_string());
            }
        }
    }
    Ok(TweetRecord {
        id: tw["id_str"].as_str().unwrap_or(status_id).to_string(),
        author_name: tw["user"]["name"].as_str().unwrap_or("Unknown").to_string(),
        handle: tw["user"]["screen_name"]
            .as_str()
            .unwrap_or("unknown")
            .to_string(),
        created_at: tw["created_at"].as_str().unwrap_or("unknown").to_string(),
        text: tw["text"].as_str().unwrap_or("").to_string(),
        article_title: None,
        article_body: None,
        likes: tw["favorite_count"].as_u64().unwrap_or(0),
        retweets: 0,
        replies: tw["conversation_count"].as_u64().unwrap_or(0),
        views: 0,
        paid_partnership: false,
        replying_to_status: tw["in_reply_to_status_id_str"]
            .as_str()
            .map(|s| s.to_string()),
        photo_urls,
        video_thumb_urls: Vec::new(),
        external_urls,
        quote: None,
        source_provider: "syndication".to_string(),
    })
}

fn guess_image_ext(url: &str) -> &'static str {
    let lower = url.to_ascii_lowercase();
    if lower.contains("format=png") || lower.ends_with(".png") {
        "png"
    } else if lower.contains("format=webp") || lower.ends_with(".webp") {
        "webp"
    } else {
        "jpg"
    }
}
