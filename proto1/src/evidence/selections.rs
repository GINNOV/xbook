//! Resolve draft inputs from the owned ranges, never the lossy review preview.
use super::*;
use std::fmt::Write;

#[derive(PartialEq)]
pub struct Selection {
    pub source: &'static str,
    pub embed: Option<String>,
    pub category: Category,
    pub original: String,
    pub citation: Citation,
    pub record: EvidenceRecord,
}

impl Selection {
    fn text(
        source: &'static str,
        segment: &Segment,
        bytes: Range<usize>,
        attribution: String,
        category: Category,
        original: String,
    ) -> Self {
        let fields = segment.evidence.fields();
        Self {
            source,
            embed: None,
            category,
            original,
            citation: Citation {
                evidence_id: fields.evidence_id.clone(),
                original_locator: Locator::Text {
                    start_byte: bytes.start as u64,
                    end_byte: bytes.end as u64,
                },
                hash: fields.hash.clone(),
                attribution,
            },
            record: segment.evidence.clone(),
        }
    }
}

impl Outline {
    pub fn selections(&self, state: &RunState) -> Result<Vec<Selection>> {
        let mut records = vec![];
        let mut fallback = None;
        for (source, _) in SOURCES {
            let path = state.artifact_path(source);
            if source == "linked_resources" {
                if self.research.iter().any(|v| !v.evidence.is_empty()) {
                    let file = fs::read_to_string(path)?;
                    for (owner, reference, mut line) in self.research_lines(&file)? {
                        // The Markdown citation flattens line breaks. Supply multiline
                        // code exactly as captured to the section writer as well.
                        ensure!(owner.analysed, "Unanalysed research citation");
                        let quote = owner.lookup(&file, reference, OUTPUT)?;
                        if !line.contains(quote) {
                            line.push_str(quote);
                        }
                        records.push(Selection::text(
                            source,
                            owner,
                            reference.bytes.clone(),
                            line.lines().next().unwrap_or(source).into(),
                            Category::Fact,
                            line,
                        ));
                    }
                }
                continue;
            }
            let mut sections = self
                .sections
                .iter()
                .enumerate()
                .filter(|(_, s)| s.source == source)
                .peekable();
            if sections.peek().is_none() {
                continue;
            }
            let file = fs::read_to_string(path)?;
            for (i, section) in sections {
                let mut label = source.to_owned();
                if matches!(source, "thread" | "comments")
                    && let Some(report) = &self.comments
                {
                    let Some((role, id)) = report.selection(i) else {
                        continue;
                    };
                    write!(
                        label,
                        " {}{} {id}",
                        if role.primary() { "" } else { "Unverified " },
                        role.label()
                    )?;
                }
                if let Some(author) = &section.attribution {
                    write!(label, "\n{author}")?;
                }
                let owners = self
                    .segments
                    .get(section.segments.clone())
                    .context("Invalid source section")?;
                // A sparse post may have no selected claims. Give it one small
                // original, without forwarding unselected replies or large files.
                if section.findings.is_empty()
                    && source != "comments"
                    && let [owner] = owners
                    && owner.analysed
                    && owner.range()?.len() <= 1024
                    && (fallback.is_none() || source != "metadata")
                {
                    let bytes = owner.range()?;
                    let reference = Original {
                        evidence_id: owner.evidence.fields().evidence_id.clone(),
                        bytes: bytes.clone(),
                    };
                    fallback = Some(Selection::text(
                        source,
                        owner,
                        bytes,
                        label.clone(),
                        Category::Fact,
                        owner.lookup(&file, &reference, 1024)?.into(),
                    ));
                }
                for finding in &section.findings {
                    let Some((reference, owner)) = finding.originals.iter().find_map(|reference| {
                        owners
                            .iter()
                            .find(|s| {
                                s.analysed
                                    && s.evidence.fields().evidence_id == reference.evidence_id
                            })
                            .map(|s| (reference, s))
                    }) else {
                        ensure!(
                            !matches!(
                                finding.category,
                                Category::Command | Category::Term | Category::Objective
                            ),
                            "Required selection lacks analysed evidence"
                        );
                        continue;
                    };
                    let quote = owner.lookup(&file, reference, OUTPUT)?;
                    ensure!(quote == finding.text, "Changed selection");
                    let mut attribution = label.clone();
                    if source == "transcript"
                        && let Some(stamp) = partition::stamp(
                            file[..reference.bytes.start].rsplit('\n').next().unwrap(),
                        )
                    {
                        write!(attribution, " {stamp}")?;
                    }
                    records.push(Selection::text(
                        source,
                        owner,
                        reference.bytes.clone(),
                        attribution,
                        finding.category,
                        quote.into(),
                    ));
                }
            }
        }
        // Only admitted images and their verified observations, never raw OCR
        // or rejected candidates. Retain the identity of the original asset.
        for (i, v) in state.visuals.iter().enumerate() {
            if v.origin == "youtube_thumbnail" {
                continue;
            }
            let bytes = fs::read(state.run_dir.join(&v.rel_path))?;
            if let Some(source) = &v.source {
                source.verify(&bytes)?;
            }
            let image = EvidenceRecord::new(
                Capture {
                    run_id: state
                        .reuse
                        .as_ref()
                        .and_then(|r| r.images.get(&v.rel_path).copied())
                        .unwrap_or(state.jobs.progress().run),
                    source_id: source_id(state)?,
                    kind: if v.timestamp_sec.is_some() {
                        EvidenceKind::Frame
                    } else {
                        EvidenceKind::Image
                    },
                    locator: Locator::Whole,
                    parent: None,
                    outcome: Outcome::Complete,
                },
                &bytes,
                v.rel_path.clone().try_into()?,
            )?;
            let fields = image.fields();
            let path = v.annotated_rel_path.as_ref().unwrap_or(&v.rel_path);
            let mut original = format!(
                "## Visual #{}: `{path}`\n{}\n{}",
                i + 1,
                v.description,
                v.relevance
            );
            if let Some(text) = v.source.as_ref().and_then(|s| s.verified_text.as_ref()) {
                write!(original, "\n{text}")?;
            }
            for (n, a) in v.annotations.iter().enumerate() {
                write!(original, "\n  {}. {}", n + 1, a.step)?;
            }
            let mut attribution = v.rel_path.clone();
            if let Some(t) = v.timestamp_sec {
                write!(attribution, " at {t}s")?;
            }
            records.push(Selection {
                source: "visuals",
                embed: Some(path.clone()),
                category: Category::VisualCue,
                original,
                citation: Citation {
                    evidence_id: fields.evidence_id.clone(),
                    original_locator: Locator::Whole,
                    hash: fields.hash.clone(),
                    attribution,
                },
                record: image,
            });
        }
        if records.is_empty() {
            records.extend(fallback);
        }
        ensure!(!records.is_empty(), "No verified originals to draft");
        Ok(records)
    }

    pub fn writing_gaps(&self, state: &RunState) -> Result<Vec<String>> {
        let mut gaps = vec![];
        for gap in &self.gaps {
            gaps.push(match gap {
                Gap::MissingCaptions => "Transcript unavailable".into(),
                Gap::MissingInterval(time) => format!("Missing caption at {time}"),
                Gap::Analysis { segment, reason } => {
                    format!("Segment {segment} was not analysed — {reason}")
                }
                Gap::CommentsDisabled => "Comments disabled".into(),
                Gap::ExtractionLimit(reason) => format!("Capture limit — {reason}"),
                Gap::HiddenSection(name) => format!("Hidden section — {name}"),
                Gap::Unavailable(reason) => format!("Unavailable — {reason}"),
            });
        }
        let path = state.artifact_path("visuals");
        if path.try_exists()? {
            gaps.extend(
                fs::read_to_string(path)?
                    .lines()
                    .filter(|l| l.starts_with("- `[") && l.contains("extraction failed"))
                    .map(String::from),
            );
        }
        Ok(gaps)
    }
}
