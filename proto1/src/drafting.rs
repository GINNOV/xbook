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
    pub selection_ids: Vec<usize>,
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

const WRITE: &str = r#"Draft ONE English Obsidian note section. Teach only from indexed originals. Prior state is continuity, never evidence. Adapt depth to the learner and goal. Define new terms before use. Each practical step needs why, action, visible success and recovery only if evidenced. Keep a short announcement brief without imposed steps or filler. Preserve original language evidence, code, commands, UI labels, URLs and dated alternatives exactly. Attribute replies as unverified, never infer speech or times. Use a single ## heading, no frontmatter or summary. Register every body line as an exact claim in order. Do not write citation markers or gap notices. Embed relevant ![[assets/...]] with exact numbered callouts. Keep setup/version and example unchanged.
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

impl SectionDraft {
    pub fn body(&self) -> String {
        let mut text = self.prose.clone();
        for gap in &self.section.gaps {
            text.push_str(&format!("\n\nGap: {gap}"));
        }
        text
    }

    pub fn heading(&self) -> &str {
        self.prose
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches('#')
            .trim()
    }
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
        guidance: &str,
    ) -> Result<String> {
        let mut prompt = WRITE.to_owned();
        if self.sections.is_empty() {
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
        mut answer: Answer,
        gaps: Vec<String>,
        section_id: SectionId,
    ) -> Result<()> {
        ensure!(
            answer.ready && !answer.end.trim().is_empty() && answer.end.len() <= 768,
            "Unmet prerequisite or invalid end state"
        );
        ensure!(
            !answer.objective.trim().is_empty() && answer.objective.len() <= 512,
            "Missing section objective or heading"
        );
        // Only the section body enters review. A writer-supplied overview is never authoritative.
        answer.prose = answer
            .prose
            .lines()
            .skip_while(|line| !line.starts_with("## "))
            .collect::<Vec<_>>()
            .join("\n");
        let heading = answer
            .prose
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("## "))
            .unwrap_or_default()
            .trim();
        ensure!(
            !heading.is_empty() && !heading.contains(['[', ']', '|', '#']),
            "Invalid section heading"
        );
        let lines = answer
            .prose
            .lines()
            .skip(1)
            .filter(|l| !l.trim().is_empty() && !l.starts_with("## "));
        let registered = answer
            .claims
            .iter()
            .flat_map(|(statement, _)| statement.lines());
        ensure!(lines.eq(registered), "Unregistered or missing claim text");
        self.anchor(answer.example, answer.setup)?;
        for (term, definition) in &answer.terms {
            ensure!(
                !term.trim().is_empty()
                    && !definition.trim().is_empty()
                    && answer
                        .claims
                        .iter()
                        .any(|(line, _)| line.contains(term) && line.contains(definition))
                    && !self.glossary.contains_key(term),
                "Missing or repeated term"
            );
            self.glossary.insert(term.clone(), definition.clone());
        }
        let prerequisites: Vec<_> = self
            .sections
            .last()
            .map(|s| s.section.section_id)
            .into_iter()
            .collect();
        let mut claims = vec![];
        for (statement, refs) in answer.claims {
            ensure!(
                !statement.trim().is_empty() && !refs.is_empty(),
                "Missing claim text or citation"
            );
            let mut citations = vec![];
            for id in refs {
                ensure!(
                    topic.refs.contains(&id),
                    "Claim cites evidence outside this section"
                );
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
            ensure!(
                claims.iter().any(|c| c.citations.contains(&r.citation)),
                "Uncited required selection {i}"
            );
            if matches!(r.category, Category::Command | Category::Term) {
                ensure!(
                    claims
                        .iter()
                        .any(|c| c.citations.contains(&r.citation)
                            && c.statement.contains(&r.original)),
                    "Changed literal in selection {i}"
                );
            }
            if r.category == Category::Term {
                ensure!(
                    self.glossary.contains_key(&r.original),
                    "Term missing from lesson glossary"
                );
            }
            if let Some(path) = &r.embed {
                ensure!(
                    claims.iter().any(|c| c.citations.contains(&r.citation)
                        && c.statement.contains(&format!("![[{path}]]"))),
                    "Missing topic visual {path}"
                );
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
            selection_ids: topic.refs,
            required_claims: claims.iter().map(|c| c.claim_id).collect(),
            claims,
            introduced_terms: answer.terms,
            met_prerequisites: prerequisites,
            expected_end_state: answer.end,
        });
        Ok(())
    }

    pub fn retry(
        &mut self,
        state: &mut RunState,
        old: &[Selection],
        records: &[Selection],
        gaps: &[String],
        first: usize,
    ) -> Result<()> {
        // Indices can shift as earlier gaps fill. Match exact evidence,
        // including provenance and bytes, before retaining any section.
        let mut used = vec![false; records.len()];
        let mut changed = Vec::new();
        for (i, section) in self.sections.iter_mut().enumerate() {
            for id in &mut section.selection_ids {
                let prior = old
                    .get(*id)
                    .ok_or_else(|| anyhow::anyhow!("Invalid prior reference"))?;
                *id = records
                    .iter()
                    .position(|r| r == prior)
                    .ok_or_else(|| anyhow::anyhow!("Prior selection changed. Use Refresh"))?;
                used[*id] = true;
            }
            if section.section.gaps.iter().any(|g| !gaps.contains(g)) || i == first {
                section.section.gaps.retain(|g| gaps.contains(g));
                changed.push(i);
            }
        }
        for gap in gaps {
            if !self.sections.iter().any(|s| s.section.gaps.contains(gap)) {
                self.sections[first].section.gaps.push(gap.clone());
            }
        }
        self.sections[first]
            .selection_ids
            .extend((0..records.len()).filter(|&i| !used[i]));
        self.images = records
            .iter()
            .filter(|r| r.embed.is_some())
            .map(|r| r.record.clone())
            .collect();
        for i in changed {
            self.rewrite(
                state,
                records,
                i,
                "Update this section with the recovered evidence.",
                false,
            )?;
        }
        Ok(())
    }

    pub fn repair(
        &mut self,
        state: &mut RunState,
        records: &[Selection],
        index: usize,
        correction: &str,
    ) -> Result<()> {
        self.rewrite(state, records, index, correction, true)
    }

    fn rewrite(
        &mut self,
        state: &mut RunState,
        records: &[Selection],
        index: usize,
        correction: &str,
        repair: bool,
    ) -> Result<()> {
        let mut tail = self.sections.split_off(index);
        let old = tail.remove(0);
        for section in std::iter::once(&old).chain(&tail) {
            for term in section.introduced_terms.keys() {
                self.glossary.remove(term);
            }
        }
        let topic = Topic {
            objective: old.section.objective,
            refs: old.selection_ids,
        };
        let prompt = self.prompt(&topic, records, &old.section.gaps, correction, "")?;
        let answer = if repair {
            revise(state, records, &topic, &prompt)?
        } else {
            ensure!(
                prompt.len() <= ai::writing_limit(state)?,
                "Retry exceeds writing window"
            );
            let raw = ai::text(state, Role::Writing, &prompt, inputs(records, &topic.refs))?;
            ensure!(raw.len() <= OUTPUT, "Oversized retry");
            ai::parse_json_from_llm(&raw)?
        };
        self.revision_id = RevisionId::new()?;
        self.accept(
            topic,
            records,
            answer,
            old.section.gaps,
            old.section.section_id,
        )?;
        for section in &tail {
            for (term, definition) in &section.introduced_terms {
                ensure!(
                    self.glossary
                        .insert(term.clone(), definition.clone())
                        .is_none(),
                    "Repeated definition after repair"
                );
            }
        }
        self.sections.extend(tail);
        for claim in self.sections.iter_mut().flat_map(|s| &mut s.claims) {
            claim.revision_id = self.revision_id;
        }
        Ok(())
    }
}

