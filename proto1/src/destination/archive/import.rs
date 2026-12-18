use super::*;
use crate::model::StageId;
use regex::Regex;
use std::fmt::Write;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ReadingStatus {
    Unread,
    Reading,
    Read,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    link_id: String,
    source: Option<String>,
    captured_at: chrono::DateTime<chrono::Utc>,
    lesson_id: LessonId,
    revision: RevisionId,
    run_id: RunId,
    title: String,
    author: String,
    language: String,
    difficulty: String,
    topics: Vec<String>,
    tools: Vec<String>,
    tags: Vec<String>,
    reading_status: ReadingStatus,
    assets: BTreeMap<String, ContentHash>,
}

pub(super) struct Draft {
    pub archive: Archive,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub baseline: Option<repeat::Baseline>,
    pub evidence: BTreeMap<String, Vec<u8>>,
}

impl Draft {
    pub fn store(&self, book: &Directory, history: bool) -> Result<()> {
        let rev = &self.archive.revision;
        let id = self.archive.source_id();
        let inbox = book.child("Inbox")?;
        book.child("Knowledge")?;
        let assets = book
            .child("Assets")?
            .child(&id)?
            .create_child(&String::from(rev.revision_id))?;
        let research = book
            .child("Research")?
            .child(&id)?
            .create_child(&String::from(rev.run_id))?;
        for (name, data) in &self.assets {
            assets.create(name, data)?;
        }
        for (name, data) in &self.evidence {
            research.create(name, data)?;
        }
        research.write(&format!("{id}_archive.json"), &self.archive, false)?;
        if !history {
            inbox.create(
                &format!("{}.md", String::from(rev.lesson_id)),
                &self.evidence[&format!("{id}_note.md")],
            )?;
        }
        Ok(())
    }
}

const KINDS: &[&str] = &[
    "metadata",
    "description",
    "transcript",
    "thread",
    "comments",
    "comment_analysis",
    "ocr",
    "plan",
    "decisions",
    "linked_resources",
    "candidates",
    "visuals",
    "coverage",
    "quality_review",
    "review",
    "note",
];

// Never ingest free-form trace fields (including the input, stage details,
// model responses, instructions, or even the titles of debug entries).
fn stage_history(trace: &str) -> String {
    let mut out = String::from("# Stage history\n");
    for stage in StageId::ALL {
        let label = format!("| {} | {} | ", stage.number(), stage.label());
        if let Some(status) = trace
            .lines()
            .find_map(|line| line.strip_prefix(&label)?.chars().next())
            && matches!(status, '○' | '◐' | '✓' | '–' | '✗')
        {
            writeln!(out, "{label}{status} |").unwrap();
        }
    }
    out
}

fn read_assets(input: &Directory, spec: &Spec) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut originals = BTreeMap::new();
    if !spec.assets.is_empty() {
        let dir = input.existing("assets")?;
        for (name, hash) in &spec.assets {
            ensure!(
                name.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                    && !name.starts_with('.'),
                "Unsafe asset name"
            );
            let data = bytes(&dir, name)?;
            ensure!(
                ContentHash::of(&data) == *hash,
                "Original asset hash mismatch"
            );
            let format = image::guess_format(&data)?;
            ensure!(
                image::ImageFormat::from_path(name)? == format
                    && matches!(
                        format,
                        image::ImageFormat::Png
                            | image::ImageFormat::Jpeg
                            | image::ImageFormat::WebP
                            | image::ImageFormat::Gif
                    ),
                "Unsupported or mislabeled image"
            );
            originals.insert(name.clone(), data);
        }
    }
    Ok(originals)
}

fn record(spec: &Spec, originals: &BTreeMap<String, Vec<u8>>) -> Result<Archive> {
    let mut source = if spec.link_id.starts_with("img_") {
        let mut inputs = originals
            .iter()
            .filter(|(name, _)| name.starts_with("input_image."));
        let (_, data) = inputs.next().context("Missing original image")?;
        ensure!(inputs.next().is_none(), "Ambiguous original image");
        SourceRecord::image(
            data,
            spec.source.clone().map(TryInto::try_into).transpose()?,
            spec.captured_at,
        )
    } else {
        let url = spec.source.as_deref().context("Missing bookmark")?;
        ensure!(
            crate::model::classify_input(url).1 == spec.link_id,
            "Source mismatch"
        );
        SourceRecord::bookmark(url, spec.captured_at)?
    };
    source.title = Some(spec.title.clone());
    source.creator = Some(spec.author.clone());
    source.language = Some(spec.language.clone());
    let revision = LessonRevision {
        schema_version: V1,
        lesson_id: spec.lesson_id,
        revision_id: spec.revision,
        run_id: spec.run_id,
        title: spec.title.clone(),
        topics: spec.topics.clone(),
        tools: spec.tools.clone(),
        sections: vec![],
        claims: vec![],
        asset_hashes: BTreeMap::new(),
        generated_hashes: BTreeMap::new(),
        publication: PublicationState::Draft,
    };
    Ok(Archive { source, revision })
}

