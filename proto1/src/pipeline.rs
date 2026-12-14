use crate::ai::{call_text, call_vision, parse_json_from_llm};
use crate::annotate::annotate_image;
use crate::debug_log::log_debug;
use crate::fetch::image::{ingest_image, run_tesseract_ocr};
use crate::fetch::links::fetch_approved_links;
use crate::fetch::x::ingest_x;
use crate::fetch::youtube::{extract_youtube_frame, ingest_youtube};
use crate::fetch::{dedup_candidates, extract_urls_from_text, is_noise_url, truncate_str};
use crate::model::{
    format_timestamp, AnnotationSpec, CandidateUrl, LinkKind, LinkPlan, RunState, SkippedLink,
    StageId, StageStatus, VisualAsset,
};
use anyhow::Result;
use chrono::Utc;
use regex::Regex;
use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

/// Run all 6 stages sequentially. Errors in optional stages (e.g. a single frame extraction)
/// are handled gracefully and logged to `<link_id>_debug.md`.
pub fn run_all_stages(state: &mut RunState, on_progress: &mut dyn FnMut(&RunState)) -> Result<()> {
    for stage in StageId::ALL {
        let res = run_stage(state, stage, on_progress);
        if let Err(err) = res {
            let msg = format!("{}", err);
            state.set_stage(stage, StageStatus::Failed(truncate_str(&msg, 72)));
            state.last_message = format!("Stage {} failed: {}", stage.number(), msg);
            log_debug(
                state,
                &format!("Stage {}: {}", stage.number(), stage.label()),
                "Stage failed",
                format!("Error: `{}`", msg),
            );
            on_progress(state);
            // Abort remaining stages if Stage 1 (Ingest) failed — nothing to synthesize
            if stage == StageId::Ingest {
                return Err(err);
            }
        }
    }
    Ok(())
}

pub fn run_stage(
    state: &mut RunState,
    stage: StageId,
    on_progress: &mut dyn FnMut(&RunState),
) -> Result<()> {
    fs::create_dir_all(&state.assets_dir)?;
    state.set_stage(stage, StageStatus::Running);
    state.last_message = format!("Running Stage {}: {}...", stage.number(), stage.label());
    on_progress(state);

    let t0 = Instant::now();
    let outcome = match stage {
        StageId::Ingest => stage_ingest(state),
        StageId::OcrAndVision => stage_ocr_and_vision(state),
        StageId::PlanLinks => stage_plan_links(state),
        StageId::FetchLinks => stage_fetch_links(state),
        StageId::Visuals => stage_visuals(state),
        StageId::Synthesize => stage_synthesize(state),
    };

    let elapsed = t0.elapsed().as_secs_f32();
    match outcome {
        Ok(status) => {
            let timed_status = match status {
                StageStatus::Done(msg) => StageStatus::Done(format!("{} ({:.1}s)", msg, elapsed)),
                StageStatus::Skipped(msg) => StageStatus::Skipped(msg),
                other => other,
            };
            state.last_message = format!(
                "Stage {} {}: {}",
                stage.number(),
                stage.label(),
                timed_status.detail()
            );
            state.set_stage(stage, timed_status);
            let _ = crate::debug_log::flush_debug_file(state);
            on_progress(state);
            Ok(())
        }
        Err(err) => {
            state.set_stage(
                stage,
                StageStatus::Failed(truncate_str(&err.to_string(), 72)),
            );
            state.last_message = format!("Stage {} failed: {}", stage.number(), err);
            log_debug(
                state,
                &format!("Stage {}: {}", stage.number(), stage.label()),
                "Stage failed",
                format!("Error after {:.1}s: `{}`", elapsed, err),
            );
            on_progress(state);
            Err(err)
        }
    }
}

fn stage_ingest(state: &mut RunState) -> Result<StageStatus> {
    match state.kind {
        LinkKind::YouTube => {
            let s = ingest_youtube(state)?;
            Ok(StageStatus::Done(format!(
                "{} transcript blocks, {} comments, {} URLs",
                s.transcript_lines, s.comment_count, s.candidate_url_count
            )))
        }
        LinkKind::X => {
            let s = ingest_x(state)?;
            Ok(StageStatus::Done(format!(
                "{} via {}, {} replies, {} media",
                s.thread_posts,
                s.provider,
                s.replies_captured,
                s.media_downloaded.len()
            )))
        }
        LinkKind::Image => {
            let dest = ingest_image(state)?;
            let name = dest
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            Ok(StageStatus::Done(format!("loaded {}", name)))
        }
    }
}

