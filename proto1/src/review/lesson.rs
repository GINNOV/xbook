//! Ground paraphrases against the writer's immutable selections. The exact-line
//! fixture verifier remains stricter for direct quotations and region transcripts.
use super::*;
use crate::{
    ai,
    drafting::{LessonDraft, SectionDraft},
    evidence::selections::Selection,
    model::RunState,
};
use anyhow::Context;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    claims: Vec<Verdict>,
    teaching: education::Assessment,
    essential_gap: String,
    repair_from: Vec<usize>,
    correction: String,
}

pub struct Checked {
    hash: ContentHash,
    factual: Pass,
    educational: Pass,
    pub correction: Option<String>,
}

pub fn prior(section: &SectionDraft, report: &Review, i: usize) -> Result<Checked> {
    let hash = ContentHash::of(section.body().as_bytes());
    ensure!(
        report.section_hashes.get(i) == Some(&(section.section.section_id, hash.clone()))
            && report.decision != Decision::Withheld
            && report.factual.passed()
            && report.educational.passed()
            && !section.claims.is_empty()
            && section.claims.iter().all(|claim| {
                let mut supported = claim.clone();
                supported.verdict = Verdict::Supported;
                report.claims.contains(&supported)
            }),
        "Missing or stale prior review"
    );
    let reused = || Pass {
        observations: vec![format!(
            "Unchanged section {} · verified review {}",
            i + 1,
            String::from(report.revision_id)
        )],
        ..Pass::default()
    };
    Ok(Checked {
        hash,
        factual: reused(),
        educational: reused(),
        correction: None,
    })
}

fn evaluate(raw: &str, section: &SectionDraft, text: &str) -> Result<Checked> {
    ensure!(raw.len() <= 8192, "Oversized assessment");
    let answer: Answer = serde_json::from_str(raw).context("Incomplete independent review")?;
    answer.teaching.validate()?;
    ensure!(
        answer.essential_gap.trim().is_empty(),
        "Essential gap: {}",
        answer.essential_gap
    );
    ensure!(
        answer.claims.len() == section.claims.len(),
        "Missing claim verdict"
    );
    let mut factual = Pass::default();
    for (claim, verdict) in section.claims.iter().zip(answer.claims) {
        let id = String::from(claim.claim_id);
        match verdict {
            Verdict::Supported => factual.observations.push(format!("{id} supported")),
            Verdict::Unsupported => factual.fail(format!("{id} unsupported"), &answer.correction),
            _ => anyhow::bail!("Disputed or unchecked claim {id}"),
        }
    }
    let mut educational = Pass::default();
    let gaps: Vec<_> = section.section.gaps.iter().map(String::as_str).collect();
    answer.teaching.record(
        &Section {
            record: &section.section,
            text,
            optional_gaps: &gaps,
        },
        &mut educational,
    );
    let correction = if factual.passed() && educational.passed() {
        ensure!(
            answer.correction.is_empty() && answer.repair_from.is_empty(),
            "Conflicting review"
        );
        None
    } else {
        ensure!(
            !answer.repair_from.is_empty()
                && answer
                    .repair_from
                    .iter()
                    .all(|i| section.selection_ids.contains(i))
                && !answer.correction.trim().is_empty()
                && answer.correction.len() <= 768,
            "No supported repair: {:?} {:?}",
            factual.failures,
            educational.failures
        );
        Some(answer.correction)
    };
    Ok(Checked {
        hash: ContentHash::of(text.as_bytes()),
        factual,
        educational,
        correction,
    })
}

