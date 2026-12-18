//! Only reviewed section bodies and deterministic projections reach the note.
use crate::{
    coverage,
    debug_log::log_debug,
    drafting::{self, LessonDraft},
    evidence::{Outline, selections::Selection},
    model::{RunState, StageStatus, v1::*},
    review::{Review, lesson},
};
use anyhow::{Context, Result, ensure};
use std::{fmt::Write, fs};

// Keep capture notices beside the closest timed claim or analysed segment.
// Run-wide limits stay with the opening section.
fn place_gaps(draft: &mut LessonDraft, outline: &Outline, records: &[Selection]) {
    use crate::evidence::{Gap, partition::clock};
    let notices = std::mem::take(&mut draft.sections[0].section.gaps);
    for (n, notice) in notices.into_iter().enumerate() {
        let target = match outline.gaps.get(n) {
            Some(Gap::MissingInterval(t)) => clock(&format!("{t} ")),
            None => notice
                .strip_prefix("- `")
                .and_then(|s| clock(&s.replace('`', " "))),
            _ => None,
        };
        let closest = draft
            .sections
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                s.selection_ids
                    .iter()
                    .map(move |&id| (i, &records[id].citation))
            })
            .filter_map(|(i, citation)| {
                let distance = if let Some(time) = target {
                    let stamp = citation.attribution.strip_prefix("transcript ")?;
                    time.abs_diff(clock(&format!("{stamp} "))?)
                } else if let Some(Gap::Analysis { segment, .. }) = outline.gaps.get(n) {
                    let position = outline
                        .segments
                        .iter()
                        .position(|s| s.evidence.fields().evidence_id == citation.evidence_id)?;
                    position.abs_diff(*segment) as u64
                } else {
                    return None;
                };
                Some((distance, i))
            })
            .min()
            .map_or(0, |(_, i)| i);
        draft.sections[closest].section.gaps.push(notice);
    }
}

fn review(
    state: &mut RunState,
    draft: &mut LessonDraft,
    records: &[Selection],
    mut checks: Vec<lesson::Checked>,
) -> Result<Review> {
    loop {
        let mut repair = None;
        for i in checks.len()..draft.sections.len() {
            let heading = draft.sections[i].heading();
            if draft.sections[..i].iter().any(|s| s.heading() == heading) {
                let (title, body) = draft.sections[i]
                    .prose
                    .split_once('\n')
                    .context("Missing body")?;
                draft.sections[i].prose = format!("{title} ({})\n{body}", i + 1);
            }
            let terminal = repair.is_none() && i + 1 == draft.sections.len();
            let checked = lesson::check(state, draft, i, records, terminal)
                .with_context(|| format!("Review section {}", i + 1))
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            if repair.is_none()
                && let Some(reason) = &checked.correction
            {
                repair = Some((i, reason.clone()));
            }
            checks.push(checked);
        }
        let Some((index, reason)) = repair else {
            return lesson::finish(draft, checks);
        };
        log_debug(
            state,
            "Note",
            "Section correction",
            format!("Section {} — {reason}", index + 1),
        );
        draft.repair(state, records, index, &reason)?;
        // The writer uses the preceding end state. Every successor depends
        // transitively on this section, even when its own wording is unchanged.
        checks.truncate(index);
    }
}

