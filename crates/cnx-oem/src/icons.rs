use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const ICNS_CHUNKS: &[(&[u8; 4], u32)] = &[
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
];

pub const ICO_SIZES: &[u32] = &[16, 24, 32, 48, 64, 128, 256];

fn encode_png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut out);
    encoder.write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        ExtendedColorType::Rgba8,
    )?;
    Ok(out)
}

fn square_rgba(raw: &[u8]) -> Result<RgbaImage> {
    let decoded = image::load_from_memory(raw).context("Failed to decode OEM logo image")?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        anyhow::bail!("OEM logo image is empty");
    }
    if width == height {
        return Ok(rgba);
    }
    let side = width.max(height);
    let mut canvas = RgbaImage::from_pixel(side, side, image::Rgba([0, 0, 0, 0]));
    let ox = ((side - width) / 2) as i64;
    let oy = ((side - height) / 2) as i64;
    image::imageops::overlay(&mut canvas, &rgba, ox, oy);
    Ok(canvas)
}

pub fn render_resized_pngs(logo_bytes: &[u8], sizes: &[u32]) -> Result<BTreeMap<u32, Vec<u8>>> {
    let square = square_rgba(logo_bytes)?;
    let mut result = BTreeMap::new();
    for &size in sizes {
        let resized = if square.width() == size {
            square.clone()
        } else {
            image::imageops::resize(&square, size, size, FilterType::Lanczos3)
        };
        result.insert(size, encode_png(&resized)?);
    }
    Ok(result)
}

pub fn build_icns(png_by_size: &BTreeMap<u32, Vec<u8>>) -> Result<Vec<u8>> {
    let mut chunks = Vec::new();
    for (ostype, size) in ICNS_CHUNKS {
        let png = png_by_size
            .get(size)
            .with_context(|| format!("Missing ICNS size {size}"))?;
        chunks.extend_from_slice(*ostype);
        chunks.extend_from_slice(&((8 + png.len()) as u32).to_be_bytes());
        chunks.extend_from_slice(png);
    }
    let mut out = Vec::with_capacity(8 + chunks.len());
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&((8 + chunks.len()) as u32).to_be_bytes());
    out.extend_from_slice(&chunks);
    Ok(out)
}

pub fn build_ico(png_by_size: &BTreeMap<u32, Vec<u8>>) -> Result<Vec<u8>> {
    let header_size = 6 + 16 * ICO_SIZES.len();
    let mut entries = Vec::with_capacity(16 * ICO_SIZES.len());
    let mut payloads = Vec::new();
    let mut offset = header_size;
    for &size in ICO_SIZES {
        let png = png_by_size
            .get(&size)
            .with_context(|| format!("Missing ICO size {size}"))?;
        let dim_byte = if size >= 256 { 0u8 } else { size as u8 };
        entries.push(dim_byte);
        entries.push(dim_byte);
        entries.push(0);
        entries.push(0);
        entries.extend_from_slice(&1u16.to_le_bytes());
        entries.extend_from_slice(&32u16.to_le_bytes());
        entries.extend_from_slice(&(png.len() as u32).to_le_bytes());
        entries.extend_from_slice(&(offset as u32).to_le_bytes());
        payloads.extend_from_slice(png);
        offset += png.len();
    }
    let mut out = Vec::with_capacity(header_size + payloads.len());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(ICO_SIZES.len() as u16).to_le_bytes());
    out.extend_from_slice(&entries);
    out.extend_from_slice(&payloads);
    Ok(out)
}

pub fn generate_oem_icons(repo_root: &Path, logo_bytes: &[u8]) -> Result<()> {
    let mut needed: Vec<u32> = ICNS_CHUNKS.iter().map(|(_, size)| *size).collect();
    needed.extend_from_slice(ICO_SIZES);
    needed.push(512);
    needed.sort_unstable();
    needed.dedup();
    let png_by_size = render_resized_pngs(logo_bytes, &needed)?;

    let icns_path = repo_root.join("scripts").join("macos").join("AppIcon.icns");
    let ico_path = repo_root
        .join("scripts")
        .join("windows")
        .join("AppIcon.ico");
    let watermark_path = repo_root
        .join("crates")
        .join("cnx-desktop")
        .join("assets")
        .join("oem-logo.png");
    for path in [&icns_path, &ico_path, &watermark_path] {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(&icns_path, build_icns(&png_by_size)?)?;
    fs::write(&ico_path, build_ico(&png_by_size)?)?;
    let watermark = png_by_size
        .get(&512)
        .context("Missing 512px OEM watermark")?;
    fs::write(&watermark_path, watermark)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png() -> Vec<u8> {
        let img = RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 255]));
        encode_png(&img).unwrap()
    }

    #[test]
    fn generates_valid_icns_and_ico_headers() {
        let pngs =
            render_resized_pngs(&sample_png(), &[16, 24, 32, 48, 64, 128, 256, 512, 1024]).unwrap();
        let icns = build_icns(&pngs).unwrap();
        assert_eq!(&icns[..4], b"icns");
        assert!(icns.len() > 8);
        let ico = build_ico(&pngs).unwrap();
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        assert!(ico.len() > 6 + 16 * ICO_SIZES.len());
    }
}
