//! Local admission happens before either reader. Only the original bytes are
//! passed to the readers. The reduced image is private to this comparison.
use crate::fetch::image::run_tesseract_ocr;
use crate::model::{RunState, v1::ContentHash};
use anyhow::{Context, Result, ensure};
use image::{Rgb, RgbImage, imageops};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub sha256: ContentHash,
    pub width: u32,
    pub height: u32,
    pub ocr_status: String,
    pub raw_ocr: Option<String>,
    pub word_centers: BTreeMap<String, Vec<(u32, u32)>>,
    pub verified_text: Option<String>,
}

impl Source {
    pub fn verify(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            ContentHash::of(bytes) == self.sha256,
            "Original image changed"
        );
        Ok(())
    }
}

#[derive(Default)]
pub struct Candidates {
    seen: Vec<(ContentHash, RgbImage)>,
}

#[derive(Debug)]
pub struct Duplicate(&'static str);

impl std::fmt::Display for Duplicate {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Duplicate {}

fn delta(a: &Rgb<u8>, b: &Rgb<u8>) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}

// Ignore compression noise but veto a near match on a small cluster of
// changed pixels. A single terminal glyph barely moves the global average.
fn near(a: &RgbImage, b: &RgbImage) -> bool {
    if a.dimensions() != b.dimensions() {
        return false;
    }
    let mut total = 0u64;
    let mut tiles = vec![0u8; a.width().div_ceil(8) as usize];
    for (y, (left, right)) in a.rows().zip(b.rows()).enumerate() {
        if y % 8 == 0 {
            tiles.fill(0);
        }
        for (x, (p, q)) in left.zip(right).enumerate() {
            let d = delta(p, q);
            total += u64::from(d);
            if d >= 40 {
                tiles[x / 8] += 1;
                if tiles[x / 8] >= 3 {
                    return false;
                }
            }
        }
    }
    total <= 6 * u64::from(a.width()) * u64::from(a.height())
}

// Use local contrast instead of a whole-screen variance threshold so sparse
// slides survive. Repeated horizontal transitions suggest lines of text.
fn text_likely(image: &RgbImage) -> Result<bool> {
    let (mut edges, mut sharp, mut rows) = (0, 0, 0);
    for y in 1..image.height() {
        let mut crossings = 0;
        for x in 1..image.width() {
            let p = image.get_pixel(x, y);
            let across = delta(p, image.get_pixel(x - 1, y));
            let strength = across.max(delta(p, image.get_pixel(x, y - 1)));
            edges += usize::from(strength >= 10);
            sharp += usize::from(strength >= 48);
            crossings += usize::from(across >= 48);
        }
        rows += usize::from(crossings >= 10);
    }
    ensure!(edges >= 32, "blank or low contrast");
    ensure!(sharp >= 16 && sharp * 50 >= edges, "blurred");
    Ok(rows >= 3)
}

impl Candidates {
    fn admit(&mut self, bytes: &[u8]) -> Result<(Source, bool)> {
        let sha256 = ContentHash::of(bytes);
        ensure!(
            !self.seen.iter().any(|(hash, _)| hash == &sha256),
            Duplicate("exact duplicate")
        );
        let decoded = image::load_from_memory(bytes).context("corrupt image")?;
        let image = if decoded.color().has_alpha() {
            let mut image = decoded.to_rgb8();
            for (p, rgba) in image.pixels_mut().zip(decoded.into_rgba8().pixels()) {
                for c in &mut p.0 {
                    *c = 255 - ((255 - u16::from(*c)) * u16::from(rgba[3]) / 255) as u8;
                }
            }
            image
        } else {
            decoded.into_rgb8()
        };
        let (width, height) = image.dimensions();
        let text = text_likely(&image)?;
        let scale = width.div_ceil(1024).max(height.div_ceil(768)).max(2);
        let sample = imageops::thumbnail(&image, width.div_ceil(scale), height.div_ceil(scale));
        ensure!(
            !self.seen.iter().any(|(_, prev)| near(prev, &sample)),
            Duplicate("near duplicate")
        );
        self.seen.push((sha256.clone(), sample));
        Ok((
            Source {
                sha256,
                width,
                height,
                ocr_status: "no text pattern".into(),
                raw_ocr: None,
                word_centers: BTreeMap::new(),
                verified_text: None,
            },
            text,
        ))
    }

    pub fn read(&mut self, path: &Path, state: &mut RunState) -> Result<Source> {
        let (mut source, text) = self.admit(&fs::read(path)?)?;
        if text {
            match run_tesseract_ocr(path, state) {
                Ok(ocr) => {
                    source.ocr_status = format!(
                        "words read: {}, confidence: {:.1}%",
                        ocr.word_count, ocr.avg_confidence
                    );
                    source.raw_ocr = Some(ocr.text);
                    source.word_centers = ocr.word_centers;
                }
                Err(_) => source.ocr_status = "unavailable".into(),
            }
        }
        Ok(source)
    }
}

// Preserve the raw reading outside the writer's evidence bundle.
pub fn write_sources(state: &RunState) -> Result<()> {
    let mut records = Vec::new();
    for visual in &state.visuals {
        let Some(source) = &visual.source else {
            continue;
        };
        let copy_hash = visual
            .annotated_rel_path
            .as_ref()
            .map(|path| fs::read(state.run_dir.join(path)).map(|bytes| ContentHash::of(&bytes)))
            .transpose()?;
        records.push(serde_json::json!({
            "original": visual.rel_path,
            "source": source,
            "timestamp_sec": visual.timestamp_sec,
            "copy": visual.annotated_rel_path,
            "copy_sha256": copy_hash,
            "steps": visual.annotations,
        }));
    }
    if !records.is_empty() {
        let json = serde_json::to_string_pretty(&serde_json::json!({
            "attached_text": state.extra_notes,
            "images": records,
        }))?;
        fs::write(
            state.artifact_path("image_sources"),
            format!("# Image sources\n\n```json\n{json}\n```\n"),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn text_free_graphic_skips_ocr_and_is_bound_to_original_bytes() -> Result<()> {
        let image = RgbImage::from_fn(160, 90, |x, _| {
            if x < 80 {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        });
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png)?;
        let mut bytes = bytes.into_inner();
        let (source, text) = Candidates::default().admit(&bytes)?;
        assert!(!text);
        source.verify(&bytes)?;
        bytes.push(0);
        assert!(source.verify(&bytes).is_err());
        Ok(())
    }
}
