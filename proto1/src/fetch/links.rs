use super::{ego::public_url, find_duplicate_asset, is_noise_url};
use crate::budget::Research;
use crate::evidence::{
    Gap, Outline,
    research::{Decision, Media, Visit},
};
use crate::model::{PlannedLink, RunState, VisualAsset, extract_x_status_id, extract_youtube_id};
use anyhow::Result;
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashSet, fs, time::Instant};

fn identity(raw: &str) -> Option<String> {
    if !public_url(raw) || is_noise_url(raw).is_some() {
        return None;
    }
    if let Some(id) = extract_x_status_id(raw) {
        return Some(format!("x:{id}"));
    }
    if let Some(id) = extract_youtube_id(raw) {
        return Some(format!("youtube:{id}"));
    }
    let mut url = url::Url::parse(raw).ok()?;
    // The resource adapter permits an HTTP upgrade and a trailing slash,
    // but no change of host, query or document path.
    url.set_scheme("https").ok()?;
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&path);
    Some(url.into())
}

pub fn fetch_approved_links(state: &mut RunState, outline: &mut Outline) -> Result<()> {
    let roots = state
        .link_plan
        .pursue
        .clone()
        .into_iter()
        .map(|plan| (plan, None))
        .collect();
    visit_links(state, outline, roots)
}

pub fn retry_missing(state: &mut RunState, outline: &mut Outline) -> Result<()> {
    if state.budget.max_links == 0 {
        return Ok(());
    }
    let roots = outline
        .research
        .iter()
        .filter(|v| v.resolved_url.is_none())
        .map(|v| {
            (
                PlannedLink {
                    url: v.original_url.clone(),
                    reason: String::new(),
                    primary: v.primary
                        || state
                            .link_plan
                            .pursue
                            .iter()
                            .any(|p| p.url == v.original_url && p.primary),
                    historical: v.historical.clone(),
                    audience: Some(v.audience.clone()),
                    what_to_extract: v.question.clone(),
                },
                Some(v.id),
            )
        })
        .collect();
    visit_links(state, outline, roots)
}

fn visit_links(
    state: &mut RunState,
    outline: &mut Outline,
    roots: Vec<(PlannedLink, Option<usize>)>,
) -> Result<()> {
    if roots.is_empty() && !outline.research.is_empty() {
        return Ok(());
    }
    let mut seen: HashSet<_> = identity(&state.input).into_iter().collect();
    seen.extend(
        outline
            .research
            .iter()
            .filter_map(|v| identity(v.resolved_url.as_ref()?)),
    );
    let mut answered = HashSet::new();
    let mut md = if outline.research.is_empty() {
        String::new()
    } else {
        fs::read_to_string(state.artifact_path("linked_resources"))?
    };
    let cap = state.budget.max_links;
    let depth_limit = state.budget.profile.limits().depth;
    'roots: for (root, retry) in roots {
        let mut planned = root;
        let (mut parent, start) = retry
            .map(|id| {
                let v = &outline.research[id - 1];
                (v.parent, v.depth)
            })
            .unwrap_or((0, 1));
        for depth in start..=depth_limit {
            let question = planned.what_to_extract.trim().to_owned();
            let Some(key) = identity(&planned.url) else {
                break;
            };
            if question.is_empty() || answered.contains(&question) || !seen.insert(key.clone()) {
                break;
            }
            if retry.is_none() && outline.research.len() >= cap {
                outline
                    .gaps
                    .push(Gap::ExtractionLimit(format!("Page limit ({cap})")));
                if parent != 0 {
                    outline.research[parent - 1].stop = "page limit".into();
                }
                break 'roots;
            }
            let id = retry.unwrap_or(outline.research.len() + 1);
            let mut visit = Visit {
                id,
                parent,
                depth,
                question,
                audience: planned.audience.unwrap_or_else(|| "beginner".into()),
                historical: planned.historical,
                original_url: planned.url.clone(),
                resolved_url: None,
                retrieved_on: Utc::now().date_naive(),
                media: vec![],
                evidence: vec![],
                retries: 0,
                elapsed_ms: 0,
                stop: String::new(),
                content: None,
                primary: planned.primary,
            };
            let Some(page) = attempt(state, &key, &mut visit)? else {
                if retry.is_some() {
                    break;
                }
                outline.gaps.push(Gap::Unavailable(format!("Link #{id}")));
                outline.research.push(visit);
                break;
            };
            visit.resolved_url = Some(page.url.clone());
            if identity(&page.url)
                .is_none_or(|final_key| final_key != key && !seen.insert(final_key))
            {
                if retry.is_some() {
                    break;
                }
                visit.stop = "duplicate destination".into();
                outline.research.push(visit);
                break;
            }
            if retry.is_some() {
                outline
                    .gaps
                    .retain(|g| !matches!(g, Gap::Unavailable(s) if *s == format!("Link #{id}")));
            }
            if page.hidden {
                outline.gaps.push(Gap::HiddenSection(format!("Link #{id}")));
            }
            let text = format!(
                "## [Link #{id}] {}\n- **URL:** {}\n- **Original link:** {}\n\n{}\n\n",
                page.title, page.url, planned.url, page.content
            );
            let offset = md.len();
            md.push_str(&text);
            let next = outline.analyse_page(
                state,
                text,
                &page.content,
                offset,
                &mut visit,
                planned.primary && extract_x_status_id(&page.url).is_none(),
            )?;
            if !visit.evidence.is_empty() {
                capture_media(state, &mut visit, page.images)?;
            }
            let has = |decision| visit.evidence.iter().any(|c| c.decision == decision);
            visit.stop = if has(Decision::Conflict) {
                outline.gaps.push(Gap::Unavailable(format!(
                    "Link #{id}: conflicting evidence"
                )));
                "conflict"
            } else if has(Decision::VerifiedChange) || has(Decision::Supplement) && next.is_none() {
                answered.insert(visit.question.clone());
                "adequate evidence"
            } else if let Some(target) = next {
                if retry.is_some() {
                    "additional research needs refresh"
                } else if depth >= depth_limit {
                    "depth limit"
                } else if identity(&target.url).is_none_or(|key| seen.contains(&key)) {
                    "duplicate or excluded"
                } else {
                    planned = target;
                    parent = id;
                    visit.stop = "follow".into();
                    outline.research.push(visit);
                    continue;
                }
            } else {
                "no gain"
            }
            .into();
            if !matches!(visit.stop.as_str(), "adequate evidence" | "conflict") {
                outline
                    .gaps
                    .push(Gap::Unavailable(format!("Link #{id}: {}", visit.stop)));
            }
            if retry.is_some() {
                outline.research[id - 1] = visit;
            } else {
                outline.research.push(visit);
            }
            break;
        }
    }
    fs::write(state.artifact_path("linked_resources"), md)?;
    Ok(())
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
    title: String,
    url: String,
    content: String,
    images: Vec<PageImage>,
}

