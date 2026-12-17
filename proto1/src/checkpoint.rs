//! One private, caller-supplied directory per run. A single writer publishes
//! immutable evidence first, then the run and its completed units in one rename.
//! Only portable v1 metadata and curated evidence belong here.
use crate::model::v1::*;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

const HEAD: &str = "checkpoint.json";

/// Include all operation-specific inputs (including relevant profile options)
/// as digests, never raw prompts, provider responses or runtime settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub operation: String,
    pub input_hash: ContentHash,
    pub settings_hash: ContentHash,
    pub rules: String,
    pub prompt_version: String,
    pub model: String,
    pub kind: EvidenceKind,
    pub locator: Locator,
    pub attribution: String,
}

pub struct Request {
    pub name: String,
    pub recipe: Recipe,
    pub parents: Vec<String>,
    /// Set only on dated inputs. A refresh advances this lower bound.
    pub fresh_since: Option<DateTime<Utc>>,
}

impl Request {
    fn accepts(&self, captured_at: DateTime<Utc>) -> bool {
        self.fresh_since.is_none_or(|date| captured_at >= date)
    }

    fn capture(&self, run: &RunRecord, inputs: &[&Verified]) -> Capture {
        Capture {
            run_id: run.run_id,
            source_id: run.source_id.clone(),
            kind: self.recipe.kind.clone(),
            locator: self.recipe.locator.clone(),
            parent: inputs
                .first()
                .map(|input| input.evidence.fields().evidence_id.clone()),
            outcome: Outcome::Complete,
        }
    }
}

pub struct Output {
    pub bytes: Vec<u8>,
    pub outcome: Outcome,
    pub captured_at: DateTime<Utc>,
    pub run: RunRecord,
}

pub struct Verified {
    pub evidence: EvidenceRecord,
    pub citation: Citation,
    pub bytes: Vec<u8>,
    revision: ContentHash,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Unit {
    name: String,
    recipe: Recipe,
    // Hash entire parent records, not just output bytes. A new rule or
    // refreshed capture must also invalidate descendants with identical text.
    parents: Vec<ContentHash>,
    captured_at: DateTime<Utc>,
    evidence: EvidenceRecord,
    copy: u32,
}

impl Unit {
    fn verified(&self, bytes: Vec<u8>) -> Result<Verified> {
        let fields = self.evidence.fields();
        Ok(Verified {
            evidence: self.evidence.clone(),
            citation: Citation {
                evidence_id: fields.evidence_id.clone(),
                original_locator: fields.capture.locator.clone(),
                hash: fields.hash.clone(),
                attribution: self.recipe.attribution.clone(),
            },
            bytes,
            revision: digest(self)?,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    schema_version: V1,
    run: RunRecord,
    units: Vec<Unit>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    snapshot: Snapshot,
    checksum: ContentHash,
}

pub struct Store {
    root: PathBuf,
    snapshot: Snapshot,
    head: Option<ContentHash>,
}

fn digest(value: &impl Serialize) -> Result<ContentHash> {
    Ok(ContentHash::of(&serde_json::to_vec(value)?))
}

fn directory(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "expected a private directory"
    );
    Ok(path.canonicalize()?)
}

// All filenames are generated internally. Never join a path from disk, even
// a v1 RelativePath, as it could traverse a symlink.
fn read_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        metadata => {
            ensure!(metadata?.is_file(), "refusing link or non-file");
            Ok(Some(fs::read(path)?))
        }
    }
}

fn blob_name(hash: &ContentHash, copy: u32) -> String {
    format!("{}-{copy}.blob", hash.as_str())
}

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_file_name(format!(".{}.tmp", String::from(RunId::new()?)));
    let mut file = File::create_new(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result?;
    #[cfg(unix)]
    File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}

impl Store {
    pub fn create(root: &Path, run: RunRecord) -> Result<Self> {
        let mut store = Self {
            root: directory(root)?,
            snapshot: Snapshot {
                schema_version: V1,
                run,
                units: vec![],
            },
            head: None,
        };
        store.commit(store.snapshot.clone())?;
        Ok(store)
    }

    pub fn open(root: &Path, run_id: RunId, source: &SourceId) -> Result<Self> {
        let root = directory(root)?;
        let bytes = read_file(&root.join(HEAD))?.context("missing checkpoint")?;
        let checkpoint: Checkpoint = serde_json::from_slice(&bytes)
            .context("warning: unknown or damaged checkpoint format, original preserved")?;
        let snapshot = &checkpoint.snapshot;
        ensure!(
            digest(snapshot)? == checkpoint.checksum && serde_json::to_vec(&checkpoint)? == bytes,
            "warning: checkpoint changed or unsupported, original preserved"
        );
        ensure!(
            snapshot.run.run_id == run_id && &snapshot.run.source_id == source,
            "checkpoint belongs to another run or source"
        );
        Ok(Self {
            root,
            snapshot: checkpoint.snapshot,
            head: Some(ContentHash::of(&bytes)),
        })
    }

    pub fn run(&self) -> &RunRecord {
        &self.snapshot.run
    }

