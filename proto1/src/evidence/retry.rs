use super::*;

impl Outline {
    pub fn retry(&mut self, state: &mut RunState) -> Result<()> {
        // Keep ownership, offsets and IDs of every existing segment. A
        // missing assessment does not require opening the source again.
        let mut comments = false;
        for id in 0..self.segments.len() {
            if self.segments[id].analysed {
                continue;
            }
            let section = self.sections.partition_point(|s| s.segments.end <= id);
            let source = &self.sections[section].source;
            ensure!(SOURCES.iter().any(|(s, _)| s == source), "Unknown source");
            comments |= matches!(source.as_str(), "thread" | "comments");
            let file = fs::read_to_string(state.artifact_path(source))?;
            let segment = &self.segments[id];
            let owned = file.get(segment.range()?).context("Invalid segment")?;
            ensure!(
                ContentHash::of(owned.as_bytes()) == segment.evidence.fields().hash,
                "Changed segment"
            );
            let mut page = None;
            let mut instruction = String::new();
            if source == "linked_resources" {
                // Older checkpoints without a recorded page boundary cannot
                // safely attribute an unanalysed excerpt to a particular URL.
                let range = segment.range()?;
                let Some((i, visit)) = self.research.iter().enumerate().find(|(_, v)| {
                    v.content
                        .as_ref()
                        .is_some_and(|r| r.start < range.end && range.start < r.end)
                }) else {
                    continue;
                };
                instruction = visit.instruction()?;
                let range = visit.content.clone().context("Missing page range")?;
                page = Some((i, file.get(range).context("Missing page content")?));
            }
            let line = serde_json::to_string(&Input {
                id,
                source,
                context: "",
                owned,
            })?;
            let mut batch = Batch {
                prompt: format!("{TASK}{line}\n"),
                owned: vec![owned],
            };
            self.gaps
                .retain(|g| !matches!(g, Gap::Analysis{segment,..} if *segment == id));
            self.analyse_from(id, &mut batch, &mut |prompt, segments| {
                ai::analyse(state, &format!("{instruction}{prompt}"), segments)
            })?;
            if let Some((i, content)) = page {
                let visit = &self.research[i];
                let (_, added) =
                    self.page_findings(visit, content, &self.sections[section..=section]);
                let visit = &mut self.research[i];
                visit.evidence.extend(added);
                if visit.stop == "no gain"
                    && visit.evidence.iter().any(|c| {
                        matches!(
                            c.decision,
                            research::Decision::VerifiedChange | research::Decision::Supplement
                        )
                    })
                {
                    self.gaps.retain(|g| !matches!(g, Gap::Unavailable(s) if *s == format!("Link #{}: no gain",visit.id)));
                    visit.stop = "adequate evidence".into();
                }
            }
        }
        if comments && let Some(conversation) = &state.conversation {
            let mut docs = vec![];
            for (source, kind) in SOURCES {
                if matches!(source, "comments" | "transcript")
                    && state.artifact_path(source).try_exists()?
                {
                    docs.push(Document {
                        source,
                        kind,
                        name: String::new(),
                        text: fs::read_to_string(state.artifact_path(source))?,
                    });
                }
            }
            let report = conversation.assess(self, conversation.timelines(&docs))?;
            fs::write(state.artifact_path("comment_analysis"), report.markdown()?)?;
            self.comments = Some(report);
        }
        self.retry_captions(state)?;
        crate::fetch::links::retry_missing(state, self)?;
        crate::sampling::retry_missing(state)?;
        self.save(state)
    }

    fn retry_captions(&mut self, state: &mut RunState) -> Result<()> {
        let missing = self.gaps.iter().any(|g| matches!(g, Gap::MissingCaptions));
        let wanted = self
            .gaps
            .iter()
            .filter_map(|g| match g {
                Gap::MissingInterval(time) => Some(format!("[{time}] ")),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !missing && wanted.is_empty() {
            return Ok(());
        }
        let rows = crate::fetch::youtube::retry_captions(state)?
            .into_iter()
            .filter(|row| missing || wanted.iter().any(|prefix| row.starts_with(prefix)))
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return Ok(());
        }
        let recovered = |g: &Gap| match g {
            Gap::MissingCaptions => true,
            Gap::MissingInterval(time) => rows.iter().any(|r| r.starts_with(&format!("[{time}] "))),
            _ => false,
        };
        self.gaps.retain(|g| !recovered(g));
        state.capture_gaps.retain(|g| !recovered(g));
        let path = state.artifact_path("transcript");
        let mut prior = if missing {
            "# Transcript\n".into()
        } else {
            fs::read_to_string(&path)?
        };
        let text = format!("\n{}\n", rows.join("\n\n"));
        let offset = prior.len();
        prior.push_str(&text);
        fs::write(path, prior)?;
        append(
            self,
            &[Document {
                source: "transcript",
                name: format!("{}_transcript.md", state.link_id),
                kind: EvidenceKind::Transcript,
                text,
            }],
            Origin {
                run_id: state.jobs.progress().run,
                source_id: source_id(state)?,
                offset,
                parent: None,
            },
            state.budget.analysis_bytes,
            None,
            false,
            |prompt, segments| ai::analyse(state, prompt, segments),
        )
    }
}
