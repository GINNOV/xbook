//! Capture owns identities and boundaries. A model selection can affect
//! usefulness, never the number of decisions or who made a statement.
use super::*;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Collected,
    Disabled,
    Empty,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Root,
    AuthorContinuation,
    ObservedExchange,
    QuotedPost,
    Comment,
}

impl Role {
    pub(super) fn primary(self) -> bool {
        matches!(self, Self::Root | Self::AuthorContinuation)
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Root => "Root",
            Self::AuthorContinuation => "Author continuation",
            Self::ObservedExchange => "Observed exchange",
            Self::QuotedPost => "Quoted post",
            Self::Comment => "Comment",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    status: Status,
    stop: String,
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    source: String,
    start: usize,
    id: String,
    role: Role,
    attribution: String,
}

impl Conversation {
    pub fn new(status: Status, stop: &str) -> Self {
        Self {
            status,
            stop: stop.into(),
            entries: vec![],
        }
    }

    pub fn record(
        &mut self,
        source: &str,
        start: usize,
        id: String,
        role: Role,
        attribution: String,
    ) {
        self.entries.push(Entry {
            source: source.into(),
            start,
            id,
            role,
            attribution,
        });
    }

    // A heading in user text must never start another comment or change its author.
    fn ranges<'a>(&'a self, doc: &Document) -> impl Iterator<Item = (&'a Entry, Range<usize>)> {
        let mut entries = self
            .entries
            .iter()
            .filter(|e| e.source == doc.source)
            .peekable();
        std::iter::from_fn(move || {
            let item = entries.next()?;
            let end = entries.peek().map_or(doc.text.len(), |e| e.start);
            Some((item, item.start..end))
        })
    }

    pub(super) fn sections(&self, doc: &Document) -> Vec<Range<usize>> {
        let mut ranges: Vec<_> = self.ranges(doc).map(|(_, r)| r).collect();
        if let Some(first) = ranges.first().filter(|r| r.start > 0) {
            ranges.insert(0, 0..first.start);
        }
        ranges
    }

    pub(super) fn timelines(&self, docs: &[Document]) -> HashMap<String, Vec<u64>> {
        let mut result = HashMap::new();
        let Some(last) = docs
            .iter()
            .find(|d| d.source == "transcript")
            .and_then(|d| d.text.lines().rev().find_map(partition::clock))
        else {
            return result;
        };
        for doc in docs.iter().filter(|d| d.source == "comments") {
            for (item, range) in self.ranges(doc) {
                if item.role != Role::Comment {
                    continue;
                }
                let cues = partition::timeline(&doc.text[range], last);
                if !cues.is_empty() {
                    result.entry(item.id.clone()).or_insert(cues);
                }
            }
        }
        result
    }

