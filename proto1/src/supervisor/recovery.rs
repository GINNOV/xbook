//! Private runtime state for the legacy six-stage launcher. Only committed
//! files enter the next attempt. Browser and model exchange files never do.
use super::{Supervisor, budget};
use crate::budget::Denied;
use crate::checkpoint::publish;
use crate::fetch::ego::{Space, SpaceAction};
use crate::model::{
    RunState, StageId, StageStatus,
    v1::{ContentHash, RunId, V1},
};
use anyhow::{Context, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) type Files = BTreeMap<PathBuf, ContentHash>;
const HEAD: &str = ".resume.json";

pub(super) fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let data = serde_json::to_string(value)?;
    publish(
        path,
        &serde_json::to_vec(&(ContentHash::of(data.as_bytes()), data))?,
    )
}

pub(super) fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    decode(&checkpoint_bytes(path)?)
}

fn checkpoint_bytes(path: &Path) -> Result<Vec<u8>> {
    ensure!(path.symlink_metadata()?.is_file(), "Invalid checkpoint");
    Ok(fs::read(path)?)
}

pub(crate) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let (hash, data): (ContentHash, String) = serde_json::from_slice(bytes)?;
    ensure!(
        ContentHash::of(data.as_bytes()) == hash,
        "Damaged checkpoint"
    );
    Ok(serde_json::from_str(&data)?)
}

fn files(state: &RunState) -> Result<Files> {
    ensure!(
        state.assets_dir.symlink_metadata()?.is_dir(),
        "Invalid assets directory"
    );
    let mut files = Files::new();
    for dir in [&state.run_dir, &state.assets_dir] {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if dir == &state.run_dir
                && ((path.extension().is_none_or(|e| e != "md")
                    && path != state.artifact_path("outline")
                    && path != state.artifact_path("claims").with_extension("json")
                    && path != state.artifact_path("draft").with_extension("json")
                    && path != state.artifact_path("coverage").with_extension("json"))
                    || path == state.artifact_path("debug"))
            {
                continue;
            }
            ensure!(
                path.symlink_metadata()?.is_file(),
                "Unexpected evidence path"
            );
            files.insert(
                path.strip_prefix(&state.run_dir)?.to_owned(),
                ContentHash::of(&fs::read(path)?),
            );
        }
    }
    Ok(files)
}

fn relocate(state: &mut RunState, root: &Path) {
    state.run_dir = root.into();
    state.assets_dir = root.join("assets");
}

pub fn checkpoint(state: &mut RunState) -> Result<()> {
    state.jobs.persist()?;
    state.committed_operation = state.jobs.progress().operation;
    save(
        &state.run_dir.join(HEAD),
        &(V1, state.jobs.progress().run, &*state, files(state)?),
    )
}

pub(crate) fn read_checkpoint(root: &Path) -> Result<(RunId, RunState, Files)> {
    ensure!(root.symlink_metadata()?.is_dir(), "Invalid run directory");
    decode_checkpoint(root, &checkpoint_bytes(&root.join(HEAD))?)
}

fn decode_checkpoint(root: &Path, bytes: &[u8]) -> Result<(RunId, RunState, Files)> {
    let (_, run, mut state, expected): (V1, RunId, RunState, Files) = decode(bytes)?;
    relocate(&mut state, root);
    ensure!(
        (state.kind, state.link_id.clone()) == crate::model::classify_input(&state.input),
        "Source changed"
    );
    Ok((run, state, expected))
}

// Recommendations may use previous local metadata without resuming or
// contacting any provider. Only restore verifies files and opens the ledger.
pub fn previous(state: &RunState) -> Option<RunState> {
    let dir = state.previous_runs().next()?;
    let (_, saved, _) = read_checkpoint(&dir).ok()?;
    (saved.link_id == state.link_id && saved.kind == state.kind).then_some(saved)
}

