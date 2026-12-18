//! Private runtime state for the legacy six-stage launcher. Only committed
//! files enter the next attempt. Browser and model exchange files never do.
use super::{Supervisor, budget};
use crate::budget::Denied;
use crate::checkpoint::publish;
use crate::model::{
    RunState,
    v1::{ContentHash, RunId, V1},
};
use anyhow::{Result, ensure};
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
    ensure!(path.symlink_metadata()?.is_file(), "Invalid checkpoint");
    decode(&fs::read(path)?)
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
    save(
        &state.run_dir.join(HEAD),
        &(V1, state.jobs.progress().run, &*state, files(state)?),
    )
}

pub(crate) fn read_checkpoint(root: &Path) -> Result<(RunId, RunState, Files)> {
    ensure!(root.symlink_metadata()?.is_dir(), "Invalid run directory");
    let (_, run, mut state, expected): (V1, RunId, RunState, Files) = load(&root.join(HEAD))?;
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

pub fn restore(root: &Path) -> Result<RunState> {
    let (run, mut state, expected) = read_checkpoint(root)?;
    ensure!(!state.artifact_path("note").exists(), "Already complete");
    state.jobs = Supervisor::open(root, Some(run), state.budget.profile)?;
    ensure!(
        files(&state)? == expected,
        "Evidence changed. Original preserved"
    );
    state.jobs.persist()?;
    state.jobs.verify_space(root, false)?;
    eprintln!(
        "Verified checkpoint. Charged model calls = {}",
        state.jobs.progress().ledger.usage().calls
    );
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
    use crate::model::{StageId, StageStatus};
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
