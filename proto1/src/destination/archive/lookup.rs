use super::super::directory::DirectoryPin;
use super::*;

pub(super) struct Index {
    dirs: BTreeMap<String, DirectoryPin>,
    basenames: BTreeMap<String, usize>,
    files: BTreeSet<String>,
    notes: Vec<(String, LessonId)>,
    archives: Vec<Archive>,
}

impl Index {
    pub fn scan(book: &Directory) -> Result<Self> {
        let mut index = Self {
            dirs: BTreeMap::new(),
            basenames: BTreeMap::new(),
            files: BTreeSet::new(),
            notes: vec![],
            archives: vec![],
        };
        for area in ["Inbox", "Knowledge", "Assets", "Research"] {
            if book.contains(area)? {
                index.visit(area.to_owned(), book.existing(area)?)?;
            }
        }
        Ok(index)
    }

    fn visit(&mut self, path: String, dir: Directory) -> Result<()> {
        for (name, is_dir) in dir.entries()? {
            let child = format!("{path}/{name}");
            if is_dir {
                self.visit(child, dir.existing(&name)?)?;
                continue;
            }
            if (path.starts_with("Inbox") || path.starts_with("Knowledge"))
                && name.to_ascii_lowercase().ends_with(".md")
            {
                let text = String::from_utf8(bytes(&dir, &name)?)?.replace("\r\n", "\n");
                if let Some(header) = body(&text)?.0 {
                    #[derive(Deserialize)]
                    struct Identity {
                        lesson_id: Option<LessonId>,
                    }
                    if let Some(id) = serde_yaml_ng::from_str::<Identity>(header)?.lesson_id {
                        self.notes.push((child.clone(), id));
                    }
                }
            }
            if path.starts_with("Research") && name.ends_with("_archive.json") {
                let archive: Archive = serde_json::from_slice(&bytes(&dir, &name)?)?;
                ensure!(
                    path == archive.research()
                        && name == format!("{}_archive.json", archive.source_id()),
                    "Archive path mismatch"
                );
                self.archives.push(archive);
            }
            *self.basenames.entry(name.to_ascii_lowercase()).or_default() += 1;
            self.files.insert(child);
        }
        self.dirs.insert(path, dir.pin());
        Ok(())
    }

    fn note(&self, lesson: LessonId) -> Result<Option<&str>> {
        let mut matches = self.notes.iter().filter(|(_, id)| *id == lesson);
        let first = matches.next();
        ensure!(matches.next().is_none(), "Ambiguous lesson ID");
        Ok(first.map(|(path, _)| path.as_str()))
    }

    fn copies(&self, name: &str) -> usize {
        self.basenames
            .get(&name.to_ascii_lowercase())
            .copied()
            .unwrap_or_default()
    }

    pub fn preflight(&self, draft: &import::Draft, history: bool) -> Result<()> {
        let a = &draft.archive;
        let rev = &a.revision;
        let active = self.note(rev.lesson_id)?;
        if history {
            ensure!(
                active.is_some()
                    && self
                        .archives
                        .iter()
                        .any(|old| old.revision.lesson_id == rev.lesson_id
                            && old.source.source_id == a.source.source_id),
                "History requires an existing lesson and matching source"
            );
        } else {
            let path = format!("Inbox/{}.md", String::from(rev.lesson_id));
            ensure!(
                active.is_none()
                    && !self
                        .files
                        .iter()
                        .chain(self.dirs.keys())
                        .any(|p| p.eq_ignore_ascii_case(&path))
                    && !self
                        .archives
                        .iter()
                        .any(|old| old.revision.lesson_id == rev.lesson_id),
                "Existing lesson"
            );
        }
        ensure!(
            ![a.research(), a.assets()]
                .iter()
                .any(|path| self.dirs.contains_key(path) || self.files.contains(path))
                && !self
                    .archives
                    .iter()
                    .any(|old| old.revision.revision_id == rev.revision_id
                        || old.revision.run_id == rev.run_id),
            "Existing revision or run"
        );
        let mut seen = BTreeSet::new();
        for name in draft.assets.keys() {
            ensure!(
                self.copies(name) == 0 && seen.insert(name.to_ascii_lowercase()),
                "Ambiguous asset basename"
            );
        }
        Ok(())
    }