#[derive(Debug, Deserialize)]
struct VisionOcrOutput {
    visual_description: String,
    cleaned_text: String,
    #[serde(default)]
    inferred_urls: Vec<String>,
    #[serde(default)]
    inferred_entities: Vec<String>,
    #[serde(default)]
    annotations: Vec<AnnotationSpec>,
}

fn stage_ocr_and_vision(state: &mut RunState) -> Result<StageStatus> {
    // Find input_image.* or x_media_* images in assets/
    let target_images = discover_primary_images(state);
    if target_images.is_empty() {
        let reason = match state.kind {
            LinkKind::YouTube => "handled in Stage 5 (YouTube keyframes)".to_string(),
            _ => "no attached images found".to_string(),
        };
        log_debug(state, "Stage 2: OCR & Vision", "Skipped", reason.clone());
        return Ok(StageStatus::Skipped(reason));
    }

    let mut md = String::new();
    md.push_str(&format!("# Image OCR & Visual Extraction — `{}`\n\n", state.link_id));

    let mut new_candidates = Vec::new();
    let mut processed = 0usize;

    for img_path in target_images.iter().take(4) {
        processed += 1;
        let rel = img_path
            .strip_prefix(&state.run_dir)
            .unwrap_or(img_path)
            .to_string_lossy()
            .to_string();

        // 1. Run local tesseract OCR
        let ocr = run_tesseract_ocr(img_path, &state.run_dir);
        let (raw_ocr_text, ocr_meta) = match &ocr {
            Ok(res) => (
                res.text.clone(),
                format!(
                    "{}x{} px | {} words | avg confidence {:.1}%",
                    res.width, res.height, res.word_count, res.avg_confidence
                ),
            ),
            Err(e) => (String::new(), format!("tesseract error: {}", e)),
        };

        // Extract any explicit URLs from raw OCR text
        new_candidates.extend(extract_urls_from_text(&raw_ocr_text, "OCR"));

        // 2. Ask Vision AI to inspect the real image + raw OCR text
        let prompt = format!(
            r#"You are inspecting a real bookmarked image (`{rel}`).
Below is raw Tesseract OCR output (which may have garbles or miss text in diagrams/code):
```
{raw_ocr}
```

Tasks (STRICT GROUNDING — NEVER invent anything not visible in the image):
1. Describe objectively what the image shows (architecture diagram, chart, code screenshot, terminal output, slide, table, etc.).
2. Provide cleaned text strictly visible in the image (fixing only clear OCR garbles you can directly read).
3. List concrete URLs (including converting visible `github.com/owner/repo` or explicit `owner/repo` GitHub references into `https://github.com/owner/repo`) ONLY if literally referenced in the image.
4. List key technical entities/tools/papers literally named in the image.
5. Optionally propose 0 to 3 markup annotations (`x, y, w, h` in normalized `0.0..1.0` coordinates, `label` <= 45 chars, `color`: "amber"|"cyan"|"red"|"green") ONLY if highlighting specific regions genuinely helps a reader understand the image.

Return ONLY valid JSON matching this schema:
{{
  "visual_description": "string",
  "cleaned_text": "string",
  "inferred_urls": ["https://..."],
  "inferred_entities": ["..."],
  "annotations": [
    {{"x": 0.1, "y": 0.2, "w": 0.3, "h": 0.15, "label": "Short callout", "color": "amber"}}
  ]
}}"#,
            rel = rel,
            raw_ocr = if raw_ocr_text.trim().is_empty() {
                "(no text detected by tesseract)"
            } else {
                &raw_ocr_text
            }
        );

        md.push_str(&format!("## Image {}: `{}`\n\n", processed, rel));
        md.push_str(&format!("- **OCR Stats:** {}\n\n", ocr_meta));

        match call_vision(state.backend, &prompt, std::slice::from_ref(img_path), &state.run_dir)
            .and_then(|raw| parse_json_from_llm::<VisionOcrOutput>(&raw))
        {
            Ok(vout) => {
                md.push_str("### Visual Description\n\n");
                md.push_str(&vout.visual_description);
                md.push_str("\n\n### Visually Verified Text\n\n```\n");
                md.push_str(vout.cleaned_text.trim());
                md.push_str("\n```\n\n");

                if !vout.inferred_entities.is_empty() {
                    md.push_str(&format!(
                        "- **Visible Entities/Tools:** {}\n",
                        vout.inferred_entities.join(", ")
                    ));
                }
                if !vout.inferred_urls.is_empty() {
                    md.push_str("- **URLs Discovered from Image:**\n");
                    for u in &vout.inferred_urls {
                        let cleaned = crate::fetch::trim_url_trailing(u);
                        if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
                            md.push_str(&format!("  - `{}`\n", cleaned));
                            new_candidates.push(CandidateUrl {
                                url: cleaned,
                                source_tag: format!("OCR {}", rel),
                                context: truncate_str(&vout.visual_description, 120),
                            });
                        }
                    }
                }
                md.push('\n');

                state.visuals.push(VisualAsset {
                    rel_path: rel.clone(),
                    annotated_rel_path: None,
                    origin: if state.kind == LinkKind::Image {
                        "input_image".to_string()
                    } else {
                        "x_media".to_string()
                    },
                    timestamp_sec: None,
                    description: vout.visual_description,
                    relevance: "Primary image from bookmark".to_string(),
                    annotations: vout.annotations,
                });
            }
            Err(err) => {
                md.push_str("### Raw Tesseract OCR\n\n```\n");
                md.push_str(raw_ocr_text.trim());
                md.push_str("\n```\n\n");
                md.push_str(&format!("_(Vision AI inspection failed: {})_\n\n", err));
                state.visuals.push(VisualAsset {
                    rel_path: rel.clone(),
                    annotated_rel_path: None,
                    origin: if state.kind == LinkKind::Image {
                        "input_image".to_string()
                    } else {
                        "x_media".to_string()
                    },
                    timestamp_sec: None,
                    description: format!("Bookmarked image ({})", ocr_meta),
                    relevance: "Primary image from bookmark".to_string(),
                    annotations: Vec::new(),
                });
                log_debug(
                    state,
                    "Stage 2: OCR & Vision",
                    &format!("Vision fallback on {}", rel),
                    format!("Kept raw Tesseract OCR; Vision AI call error: {}", err),
                );
            }
        }
    }

    fs::write(state.artifact_path("ocr"), md)?;

    let before_count = state.candidates.len();
    let mut combined = state.candidates.clone();
    combined.extend(new_candidates);
    state.candidates = dedup_candidates(combined);
    let added = state.candidates.len().saturating_sub(before_count);

    log_debug(
        state,
        "Stage 2: OCR & Vision",
        "OCR & visual extraction complete",
        format!(
            "- Images processed: {}\n- New candidate URLs discovered from OCR/vision: {}\n- Visual assets registered: {}",
            processed,
            added,
            state.visuals.len()
        ),
    );

    Ok(StageStatus::Done(format!(
        "{} image(s), +{} URL lead(s)",
        processed, added
    )))
}

