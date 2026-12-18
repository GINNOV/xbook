//! Review a single draft revision against current captures. Assembly and
//! publication are separate callers. Neither pass confers human approval.
mod education;
mod grounding;
pub mod lesson;
#[cfg(test)]
mod tests;

use crate::model::v1::*;
use anyhow::{Result, ensure};
pub use grounding::Original;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub struct Section<'a> {
    pub record: &'a SectionRecord,
    pub text: &'a str,
    /// Optional omissions allowed by the lesson plan, independent of the draft.
    pub optional_gaps: &'a [&'a str],
}

pub struct Draft<'a> {
    pub source: &'a SourceId,
    pub revision: &'a LessonRevision,
    pub sections: &'a [Section<'a>],
    pub claims: &'a [ClaimRecord],
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Withheld,
    Reviewed,
    ReviewedWithDisclosures,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Pass {
    pub failures: Vec<String>,
    observations: Vec<String>,
}

impl Pass {
    fn fail(&mut self, evidence: String, action: &str) {
        self.failures.push(format!("{evidence} → {action}"));
    }

    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    fn report(&self, title: &str) -> String {
        let status = if self.passed() { "pass" } else { "blocked" };
        let mut out = format!("\n## {title} — {status}\n");
        for item in self.failures.iter().chain(&self.observations) {
            // Render untrusted excerpts as literal text, including rejected embeds.
            out.push_str(&format!("\n    {}\n", item.replace(['\r', '\n'], " ")));
        }
        out
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Review {
    pub schema_version: V1,
    pub revision_id: RevisionId,
    pub decision: Decision,
    pub section_hashes: Vec<(SectionId, ContentHash)>,
    pub factual: Pass,
    pub educational: Pass,
    pub claims: Vec<ClaimRecord>,
}

fn matches_register<T: PartialEq + Copy>(expected: &[T], actual: impl Iterator<Item = T>) -> bool {
    !expected.is_empty()
        && expected
            .iter()
            .enumerate()
            .all(|(i, id)| !expected[..i].contains(id))
        && actual.eq(expected.iter().copied())
}

fn coverage(draft: &Draft, pass: &mut Pass) {
    let revision = draft.revision;
    if revision.publication != PublicationState::Draft
        || !matches_register(
            &revision.sections,
            draft.sections.iter().map(|s| s.record.section_id),
        )
        || !matches_register(&revision.claims, draft.claims.iter().map(|c| c.claim_id))
    {
        pass.fail(
            format!(
                "Incomplete or ambiguous draft {}",
                String::from(revision.revision_id)
            ),
            "Restore unique sections and claims in revision order",
        );
    }
    for section in draft.sections {
        let record = section.record;
        let mut statements = draft
            .claims
            .iter()
            .filter(|c| c.section_id == record.section_id)
            .peekable();
        // The fixture format has one registered statement per line. Reject
        // extra prose instead of reviewing only a writer-selected subset.
        let lines = section
            .text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter(|l| {
                !record
                    .gaps
                    .iter()
                    .any(|gap| l.strip_prefix("Gap: ") == Some(gap))
            });
        if statements.peek().is_none() || !lines.eq(statements.map(|c| c.statement.as_str())) {
            pass.fail(
                format!(
                    "{} unregistered or missing steps in {:?}",
                    String::from(record.section_id),
                    section.text
                ),
                "Register each required line and restore missing steps",
            );
        }
    }
}

/// Write one fresh attempt. A retry cannot replace a failed review or
/// accidentally reuse an earlier success. I/O errors never return a decision.
pub fn review(
    directory: &Path,
    draft: Draft,
    originals: &[Original],
    mut read_region: impl FnMut(&image::DynamicImage) -> Result<String>,
    mut ask: impl FnMut(&str) -> Result<String>,
) -> Result<Review> {
    let source = match draft.source {
        SourceId::X(id) => format!("x_{id}"),
        SourceId::YouTube(id) => format!("yt_{id}"),
        SourceId::Image(hash) => format!("img_{}", hash.as_str()),
    };
    ensure!(
        source
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        "Invalid source"
    );
    fs::create_dir(directory)?;
    let mut factual = Pass::default();
    coverage(&draft, &mut factual);
    let mut claims = draft.claims.to_vec();
    for claim in &mut claims {
        claim.verdict = match grounding::verify(&draft, claim, originals, &mut read_region) {
            Ok(()) if claim.verdict == Verdict::Disputed => {
                factual.fail(
                    format!(
                        "Claim {} has conflicting evidence",
                        String::from(claim.claim_id)
                    ),
                    "Resolve the dispute before using this claim",
                );
                Verdict::Disputed
            }
            Ok(()) => {
                factual.observations.push(format!(
                    "Claim {} matched the cited original",
                    String::from(claim.claim_id)
                ));
                Verdict::Supported
            }
            Err(error) => {
                let id = String::from(claim.claim_id);
                factual.fail(
                    format!("Claim {id} {:?} — {error}", claim.statement),
                    "Check the original against claims.json and repair the source or draft",
                );
                Verdict::Unsupported
            }
        };
    }
    let educational = education::check(&draft, &mut ask);
    let decision = if !factual.passed() || !educational.passed() {
        Decision::Withheld
    } else if draft.sections.iter().any(|s| !s.record.gaps.is_empty()) {
        Decision::ReviewedWithDisclosures
    } else {
        Decision::Reviewed
    };
    let result = Review {
        schema_version: V1,
        revision_id: draft.revision.revision_id,
        section_hashes: draft
            .sections
            .iter()
            .map(|s| (s.record.section_id, ContentHash::of(s.text.as_bytes())))
            .collect(),
        decision,
        factual,
        educational,
        claims,
    };
    let report = result.markdown(&source);
    fs::write(
        directory.join(format!("{source}_quality_review.md")),
        report,
    )?;
    fs::write(
        directory.join("claims.json"),
        serde_json::to_vec_pretty(&result)?,
    )?;
    Ok(result)
}

impl Review {
    pub fn markdown(&self, source: &str) -> String {
        format!(
            "# Quality review · {source}\n\nRevision {} · {:?}\n\nAutomated assessment only. Human QA is separate.\n{}{}",
            String::from(self.revision_id),
            self.decision,
            self.factual.report("Factual grounding"),
            self.educational.report("Teachability")
        )
    }
}
