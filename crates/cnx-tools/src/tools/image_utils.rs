use anyhow::{Context as _, Result};
use image::{DynamicImage, GenericImageView, ImageEncoder as _, Rgba, RgbaImage};
use std::io::Cursor;

pub const DEFAULT_MAX_IMAGE_EDGE: u32 = 1280;
pub const DEFAULT_JPEG_QUALITY: u8 = 78;

#[derive(Debug, Clone)]
pub struct SomMark {
    pub label: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone)]
pub struct ProcessedImage {
    pub mime_type: String,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub original_width: u32,
    pub original_height: u32,
    pub scale_factor: f64,
}

pub fn resize_rgba_image(img: RgbaImage, max_edge: u32) -> (RgbaImage, u32, u32, f64) {
    let orig_w = img.width();
    let orig_h = img.height();
    let longest = orig_w.max(orig_h);
    if max_edge == 0 || longest <= max_edge || orig_w == 0 || orig_h == 0 {
        return (img, orig_w, orig_h, 1.0);
    }
    let scale = max_edge as f64 / longest as f64;
    let new_w = ((orig_w as f64 * scale).round() as u32).max(1);
    let new_h = ((orig_h as f64 * scale).round() as u32).max(1);
    let actual_scale = new_w as f64 / orig_w as f64;
    let resized =
        image::imageops::resize(&img, new_w, new_h, image::imageops::FilterType::Triangle);
    (resized, orig_w, orig_h, actual_scale)
}