fn discover_primary_images(state: &RunState) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(&state.assets_dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let name = p
                .file_name()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            (name.starts_with("input_image.") || name.starts_with("x_media_"))
                && !name.contains("_annotated")
        })
        .collect();
    out.sort();
    out
}

fn stage_plan_links(state: &mut RunState) -> Result<StageStatus> {
    let mut pre_skipped: Vec<SkippedLink> = Vec::new();
    let mut eligible: Vec<CandidateUrl> = Vec::new();

    for c in &state.candidates {
        if let Some(reason) = is_noise_url(&c.url) {
            pre_skipped.push(SkippedLink {
                url: c.url.clone(),
                reason: format!("pre-filtered: {}", reason),
            });
        } else {
            eligible.push(c.clone());
        }
    }

    if eligible.is_empty() {
        state.link_plan = LinkPlan {
            pursue: Vec::new(),
            skip: pre_skipped.clone(),
            reasoning_summary: "No substantive external candidate URLs found after noise filtering."
                .to_string(),
        };
        write_plan_artifact(state)?;
        log_debug(
            state,
            "Stage 3: Plan Links",
            "No eligible external links to pursue",
            format!("Pre-filtered noise URLs: {}", pre_skipped.len()),
        );
        return Ok(StageStatus::Skipped("no eligible candidate URLs".to_string()));
    }

    let primary_preview = build_primary_context_preview(state, 5000);
    let mut cand_list = String::new();
    for (i, c) in eligible.iter().take(25).enumerate() {
        cand_list.push_str(&format!(
            "{}. URL: {}\n   Source: [{}] | Context: {}\n",
            i + 1,
            c.url,
            c.source_tag,
            c.context
        ));
    }

    let prompt = format!(
        r#"You are a disciplined research planner preventing virtual rabbit holes.
Given the primary bookmark context and candidate URLs below, decide which AT MOST {max_links} links are genuinely worth a single depth-1 fetch to add concrete technical value (e.g., primary GitHub repo, referenced paper, official docs, tool homepage, or a high-signal alternative resource shared in comments).

STRICT RULES:
- Select AT MOST {max_links} URLs for `pursue` (0 is totally fine if none add real value!).
- Put EVERY other candidate URL into `skip` with a crisp 1-line reason.
- Reject marketing fluff, generic homepages, unrelated links, social profiles, and redundant mirrors.
- Only use URLs verbatim from the candidate list below.

## Primary Context Preview
{primary_preview}

## Candidate URLs
{cand_list}

Return ONLY valid JSON:
{{
  "reasoning_summary": "1-2 sentences on overall pruning strategy",
  "pursue": [
    {{"url": "https://...", "reason": "why this adds core context", "what_to_extract": "specific details/params/diagrams to extract"}}
  ],
  "skip": [
    {{"url": "https://...", "reason": "concise reason skipped"}}
  ]
}}"#,
        max_links = state.budget.max_links,
        primary_preview = primary_preview,
        cand_list = cand_list
    );

    let raw = call_text(state.backend, &prompt, &state.run_dir)?;
    let mut plan: LinkPlan = parse_json_from_llm(&raw)?;

    // Enforce hard budget & whitelist against eligible candidates (prevent LLM-invented URLs!)
    let allowed_set: HashSet<String> = eligible.iter().map(|c| c.url.clone()).collect();
    plan.pursue.retain(|p| allowed_set.contains(&p.url));
    if plan.pursue.len() > state.budget.max_links {
        let overflow = plan.pursue.split_off(state.budget.max_links);
        for ov in overflow {
            plan.skip.push(SkippedLink {
                url: ov.url,
                reason: format!("exceeded max_links budget ({})", state.budget.max_links),
            });
        }
    }
    plan.skip.extend(pre_skipped);

    state.link_plan = plan;
    write_plan_artifact(state)?;

    let mut debug_body = format!(
        "**Strategy:** {}\n\n- Pursuing: {} / {} max budget\n- Skipped: {}\n",
        state.link_plan.reasoning_summary,
        state.link_plan.pursue.len(),
        state.budget.max_links,
        state.link_plan.skip.len()
    );
    for p in &state.link_plan.pursue {
        debug_body.push_str(&format!("  - **PURSUE** `{}` — {}\n", p.url, p.reason));
    }
    for s in &state.link_plan.skip {
        debug_body.push_str(&format!("  - SKIP `{}` — {}\n", s.url, s.reason));
    }
    log_debug(
        state,
        "Stage 3: Plan Links",
        "Anti-rabbit-hole link plan decided",
        debug_body,
    );

    Ok(StageStatus::Done(format!(
        "pursue {}, skip {}",
        state.link_plan.pursue.len(),
        state.link_plan.skip.len()
    )))
}

