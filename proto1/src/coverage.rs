//! Project the same evidence, candidate history and published embeds into
//! both reviewer-facing Markdown and machine-readable topic rows.
use crate::evidence::{Category, Finding, Gap, Outline, comments};
use crate::model::{LinkKind, RunState, VisualAsset, v1::*};
use crate::sampling::QuestionRecord;
use crate::supervisor::dashboard::Frames;
use anyhow::{Context, Result};
use serde::Serialize;
use std::{fmt::Write, fs, ops::Range};

#[derive(Serialize)]
pub struct Report<'a> {
    schema_version: V1,
    run_id: RunId,
    link_id: &'a str,
    source_id: Option<&'a SourceId>,
    duration_sec: Option<u64>,
    transcript: &'static str,
    retrieved_segments: usize,
    analysed_segments: usize,
    caption_rows: usize,
    frames: &'a Frames,
    retained: usize,
    embedded: usize,
    gaps: &'a [Gap],
    research: &'a [crate::evidence::research::Visit],
    comments: Option<&'a comments::Report>,
    note_model_review: &'static str,
    topics: Vec<Topic<'a>>,
}

#[derive(Serialize)]
struct Topic<'a> {
    section_id: String,
    source: &'a str,
    attribution: Option<&'a str>,
    ranges: Vec<TextRange<'a>>,
    steps: Vec<Step<'a>>,
    questions: Vec<Question<'a>>,
    no_visual_reason: Option<&'static str>,
    output_section: Option<String>,
    review: Verdict,
}

#[derive(Serialize)]
struct TextRange<'a> {
    segment: usize,
    evidence_id: &'a EvidenceId,
    bytes: Range<usize>,
    caption_times: &'a [String],
    analysed: bool,
}

#[derive(Serialize)]
struct Step<'a> {
    #[serde(flatten)]
    finding: &'a Finding,
    verbatim_in_section: Option<&'a str>,
}

#[derive(Serialize)]
struct Question<'a> {
    #[serde(flatten)]
    record: &'a QuestionRecord,
    answer: Option<Answer<'a>>,
    open_gap: Option<&'a str>,
}

#[derive(Serialize)]
struct Answer<'a> {
    frame: &'a str,
    sha256: &'a ContentHash,
    actual_sec: f64,
    visible_step: &'a str,
    output_section: Option<&'a str>,
}

fn section_at(note: &str, position: usize) -> &str {
    note[..position]
        .lines()
        .rev()
        .find(|line| line.starts_with('#') && line.trim_start_matches('#').starts_with(' '))
        .map_or("Before first heading", |line| {
            line.trim_start_matches('#').trim()
        })
}

pub fn embedded_in<'a>(note: &'a str, visual: &VisualAsset) -> Option<&'a str> {
    note.match_indices("![[").find_map(|(pos, _)| {
        let (embed, _) = note[pos + 3..].split_once("]]")?;
        let path = embed.split('|').next()?.trim();
        (path == visual.rel_path || Some(path) == visual.annotated_rel_path.as_deref())
            .then(|| section_at(note, pos))
    })
}

fn question<'a>(state: &'a RunState, record: &'a QuestionRecord, note: &'a str) -> Question<'a> {
    let answer = record.attempts.iter().rev().find_map(|a| {
        let path = a.asset.as_ref()?;
        let visual = state
            .visuals
            .iter()
            .find(|v| v.origin == "youtube_frame" && &v.rel_path == path)?;
        Some(Answer {
            frame: path,
            sha256: &visual.source.as_ref()?.sha256,
            actual_sec: visual.timestamp_sec?,
            visible_step: &visual.description,
            output_section: embedded_in(note, visual),
        })
    });
    let open_gap = answer
        .is_none()
        .then(|| record.stop.as_deref().unwrap_or("answer not retained"));
    Question {
        record,
        answer,
        open_gap,
    }
}

