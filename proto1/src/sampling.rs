mod policy;

use crate::ai::{call_text, call_vision, parse_json_from_llm};
use crate::budget::Research;
use crate::debug_log::log_debug;
use crate::evidence::{Category, Outline};
use crate::fetch::youtube::{FrameStatus, extract_youtube_frame};
use crate::model::{AnnotationSpec, RunState, VisualAsset, format_timestamp};
use crate::supervisor::Cancel;
use crate::visual::{Candidates, Duplicate};
use anyhow::Result;
use serde::Deserialize;
use std::{fmt::Write, fs, path::Path};

fn capture_target(state: &mut RunState, seconds: u64, path: &Path) -> Result<f64> {
    let target = format!("frame-{seconds}");
    let mut attempts = 0;
    let mut reason = "Frame budget exhausted";
    while let Some(wait) = state
        .jobs
        .reserve_frame((attempts > 0).then_some(target.as_str()))?
    {
        reason = match extract_youtube_frame(state, seconds, path, wait)? {
            (FrameStatus::Captured, Some(actual)) => return Ok(actual),
            (FrameStatus::Stalled, _) => "Video seek timed out",
            (FrameStatus::AdTimeout, _) => "Ad sequence timed out",
            (FrameStatus::Exhausted, _) => anyhow::bail!("Frame recovery exhausted"),
            _ => anyhow::bail!("No verified seekable video"),
        };
        attempts += 1;
    }
    anyhow::bail!("{reason} after {attempts} attempts")
}

#[derive(Deserialize)]
struct Plan {
    frames: Vec<policy::Suggestion>,
}

fn suggest(state: &mut RunState, outline: &Outline) -> Result<Vec<policy::Suggestion>> {
    let prompt = format!(
        "You are selecting key video frames. Suggest practical questions about visible steps across chapters including the final third. Use observed transcript timestamps only, never infer speech. Repeat a question for alternative times. Return only JSON {{\"frames\":[{{\"timestamp_sec\":123,\"reason\":\"Which settings are enabled?\"}}]}} or an empty frames array.\n{}",
        outline.planning(state)?
    );
    let result = call_text(state, &prompt).and_then(|raw| parse_json_from_llm::<Plan>(&raw));
    state.jobs.gate()?;
    match result {
        Ok(plan) => Ok(plan.frames),
        Err(_) => {
            log_debug(
                state,
                "Stage 5: Visuals",
                "Frame suggestions unavailable",
                "Using timed outline cues",
            );
            Ok(vec![])
        }
    }
}

#[derive(Deserialize)]
struct Inspection {
    keep: bool,
    answer: Option<String>,
    reject_reason: Option<String>,
    #[serde(default)]
    redundant: bool,
    cleaned_text: Option<String>,
    #[serde(default, deserialize_with = "crate::annotate::proposals")]
    annotations: Vec<AnnotationSpec>,
}

enum Outcome {
    Answer(String),
    Rejected(String),
    Duplicate(String),
}

fn inspect(
    state: &mut RunState,
    candidates: &mut Candidates,
    topic: &str,
    question: &str,
    path: &Path,
    actual: f64,
) -> Result<Outcome> {
    let mut source = match candidates.read(path, state) {
        Ok(source) => source,
        Err(e) => {
            state.jobs.frames().filtered += 1;
            return Ok(if e.is::<Duplicate>() {
                Outcome::Duplicate(e.to_string())
            } else {
                Outcome::Rejected(e.to_string())
            });
        }
    };
    let prompt = format!(
        r#"Inspect this real video frame at {actual}s. Question: {question}
Keep only if the visible pixels directly answer the question. Give a concrete visible answer or null. Reject filler, illegible, irrelevant or redundant views. Never infer events between samples.
{}
Return only JSON {{"keep":false,"answer":null,"reject_reason":"why","redundant":false,"cleaned_text":null,"annotations":[]}}. cleaned_text is verbatim legible text only."#,
        crate::annotate::instructions(state.budget.profile)
    );
    let result = call_vision(state, &prompt, &[path.to_owned()])
        .and_then(|raw| parse_json_from_llm::<Inspection>(&raw));
    state.jobs.gate()?;
    let insp = match result {
        Ok(insp) => insp,
        Err(e) if e.to_string().contains("Run budget") => {
            return Ok(Outcome::Rejected("model budget exhausted".into()));
        }
        Err(_) => return Ok(Outcome::Rejected("visual inspection unavailable".into())),
    };
    state.jobs.frames().inspected += 1;
    if insp.redundant {
        return Ok(Outcome::Duplicate(
            insp.reject_reason
                .unwrap_or_else(|| "redundant view".into()),
        ));
    }
    let Some(answer) = insp.answer.filter(|a| insp.keep && !a.trim().is_empty()) else {
        return Ok(Outcome::Rejected(
            insp.reject_reason
                .unwrap_or_else(|| "no visible answer".into()),
        ));
    };
    state.jobs.charge(Research::Keep(topic))?;
    source.verified_text = insp.cleaned_text;
    let rel_path = path
        .strip_prefix(&state.run_dir)?
        .to_string_lossy()
        .into_owned();
    state.visuals.push(VisualAsset {
        source: Some(source),
        rel_path: rel_path.clone(),
        annotated_rel_path: None,
        origin: "youtube_frame".into(),
        timestamp_sec: Some(actual),
        description: answer,
        relevance: question.into(),
        annotations: insp.annotations,
    });
    Ok(Outcome::Answer(rel_path))
}

