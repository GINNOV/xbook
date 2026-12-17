use crate::budget::Profile;
use crate::model::{BudgetConfig, RunState};
use anyhow::Result;

#[derive(Default)]
pub struct Options {
    pub profile: Option<Profile>,
    pub goal: String,
    pub links: Option<usize>,
    pub comments: Option<usize>,
    pub frames: Option<usize>,
}

pub fn parse(name: &str) -> Result<Option<Profile>> {
    Ok(match name.trim().to_ascii_lowercase().as_str() {
        "auto" => None,
        "quick" | "q" => Some(Profile::Quick),
        "deep" | "d" => Some(Profile::Deep),
        "comprehensive" | "c" => Some(Profile::Comprehensive),
        _ => anyhow::bail!("Choose quick, deep, comprehensive or auto"),
    })
}

fn classify(text: &str) -> Option<(Profile, &'static str)> {
    let words = text.to_lowercase();
    let has = |terms: &[&str]| {
        words
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| terms.contains(&w))
    };
    if has(&[
        "triage",
        "skim",
        "quick",
        "announcement",
        "overview",
        "summary",
    ]) {
        Some((Profile::Quick, "a short overview or triage"))
    } else if has(&[
        "dense",
        "comprehensive",
        "exhaustive",
        "masterclass",
        "advanced",
    ]) {
        Some((
            Profile::Comprehensive,
            "a dense demonstration with more details to check",
        ))
    } else if has(&[
        "tutorial",
        "walkthrough",
        "practical",
        "lesson",
        "guide",
        "steps",
    ]) {
        Some((Profile::Deep, "a practical tutorial with steps to follow"))
    } else {
        None
    }
}

impl Options {
    pub fn recommend(&self, state: &RunState) -> (Profile, String) {
        if let Some((profile, reason)) = classify(&self.goal) {
            return (profile, format!("your goal suggests {reason}"));
        }
        let previous = if state.title.is_none() && state.kind != crate::model::LinkKind::Image {
            crate::supervisor::recovery::previous(state)
        } else {
            None
        };
        let metadata = previous.as_ref().unwrap_or(state);
        let source = metadata.title.as_deref().unwrap_or(&state.input);
        if let Some((profile, reason)) = classify(source) {
            return (profile, format!("source suggests {reason}"));
        }
        if metadata.duration_sec.is_some_and(|s| s >= 3600) && metadata.candidates.len() >= 10 {
            return (
                Profile::Comprehensive,
                "long recording with many references".into(),
            );
        }
        (
            Profile::Deep,
            "limited metadata, balanced depth for a possible tutorial".into(),
        )
    }

    pub fn apply(&self, state: &mut RunState) {
        let profile = if state.run_dir.exists() {
            state.budget.profile
        } else {
            self.profile.unwrap_or_else(|| self.recommend(state).0)
        };
        let limits = profile.limits();
        let cap =
            |value: Option<usize>, ceiling: u32| value.unwrap_or(usize::MAX).min(ceiling as usize);
        state.budget = BudgetConfig {
            profile,
            max_links: cap(self.links, limits.pages),
            max_comments: cap(self.comments, limits.comments),
            max_frames: cap(self.frames, limits.candidates),
            ..Default::default()
        };
    }

    pub fn describe(&self, state: &RunState) {
        if !state.run_dir.exists() {
            let (suggestion, reason) = self.recommend(state);
            println!("Recommend {suggestion:?} · {reason}");
        }
        let budget = &state.budget;
        let limits = budget.profile.limits();
        println!(
            "Profile {:?} · {} links · {} comments · {} frame candidates · {} vision images",
            budget.profile, budget.max_links, budget.max_comments, budget.max_frames, limits.images
        );
        println!(
            "{} calls · {} tokens · {} active minutes",
            limits.calls,
            limits.tokens,
            limits.active.as_secs() / 60
        );
    }
}