    fn read(&self, path: &str) -> Result<Vec<u8>> {
        ensure!(self.files.contains(path), "Missing managed file: {path}");
        let (parent, name) = path.rsplit_once('/').context("Invalid path")?;
        bytes(&self.dirs[parent].reopen()?, name)
    }

    pub fn resolve(
        &self,
        prefix: &str,
        lesson: LessonId,
        requested: Option<RevisionId>,
    ) -> Result<()> {
        let path = self.note(lesson)?.context("Missing lesson ID")?;
        let text = String::from_utf8(self.read(path)?)?.replace("\r\n", "\n");
        let (props, content) = body(&text)?;
        #[derive(Deserialize)]
        struct Properties {
            lesson_id: LessonId,
            revision: RevisionId,
            run_id: RunId,
            source_id: String,
            reading_status: import::ReadingStatus,
        }
        let props: Properties = serde_yaml_ng::from_str(props.context("Missing properties")?)?;
        let mut found = self.archives.iter().filter(|a| {
            a.revision.lesson_id == lesson
                && a.revision.revision_id == requested.unwrap_or(props.revision)
        });
        let archive = found.next().context("Missing revision")?;
        ensure!(found.next().is_none(), "Ambiguous revision");
        ensure!(
            props.lesson_id == lesson && props.source_id == archive.source_id(),
            "Identity mismatch"
        );
        let rev = &archive.revision;
        let links = self.verify(
            archive,
            prefix,
            requested.is_none().then_some((props.run_id, content)),
        )?;
        let note = if requested.is_some() {
            archive.snapshot()
        } else {
            path.to_owned()
        };
        println!(
            "{}",
            serde_json::json!({
                "lesson_id":lesson,"revision":rev.revision_id,"run_id":rev.run_id,
                "note":format!("{prefix}/{note}"),
                "verified":links
            })
        );
        Ok(())
    }

    fn verify(
        &self,
        archive: &Archive,
        prefix: &str,
        active: Option<(RunId, &str)>,
    ) -> Result<BTreeSet<String>> {
        let rev = &archive.revision;
        let research = archive.research();
        let assets = archive.assets();
        let snapshot = archive.snapshot();
        let mut links = BTreeSet::new();
        for (file, hash) in &rev.asset_hashes {
            let path = file.as_str();
            let (parent, name) = path.rsplit_once('/').context("Invalid asset path")?;
            ensure!(
                parent == assets && name.starts_with(&archive.asset_prefix()),
                "Asset path mismatch"
            );
            ensure!(
                self.copies(name) == 1,
                "Missing or ambiguous asset basename"
            );
            ensure!(
                ContentHash::of(&self.read(path)?) == *hash,
                "Hash mismatch: {path}"
            );
            links.insert(format!("{prefix}/{path}"));
        }
        let mut targets = BTreeSet::new();
        for (file, hash) in &rev.generated_hashes {
            let path = file.as_str();
            let (parent, name) = path.rsplit_once('/').context("Invalid evidence path")?;
            ensure!(
                parent == research
                    && name.starts_with(&format!("{}_", archive.source_id()))
                    && name.ends_with(".md"),
                "Evidence path mismatch"
            );
            let data = self.read(path)?;
            ensure!(ContentHash::of(&data) == *hash, "Hash mismatch: {path}");
            let text = std::str::from_utf8(&data)?;
            if path == snapshot
                && let Some((run, content)) = active
            {
                ensure!(
                    run == rev.run_id && content.starts_with(body(text)?.1),
                    "Draft changed or incorrect run"
                );
            }
            for link in text.split("[[").skip(1) {
                let (content, _) = link.split_once("]]").context("Malformed link")?;
                if !content.starts_with('#') {
                    targets.insert(content.split(['|', '#']).next().unwrap().to_owned());
                }
            }
            links.insert(format!("{prefix}/{path}"));
        }
        ensure!(
            links.contains(&format!("{prefix}/{snapshot}")),
            "Missing draft hash"
        );
        ensure!(targets.is_subset(&links), "Unverified link");
        Ok(links)
    }
}