    fn check_head(&self) -> Result<()> {
        ensure!(
            directory(&self.root)? == self.root,
            "checkpoint directory changed"
        );
        let path = self.root.join(HEAD);
        ensure!(
            read_file(&path)?.as_deref().map(ContentHash::of) == self.head,
            "warning: existing or changed checkpoint preserved, reopen before writing"
        );
        Ok(())
    }

    fn commit(&mut self, snapshot: Snapshot) -> Result<()> {
        self.check_head()?;
        let checkpoint = Checkpoint {
            checksum: digest(&snapshot)?,
            snapshot,
        };
        let bytes = serde_json::to_vec(&checkpoint)?;
        publish(&self.root.join(HEAD), &bytes)?;
        self.head = Some(ContentHash::of(&bytes));
        self.snapshot = checkpoint.snapshot;
        Ok(())
    }

    fn save(&mut self, run: RunRecord, unit: Option<Unit>) -> Result<()> {
        let previous = self.run();
        ensure!(
            previous.run_id == run.run_id && previous.source_id == run.source_id,
            "run or source changed"
        );
        ensure!(
            run.usage.input_tokens >= previous.usage.input_tokens
                && run.usage.output_tokens >= previous.usage.output_tokens
                && run.usage.elapsed_ms >= previous.usage.elapsed_ms
                && run.stage_attempts.starts_with(&previous.stage_attempts),
            "cannot roll back recorded usage or attempts"
        );
        let mut next = self.snapshot.clone();
        next.run = run;
        next.units.extend(unit);
        self.commit(next)
    }

    pub fn save_progress(&mut self, run: RunRecord) -> Result<()> {
        self.save(run, None)
    }

    // Reuse intact bytes across attributions. Never repair a corrupted
    // original in place, even when recapture yields the same content.
    fn store_blob(&self, bytes: &[u8]) -> Result<(RelativePath, u32)> {
        let hash = ContentHash::of(bytes);
        for copy in 0..=u32::MAX {
            let name = blob_name(&hash, copy);
            let path = self.root.join(&name);
            match read_file(&path)? {
                Some(existing) if existing != bytes => continue,
                Some(_) => (),
                None => publish(&path, bytes)?,
            }
            return Ok((name.try_into()?, copy));
        }
        anyhow::bail!("no free blob slot")
    }

    fn lookup(
        &self,
        request: &Request,
        parents: &[ContentHash],
        capture: &Capture,
    ) -> Result<Option<Verified>> {
        let Some(unit) = self.snapshot.units.iter().rev().find(|unit| {
            unit.name == request.name && unit.recipe == request.recipe && unit.parents == parents
        }) else {
            return Ok(None);
        };
        let fields = unit.evidence.fields();
        let name = blob_name(&fields.hash, unit.copy);
        if &fields.capture != capture
            || fields.path != RelativePath::try_from(name.clone())?
            || !request.accepts(unit.captured_at)
        {
            return Ok(None);
        }
        let Some(bytes) = read_file(&self.root.join(name))? else {
            return Ok(None);
        };
        if ContentHash::of(&bytes) != fields.hash {
            return Ok(None);
        }
        Ok(Some(unit.verified(bytes)?))
    }

    /// Walk in dependency order. A read-only probe returns None on misses.
    /// A producer receives only verified inputs and the last committed usage.
    pub fn resume(
        &mut self,
        plan: &[Request],
        mut produce: impl FnMut(&Request, &[&Verified], &RunRecord) -> Result<Option<Output>>,
    ) -> Result<BTreeMap<String, Verified>> {
        self.check_head()?;
        let mut seen = BTreeSet::new();
        for request in plan {
            ensure!(
                request.parents.iter().all(|name| seen.contains(name))
                    && seen.insert(&request.name),
                "expected unique units in dependency order"
            );
        }
        let mut verified = BTreeMap::new();
        for request in plan {
            let Some(inputs): Option<Vec<&Verified>> = request
                .parents
                .iter()
                .map(|name| verified.get(name))
                .collect()
            else {
                eprintln!("checkpoint miss {} (missing dependency)", request.name);
                continue;
            };
            let parents = inputs
                .iter()
                .map(|input| input.revision.clone())
                .collect::<Vec<_>>();
            let capture = request.capture(self.run(), &inputs);
            if let Some(hit) = self.lookup(request, &parents, &capture)? {
                eprintln!("checkpoint hit {}", request.name);
                verified.insert(request.name.clone(), hit);
                continue;
            }
            eprintln!("checkpoint miss {}", request.name);
            let Some(output) = produce(request, &inputs, self.run())? else {
                continue;
            };
            if output.outcome != Outcome::Complete || !request.accepts(output.captured_at) {
                self.save_progress(output.run)?;
                continue;
            }
            self.check_head()?;
            let (path, copy) = self.store_blob(&output.bytes)?;
            let evidence = EvidenceRecord::new(capture, &output.bytes, path)?;
            let unit = Unit {
                name: request.name.clone(),
                recipe: request.recipe.clone(),
                parents,
                captured_at: output.captured_at,
                evidence,
                copy,
            };
            let result = unit.verified(output.bytes)?;
            self.save(output.run, Some(unit))?;
            verified.insert(request.name.clone(), result);
        }
        Ok(verified)
    }
}

#[cfg(test)]
mod tests;