    pub(super) fn assess(
        &self,
        outline: &mut Outline,
        mut timelines: HashMap<String, Vec<u64>>,
    ) -> Result<Report> {
        let mut groups = Vec::<(&Entry, Vec<usize>, Vec<Role>)>::new();
        for item in &self.entries {
            let (index, section) = outline
                .sections
                .iter_mut()
                .enumerate()
                .find(|(_, s)| {
                    s.source == item.source
                        && outline.segments[s.segments.start]
                            .range()
                            .is_ok_and(|r| r.start == item.start)
                })
                .context("Collected comment has no evidence section")?;
            section.attribution = Some(item.attribution.clone());
            if let Some((_, sections, roles)) = groups.iter_mut().find(|(e, _, _)| e.id == item.id)
            {
                sections.push(index);
                roles.push(item.role);
            } else {
                groups.push((item, vec![index], vec![item.role]));
            }
        }
        let mut questions = vec![];
        let mut dispositions = vec![];
        for (item, sections, roles) in groups {
            let timeline = timelines.remove(&item.id).unwrap_or_default();
            let mut selected = false;
            let mut incomplete = false;
            let before = questions.len();
            for &i in &sections {
                let s = &outline.sections[i];
                incomplete |= outline.segments[s.segments.clone()]
                    .iter()
                    .any(|part| !part.analysed);
                selected |= !s.findings.is_empty();
                for finding in &s.findings {
                    if finding.category == Category::Correction {
                        questions.push(Question {
                            id: item.id.clone(),
                            text: format!("Can this correction be verified? {}", finding.text),
                        });
                    }
                }
            }
            let (usefulness, reason) = if questions.len() > before {
                (Use::Verification, "Correction needs verification")
            } else if !timeline.is_empty() {
                (
                    Use::Ordering,
                    "Ordered times within caption coverage guide chapters only",
                )
            } else if roles.iter().any(|r| r.primary()) {
                (Use::Primary, "Original author material")
            } else if selected {
                (Use::Context, "Relevant attributed selection, unverified")
            } else if incomplete {
                (Use::Unknown, "No usable assessment")
            } else {
                (Use::None, "No relevant selection or usable timeline")
            };
            let mut reason = reason.to_string();
            if incomplete {
                reason.push_str(" (incomplete analysis, see gaps)");
            }
            dispositions.push(Decision {
                id: item.id.clone(),
                attribution: item.attribution.clone(),
                roles,
                sections,
                timeline,
                included: !matches!(usefulness, Use::None | Use::Unknown),
                usefulness,
                reason,
            });
        }
        Ok(Report {
            status: self.status,
            stop: self.stop.clone(),
            dispositions,
            questions,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Use {
    Primary,
    Ordering,
    Verification,
    Context,
    None,
    Unknown,
}

#[derive(Debug, Serialize, Deserialize)]
struct Decision {
    id: String,
    attribution: String,
    roles: Vec<Role>,
    sections: Vec<usize>,
    usefulness: Use,
    included: bool,
    reason: String,
    timeline: Vec<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Question {
    id: String,
    text: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    status: Status,
    stop: String,
    dispositions: Vec<Decision>,
    questions: Vec<Question>,
}

impl Report {
    pub fn disposition_count(&self) -> usize {
        self.dispositions.len()
    }

    pub(super) fn selection(&self, section: usize) -> Option<(Role, &str)> {
        self.dispositions
            .iter()
            .filter(|d| d.included && !matches!(d.usefulness, Use::Ordering))
            .find_map(|d| {
                d.sections
                    .iter()
                    .position(|&i| i == section)
                    .and_then(|pos| d.roles.get(pos).map(|&role| (role, d.id.as_str())))
            })
    }

    pub(super) fn guidance(&self) -> String {
        let mut out = format!(
            "Comments {:?}. Corrections are questions to verify. Never infer parentage or treat replies or quotes as verified.\n",
            self.status
        );
        for d in &self.dispositions {
            if !d.timeline.is_empty() {
                let line = format!(
                    "Chapter order only (seconds, do not quote): {:?}\n",
                    d.timeline
                );
                if out.len() + line.len() <= 1024 {
                    out.push_str(&line);
                }
            }
        }
        out
    }

    pub(super) fn markdown(&self) -> Result<String> {
        let mut md = format!(
            "# Comment analysis\n\nComments: {:?} · {}\n\nOrder does not establish parentage. Replies and quoted posts are unverified.\n",
            self.status, self.stop
        );
        for d in &self.dispositions {
            let roles = d
                .roles
                .iter()
                .map(|r| r.label())
                .collect::<Vec<_>>()
                .join(", ");
            let action = if d.included { "Include" } else { "Exclude" };
            writeln!(
                md,
                "- {} · {} · {roles} · {action} ({:?}) — {}",
                d.id, d.attribution, d.usefulness, d.reason
            )?;
            if !d.timeline.is_empty() {
                writeln!(md, "  - Chapter cues (seconds): {:?}", d.timeline)?;
            }
        }
        if !self.questions.is_empty() {
            writeln!(md, "\n## Questions")?;
            for q in &self.questions {
                writeln!(md, "- {} · {}", q.id, q.text.replace('\n', " "))?;
            }
        }
        Ok(md)
    }
}
