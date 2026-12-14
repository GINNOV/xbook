use crate::model::AnnotationSpec;
use ab_glyph::{FontArc, PxScale};
use anyhow::{Context, Result};
use image::{Rgba, RgbaImage};
use imageproc::drawing::{draw_filled_rect_mut, draw_hollow_rect_mut, draw_text_mut, text_size};
use imageproc::rect::Rect;
use std::fs;
use std::path::Path;

/// Render clean editorial callout annotations (highlight box + numbered badge + high-contrast label)
/// onto a real extracted video frame or source image, saving as PNG.
pub fn annotate_image(
    src_path: &Path,
    dest_path: &Path,
    annotations: &[AnnotationSpec],
) -> Result<()> {
    if annotations.is_empty() {
        anyhow::bail!("no annotations provided");
    }

    let dyn_img = image::open(src_path)
        .with_context(|| format!("failed to open source image {}", src_path.display()))?;
    let mut canvas: RgbaImage = dyn_img.to_rgba8();
    let (img_w, img_h) = canvas.dimensions();
    if img_w < 64 || img_h < 64 {
        anyhow::bail!("image too small to annotate ({}x{})", img_w, img_h);
    }

    let font = load_system_font();
    let base_font_size = ((img_h as f32) * 0.026).clamp(15.0, 28.0);
    let scale = PxScale::from(base_font_size);

    for (idx, ann) in annotations.iter().take(5).enumerate() {
        let color = resolve_color(&ann.color);
        let dark_bg = Rgba([15, 23, 42, 235]);
        let white = Rgba([248, 250, 252, 255]);
        let border_shadow = Rgba([0, 0, 0, 210]);

        let x = ((ann.x.clamp(0.0, 0.95)) * img_w as f32) as i32;
        let y = ((ann.y.clamp(0.0, 0.95)) * img_h as f32) as i32;
        let w = ((ann.w.clamp(0.04, 1.0)) * img_w as f32)
            .min((img_w as i32 - x).max(16) as f32) as u32;
        let h = ((ann.h.clamp(0.04, 1.0)) * img_h as f32)
            .min((img_h as i32 - y).max(16) as f32) as u32;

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

        // Compose numbered label text
        let label_text = format!(
            "{}. {}",
            idx + 1,
            crate::fetch::truncate_str(ann.label.trim(), 52)
        );

        let pad_x = 10i32;
        let pad_y = 6i32;

        let (tw, th) = if let Some(ref f) = font {
            let (tw_u, th_u) = text_size(scale, f, &label_text);
            (tw_u as i32, th_u as i32)
        } else {
            ((label_text.len() as i32) * 9, base_font_size as i32)
        };

        let pill_w = (tw + pad_x * 2).min(img_w as i32 - 8).max(40) as u32;
        let pill_h = (th + pad_y * 2).max(24) as u32;

        // Place label pill above the box if space permits, else below, else inside top-left
        let pill_x = x.clamp(4, (img_w as i32 - pill_w as i32 - 4).max(4));
        let pill_y = if y >= (pill_h as i32 + 6) {
            y - pill_h as i32 - 4
        } else if y + h as i32 + pill_h as i32 + 6 <= img_h as i32 {
            y + h as i32 + 4
        } else {
            (y + 6).clamp(4, (img_h as i32 - pill_h as i32 - 4).max(4))
        };

        let pill_rect = Rect::at(pill_x, pill_y).of_size(pill_w, pill_h);
        draw_filled_rect_mut(&mut canvas, pill_rect, dark_bg);
        draw_hollow_rect_mut(&mut canvas, pill_rect, color);

        // Colored accent bar on the left edge of the label pill
        let bar_rect = Rect::at(pill_x, pill_y).of_size(5, pill_h);
        draw_filled_rect_mut(&mut canvas, bar_rect, color);

        if let Some(ref f) = font {
            draw_text_mut(
                &mut canvas,
                white,
                pill_x + pad_x + 2,
                pill_y + pad_y - 1,
                scale,
                f,
                &label_text,
            );
        }
    }

    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)?;
    }
    canvas
        .save(dest_path)
        .with_context(|| format!("failed saving annotated image to {}", dest_path.display()))?;
    Ok(())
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
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(font) = FontArc::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    None
}
