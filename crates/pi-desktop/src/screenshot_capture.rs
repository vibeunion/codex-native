//! Region screenshot capture -> multimodal ImageAttachment helper.

use anyhow::{Context, Result};
use base64::Engine as _;
use pi_agent_core::tools::image_utils::{
    process_encoded_image, DEFAULT_JPEG_QUALITY, DEFAULT_MAX_IMAGE_EDGE,
};
use pi_agent_core::ImageAttachment;

/// Encodes raw PNG/JPEG screenshot bytes into a bounded, model-ready `ImageAttachment`.
pub fn encode_screenshot_bytes(raw: &[u8]) -> Result<ImageAttachment> {
    let processed =
        process_encoded_image(raw, "jpeg", DEFAULT_MAX_IMAGE_EDGE, DEFAULT_JPEG_QUALITY)
            .context("Failed to process captured screenshot")?;
    Ok(ImageAttachment {
        mime_type: processed.mime_type,
        data_base64: base64::engine::general_purpose::STANDARD.encode(&processed.bytes),
        width: Some(processed.width),
        height: Some(processed.height),
    })
}

/// Captures an interactive desktop region screenshot and returns `Ok(None)` if the user cancelled.
pub fn capture_region_screenshot() -> Result<Option<ImageAttachment>> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let tmp_path = std::env::temp_dir().join(format!("codex_native_snip_{ts}.png"));

    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("screencapture")
            .args(["-i", "-x"])
            .arg(&tmp_path)
            .status()
            .context("Failed to run macOS screencapture")?;
        if !tmp_path.is_file() {
            return Ok(None);
        }
        let bytes = std::fs::read(&tmp_path).context("Failed to read captured screenshot")?;
        let _ = std::fs::remove_file(&tmp_path);
        if !status.success() || bytes.is_empty() {
            return Ok(None);
        }
        Ok(Some(encode_screenshot_bytes(&bytes)?))
    }

    #[cfg(target_os = "linux")]
    {
        let status = std::process::Command::new("gnome-screenshot")
            .arg("-a")
            .arg("-f")
            .arg(&tmp_path)
            .status()
            .or_else(|_| {
                std::process::Command::new("import")
                    .arg(&tmp_path)
                    .status()
            })
            .context("Failed to launch region screenshot utility (gnome-screenshot / import)")?;
        if !tmp_path.is_file() {
            return Ok(None);
        }
        let bytes = std::fs::read(&tmp_path)?;
        let _ = std::fs::remove_file(&tmp_path);
        if !status.success() || bytes.is_empty() {
            return Ok(None);
        }
        Ok(Some(encode_screenshot_bytes(&bytes)?))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = tmp_path;
        anyhow::bail!("Interactive region screenshot is currently supported on macOS and Linux; paste from Win+Shift+S clipboard with Ctrl+Shift+V on Windows.");
    }
}

#[cfg(test)]
mod tests {
    use super::encode_screenshot_bytes;

    // Minimal valid 1x1 RGBA PNG fixture (68 bytes).
    const TEST_1X1_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x60,
        0x60, 0x60, 0x60, 0x00, 0x00, 0x00, 0x05, 0x00, 0x01, 0xA5, 0xF6, 0x45, 0x40, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn encodes_synthetic_png_screenshot_into_jpeg_attachment() {
        let attachment = encode_screenshot_bytes(TEST_1X1_PNG).unwrap();
        assert_eq!(attachment.mime_type, "image/jpeg");
        assert!(!attachment.data_base64.is_empty());
        assert_eq!(attachment.width, Some(1));
        assert_eq!(attachment.height, Some(1));
    }
}
