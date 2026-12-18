use super::{Cancel, Supervisor};
use crate::model::{RunState, StageId, StageStatus, format_timestamp};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Frames {
    pub planned: usize,
    pub attempted: usize,
    pub captured: usize,
    pub inspected: usize,
    #[serde(default)]
    pub filtered: usize,
    targets: std::collections::BTreeSet<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    pub state: String,
    pub actual: Option<f64>,
}

#[derive(Debug, Default)]
pub struct Dashboard {
    pub task: &'static str,
    pub paused: bool,
    running: bool,
    evidence: String,
    gaps: Vec<String>,
    retained: usize,
    embedded: usize,
    chapters: Vec<(u64, String)>,
    target: Option<u64>,
    pub player: Option<Player>,
    pub wait: Option<(&'static str, Instant)>,
}

fn chapters(description: &str) -> Vec<(u64, String)> {
    description
        .lines()
        .filter_map(|line| {
            let (stamp, title) = line.trim().split_once(char::is_whitespace)?;
            let mut seconds = 0u64;
            if !(2..=3).contains(&stamp.split(':').count()) {
                return None;
            }
            for part in stamp.split(':') {
                seconds = seconds.checked_mul(60)?.checked_add(part.parse().ok()?)?;
            }
            Some((
                seconds,
                crate::fetch::truncate_str(title, 50).replace(char::is_control, " "),
            ))
        })
        .collect()
}

// Called outside stage scratch space. Only published files count as evidence.
pub fn stage(state: &mut RunState, stage: StageId) {
    let artifacts = state
        .list_artifacts()
        .into_iter()
        .filter(|a| a.exists && a.suffix != "debug")
        .map(|a| a.suffix)
        .collect::<Vec<_>>();
    let running = matches!(state.stage_status(stage), StageStatus::Running);
    let live = &mut state.jobs.live;
    live.task = stage.label();
    live.running = running;
    live.evidence = if artifacts.is_empty() {
        "none yet".into()
    } else {
        artifacts.join(", ")
    };
    live.gaps = state
        .debug_entries
        .iter()
        .filter(|entry| {
            let title = entry.title.to_lowercase();
            title.contains("failed") || title.contains("unavailable") || title.contains("withheld")
        })
        .map(|entry| entry.title.clone())
        .collect();
    if state
        .debug_entries
        .iter()
        .any(|e| e.title == "YouTube capture" && e.body.starts_with("0 transcript segments,"))
    {
        live.gaps.push("missing captions".into());
    }
    if running && stage == StageId::Visuals {
        state.jobs.live.chapters = chapters(
            &std::fs::read_to_string(state.artifact_path("description")).unwrap_or_default(),
        );
    }
    let frames = state.visuals.iter().filter(|v| v.origin == "youtube_frame");
    if matches!(state.stage_status(StageId::Visuals), StageStatus::Done(_)) {
        state.jobs.live.retained = frames.clone().count();
        if let Ok(note) = std::fs::read_to_string(state.artifact_path("note")) {
            state.jobs.live.embedded = frames
                .filter(|v| {
                    std::iter::once(&v.rel_path)
                        .chain(v.annotated_rel_path.iter())
                        .any(|p| {
                            note.contains(&format!("![[{p}]]"))
                                || note.contains(&format!("![[{p}|"))
                        })
                })
                .count();
        }
    }
}

impl Supervisor {
    pub fn frames(&mut self) -> &mut Frames {
        &mut self.progress.as_mut().unwrap().frames
    }

    pub fn target(&mut self, seconds: u64) {
        self.live.target = Some(seconds);
        self.live.player = None;
        let f = self.frames();
        f.attempted += 1;
        f.targets.insert(seconds);
    }

    pub fn show(&self) {
        let Some(p) = &self.progress else { return };
        let d = &self.live;
        let f = &p.frames;
        let usage = p.ledger.usage();
        let chapter = d
            .target
            .and_then(|ts| {
                d.chapters
                    .iter()
                    .filter(|(s, _)| *s <= ts)
                    .max_by_key(|(s, _)| *s)
            })
            .map_or("unknown", |(_, title)| title);
        let target = d.target.map(format_timestamp).unwrap_or_else(|| "—".into());
        let player = d
            .player
            .as_ref()
            .map_or("unknown", |p| p.state.as_str())
            .replace(char::is_control, " ");
        let actual = d
            .player
            .as_ref()
            .and_then(|p| p.actual)
            .map_or_else(|| "unknown".into(), |t| format!("{t:.2}s"));
        let (wait, elapsed) = d.wait.map_or(("none", Duration::ZERO), |(kind, start)| {
            (kind, start.elapsed())
        });
        let model = if p.ledger.pending().next().is_some() {
            "working"
        } else {
            "idle"
        };
        let mut gaps = d.gaps.clone();
        if f.inspected + f.filtered < f.captured {
            gaps.push(format!(
                "{} captures without inspection",
                f.captured - f.inspected - f.filtered
            ));
        }
        let gaps = if gaps.is_empty() {
            "none reported".into()
        } else {
            gaps.join(", ")
        };
        let control = match self.cancel {
            Cancel::Active if !d.running && d.wait.is_none() => "idle",
            Cancel::Active => "active",
            Cancel::Pause if d.paused => "paused at checkpoint",
            Cancel::Pause => "pause requested",
            Cancel::Stop if !d.running && d.wait.is_none() => "stopped",
            Cancel::Stop => "stop requested",
            Cancel::Halt => "halted",
        };
        eprintln!(
            "Task {} · {control} · elapsed {:.1}s · wait {wait} {:.1}s
Chapter {chapter} · target {target} · actual {actual} · player {player} · retries {}
Frame sample · planned {} · attempted {} · captured {} · inspected {} · retained {} · embedded {} · filtered {}
Evidence {} · gaps {gaps}
Model {model} · {} calls · ~{} tokens · {} images · cost unknown",
            d.task,
            p.ledger.active().as_secs_f32(),
            elapsed.as_secs_f32(),
            f.attempted.saturating_sub(f.targets.len()),
            f.planned,
            f.attempted,
            f.captured,
            f.inspected,
            d.retained,
            d.embedded,
            f.filtered,
            if d.evidence.is_empty() {
                "verifying"
            } else {
                &d.evidence
            },
            usage.calls,
            usage.tokens,
            usage.images
        );
    }
}