fn write_plan_artifact(state: &RunState) -> Result<()> {
    let mut md = String::new();
    md.push_str(&format!("# Link Pursuit Plan — `{}`\n\n", state.link_id));
    md.push_str(&format!(
        "**Budget:** max_links = {}, max_depth = 1\n\n",
        state.budget.max_links
    ));
    md.push_str(&format!(
        "**Strategy:** {}\n\n",
        state.link_plan.reasoning_summary
    ));

    md.push_str("## Approved for Depth-1 Fetch\n\n");
    if state.link_plan.pursue.is_empty() {
        md.push_str("_(None)_\n\n");
    } else {
        for (i, p) in state.link_plan.pursue.iter().enumerate() {
            md.push_str(&format!(
                "{}. `{}`\n   - **Reason:** {}\n   - **Extract:** {}\n",
                i + 1,
                p.url,
                p.reason,
                p.what_to_extract
            ));
        }
        md.push('\n');
    }

    md.push_str("## Rejected / Pruned (Anti-Rabbit-Hole)\n\n");
    if state.link_plan.skip.is_empty() {
        md.push_str("_(None)_\n");
    } else {
        for s in &state.link_plan.skip {
            md.push_str(&format!("- `{}` — {}\n", s.url, s.reason));
        }
    }

    fs::write(state.artifact_path("plan"), md)?;
    Ok(())
}

fn stage_fetch_links(state: &mut RunState) -> Result<StageStatus> {
    if state.link_plan.pursue.is_empty() {
        let mut md = String::new();
        md.push_str(&format!("# Linked Resources (Depth 1) — `{}`\n\n", state.link_id));
        md.push_str("_(No links were approved for pursuit.)_\n");
        fs::write(state.artifact_path("linked_resources"), md)?;
        return Ok(StageStatus::Skipped("0 approved links".to_string()));
    }

    let resources = fetch_approved_links(state)?;
    let img_total: usize = resources.iter().map(|r| r.images.len()).sum();
    Ok(StageStatus::Done(format!(
        "fetched {} link(s), {} image(s)",
        resources.len(),
        img_total
    )))
}

#[derive(Debug, Deserialize)]
struct FramePlan {
    #[serde(default)]
    frames: Vec<FrameTarget>,
    #[serde(default)]
    reasoning: String,
}

#[derive(Debug, Deserialize)]
struct FrameTarget {
    timestamp_sec: u64,
    reason: String,
}