fn validate_resume(state: &RunState) -> Result<StageId> {
    let name = state
        .run_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let suffix = name.strip_prefix(&state.link_id);
    ensure!(
        suffix == Some("")
            || suffix
                .and_then(|s| s.strip_prefix('-'))
                .and_then(|n| n.parse::<usize>().ok())
                .is_some_and(|n| n >= 2),
        "Source does not match run folder"
    );
    ensure!(
        state.stages.iter().map(|(id, _)| *id).eq(StageId::ALL),
        "Invalid checkpoint stages"
    );
    let next = StageId::ALL
        .into_iter()
        .find(|id| {
            !matches!(
                state.stage_status(*id),
                StageStatus::Done(_) | StageStatus::Skipped(_)
            )
        })
        .context("No unfinished stage")?;
    ensure!(
        state.jobs.progress().operation >= state.committed_operation,
        "Saved usage predates this checkpoint"
    );
    if state.reuse.is_none()
        && crate::fetch::ego::public_url(&state.input)
        && matches!(state.stage_status(StageId::Ingest), StageStatus::Done(_))
        && next != StageId::Synthesize
    {
        ensure!(state.jobs.progress().space, "Missing saved browser binding");
    }
    let limits = state.budget.profile.limits();
    ensure!(
        state.budget.max_links <= limits.pages as usize
            && state.budget.max_comments <= limits.comments as usize
            && state.budget.max_frames <= limits.candidates as usize
            && (24576..=65536).contains(&state.budget.analysis_bytes),
        "Invalid checkpoint limits"
    );
    let outline = state.artifact_path("outline");
    if outline.try_exists()? {
        let saved: crate::evidence::Outline = serde_json::from_slice(&fs::read(outline)?)?;
        let source = crate::evidence::source_id(state)?;
        for segment in saved.segments {
            let capture = &segment.evidence.fields().capture;
            ensure!(
                capture.source_id == source
                    && (capture.run_id == state.jobs.progress().run
                        || state
                            .reuse
                            .as_ref()
                            .is_some_and(|r| r.captures.contains(&capture.run_id))),
                "Checkpoint evidence belongs to another run or source"
            );
        }
    } else {
        ensure!(
            !matches!(state.stage_status(StageId::PlanLinks), StageStatus::Done(_)),
            "Missing completed analysis"
        );
    }
    Ok(next)
}