fn capacity(state: &RunState) -> (usize, &'static str) {
    let ledger = state.jobs.ledger();
    let limits = ledger.profile().limits();
    let remaining = state
        .budget
        .max_frames
        .min(limits.candidates as usize)
        .saturating_sub(ledger.candidates_used() as usize);
    let vision = limits.images.saturating_sub(ledger.usage().images) as usize;
    if vision < remaining {
        (vision, "vision limit")
    } else {
        (remaining, "candidate limit")
    }
}

pub fn sample(state: &mut RunState, rejected: &mut Vec<String>) -> Result<String> {
    let outline = Outline::read(state)?;
    let duration = state.duration_sec.unwrap_or_default();
    let mut report =
        String::from("\n## Visual questions\n\nOnly individual samples were checked.\n");
    if !outline.sections.iter().any(|s| s.source == "transcript") {
        report.push_str("Skipped — no caption topics.\n");
        return Ok(report);
    }
    // Avoid a second planning pass when every chapter already has a cue.
    let needs_suggestions = outline.sections.iter().any(|s| {
        s.source == "transcript" && !s.findings.iter().any(|f| f.category == Category::VisualCue)
    });
    let hints = if needs_suggestions && capacity(state).0 > 0 && duration > 0 {
        suggest(state, &outline)?
    } else {
        vec![]
    };
    let transcript = fs::read_to_string(state.artifact_path("transcript"))?;
    let mut topics = policy::topics(&outline, &transcript, duration, hints)?;
    let limit = state.budget.profile.limits().kept_per_topic;
    if duration == 0 {
        report.push_str("No verified duration. Capture skipped.\n");
    }
    let mut candidates = Candidates::default();
    let mut trace = String::new();
    let count: usize = topics
        .iter()
        .flat_map(|t| &t.questions)
        .map(|q| q.times.len())
        .sum();
    state.jobs.frames().planned = count.min(state.budget.max_frames);
    loop {
        for t in &mut topics {
            if state.jobs.ledger().kept(&t.id) >= limit {
                t.stop = Some("topic limit");
            }
        }
        let (slots, _) = capacity(state);
        let round = policy::round(&topics, slots, duration);
        if round.is_empty() {
            break;
        }
        for index in round {
            let topic = &mut topics[index];
            let current = topic.pending().unwrap();
            let q = &mut topic.questions[current];
            let time = q.times.pop_front().unwrap();
            state.jobs.charge(Research::Candidates(1))?;
            let n = state.jobs.ledger().candidates_used();
            let fname = format!("frame_{n:02}_{time}s.jpg");
            let path = state.assets_dir.join(&fname);
            let stamp = format_timestamp(time);
            writeln!(trace, "- `[{stamp}]` ({time}s) — {}", q.text)?;
            let actual = match capture_target(state, time, &path) {
                Ok(actual) => actual,
                Err(e) if state.jobs.cancel == Cancel::Active => {
                    let reason = format!("- `[{stamp}]` extraction failed: {e}");
                    log_debug(state, "Ego Lite", "Video frame unavailable", reason.clone());
                    rejected.push(reason);
                    q.attempts.push(format!("{time}s unavailable — {e}"));
                    topic.repeats = 0;
                    continue;
                }
                Err(e) => return Err(e),
            };
            state.jobs.frames().captured += 1;
            let outcome = inspect(state, &mut candidates, &topic.id, &q.text, &path, actual)?;
            topic.repeats = if matches!(outcome, Outcome::Duplicate(_)) {
                topic.repeats + 1
            } else {
                0
            };
            if topic.repeats == 2 {
                topic.stop = Some("two consecutive redundant candidates");
            }
            let detail = match outcome {
                Outcome::Answer(file) => {
                    q.answered = true;
                    format!("answered by {file}")
                }
                Outcome::Rejected(reason) | Outcome::Duplicate(reason) => {
                    fs::remove_file(path)?;
                    rejected.push(format!("- `{fname}` rejected: {reason}"));
                    reason
                }
            };
            q.attempts
                .push(format!("target {time}s, actual {actual}s — {detail}"));
        }
    }
    log_debug(
        state,
        "Stage 5: Visuals",
        "Sampled targets and decisions",
        format!("{trace}\n{}", rejected.join("\n")),
    );
    describe(&mut report, &topics, capacity(state).1)?;
    Ok(report)
}

fn describe(report: &mut String, topics: &[policy::Topic], exhausted: &str) -> Result<()> {
    for (i, t) in topics.iter().enumerate() {
        let start = t.start.map_or("untimed".into(), format_timestamp);
        writeln!(report, "\n### Topic {} [{start}]", i + 1)?;
        if t.questions.is_empty() {
            writeln!(
                report,
                "No visual needed — no timed demonstration identified."
            )?;
        }
        for q in &t.questions {
            let result = if q.answered {
                "answered".into()
            } else {
                let reason = t.stop.unwrap_or(if q.times.is_empty() {
                    "no further verified times"
                } else {
                    exhausted
                });
                let status = if q.attempts.is_empty() {
                    "skipped"
                } else {
                    "unanswered"
                };
                format!("{status} — {reason}")
            };
            writeln!(report, "- {} — {result}", q.text)?;
            for attempt in &q.attempts {
                writeln!(report, "  - {attempt}")?;
            }
        }
    }
    Ok(())
}