pub fn encode_rgba_image(
    img: &RgbaImage,
    format: &str,
    jpeg_quality: u8,
) -> Result<(String, Vec<u8>)> {
    let width = img.width();
    let height = img.height();
    match format.trim().to_ascii_lowercase().as_str() {
        "png" => {
            let mut png_bytes = Vec::new();
            image::codecs::png::PngEncoder::new(&mut png_bytes)
                .write_image(img.as_raw(), width, height, image::ExtendedColorType::Rgba8)
                .context("Failed to encode image as PNG")?;
            Ok(("image/png".into(), png_bytes))
        }
        _ => {
            let rgb = DynamicImage::ImageRgba8(img.clone()).to_rgb8();
            let mut jpeg_bytes = Vec::new();
            let quality = jpeg_quality.clamp(30, 95);
            image::codecs::jpeg::JpegEncoder::new_with_quality(
                Cursor::new(&mut jpeg_bytes),
                quality,
            )
            .write_image(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
            .context("Failed to encode image as JPEG")?;
            Ok(("image/jpeg".into(), jpeg_bytes))
        }
    }
}

pub fn process_rgba_image(
    img: RgbaImage,
    format: &str,
    max_edge: u32,
    jpeg_quality: u8,
    marks: Option<&[SomMark]>,
) -> Result<ProcessedImage> {
    let (mut resized, original_width, original_height, scale_factor) =
        resize_rgba_image(img, max_edge);
    if let Some(marks) = marks.filter(|m| !m.is_empty()) {
        draw_som_overlay(&mut resized, marks);
    }
    let width = resized.width();
    let height = resized.height();
    let (mime_type, bytes) = encode_rgba_image(&resized, format, jpeg_quality)?;
    Ok(ProcessedImage {
        mime_type,
        bytes,
        width,
        height,
        original_width,
        original_height,
        scale_factor,
    })
}

pub fn process_encoded_image(
    raw: &[u8],
    format: &str,
    max_edge: u32,
    jpeg_quality: u8,
) -> Result<ProcessedImage> {
    let decoded = image::load_from_memory(raw).context("Failed to decode image bytes")?;
    let (orig_w, orig_h) = decoded.dimensions();
    let rgba = decoded.to_rgba8();
    let mut processed = process_rgba_image(rgba, format, max_edge, jpeg_quality, None)?;
    processed.original_width = orig_w;
    processed.original_height = orig_h;
    Ok(processed)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct VisualPin {
    pub x_norm: f32,
    pub y_norm: f32,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_text: Option<String>,
}

/// Renders numbered visual comment pins directly onto an encoded PNG/JPEG screenshot.
pub fn render_visual_pins_overlay(
    raw: &[u8],
    pins: &[VisualPin],
    format: &str,
) -> Result<ProcessedImage> {
    let decoded = image::load_from_memory(raw).context("Failed to decode preview screenshot")?;
    let (orig_w, orig_h) = decoded.dimensions();
    let rgba = decoded.to_rgba8();
    let (mut resized, original_width, original_height, scale_factor) =
        resize_rgba_image(rgba, DEFAULT_MAX_IMAGE_EDGE);
    let w = resized.width() as i32;
    let h = resized.height() as i32;
    let marks: Vec<SomMark> = pins
        .iter()
        .enumerate()
        .map(|(idx, pin)| {
            let cx = (pin.x_norm.clamp(0.0, 1.0) * w as f32).round() as i32;
            let cy = (pin.y_norm.clamp(0.0, 1.0) * h as f32).round() as i32;
            let box_w = 56;
            let box_h = 36;
            SomMark {
                label: format!("{}", idx + 1),
                x: (cx - box_w / 2).clamp(0, (w - box_w).max(0)),
                y: (cy - box_h / 2).clamp(0, (h - box_h).max(0)),
                width: box_w.min(w.max(2)),
                height: box_h.min(h.max(2)),
            }
        })
        .collect();
    if !marks.is_empty() {
        draw_som_overlay(&mut resized, &marks);
    }
    let width = resized.width();
    let height = resized.height();
    let (mime_type, bytes) = encode_rgba_image(&resized, format, DEFAULT_JPEG_QUALITY)?;
    let _ = (orig_w, orig_h);
    Ok(ProcessedImage {
        mime_type,
        bytes,
        width,
        height,
        original_width,
        original_height,
        scale_factor,
    })
}

/// Renders a high-contrast crosshair reticle + action badge at `(x_px, y_px)` (in original image
/// pixel coordinates) onto an encoded PNG/JPEG screenshot for post-action visual verification.
pub fn render_action_crosshair_receipt(
    raw: &[u8],
    x_px: f64,
    y_px: f64,
    label: &str,
    format: &str,
) -> Result<ProcessedImage> {
    let decoded = image::load_from_memory(raw).context("Failed to decode receipt screenshot")?;
    let rgba = decoded.to_rgba8();
    let (mut resized, original_width, original_height, scale_factor) =
        resize_rgba_image(rgba, DEFAULT_MAX_IMAGE_EDGE);
    let cx = (x_px * scale_factor).round() as i32;
    let cy = (y_px * scale_factor).round() as i32;
    draw_crosshair_overlay(&mut resized, cx, cy, label);
    let width = resized.width();
    let height = resized.height();
    let (mime_type, bytes) = encode_rgba_image(&resized, format, DEFAULT_JPEG_QUALITY)?;
    Ok(ProcessedImage {
        mime_type,
        bytes,
        width,
        height,
        original_width,
        original_height,
        scale_factor,
    })
}

pub fn draw_crosshair_overlay(img: &mut RgbaImage, cx: i32, cy: i32, label: &str) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    if w <= 2 || h <= 2 {
        return;
    }
    let cx = cx.clamp(0, w - 1);
    let cy = cy.clamp(0, h - 1);
    let red = Rgba([229, 57, 53, 255]);
    let white = Rgba([255, 255, 255, 255]);

    draw_rect_outline(img, cx - 13, cy - 13, cx + 13, cy + 13, 2, white);
    draw_rect_outline(img, cx - 11, cy - 11, cx + 11, cy + 11, 2, red);
    for d in -18..=18i32 {
        if d.abs() >= 4 {
            for t in -1..=1 {
                put_pixel_clamped(img, cx + d, cy + t, if t == 0 { red } else { white });
                put_pixel_clamped(img, cx + t, cy + d, if t == 0 { red } else { white });
            }
        }
    }
    fill_rect(img, cx - 2, cy - 2, cx + 3, cy + 3, red);

    let clean_lbl = label.trim();
    if !clean_lbl.is_empty() {
        let mark = SomMark {
            label: clean_lbl.to_string(),
            x: (cx - 11).clamp(0, (w - 24).max(0)),
            y: (cy - 11).clamp(0, (h - 24).max(0)),
            width: 22.min(w),
            height: 22.min(h),
        };
        draw_som_overlay(img, &[mark]);
    }
}

const SOM_PALETTE: [Rgba<u8>; 6] = [
    Rgba([229, 57, 53, 255]),  // Red
    Rgba([30, 136, 229, 255]), // Blue
    Rgba([67, 160, 71, 255]),  // Green
    Rgba([244, 130, 30, 255]), // Orange
    Rgba([142, 36, 170, 255]), // Purple
    Rgba([0, 137, 123, 255]),  // Teal
];

pub fn draw_som_overlay(img: &mut RgbaImage, marks: &[SomMark]) {
    let img_w = img.width() as i32;
    let img_h = img.height() as i32;
    if img_w <= 0 || img_h <= 0 {
        return;
    }

    for (idx, mark) in marks.iter().enumerate() {
        if mark.width <= 1 || mark.height <= 1 {
            continue;
        }
        let color = SOM_PALETTE[idx % SOM_PALETTE.len()];
        let x0 = mark.x.clamp(0, img_w - 1);
        let y0 = mark.y.clamp(0, img_h - 1);
        let x1 = (mark.x + mark.width).clamp(0, img_w - 1);
        let y1 = (mark.y + mark.height).clamp(0, img_h - 1);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }

        // 2px border rectangle
        draw_rect_outline(img, x0, y0, x1, y1, 2, color);

        // Label badge in top-left corner of the bounding box (or just above if room)
        let glyph_scale = 1i32;
        let char_w = 5 * glyph_scale;
        let char_h = 7 * glyph_scale;
        let char_gap = 1i32;
        let pad_x = 3i32;
        let pad_y = 2i32;
        let label = mark.label.trim();
        if label.is_empty() {
            continue;
        }
        let char_count = label.chars().count() as i32;
        let badge_w = char_count * char_w + (char_count - 1).max(0) * char_gap + pad_x * 2;
        let badge_h = char_h + pad_y * 2;

        let bx = x0.min((img_w - badge_w).max(0));
        let by = if y0 >= badge_h {
            y0 - badge_h
        } else {
            y0.min((img_h - badge_h).max(0))
        };

        fill_rect(img, bx, by, bx + badge_w, by + badge_h, color);

        let white = Rgba([255, 255, 255, 255]);
        for (ci, ch) in label.chars().enumerate() {
            let cx = bx + pad_x + (ci as i32) * (char_w + char_gap);
            let cy = by + pad_y;
            draw_glyph_5x7(img, cx, cy, ch, white);
        }
    }
}