fn properties(spec: &Spec, archive: &Archive) -> Result<String> {
    let kind = match archive.source.source_id {
        SourceId::X(_) => "x",
        SourceId::YouTube(_) => "youtube",
        SourceId::Image(_) => "image",
    };
    let id = archive.source_id();
    let source = archive
        .source
        .url
        .as_ref()
        .map_or_else(|| serde_json::json!(id), |url| serde_json::json!(url));
    let props = serde_json::json!({
        "title":spec.title,"source":source,"source_id":id,
        "lesson_id":spec.lesson_id,"revision":spec.revision,"run_id":spec.run_id,
        "author":spec.author,"type":kind,"language":spec.language,
        "difficulty":spec.difficulty,"topics":spec.topics,"tools":spec.tools,
        "tags":spec.tags,"reading_status":spec.reading_status
    });
    let mut out = String::from("---\n");
    for (key, value) in props.as_object().unwrap() {
        writeln!(out, "{key}: {value}")?;
    }
    Ok(out + "---\n")
}

fn rewrite(text: &str, links: &BTreeMap<String, String>, wiki: &Regex) -> Result<String> {
    let mut out = String::new();
    let mut offset = 0;
    let mut count = 0;
    for caps in wiki.captures_iter(text) {
        count += 1;
        let whole = caps.get(0).unwrap();
        out.push_str(&text[offset..whole.start()]);
        let content = &caps[1];
        let end = content.find(['#', '|']).unwrap_or(content.len());
        let target = &content[..end];
        if target.is_empty() && content.starts_with('#') {
            out.push_str(whole.as_str());
        } else {
            let path = links
                .get(target)
                .context("Missing or unsafe evidence link")?;
            write!(out, "[[{path}{}]]", &content[end..])?;
        }
        offset = whole.end();
    }
    out.push_str(&text[offset..]);
    ensure!(text.matches("[[").count() == count, "Malformed wikilink");
    Ok(out)
}

pub(super) fn prepare(
    input: &Directory,
    spec: Spec,
    prefix: &str,
    checked: Option<&BTreeMap<String, ContentHash>>,
) -> Result<Draft> {
    let old = &spec.link_id;
    ensure!(
        old.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        "Invalid source label"
    );
    let originals = read_assets(input, &spec)?;
    let mut archive = record(&spec, &originals)?;
    let id = archive.source_id();
    let mut links = BTreeMap::new();
    let mut assets = BTreeMap::new();
    for (name, data) in originals {
        let file = archive.asset_prefix() + &name;
        let path = format!("{}/{file}", archive.assets());
        links.insert(format!("assets/{name}"), format!("{prefix}/{path}"));
        archive
            .revision
            .asset_hashes
            .insert(path.try_into()?, ContentHash::of(&data));
        assets.insert(file, data);
    }

    let mut files = BTreeMap::new();
    for &kind in KINDS {
        let name = format!("{old}_{kind}.md");
        if checked.map_or(input.contains(&name)?, |files| files.contains_key(&name)) {
            let data = bytes(input, &name)?;
            if let Some(files) = checked {
                ensure!(
                    ContentHash::of(&data) == files[&name],
                    "Changed reviewed evidence: {name}"
                );
            }
            files.insert(kind, String::from_utf8(data)?.replace("\r\n", "\n"));
        }
    }
    // Rebuild this list from admitted images. The legacy image_sources
    // sidecar can also contain private user input and raw reader payloads.
    if !assets.is_empty() {
        let mut images = String::from("# Captured images\n\n");
        for name in spec.assets.keys() {
            writeln!(images, "- [[assets/{name}|{name}]]")?;
        }
        files.insert("image_sources", images);
    }
    let trace = format!("{old}_debug.md");
    let debug = if input.contains(&trace)? {
        stage_history(&String::from_utf8_lossy(&bytes(input, &trace)?))
    } else {
        stage_history("")
    };
    files.insert("debug", debug);
    ensure!(files.contains_key("metadata"), "Missing run metadata");
    let original = files.remove("note").context("Missing lesson")?;
    let (_, content) = body(&original)?;
    let header = properties(&spec, &archive)?;
    ensure!(!header.contains("[["), "Unexpected link in properties");
    let mut note = header + content;
    note.push_str("\n\n## Run history\n\n");
    let research = archive.research();
    for kind in files.keys() {
        let path = format!("{prefix}/{research}/{id}_{kind}.md");
        links.insert(format!("{old}_{kind}"), path.clone());
        links.insert(format!("{old}_{kind}.md"), path);
        writeln!(note, "- [[{old}_{kind}|{kind}]]")?;
    }
    files.insert("note", note);

    // Refuse suspect evidence before creating any synced files. Raw logs,
    // settings, checkpoints and unlisted sidecars never enter the file set.
    let private = Regex::new(
        r"(?i)\b(?:authorization|cookies?|set-cookie|(?:api|access|private)[_ -]?key|(?:access|refresh|id|auth|session)?[_ -]?token|password|client_secret|secret|credentials?|signature|x-amz-\w+|control[_ -]?message|provider[_ -]?log)\b[^\w\n]{0,5}[:=]|\bbearer\s+\S+|https?://[^/\s]+@|-----BEGIN .*PRIVATE KEY",
    )?;
    let wiki = Regex::new(r"\[\[([^\[\]\r\n]+)\]\]")?;
    let visual_path = Regex::new(r"`(assets/[a-zA-Z0-9._-]+)`")?;
    let mut evidence = BTreeMap::new();
    for (kind, text) in files {
        let file = format!("{id}_{kind}.md");
        let text = match kind {
            "visuals" | "metadata" | "thread" | "comments" => {
                visual_path.replace_all(&text, "[[$1]]")
            }
            _ => text.into(),
        };
        let text = rewrite(&text, &links, &wiki)?;
        ensure!(!private.is_match(&text), "Sensitive evidence withheld");
        archive.revision.generated_hashes.insert(
            format!("{research}/{file}").try_into()?,
            ContentHash::of(text.as_bytes()),
        );
        evidence.insert(file, text.into_bytes());
    }
    Ok(Draft {
        baseline: None,
        archive,
        assets,
        evidence,
    })
}

