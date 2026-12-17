//! Bundled `codex-harness` payload extraction.
//!
//! Release packages ship a zstd-compressed `codex-harness` archive beside the
//! application (or under `Contents/Resources/bin` on macOS). On startup the app
//! decompresses it into `~/.codex-native/bin/`, where the IDE bridge extension
//! and external hosts look for the harness binary.
//!
//! Compiled ONLY when `feature = "codex-harness"` is enabled. Domestic-platform
//! (`cnx-only`) builds neither compile this module nor package the payload.

use anyhow::{Context, Result};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

pub const BUNDLED_HARNESS_ARCHIVE_NAME: &str = "codex-harness.zst";

pub const fn harness_executable_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "codex-harness.exe"
    } else {
        "codex-harness"
    }
}

/// Managed harness destination: `~/.codex-native/bin/codex-harness[.exe]`.
pub fn managed_harness_binary_path() -> Option<PathBuf> {
    cnx_protocol::paths::user_home_dir().map(|home| {
        home.join(".codex-native")
            .join("bin")
            .join(harness_executable_name())
    })
}

/// Candidate locations for the compressed harness payload relative to the app
/// executable.
pub fn bundled_harness_archive_candidates_for_exe(exe_path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(exe_dir) = exe_path.parent() {
        out.push(exe_dir.join(BUNDLED_HARNESS_ARCHIVE_NAME));
        out.push(exe_dir.join("bin").join(BUNDLED_HARNESS_ARCHIVE_NAME));
        out.push(
            exe_dir
                .join("Resources")
                .join("bin")
                .join(BUNDLED_HARNESS_ARCHIVE_NAME),
        );
        out.push(exe_dir.join("Resources").join(BUNDLED_HARNESS_ARCHIVE_NAME));
        #[cfg(target_os = "macos")]
        if let Some(contents_dir) = exe_dir.parent() {
            let res_dir = contents_dir.join("Resources");
            out.push(res_dir.join("bin").join(BUNDLED_HARNESS_ARCHIVE_NAME));
            out.push(res_dir.join(BUNDLED_HARNESS_ARCHIVE_NAME));
        }
    }
    out
}

pub fn bundled_harness_archive_path_for_exe(exe_path: &Path) -> Option<PathBuf> {
    bundled_harness_archive_candidates_for_exe(exe_path)
        .into_iter()
        .find(|path| path.is_file())
}

/// Extracts the bundled `codex-harness` payload when present and out of date.
///
/// Returns `Ok(None)` for source builds without a bundled payload. Existing
/// extracted binaries are reused when the embedded app version and archive
/// size match, and stale binaries are replaced atomically.
pub fn ensure_bundled_codex_harness_installed() -> Result<Option<PathBuf>> {
    let Some(target) = managed_harness_binary_path() else {
        return Ok(None);
    };
    let Ok(current_exe) = std::env::current_exe() else {
        return Ok(None);
    };
    let Some(archive) = bundled_harness_archive_path_for_exe(&current_exe) else {
        return Ok(target.is_file().then_some(target));
    };
    let marker = target
        .parent()
        .map(|dir| dir.join(".codex-harness.version"))
        .unwrap_or_else(|| target.with_extension("version"));
    ensure_bundled_codex_harness_installed_from(
        &archive,
        &target,
        &marker,
        env!("CARGO_PKG_VERSION"),
    )
    .map(Some)
}

