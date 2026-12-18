use super::*;
use std::fmt::Write;

impl Outline {
    // Use whole small sources. For long sources resolve selections against
    // the original rather than citing model prose. Reserve space per file
    // so one long transcript cannot displace the final page.
    fn extract(&self, source: &str, text: &str, limit: usize) -> Result<String> {
        let conversation = self.comments.is_some() && matches!(source, "comments" | "thread");
        if !conversation && text.len() <= limit {
            return Ok(text.into());
        }
        let mut lines = vec![];
        for (i, section) in self
            .sections
            .iter()
            .enumerate()
            .filter(|(_, s)| s.source == source)
        {
            let label = if conversation {
                let Some((role, id)) = self.comments.as_ref().and_then(|r| r.selection(i)) else {
                    continue;
                };
                if role.primary() && text.len() <= limit {
                    let range = section.segments.clone();
                    let start = self.segments[range.start].range()?.start;
                    let end = self.segments[range.end - 1].range()?.end;
                    lines.push(
                        text.get(start..end)
                            .context("Invalid post range")?
                            .to_owned(),
                    );
                    continue;
                }
                format!(
                    "{}{} {id} ",
                    if role.primary() { "" } else { "Unverified " },
                    role.label()
                )
            } else {
                String::new()
            };
            for finding in &section.findings {
                let original = &finding.originals[0];
                let owner = self.segments[section.segments.clone()]
                    .iter()
                    .find(|s| s.evidence.fields().evidence_id == original.evidence_id)
                    .context("Missing evidence owner")?;
                let quote = owner.lookup(text, original, OUTPUT)?;
                let start = original.bytes.start;
                let prefix = text[..start].rsplit('\n').next().unwrap();
                let time = if source == "transcript" {
                    partition::stamp(prefix)
                        .map(|t| format!("{t} "))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let attribution = section.attribution.as_deref().unwrap_or_default();
                lines.push(format!(
                    "{label}{}..{} {:?}\n{attribution}\n{time}{quote}\n",
                    start, original.bytes.end, finding.category
                ));
            }
        }
        let mut out =
            String::from("Selected original ranges only. See outline for full coverage.\n");
        if lines.is_empty() {
            return Ok(out);
        }
        let total: usize = lines.iter().map(String::len).sum();
        if total + out.len() <= limit {
            out.extend(lines);
            return Ok(out);
        }
        // Prefer late and early material over an arbitrary prefix.
        let mut remaining = limit.saturating_sub(out.len() + 80);
        let mut selected = vec![];
        let mut iter = lines.into_iter().enumerate();
        while iter.len() > 0 {
            for (i, line) in [iter.next_back(), iter.next()].into_iter().flatten() {
                if line.len() <= remaining {
                    remaining -= line.len();
                    selected.push((i, line));
                }
            }
        }
        selected.sort_by_key(|(i, _)| *i);
        out.push_str("Gap: context limit omitted some outline selections.\n");
        out.extend(selected.into_iter().map(|(_, line)| line));
        Ok(out)
    }

    pub fn planning(&self, state: &RunState) -> Result<String> {
        let mut out = String::new();
        for (source, limit) in [
            ("metadata", 2048),
            ("description", 4096),
            ("transcript", 14336),
        ] {
            let path = state.artifact_path(source);
            if path.try_exists()? {
                writeln!(
                    out,
                    "## {source}\n{}",
                    self.extract(source, &fs::read_to_string(path)?, limit)?
                )?;
            }
        }
        Ok(out)
    }

    pub fn bundle(&self, state: &RunState) -> Result<(String, Vec<String>, String)> {
        let mut citations = String::new();
        let mut bundle = String::new();
        let mut files = vec![];
        let mut sources = vec![];
        for source in SOURCES.iter().map(|(s, _)| *s).chain(["visuals"]) {
            let path = state.artifact_path(source);
            if path.try_exists()? {
                sources.push((source, fs::read_to_string(path)?));
            }
        }
        let limit = 30_000 / sources.len().max(1);
        for (source, text) in sources {
            let name = format!("{}_{}.md", state.link_id, source);
            let body = if source == "linked_resources" {
                citations = self.additions(&text, limit)?;
                if citations.is_empty() {
                    String::new()
                } else {
                    format!(
                        "Cite additions by Link number. Preserve historical commands separately from dated changes. Report conflicts, never infer from recency. Leads are unverified. These citations will be appended automatically.\n{citations}"
                    )
                }
            } else if source == "visuals" && text.len() > limit {
                format!(
                    "{}\nGap: visual manifest exceeds context.",
                    &text[..partition::cut(&text, limit)]
                )
            } else {
                self.extract(source, &text, limit)?
            };
            writeln!(bundle, "\n=== FILE: {name} ===\n\n{body}")?;
            files.push(name);
        }
        if let Some(report) = &self.comments {
            writeln!(bundle, "{}", report.guidance())?;
        }
        let mut gaps = String::new();
        for gap in &self.gaps {
            let line = serde_json::to_string(gap)?;
            if gaps.len() + line.len() > 2048 {
                gaps.push_str("Further gaps listed in outline.\n");
                break;
            }
            writeln!(gaps, "{line}")?;
        }
        if !gaps.is_empty() {
            writeln!(bundle, "\nCapture and analysis gaps\n{gaps}")?;
        }
        Ok((bundle, files, citations))
    }
}