pub fn restore(root: &Path) -> Result<RunState> {
    let head = root.join(HEAD);
    ensure!(root.symlink_metadata()?.is_dir(), "Invalid run directory");
    let original = checkpoint_bytes(&head).context("Cannot read checkpoint")?;
    let (run, mut state, expected) = decode_checkpoint(root, &original)
        .map_err(|error| anyhow::anyhow!("Invalid checkpoint: {error}"))?;
    ensure!(!state.artifact_path("note").exists(), "Already complete");
    state.jobs = Supervisor::open(root, Some(run), state.budget.profile)?;
    let recheck = |state: &RunState| -> Result<()> {
        ensure!(
            checkpoint_bytes(&head)? == original,
            "Checkpoint changed during recovery"
        );
        ensure!(
            files(state)? == expected,
            "Evidence changed. Original preserved"
        );
        Ok(())
    };
    recheck(&state)?;
    let next = validate_resume(&state)?;
    let usage = state.jobs.ledger().usage();
    eprintln!(
        "Verified checkpoint. Charged model calls = {} · {} tokens · {} images · {} artifacts",
        usage.calls,
        usage.tokens,
        usage.images,
        expected.len()
    );
    if state.jobs.verify_space(root, SpaceAction::Check)? == Space::Missing {
        let charges = checkpoint_bytes(&state.jobs.path)?;
        let wait = std::time::Instant::now();
        let answer = crate::tui::prompt_line(&format!(
            "Ego Lite space missing for {}. Resume Stage {} ({}) with the remaining {:?} budget. Type replace to create a background space, or Enter to stay stopped: ",
            state.link_id,
            next.number(),
            next.label(),
            state.budget.profile
        ))?;
        ensure!(
            answer == "replace",
            "Recovery declined. Checkpoint retained"
        );
        // Human decision time is outside the active run budget.
        *state.jobs.clock.as_mut().unwrap() += wait.elapsed();
        recheck(&state)?;
        ensure!(
            checkpoint_bytes(&state.jobs.path)? == charges,
            "Usage changed during recovery"
        );
        state.jobs.verify_space(root, SpaceAction::Replace)?;
    }
    recheck(&state)?;
    state.jobs.restored = expected;
    state.jobs.persist()?;
    Ok(state)
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn attempt<T>(
    state: &mut RunState,
    work: impl FnOnce(&mut RunState) -> Result<T>,
) -> Result<T> {
    let attempt = state.jobs.begin_attempt()?;
    let root = state.run_dir.clone();
    let before = files(state)?;
    let dir = root.join(format!(".stage-{}", String::from(attempt)));
    fs::create_dir(&dir)?;
    let scratch = Scratch(dir);
    fs::create_dir(scratch.0.join("assets"))?;
    for path in before.keys() {
        fs::copy(root.join(path), scratch.0.join(path))?;
    }
    relocate(state, &scratch.0);
    let result = work(state).and_then(|value| {
        state.jobs.gate()?;
        Ok((value, files(state)?))
    });
    relocate(state, &root);
    let (value, after) = result?;
    ensure!(files(state)? == before, "Evidence changed during stage");
    state.jobs.gate()?;
    for (path, hash) in after {
        if before.get(&path) != Some(&hash) {
            // Later stages extend the outline and coverage in place. Keep the
            // verified version once, by digest, before publishing its successor.
            if let Some(old) = state.jobs.restored.get(&path)
                && before.get(&path) == Some(old)
            {
                let saved = root.join(format!(".verified-{}", old.as_str()));
                if !saved.try_exists()? {
                    publish(&saved, &fs::read(root.join(&path))?)?;
                }
                ensure!(
                    ContentHash::of(&checkpoint_bytes(&saved)?) == *old,
                    "Saved evidence changed"
                );
            }
            fs::rename(scratch.0.join(&path), root.join(path))?;
        }
    }
    Ok(value)
}

impl Supervisor {
    pub fn admit_page(&mut self, key: &str, depth: u32, cap: usize) -> Result<bool> {
        self.gate()?;
        let now = self.now();
        let reservation = self
            .progress
            .as_mut()
            .unwrap()
            .ledger
            .reserve_page(now, key, depth, cap);
        if reservation == Err(Denied::SkipOptional) {
            return Ok(false);
        }
        self.retry_limit = budget(reservation)?;
        self.persist()?;
        Ok(true)
    }

    pub fn finish_page(&mut self, elapsed: Duration) -> Result<bool> {
        if let Some(reserved) = self.retry_limit.take() {
            self.settle_frame(reserved, elapsed)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn reserve_frame(&mut self, retry: Option<&str>) -> Result<Option<Duration>> {
        self.gate()?;
        let now = self.now();
        match self
            .progress
            .as_mut()
            .unwrap()
            .ledger
            .reserve_frame(now, retry)
        {
            Err(Denied::SkipOptional) => Ok(None),
            result => budget(result).map(Some),
        }
    }

    pub fn settle_frame(&mut self, reserved: Duration, spent: Duration) -> Result<()> {
        self.progress
            .as_mut()
            .unwrap()
            .ledger
            .settle_frame(reserved, spent);
        self.persist()
    }
}

pub(crate) fn verified(root: &Path) -> Result<(RunId, RunState, Files)> {
    let (run, state, expected) = read_checkpoint(root)?;
    ensure!(
        files(&state)? == expected,
        "Evidence changed. Original preserved"
    );
    ensure!(
        matches!(
            state.stage_status(crate::model::StageId::Synthesize),
            crate::model::StageStatus::Done(_)
        ),
        "Incomplete lesson"
    );
    Ok((run, state, expected))
}

pub(crate) fn reuse(
    next: &mut RunState,
    dest: &crate::Destination,
    root: &Path,
    run: RunId,
    revision: crate::model::v1::RevisionId,
    captured: chrono::DateTime<chrono::Utc>,
    retry: bool,
) -> Result<()> {
    let (id, mut state, files) = verified(root)?;
    let draft: crate::drafting::LessonDraft = serde_json::from_slice(&fs::read(
        state.artifact_path("draft").with_extension("json"),
    )?)?;
    ensure!(
        id == run && draft.revision_id == revision && !draft.sections.is_empty(),
        "Mismatched evidence checkpoint"
    );
    let progress: super::Progress = load(&root.join(".jobs.json"))?;
    ensure!(progress.run == run, "Checkpoint run changed");
    let mut captures = state.reuse.take().map(|r| r.captures).unwrap_or_default();
    captures.push(run);
    let images = draft
        .images
        .iter()
        .map(|record| {
            let f = record.fields();
            (f.path.as_str().to_owned(), f.capture.run_id)
        })
        .collect();
    state.reuse = Some(crate::repeat::Reuse {
        captures,
        retry,
        images,
    });
    state.captured_at = Some(captured);
    if retry {
        state.budget.max_links = state.budget.max_links.min(next.budget.max_links);
        state.budget.max_frames = state.budget.max_frames.min(next.budget.max_frames);
    }
    state.backend = next.backend;
    state.settings = next.settings.clone();
    state.lesson_goal = next.lesson_goal.clone();
    state.replace = next.replace.take();
    state.debug_entries.clear();
    ensure!(
        state.artifact_path("outline").is_file(),
        "Missing saved evidence outline"
    );
    for id in StageId::ALL {
        state.set_stage(
            id,
            if id == StageId::Synthesize {
                StageStatus::Pending
            } else {
                StageStatus::Skipped("Reused verified evidence".into())
            },
        );
    }
    let note = state.artifact_path("note");
    relocate(&mut state, &next.run_dir);
    crate::pipeline::initialize(&mut state, dest)?;
    *state.jobs.questions() = progress.questions;
    for (path, hash) in files {
        if root.join(&path) == note {
            continue;
        }
        let data = fs::read(root.join(&path))?;
        ensure!(
            ContentHash::of(&data) == hash,
            "Evidence changed during copy"
        );
        fs::write(state.run_dir.join(path), data)?;
    }
    checkpoint(&mut state)?;
    *next = state;
    Ok(())
}
