//! The private intent pins the opening comparison across process restarts.
//! Only the final archive record makes a revision a replacement baseline.
use super::super::directory::{Stamp, WriteMode, lock};
use super::{
    lookup::{Check, Index},
    *,
};
use crate::revision::{Decision, PublishedNote, Snapshot};

const INTENT: &str = ".delivery.json";
const PROPOSAL: &str = ".proposal.json";

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Target {
    path: RelativePath,
    parents: Vec<(u64, u64)>,
    before: Option<Stamp>,
    after: ContentHash,
}

#[derive(Serialize, Deserialize)]
struct Intent {
    stage: RunId,
    archive: ContentHash,
    target: Option<Target>,
}

struct Plan {
    target: Target,
    data: Vec<u8>,
}

pub(super) fn revision(bytes: &[u8]) -> Option<RevisionId> {
    #[derive(Deserialize)]
    struct Identity {
        revision: RevisionId,
    }
    let text = String::from_utf8_lossy(bytes);
    let header = body(&text).ok()?.0?;
    Some(serde_yaml_ng::from_str::<Identity>(header).ok()?.revision)
}

impl Index {
    fn committed(&self, archive: &Archive) -> Result<bool> {
        let mut matches = self.archives.iter().filter(|a| {
            a.revision.run_id == archive.revision.run_id
                || a.revision.revision_id == archive.revision.revision_id
        });
        let Some(existing) = matches.next() else {
            return Ok(false);
        };
        ensure!(
            matches.next().is_none() && existing == archive,
            "Revision or run collision"
        );
        Ok(true)
    }

    fn active_revision(&self, path: &str) -> Result<Option<RevisionId>> {
        let (parent, name) = path.rsplit_once('/').context("Missing note directory")?;
        Ok(revision(&bytes(&self.dirs[parent].reopen()?, name)?))
    }

    fn plan(&self, archive: &Archive, generated: &[u8], update: bool) -> Result<Option<Plan>> {
        let lesson = archive.revision.lesson_id;
        let inbox = format!("Inbox/{}.md", String::from(lesson));
        let Ok(found) = self.note(lesson) else {
            return Ok(None);
        };
        let path = found.unwrap_or(&inbox);
        let (parent, name) = path.rsplit_once('/').context("Missing note directory")?;
        let dir = self.dirs[parent].reopen()?;
        let (before, data) = if update {
            if found.is_none() || safe_link(path).is_err() {
                return Ok(None);
            }
            let (stamp, bytes) = dir.stamped(name)?;
            let Some(revision) = revision(&bytes) else {
                return Ok(None);
            };
            let mut candidates = self
                .archives
                .iter()
                .filter(|a| a.revision.lesson_id == lesson && a.revision.revision_id == revision);
            let Some(old) = candidates.next() else {
                return Ok(None);
            };
            if candidates.next().is_some() || old.source.source_id != archive.source.source_id {
                return Ok(None);
            }
            let baseline = PublishedNote {
                revision: &old.revision,
                original_path: &old.snapshot().try_into()?,
            };
            let snapshot = [Snapshot {
                path: &path.to_owned().try_into()?,
                lesson_id: Some(lesson),
                revision_id: Some(revision),
                sync_conflict: self.conflict_copy(path),
                bytes: &bytes,
            }];
            let Decision::Replace { bytes: merged, .. } =
                baseline.preview(&snapshot, &snapshot, generated)
            else {
                return Ok(None);
            };
            (Some(stamp), merged)
        } else {
            if found.is_some()
                || dir.contains(name)?
                || self.archives.iter().any(|a| a.revision.lesson_id == lesson)
            {
                return Ok(None);
            }
            (None, generated.to_vec())
        };
        Ok(Some(Plan {
            target: Target {
                path: path.to_owned().try_into()?,
                parents: dir.parents.clone(),
                before,
                after: ContentHash::of(&data),
            },
            data,
        }))
    }

    fn installed(&self, lesson: LessonId, target: &Target) -> Result<bool> {
        if self.note(lesson).ok().flatten() != Some(target.path.as_str()) {
            return Ok(false);
        }
        let (parent, name) = target
            .path
            .as_str()
            .rsplit_once('/')
            .context("Missing directory")?;
        let dir = self.dirs[parent].reopen()?;
        ensure!(dir.parents == target.parents, "Changed note directory");
        Ok(ContentHash::of(&bytes(&dir, name)?) == target.after)
    }
}

fn reconcile(dir: &Directory, name: &str, data: &[u8]) -> Result<()> {
    if dir.contains(name)? {
        ensure!(
            bytes(dir, name)? == data,
            "Existing evidence differs: {name}"
        );
    } else {
        dir.create(name, data)?;
    }
    Ok(())
}

