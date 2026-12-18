use super::*;
use crate::model::v1::{RunId, V1};

const OLD: &[u8] = b"# Stage a file\n\nUse git add file.\n";
const NEW: &[u8] = b"# Stage a file\n\nUse git add file, then check git status.\n";
const PERSONAL: &[u8] =
    "\r\n## My notes\r\n\t🔒 cafe\u{301}  \r\n\n## My questions\nWhy?  ".as_bytes();

fn published() -> LessonRevision {
    LessonRevision {
        schema_version: V1,
        lesson_id: LessonId::new().unwrap(),
        revision_id: RevisionId::new().unwrap(),
        run_id: RunId::new().unwrap(),
        title: "Stage a file".into(),
        topics: vec![],
        tools: vec![],
        sections: vec![],
        claims: vec![],
        asset_hashes: Default::default(),
        generated_hashes: [(path("Inbox/Stage.md"), ContentHash::of(OLD))].into(),
        publication: PublicationState::Published,
    }
}

fn path(name: &str) -> RelativePath {
    name.to_owned().try_into().unwrap()
}

fn baseline(revision: &LessonRevision) -> PublishedNote<'_> {
    PublishedNote {
        revision,
        original_path: revision.generated_hashes.keys().next().unwrap(),
    }
}

impl<'a> PublishedNote<'a> {
    fn snapshot(&self, bytes: &'a [u8]) -> Snapshot<'a> {
        Snapshot {
            path: self.original_path,
            lesson_id: Some(self.revision.lesson_id),
            revision_id: Some(self.revision.revision_id),
            sync_conflict: false,
            bytes,
        }
    }

    fn assert_proposal(&self, opened: &[Snapshot], current: &[Snapshot], expected: Conflict) {
        let Decision::SeparateProposal { reason, generated } = self.preview(opened, current, NEW)
        else {
            panic!("expected separate proposal for {expected:?}");
        };
        assert_eq!(reason, expected);
        assert_eq!(generated, NEW);
    }
}

#[test]
fn inspect_merge_preview() {
    let revision = published();
    let base = baseline(&revision);
    for (sample, tail) in [("untouched", &b""[..]), ("personal-only", PERSONAL)] {
        let original = [OLD, tail].concat();
        let scan = [base.snapshot(&original)];
        assert_eq!(base.learning_input(&scan).unwrap(), OLD);
        assert!(matches!(
            base.preview(&scan, &scan, OLD),
            Decision::Preserve
        ));
        let Decision::Replace {
            bytes,
            generated_hash,
            ..
        } = base.preview(&scan, &scan, NEW)
        else {
            panic!("expected quiet replacement");
        };
        assert_eq!(bytes, [NEW, tail].concat());
        assert_eq!(generated_hash, ContentHash::of(NEW));
        println!(
            "{sample}: replace without prompt, {} personal bytes preserved, generated-only learning input",
            tail.len()
        );
    }

    let edited = [
        b"# Stage a file\n\nUse git add other.\n".as_slice(),
        PERSONAL,
    ]
    .concat();
    let original = edited.clone();
    let scan = [base.snapshot(&edited)];
    base.assert_proposal(&scan, &scan, Conflict::GeneratedEdit);
    assert!(base.learning_input(&scan).is_err());
    let copy_path = path("Inbox/Stage (conflicted copy).md");
    let copy = Snapshot {
        path: &copy_path,
        sync_conflict: true,
        ..base.snapshot(OLD)
    };
    let both = [scan[0], copy];
    base.assert_proposal(&both, &both, Conflict::SyncCopy);
    assert_eq!(edited, original);
    assert_eq!(copy.bytes, OLD);
    println!(
        "edited line / sync copy: separate proposals, originals unchanged, no personal placeholders"
    );
}

#[test]
fn outgoing_context_never_includes_personal_or_unverified_bytes() {
    let revision = published();
    let base = baseline(&revision);
    for tail in [
        &b"## Personal notes\nprivate\xff\0"[..],
        b"\n## My questions\nprivate\n",
        b"## My notes\r\nprivate",
        PERSONAL,
    ] {
        let raw = [OLD, tail].concat();
        let scan = [base.snapshot(&raw)];
        let outgoing = base.learning_input(&scan).unwrap();
        assert_eq!(outgoing, OLD);
        let Decision::Replace { bytes, .. } = base.preview(&scan, &scan, NEW) else {
            panic!("expected replacement");
        };
        assert_eq!(&bytes[NEW.len()..], tail);
    }
    for edit in [
        &b"# Stage a file\n\nUse git add file. \n"[..],
        b"# Stage a file\r\n\r\nUse git add file.\r\n",
        b"# Stage a file\n\nUse git add file.",
        b"# Stage a file\n## My notes\nprivate\n\nUse git add file.\n",
        b"# Stage a file\n\nUse git add file.\nUnmarked annotation\n",
    ] {
        let scan = [base.snapshot(edit)];
        assert_eq!(base.learning_input(&scan), Err(Conflict::GeneratedEdit));
        base.assert_proposal(&scan, &scan, Conflict::GeneratedEdit);
    }
}

#[test]
fn a_unique_move_follows_both_ids_never_the_title_or_path() {
    let revision = published();
    let base = baseline(&revision);
    let note = base.snapshot(OLD);
    let renamed = path("Knowledge/Renamed.md");
    let moved = Snapshot {
        path: &renamed,
        ..note
    };
    assert!(matches!(base.preview(&[moved], &[moved], NEW),
        Decision::Replace { path, .. } if path == &renamed));
    for scan in [
        vec![],
        vec![note, moved],
        vec![Snapshot {
            lesson_id: None,
            ..note
        }],
        vec![Snapshot {
            lesson_id: Some(LessonId::new().unwrap()),
            ..note
        }],
        vec![Snapshot {
            revision_id: Some(RevisionId::new().unwrap()),
            ..note
        }],
    ] {
        base.assert_proposal(&scan, &scan, Conflict::Identity);
        assert!(base.learning_input(&scan).is_err());
    }
    let copy = [Snapshot {
        sync_conflict: true,
        ..note
    }];
    base.assert_proposal(&copy, &copy, Conflict::SyncCopy);
}

#[test]
fn interleaved_scans_recheck_even_personal_bytes_and_location() {
    let revision = published();
    let base = baseline(&revision);
    let raw = [OLD, PERSONAL].concat();
    let late = [&raw[..], b"!"].concat();
    let note = base.snapshot(&raw);
    let moved = path("Knowledge/Moved.md");
    for current in [
        vec![],
        vec![note, note],
        vec![base.snapshot(&late)],
        vec![base.snapshot(NEW)],
        vec![Snapshot {
            path: &moved,
            ..note
        }],
        vec![Snapshot {
            revision_id: None,
            ..note
        }],
        vec![Snapshot {
            sync_conflict: true,
            ..note
        }],
    ] {
        base.assert_proposal(&[note], &current, Conflict::ConcurrentChange);
        base.assert_proposal(&current, &[note], Conflict::ConcurrentChange);
    }
}

#[test]
fn missing_pins_and_ambiguous_draft_boundaries_never_replace() {
    let mut revision = published();
    let raw = [OLD, PERSONAL].concat();
    let base = baseline(&revision);
    let scan = [base.snapshot(&raw)];
    for draft in [&b""[..], b"no newline", b"## My notes\n"] {
        assert!(matches!(
            base.preview(&scan, &scan, draft),
            Decision::SeparateProposal {
                reason: Conflict::UnsafeDraft,
                ..
            }
        ));
    }
    let other_path = path("Inbox/Other.md");
    let missing = PublishedNote {
        original_path: &other_path,
        ..base
    };
    missing.assert_proposal(&scan, &scan, Conflict::MissingBaseline);
    revision.publication = PublicationState::Withdrawn;
    let base = baseline(&revision);
    let scan = [base.snapshot(OLD)];
    base.assert_proposal(&scan, &scan, Conflict::MissingBaseline);
}
