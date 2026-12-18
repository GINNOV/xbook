mod policy;

use crate::ai::{self, InputId, Role, parse_json_from_llm};
use crate::budget::Research;
use crate::debug_log::log_debug;
use crate::evidence::{Category, Outline};
use crate::fetch::youtube::{FrameStatus, extract_youtube_frame};
use crate::model::{AnnotationSpec, RunState, VisualAsset, format_timestamp};
use crate::supervisor::Cancel;
use crate::visual::{Candidates, Duplicate};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{fmt::Write, fs, path::Path};

// Keep unsuccessful attempts with the durable counters. A stage restart
// can discard a frame file without refunding its capture or inspection.
#[derive(Debug, Serialize, Deserialize)]
pub struct QuestionRecord {
    pub section_id: String,
    pub text: String,
    pub attempts: Vec<Attempt>,
    pub stop: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub target_sec: u64,
    pub seeks: usize,
    pub actual_sec: Option<f64>,
    pub inspected: bool,
    pub filtered: bool,
    pub asset: Option<String>,
    pub reason: Option<String>,
}

impl QuestionRecord {
    fn latest(&mut self) -> &mut Attempt {
        self.attempts.last_mut().expect("started candidate")
    }
}

impl Attempt {
    fn describe(&self) -> String {
        if let Some(actual) = self.actual_sec {
            let detail = match &self.asset {
                Some(file) => format!("answered by {file}"),
                None => self.reason.clone().unwrap_or_default(),
            };
            format!("target {}s, actual {actual}s — {detail}", self.target_sec)
        } else {
            format!(
                "{}s unavailable — {}",
                self.target_sec,
                self.reason.as_deref().unwrap_or_default()
            )
        }
    }
}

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
    let context = outline.planning(state)?;
    let prompt = format!(
        "You are selecting key video frames. Suggest practical questions about visible steps across chapters including the final third. Use observed transcript timestamps only, never infer speech. Repeat a question for alternative times. Return only JSON {{\"frames\":[{{\"timestamp_sec\":123,\"reason\":\"Which settings are enabled?\"}}]}} or an empty frames array.\n{}",
        context
    );
    let result = ai::text(
        state,
        Role::Planning,
        &prompt,
        vec![InputId::text(&context)],
    )
    .and_then(|raw| parse_json_from_llm::<Plan>(&raw));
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
    record: usize,
    path: &Path,
    actual: f64,
) -> Result<Outcome> {
    let mut source = match candidates.read(path, state) {
        Ok(source) => source,
        Err(e) => {
            state.jobs.frames().filtered += 1;
            state.jobs.questions()[record].latest().filtered = true;
            return Ok(if e.is::<Duplicate>() {
                Outcome::Duplicate(e.to_string())
            } else {
                Outcome::Rejected(e.to_string())
            });
        }
    };
    let question = &state.jobs.progress().questions[record].text;
    let prompt = format!(
        r#"Inspect this real video frame at {actual}s. Question: {question}
Keep only if the visible pixels directly answer the question. Give a concrete visible answer or null. Reject filler, illegible, irrelevant or redundant views. Never infer events between samples.
{}
Return only JSON {{"keep":false,"answer":null,"reject_reason":"why","redundant":false,"cleaned_text":null,"annotations":[]}}. cleaned_text is verbatim legible text only."#,
        crate::annotate::instructions(state.budget.profile)
    );
    let result = ai::vision(state, &prompt, path, &source.sha256)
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
    state.jobs.questions()[record].latest().inspected = true;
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
    let topic = state.jobs.progress().questions[record].section_id.clone();
    state.jobs.charge(Research::Keep(&topic))?;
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
        relevance: state.jobs.progress().questions[record].text.clone(),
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

fn bind_questions(state: &mut RunState, topics: &mut [policy::Topic]) {
    let records = state.jobs.questions();
    for record in records.iter_mut() {
        for attempt in &mut record.attempts {
            if attempt
                .asset
                .as_ref()
                .is_some_and(|path| !state.visuals.iter().any(|v| &v.rel_path == path))
            {
                attempt.asset = None;
                attempt.reason = Some("interrupted before retention".into());
                record.stop = Some("answer not retained".into());
            }
        }
    }
    for topic in topics {
        for q in &mut topic.questions {
            q.record = records
                .iter()
                .position(|r| r.section_id == topic.id && r.text == q.text)
                .unwrap_or_else(|| {
                    records.push(QuestionRecord {
                        section_id: topic.id.clone(),
                        text: q.text.clone(),
                        attempts: vec![],
                        stop: Some("sampling interrupted".into()),
                    });
                    records.len() - 1
                });
            q.answered = records[q.record].attempts.iter().any(|a| a.asset.is_some());
        }
    }
}

pub fn sample(
    state: &mut RunState,
    outline: &Outline,
    rejected: &mut Vec<String>,
) -> Result<String> {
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
        suggest(state, outline)?
    } else {
        vec![]
    };
    let transcript = fs::read_to_string(state.artifact_path("transcript"))?;
    let mut topics = policy::topics(outline, &transcript, duration, hints)?;
    bind_questions(state, &mut topics);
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
            q.attempts += 1;
            state.jobs.questions()[q.record].attempts.push(Attempt {
                target_sec: time,
                seeks: 0,
                actual_sec: None,
                inspected: false,
                filtered: false,
                asset: None,
                reason: Some("interrupted".into()),
            });
            let before = state.jobs.frames().attempted;
            let capture = capture_target(state, time, &path);
            let seeks = state.jobs.frames().attempted - before;
            let attempt = state.jobs.questions()[q.record].latest();
            attempt.seeks = seeks;
            let actual = match capture {
                Ok(actual) => actual,
                Err(e) if state.jobs.cancel == Cancel::Active => {
                    let reason = format!("- `[{stamp}]` extraction failed: {e}");
                    log_debug(state, "Ego Lite", "Video frame unavailable", reason.clone());
                    rejected.push(reason);
                    state.jobs.questions()[q.record].latest().reason = Some(e.to_string());
                    topic.repeats = 0;
                    continue;
                }
                Err(e) => return Err(e),
            };
            attempt.actual_sec = Some(actual);
            state.jobs.frames().captured += 1;
            let outcome = inspect(state, &mut candidates, q.record, &path, actual)?;
            topic.repeats = if matches!(outcome, Outcome::Duplicate(_)) {
                topic.repeats + 1
            } else {
                0
            };
            if topic.repeats == 2 {
                topic.stop = Some("two consecutive redundant candidates");
            }
            let attempt = state.jobs.questions()[q.record].latest();
            match outcome {
                Outcome::Answer(file) => {
                    q.answered = true;
                    attempt.asset = Some(file);
                    attempt.reason = None;
                }
                Outcome::Rejected(reason) | Outcome::Duplicate(reason) => {
                    fs::remove_file(path)?;
                    rejected.push(format!("- `{fname}` rejected: {reason}"));
                    attempt.reason = Some(reason);
                }
            }
        }
    }
    log_debug(
        state,
        "Stage 5: Visuals",
        "Sampled targets and decisions",
        format!("{trace}\n{}", rejected.join("\n")),
    );
    let exhausted = capacity(state).1;
    describe(&mut report, &topics, exhausted, state.jobs.questions())?;
    Ok(report)
}

