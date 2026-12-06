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

struct SnipDirGuard(std::path::PathBuf);

impl Drop for SnipDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Captures an interactive desktop region screenshot and returns `Ok(None)` if the user cancelled.
pub fn capture_region_screenshot() -> Result<Option<ImageAttachment>> {
    const MAX_SCREENSHOT_BYTES: usize = 32 * 1024 * 1024;
    let snip_dir = crate::desktop_state::state_root()
        .join("snips")
        .join(format!("snip-{}", crate::desktop_state::new_id()));
    std::fs::create_dir_all(&snip_dir).context("Failed to create private screenshot directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&snip_dir, std::fs::Permissions::from_mode(0o700))
            .context("Failed to restrict permissions on screenshot directory")?;
    }
    let _cleanup_guard = SnipDirGuard(snip_dir.clone());
    let tmp_path = snip_dir.join("capture.png");

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("screencapture");
        cmd.args(["-i", "-x"]).arg(&tmp_path);
        let out = crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "screencapture",
            std::time::Duration::from_secs(120),
            64 * 1024,
        )
        .context("Failed to run macOS screencapture")?;
        if std::fs::symlink_metadata(&tmp_path)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let bytes = crate::execution::read_file_bytes_bounded(&tmp_path, MAX_SCREENSHOT_BYTES)
            .context("Failed to read captured screenshot")?;
        if !out.status.success() || bytes.is_empty() {
            return Ok(None);
        }
        Ok(Some(encode_screenshot_bytes(&bytes)?))
    }

    #[cfg(target_os = "linux")]
    {
        let mut cmd = std::process::Command::new("gnome-screenshot");
        cmd.arg("-a").arg("-f").arg(&tmp_path);
        let out = match crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "gnome-screenshot",
            std::time::Duration::from_secs(120),
            64 * 1024,
        ) {
            Ok(o) => o,
            Err(_) => {
                let mut import_cmd = std::process::Command::new("import");
                import_cmd.arg(&tmp_path);
                crate::file_browser::run_std_command_bounded(
                    &mut import_cmd,
                    "import",
                    std::time::Duration::from_secs(120),
                    64 * 1024,
                )
                .context("Failed to launch region screenshot utility (gnome-screenshot / import)")?
            }
        };
        if std::fs::symlink_metadata(&tmp_path)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let bytes = crate::execution::read_file_bytes_bounded(&tmp_path, MAX_SCREENSHOT_BYTES)?;
        if !out.status.success() || bytes.is_empty() {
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
