use crate::evidence::{Category, Outline, partition};
use crate::fetch::truncate_str;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, VecDeque};

#[derive(Deserialize)]
pub struct Suggestion {
    pub timestamp_sec: u64,
    pub reason: String,
}

#[derive(PartialOrd, Ord, PartialEq, Eq, Clone, Copy)]
enum Priority {
    Suggested,
    Command,
    Demonstration,
}

pub struct Question {
    pub text: String,
    priority: Priority,
    pub times: VecDeque<u64>,
    pub record: usize,
    pub attempts: usize,
    pub answered: bool,
}

pub struct Topic {
    pub id: String,
    pub start: Option<u64>,
    pub questions: Vec<Question>,
    pub repeats: usize,
    pub stop: Option<&'static str>,
}

impl Topic {
    fn passes(&self) -> usize {
        self.questions.iter().map(|q| q.attempts).sum()
    }

    pub fn pending(&self) -> Option<usize> {
        if self.stop.is_some() {
            return None;
        }
        self.questions
            .iter()
            .position(|q| !q.answered && !q.times.is_empty())
    }

    fn add(&mut self, time: u64, label: &str, priority: Priority) {
        let label = label.trim();
        if label.is_empty() {
            return;
        }
        let text = if label.ends_with('?') {
            truncate_str(label, 180)
        } else {
            format!(
                "What visible details demonstrate “{}”?",
                truncate_str(label, 160)
            )
        };
        if let Some(q) = self.questions.iter_mut().find(|q| q.text == text) {
            q.times.push_back(time);
            q.priority = q.priority.max(priority);
        } else {
            self.questions.push(Question {
                text,
                priority,
                times: VecDeque::from([time]),
                record: 0,
                attempts: 0,
                answered: false,
            });
        }
    }
}

// Sections already incorporate creator chapters and validated comment timelines.
// Only a caption row owns a seek time. Model suggestions cannot create one.
pub fn topics(
    outline: &Outline,
    transcript: &str,
    duration: u64,
    suggestions: Vec<Suggestion>,
) -> Result<Vec<Topic>> {
    let mut hints = BTreeMap::new();
    for s in suggestions {
        hints.entry(s.timestamp_sec).or_insert(s.reason);
    }
    let mut topics = vec![];
    for section in outline.sections.iter().filter(|s| s.source == "transcript") {
        let segments = &outline.segments[section.segments.clone()];
        let start = segments.first().context("Empty topic")?.range()?.start;
        let end = segments.last().unwrap().range()?.end;
        let mut rows = BTreeMap::new();
        for line in transcript
            .get(start..end)
            .context("Invalid caption range")?
            .lines()
        {
            if let Some(time) = partition::clock(line) {
                rows.entry(time)
                    .or_insert_with(|| hints.remove(&time).map(|s| (Priority::Suggested, s)));
            }
        }
        for f in &section.findings {
            let priority = match f.category {
                Category::VisualCue => Priority::Demonstration,
                Category::Command => Priority::Command,
                _ => continue,
            };
            for original in &f.originals {
                let owner = segments
                    .iter()
                    .find(|s| s.evidence.fields().evidence_id == original.evidence_id)
                    .context("Missing caption owner")?;
                let quote = owner.lookup(transcript, original, transcript.len())?;
                let offset = original.bytes.start;
                let line_start = transcript[..offset].rfind('\n').map_or(0, |p| p + 1);
                let Some(line) = transcript[line_start..].lines().next() else {
                    continue;
                };
                let Some(time) = partition::clock(line) else {
                    continue;
                };
                if let Some(slot) = rows.get_mut(&time)
                    && slot.as_ref().is_none_or(|(p, _)| *p < priority)
                {
                    let label =
                        partition::stamp(quote).map_or(quote, |stamp| &quote[stamp.len()..]);
                    *slot = Some((priority, label.replace('\n', " ")));
                }
            }
        }
        let mut topic = Topic {
            id: section.section_id.into(),
            start: rows.keys().next().copied(),
            questions: vec![],
            repeats: 0,
            stop: None,
        };
        for (time, cue) in rows {
            if let Some((priority, label)) = cue {
                topic.add(time, &label, priority);
            }
        }
        for q in &mut topic.questions {
            q.times.retain(|&time| time < duration);
            // A continuous chapter can span the whole recording.
            if let Some(i) = q.times.iter().position(|&t| late(t, duration)) {
                q.times.rotate_left(i);
            }
        }
        topic.questions.sort_by_key(|q| {
            let final_third = q.times.front().is_some_and(|&t| late(t, duration));
            std::cmp::Reverse((final_third, q.priority))
        });
        topics.push(topic);
    }
    Ok(topics)
}

fn late(time: u64, duration: u64) -> bool {
    time >= duration - duration / 3
}

// One attempt per active topic per round. When slots are scarce, reserve a
// final-third demonstration, then prefer strong cues far from earlier picks.
pub fn round(topics: &[Topic], slots: usize, duration: u64) -> Vec<usize> {
    let mut pending: Vec<_> = topics
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let q = &t.questions[t.pending()?];
            Some((i, q.priority, q.times[0]))
        })
        .collect();
    // Local rejections can free image slots. Finish the previous pass first.
    if let Some(pass) = pending.iter().map(|&(i, _, _)| topics[i].passes()).min() {
        pending.retain(|&(i, _, _)| topics[i].passes() == pass);
    }
    if pending.len() <= slots {
        return pending.into_iter().map(|(i, _, _)| i).collect();
    }
    let mut selected = Vec::new();
    while selected.len() < slots {
        let (index, _) = pending
            .iter()
            .enumerate()
            .max_by_key(|&(_, &(_, priority, time))| {
                let distance = selected
                    .iter()
                    .map(|&(_, t)| time.abs_diff(t))
                    .min()
                    .unwrap_or(time);
                (
                    selected.is_empty() && late(time, duration),
                    priority,
                    distance,
                )
            })
            .unwrap();
        let (i, _, time) = pending.remove(index);
        selected.push((i, time));
    }
    selected.into_iter().map(|(i, _)| i).collect()
}