#[derive(Debug, Deserialize)]
struct FrameInspection {
    keep: bool,
    reject_reason: Option<String>,
    description: String,
    #[serde(default)]
    annotations: Vec<AnnotationSpec>,
}

fn stage_visuals(state: &mut RunState) -> Result<StageStatus> {
    let mut rejected_notes: Vec<String> = Vec::new();

    // 1. For YouTube: select keyframe timestamps from transcript+chapters, extract via ffmpeg,
    //    and inspect each frame via Vision AI to keep only genuinely informative frames + optional markup!
    if state.kind == LinkKind::YouTube && state.budget.max_frames > 0 {
        let meta = fs::read_to_string(state.artifact_path("metadata")).unwrap_or_default();
        let transcript = fs::read_to_string(state.artifact_path("transcript")).unwrap_or_default();
        let duration = state.duration_sec.unwrap_or(0);

        let prompt = format!(
            r#"You are selecting key video frames to embed in a human-readable Obsidian note.
We want REAL, contextually valuable frames (architecture diagrams, charts, benchmarks, code/terminal views, UI walkthroughs, whiteboard drawings) — NEVER intro logos or plain talking-head shots if avoidable.

Video duration: {duration} seconds.
Select AT MOST {max_frames} timestamps (in integer seconds, strictly between 5 and {max_sec}).

## Metadata & Chapters
{meta}

## Transcript (excerpt)
{transcript}

Return ONLY valid JSON:
{{
  "reasoning": "1-2 sentences explaining how timestamps were chosen",
  "frames": [
    {{"timestamp_sec": 95, "reason": "what visual is likely shown here according to transcript/chapter"}}
  ]
}}"#,
            duration = duration,
            max_frames = state.budget.max_frames,
            max_sec = duration.saturating_sub(5).max(10),
            meta = truncate_str(&meta, 3000),
            transcript = truncate_str(&transcript, 14000)
        );

        match call_text(state.backend, &prompt, &state.run_dir)
            .and_then(|raw| parse_json_from_llm::<FramePlan>(&raw))
        {
            Ok(plan) => {
                log_debug(
                    state,
                    "Stage 5: Visuals",
                    "AI selected candidate YouTube frame timestamps",
                    format!(
                        "**Reasoning:** {}\n\nCandidates:\n{}",
                        plan.reasoning,
                        plan.frames
                            .iter()
                            .map(|f| format!(
                                "- `[{}]` ({}s) — {}",
                                format_timestamp(f.timestamp_sec),
                                f.timestamp_sec,
                                f.reason
                            ))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ),
                );

                for (idx, target) in plan
                    .frames
                    .into_iter()
                    .take(state.budget.max_frames)
                    .enumerate()
                {
                    let ts = if duration > 10 {
                        target.timestamp_sec.min(duration.saturating_sub(2))
                    } else {
                        target.timestamp_sec
                    };
                    let fname = format!("frame_{:02}_{}s.jpg", idx + 1, ts);
                    let dest = state.assets_dir.join(&fname);
                    let rel_path = format!("assets/{}", fname);

                    if let Err(e) = extract_youtube_frame(&state.input, ts, &dest) {
                        rejected_notes.push(format!(
                            "- `[{}]` extraction failed: {}",
                            format_timestamp(ts),
                            e
                        ));
                        continue;
                    }

                    // Visually inspect the extracted frame to confirm it's not a useless talking head / blank slide
                    let inspect_prompt = format!(
                        r#"Inspect this real video frame extracted at [{ts_fmt}] (selected because: "{reason}").
Determine whether it actually provides visual value for a structured Obsidian note (diagram, chart, UI, code, slide, demo) vs low-value filler (plain talking head, black transition, blurry motion).
STRICT GROUNDING: describe ONLY what is actually visible in the frame.
Optionally return 0 to 3 markup annotations (`x, y, w, h` in `0.0..1.0`, short `label`, `color`: "amber"|"cyan"|"red"|"green") ONLY if callout boxes genuinely clarify key elements in the frame.

Return ONLY valid JSON:
{{
  "keep": true,
  "reject_reason": null,
  "description": "strictly grounded description of what is visible in the frame",
  "annotations": [
    {{"x": 0.12, "y": 0.20, "w": 0.35, "h": 0.18, "label": "Key architecture block", "color": "amber"}}
  ]
}}"#,
                        ts_fmt = format_timestamp(ts),
                        reason = target.reason
                    );

                    match call_vision(
                        state.backend,
                        &inspect_prompt,
                        std::slice::from_ref(&dest),
                        &state.run_dir,
                    )
                    .and_then(|raw| parse_json_from_llm::<FrameInspection>(&raw))
                    {
                        Ok(insp) => {
                            if !insp.keep {
                                rejected_notes.push(format!(
                                    "- `[{}]` `{}` rejected by visual check: {}",
                                    format_timestamp(ts),
                                    rel_path,
                                    insp.reject_reason
                                        .unwrap_or_else(|| "low visual value".to_string())
                                ));
                                let _ = fs::remove_file(&dest);
                                continue;
                            }

                            state.visuals.push(VisualAsset {
                                rel_path,
                                annotated_rel_path: None,
                                origin: "youtube_frame".to_string(),
                                timestamp_sec: Some(ts),
                                description: insp.description,
                                relevance: target.reason,
                                annotations: insp.annotations,
                            });
                        }
                        Err(e) => {
                            // Keep frame with honest unverified note rather than losing the real visual
                            state.visuals.push(VisualAsset {
                                rel_path,
                                annotated_rel_path: None,
                                origin: "youtube_frame".to_string(),
                                timestamp_sec: Some(ts),
                                description: format!(
                                    "Extracted frame at [{}] ({})",
                                    format_timestamp(ts),
                                    target.reason
                                ),
                                relevance: target.reason,
                                annotations: Vec::new(),
                            });
                            log_debug(
                                state,
                                "Stage 5: Visuals",
                                &format!("Vision inspection skipped on {}", fname),
                                format!("Kept extracted frame without markup (vision error: {})", e),
                            );
                        }
                    }
                }
            }
            Err(e) => {
                log_debug(
                    state,
                    "Stage 5: Visuals",
                    "Frame timestamp planner failed",
                    format!("Error: {}", e),
                );
            }
        }
    }

    // 2. Deduplicate visuals by file SHA-256 content hash so identical thumbnails/images are never embedded twice
    let mut seen_hashes: HashSet<String> = HashSet::new();
    let mut deduped_visuals = Vec::new();
    for vis in state.visuals.drain(..) {
        let abs = state.run_dir.join(&vis.rel_path);
        if let Some(h) = crate::fetch::sha256_file(&abs) {
            if !seen_hashes.insert(h) {
                rejected_notes.push(format!(
                    "- `{}` deduplicated (identical image content to an earlier asset)",
                    vis.rel_path
                ));
                continue;
            }
        }
        deduped_visuals.push(vis);
    }
    state.visuals = deduped_visuals;

    // 3. Render Rust editorial markup annotations onto any visual that has annotations
    let mut annotated_count = 0usize;
    for vis in state.visuals.iter_mut() {
        if vis.annotations.is_empty() {
            continue;
        }
        let src_abs = state.run_dir.join(&vis.rel_path);
        if !src_abs.exists() {
            continue;
        }
        let stem = src_abs
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "visual".to_string());
        let ann_rel = format!("assets/{}_annotated.png", stem);
        let ann_abs = state.run_dir.join(&ann_rel);
        match annotate_image(&src_abs, &ann_abs, &vis.annotations) {
            Ok(()) => {
                vis.annotated_rel_path = Some(ann_rel);
                annotated_count += 1;
            }
            Err(e) => {
                rejected_notes.push(format!(
                    "- Annotation render failed for `{}`: {}",
                    vis.rel_path, e
                ));
            }
        }
    }

    // 3. Write <link_id>_visuals.md manifest
    let mut md = String::new();
    md.push_str(&format!("# Verified Real Visuals — `{}`\n\n", state.link_id));
    if state.visuals.is_empty() {
        md.push_str("_(No verified visual assets were kept for this run.)_\n\n");
    } else {
        for (idx, v) in state.visuals.iter().enumerate() {
            let embed_path = v.annotated_rel_path.as_deref().unwrap_or(&v.rel_path);
            md.push_str(&format!("## Visual #{}: `{}`\n\n", idx + 1, embed_path));
            md.push_str(&format!("- **Original File:** `{}`\n", v.rel_path));
            if let Some(ann) = &v.annotated_rel_path {
                md.push_str(&format!("- **Annotated File (use in note):** `{}`\n", ann));
            }
            md.push_str(&format!("- **Origin:** `{}`\n", v.origin));
            if let Some(ts) = v.timestamp_sec {
                md.push_str(&format!("- **Timestamp:** `[{}]` ({}s)\n", format_timestamp(ts), ts));
            }
            md.push_str(&format!("- **What It Shows:** {}\n", v.description));
            md.push_str(&format!("- **Relevance:** {}\n", v.relevance));
            if !v.annotations.is_empty() {
                md.push_str("- **Markup Callouts Drawn:**\n");
                for (ai, a) in v.annotations.iter().enumerate() {
                    md.push_str(&format!("  {}. `{}`\n", ai + 1, a.label));
                }
            }
            md.push('\n');
        }
    }

    if !rejected_notes.is_empty() {
        md.push_str("## Rejected / Skipped Visuals\n\n");
        for r in &rejected_notes {
            md.push_str(r);
            md.push('\n');
        }
    }

    fs::write(state.artifact_path("visuals"), md)?;

    log_debug(
        state,
        "Stage 5: Visuals",
        "Visual curation & markup complete",
        format!(
            "- Verified visuals kept: {}\n- Annotated with editorial callouts: {}\n- Rejected/failed candidates: {}",
            state.visuals.len(),
            annotated_count,
            rejected_notes.len()
        ),
    );

    Ok(StageStatus::Done(format!(
        "{} kept, {} annotated",
        state.visuals.len(),
        annotated_count
    )))
}

