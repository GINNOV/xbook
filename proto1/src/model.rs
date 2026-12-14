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
    Claude,
    Codex,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetConfig {
    pub max_comments: usize,
    pub max_links: usize,
    pub max_frames: usize,
    pub max_chars_per_resource: usize,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            max_comments: 30,
            max_links: 3,
            max_frames: 4,
            max_chars_per_resource: 8_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
            StageId::Ingest => "Ingest Primary Source",
            StageId::OcrAndVision => "Image OCR & Visual Leads",
            StageId::PlanLinks => "Bounded Link Pursuit Plan",
            StageId::FetchLinks => "Fetch Approved Links (Depth 1)",
            StageId::Visuals => "Extract & Annotate Real Visuals",
            StageId::Synthesize => "Synthesize Obsidian Note & Audit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Short callout label (<= 48 chars)
    pub label: String,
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
    pub timestamp_sec: Option<u64>,
    /// Strictly grounded visual description
    pub description: String,
    /// Why this visual earns a spot in the note
    pub relevance: String,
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

#[derive(Debug, Clone)]
pub struct DebugEntry {
    pub timestamp: DateTime<Utc>,
    pub stage: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct RunState {
    pub input: String,
    pub link_id: String,
    pub kind: LinkKind,
    pub run_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub backend: AiBackend,
    pub budget: BudgetConfig,
    pub extra_urls: Vec<String>,
    pub extra_notes: Vec<String>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub duration_sec: Option<u64>,
    pub stages: Vec<(StageId, StageStatus)>,
    pub candidates: Vec<CandidateUrl>,
    pub link_plan: LinkPlan,
    pub visuals: Vec<VisualAsset>,
    pub debug_entries: Vec<DebugEntry>,
    pub last_message: String,
}

impl RunState {
    pub fn new(input: &str, runs_root: &Path, backend: AiBackend, budget: BudgetConfig) -> Self {
        let trimmed = input.trim().to_string();
        let (kind, link_id) = classify_input(&trimmed);
        let run_dir = runs_root.join(&link_id);
        let assets_dir = run_dir.join("assets");
        let stages = StageId::ALL
            .iter()
            .map(|&s| (s, StageStatus::Pending))
            .collect();

        Self {
            input: trimmed,
            link_id,
            kind,
            run_dir,
            assets_dir,
            backend,
            budget,
            extra_urls: Vec::new(),
            extra_notes: Vec::new(),
            title: None,
            author: None,
            duration_sec: None,
            stages,
            candidates: Vec::new(),
            link_plan: LinkPlan::default(),
            visuals: Vec::new(),
            debug_entries: Vec::new(),
            last_message: "Ready. Press [r] to run all stages or [1]-[6] to step.".to_string(),
        }
    }

    pub fn artifact_path(&self, suffix: &str) -> PathBuf {
        self.run_dir.join(format!("{}_{}.md", self.link_id, suffix))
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
                "plan",
                "linked_resources",
                "visuals",
                "note",
                "debug",
            ],
            LinkKind::X => &[
                "metadata",
                "thread",
                "comments",
                "ocr",
                "plan",
                "linked_resources",
                "visuals",
                "note",
                "debug",
            ],
            LinkKind::Image => &[
                "metadata",
                "ocr",
                "plan",
                "linked_resources",
                "visuals",
                "note",
                "debug",
            ],
        };

        suffixes
            .iter()
            .map(|&suffix| {
                let path = self.artifact_path(suffix);
                let filename = format!("{}_{}.md", self.link_id, suffix);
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

pub fn classify_input(input: &str) -> (LinkKind, String) {
    let trimmed = input.trim();

    // Check YouTube URL patterns
    if let Some(id) = extract_youtube_id(trimmed) {
        return (LinkKind::YouTube, format!("yt_{}", id));
    }

    // Check X / Twitter status URL patterns
    if let Some(id) = extract_x_status_id(trimmed) {
        return (LinkKind::X, format!("x_{}", id));
    }

    // Direct local image file or image URL
    if is_image_input(trimmed) {
        let hash = short_hash(trimmed);
        return (LinkKind::Image, format!("img_{}", hash));
    }

    // Fallback: treat non-YT/non-X URLs as image if they end with image ext, else still image/unknown
    let hash = short_hash(trimmed);
    (LinkKind::Image, format!("img_{}", hash))
}

pub fn extract_youtube_id(input: &str) -> Option<String> {
    let lower = input.to_ascii_lowercase();
    if !(lower.contains("youtube.com") || lower.contains("youtu.be")) {
        return None;
    }

    let patterns = [
        r"(?:v=|/v/|/embed/|/shorts/|/live/|youtu\.be/)([A-Za-z0-9_-]{11})",
    ];
    for pat in patterns {
        if let Ok(re) = Regex::new(pat) {
            if let Some(cap) = re.captures(input) {
                if let Some(m) = cap.get(1) {
                    return Some(m.as_str().to_string());
                }
            }
        }
    }
    None
}

pub fn extract_x_status_id(input: &str) -> Option<String> {
    let lower = input.to_ascii_lowercase();
    if !(lower.contains("x.com/")
        || lower.contains("twitter.com/")
        || lower.contains("fxtwitter.com/")
        || lower.contains("vxtwitter.com/"))
    {
        return None;
    }

    let re = Regex::new(r"/status(?:es)?/(\d+)").ok()?;
    re.captures(input)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub fn is_image_input(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    let path_part = lower.split('?').next().unwrap_or(&lower);
    let image_exts = [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".tiff", ".heic"];
    if image_exts.iter().any(|ext| path_part.ends_with(ext)) {
        return true;
    }
    if lower.contains("pbs.twimg.com/media/") || lower.contains("i.imgur.com/") {
        return true;
    }
    Path::new(input).is_file()
}

pub fn short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest.iter().take(4).map(|b| format!("{:02x}", b)).collect()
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
