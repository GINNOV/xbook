use crate::debug_log::log_debug;
use crate::model::{RunState, VisualAsset, extract_x_status_id};
use anyhow::Result;
use serde::Deserialize;
use serde_json::json;
use std::fs;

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

    let mut resources = Vec::new();
    let mut md = String::new();
    md.push_str(&format!(
        "# Linked Resources (Depth 1) — `{}`\n\n",
        state.link_id
    ));

    if plan_links.is_empty() {
        md.push_str("_(No external links were selected for pursuit.)_\n");
        fs::write(state.artifact_path("linked_resources"), md)?;
        return Ok(resources);
    }

    for (idx, planned) in plan_links.into_iter().take(cap).enumerate() {
        let num = idx + 1;
        match fetch_single_resource(state, &planned.url, num) {
            Ok(res) => {
                md.push_str(&format!("## [Link #{}] {}\n\n", num, res.title));
                md.push_str(&format!("- **URL:** {}\n", res.url));
                md.push_str(&format!("- **Resource Type:** `{}`\n", res.kind));
                md.push_str(&format!("- **Original link:** {}\n", planned.url));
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
                            source: None,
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
                state
                    .capture_gaps
                    .push(crate::evidence::Gap::Unavailable(format!("Link #{num}")));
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

#[derive(Deserialize)]
struct PageImage {
    url: String,
    caption: String,
}

#[derive(Deserialize)]
struct PageContent {
    #[serde(default)]
    hidden: bool,
    language: Option<String>,
    title: String,
    url: String,
    content: String,
    images: Vec<PageImage>,
}

fn fetch_single_resource(state: &mut RunState, url: &str, num: usize) -> Result<FetchedResource> {
    let page = if let Some(id) = extract_x_status_id(url) {
        let post = super::x::single_post(state, url, &id)?;
        PageContent {
            hidden: post.hidden,
            language: post.language.clone(),
            title: post.title(),
            url: url.into(),
            content: post.markdown(),
            images: post
                .photo_urls
                .into_iter()
                .map(|url| PageImage {
                    url,
                    caption: "Attached X image".into(),
                })
                .collect(),
        }
    } else {
        state
            .jobs
            .read(&state.run_dir, url, json!({"type":"resource"}))?
    };
    if page.hidden {
        state
            .capture_gaps
            .push(crate::evidence::Gap::HiddenSection(format!("Link #{num}")));
    }
    let mut images = Vec::new();
    for (i, image) in page.images.into_iter().take(2).enumerate() {
        let rel = format!(
            "assets/link_{num}_{}.{}",
            i + 1,
            super::image::guess_ext(&image.url)
        );
        let path = state.run_dir.join(&rel);
        match state.jobs.image(&image.url, &path) {
            Ok(_) if super::find_duplicate_asset(&state.assets_dir, &path).is_some() => {
                fs::remove_file(path)?;
            }
            Ok(_) => images.push((rel, image.caption)),
            Err(e) => log_debug(
                state,
                "Ego Lite",
                "Linked image unavailable",
                format!("Link #{num}: {e}"),
            ),
        }
    }
    Ok(FetchedResource {
        title: page.title,
        url: page.url,
        kind: page
            .language
            .map_or_else(|| "Ego Lite".into(), |lang| format!("Ego Lite · {lang}")),
        content: page.content,
        images,
    })
}