fn stage_synthesize(state: &mut RunState) -> Result<StageStatus> {
    let (bundle, included_files) = assemble_source_bundle(state);
    let captured_at = Utc::now().format("%Y-%m-%d").to_string();

    let prompt = format!(
        r#"You are writing a high-signal, human-readable **Obsidian note** (`{link_id}_note.md`) strictly grounded in the collected source files below.

## HARD NON-NEGOTIABLE RULES
1. **ZERO HALLUCINATION:** Never invent facts, numbers, benchmarks, quotes, parameters, commands, URLs, or claims not explicitly present in the collected source files below. If a detail is missing or ambiguous, explicitly note it under "Open Gaps" instead of filling it in.
2. **NOT A WALL OF TEXT:** Structure cleanly for fast human scanning and long-term recall in Obsidian:
   - YAML frontmatter (`title`, `link_id`, `source`, `type`, `author`, `captured_at`, `tags`)
   - `> [!summary]` callout (3-5 punchy bullets: what this actually is and why it matters)
   - Clear thematic sections using headings, concise bullets, comparison tables, or code blocks where technical parameters/commands exist in the sources
   - A distinct **Community Signal & Counterpoints** section whenever comments/replies add corrections, caveats, alternatives, or real-world feedback (clearly attributed to commenters, never conflated with the creator!)
   - A **Referenced Resources** section listing ONLY verified URLs from the sources
   - An **Open Gaps / Unverified Items** callout if anything was gated, truncated, or unclear
3. **REAL VISUALS ONLY:** Embed ONLY files explicitly listed in `{link_id}_visuals.md` using Obsidian syntax `![[assets/<filename>]]` (prefer the annotated file when one exists), placed right next to the section it illuminates, with a concise grounded caption beneath it. NEVER invent image filenames or external image URLs.
4. **INLINE PROVENANCE TAGS:** Attach lightweight source citations inline on key claims, e.g. `[T 04:12]` (transcript timestamp), `[Desc]`, `[Comment @user]`, `[Tweet #2]`, `[Reply @user]`, `[OCR]`, `[Link #1]`.

Use `captured_at: {captured_at}` and `link_id: {link_id}`.
Return ONLY the complete Markdown content of `{link_id}_note.md` (starting with `---` YAML frontmatter, no outer markdown fences).

---

# COLLECTED SOURCE FILES ({included_files})

{bundle}"#,
        link_id = state.link_id,
        captured_at = captured_at,
        included_files = included_files.join(", "),
        bundle = bundle
    );

    let note_raw = call_text(state.backend, &prompt, &state.run_dir)?;
    let note_clean = strip_outer_markdown_fence(&note_raw);
    fs::write(state.artifact_path("note"), &note_clean)?;

    // Run programmatic + AI grounding audit and log to <link_id>_debug.md
    let audit_report = run_grounding_audit(state, &note_clean, &bundle);
    log_debug(
        state,
        "Stage 6: Synthesize",
        "Obsidian note generated & audited",
        format!(
            "- Output: `{}_note.md` ({} bytes, {} lines)\n- Source files fed to synthesizer: {}\n\n### Grounding Audit\n\n{}",
            state.link_id,
            note_clean.len(),
            note_clean.lines().count(),
            included_files.join(", "),
            audit_report
        ),
    );

    Ok(StageStatus::Done(format!(
        "{} lines written + audited",
        note_clean.lines().count()
    )))
}

