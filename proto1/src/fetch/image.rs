use crate::debug_log::log_debug;
use crate::fetch::{download_binary, http_client};
use crate::model::RunState;
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct OcrResult {
    pub image_rel_path: String,
    pub width: u32,
    pub height: u32,
    pub text: String,
    pub word_count: usize,
    pub avg_confidence: f32,
}

pub fn ingest_image(state: &mut RunState) -> Result<PathBuf> {
    fs::create_dir_all(&state.assets_dir)?;

    let dest: PathBuf = if state.input.starts_with("http://") || state.input.starts_with("https://") {
        let client = http_client()?;
        let ext = guess_ext(&state.input);
        let target = state.assets_dir.join(format!("input_image.{}", ext));
        let bytes = download_binary(&client, &state.input, &target, 20_000_000)?;
        log_debug(
            state,
            "Stage 1: Ingest",
            "Downloaded direct image bookmark",
            format!("Saved `{}` -> `assets/input_image.{}` ({} bytes)", state.input, ext, bytes),
        );
        target
    } else {
        let src = Path::new(&state.input);
        if !src.is_file() {
            anyhow::bail!("local image file does not exist: {}", state.input);
        }
        let ext = src
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("png")
            .to_ascii_lowercase();
        let target = state.assets_dir.join(format!("input_image.{}", ext));
        fs::copy(src, &target)?;
        log_debug(
            state,
            "Stage 1: Ingest",
            "Copied local image input",
            format!("Copied `{}` -> `assets/input_image.{}`", state.input, ext),
        );
        target
    };

    let (w, h) = image::image_dimensions(&dest).unwrap_or((0, 0));
    let bytes = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    let fname = dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "input_image.png".to_string());

    state.title = Some(format!("Image Bookmark ({})", fname));

    let mut meta_md = String::new();
    meta_md.push_str(&format!("# Metadata — `{}`\n\n", state.link_id));
    meta_md.push_str(&format!("- **Source:** `{}`\n", state.input));
    meta_md.push_str(&format!(
        "- **Captured At:** {}\n",
        chrono::Utc::now().format("%Y-%m-%d")
    ));
    meta_md.push_str("- **Type:** Image\n");
    meta_md.push_str(&format!("- **Local Asset:** `assets/{}`\n", fname));
    meta_md.push_str(&format!("- **Dimensions:** {}x{} px\n", w, h));
    meta_md.push_str(&format!("- **File Size:** {} bytes\n", bytes));
    if !state.extra_notes.is_empty() {
        meta_md.push_str("\n## Attached Text / Context\n\n");
        for note in &state.extra_notes {
            meta_md.push_str(note);
            meta_md.push_str("\n\n");
        }
    }
    fs::write(state.artifact_path("metadata"), meta_md)?;

    Ok(dest)
}

pub fn run_tesseract_ocr(image_path: &Path, run_dir: &Path) -> Result<OcrResult> {
    let (width, height) = image::image_dimensions(image_path).unwrap_or((0, 0));
    let rel = image_path
        .strip_prefix(run_dir)
        .unwrap_or(image_path)
        .to_string_lossy()
        .to_string();

    // Run tesseract TSV to capture both text layout and confidence
    let out = Command::new("tesseract")
        .args([
            &image_path.to_string_lossy(),
            "stdout",
            "--oem",
            "1",
            "--psm",
            "3",
            "tsv",
        ])
        .output()
        .context("failed to execute tesseract")?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("tesseract failed on {}: {}", rel, stderr.trim());
    }

    let tsv = String::from_utf8_lossy(&out.stdout);
    let mut lines_map: Vec<((i32, i32, i32), Vec<String>)> = Vec::new();
    let mut conf_sum = 0.0f32;
    let mut word_count = 0usize;

    for (idx, row) in tsv.lines().enumerate() {
        if idx == 0 {
            continue; // header
        }
        let cols: Vec<&str> = row.split('\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let conf: f32 = cols[10].parse().unwrap_or(-1.0);
        let word = cols[11].trim();
        if conf < 0.0 || word.is_empty() {
            continue;
        }
        let block_num: i32 = cols[2].parse().unwrap_or(0);
        let par_num: i32 = cols[3].parse().unwrap_or(0);
        let line_num: i32 = cols[4].parse().unwrap_or(0);
        let key = (block_num, par_num, line_num);

        if conf >= 30.0 {
            conf_sum += conf;
            word_count += 1;
            if let Some((last_key, words)) = lines_map.last_mut() {
                if *last_key == key {
                    words.push(word.to_string());
                    continue;
                }
            }
            lines_map.push((key, vec![word.to_string()]));
        }
    }

    let text = lines_map
        .into_iter()
        .map(|(_, words)| words.join(" "))
        .collect::<Vec<_>>()
        .join("\n");

    let avg_confidence = if word_count > 0 {
        conf_sum / (word_count as f32)
    } else {
        0.0
    };

    Ok(OcrResult {
        image_rel_path: rel,
        width,
        height,
        text,
        word_count,
        avg_confidence,
    })
}

fn guess_ext(url: &str) -> &'static str {
    let lower = url.to_ascii_lowercase();
    let path = lower.split('?').next().unwrap_or(&lower);
    if path.ends_with(".png") || lower.contains("format=png") {
        "png"
    } else if path.ends_with(".webp") || lower.contains("format=webp") {
        "webp"
    } else if path.ends_with(".gif") {
        "gif"
    } else {
        "jpg"
    }
}
