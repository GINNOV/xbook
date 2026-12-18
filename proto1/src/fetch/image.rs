use crate::debug_log::log_debug;
use crate::model::RunState;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct OcrResult {
    pub text: String,
    pub word_centers: BTreeMap<String, Vec<(u32, u32)>>,
    pub word_count: usize,
    pub avg_confidence: f32,
}

pub fn ingest_image(state: &mut RunState) -> Result<PathBuf> {
    fs::create_dir_all(&state.assets_dir)?;

    let remote = state.input.starts_with("http://") || state.input.starts_with("https://");
    let dest: PathBuf = if remote {
        let ext = guess_ext(&state.input);
        let target = state.assets_dir.join(format!("input_image.{}", ext));
        let bytes = state.jobs.image(&state.input, &target)?;
        log_debug(
            state,
            "Stage 1: Ingest",
            "Downloaded direct image bookmark",
            format!(
                "Saved `{}` -> `assets/input_image.{}` ({} bytes)",
                state.input, ext, bytes
            ),
        );
        target
    } else {
        let src = Path::new(&state.input);
        let mut file = crate::destination::input(src)?;
        let reader =
            image::ImageReader::new(std::io::BufReader::new(&mut file)).with_guessed_format()?;
        let ext = reader
            .format()
            .context("Expected a supported image file")?
            .extensions_str()[0];
        reader.into_dimensions().context("Unreadable image")?;
        let target = state.assets_dir.join(format!("input_image.{}", ext));
        std::io::Seek::rewind(&mut file)?;
        std::io::copy(&mut file, &mut fs::File::create_new(&target)?)?;
        log_debug(
            state,
            "Stage 1: Ingest",
            "Copied local image input",
            format!("Copied to `assets/input_image.{ext}`"),
        );
        target
    };

    let (w, h) = image::ImageReader::open(&dest)?
        .with_guessed_format()?
        .into_dimensions()
        .context("Unsupported or unreadable image")?;
    let bytes = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    let fname = dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "input_image.png".to_string());

    state.title = Some(format!("Image Bookmark ({})", fname));

    let mut meta_md = String::new();
    meta_md.push_str(&format!("# Metadata — `{}`\n\n", state.link_id));
    let source = if remote { &state.input } else { "Local image" };
    meta_md.push_str(&format!("- **Source:** `{source}`\n"));
    meta_md.push_str(&format!(
        "- **Captured At:** {}\n",
        chrono::Utc::now().format("%Y-%m-%d")
    ));
    meta_md.push_str("- **Type:** Image\n");
    meta_md.push_str(&format!("- **Local Asset:** `assets/{}`\n", fname));
    meta_md.push_str(&format!("- **Dimensions:** {}x{} px\n", w, h));
    meta_md.push_str(&format!("- **File Size:** {} bytes\n", bytes));
    fs::write(state.artifact_path("metadata"), meta_md)?;

    Ok(dest)
}

pub fn run_tesseract_ocr(image_path: &Path, state: &mut RunState) -> Result<OcrResult> {
    let rel = image_path
        .strip_prefix(&state.run_dir)
        .unwrap_or(image_path)
        .to_string_lossy()
        .to_string();

    // Run tesseract TSV to capture both text layout and confidence
    let out = state
        .jobs
        .local(Command::new("tesseract").args([
            &fs::canonicalize(image_path)?.to_string_lossy(),
            "stdout",
            "--oem",
            "1",
            "--psm",
            "3",
            "tsv",
        ]))
        .context("failed to execute tesseract")?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("tesseract failed on {}: {}", rel, stderr.trim());
    }

    let tsv = String::from_utf8_lossy(&out.stdout);
    let mut lines_map: Vec<((i32, i32, i32), Vec<String>)> = Vec::new();
    let mut word_centers = BTreeMap::new();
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
        if conf >= 80.0
            && let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
                cols[6].parse::<u32>(),
                cols[7].parse::<u32>(),
                cols[8].parse::<u32>(),
                cols[9].parse::<u32>(),
            )
            && w > 0
            && h > 0
        {
            word_centers
                .entry(word.to_owned())
                .or_insert_with(Vec::new)
                .push((x.saturating_add(w / 2), y.saturating_add(h / 2)));
        }
        let block_num: i32 = cols[2].parse().unwrap_or(0);
        let par_num: i32 = cols[3].parse().unwrap_or(0);
        let line_num: i32 = cols[4].parse().unwrap_or(0);
        let key = (block_num, par_num, line_num);

        conf_sum += conf;
        word_count += 1;
        if let Some((last_key, words)) = lines_map.last_mut()
            && *last_key == key
        {
            words.push(word.to_string());
            continue;
        }
        lines_map.push((key, vec![word.to_string()]));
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
        text,
        word_centers,
        word_count,
        avg_confidence,
    })
}

pub fn guess_ext(url: &str) -> &'static str {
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
