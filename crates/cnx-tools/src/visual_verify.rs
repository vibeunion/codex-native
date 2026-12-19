//! Before/after visual pixel diffing, multi-viewport responsive layout auditing,
//! and pure-Rust vector image annotation for visual self-verification loops.

use anyhow::{Context, Result};
use base64::Engine as _;
use image::{ImageFormat, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewportPreset {
    Desktop1440x900,
    Tablet768x1024,
    Mobile390x844,
}

impl ViewportPreset {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Desktop1440x900 => (1440, 900),
            Self::Tablet768x1024 => (768, 1024),
            Self::Mobile390x844 => (390, 844),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Desktop1440x900 => "Desktop (1440x900)",
            Self::Tablet768x1024 => "Tablet (768x1024)",
            Self::Mobile390x844 => "Mobile (390x844)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponsiveViewportAudit {
    pub viewport: ViewportPreset,
    pub scroll_width: u32,
    pub client_width: u32,
    pub has_horizontal_overflow: bool,
    pub console_error_count: usize,
    pub network_5xx_count: usize,
    pub passed: bool,
}

/// Evaluates whether a captured viewport passed responsive layout & runtime health checks.
pub fn evaluate_responsive_viewport(
    viewport: ViewportPreset,
    scroll_width: u32,
    client_width: u32,
    console_error_count: usize,
    network_5xx_count: usize,
) -> ResponsiveViewportAudit {
    let effective_client = if client_width == 0 {
        viewport.dimensions().0
    } else {
        client_width
    };
    let has_horizontal_overflow = scroll_width > effective_client.saturating_add(1);
    let passed = !has_horizontal_overflow && console_error_count == 0 && network_5xx_count == 0;
    ResponsiveViewportAudit {
        viewport,
        scroll_width,
        client_width: effective_client,
        has_horizontal_overflow,
        console_error_count,
        network_5xx_count,
        passed,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisualDiffReport {
    pub width: u32,
    pub height: u32,
    pub changed_pixels: u64,
    pub total_pixels: u64,
    pub diff_ratio_pct: f32,
    pub bounding_box: Option<(u32, u32, u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_overlay_png_base64: Option<String>,
}

/// Computes a pixel-level visual diff between `before` and `after` PNG/JPEG screenshots
/// and produces a magenta-highlighted diff overlay PNG.
/// Encodes a solid-color RGBA image as PNG bytes (handy for deterministic visual diff probes).
pub fn encode_solid_rgba_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut img = RgbaImage::new(width.max(1), height.max(1));
    for p in img.pixels_mut() {
        *p = Rgba(rgba);
    }
    let mut cur = Cursor::new(Vec::new());
    img.write_to(&mut cur, ImageFormat::Png)
        .expect("solid RGBA PNG encoding must succeed");
    cur.into_inner()
}

pub fn compute_before_after_visual_diff(
    before_bytes: &[u8],
    after_bytes: &[u8],
    channel_tolerance: u8,
) -> Result<VisualDiffReport> {
    let before_img = image::load_from_memory(before_bytes)
        .context("Failed to decode `before` screenshot")?
        .to_rgba8();
    let after_img = image::load_from_memory(after_bytes)
        .context("Failed to decode `after` screenshot")?
        .to_rgba8();

    let width = before_img.width().max(after_img.width());
    let height = before_img.height().max(after_img.height());
    let total_pixels = u64::from(width) * u64::from(height);
    let mut overlay = RgbaImage::new(width, height);

    let mut changed_pixels = 0u64;
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;

    for y in 0..height {
        for x in 0..width {
            let p_before = if x < before_img.width() && y < before_img.height() {
                *before_img.get_pixel(x, y)
            } else {
                Rgba([0, 0, 0, 0])
            };
            let p_after = if x < after_img.width() && y < after_img.height() {
                *after_img.get_pixel(x, y)
            } else {
                Rgba([0, 0, 0, 0])
            };

            let diff = p_before
                .0
                .iter()
                .zip(p_after.0.iter())
                .any(|(&a, &b)| a.abs_diff(b) > channel_tolerance);

            if diff {
                changed_pixels += 1;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                overlay.put_pixel(x, y, Rgba([236, 72, 153, 255]));
            } else {
                // Dim unchanged pixels slightly so changed regions stand out immediately.
                let dimmed = Rgba([
                    ((u16::from(p_after[0]) * 3) / 4) as u8,
                    ((u16::from(p_after[1]) * 3) / 4) as u8,
                    ((u16::from(p_after[2]) * 3) / 4) as u8,
                    p_after[3],
                ]);
                overlay.put_pixel(x, y, dimmed);
            }
        }
    }

    let bounding_box = (changed_pixels > 0).then_some((min_x, min_y, max_x, max_y));
    let diff_ratio_pct = if total_pixels == 0 {
        0.0
    } else {
        ((changed_pixels as f64 * 100.0) / total_pixels as f64) as f32
    };

    let mut png_buf = Cursor::new(Vec::new());
    overlay
        .write_to(&mut png_buf, ImageFormat::Png)
        .context("Failed to encode visual diff overlay PNG")?;
    let diff_overlay_png_base64 =
        Some(base64::engine::general_purpose::STANDARD.encode(png_buf.into_inner()));

    Ok(VisualDiffReport {
        width,
        height,
        changed_pixels,
        total_pixels,
        diff_ratio_pct,
        bounding_box,
        diff_overlay_png_base64,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationShapeKind {
    Rect,
    Arrow,
    CalloutPin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageVectorAnnotation {
    pub kind: AnnotationShapeKind,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub color_rgb: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Renders pure-Rust vector annotations (rectangles, directional arrows, callout pins)
/// onto an image and returns encoded PNG bytes ready to attach back to a chat turn.
pub fn render_annotated_image_bytes(
    raw_bytes: &[u8],
    annotations: &[ImageVectorAnnotation],
) -> Result<Vec<u8>> {
    let mut canvas = image::load_from_memory(raw_bytes)
        .context("Failed to decode source image for annotation")?
        .to_rgba8();
    let w = canvas.width();
    let h = canvas.height();
    if w == 0 || h == 0 {
        anyhow::bail!("Cannot annotate zero-dimension image");
    }

    for ann in annotations {
        let color = Rgba([
            ((ann.color_rgb >> 16) & 0xff) as u8,
            ((ann.color_rgb >> 8) & 0xff) as u8,
            (ann.color_rgb & 0xff) as u8,
            255,
        ]);
        let x0 = ann.x0.min(w - 1);
        let y0 = ann.y0.min(h - 1);
        let x1 = ann.x1.min(w - 1);
        let y1 = ann.y1.min(h - 1);

        match ann.kind {
            AnnotationShapeKind::Rect => {
                let lx = x0.min(x1);
                let rx = x0.max(x1);
                let ty = y0.min(y1);
                let by = y0.max(y1);
                for stroke in 0..2u32 {
                    draw_line(
                        &mut canvas,
                        (lx + stroke).min(w - 1),
                        (ty + stroke).min(h - 1),
                        rx.saturating_sub(stroke),
                        (ty + stroke).min(h - 1),
                        color,
                    );
                    draw_line(
                        &mut canvas,
                        (lx + stroke).min(w - 1),
                        by.saturating_sub(stroke),
                        rx.saturating_sub(stroke),
                        by.saturating_sub(stroke),
                        color,
                    );
                    draw_line(
                        &mut canvas,
                        (lx + stroke).min(w - 1),
                        (ty + stroke).min(h - 1),
                        (lx + stroke).min(w - 1),
                        by.saturating_sub(stroke),
                        color,
                    );
                    draw_line(
                        &mut canvas,
                        rx.saturating_sub(stroke),
                        (ty + stroke).min(h - 1),
                        rx.saturating_sub(stroke),
                        by.saturating_sub(stroke),
                        color,
                    );
                }
            }
            AnnotationShapeKind::Arrow => {
                draw_thick_line(&mut canvas, x0, y0, x1, y1, color);
                // Simple arrowhead wings
                let dx = x1 as f32 - x0 as f32;
                let dy = y1 as f32 - y0 as f32;
                let len = (dx * dx + dy * dy).sqrt().max(1.0);
                let ux = dx / len;
                let uy = dy / len;
                let wing = 8.0f32.min(len * 0.45);
                let wx1 = (x1 as f32 - ux * wing - uy * (wing * 0.55)).clamp(0.0, (w - 1) as f32);
                let wy1 = (y1 as f32 - uy * wing + ux * (wing * 0.55)).clamp(0.0, (h - 1) as f32);
                let wx2 = (x1 as f32 - ux * wing + uy * (wing * 0.55)).clamp(0.0, (w - 1) as f32);
                let wy2 = (y1 as f32 - uy * wing - ux * (wing * 0.55)).clamp(0.0, (h - 1) as f32);
                draw_thick_line(&mut canvas, x1, y1, wx1 as u32, wy1 as u32, color);
                draw_thick_line(&mut canvas, x1, y1, wx2 as u32, wy2 as u32, color);
            }
            AnnotationShapeKind::CalloutPin => {
                let r = 6i32;
                for oy in -r..=r {
                    for ox in -r..=r {
                        if ox * ox + oy * oy <= r * r {
                            let px = (x0 as i32 + ox).clamp(0, w as i32 - 1) as u32;
                            let py = (y0 as i32 + oy).clamp(0, h as i32 - 1) as u32;
                            canvas.put_pixel(px, py, color);
                        }
                    }
                }
            }
        }
    }

    let mut out = Cursor::new(Vec::new());
    canvas
        .write_to(&mut out, ImageFormat::Png)
        .context("Failed to encode annotated PNG")?;
    Ok(out.into_inner())
}

fn draw_thick_line(img: &mut RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32, color: Rgba<u8>) {
    draw_line(img, x0, y0, x1, y1, color);
    let w = img.width();
    let h = img.height();
    if x0 + 1 < w && x1 + 1 < w {
        draw_line(img, x0 + 1, y0, x1 + 1, y1, color);
    }
    if y0 + 1 < h && y1 + 1 < h {
        draw_line(img, x0, y0 + 1, x1, y1 + 1, color);
    }
}

fn draw_line(img: &mut RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32, color: Rgba<u8>) {
    let mut x = x0 as i32;
    let mut y = y0 as i32;
    let tx = x1 as i32;
    let ty = y1 as i32;
    let dx = (tx - x).abs();
    let sx = if x < tx { 1 } else { -1 };
    let dy = -(ty - y).abs();
    let sy = if y < ty { 1 } else { -1 };
    let mut err = dx + dy;
    let w = img.width() as i32;
    let h = img.height() as i32;

    loop {
        if x >= 0 && x < w && y >= 0 && y < h {
            img.put_pixel(x as u32, y as u32, color);
        }
        if x == tx && y == ty {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut img = RgbaImage::new(w, h);
        for p in img.pixels_mut() {
            *p = Rgba(rgba);
        }
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn computes_visual_diff_and_renders_vector_annotations() {
        let before = solid_png(40, 30, [255, 255, 255, 255]);
        let mut after_img = image::load_from_memory(&before).unwrap().to_rgba8();
        for y in 10..15 {
            for x in 12..20 {
                after_img.put_pixel(x, y, Rgba([20, 40, 220, 255]));
            }
        }
        let mut after = Cursor::new(Vec::new());
        after_img.write_to(&mut after, ImageFormat::Png).unwrap();

        let report = compute_before_after_visual_diff(&before, &after.into_inner(), 4).unwrap();
        assert_eq!(report.changed_pixels, 8 * 5);
        assert_eq!(report.bounding_box, Some((12, 10, 19, 14)));
        assert!(report.diff_overlay_png_base64.is_some());

        let annotated = render_annotated_image_bytes(
            &before,
            &[
                ImageVectorAnnotation {
                    kind: AnnotationShapeKind::Rect,
                    x0: 4,
                    y0: 4,
                    x1: 24,
                    y1: 20,
                    color_rgb: 0xef4444,
                    label: Some("Align button".into()),
                },
                ImageVectorAnnotation {
                    kind: AnnotationShapeKind::Arrow,
                    x0: 2,
                    y0: 2,
                    x1: 18,
                    y1: 16,
                    color_rgb: 0x2563eb,
                    label: None,
                },
            ],
        )
        .unwrap();
        let ann_diff = compute_before_after_visual_diff(&before, &annotated, 2).unwrap();
        assert!(ann_diff.changed_pixels > 40);

        let mobile_fail =
            evaluate_responsive_viewport(ViewportPreset::Mobile390x844, 462, 390, 0, 0);
        assert!(mobile_fail.has_horizontal_overflow);
        assert!(!mobile_fail.passed);
    }
}