fn assemble_source_bundle(state: &RunState) -> (String, Vec<String>) {
    let order = [
        ("metadata", 4_000usize),
        ("description", 8_000),
        ("thread", 20_000),
        ("ocr", 10_000),
        ("transcript", 42_000),
        ("comments", 18_000),
        ("plan", 4_000),
        ("linked_resources", 24_000),
        ("visuals", 8_000),
    ];

    let mut bundle = String::new();
    let mut included = Vec::new();

    for (suffix, char_cap) in order {
        let path = state.artifact_path(suffix);
        if let Ok(content) = fs::read_to_string(&path) {
            if content.trim().is_empty() {
                continue;
            }
            let fname = format!("{}_{}.md", state.link_id, suffix);
            included.push(fname.clone());
            bundle.push_str(&format!("\n\n=== FILE: {} ===\n\n", fname));
            if content.chars().count() > char_cap {
                bundle.push_str(&truncate_str(&content, char_cap));
                bundle.push_str(&format!(
                    "\n\n_(Truncated at {} chars for synthesis budget.)_\n",
                    char_cap
                ));
            } else {
                bundle.push_str(&content);
            }
        }
    }

    (bundle, included)
}

fn build_primary_context_preview(state: &RunState, max_chars: usize) -> String {
    let mut parts = String::new();
    for suffix in ["metadata", "description", "thread", "ocr", "transcript", "comments"] {
        if let Ok(txt) = fs::read_to_string(state.artifact_path(suffix)) {
            parts.push_str(&format!("\n### {}\n{}\n", suffix, truncate_str(&txt, 1400)));
        }
        if parts.len() >= max_chars {
            break;
        }
    }
    truncate_str(&parts, max_chars)
}