pub fn build<'a>(
    state: &'a RunState,
    outline: &'a Outline,
    published: Option<&'a str>,
) -> Result<Report<'a>> {
    let progress = state.jobs.progress();
    let note = published.unwrap_or_default();
    // A summary quote must not steal the location of the actual step.
    let body = note.find("\n## ").map_or(note, |i| &note[i + 1..]);
    let sampled = state.artifact_path("visuals").is_file();
    let mut topics = vec![];
    for section in &outline.sections {
        let section_id = String::from(section.section_id);
        let mut ranges = vec![];
        for segment in section.segments.clone() {
            let part = &outline.segments[segment];
            ranges.push(TextRange {
                segment,
                evidence_id: &part.evidence.fields().evidence_id,
                bytes: part.range()?,
                caption_times: &part.timeline,
                analysed: part.analysed,
            });
        }
        let steps = section
            .findings
            .iter()
            .filter(|f| {
                matches!(
                    f.category,
                    Category::Objective | Category::Command | Category::Fact | Category::VisualCue
                )
            })
            .map(|finding| Step {
                finding,
                verbatim_in_section: body.find(&finding.text).map(|pos| section_at(body, pos)),
            })
            .collect();
        let questions: Vec<_> = progress
            .questions
            .iter()
            .filter(|q| q.section_id == section_id)
            .map(|q| question(state, q, note))
            .collect();
        let no_visual_reason = questions
            .is_empty()
            .then_some(if section.source != "transcript" {
                "Outside timed video sampling"
            } else if !sampled {
                "Sampling pending"
            } else if ranges.iter().any(|r| !r.analysed) {
                "Incomplete analysis, visual need unknown"
            } else {
                "No timed demonstration identified"
            });
        topics.push(Topic {
            section_id,
            source: &section.source,
            attribution: section.attribution.as_deref(),
            ranges,
            steps,
            output_section: questions
                .iter()
                .find_map(|q| q.answer.as_ref()?.output_section.map(str::to_owned)),
            questions,
            no_visual_reason,
            review: Verdict::Unchecked,
        });
    }
    let frames = state.visuals.iter().filter(|v| v.origin == "youtube_frame");
    Ok(Report {
        schema_version: V1,
        run_id: progress.run,
        link_id: &state.link_id,
        source_id: outline
            .segments
            .first()
            .map(|s| &s.evidence.fields().capture.source_id),
        duration_sec: state.duration_sec,
        transcript: if state.kind != LinkKind::YouTube {
            "not applicable"
        } else if topics.iter().any(|t| t.source == "transcript") {
            "retrieved"
        } else {
            "absent"
        },
        retrieved_segments: outline.segments.len(),
        analysed_segments: outline.segments.iter().filter(|s| s.analysed).count(),
        caption_rows: outline.segments.iter().map(|s| s.timeline.len()).sum(),
        frames: &progress.frames,
        retained: frames.clone().count(),
        embedded: frames.filter(|v| embedded_in(note, v).is_some()).count(),
        gaps: &outline.gaps,
        research: &outline.research,
        comments: outline.comments.as_ref(),
        note_model_review: if published.is_some() {
            "pass"
        } else {
            "no published note"
        },
        topics,
    })
}

// Keep untrusted captions, answers and headings inside one inline code span.
fn quoted(text: &str) -> String {
    let longest = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest + 1);
    format!("{fence} {} {fence}", text.replace(['\n', '\r'], " "))
}

impl<'a> Report<'a> {
    pub fn record_lesson(&mut self, lesson: &crate::drafting::LessonDraft) {
        for topic in &mut self.topics {
            let headings: Vec<_> = lesson
                .sections
                .iter()
                .filter(|s| {
                    topic
                        .ranges
                        .iter()
                        .any(|r| s.section.evidence.contains(r.evidence_id))
                })
                .map(|s| s.heading())
                .collect();
            if !headings.is_empty() {
                topic.output_section = Some(headings.join(" · "));
                if topic.ranges.iter().all(|r| r.analysed)
                    && topic.questions.iter().all(|q| q.open_gap.is_none())
                {
                    topic.review = Verdict::Supported;
                }
            }
        }
    }

    // Writers can supply an explicit destination for paraphrases too.
    // Neither writing nor a verdict can change the observed evidence or gaps.
    pub fn record_output(&mut self, section_id: SectionId, heading: Option<String>) -> Result<()> {
        let topic = self.topic(section_id)?;
        topic.output_section = heading;
        topic.review = Verdict::Unchecked;
        Ok(())
    }

    pub fn record_review(&mut self, section_id: SectionId, verdict: Verdict) -> Result<()> {
        self.topic(section_id)?.review = verdict;
        Ok(())
    }

