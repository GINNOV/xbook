use crate::budget::Profile;
use crate::model::AnnotationSpec;
use crate::visual::Source;
use ab_glyph::{FontArc, PxScale};
use anyhow::{Context, Result, ensure};
use image::{Rgba, RgbaImage};
use imageproc::drawing::{draw_filled_rect_mut, draw_hollow_rect_mut, draw_text_mut, text_size};
use imageproc::rect::Rect;
use std::fs;
use std::path::Path;

// A malformed optional rectangle must not discard the entire transcription.
pub fn proposals<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Vec<AnnotationSpec>, D::Error> {
    use serde::Deserialize;
    let value = serde_json::Value::deserialize(input)?;
    Ok(match value {
        serde_json::Value::Array(items) => items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect(),
        _ => Vec::new(),
    })
}

pub fn instructions(profile: Profile) -> &'static str {
    if profile.limits().annotations {
        "Optional annotations (0-3): {x,y,w,h} normalized to the image, label copied from visible text, step naming that label, color."
    } else {
        "Return no annotations."
    }
}

fn region(ann: &AnnotationSpec, image: &RgbaImage) -> Option<Rect> {
    let (width, height) = image.dimensions();
    if ![ann.x, ann.y, ann.w, ann.h]
        .iter()
        .all(|v| (0.0..=1.0).contains(v))
        || ann.x + ann.w > 1.0
        || ann.y + ann.h > 1.0
    {
        return None;
    }
    let x = (ann.x * width as f32).round() as u32;
    let y = (ann.y * height as f32).round() as u32;
    let right = ((ann.x + ann.w) * width as f32).round() as u32;
    let bottom = ((ann.y + ann.h) * height as f32).round() as u32;
    if right < x + 12 || bottom < y + 12 || right > width || bottom > height {
        return None;
    }
    // Require visible detail inside the border, not just an in-bounds box.
    let mut edges = 0;
    for row in y + 4..bottom - 4 {
        for col in x + 5..right - 4 {
            let p = image.get_pixel(col, row);
            let q = image.get_pixel(col - 1, row);
            if p[3] > 0 && q[3] > 0 && (0..3).any(|i| p[i].abs_diff(q[i]) >= 32) {
                edges += 1;
                if edges >= 8 {
                    return Some(Rect::at(x as i32, y as i32).of_size(right - x, bottom - y));
                }
            }
        }
    }
    None
}

