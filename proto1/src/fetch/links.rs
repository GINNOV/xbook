use crate::debug_log::log_debug;
use crate::fetch::{download_binary, find_duplicate_asset, http_client, truncate_str};
use crate::model::{PlannedLink, RunState, VisualAsset};
use anyhow::{Context, Result};
use regex::Regex;
use reqwest::blocking::Client;
use scraper::{Html, Selector};
use serde_json::Value;
use std::fs;
use std::path::Path;
use url::Url;

pub struct FetchedResource {
    pub url: String,
    pub title: String,
    pub kind: String,
    pub content: String,
    pub images: Vec<(String, String)>, // (rel_path, caption)
}

/// Strictly depth-1 fetch of only the AI-approved links from LinkPlan.
pub fn fetch_approved_links(state: &mut RunState) -> Result<Vec<FetchedResource>> {
    let plan_links = state.link_plan.pursue.clone();
    let cap = state.budget.max_links;
    let max_chars = state.budget.max_chars_per_resource;
    let client = http_client()?;

    let mut resources = Vec::new();
    let mut md = String::new();
    md.push_str(&format!("# Linked Resources (Depth 1) — `{}`\n\n", state.link_id));

    if plan_links.is_empty() {
        md.push_str("_(No external links were selected for pursuit.)_\n");
        fs::write(state.artifact_path("linked_resources"), md)?;
        return Ok(resources);
    }

    for (idx, planned) in plan_links.into_iter().take(cap).enumerate() {
        let num = idx + 1;
        match fetch_single_resource(&client, &planned, num, &state.assets_dir, max_chars) {
            Ok(res) => {
                md.push_str(&format!("## [Link #{}] {}\n\n", num, res.title));
                md.push_str(&format!("- **URL:** {}\n", res.url));
                md.push_str(&format!("- **Resource Type:** `{}`\n", res.kind));
                md.push_str(&format!("- **Why Pursued:** {}\n", planned.reason));
                md.push_str(&format!(
                    "- **Target Info:** {}\n",
                    planned.what_to_extract
                ));
                if !res.images.is_empty() {
                    md.push_str("- **Real Images Captured:**\n");
                    for (rel, cap_text) in &res.images {
                        md.push_str(&format!("  - `{}` — {}\n", rel, cap_text));
                        state.visuals.push(VisualAsset {
                            rel_path: rel.clone(),
                            annotated_rel_path: None,
                            origin: format!("linked_resource:Link #{}", num),
                            timestamp_sec: None,
                            description: cap_text.clone(),
                            relevance: format!("Discovered in {}", res.title),
                            annotations: Vec::new(),
                        });
                    }
                }
                md.push_str("\n### Extracted Content\n\n");
                md.push_str(&res.content);
                md.push_str("\n\n---\n\n");

                log_debug(
                    state,
                    "Stage 4: Fetch Links",
                    &format!("Fetched Link #{}", num),
                    format!(
                        "- URL: `{}`\n- Type: `{}`\n- Extracted {} chars, {} real image(s).",
                        res.url,
                        res.kind,
                        res.content.len(),
                        res.images.len()
                    ),
                );
                resources.push(res);
            }
            Err(err) => {
                md.push_str(&format!("## [Link #{}] (Fetch Failed)\n\n", num));
                md.push_str(&format!("- **URL:** {}\n", planned.url));
                md.push_str(&format!("- **Error:** {}\n\n---\n\n", err));
                log_debug(
                    state,
                    "Stage 4: Fetch Links",
                    &format!("Failed Link #{}", num),
                    format!("URL `{}` failed: {}", planned.url, err),
                );
            }
        }
    }

    fs::write(state.artifact_path("linked_resources"), md)?;
    Ok(resources)
}

fn fetch_single_resource(
    client: &Client,
    planned: &PlannedLink,
    idx: usize,
    assets_dir: &Path,
    max_chars: usize,
) -> Result<FetchedResource> {
    if let Some(status_id) = crate::model::extract_x_status_id(&planned.url) {
        return fetch_x_linked_post(client, &status_id, &planned.url, idx, assets_dir, max_chars);
    }
    if let Some((owner, repo)) = parse_github_repo(&planned.url) {
        return fetch_github_repo(client, &owner, &repo, &planned.url, idx, assets_dir, max_chars);
    }
    fetch_webpage(client, &planned.url, idx, assets_dir, max_chars)
}

