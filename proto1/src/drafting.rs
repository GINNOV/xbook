//! A lesson draft is a set of unchecked, independently addressable sections.
//! The evidence outline and the original segment identities remain immutable.
use crate::ai::{self, InputId, Role};
use crate::evidence::{Category, Outline, selections::Selection};
use crate::model::{RunState, v1::*};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;

#[derive(Serialize, Deserialize)]
pub struct LessonDraft {
    pub schema_version: V1,
    pub revision_id: RevisionId,
    pub example: String,
    pub setup: String,
    pub glossary: BTreeMap<String, String>,
    pub images: Vec<EvidenceRecord>,
    pub sections: Vec<SectionDraft>,
}

#[derive(Serialize, Deserialize)]
pub struct SectionDraft {
    pub section: SectionRecord,
    pub prose: String,
    pub required_claims: Vec<ClaimId>,
    pub claims: Vec<ClaimRecord>,
    pub introduced_terms: BTreeMap<String, String>,
    pub met_prerequisites: Vec<SectionId>,
    pub expected_end_state: String,
}

#[derive(Deserialize)]
struct Plan {
    example: String,
    setup: String,
    sections: Vec<Topic>,
}

#[derive(Deserialize)]
struct Topic {
    objective: String,
    refs: Vec<usize>,
}

#[derive(Deserialize)]
struct Answer {
    objective: String,
    example: String,
    setup: String,
    prose: String,
    claims: Vec<(String, Vec<usize>)>,
    terms: BTreeMap<String, String>,
    end: String,
    ready: bool,
}

const MERGE: &str = r#"Plan beginner lesson sections in prerequisite order from these compact selections. Put definitions before first use, group related originals and visuals, separate practice steps, keep late findings and dated alternatives. Use every index exactly once. Preserve prior example and setup/version assumptions. Never invent them. Return only JSON {"example":"","setup":"","sections":[{"objective":"English purpose","refs":[0]}]}. Keep example and setup short.
"#;

const WRITE: &str = r#"Draft ONE English Obsidian note section. Teach only from indexed originals. Prior state is continuity, never evidence. Adapt depth to the learner and goal. Define new terms before use. Each practical step needs why, action, visible success and recovery only if evidenced. Keep a short announcement brief without imposed steps or filler. Preserve original language evidence, code, commands, UI labels, URLs and dated alternatives exactly. Attribute replies as unverified, never infer speech or times. Disclose gaps. Cite inline. Embed relevant ![[assets/...]] with exact numbered callouts. Keep setup/version and example unchanged.
Return only JSON {"objective":"purpose","example":"","setup":"","prose":"Markdown including ## heading","claims":[["exact span in prose",[0]]],"terms":{"new term":"definition"},"end":"expected state","ready":true}. Cite each selection by index, including any unresolved questions as such. Include only newly introduced terms with exact English definitions from prose. Copy Command and Term selections verbatim. ready means prerequisites met.
"#;

const MAX_REFS: usize = 16;
const OUTPUT: usize = ai::DEFAULT_OUTPUT_TOKENS as usize * 4;

fn inputs(records: &[Selection], refs: &[usize]) -> Vec<InputId> {
    refs.iter()
        .map(|&i| InputId::Evidence(records[i].citation.evidence_id.clone()))
        .collect()
}