pub(super) fn publish(
    destination: &Destination,
    book: &Directory,
    input: &Directory,
    prefix: &str,
    lesson: Option<LessonId>,
) -> Result<()> {
    let run_lock = input.reader(".lock")?;
    lock(&run_lock)?;
    let draft = import::reviewed(input, prefix, lesson)?;
    let archive = &draft.archive;
    let rev = &archive.revision;
    let id = archive.source_id();
    let snapshot = format!("{id}_note.md");
    let generated = &draft.evidence[&snapshot];
    ensure!(
        crate::revision::personal_start(generated).is_none(),
        "Reserved personal heading"
    );
    let result = |status: &str, path: &str| {
        println!(
            "{}",
            serde_json::json!({"status":status,"lesson_id":rev.lesson_id,"revision":rev.revision_id,"note":format!("{prefix}/{path}")})
        );
        Ok(())
    };
    book.child("Inbox")?;
    book.child("Knowledge")?;
    let index = Index::scan(book)?;
    if index.committed(archive)? {
        index.verify(archive, prefix, Check::Stored)?;
        let snapshot = archive.snapshot();
        let note = match index.note(rev.lesson_id) {
            Ok(Some(path)) if index.active_revision(path)? == Some(rev.revision_id) => path,
            _ => &snapshot,
        };
        return result("already_committed", note);
    }

    let digest = ContentHash::of(&serde_json::to_vec(archive)?);
    let plan = index
        .plan(archive, generated, lesson.is_some())?
        .filter(|plan| {
            draft.baseline.as_ref().is_none_or(|base| {
                base.lesson == rev.lesson_id
                    && base.path == plan.target.path.as_str()
                    && plan.target.before.as_ref() == Some(&base.stamp)
            })
        });
    let intent = if input.contains(INTENT)? {
        let saved: Intent = serde_json::from_slice(&bytes(input, INTENT)?)?;
        ensure!(
            saved.archive == digest,
            "Retry with the same reviewed run and lesson"
        );
        saved
    } else {
        let intent = Intent {
            archive: digest,
            stage: RunId::new()?,
            target: plan.as_ref().map(|p| p.target.clone()),
        };
        input.write(INTENT, &intent, false)?;
        intent
    };
    let assets = book
        .child("Assets")?
        .child(&id)?
        .child(&String::from(rev.revision_id))?;
    for (name, data) in &draft.assets {
        reconcile(&assets, name, data)?;
    }
    boundary("assets");
    let research = book
        .child("Research")?
        .child(&id)?
        .child(&String::from(rev.run_id))?;
    for (name, data) in &draft.evidence {
        if name != &snapshot {
            reconcile(&research, name, data)?;
        }
    }
    // Even the separate Research proposal must open with intact links.
    Index::scan(book)?.verify(archive, prefix, Check::Staged(generated))?;
    reconcile(&research, &snapshot, generated)?;

    let verify = || -> Result<Index> {
        destination.check()?;
        input.recheck()?;
        assets.recheck()?;
        research.recheck()?;
        let index = Index::scan(book)?;
        ensure!(!index.committed(archive)?, "Concurrent publication");
        index.verify(archive, prefix, Check::Stored)?;
        Ok(index)
    };
    let proposal = || {
        if !input.contains(PROPOSAL)? {
            input.write(PROPOSAL, &rev.revision_id, false)?;
        }
        result("proposal", &archive.snapshot())
    };
    let current = verify()?;
    let Some(target) = intent.target else {
        return proposal();
    };
    if input.contains(PROPOSAL)? {
        return proposal();
    }
    let (parent, name) = target
        .path
        .as_str()
        .rsplit_once('/')
        .context("Missing note directory")?;
    let dir = current
        .dirs
        .get(parent)
        .context("Missing target parent")?
        .reopen()?;
    ensure!(dir.parents == target.parents, "Changed note directory");
    dir.recover_stage(intent.stage, target.before.as_ref(), &target.after)?;
    if !current.installed(rev.lesson_id, &target)? {
        let Some(plan) = plan.filter(|p| p.target == target) else {
            return proposal();
        };
        let _lock = if target.before.is_some() {
            let file = dir.editable(name)?;
            lock(&file)?;
            Some(file)
        } else {
            None
        };
        let mode = target
            .before
            .as_ref()
            .map_or(WriteMode::Create, WriteMode::Compare);
        let installed = dir.install(name, &plan.data, intent.stage, mode, || {
            boundary("rename");
            let now = verify()?;
            dir.recheck()?;
            Ok(now
                .plan(archive, generated, lesson.is_some())?
                .is_some_and(|p| p.target == target))
        })?;
        if !installed {
            return proposal();
        }
    }
    boundary("commit");
    if !verify()?.installed(rev.lesson_id, &target)? {
        return proposal();
    }
    research.write(&format!("{id}_archive.json"), archive, false)?;
    result("committed", target.path.as_str())
}

// Only the disposable fixture build offers process interruption points.
fn boundary(_stage: &str) {
    #[cfg(feature = "delivery-fixture")]
    if std::env::var("XBOOK_DELIVERY_PAUSE").as_deref() == Ok(_stage) {
        eprintln!("paused {_stage}");
        std::io::stdin().read_line(&mut String::new()).unwrap();
    }
}
