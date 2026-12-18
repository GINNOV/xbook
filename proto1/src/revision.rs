//! Pure regeneration policy. The resolver supplies all possible matches,
//! including unidentified files at the destination and known sync copies.
//! Neither snapshots nor merged notes are model payloads or log records.

use crate::model::v1::{
    ContentHash, LessonId, LessonRevision, PublicationState, RelativePath, RevisionId,
};

pub struct PublishedNote<'a> {
    pub revision: &'a LessonRevision,
    /// Hash key at publication, independent of the current location.
    pub original_path: &'a RelativePath,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Snapshot<'a> {
    pub path: &'a RelativePath,
    pub lesson_id: Option<LessonId>,
    pub revision_id: Option<RevisionId>,
    pub sync_conflict: bool,
    pub bytes: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Conflict {
    Identity,
    SyncCopy,
    MissingBaseline,
    GeneratedEdit,
    ConcurrentChange,
    UnsafeDraft,
}

pub enum Decision<'a> {
    Preserve,
    Replace {
        path: &'a RelativePath,
        bytes: Vec<u8>,
        generated_hash: ContentHash,
    },
    SeparateProposal {
        reason: Conflict,
        generated: &'a [u8],
    },
}

/// A reserved level-two heading starts the opaque reader-owned tail.
/// Inspect line boundaries only. Never decode or rebuild the tail.
pub(crate) fn personal_start(bytes: &[u8]) -> Option<usize> {
    let mut offset = 0;
    for line in bytes.split_inclusive(|&byte| byte == b'\n') {
        let heading = line.strip_suffix(b"\n").unwrap_or(line);
        let heading = heading.strip_suffix(b"\r").unwrap_or(heading);
        if matches!(
            heading,
            b"## Personal notes" | b"## My notes" | b"## My questions"
        ) {
            return Some(offset);
        }
        offset += line.len();
    }
    None
}

struct Verified<'a> {
    path: &'a RelativePath,
    generated: &'a [u8],
    personal: &'a [u8],
}

impl PublishedNote<'_> {
    /// Only verified generated context can leave the note for learning.
    /// On any mismatch omit the entire note and use original evidence.
    pub fn learning_input<'a>(&self, candidates: &[Snapshot<'a>]) -> Result<&'a [u8], Conflict> {
        Ok(self.verify(candidates)?.generated)
    }

    fn verify<'a>(&self, candidates: &[Snapshot<'a>]) -> Result<Verified<'a>, Conflict> {
        if candidates.iter().any(|note| note.sync_conflict) {
            return Err(Conflict::SyncCopy);
        }
        let [note] = candidates else {
            return Err(Conflict::Identity);
        };
        if note.lesson_id != Some(self.revision.lesson_id)
            || note.revision_id != Some(self.revision.revision_id)
        {
            return Err(Conflict::Identity);
        }
        if self.revision.publication != PublicationState::Published {
            return Err(Conflict::MissingBaseline);
        }
        let expected = self
            .revision
            .generated_hashes
            .get(self.original_path)
            .ok_or(Conflict::MissingBaseline)?;
        let end = personal_start(note.bytes).unwrap_or(note.bytes.len());
        let prefix = &note.bytes[..end];
        let verified = |generated: &'a [u8]| Verified {
            path: note.path,
            generated,
            personal: &note.bytes[generated.len()..],
        };
        if ContentHash::of(prefix) == *expected {
            return Ok(verified(prefix));
        }
        // A reader may add a blank line before their heading. It belongs to
        // the tail only when the exact remaining prefix matches the v1 hash.
        if end < note.bytes.len()
            && let Some(before) = prefix
                .strip_suffix(b"\r\n")
                .or_else(|| prefix.strip_suffix(b"\n"))
            && before.ends_with(b"\n")
            && ContentHash::of(before) == *expected
        {
            return Ok(verified(before));
        }
        Err(Conflict::GeneratedEdit)
    }

    /// Compare the opening scan with the final scan immediately before a
    /// possible replacement. The draft must contain only reviewed output.
    pub fn preview<'a>(
        &self,
        opened: &[Snapshot<'_>],
        current: &[Snapshot<'a>],
        generated: &'a [u8],
    ) -> Decision<'a> {
        let proposal = |reason| Decision::SeparateProposal { reason, generated };
        if opened != current {
            return proposal(Conflict::ConcurrentChange);
        }
        let previous = match self.verify(current) {
            Ok(note) => note,
            Err(reason) => return proposal(reason),
        };
        if previous.generated == generated {
            return Decision::Preserve;
        }
        if generated.is_empty()
            || personal_start(generated).is_some()
            || (!previous.personal.is_empty() && !generated.ends_with(b"\n"))
        {
            return proposal(Conflict::UnsafeDraft);
        }
        Decision::Replace {
            path: previous.path,
            bytes: [generated, previous.personal].concat(),
            generated_hash: ContentHash::of(generated),
        }
    }
}

#[cfg(test)]
mod tests;