pub fn check(
    state: &mut RunState,
    lesson: &LessonDraft,
    index: usize,
    records: &[Selection],
    terminal: bool,
) -> Result<Checked> {
    let section = &lesson.sections[index];
    ensure!(
        super::matches_register(
            &section.required_claims,
            section.claims.iter().map(|c| c.claim_id)
        ) && section
            .claims
            .iter()
            .all(|c| c.revision_id == lesson.revision_id
                && c.section_id == section.section.section_id),
        "Incomplete or stale claim register"
    );
    let text = section.body();
    let source = crate::evidence::source_id(state)?;
    let mut claims = vec![];
    for claim in &section.claims {
        let mut refs = vec![];
        for citation in &claim.citations {
            let &i = section
                .selection_ids
                .iter()
                .find(|&&i| records[i].citation == *citation)
                .context("Citation changed")?;
            let selection = &records[i];
            let run = selection.record.fields().capture.run_id;
            ensure!(
                run == state.jobs.progress().run
                    || state
                        .reuse
                        .as_ref()
                        .is_some_and(|r| r.captures.contains(&run)),
                "Unverified capture run"
            );
            grounding::validate_capture(
                run,
                &source,
                &section.section,
                &selection.record,
                &selection.citation.attribution,
                citation,
            )?;
            refs.push(i);
        }
        claims.push((claim.statement.lines().count(), refs));
    }
    let originals: Vec<_> = section
        .selection_ids
        .iter()
        .map(|&i| {
            let r = &records[i];
            (i, &r.citation.attribution, &r.original)
        })
        .collect();
    let prior = &lesson.sections[..index];
    let boundary = prior.last().map(|s| {
        let start = s
            .prose
            .ceil_char_boundary(s.prose.len().saturating_sub(1024));
        (&s.prose[start..], &s.expected_end_state)
    });
    let terms: Vec<_> = prior
        .iter()
        .flat_map(|s| &s.introduced_terms)
        .filter(|(term, _)| text.contains(*term))
        .collect();
    let data = serde_json::json!({
        "objective": section.section.objective, "lesson": text, "claims": claims, "originals": originals,
        "previous": boundary, "terms": terms, "example": lesson.example, "setup": lesson.setup,
        "gaps": section.section.gaps,
    });
    let prompt = format!(
        r#"Review one section independently. Claims are consecutive nonblank body lines excluding headings and Gap notices, given as [line count, original ids]. Judge each in order only against its indexed originals (id, credit, excerpt). Reject unsupported details, altered commands, missing selections and unregistered assertions.
Separately assess beginner teaching once per dimension: {}. Compare previous ending, terms, setup and example for repetition, version drift, missing setup, broken references and contradictions. Check actions and visible results. Fail uncertainty.
Return JSON only: {{"claims":["supported"],"teaching":{{"checks":[{{"dimension":"accuracy","passed":true,"evidence":"specific observation","action":""}}],"nonessential_gaps":[]}},"essential_gap":"","repair_from":[],"correction":""}}
Use unsupported or disputed for failed claims. Copy only harmless disclosed gaps verbatim. Give an action per failed check. For a fix supported here list original ids in repair_from and a precise correction. For missing essential evidence name essential_gap.
Data: {data}"#,
        education::RUBRIC.join(", ")
    );
    let accept = |raw: &str| evaluate(raw, section, &text).is_ok_and(|v| v.correction.is_none());
    let reply = ai::review(state, &prompt, terminal.then_some(&accept))?;
    evaluate(&reply, section, &text)
}

pub fn finish(lesson: &LessonDraft, checks: Vec<Checked>) -> Result<Review> {
    ensure!(
        !checks.is_empty() && checks.len() == lesson.sections.len(),
        "Incomplete review"
    );
    let mut result = Review {
        schema_version: V1,
        revision_id: lesson.revision_id,
        decision: Decision::Reviewed,
        section_hashes: vec![],
        claims: vec![],
        factual: Pass::default(),
        educational: Pass::default(),
    };
    for (section, checked) in lesson.sections.iter().zip(checks) {
        ensure!(
            checked.correction.is_none()
                && checked.hash == ContentHash::of(section.body().as_bytes()),
            "Stale review"
        );
        result
            .section_hashes
            .push((section.section.section_id, checked.hash));
        result
            .factual
            .observations
            .extend(checked.factual.observations);
        result
            .educational
            .observations
            .extend(checked.educational.observations);
        if !section.section.gaps.is_empty() {
            result.decision = Decision::ReviewedWithDisclosures;
        }
        for mut claim in section.claims.clone() {
            claim.verdict = Verdict::Supported;
            result.claims.push(claim);
        }
    }
    Ok(result)
}