pub fn annotate_image(
    bytes: &[u8],
    dest_path: &Path,
    annotations: &[AnnotationSpec],
    source: &Source,
) -> Result<Vec<AnnotationSpec>> {
    let original = image::load_from_memory(bytes)?.into_rgba8();
    let (img_w, img_h) = original.dimensions();
    ensure!(
        (img_w, img_h) == (source.width, source.height),
        "Original dimensions changed"
    );
    ensure!(img_w >= 64 && img_h >= 64, "Image too small for callouts");
    let mut canvas = original.clone();
    let mut drawn = Vec::new();
    let mut occupied = Vec::<Rect>::new();
    let font = load_system_font().context("No font available for numbering")?;
    let base_font_size = ((img_h as f32) * 0.026).clamp(15.0, 28.0);
    let scale = PxScale::from(base_font_size);

    for ann in annotations {
        let label = ann.label.trim();
        if drawn.len() == 3 {
            break;
        }
        if label.is_empty()
            || label.chars().count() > 45
            || ann.step.trim() == label
            || !ann.step.contains(label)
            || ann.step.chars().count() > 160
            || ann.step.chars().any(char::is_control)
            || !source
                .verified_text
                .as_ref()
                .is_some_and(|text| text.contains(label))
        {
            continue;
        }
        let Some(rect) = region(ann, &original) else {
            continue;
        };
        let (x, y, w, h) = (rect.left(), rect.top(), rect.width(), rect.height());
        // OCR can flag a misplaced callout, but never supplies its wording.
        if label.split_whitespace().any(|word| {
            source.word_centers.get(word).is_some_and(|centers| {
                !centers.iter().any(|&(cx, cy)| {
                    (x as u32..x as u32 + w).contains(&cx) && (y as u32..y as u32 + h).contains(&cy)
                })
            })
        }) {
            continue;
        }
        let color = resolve_color(&ann.color);
        let dark_bg = Rgba([15, 23, 42, 235]);
        let white = Rgba([248, 250, 252, 255]);
        let border_shadow = Rgba([0, 0, 0, 210]);

        let label_text = format!("{}. {}", drawn.len() + 1, label);
        let pad_x = 10i32;
        let pad_y = 6i32;

        let (tw, th) = text_size(scale, &font, &label_text);
        if tw + 28 > img_w {
            continue;
        }
        let pill_w = (tw as i32 + pad_x * 2).min(img_w as i32 - 8).max(40) as u32;
        let pill_h = (th as i32 + pad_y * 2).max(24) as u32;

        // Place label pill above the box if space permits, else below, otherwise omit this callout
        let pill_x = x.clamp(4, (img_w as i32 - pill_w as i32 - 4).max(4));
        let pill_y = if y >= (pill_h as i32 + 6) {
            y - pill_h as i32 - 4
        } else if y + h as i32 + pill_h as i32 + 6 <= img_h as i32 {
            y + h as i32 + 4
        } else {
            continue;
        };

        let pill_rect = Rect::at(pill_x, pill_y).of_size(pill_w, pill_h);
        if occupied
            .iter()
            .any(|r| r.intersect(rect).is_some() || r.intersect(pill_rect).is_some())
        {
            continue;
        }
        occupied.extend([rect, pill_rect]);
        drawn.push(ann.clone());
        // Draw crisp 4px highlight border with 1px dark outer shadow for readability on light backgrounds
        if x > 0 && y > 0 && w + 2 < img_w && h + 2 < img_h {
            draw_hollow_rect_mut(
                &mut canvas,
                Rect::at(x - 1, y - 1).of_size(w + 2, h + 2),
                border_shadow,
            );
        }
        for thickness in 0..4i32 {
            let rw = w.saturating_sub((thickness * 2) as u32);
            let rh = h.saturating_sub((thickness * 2) as u32);
            if rw >= 4 && rh >= 4 {
                draw_hollow_rect_mut(
                    &mut canvas,
                    Rect::at(x + thickness, y + thickness).of_size(rw, rh),
                    color,
                );
            }
        }

        draw_filled_rect_mut(&mut canvas, pill_rect, dark_bg);
        draw_hollow_rect_mut(&mut canvas, pill_rect, color);

        // Colored accent bar on the left edge of the label pill
        let bar_rect = Rect::at(pill_x, pill_y).of_size(5, pill_h);
        draw_filled_rect_mut(&mut canvas, bar_rect, color);

        draw_text_mut(
            &mut canvas,
            white,
            pill_x + pad_x + 2,
            pill_y + pad_y - 1,
            scale,
            &font,
            &label_text,
        );
    }

    ensure!(!drawn.is_empty(), "No valid visible callouts");
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    canvas
        .save(dest_path)
        .with_context(|| format!("failed saving annotated image to {}", dest_path.display()))?;
    Ok(drawn)
}

fn resolve_color(name: &str) -> Rgba<u8> {
    match name.trim().to_ascii_lowercase().as_str() {
        "cyan" | "blue" => Rgba([56, 189, 248, 255]),
        "red" | "rose" => Rgba([244, 63, 94, 255]),
        "green" | "emerald" => Rgba([52, 211, 153, 255]),
        _ => Rgba([251, 191, 36, 255]), // amber default
    }
}

fn load_system_font() -> Option<FontArc> {
    let candidates = [
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Supplemental/Verdana Bold.ttf",
        "/Library/Fonts/Arial Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(path)
            && let Ok(font) = FontArc::try_from_vec(bytes)
        {
            return Some(font);
        }
    }
    None
}