    fn topic(&mut self, section_id: SectionId) -> Result<&mut Topic<'a>> {
        let id = String::from(section_id);
        self.topics
            .iter_mut()
            .find(|t| t.section_id == id)
            .context("Unknown coverage section")
    }

    pub fn save(&self, state: &RunState) -> Result<()> {
        let path = state.artifact_path("coverage");
        fs::write(
            path.with_extension("json"),
            serde_json::to_vec_pretty(self)?,
        )?;
        fs::write(path, self.markdown()?)?;
        Ok(())
    }

    fn matrix(&self, out: &mut String) -> Result<()> {
        writeln!(
            out,
            "\n## Video topics\n\n| Topic | First cue or question | Transcript (timed rows) | Analysed segments | Inspected | Embedded | Open questions | Review |\n|---|---|---|---|---|---|---|---|"
        )?;
        if self.transcript == "absent" {
            writeln!(out, "| — | — | absent | — | — | — | — | — |")?;
        }
        for (i, t) in self
            .topics
            .iter()
            .enumerate()
            .filter(|(_, t)| t.source == "transcript")
        {
            let captions: usize = t.ranges.iter().map(|r| r.caption_times.len()).sum();
            let analysed = t.ranges.iter().filter(|r| r.analysed).count();
            let inspected = t
                .questions
                .iter()
                .flat_map(|q| &q.record.attempts)
                .filter(|a| a.inspected)
                .count();
            let embedded = t
                .questions
                .iter()
                .filter(|q| {
                    q.answer
                        .as_ref()
                        .is_some_and(|a| a.output_section.is_some())
                })
                .count();
            let open = t.questions.iter().filter(|q| q.open_gap.is_some()).count();
            let cue = t
                .steps
                .first()
                .map(|s| &s.finding.text)
                .or_else(|| t.questions.first().map(|q| &q.record.text))
                .map(|text| quoted(&crate::fetch::truncate_str(text, 80)).replace('|', "\\|"))
                .unwrap_or_else(|| "—".into());
            let n = i + 1;
            writeln!(
                out,
                "| [Topic {n}](#topic-{n}) | {cue} | {captions} | {analysed}/{} | {inspected} | {embedded} | {open} | {:?} |",
                t.ranges.len(),
                t.review
            )?;
        }
        Ok(())
    }

    fn markdown(&self) -> Result<String> {
        let id = self.link_id;
        let mut out = format!(
            "# Coverage — {id}\n\n[Outline]({id}_outline.json) · [Coverage data]({id}_coverage.json)\n\n"
        );
        writeln!(
            out,
            "Retrieved {} text segments · analysed {}. Transcript {} · {} timestamped captions.",
            self.retrieved_segments, self.analysed_segments, self.transcript, self.caption_rows
        )?;
        if self.transcript != "not applicable" {
            let f = self.frames;
            let duration = self
                .duration_sec
                .map_or("unknown".into(), |d| format!("{d}s"));
            writeln!(
                out,
                "\nIndividual samples only. Video duration {duration}.\n\nPlanned {} · {} capture attempts · captured {} · filtered {} · inspected {} · retained {} · embedded {}.",
                f.planned,
                f.attempted,
                f.captured,
                f.filtered,
                f.inspected,
                self.retained,
                self.embedded
            )?;
        }
        if let Some(comments) = self.comments {
            writeln!(
                out,
                "\n[{} comment dispositions]({id}_comment_analysis.md)",
                comments.disposition_count()
            )?;
        }
        writeln!(
            out,
            "\nModel review of note — {}. Topic judgements are separate. Text matches show exact wording only. Frame use requires an embed.",
            self.note_model_review
        )?;
        if !self.gaps.is_empty() {
            writeln!(out, "\n## Capture and analysis gaps\n")?;
            for gap in self.gaps {
                let label = match gap {
                    Gap::ExtractionLimit(reason) => format!("Capture limit — {reason}"),
                    Gap::HiddenSection(section) => format!("Hidden section — {section}"),
                    Gap::MissingInterval(time) => format!("Missing caption — {time}"),
                    Gap::CommentsDisabled => "Comments disabled".into(),
                    Gap::MissingCaptions => "Captions unavailable".into(),
                    Gap::Unavailable(reason) => format!("Unavailable — {reason}"),
                    Gap::Analysis { segment, reason } => format!("Segment {segment} — {reason}"),
                };
                writeln!(out, "- {}", quoted(&label))?;
            }
        }
        if self.transcript != "not applicable" {
            self.matrix(&mut out)?;
        }
        for (i, t) in self.topics.iter().enumerate() {
            writeln!(
                out,
                "\n## Topic {}\n\n[{}]({id}_{}.md) · section `{}` · review {:?}\n",
                i + 1,
                t.source,
                t.source,
                t.section_id,
                t.review
            )?;
            if let Some(heading) = &t.output_section {
                writeln!(out, "- Output section {}", quoted(heading))?;
            }
            if let Some(author) = t.attribution {
                writeln!(out, "- Attribution {}", quoted(author))?;
            }
            for r in &t.ranges {
                let status = if r.analysed {
                    "analysed"
                } else {
                    "OPEN — unanalysed"
                };
                let times = match (r.caption_times.first(), r.caption_times.last()) {
                    (Some(a), Some(b)) if a == b => format!(" · at {a}"),
                    (Some(a), Some(b)) => format!(" · first {a}, last {b}"),
                    _ => String::new(),
                };
                writeln!(
                    out,
                    "- Segment {} · bytes {}..{} · {status}{times}",
                    r.segment, r.bytes.start, r.bytes.end
                )?;
            }
            for step in &t.steps {
                let f = step.finding;
                let label = match f.category {
                    Category::VisualCue => "Visual cue",
                    Category::Command => "Command",
                    Category::Objective => "Objective",
                    _ => "Finding",
                };
                write!(out, "- {label} {}", quoted(&f.text))?;
                for o in &f.originals {
                    write!(out, " · bytes {}..{}", o.bytes.start, o.bytes.end)?;
                }
                if let Some(section) = step.verbatim_in_section {
                    write!(out, " · exact match in {}", quoted(section))?;
                }
                writeln!(out)?;
            }
            if let Some(reason) = t.no_visual_reason {
                writeln!(out, "- Visual — {reason}")?;
            }
            for q in &t.questions {
                writeln!(out, "- Question {}", quoted(&q.record.text))?;
                for a in &q.record.attempts {
                    let status = if a.filtered {
                        "filtered"
                    } else if a.inspected {
                        "inspected"
                    } else {
                        "not inspected"
                    };
                    write!(out, "  - Target {}s · attempts {}", a.target_sec, a.seeks)?;
                    if let Some(actual) = a.actual_sec {
                        write!(out, " · actual {actual}s")?;
                    }
                    write!(out, " · {status}")?;
                    if let Some(reason) = &a.reason {
                        write!(out, " · {}", quoted(reason))?;
                    }
                    writeln!(out)?;
                }
                if let Some(a) = &q.answer {
                    let usage = a.output_section.map_or("not embedded".into(), |s| {
                        format!("embedded in {}", quoted(s))
                    });
                    writeln!(
                        out,
                        "  - [{}s]({}) · {} · {usage}",
                        a.actual_sec,
                        a.frame,
                        quoted(a.visible_step)
                    )?;
                }
                if let Some(reason) = q.open_gap {
                    writeln!(
                        out,
                        "  - **OPEN** — {}. Retry or withhold the visual claim.",
                        quoted(reason)
                    )?;
                }
            }
        }
        Ok(out)
    }
}