fn fetch_x_linked_post(
    client: &Client,
    status_id: &str,
    original_url: &str,
    idx: usize,
    assets_dir: &Path,
    max_chars: usize,
) -> Result<FetchedResource> {
    let run_dir = assets_dir.parent().unwrap_or(assets_dir);

    // Prefer Ego Lite so a linked/quoted X announcement captures the contiguous author self-thread
    // AND conversation-grouped replies (keeping author replies nested under the commenters they answered).
    if let Ok(dump) = crate::fetch::x::fetch_x_via_ego_browser(original_url, status_id, run_dir, 12)
    {
        if dump.ok && !dump.tweets.is_empty() {
            let ordered: Vec<_> = dump
                .tweets
                .into_iter()
                .map(|it| crate::fetch::x::ego_item_to_record(it, None, None))
                .collect();
            let (author_thread, reply_clusters) =
                crate::fetch::x::split_thread_and_conversations(ordered, status_id);

            let root = author_thread
                .iter()
                .find(|t| t.id == status_id)
                .or_else(|| author_thread.first())
                .context("empty linked X thread")?;

            let mut content = format!(
                "**Author:** {} (@{}) | **Author self-thread posts:** {} | **Community reply clusters:** {}\n\n",
                root.author_name,
                root.handle,
                author_thread.len(),
                reply_clusters.len()
            );

            let mut all_media = Vec::new();
            for (i, p) in author_thread.iter().enumerate() {
                content.push_str(&format!(
                    "#### Author Post #{} ({}) — {} likes\n\n{}\n\n",
                    i + 1,
                    p.created_at,
                    p.likes,
                    p.text
                ));
                if !p.external_urls.is_empty() {
                    content.push_str("**Links:** ");
                    content.push_str(&p.external_urls.join(", "));
                    content.push_str("\n\n");
                }
                all_media.extend(p.photo_urls.iter().cloned());
                all_media.extend(p.video_thumb_urls.iter().cloned());
            }

            if !reply_clusters.is_empty() {
                content.push_str("#### Notable Community Exchanges on Linked Post\n\n");
                for cl in reply_clusters.iter().take(6) {
                    let r = &cl.comment;
                    content.push_str(&format!(
                        "- **@{}** ({} likes): {}\n",
                        r.handle,
                        r.likes,
                        r.text.replace('\n', " ")
                    ));
                    for af in &cl.author_followups {
                        content.push_str(&format!(
                            "  - **↳ @{} replied directly:** {}\n",
                            af.handle,
                            af.text.replace('\n', " ")
                        ));
                    }
                }
            }

            let mut images = Vec::new();
            for (i_idx, img_url) in all_media.into_iter().take(2).enumerate() {
                let ext = guess_img_ext(&img_url);
                let fname = format!("link_{:02}_x_{:02}.{}", idx, i_idx + 1, ext);
                let dest = assets_dir.join(&fname);
                if download_binary(client, &img_url, &dest, 10_000_000).is_ok() {
                    if find_duplicate_asset(assets_dir, &dest).is_some() {
                        let _ = fs::remove_file(&dest);
                    } else {
                        images.push((
                            format!("assets/{}", fname),
                            format!("Media from @{}'s linked X thread ({})", root.handle, status_id),
                        ));
                    }
                }
            }

            return Ok(FetchedResource {
                url: original_url.to_string(),
                title: format!("X Thread by @{} ({})", root.handle, status_id),
                kind: "x_thread".to_string(),
                content: truncate_str(&content, max_chars),
                images,
            });
        }
    }

    // Fallback to public FxTwitter single post
    let tweet = crate::fetch::x::fetch_tweet_public(client, status_id)?;
    let mut content = format!(
        "**Author:** {} (@{}) | **Posted:** {} | {} likes, {} reposts, {} replies\n\n{}\n",
        tweet.author_name,
        tweet.handle,
        tweet.created_at,
        tweet.likes,
        tweet.retweets,
        tweet.replies,
        tweet.text
    );
    if !tweet.external_urls.is_empty() {
        content.push_str("\n**Links in post:**\n");
        for u in &tweet.external_urls {
            content.push_str(&format!("- {}\n", u));
        }
    }
    if let (Some(atitle), Some(abody)) = (&tweet.article_title, &tweet.article_body) {
        content.push_str(&format!("\n### Attached Article: {}\n\n{}\n", atitle, abody));
    }

    let mut images = Vec::new();
    for (i_idx, img_url) in tweet
        .photo_urls
        .iter()
        .chain(tweet.video_thumb_urls.iter())
        .take(2)
        .enumerate()
    {
        let ext = guess_img_ext(img_url);
        let fname = format!("link_{:02}_x_{:02}.{}", idx, i_idx + 1, ext);
        let dest = assets_dir.join(&fname);
        if download_binary(client, img_url, &dest, 10_000_000).is_ok() {
            if find_duplicate_asset(assets_dir, &dest).is_some() {
                let _ = fs::remove_file(&dest);
            } else {
                images.push((
                    format!("assets/{}", fname),
                    format!("Media from @{}'s linked X post ({})", tweet.handle, status_id),
                ));
            }
        }
    }

    Ok(FetchedResource {
        url: original_url.to_string(),
        title: format!("X Post by @{} ({})", tweet.handle, status_id),
        kind: "x_post".to_string(),
        content: truncate_str(&content, max_chars),
        images,
    })
}