fn attempt(state: &mut RunState, key: &str, visit: &mut Visit) -> Result<Option<PageContent>> {
    while state
        .jobs
        .admit_page(key, visit.depth, state.budget.max_links)?
    {
        let start = Instant::now();
        let result = read_page(state, &visit.original_url);
        let elapsed = start.elapsed();
        visit.elapsed_ms += elapsed.as_millis() as u64;
        visit.retries += usize::from(state.jobs.finish_page(elapsed)?);
        state.jobs.gate()?;
        match result {
            Ok(page) => return Ok(Some(page)),
            Err(e) if e.to_string() == "Ego Lite: unavailable: temporary" => continue,
            Err(_) => {
                visit.stop = "unavailable".into();
                return Ok(None);
            }
        }
    }
    visit.stop = "page or recovery limit".into();
    Ok(None)
}

fn read_page(state: &mut RunState, url: &str) -> Result<PageContent> {
    if let Some(id) = extract_x_status_id(url) {
        let post = super::x::single_post(state, url, &id)?;
        Ok(PageContent {
            hidden: post.hidden,
            title: post.title(),
            url: post.resolved_url.clone().unwrap_or_else(|| url.into()),
            content: post.markdown(),
            images: post
                .photo_urls
                .into_iter()
                .map(|url| PageImage {
                    url,
                    caption: "Attached X image".into(),
                })
                .collect(),
        })
    } else {
        state
            .jobs
            .read(&state.run_dir, url, json!({"type":"resource"}))
    }
}

fn capture_media(state: &mut RunState, visit: &mut Visit, images: Vec<PageImage>) -> Result<()> {
    let id = visit.id;
    for (i, image) in images
        .into_iter()
        .filter(|i| public_url(&i.url))
        .take(2)
        .enumerate()
    {
        if state.jobs.ledger().candidates_used() >= state.budget.profile.limits().candidates {
            break;
        }
        state.jobs.charge(Research::Candidates(1))?;
        let rel = format!(
            "assets/link_{id}_{}.{}",
            i + 1,
            super::image::guess_ext(&image.url)
        );
        let path = state.run_dir.join(&rel);
        let start = Instant::now();
        let result = state.jobs.image(&image.url, &path);
        state.jobs.gate()?;
        let mut media = Media {
            url: image.url,
            elapsed_ms: start.elapsed().as_millis() as u64,
            bytes: 0,
            asset: None,
        };
        if let Ok(bytes) = result {
            media.bytes = bytes;
            if let Some(existing) = find_duplicate_asset(&state.assets_dir, &path) {
                fs::remove_file(path)?;
                media.asset = Some(existing);
            } else {
                media.asset = Some(rel.clone());
                state.visuals.push(VisualAsset {
                    rel_path: rel,
                    annotated_rel_path: None,
                    origin: format!("linked_resource:Link #{id}"),
                    timestamp_sec: None,
                    description: image.caption,
                    relevance: visit.question.clone(),
                    source: None,
                    annotations: Vec::new(),
                });
            }
        }
        visit.media.push(media);
    }
    Ok(())
}