fn revise(
    state: &mut RunState,
    records: &[Selection],
    topic: &Topic,
    prompt: &str,
) -> Result<Answer> {
    ensure!(
        prompt.len() <= ai::writing_limit(state)?,
        "Repair exceeds writing window"
    );
    state
        .jobs
        .charge(crate::budget::Research::ExtraEdit)
        .map_err(|e| anyhow::anyhow!("Revision budget exhausted: {e}"))?;
    let raw = ai::text(state, Role::Writing, prompt, inputs(records, &topic.refs))?;
    ensure!(raw.len() <= OUTPUT, "Oversized repair");
    ai::parse_json_from_llm(&raw)
}

pub fn draft(
    state: &mut RunState,
    outline: &Outline,
    records: &[Selection],
) -> Result<LessonDraft> {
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
        images: records
            .iter()
            .filter(|r| r.embed.is_some())
            .map(|r| r.record.clone())
            .collect(),
        sections: vec![],
    };
    let mut topics = merge(state, records, limit, &mut lesson)?;
    // Split on owned selection boundaries so neither a literal nor its
    // locator can be cut. Rebuild context after each accepted half.
    while let Some(mut topic) = topics.pop_front() {
        let prompt = lesson.prompt(&topic, records, &gaps, "", &guidance)?;
        let response = if topic.refs.len() <= MAX_REFS && prompt.len() <= limit {
            Some(ai::text(
                state,
                Role::Writing,
                &prompt,
                inputs(records, &topic.refs),
            )?)
        } else {
            None
        };
        if let Some(raw) = response.filter(|s| s.len() <= OUTPUT) {
            let mut answer: Answer = ai::parse_json_from_llm(&raw)?;
            // A dropped selection has a known remedy even before semantic review.
            // Never extrapolate from a fabricated citation.
            loop {
                let cited: Vec<_> = answer.claims.iter().flat_map(|(_, ids)| ids).collect();
                ensure!(
                    cited.iter().all(|i| topic.refs.contains(i)),
                    "Claim cites evidence outside this section"
                );
                let Some(id) = topic.refs.iter().find(|i| !cited.contains(i)) else {
                    break;
                };
                let reason = format!("Uncited required selection {id}. Restore and cite it.");
                let prompt = lesson.prompt(&topic, records, &gaps, &reason, &guidance)?;
                answer = revise(state, records, &topic, &prompt)
                    .map_err(|e| anyhow::anyhow!("{reason} {e}"))?;
            }
            lesson.accept(
                topic,
                records,
                answer,
                std::mem::take(&mut gaps),
                SectionId::new()?,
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
    Ok(lesson)
}