fn parse_github_repo(url_str: &str) -> Option<(String, String)> {
    let parsed = Url::parse(url_str).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host != "github.com" && host != "www.github.com" {
        return None;
    }
    let segs: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return None;
    }
    let owner = segs[0];
    let repo = segs[1].trim_end_matches(".git");
    let reserved = [
        "features",
        "topics",
        "trending",
        "marketplace",
        "explore",
        "orgs",
        "settings",
        "sponsors",
        "login",
    ];
    if reserved.contains(&owner) {
        return None;
    }
    // Only treat root repo URLs (or /tree/<branch>) as repo README fetches
    if segs.len() > 2 && segs[2] != "tree" {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

fn fetch_github_repo(
    client: &Client,
    owner: &str,
    repo: &str,
    original_url: &str,
    idx: usize,
    assets_dir: &Path,
    max_chars: usize,
) -> Result<FetchedResource> {
    let api_url = format!("https://api.github.com/repos/{}/{}", owner, repo);
    let mut default_branch = "main".to_string();
    let mut header_info = String::new();

    if let Ok(resp) = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
    {
        if resp.status().is_success() {
            if let Ok(val) = resp.json::<Value>() {
                let desc = val["description"].as_str().unwrap_or("");
                let stars = val["stargazers_count"].as_u64().unwrap_or(0);
                let lang = val["language"].as_str().unwrap_or("unknown");
                let homepage = val["homepage"].as_str().unwrap_or("");
                if let Some(br) = val["default_branch"].as_str() {
                    default_branch = br.to_string();
                }
                header_info.push_str(&format!(
                    "**GitHub Repository:** `{}/{}` | Stars: {} | Primary Language: {}\n",
                    owner, repo, stars, lang
                ));
                if !desc.is_empty() {
                    header_info.push_str(&format!("**Description:** {}\n", desc));
                }
                if !homepage.is_empty() {
                    header_info.push_str(&format!("**Homepage:** {}\n", homepage));
                }
                header_info.push('\n');
            }
        }
    }

    // Fetch raw README
    let readme_candidates = [
        format!(
            "https://raw.githubusercontent.com/{}/{}/{}/README.md",
            owner, repo, default_branch
        ),
        format!(
            "https://raw.githubusercontent.com/{}/{}/main/README.md",
            owner, repo
        ),
        format!(
            "https://raw.githubusercontent.com/{}/{}/master/README.md",
            owner, repo
        ),
        format!(
            "https://raw.githubusercontent.com/{}/{}/{}/readme.md",
            owner, repo, default_branch
        ),
    ];

    let mut readme_text = String::new();
    for rurl in &readme_candidates {
        if let Ok(resp) = client.get(rurl).send() {
            if resp.status().is_success() {
                if let Ok(txt) = resp.text() {
                    if !txt.trim().is_empty() {
                        readme_text = txt;
                        break;
                    }
                }
            }
        }
    }

    // Extract up to 2 genuine images (diagrams/screenshots, not shields/badges) from README
    let mut images = Vec::new();
    if !readme_text.is_empty() {
        let img_candidates = extract_markdown_images(&readme_text, owner, repo, &default_branch);
        for (i_idx, (alt, img_url)) in img_candidates.into_iter().enumerate() {
            if images.len() >= 2 {
                break;
            }
            let ext = guess_img_ext(&img_url);
            let fname = format!("link_{:02}_img_{:02}.{}", idx, i_idx + 1, ext);
            let dest = assets_dir.join(&fname);
            if download_binary(client, &img_url, &dest, 10_000_000).is_ok() {
                if let Ok((w, h)) = image::image_dimensions(&dest) {
                    if w >= 300 && h >= 180 {
                        let caption = if alt.is_empty() {
                            format!("Image from {}/{} README ({}x{})", owner, repo, w, h)
                        } else {
                            format!("{} ({}x{} from {}/{})", alt, w, h, owner, repo)
                        };
                        images.push((format!("assets/{}", fname), caption));
                        continue;
                    }
                }
                let _ = fs::remove_file(&dest);
            }
        }
    }

    let mut content = header_info;
    if readme_text.is_empty() {
        content.push_str("_(Could not retrieve README.md from repository.)_");
    } else {
        content.push_str(&truncate_str(&readme_text, max_chars));
    }

    Ok(FetchedResource {
        url: original_url.to_string(),
        title: format!("GitHub: {}/{}", owner, repo),
        kind: "github_repo".to_string(),
        content,
        images,
    })
}

fn extract_markdown_images(
    md: &str,
    owner: &str,
    repo: &str,
    branch: &str,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let md_re = Regex::new(r#"!\[([^\]]*)\]\(([^)\s]+)"#).expect("md img regex");
    let html_re = Regex::new(r#"<img[^>]+src=["']([^"']+)["']"#).expect("html img regex");

    for cap in md_re.captures_iter(md) {
        let alt = cap[1].trim().to_string();
        let raw_url = cap[2].trim();
        if let Some(resolved) = resolve_readme_image(raw_url, owner, repo, branch) {
            out.push((alt, resolved));
        }
    }
    for cap in html_re.captures_iter(md) {
        let raw_url = cap[1].trim();
        if let Some(resolved) = resolve_readme_image(raw_url, owner, repo, branch) {
            if !out.iter().any(|(_, u)| u == &resolved) {
                out.push((String::new(), resolved));
            }
        }
    }
    out
}

fn resolve_readme_image(raw: &str, owner: &str, repo: &str, branch: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    // Skip badges, SVG shields, tracking pixels, sponsor icons
    let skip_pats = [
        "shields.io",
        "badgen.net",
        "badge",
        "codecov.io",
        "travis-ci",
        "circleci",
        "github.com/workflows",
        "/actions/workflows/",
        "star-history",
        "buymeacoffee",
        "ko-fi",
        "patreon",
        "discord.com/api/guilds",
        ".svg",
    ];
    if skip_pats.iter().any(|p| lower.contains(p)) {
        return None;
    }

    if raw.starts_with("http://") || raw.starts_with("https://") {
        // Convert github.com/owner/repo/blob/... to raw.githubusercontent.com
        if raw.contains("github.com/") && raw.contains("/blob/") {
            let converted = raw
                .replace("https://github.com/", "https://raw.githubusercontent.com/")
                .replace("/blob/", "/");
            return Some(converted);
        }
        return Some(raw.to_string());
    }

    let cleaned = raw.trim_start_matches("./").trim_start_matches('/');
    if cleaned.is_empty() {
        return None;
    }
    Some(format!(
        "https://raw.githubusercontent.com/{}/{}/{}/{}",
        owner, repo, branch, cleaned
    ))
}

fn fetch_webpage(
    client: &Client,
    url_str: &str,
    idx: usize,
    assets_dir: &Path,
    max_chars: usize,
) -> Result<FetchedResource> {
    let resp = client
        .get(url_str)
        .send()
        .with_context(|| format!("failed to fetch {}", url_str))?;
    if !resp.status().is_success() {
        anyhow::bail!("HTTP {} for {}", resp.status(), url_str);
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if !content_type.contains("text/") && !content_type.contains("json") && !content_type.contains("xml") && !content_type.is_empty() {
        return Ok(FetchedResource {
            url: url_str.to_string(),
            title: url_str.to_string(),
            kind: format!("binary ({})", content_type),
            content: format!("_(Non-HTML resource with Content-Type `{}`; metadata recorded only.)_", content_type),
            images: Vec::new(),
        });
    }

    let body = resp.text()?;
    if content_type.contains("text/plain") || content_type.contains("text/markdown") {
        return Ok(FetchedResource {
            url: url_str.to_string(),
            title: url_str.to_string(),
            kind: "plain_text".to_string(),
            content: truncate_str(&body, max_chars),
            images: Vec::new(),
        });
    }

    let doc = Html::parse_document(&body);
    let title_sel = Selector::parse("title").unwrap();
    let title = doc
        .select(&title_sel)
        .next()
        .map(|el| el.text().collect::<String>().trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| url_str.to_string());

    let meta_desc_sel = Selector::parse(r#"meta[name="description"], meta[property="og:description"]"#).unwrap();
    let meta_desc = doc
        .select(&meta_desc_sel)
        .next()
        .and_then(|el| el.value().attr("content"))
        .unwrap_or("")
        .trim()
        .to_string();

    // Extract main readable text from <article>, <main>, or <body>
    let main_text = extract_readable_text(&doc);
    let mut content = String::new();
    if !meta_desc.is_empty() {
        content.push_str(&format!("**Meta Description:** {}\n\n", meta_desc));
    }
    content.push_str(&truncate_str(&main_text, max_chars));

    // Try downloading 1 meaningful og:image if large enough
    let mut images = Vec::new();
    let og_sel = Selector::parse(r#"meta[property="og:image"], meta[name="twitter:image"]"#).unwrap();
    if let Some(og_url_raw) = doc
        .select(&og_sel)
        .next()
        .and_then(|el| el.value().attr("content"))
    {
        if let Ok(base) = Url::parse(url_str) {
            if let Ok(resolved) = base.join(og_url_raw) {
                let u = resolved.to_string();
                let lower = u.to_ascii_lowercase();
                if !lower.ends_with(".svg") && !lower.contains("favicon") {
                    let ext = guess_img_ext(&u);
                    let fname = format!("link_{:02}_og.{}", idx, ext);
                    let dest = assets_dir.join(&fname);
                    if download_binary(client, &u, &dest, 10_000_000).is_ok() {
                        if let Ok((w, h)) = image::image_dimensions(&dest) {
                            if w >= 400 && h >= 200 {
                                images.push((
                                    format!("assets/{}", fname),
                                    format!("Page preview image from {} ({}x{})", title, w, h),
                                ));
                            } else {
                                let _ = fs::remove_file(&dest);
                            }
                        } else {
                            let _ = fs::remove_file(&dest);
                        }
                    }
                }
            }
        }
    }

    Ok(FetchedResource {
        url: url_str.to_string(),
        title,
        kind: "webpage".to_string(),
        content,
        images,
    })
}

fn extract_readable_text(doc: &Html) -> String {
    let container_selectors = ["article", "main", "[role=\"main\"]", "body"];
    let block_sel = Selector::parse("h1, h2, h3, h4, p, li, pre, code, blockquote").unwrap();

    for sel_str in container_selectors {
        let Ok(sel) = Selector::parse(sel_str) else {
            continue;
        };
        if let Some(root) = doc.select(&sel).next() {
            let mut lines = Vec::new();
            let mut prev = String::new();
            for el in root.select(&block_sel) {
                let tag = el.value().name();
                let raw: String = el.text().collect::<Vec<_>>().join(" ");
                let clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                if clean.len() < 15 && !matches!(tag, "h1" | "h2" | "h3" | "pre" | "code") {
                    continue;
                }
                if clean == prev || clean.is_empty() {
                    continue;
                }
                prev = clean.clone();
                match tag {
                    "h1" => lines.push(format!("# {}", clean)),
                    "h2" => lines.push(format!("## {}", clean)),
                    "h3" | "h4" => lines.push(format!("### {}", clean)),
                    "li" => lines.push(format!("- {}", clean)),
                    "blockquote" => lines.push(format!("> {}", clean)),
                    "pre" => lines.push(format!("```\n{}\n```", clean)),
                    _ => lines.push(clean),
                }
            }
            if !lines.is_empty() {
                return lines.join("\n\n");
            }
        }
    }
    String::new()
}

fn guess_img_ext(url: &str) -> &'static str {
    let lower = url.to_ascii_lowercase();
    let path = lower.split('?').next().unwrap_or(&lower);
    if path.ends_with(".png") {
        "png"
    } else if path.ends_with(".webp") {
        "webp"
    } else {
        "jpg"
    }
}