fn describe(
    report: &mut String,
    topics: &[policy::Topic],
    exhausted: &str,
    records: &mut [QuestionRecord],
) -> Result<()> {
    for (i, t) in topics.iter().enumerate() {
        let start = t.start.map_or("untimed".into(), format_timestamp);
        writeln!(report, "\n### Topic {} [{start}]", i + 1)?;
        for q in &t.questions {
            records[q.record].stop = (!q.answered).then(|| {
                t.stop
                    .unwrap_or(if q.times.is_empty() {
                        "no further verified times"
                    } else {
                        exhausted
                    })
                    .to_owned()
            });
        }
        // A retry can return a different plan. Retain the previous questions
        // even if the new planner omits them or has no remaining budget.
        let mut history = records.iter().filter(|r| r.section_id == t.id).peekable();
        if history.peek().is_none() {
            writeln!(
                report,
                "No visual needed — no timed demonstration identified."
            )?;
        }
        for record in history {
            let result = match &record.stop {
                None => "answered".to_owned(),
                Some(reason) if record.attempts.is_empty() => format!("skipped — {reason}"),
                Some(reason) => format!("unanswered — {reason}"),
            };
            writeln!(report, "- {} — {result}", record.text)?;
            for attempt in &record.attempts {
                writeln!(report, "  - {}", attempt.describe())?;
            }
        }
    }
    Ok(())
}

pub fn retry_missing(state: &mut RunState) -> Result<()> {
    let path = state.artifact_path("visuals");
    if !path.try_exists()? {
        return Ok(());
    }
    let mut report = fs::read_to_string(&path)?;
    let mut candidates = Candidates::default();
    for index in 0..state.jobs.progress().questions.len() {
        let q = &state.jobs.progress().questions[index];
        if q.attempts.iter().any(|a| a.asset.is_some()) {
            continue;
        }
        let Some(time) = q
            .attempts
            .iter()
            .rev()
            .find(|a| a.actual_sec.is_none())
            .map(|a| a.target_sec)
        else {
            continue;
        };
        let marker = format!("- `[{}]` extraction failed", format_timestamp(time));
        if !report.contains(&marker) || capacity(state).0 == 0 {
            continue;
        }
        state.jobs.charge(Research::Candidates(1))?;
        let file = state.assets_dir.join(format!("retry_{time}s.jpg"));
        let before = state.jobs.frames().attempted;
        let result = capture_target(state, time, &file);
        let seeks = state.jobs.frames().attempted - before;
        state.jobs.questions()[index].attempts.push(Attempt {
            target_sec: time,
            seeks,
            actual_sec: result.as_ref().ok().copied(),
            inspected: false,
            filtered: false,
            asset: None,
            reason: result.as_ref().err().map(ToString::to_string),
        });
        let actual = match result {
            Ok(t) => t,
            Err(_) if state.jobs.cancel == Cancel::Active => continue,
            Err(e) => return Err(e),
        };
        state.jobs.frames().captured += 1;
        match inspect(state, &mut candidates, index, &file, actual)? {
            Outcome::Answer(asset) => {
                let question = &mut state.jobs.questions()[index];
                question.stop = None;
                question.latest().asset = Some(asset.clone());
                report = report
                    .lines()
                    .filter(|l| !l.starts_with(&marker))
                    .collect::<Vec<_>>()
                    .join("\n");
                writeln!(report, "\nRecovered frame at {actual}s · {asset}")?;
                fs::write(&path, &report)?;
            }
            Outcome::Duplicate(reason) | Outcome::Rejected(reason) => {
                fs::remove_file(file)?;
                state.jobs.questions()[index].latest().reason = Some(reason);
            }
        }
    }
    Ok(())
}
