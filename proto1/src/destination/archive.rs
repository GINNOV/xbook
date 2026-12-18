//! Portable draft imports and reviewed publication share the managed layout.
mod delivery;
mod import;
mod lookup;
pub mod repeat;

use super::{Destination, Directory};
use crate::model::v1::{
    ContentHash, LessonId, LessonRevision, PublicationState, RelativePath, RevisionId, RunId,
    SourceId, SourceRecord, V1,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Archive {
    source: SourceRecord,
    revision: LessonRevision,
}

impl Archive {
    fn source_id(&self) -> String {
        match &self.source.source_id {
            SourceId::YouTube(id) => format!("yt_{id}"),
            SourceId::X(id) => format!("x_{id}"),
            SourceId::Image(hash) => format!("img_{}", hash.as_str()),
        }
    }

    fn research(&self) -> String {
        format!(
            "Research/{}/{}",
            self.source_id(),
            String::from(self.revision.run_id)
        )
    }

    fn assets(&self) -> String {
        format!(
            "Assets/{}/{}",
            self.source_id(),
            String::from(self.revision.revision_id)
        )
    }

    fn asset_prefix(&self) -> String {
        format!(
            "{}_{}_",
            self.source_id(),
            String::from(self.revision.revision_id)
        )
    }

    fn snapshot(&self) -> String {
        format!("{}/{}_note.md", self.research(), self.source_id())
    }
}

fn bytes(dir: &Directory, name: &str) -> Result<Vec<u8>> {
    dir.recheck()?;
    let mut data = Vec::new();
    dir.reader(name)?.read_to_end(&mut data)?;
    Ok(data)
}

fn body(note: &str) -> Result<(Option<&str>, &str)> {
    let Some(rest) = note.strip_prefix("---\n") else {
        return Ok((None, note));
    };
    let (header, content) = rest.split_once("\n---\n").context("Unclosed properties")?;
    Ok((Some(header), content))
}

fn safe_link(path: &str) -> Result<()> {
    ensure!(
        !path.contains(['#', '|', '[', ']', '^', '\\', ':']) && !path.contains(char::is_control),
        "Unsafe Obsidian path"
    );
    Ok(())
}

pub fn command(destination: &Destination, command: &str, args: &[String]) -> Result<()> {
    let config = &destination.configuration.parents;
    let book = Directory::verified(&destination.root, &config[..config.len() - 1])?;
    let prefix = destination
        .prefix
        .to_str()
        .context("Expected UTF-8 prefix")?;
    safe_link(prefix)?;
    RelativePath::try_from(prefix.to_owned())?;
    let run = |folder: &str| {
        ensure!(
            !folder.is_empty()
                && folder
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "Expected a local run folder name"
        );
        destination.workspace.existing(folder)
    };
    if matches!(command, "archive" | "publish") {
        book.lock()?;
    }
    if command == "publish" {
        let [folder, tail @ ..] = args else {
            bail!("Expected publish RUN [LESSON_ID]")
        };
        ensure!(tail.len() <= 1, "Expected publish RUN [LESSON_ID]");
        let lesson = tail.first().cloned().map(LessonId::try_from).transpose()?;
        destination.check()?;
        return delivery::publish(destination, &book, &run(folder)?, prefix, lesson);
    }
    let index = lookup::Index::scan(&book)?;
    match (command, args) {
        ("archive", [folder, props, options @ ..]) => {
            ensure!(
                options.is_empty() || matches!(options,[flag] if flag=="--history"),
                "Expected --history"
            );
            let input = run(folder)?;
            let spec = serde_json::from_reader(super::input(Path::new(props))?)?;
            let draft = import::prepare(&input, spec, prefix, None)?;
            let revision = &draft.archive.revision;
            let history = !options.is_empty();
            index.preflight(&draft, history)?;
            destination.check()?;
            draft.store(&book, history)?;
            lookup::Index::scan(&book)?.resolve(
                prefix,
                revision.lesson_id,
                history.then_some(revision.revision_id),
            )
        }
        ("resolve", [lesson, tail @ ..]) if tail.len() <= 1 => index.resolve(
            prefix,
            lesson.clone().try_into()?,
            tail.first()
                .cloned()
                .map(RevisionId::try_from)
                .transpose()?,
        ),
        _ => bail!(
            "Expected archive RUN PROPERTIES.json [--history] or resolve LESSON_ID [REVISION_ID]"
        ),
    }
}