fn strip_outer_markdown_fence(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("```markdown") || trimmed.starts_with("```md") || trimmed.starts_with("```") {
        let after_first = trimmed.find('\n').map(|i| &trimmed[i + 1..]).unwrap_or(trimmed);
        if let Some(last_fence) = after_first.rfind("```") {
            return after_first[..last_fence].trim().to_string();
        }
    }
    trimmed.to_string()
}

fn run_grounding_audit(state: &RunState, note: &str, bundle: &str) -> String {
    let mut lines = Vec::new();

    // 1. Programmatic check: verify every ![[...]] image embed exists on disk
    let embed_re = Regex::new(r"!\[\[([^\]]+)\]\]").expect("embed regex");
    let mut total_embeds = 0usize;
    let mut missing_embeds = Vec::new();
    for cap in embed_re.captures_iter(note) {
        total_embeds += 1;
        let rel = cap[1].split('|').next().unwrap_or(&cap[1]).trim();
        let full = state.run_dir.join(rel);
        if !full.exists() {
            missing_embeds.push(rel.to_string());
        }
    }
    if missing_embeds.is_empty() {
        lines.push(format!(
            "- **Visual embeds check:** PASS ({} embedded image(s), all exist on disk)",
            total_embeds
        ));
    } else {
        lines.push(format!(
            "- **Visual embeds check:** WARNING — missing file(s): {}",
            missing_embeds.join(", ")
        ));
    }

    // 2. Programmatic check: verify every URL in the note appeared in the collected sources or input
    let note_urls = extract_urls_from_text(note, "note");
    let mut unseen_urls = Vec::new();
    for u in &note_urls {
        let needle = u.url.trim_end_matches('/');
        if !bundle.contains(needle) && !state.input.contains(needle) {
            unseen_urls.push(u.url.clone());
        }
    }
    if unseen_urls.is_empty() {
        lines.push(format!(
            "- **URL provenance check:** PASS ({} URL(s) in note, all present in source artifacts)",
            note_urls.len()
        ));
    } else {
        lines.push(format!(
            "- **URL provenance check:** WARNING — {} URL(s) not verbatim in source artifacts: {}",
            unseen_urls.len(),
            unseen_urls.join(", ")
        ));
    }

    // 3. Lightweight AI faithfulness spot-check
    let audit_prompt = format!(
        r#"You are a strict fact-checking auditor. Compare the generated Obsidian note against the source bundle.
List ONLY concrete violations where the note invents a fact, metric, quote, or claim not supported by the source bundle.
If fully grounded, reply in 2-3 bullet points starting with `VERDICT: PASS` and note any minor caveats.
If unsupported claims exist, start with `VERDICT: WARN` and list each unsupported claim concisely.

## GENERATED NOTE
{note}

## SOURCE BUNDLE (excerpt)
{bundle_excerpt}"#,
        note = truncate_str(note, 16_000),
        bundle_excerpt = truncate_str(bundle, 32_000)
    );

    match call_text(state.backend, &audit_prompt, &state.run_dir) {
        Ok(verdict) => {
            lines.push("- **LLM Grounding Audit:**".to_string());
            for l in verdict.lines().take(12) {
                if !l.trim().is_empty() {
                    lines.push(format!("  {}", l));
                }
            }
        }
        Err(e) => {
            lines.push(format!("- **LLM Grounding Audit:** skipped ({})", e));
        }
    }

    lines.join("\n")
}