fn ensure_bundled_codex_harness_installed_from(
    archive: &Path,
    target: &Path,
    marker: &Path,
    app_version: &str,
) -> Result<PathBuf> {
    let archive_len = fs::metadata(archive)
        .with_context(|| {
            format!(
                "Failed to inspect bundled harness archive {}",
                archive.display()
            )
        })?
        .len();
    let stamp = format!("{app_version}:{archive_len}");
    if target.is_file() && fs::read_to_string(marker).ok().as_deref() == Some(stamp.as_str()) {
        return Ok(target.to_path_buf());
    }

    let bin_dir = target
        .parent()
        .context("Managed harness target has no parent directory")?;
    fs::create_dir_all(bin_dir)
        .with_context(|| format!("Failed to create harness directory {}", bin_dir.display()))?;
    let tmp = bin_dir.join(format!(
        ".{}.{}.tmp",
        harness_executable_name(),
        std::process::id()
    ));
    let _ = fs::remove_file(&tmp);

    let decode_result = (|| -> Result<()> {
        let input = File::open(archive).with_context(|| {
            format!(
                "Failed to open bundled harness archive {}",
                archive.display()
            )
        })?;
        let mut decoder = zstd::stream::read::Decoder::new(input)
            .context("Failed to initialize zstd decoder for bundled harness")?;
        let output = File::create(&tmp).with_context(|| {
            format!("Failed to create temporary harness file {}", tmp.display())
        })?;
        let mut writer = BufWriter::new(output);
        io::copy(&mut decoder, &mut writer)
            .context("Failed to decompress bundled codex-harness payload")?;
        writer
            .flush()
            .context("Failed to flush decompressed harness")?;
        drop(writer);
        Ok(())
    })();

    if let Err(err) = decode_result {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("Failed to mark {} executable", tmp.display()))?;
    }

    if cfg!(target_os = "windows") && target.exists() {
        let _ = fs::remove_file(target);
    }
    if let Err(err) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(err).with_context(|| {
            format!(
                "Failed to finalize bundled codex-harness at {}",
                target.display()
            )
        });
    }
    fs::write(marker, stamp).with_context(|| {
        format!(
            "Failed to write harness version marker {}",
            marker.display()
        )
    })?;
    Ok(target.to_path_buf())
}

#[cfg(test)]
fn compress_bytes_for_test(payload: &[u8]) -> Vec<u8> {
    zstd::stream::encode_all(payload, 3).expect("zstd encode test payload")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_bundled_harness_and_refreshes_on_version_change() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join(BUNDLED_HARNESS_ARCHIVE_NAME);
        let target = temp.path().join("bin").join(harness_executable_name());
        let marker = temp.path().join("bin").join(".codex-harness.version");

        fs::write(&archive, compress_bytes_for_test(b"harness-v1")).unwrap();
        let path =
            ensure_bundled_codex_harness_installed_from(&archive, &target, &marker, "0.4.19")
                .unwrap();
        assert_eq!(path, target);
        assert_eq!(fs::read(&target).unwrap(), b"harness-v1");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }

        // Same version and archive size keep the already extracted binary.
        fs::write(&target, b"edited-local").unwrap();
        ensure_bundled_codex_harness_installed_from(&archive, &target, &marker, "0.4.19").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"edited-local");

        // A new app version refresh replaces stale extracted content.
        fs::write(&archive, compress_bytes_for_test(b"harness-v2-longer")).unwrap();
        ensure_bundled_codex_harness_installed_from(&archive, &target, &marker, "0.4.19").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"harness-v2-longer");
    }

    #[test]
    fn rejects_corrupt_archive_without_leaving_temp_file() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join(BUNDLED_HARNESS_ARCHIVE_NAME);
        let target = temp.path().join("bin").join(harness_executable_name());
        let marker = temp.path().join("bin").join(".codex-harness.version");
        fs::write(&archive, b"not-zstd").unwrap();
        let err = ensure_bundled_codex_harness_installed_from(&archive, &target, &marker, "0.4.19")
            .unwrap_err();
        assert!(format!("{err:#}").contains("decompress"));
        assert!(!target.exists());
        let leftover: Vec<_> = fs::read_dir(target.parent().unwrap())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover.is_empty());
    }

    #[test]
    fn archive_candidates_cover_install_dir_and_macos_resources() {
        let candidates =
            bundled_harness_archive_candidates_for_exe(Path::new("/tmp/App/Contents/MacOS/app"));
        assert!(candidates.contains(&PathBuf::from("/tmp/App/Contents/MacOS/codex-harness.zst")));
        #[cfg(target_os = "macos")]
        assert!(candidates.contains(&PathBuf::from(
            "/tmp/App/Contents/Resources/bin/codex-harness.zst"
        )));
    }
}