fn assemble(
    id: &str,
    draft: &LessonDraft,
    review: &Review,
    records: &[Selection],
    resources: &str,
) -> Result<String> {
    let title = format!("Lesson · {}", draft.sections[0].heading());
    let summary = review
        .claims
        .iter()
        .filter(|c| c.verdict == Verdict::Supported)
        .map(|c| c.statement.as_str())
        .find(|s| s.len() <= 240 && !s.contains(['\n', '!']) && !s.trim().is_empty())
        .unwrap_or("See the sections below for details.");
    let mut note = format!(
        "---\ntitle: {}\nlink_id: {id}\n---\n# {title}\n\n> [!summary]\n> {summary}\n",
        serde_json::to_string(&title)?
    );
    if draft.sections.len() > 1 {
        note.push('\n');
        for (i, s) in draft.sections.iter().enumerate() {
            writeln!(note, "{}. [[#{}]]", i + 1, s.heading())?;
        }
    }
    for (i, section) in draft.sections.iter().enumerate() {
        let body = section.body();
        ensure!(
            review.section_hashes.get(i)
                == Some(&(section.section.section_id, ContentHash::of(body.as_bytes()))),
            "Unreviewed section"
        );
        writeln!(note, "\n{body}\n")?;
        let mut refs = vec![];
        for &idx in &section.selection_ids {
            let citation = &records[idx].citation;
            let file = records[idx].source;
            if let Locator::Text {
                start_byte,
                end_byte,
            } = citation.original_locator
            {
                refs.push(format!("[[{id}_{file}|{file} {start_byte}–{end_byte}]]"));
            }
        }
        if !refs.is_empty() {
            writeln!(note, "**Sources** · {}", refs.join(" · "))?;
        }
    }
    if !draft.glossary.is_empty() {
        note.push_str("\n## Glossary\n\n");
        for (term, definition) in &draft.glossary {
            writeln!(note, "- **{term}** — {definition}")?;
        }
    }
    if !resources.is_empty() {
        writeln!(note, "\n## Research evidence\n\n{resources}")?;
    }
    writeln!(
        note,
        "\n**Evidence** · [[{id}_coverage|Coverage]] · [[{id}_quality_review|Review]]"
    )?;
    Ok(note)
}

pub fn run(state: &mut RunState) -> Result<StageStatus> {
    let mut outline = Outline::read(state)?;
    let mut records = outline.selections(state)?;
    let mut checks = vec![];
    let mut draft = if state.reuse.as_ref().is_some_and(|r| r.retry) {
        let before = outline.writing_gaps(state)?;
        outline.retry(state)?;
        let after = outline.writing_gaps(state)?;
        let updated = outline.selections(state)?;
        if records == updated && before == after {
            return Ok(StageStatus::Skipped("No recovered gaps".into()));
        }
        let mut previous: LessonDraft = serde_json::from_slice(&fs::read(
            state.artifact_path("draft").with_extension("json"),
        )?)?;
        let report: Review = serde_json::from_slice(&fs::read(
            state.artifact_path("claims").with_extension("json"),
        )?)?;
        ensure!(
            report.revision_id == previous.revision_id,
            "Stale prior draft"
        );
        let first = previous
            .sections
            .iter()
            .position(|s| s.section.gaps.iter().any(|g| !after.contains(g)))
            .unwrap_or(0);
        // Every successor uses prior teaching context. Recheck that suffix,
        // reusing only the verified and unchanged prefix.
        for (i, section) in previous.sections[..first].iter().enumerate() {
            checks.push(lesson::prior(section, &report, i)?);
        }
        previous.retry(state, &records, &updated, &after, first)?;
        records = updated;
        previous
    } else {
        let mut draft = drafting::draft(state, &outline, &records)?;
        place_gaps(&mut draft, &outline, &records);
        draft
    };
    let report = review(state, &mut draft, &records, checks)?;
    ensure!(
        records == outline.selections(state)?,
        "Original evidence changed during review"
    );
    let resources = if outline.research.is_empty() {
        String::new()
    } else {
        outline.additions(&fs::read_to_string(
            state.artifact_path("linked_resources"),
        )?)?
    };
    let note = assemble(&state.link_id, &draft, &report, &records, &resources)?;
    let mut evidence = resources;
    for r in &records {
        writeln!(evidence, "{}\n{}", r.citation.attribution, r.original)?;
    }
    crate::pipeline::validate_note(state, &note, &evidence)?;
    let mut matrix = coverage::build(state, &outline, Some(&note))?;
    matrix.record_lesson(&draft);
    matrix.save(state)?;
    fs::write(
        state.artifact_path("draft").with_extension("json"),
        serde_json::to_vec_pretty(&draft)?,
    )?;
    fs::write(
        state.artifact_path("claims").with_extension("json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    fs::write(
        state.artifact_path("quality_review"),
        report.markdown(&state.link_id),
    )?;
    fs::write(state.artifact_path("note"), &note)?;
    Ok(StageStatus::Done(format!(
        "{} lines · checks passed",
        note.lines().count()
    )))
}