fn put_pixel_clamped(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, color);
    }
}

fn fill_rect(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba<u8>) {
    let sx = x0.max(0);
    let sy = y0.max(0);
    let ex = x1.min(img.width() as i32);
    let ey = y1.min(img.height() as i32);
    for py in sy..ey {
        for px in sx..ex {
            img.put_pixel(px as u32, py as u32, color);
        }
    }
}

fn draw_rect_outline(
    img: &mut RgbaImage,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    thickness: i32,
    color: Rgba<u8>,
) {
    for t in 0..thickness {
        let tx0 = x0 + t;
        let ty0 = y0 + t;
        let tx1 = x1 - t;
        let ty1 = y1 - t;
        if tx1 < tx0 || ty1 < ty0 {
            break;
        }
        for px in tx0..=tx1 {
            put_pixel_clamped(img, px, ty0, color);
            put_pixel_clamped(img, px, ty1, color);
        }
        for py in ty0..=ty1 {
            put_pixel_clamped(img, tx0, py, color);
            put_pixel_clamped(img, tx1, py, color);
        }
    }
}

fn draw_glyph_5x7(img: &mut RgbaImage, x: i32, y: i32, ch: char, color: Rgba<u8>) {
    let rows = glyph_5x7(ch);
    for (ry, bits) in rows.iter().enumerate() {
        for rx in 0..5 {
            if (bits >> (4 - rx)) & 1 == 1 {
                put_pixel_clamped(img, x + rx, y + ry as i32, color);
            }
        }
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        'e' | 'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'u' | 'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'a' | 'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'b' | 'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'c' | 'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'd' | 'D' => [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
        'f' | 'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        '#' => [
            0b01010, 0b11111, 0b01010, 0b01010, 0b11111, 0b01010, 0b00000,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        _ => [
            0b11111, 0b10001, 0b10101, 0b10101, 0b10101, 0b10001, 0b11111,
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizes_large_image_and_encodes_compact_jpeg() {
        let img = RgbaImage::from_fn(2560, 1440, |x, y| {
            // Natural gradient + subtle dithering/texture simulating desktop content
            let r = ((x * 255 / 2560) ^ (y / 17)) as u8;
            let g = ((y * 255 / 1440) ^ (x / 19)) as u8;
            let b = (((x + y) * 180 / 4000) + ((x * 7 + y * 13) % 19)) as u8;
            Rgba([r, g, b, 255])
        });
        let png = process_rgba_image(img.clone(), "png", DEFAULT_MAX_IMAGE_EDGE, 78, None).unwrap();
        let jpeg = process_rgba_image(img, "jpeg", DEFAULT_MAX_IMAGE_EDGE, 78, None).unwrap();

        assert_eq!(jpeg.original_width, 2560);
        assert_eq!(jpeg.original_height, 1440);
        assert_eq!(jpeg.width, 1280);
        assert_eq!(jpeg.height, 720);
        assert!((jpeg.scale_factor - 0.5).abs() < 1e-6);
        assert_eq!(jpeg.mime_type, "image/jpeg");
        assert!(jpeg.bytes.starts_with(&[0xFF, 0xD8]));
        assert!(jpeg.bytes.len() < png.bytes.len());
    }

    #[test]
    fn draw_som_overlay_renders_badges_and_clamps_out_of_bounds() {
        let mut img = RgbaImage::from_pixel(120, 80, Rgba([255, 255, 255, 255]));
        draw_som_overlay(
            &mut img,
            &[
                SomMark {
                    label: "u1".into(),
                    x: 20,
                    y: 25,
                    width: 50,
                    height: 30,
                },
                SomMark {
                    label: "e99".into(),
                    x: -10,
                    y: -5,
                    width: 400,
                    height: 300,
                },
                SomMark {
                    label: "skip".into(),
                    x: 10,
                    y: 10,
                    width: 0,
                    height: 10,
                },
            ],
        );
        // Border pixel of first mark should no longer be plain white.
        assert_ne!(*img.get_pixel(20, 25), Rgba([255, 255, 255, 255]));
    }

    #[test]
    fn render_visual_pins_overlay_encodes_numbered_pins() {
        let img = RgbaImage::from_pixel(200, 120, Rgba([240, 240, 240, 255]));
        let (_mime, raw_png) = encode_rgba_image(&img, "png", 80).unwrap();
        let out = render_visual_pins_overlay(
            &raw_png,
            &[VisualPin {
                x_norm: 0.5,
                y_norm: 0.5,
                note: "Fix button spacing".into(),
                selector: Some("button.primary".into()),
                element_text: Some("Submit".into()),
            }],
            "png",
        )
        .unwrap();
        assert_eq!(out.mime_type, "image/png");
        assert_ne!(out.bytes, raw_png);

        let receipt = render_action_crosshair_receipt(&raw_png, 100.0, 60.0, "#1", "png").unwrap();
        assert_eq!(receipt.mime_type, "image/png");
        assert_ne!(receipt.bytes, raw_png);
    }
}
