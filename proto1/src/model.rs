use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkKind {
    YouTube,
    X,
    Image,
}

impl LinkKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            LinkKind::YouTube => "youtube",
            LinkKind::X => "x",
            LinkKind::Image => "image",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AiBackend {
    #[serde(alias = "claude")]
    Claude,
    #[serde(alias = "codex")]
    Codex,
    #[serde(alias = "gemini")]
    Gemini,
}

impl AiBackend {
    pub fn as_str(&self) -> &'static str {
        match self {
            AiBackend::Claude => "claude",
            AiBackend::Codex => "codex",
            AiBackend::Gemini => "gemini",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }

    pub fn next(&self) -> Self {
        match self {
            AiBackend::Claude => AiBackend::Codex,
            AiBackend::Codex => AiBackend::Gemini,
            AiBackend::Gemini => AiBackend::Claude,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetConfig {
    #[serde(default)]
    pub profile: crate::budget::Profile,
    pub max_comments: usize,
    pub max_links: usize,
    pub max_frames: usize,
    #[serde(default = "crate::evidence::default_window")]
    pub analysis_bytes: usize,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        let profile = crate::budget::Profile::default();
        let limits = profile.limits();
        Self {
            profile,
            max_comments: limits.comments as usize,
            max_links: limits.pages as usize,
            max_frames: limits.candidates as usize,
            analysis_bytes: crate::evidence::default_window(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageId {
    Ingest,
    OcrAndVision,
    PlanLinks,
    FetchLinks,
    Visuals,
    Synthesize,
}

impl StageId {
    pub const ALL: [StageId; 6] = [
        StageId::Ingest,
        StageId::OcrAndVision,
        StageId::PlanLinks,
        StageId::FetchLinks,
        StageId::Visuals,
        StageId::Synthesize,
    ];

    pub fn number(&self) -> usize {
        match self {
            StageId::Ingest => 1,
            StageId::OcrAndVision => 2,
            StageId::PlanLinks => 3,
            StageId::FetchLinks => 4,
            StageId::Visuals => 5,
            StageId::Synthesize => 6,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            StageId::Ingest => "Read bookmark",
            StageId::OcrAndVision => "Read images",
            StageId::PlanLinks => "Choose links",
            StageId::FetchLinks => "Read linked pages",
            StageId::Visuals => "Select visuals",
            StageId::Synthesize => "Write and check note",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StageStatus {
    Pending,
    Running,
    Done(String),
    Skipped(String),
    Failed(String),
}

impl StageStatus {
    pub fn symbol(&self) -> &'static str {
        match self {
            StageStatus::Pending => "○",
            StageStatus::Running => "◐",
            StageStatus::Done(_) => "✓",
            StageStatus::Skipped(_) => "–",
            StageStatus::Failed(_) => "✗",
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            StageStatus::Pending => "pending",
            StageStatus::Running => "running...",
            StageStatus::Done(s) | StageStatus::Skipped(s) | StageStatus::Failed(s) => s,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateUrl {
    pub url: String,
    pub source_tag: String,
    pub context: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedLink {
    pub url: String,
    pub reason: String,
    pub what_to_extract: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub historical: Option<String>,
    #[serde(default)]
    pub audience: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkippedLink {
    pub url: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LinkPlan {
    pub pursue: Vec<PlannedLink>,
    pub skip: Vec<SkippedLink>,
    pub reasoning_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnnotationSpec {
    /// Normalized [0.0..1.0] rectangle
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Short callout label (<= 45 chars)
    pub label: String,
    #[serde(default)]
    pub step: String,
    /// Optional color name: "amber" | "cyan" | "red" | "green"
    #[serde(default = "default_color")]
    pub color: String,
}

fn default_color() -> String {
    "amber".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualAsset {
    /// Relative path inside run_dir, e.g. "assets/frame_01.jpg"
    pub rel_path: String,
    /// Optional annotated variant, e.g. "assets/frame_01_annotated.png"
    pub annotated_rel_path: Option<String>,
    /// Origin: "youtube_frame" | "x_media" | "input_image" | "linked_resource"
    pub origin: String,
    /// Timestamp in seconds if extracted from a video
    pub timestamp_sec: Option<f64>,
    /// Strictly grounded visual description
    pub description: String,
    /// Why this visual earns a spot in the note
    pub relevance: String,
    #[serde(default)]
    pub source: Option<crate::visual::Source>,
    /// Annotations applied (if any)
    pub annotations: Vec<AnnotationSpec>,
}

#[derive(Debug, Clone)]
pub struct ArtifactInfo {
    pub suffix: String,
    pub filename: String,
    pub exists: bool,
    pub bytes: u64,
    pub lines: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebugEntry {
    pub timestamp: DateTime<Utc>,
    pub stage: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RunState {
    #[serde(skip)]
    pub jobs: crate::supervisor::Supervisor,
    #[serde(default)]
    pub committed_operation: u64,
    pub input: String,
    pub link_id: String,
    pub kind: LinkKind,
    #[serde(skip)]
    pub run_dir: PathBuf,
    #[serde(skip)]
    pub assets_dir: PathBuf,
    pub backend: AiBackend,
    #[serde(default)]
    pub settings: crate::ai::Settings,
    #[serde(default)]
    pub lesson_goal: String,
    #[serde(default)]
    pub captured_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub reuse: Option<crate::repeat::Reuse>,
    #[serde(default)]
    pub replace: Option<crate::repeat::Baseline>,
    pub budget: BudgetConfig,
    pub extra_urls: Vec<String>,
    pub extra_notes: Vec<String>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub duration_sec: Option<u64>,
    pub stages: Vec<(StageId, StageStatus)>,
    pub candidates: Vec<CandidateUrl>,
    pub link_plan: LinkPlan,
    #[serde(default)]
    pub refresh_links: Vec<PlannedLink>,
    pub visuals: Vec<VisualAsset>,
    pub debug_entries: Vec<DebugEntry>,
    #[serde(default)]
    pub capture_gaps: Vec<crate::evidence::Gap>,
    #[serde(default)]
    pub conversation: Option<crate::evidence::comments::Conversation>,
    pub last_message: String,
}

impl RunState {
    pub fn new(input: &str, runs_root: &Path, backend: AiBackend, budget: BudgetConfig) -> Self {
        let trimmed = input.trim().to_string();
        let (kind, link_id) = classify_input(&trimmed);
        let mut run_dir = runs_root.join(&link_id);
        // Keep previous captures intact, even if a later attempt gets a login wall.
        for n in 2.. {
            if !run_dir.exists() {
                break;
            }
            run_dir = runs_root.join(format!("{link_id}-{n}"));
        }
        let assets_dir = run_dir.join("assets");
        let stages = StageId::ALL
            .iter()
            .map(|&s| (s, StageStatus::Pending))
            .collect();

        Self {
            jobs: Default::default(),
            committed_operation: 0,
            input: trimmed,
            link_id,
            kind,
            run_dir,
            assets_dir,
            backend,
            settings: Default::default(),
            lesson_goal: String::new(),
            captured_at: None,
            reuse: None,
            replace: None,
            budget,
            extra_urls: Vec::new(),
            extra_notes: Vec::new(),
            title: None,
            author: None,
            duration_sec: None,
            stages,
            candidates: Vec::new(),
            link_plan: LinkPlan::default(),
            refresh_links: vec![],
            visuals: Vec::new(),
            debug_entries: Vec::new(),
            capture_gaps: Vec::new(),
            conversation: None,
            last_message: "Press Enter to create the note.".to_string(),
        }
    }

    pub fn previous_runs(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let number = self
            .run_dir
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix(&self.link_id))
            .and_then(|suffix| suffix.strip_prefix('-'))
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(1);
        (1..number).rev().map(|n| {
            self.run_dir.with_file_name(if n == 1 {
                self.link_id.clone()
            } else {
                format!("{}-{n}", self.link_id)
            })
        })
    }

    pub fn artifact_path(&self, suffix: &str) -> PathBuf {
        let extension = if suffix == "outline" { "json" } else { "md" };
        self.run_dir
            .join(format!("{}_{suffix}.{extension}", self.link_id))
    }

    pub fn set_stage(&mut self, stage: StageId, status: StageStatus) {
        if let Some((_, st)) = self.stages.iter_mut().find(|(s, _)| *s == stage) {
            *st = status;
        }
    }

    pub fn stage_status(&self, stage: StageId) -> &StageStatus {
        self.stages
            .iter()
            .find(|(s, _)| *s == stage)
            .map(|(_, st)| st)
            .unwrap_or(&StageStatus::Pending)
    }

    pub fn list_artifacts(&self) -> Vec<ArtifactInfo> {
        let suffixes: &[&str] = match self.kind {
            LinkKind::YouTube => &[
                "metadata",
                "description",
                "transcript",
                "comments",
                "comment_analysis",
                "plan",
                "linked_resources",
                "outline",
                "coverage",
                "visuals",
                "note",
                "debug",
            ],
            LinkKind::X => &[
                "metadata",
                "thread",
                "comments",
                "comment_analysis",
                "ocr",
                "plan",
                "linked_resources",
                "outline",
                "coverage",
                "visuals",
                "note",
                "debug",
            ],
            LinkKind::Image => &[
                "metadata",
                "ocr",
                "plan",
                "linked_resources",
                "outline",
                "coverage",
                "visuals",
                "note",
                "debug",
            ],
        };

        suffixes
            .iter()
            .map(|&suffix| {
                let path = self.artifact_path(suffix);
                let filename = path.file_name().unwrap().to_string_lossy().into_owned();
                if let Ok(meta) = std::fs::metadata(&path) {
                    let lines = std::fs::read_to_string(&path)
                        .map(|c| c.lines().count())
                        .unwrap_or(0);
                    ArtifactInfo {
                        suffix: suffix.to_string(),
                        filename,
                        exists: true,
                        bytes: meta.len(),
                        lines,
                    }
                } else {
                    ArtifactInfo {
                        suffix: suffix.to_string(),
                        filename,
                        exists: false,
                        bytes: 0,
                        lines: 0,
                    }
                }
            })
            .collect()
    }
}

// Legacy run-folder labels are chosen before download. Never use a folder label
// as a portable image ID. SourceRecord::image takes the captured bytes.
pub(crate) fn classify_input(input: &str) -> (LinkKind, String) {
    let trimmed = input.trim();

    // Check YouTube URL patterns
    if let Some(id) = extract_youtube_id(trimmed) {
        return (LinkKind::YouTube, format!("yt_{}", id));
    }

    // Check X / Twitter status URL patterns
    if let Some(id) = extract_x_status_id(trimmed) {
        return (LinkKind::X, format!("x_{}", id));
    }

    (LinkKind::Image, format!("img_{}", short_hash(trimmed)))
}

pub fn extract_youtube_id(input: &str) -> Option<String> {
    if !crate::fetch::ego::public_url(input) {
        return None;
    }
    let url = url::Url::parse(input).ok()?;
    let mut parts = url.path_segments()?;
    let first = parts.next()?;
    let id = match url.host_str()? {
        "youtu.be" | "www.youtu.be" => first.to_string(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => match first {
            "watch" => {
                let mut ids = url.query_pairs().filter(|(k, _)| k == "v");
                let id = ids.next()?.1.into_owned();
                if ids.next().is_some() {
                    return None;
                }
                id
            }
            "shorts" | "live" | "embed" | "v" => parts.next()?.to_string(),
            _ => return None,
        },
        _ => return None,
    };
    valid_youtube_id(&id).then_some(id)
}

fn valid_youtube_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn extract_x_status_id(input: &str) -> Option<String> {
    if !crate::fetch::ego::public_url(input) {
        return None;
    }
    let url = url::Url::parse(input).ok()?;
    match url.host_str()? {
        "x.com" | "www.x.com" | "mobile.x.com" | "twitter.com" | "www.twitter.com"
        | "mobile.twitter.com" | "fxtwitter.com" | "vxtwitter.com" => {}
        _ => return None,
    }
    let re = Regex::new(r"^/(?:[A-Za-z0-9_]+|i/web)/status(?:es)?/([0-9]+)(?:/|$)").ok()?;
    Some(re.captures(url.path())?[1].to_string())
}

pub fn is_image_input(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    let path_part = lower.split('?').next().unwrap_or(&lower);
    let image_exts = [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".tiff", ".heic",
    ];
    if image_exts.iter().any(|ext| path_part.ends_with(ext)) {
        return true;
    }
    if lower.contains("pbs.twimg.com/media/") || lower.contains("i.imgur.com/") {
        return true;
    }
    Path::new(input).is_file()
}

fn short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .take(4)
        .map(|b| format!("{:02x}", b))
        .collect()
}

pub fn format_timestamp(seconds: u64) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{:02}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

/// Portable records contain only publication-safe metadata. Runtime state,
/// browser handles, provider configuration and raw inputs stay in RunState.
pub mod v1 {
    use super::*;
    use anyhow::{Result, bail, ensure};
    use std::collections::{BTreeMap, BTreeSet};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(try_from = "u8", into = "u8")]
    pub struct V1;

    impl From<V1> for u8 {
        fn from(_: V1) -> Self {
            1
        }
    }

    impl TryFrom<u8> for V1 {
        type Error = &'static str;
        fn try_from(version: u8) -> Result<Self, Self::Error> {
            match version {
                1 => Ok(V1),
                _ => Err("unsupported record schema version"),
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(try_from = "String")]
    pub struct ContentHash(String);

    impl ContentHash {
        pub fn as_str(&self) -> &str {
            &self.0
        }

        pub fn of(bytes: &[u8]) -> Self {
            Self(format!("{:x}", Sha256::digest(bytes)))
        }
    }

    impl TryFrom<String> for ContentHash {
        type Error = &'static str;
        fn try_from(value: String) -> Result<Self, Self::Error> {
            if value.len() == 64
                && value
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            {
                Ok(Self(value))
            } else {
                Err("expected full lowercase SHA-256 digest")
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(try_from = "String")]
    pub struct RelativePath(String);

    impl RelativePath {
        pub fn as_str(&self) -> &str {
            &self.0
        }
    }

    impl TryFrom<String> for RelativePath {
        type Error = anyhow::Error;
        fn try_from(path: String) -> Result<Self, Self::Error> {
            if path.contains(['\\', ':', '\0'])
                || path.split('/').any(|p| matches!(p, "" | "." | ".."))
            {
                bail!("expected a portable path relative to the record root")
            } else {
                Ok(Self(path))
            }
        }
    }

    // IDs are independent of titles, run directories and the wall clock.
    macro_rules! record_id {
        ($name:ident) => {
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
            #[serde(try_from = "String", into = "String")]
            pub struct $name(u128);

            impl $name {
                pub fn new() -> Result<Self> {
                    let mut bytes = [0; 16];
                    getrandom::fill(&mut bytes)?;
                    Ok(Self(u128::from_be_bytes(bytes)))
                }
            }

            impl From<$name> for String {
                fn from(id: $name) -> Self {
                    format!("{:032x}", id.0)
                }
            }

            impl TryFrom<String> for $name {
                type Error = anyhow::Error;
                fn try_from(value: String) -> Result<Self> {
                    ensure!(
                        value.len() == 32 && value.bytes().all(|c| c.is_ascii_hexdigit()),
                        "invalid record ID"
                    );
                    Ok(Self(u128::from_str_radix(&value, 16)?))
                }
            }
        };
    }

    record_id!(RunId);
    record_id!(LessonId);
    record_id!(RevisionId);
    record_id!(SectionId);
    record_id!(ClaimId);

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "provider", content = "id", rename_all = "lowercase")]
    pub enum SourceId {
        YouTube(#[serde(deserialize_with = "video_id")] String),
        X(#[serde(deserialize_with = "status_id")] String),
        Image(ContentHash),
    }

    fn video_id<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
        let id = String::deserialize(input)?;
        if !valid_youtube_id(&id) {
            return Err(serde::de::Error::custom("invalid YouTube ID"));
        }
        Ok(id)
    }

    fn status_id<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
        let id = String::deserialize(input)?;
        if id.is_empty() || !id.bytes().all(|c| c.is_ascii_digit()) {
            return Err(serde::de::Error::custom("invalid X status ID"));
        }
        Ok(id)
    }

    impl SourceId {
        pub fn bookmark(input: &str) -> Option<Self> {
            extract_youtube_id(input)
                .map(Self::YouTube)
                .or_else(|| extract_x_status_id(input).map(Self::X))
        }
    }

    /// Retain the public alias, dropping signed parameters and fragments.
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(try_from = "String")]
    pub struct PublicUrl(String);

    impl TryFrom<String> for PublicUrl {
        type Error = anyhow::Error;
        fn try_from(input: String) -> Result<Self> {
            ensure!(
                crate::fetch::ego::public_url(&input),
                "expected public URL without credentials"
            );
            let mut url = url::Url::parse(&input)?;
            url.set_fragment(None);
            url.set_query(None);
            if url.path() == "/watch"
                && let Some(id) = extract_youtube_id(&input)
            {
                url.query_pairs_mut().append_pair("v", &id);
            }
            Ok(Self(url.into()))
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SourceRecord {
        pub schema_version: V1,
        pub source_id: SourceId,
        pub url: Option<PublicUrl>,
        pub aliases: BTreeSet<PublicUrl>,
        pub title: Option<String>,
        pub creator: Option<String>,
        pub language: Option<String>,
        pub published_at: Option<DateTime<Utc>>,
        pub captured_at: DateTime<Utc>,
    }

    impl SourceRecord {
        pub fn bookmark(input: &str, captured_at: DateTime<Utc>) -> Result<Self> {
            let alias = PublicUrl::try_from(input.to_owned())?;
            let Some(id) = SourceId::bookmark(&alias.0) else {
                bail!("unsupported bookmark")
            };
            let canonical = match &id {
                SourceId::YouTube(video) => format!("https://www.youtube.com/watch?v={video}"),
                SourceId::X(status) => format!("https://x.com/i/web/status/{status}"),
                SourceId::Image(_) => unreachable!(),
            };
            let mut record = Self::new(id, Some(canonical.try_into()?), captured_at);
            record.aliases.insert(alias);
            Ok(record)
        }

        /// Pass the original captured bytes for both local and remote images.
        pub fn image(bytes: &[u8], url: Option<PublicUrl>, captured_at: DateTime<Utc>) -> Self {
            let mut record = Self::new(SourceId::Image(ContentHash::of(bytes)), url, captured_at);
            record.aliases.extend(record.url.clone());
            record
        }

        fn new(source_id: SourceId, url: Option<PublicUrl>, captured_at: DateTime<Utc>) -> Self {
            Self {
                schema_version: V1,
                source_id,
                aliases: BTreeSet::new(),
                url,
                captured_at,
                title: None,
                creator: None,
                language: None,
                published_at: None,
            }
        }

        pub fn add_alias(&mut self, input: &str) -> Result<()> {
            let alias = PublicUrl::try_from(input.to_owned())?;
            ensure!(
                SourceId::bookmark(&alias.0).as_ref() == Some(&self.source_id),
                "different bookmark"
            );
            self.aliases.insert(alias);
            Ok(())
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Usage {
        pub input_tokens: u64,
        pub output_tokens: u64,
        pub elapsed_ms: u64,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Outcome {
        Complete,
        Partial,
        Skipped,
        Blocked,
        Failed,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct StageAttempt {
        pub stage: StageId,
        pub attempt: u32,
        pub outcome: Outcome,
        pub usage: Usage,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct RunRecord {
        pub schema_version: V1,
        pub run_id: RunId,
        pub source_id: SourceId,
        pub profile: String,
        pub goal: String,
        pub preferences: Vec<String>,
        pub model_versions: BTreeMap<String, String>,
        pub prompt_versions: BTreeMap<String, String>,
        pub stage_attempts: Vec<StageAttempt>,
        pub limits: BudgetConfig,
        pub usage: Usage,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Locator {
        Whole,
        Time {
            start_ms: u64,
            end_ms: u64,
        },
        Text {
            start_byte: u64,
            end_byte: u64,
        },
        Region {
            x: u32,
            y: u32,
            width: u32,
            height: u32,
        },
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum EvidenceKind {
        Transcript,
        Frame,
        Image,
        Ocr,
        Post,
        Comment,
        Page,
        Description,
        Metadata,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct EvidenceId(ContentHash);

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Capture {
        pub run_id: RunId,
        pub source_id: SourceId,
        pub kind: EvidenceKind,
        pub locator: Locator,
        pub parent: Option<EvidenceId>,
        pub outcome: Outcome,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct EvidenceFields {
        pub schema_version: V1,
        pub evidence_id: EvidenceId,
        pub capture: Capture,
        pub hash: ContentHash,
        pub path: RelativePath,
    }

    /// The capture and exact content determine identity, independent of storage.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(try_from = "EvidenceFields")]
    pub struct EvidenceRecord(EvidenceFields);

    impl EvidenceRecord {
        fn identity(capture: &Capture, hash: &ContentHash) -> Result<EvidenceId> {
            // Fixed v1 field order. Capture contains no unordered collections.
            let canonical = serde_json::to_vec(&(V1, capture, hash))?;
            Ok(EvidenceId(ContentHash::of(&canonical)))
        }

        pub fn new(capture: Capture, bytes: &[u8], path: RelativePath) -> Result<Self> {
            let hash = ContentHash::of(bytes);
            Ok(Self(EvidenceFields {
                schema_version: V1,
                evidence_id: Self::identity(&capture, &hash)?,
                capture,
                hash,
                path,
            }))
        }

        pub fn fields(&self) -> &EvidenceFields {
            &self.0
        }
    }

    impl TryFrom<EvidenceFields> for EvidenceRecord {
        type Error = anyhow::Error;
        fn try_from(fields: EvidenceFields) -> Result<Self> {
            ensure!(
                fields.evidence_id == Self::identity(&fields.capture, &fields.hash)?,
                "evidence identity mismatch"
            );
            Ok(Self(fields))
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SectionRecord {
        pub schema_version: V1,
        pub section_id: SectionId,
        pub prerequisites: Vec<SectionId>,
        pub objective: String,
        pub evidence: Vec<EvidenceId>,
        pub visual_needs: Vec<String>,
        pub completion: Outcome,
        pub gaps: Vec<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Citation {
        pub evidence_id: EvidenceId,
        pub original_locator: Locator,
        pub hash: ContentHash,
        pub attribution: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Verdict {
        Unchecked,
        Supported,
        Unsupported,
        Disputed,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ClaimRecord {
        pub schema_version: V1,
        pub claim_id: ClaimId,
        pub section_id: SectionId,
        pub statement: String,
        pub citations: Vec<Citation>,
        pub verdict: Verdict,
        pub revision_id: RevisionId,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum PublicationState {
        Draft,
        Published,
        Withdrawn,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct LessonRevision {
        pub schema_version: V1,
        pub lesson_id: LessonId,
        pub run_id: RunId,
        pub revision_id: RevisionId,
        pub title: String,
        pub topics: Vec<String>,
        pub tools: Vec<String>,
        pub sections: Vec<SectionId>,
        pub claims: Vec<ClaimId>,
        pub asset_hashes: BTreeMap<RelativePath, ContentHash>,
        pub generated_hashes: BTreeMap<RelativePath, ContentHash>,
        pub publication: PublicationState,
    }
}

#[cfg(test)]
mod tests {
    use super::v1::*;
    use super::*;
    use anyhow::Result;
    use serde_json::json;
    use std::fs;

    const SHORT: &str = "https://youtu.be/abcd1234_-0";
    const LONG: &str = "https://www.youtube.com/watch?v=abcd1234_-0";

    fn check_record<T>(record: &T) -> Result<()>
    where
        T: Serialize + serde::de::DeserializeOwned + std::fmt::Debug + PartialEq,
    {
        let mut value = serde_json::to_value(record)?;
        assert_eq!(value["schema_version"], 1);
        assert_eq!(&serde_json::from_value::<T>(value.clone())?, record);
        println!("{}", serde_json::to_string_pretty(&value)?);
        value["schema_version"] = json!(2);
        assert!(serde_json::from_value::<T>(value.clone()).is_err());
        value.as_object_mut().unwrap().remove("schema_version");
        assert!(serde_json::from_value::<T>(value).is_err());
        Ok(())
    }

    #[test]
    fn inspect_v1_images() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("xbook-{}", String::from(RunId::new()?)));
        fs::create_dir(&dir)?;
        let original = dir.join("original.png");
        let renamed = dir.join("renamed.png");
        let read = |file: &Path| -> Result<_> {
            Ok(SourceRecord::image(&fs::read(file)?, None, Utc::now()))
        };
        image::RgbImage::new(1, 1).save(&original)?;
        let first = read(&original)?;
        fs::rename(&original, &renamed)?;
        let moved = read(&renamed)?;
        image::RgbImage::new(2, 1).save(&renamed)?;
        let changed = read(&renamed)?;
        let remote = SourceRecord::image(
            &fs::read(&renamed)?,
            Some(
                "https://images.example.org/p.png?token=secret"
                    .to_owned()
                    .try_into()?,
            ),
            Utc::now(),
        );
        fs::remove_dir_all(&dir)?;
        assert_eq!(first.source_id, moved.source_id);
        assert_ne!(first.source_id, changed.source_id);
        assert_eq!(remote.source_id, changed.source_id);
        assert!(!serde_json::to_string(&remote)?.contains("secret"));
        for (label, record) in [
            ("original.png", first),
            ("renamed.png", moved),
            ("replaced renamed.png", changed),
        ] {
            println!("{label}");
            check_record(&record)?;
            assert_eq!(json!(record)["source_id"]["id"].as_str().unwrap().len(), 64);
            assert!(!serde_json::to_string(&record)?.contains("png"));
        }
        Ok(())
    }

    #[test]
    fn inspect_v1_lesson() -> Result<()> {
        let now = Utc::now();
        let mut source = SourceRecord::bookmark(SHORT, now)?;
        source.add_alias(LONG)?;
        source.add_alias(SHORT)?;
        assert_eq!(source.aliases.len(), 2);
        assert_eq!(source.source_id, SourceId::YouTube("abcd1234_-0".into()));
        assert!(source.add_alias("https://youtu.be/12345678901").is_err());
        source.title = Some("Sample".into());
        source.creator = Some("Example".into());
        source.language = Some("en".into());
        source.published_at = Some(now);
        check_record(&source)?;

        let usage = Usage {
            input_tokens: 10,
            output_tokens: 5,
            elapsed_ms: 20,
        };
        let run = RunRecord {
            schema_version: V1,
            run_id: RunId::new()?,
            source_id: source.source_id.clone(),
            profile: "tutorial".into(),
            goal: "Explain the first step".into(),
            preferences: vec!["concise".into()],
            model_versions: [("draft".into(), "stub-v1".into())].into(),
            prompt_versions: [("draft".into(), "prompt-v1".into())].into(),
            stage_attempts: vec![StageAttempt {
                stage: StageId::Synthesize,
                attempt: 1,
                outcome: Outcome::Complete,
                usage: usage.clone(),
            }],
            limits: BudgetConfig::default(),
            usage,
        };
        check_record(&run)?;
        assert_ne!(run.run_id, RunId::new()?);
        let mut unsafe_run = json!(run);
        unsafe_run["browser"] = json!({"session": "secret"});
        assert!(serde_json::from_value::<RunRecord>(unsafe_run).is_err());
        let capture = Capture {
            run_id: run.run_id,
            source_id: run.source_id.clone(),
            kind: EvidenceKind::Transcript,
            locator: Locator::Time {
                start_ms: 0,
                end_ms: 3000,
            },
            parent: None,
            outcome: Outcome::Complete,
        };
        let evidence = EvidenceRecord::new(
            capture,
            b"Open the file.",
            "assets/transcript.txt".to_owned().try_into()?,
        )?;
        check_record(&evidence)?;
        let fields = evidence.fields();
        let section = SectionRecord {
            schema_version: V1,
            section_id: SectionId::new()?,
            prerequisites: vec![SectionId::new()?],
            objective: "Open a file".into(),
            evidence: vec![fields.evidence_id.clone()],
            visual_needs: vec!["file dialog".into()],
            completion: Outcome::Partial,
            gaps: vec!["missing frame".into()],
        };
        check_record(&section)?;
        let claim = ClaimRecord {
            schema_version: V1,
            claim_id: ClaimId::new()?,
            section_id: section.section_id,
            statement: "The first step opens a file.".into(),
            citations: vec![Citation {
                evidence_id: fields.evidence_id.clone(),
                original_locator: fields.capture.locator.clone(),
                hash: fields.hash.clone(),
                attribution: "Example".into(),
            }],
            verdict: Verdict::Supported,
            revision_id: RevisionId::new()?,
        };
        check_record(&claim)?;
        let note = RelativePath::try_from("lesson.md".to_owned())?;
        let draft = LessonRevision {
            schema_version: V1,
            lesson_id: LessonId::new()?,
            run_id: run.run_id,
            revision_id: claim.revision_id,
            title: "Sample".into(),
            topics: vec!["setup".into()],
            tools: vec!["editor".into()],
            sections: vec![section.section_id],
            claims: vec![claim.claim_id],
            asset_hashes: [(fields.path.clone(), fields.hash.clone())].into(),
            generated_hashes: [(note.clone(), ContentHash::of(b"Open file"))].into(),
            publication: PublicationState::Draft,
        };
        let rewrite = LessonRevision {
            revision_id: RevisionId::new()?,
            generated_hashes: [(note, ContentHash::of(b"First, open the file."))].into(),
            ..draft.clone()
        };
        check_record(&draft)?;
        check_record(&rewrite)?;
        check_record(&ClaimRecord {
            revision_id: rewrite.revision_id,
            ..claim
        })?;
        assert_ne!(draft.revision_id, rewrite.revision_id);
        assert_eq!(draft.lesson_id, rewrite.lesson_id);
        assert_eq!(draft.run_id, rewrite.run_id);
        assert_eq!(draft.asset_hashes, rewrite.asset_hashes);
        assert_ne!(draft.generated_hashes, rewrite.generated_hashes);
        let unrelated = LessonRevision {
            lesson_id: LessonId::new()?,
            revision_id: RevisionId::new()?,
            ..draft.clone()
        };
        assert_eq!(draft.title, unrelated.title);
        assert_ne!(draft.lesson_id, unrelated.lesson_id);
        Ok(())
    }

    #[test]
    fn aliases_exclude_credentials_and_private_parameters() -> Result<()> {
        let now = Utc::now();
        let mut post = SourceRecord::bookmark("https://x.com/alice/status/123?token=secret", now)?;
        post.add_alias("https://twitter.com/i/web/status/123#secret")?;
        assert_eq!(post.source_id, SourceId::X("123".into()));
        assert_eq!(post.aliases.len(), 2);
        check_record(&post)?;
        assert!(!serde_json::to_string(&post)?.contains("secret"));
        assert!(
            post.add_alias("https://user:secret@x.com/alice/status/123")
                .is_err()
        );
        let video = SourceRecord::bookmark(&format!("{LONG}&key=secret"), now)?;
        assert_eq!(json!(video)["aliases"], json!([LONG]));
        assert!(serde_json::from_value::<PublicUrl>(json!("file:///local.png")).is_err());
        for provider in ["youtube", "x", "image"] {
            let bad_id = json!({"provider":provider, "id":"not/an/id"});
            assert!(serde_json::from_value::<SourceId>(bad_id).is_err());
        }
        Ok(())
    }

    #[test]
    fn evidence_follows_bytes_and_provenance_across_moves() -> Result<()> {
        let capture = Capture {
            run_id: RunId::new()?,
            source_id: SourceId::Image(ContentHash::of(b"image")),
            kind: EvidenceKind::Image,
            locator: Locator::Whole,
            parent: None,
            outcome: Outcome::Complete,
        };
        let parent = EvidenceRecord::new(
            capture.clone(),
            b"image",
            "assets/source.png".to_owned().try_into()?,
        )?;
        let capture = Capture {
            kind: EvidenceKind::Ocr,
            locator: Locator::Region {
                x: 0,
                y: 1,
                width: 10,
                height: 20,
            },
            parent: Some(parent.fields().evidence_id.clone()),
            ..capture
        };
        let record = |bytes: &[u8], path: &str| {
            EvidenceRecord::new(capture.clone(), bytes, path.to_owned().try_into()?)
        };
        let first = record(b"abc", "assets/ocr.txt")?;
        check_record(&first)?;
        let moved = record(b"abc", "moved/ocr.txt")?;
        let changed = record(b"abcd", "assets/ocr.txt")?;
        assert_eq!(first.fields().evidence_id, moved.fields().evidence_id);
        assert_ne!(first.fields().evidence_id, changed.fields().evidence_id);
        assert_eq!(
            json!(first)["hash"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut stale = json!(changed);
        stale["evidence_id"] = json!(first)["evidence_id"].clone();
        assert!(serde_json::from_value::<EvidenceRecord>(stale).is_err());
        let mut edited = json!(first);
        edited["capture"]["parent"] = json!(null);
        assert!(serde_json::from_value::<EvidenceRecord>(edited).is_err());
        Ok(())
    }

    #[test]
    fn rejects_nonportable_paths_and_invalid_hashes() {
        for path in [
            "",
            "/tmp/file",
            "C:/file",
            r"C:\file",
            r"..\file",
            "a//b",
            "a/../b",
            "./file",
            "https://example.org",
        ] {
            assert!(
                serde_json::from_value::<RelativePath>(json!(path)).is_err(),
                "{path}"
            );
        }
        for hash in ["a".repeat(8), "g".repeat(64), "a".repeat(65)] {
            assert!(serde_json::from_value::<ContentHash>(json!(hash)).is_err());
        }
    }

    #[test]
    fn rejects_unsafe_aliases_before_canonicalization() {
        assert_eq!(
            extract_x_status_id("ftp://twitter.com/user/status/123"),
            None
        );
        assert_eq!(
            extract_youtube_id("https://user@youtu.be/abcd1234_-0"),
            None
        );
        assert_eq!(
            extract_youtube_id("https://youtube.com/watch?v=abcd1234_-0&v=12345678901"),
            None
        );
    }

    #[test]
    fn recognizes_supported_youtube_variants_only() {
        for url in [
            "https://youtu.be/abcd1234_-0?t=4",
            "https://www.youtube.com/shorts/abcd1234_-0",
            "https://m.youtube.com/watch?v=abcd1234_-0&list=2",
        ] {
            assert_eq!(extract_youtube_id(url).as_deref(), Some("abcd1234_-0"));
        }
        assert_eq!(
            extract_youtube_id("https://fakeyoutube.com/watch?v=abcd1234_-0"),
            None
        );
        assert_eq!(
            extract_youtube_id("https://youtube.com/watch?v=abcd1234_-0123"),
            None
        );
    }

    #[test]
    fn recognizes_status_ids_only_in_x_paths() {
        assert_eq!(
            extract_x_status_id("https://x.com/creator/status/123/photo/1").as_deref(),
            Some("123")
        );
        assert_eq!(
            extract_x_status_id("https://example.org/?url=https://x.com/user/status/123"),
            None
        );
        assert_eq!(
            extract_x_status_id("https://notx.com/user/status/123"),
            None
        );
    }
}