#[test]
fn writing_and_review_do_not_resolve_missing_evidence() -> Result<()> {
    use crate::{
        evidence::Section,
        model::{AiBackend, BudgetConfig},
        supervisor::Supervisor,
    };

    let id = SectionId::new()?;
    let root = std::env::temp_dir().join(format!("coverage-{}", String::from(id)));
    let mut state = RunState::new(
        "https://youtu.be/12345678901",
        &root,
        AiBackend::Codex,
        BudgetConfig::default(),
    );
    fs::create_dir(&root)?;
    state.jobs = Supervisor::open(&root, None, state.budget.profile)?;
    state.jobs.questions().push(QuestionRecord {
        section_id: id.into(),
        text: "Which file?".into(),
        attempts: vec![],
        stop: Some("candidate limit".into()),
    });
    let outline = Outline {
        schema_version: V1,
        sections: vec![Section {
            section_id: id,
            source: "transcript".into(),
            attribution: None,
            segments: 0..0,
            findings: vec![],
        }],
        segments: vec![],
        gaps: vec![Gap::MissingInterval("01:00".into())],
        comments: None,
        research: vec![],
    };
    let mut report = build(&state, &outline, None)?;
    assert!(
        report
            .record_review(SectionId::new()?, Verdict::Supported)
            .is_err()
    );
    report.record_review(id, Verdict::Disputed)?;
    assert!(report.markdown()?.contains("Disputed"));
    report.record_output(id, Some("Stage one file".into()))?;
    assert_eq!(report.topics[0].review, Verdict::Unchecked);
    assert_eq!(
        report.topics[0].questions[0].open_gap,
        Some("candidate limit")
    );
    assert!(report.markdown()?.contains("Missing caption — 01:00"));
    drop(state);
    fs::remove_dir_all(root)?;
    Ok(())
}