fn merge(
    state: &mut RunState,
    records: &[Selection],
    limit: usize,
    lesson: &mut LessonDraft,
) -> Result<VecDeque<Topic>> {
    let mut order: Vec<_> = (0..records.len()).collect();
    order.sort_by_key(|&i| !matches!(records[i].category, Category::Term));
    // A compact source needs no separate planning call. Let the writer
    // supply its single objective and glossary alongside the prose.
    if order.len() <= MAX_REFS
        && !records
            .iter()
            .any(|r| matches!(r.category, Category::Command | Category::Term))
        && records
            .iter()
            .map(|r| r.original.len() + r.citation.attribution.len() + 40)
            .sum::<usize>()
            + WRITE.len()
            + 1024
            <= limit
    {
        return Ok(VecDeque::from([Topic {
            objective: String::new(),
            refs: order,
        }]));
    }
    let mut topics: VecDeque<Topic> = VecDeque::new();
    let mut remaining = order.as_slice();
    while !remaining.is_empty() {
        let mut prompt = format!(
            "{MERGE}Example: {}\nSetup: {}\n",
            lesson.example, lesson.setup
        );
        if let Some(last) = topics.back() {
            writeln!(prompt, "Continue after: {}", last.objective)?;
        }
        let mut count = 0;
        for &i in remaining.iter().take(32) {
            let r = &records[i];
            let line = format!(
                "{i} {:?} {} {}\n",
                r.category,
                r.citation.attribution,
                crate::fetch::truncate_str(&r.original, 256)
            );
            if prompt.len() + line.len() > limit {
                break;
            }
            prompt.push_str(&line);
            count += 1;
        }
        ensure!(count > 0, "No room for an outline record");
        let (group, rest) = remaining.split_at(count);
        remaining = rest;
        let raw = ai::text(state, Role::Writing, &prompt, inputs(records, group))?;
        ensure!(raw.len() <= OUTPUT, "Oversized outline response");
        let plan: Plan = ai::parse_json_from_llm(&raw)?;
        let mut used = vec![];
        for mut topic in plan.sections {
            ensure!(
                !topic.refs.is_empty()
                    && !topic.objective.trim().is_empty()
                    && topic.objective.len() <= 512,
                "Invalid lesson objective"
            );
            ensure!(
                topic.refs.iter().all(|id| group.contains(id)),
                "Unknown outline selection"
            );
            topic
                .refs
                .sort_by_key(|&id| records[id].category != Category::Term);
            used.extend_from_slice(&topic.refs);
            topics.push_back(topic);
        }
        used.sort_unstable();
        let mut expected = group.to_vec();
        expected.sort_unstable();
        ensure!(expected == used, "Outline dropped or repeated evidence");
        lesson.anchor(plan.example, plan.setup)?;
    }
    Ok(topics)
}

impl LessonDraft {
    fn anchor(&mut self, example: String, setup: String) -> Result<()> {
        for (prior, next) in [(&mut self.example, example), (&mut self.setup, setup)] {
            ensure!(
                next.len() <= 512 && (prior.is_empty() || *prior == next),
                "Lesson example or setup changed"
            );
            *prior = next;
        }
        Ok(())
    }

    fn prompt(
        &self,
        topic: &Topic,
        records: &[Selection],
        gaps: &[String],
        revision: &str,
        link_id: &str,
        guidance: &str,
    ) -> Result<String> {
        let mut prompt = WRITE.to_owned();
        if self.sections.is_empty() {
            writeln!(
                prompt,
                "Begin with --- YAML frontmatter (title, link_id {link_id}, captured_at {}), H1 and > [!summary] before ##.",
                chrono::Utc::now().format("%Y-%m-%d")
            )?;
            prompt.push_str(guidance);
            let start = prompt.len();
            for gap in gaps {
                if prompt.len() - start + gap.len() > 1024 {
                    prompt.push_str("Additional gaps recorded in outline.\n");
                    break;
                }
                writeln!(prompt, "{gap}")?;
            }
        } else {
            prompt.push_str("Continue with ## only. Do not repeat earlier prose.\n");
        }
        if !revision.is_empty() {
            writeln!(prompt, "Correction requested: {revision}")?;
        }
        let mut terms = BTreeMap::new();
        for (term, definition) in &self.glossary {
            if topic.objective.contains(term)
                || topic
                    .refs
                    .iter()
                    .any(|&i| records[i].original.contains(term))
            {
                terms.insert(term, definition);
            }
        }
        let prior = self
            .sections
            .last()
            .map(|s| s.expected_end_state.as_str())
            .unwrap_or_default();
        let context = serde_json::json!({
            "objective": topic.objective,
            "example": self.example,
            "setup": self.setup,
            "terms": terms,
            "prior": prior,
        });
        writeln!(prompt, "Continuity: {context}\nOriginals:")?;
        for &i in &topic.refs {
            let r = &records[i];
            writeln!(
                prompt,
                "[{i}] {:?} {}\n{}",
                r.category, r.citation.attribution, r.original
            )?;
        }
        Ok(prompt)
    }