// Consume the same private checkpoint as resume, without reopening the
// controller, charging models, or treating a loose Markdown file as approval.
pub(super) fn reviewed(input: &Directory, prefix: &str, lesson: Option<LessonId>) -> Result<Draft> {
    use crate::{
        drafting::LessonDraft,
        model::{RunState, StageStatus, v1::Verdict},
        review::{Decision, Review},
    };
    let mut checkpoint = input.reader(".resume.json")?;
    let modified = checkpoint.metadata()?.modified()?;
    let mut raw = vec![];
    checkpoint.read_to_end(&mut raw)?;
    let (_, run_id, state, files): (V1, RunId, RunState, BTreeMap<String, ContentHash>) =
        crate::supervisor::recovery::decode(&raw)?;
    let id = &state.link_id;
    ensure!(
        (state.kind, id.clone()) == crate::model::classify_input(&state.input)
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            && matches!(
                state.stage_status(StageId::Synthesize),
                StageStatus::Done(_)
            ),
        "Incomplete lesson"
    );
    let read = |suffix: &str| -> Result<Vec<u8>> {
        let name = format!("{id}_{suffix}");
        let data = bytes(input, &name)?;
        ensure!(
            files.get(&name) == Some(&ContentHash::of(&data)),
            "Changed review input: {name}"
        );
        Ok(data)
    };
    let draft: LessonDraft = serde_json::from_slice(&read("draft.json")?)?;
    let report: Review = serde_json::from_slice(&read("claims.json")?)?;
    ensure!(
        report.revision_id == draft.revision_id
            && report.decision != Decision::Withheld
            && report.factual.passed()
            && report.educational.passed()
            && !draft.sections.is_empty()
            && !report.claims.is_empty()
            && report.section_hashes.iter().cloned().eq(draft
                .sections
                .iter()
                .map(|s| (s.section.section_id, ContentHash::of(s.body().as_bytes()))))
            && report
                .claims
                .iter()
                .all(|c| c.revision_id == draft.revision_id && c.verdict == Verdict::Supported)
            && report.claims.iter().cloned().eq(draft
                .sections
                .iter()
                .flat_map(|s| s.claims.iter().cloned())
                .map(|mut c| {
                    c.verdict = Verdict::Supported;
                    c
                }))
            && report.markdown(id).as_bytes() == read("quality_review.md")?,
        "Missing or unsuccessful review"
    );
    let spec = Spec {
        link_id: id.clone(),
        source: state.input.starts_with("http").then_some(state.input),
        captured_at: state.captured_at.unwrap_or_else(|| modified.into()),
        lesson_id: lesson.unwrap_or(String::from(run_id).try_into()?),
        revision: draft.revision_id,
        run_id,
        title: format!("Lesson · {}", draft.sections[0].heading()),
        author: state.author.unwrap_or_default(),
        language: "und".into(),
        difficulty: "unspecified".into(),
        topics: draft
            .sections
            .iter()
            .map(|s| s.heading().to_owned())
            .collect(),
        tools: vec![],
        tags: vec![],
        reading_status: ReadingStatus::Unread,
        assets: files
            .iter()
            .filter_map(|(name, hash)| {
                Some((name.strip_prefix("assets/")?.to_owned(), hash.clone()))
            })
            .collect(),
    };
    let mut result = prepare(input, spec, prefix, Some(&files))?;
    result.baseline = state.replace;
    let rev = &mut result.archive.revision;
    rev.sections = report
        .section_hashes
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    rev.claims = report.claims.into_iter().map(|c| c.claim_id).collect();
    rev.publication = PublicationState::Published;
    Ok(result)
}