    fn accept(
        &mut self,
        topic: Topic,
        records: &[Selection],
        answer: Answer,
        gaps: Vec<String>,
    ) -> Result<()> {
        ensure!(
            answer.ready && !answer.end.trim().is_empty() && answer.end.len() <= 768,
            "Unmet prerequisite or invalid end state"
        );
        ensure!(
            !answer.objective.trim().is_empty() && answer.prose.contains("## "),
            "Missing section objective or heading"
        );
        self.anchor(answer.example, answer.setup)?;
        for (term, definition) in &answer.terms {
            ensure!(
                !term.trim().is_empty()
                    && !definition.trim().is_empty()
                    && answer.prose.contains(term)
                    && answer.prose.contains(definition)
                    && !self.glossary.contains_key(term),
                "Missing or repeated term"
            );
            self.glossary.insert(term.clone(), definition.clone());
        }
        let section_id = SectionId::new()?;
        let prerequisites: Vec<_> = self
            .sections
            .last()
            .map(|s| s.section.section_id)
            .into_iter()
            .collect();
        let mut claims = vec![];
        let mut covered = vec![];
        for (statement, refs) in answer.claims {
            ensure!(
                !statement.trim().is_empty()
                    && answer.prose.contains(&statement)
                    && !refs.is_empty(),
                "Missing claim text or citation"
            );
            let mut citations = vec![];
            for id in refs {
                ensure!(
                    topic.refs.contains(&id),
                    "Claim cites evidence outside this section"
                );
                covered.push(id);
                citations.push(records[id].citation.clone());
            }
            claims.push(ClaimRecord {
                schema_version: V1,
                claim_id: ClaimId::new()?,
                section_id,
                statement,
                citations,
                verdict: Verdict::Unchecked,
                revision_id: self.revision_id,
            });
        }
        let mut evidence = vec![];
        let mut visual_needs = vec![];
        for &i in &topic.refs {
            let r = &records[i];
            ensure!(covered.contains(&i), "Uncited required selection {i}");
            if matches!(r.category, Category::Command | Category::Term) {
                ensure!(
                    answer.prose.contains(&r.original),
                    "Changed literal in selection {i}"
                );
            }
            if r.category == Category::Term {
                ensure!(
                    self.glossary.contains_key(&r.original),
                    "Term missing from lesson glossary"
                );
            }
            if r.image.is_some() {
                visual_needs.push(r.citation.attribution.clone());
            }
            if !evidence.contains(&r.citation.evidence_id) {
                evidence.push(r.citation.evidence_id.clone());
            }
        }
        self.sections.push(SectionDraft {
            section: SectionRecord {
                schema_version: V1,
                section_id,
                prerequisites: prerequisites.clone(),
                objective: answer.objective,
                evidence,
                visual_needs,
                completion: Outcome::Complete,
                gaps,
            },
            prose: answer.prose,
            required_claims: claims.iter().map(|c| c.claim_id).collect(),
            claims,
            introduced_terms: answer.terms,
            met_prerequisites: prerequisites,
            expected_end_state: answer.end,
        });
        Ok(())
    }

    pub fn markdown(&self) -> String {
        self.sections
            .iter()
            .map(|s| s.prose.trim())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

pub fn draft(state: &mut RunState, outline: &Outline, revision: &str) -> Result<LessonDraft> {
    let records = outline.selections(state)?;
    let limit = ai::writing_limit(state)?;
    let mut gaps = outline.writing_gaps(state)?;
    let guidance = outline
        .comments
        .as_ref()
        .map(|r| r.guidance())
        .unwrap_or_default();
    let mut lesson = LessonDraft {
        schema_version: V1,
        revision_id: RevisionId::new()?,
        example: String::new(),
        setup: String::new(),
        glossary: BTreeMap::new(),
        images: records.iter().filter_map(|r| r.image.clone()).collect(),
        sections: vec![],
    };
    let mut topics = merge(state, &records, limit, &mut lesson)?;
    // Split on owned selection boundaries so neither a literal nor its
    // locator can be cut. Rebuild context after each accepted half.
    while let Some(mut topic) = topics.pop_front() {
        let prompt = lesson.prompt(&topic, &records, &gaps, revision, &state.link_id, &guidance)?;
        let response = if topic.refs.len() <= MAX_REFS && prompt.len() <= limit {
            Some(ai::text(
                state,
                Role::Writing,
                &prompt,
                inputs(&records, &topic.refs),
            )?)
        } else {
            None
        };
        if let Some(raw) = response.filter(|s| s.len() <= OUTPUT) {
            lesson.accept(
                topic,
                &records,
                ai::parse_json_from_llm(&raw)?,
                std::mem::take(&mut gaps),
            )?;
        } else {
            ensure!(
                topic.refs.len() > 1,
                "One original exceeds the writing window; cannot split a literal"
            );
            let tail = topic.refs.split_off(topic.refs.len() / 2);
            topics.push_front(Topic {
                objective: topic.objective.clone(),
                refs: tail,
            });
            topics.push_front(topic);
        }
    }
    crate::checkpoint::publish(
        &state.artifact_path("draft").with_extension("json"),
        &serde_json::to_vec_pretty(&lesson)?,
    )?;
    Ok(lesson)
}
