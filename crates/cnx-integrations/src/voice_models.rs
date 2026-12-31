use anyhow::{bail, ensure, Context, Result};
use cnx_providers::proxy::{record_candidate_outcome, stream_response_to_staged_file, ProxyConfig};
use flate2::read::DeflateDecoder;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const WHISPER_CPP_RELEASE_TAG: &str = "b5907";
pub const WHISPER_BIN_WIN_X64_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip";
pub const WHISPER_BIN_WIN_X64_SHA256: &str =
    "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b";
pub const WHISPER_BIN_WIN_ARM64_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cpu-arm64.zip";
pub const WHISPER_BIN_WIN_ARM64_SHA256: &str =
    "4e522946827dcbc517d3cd7ee8d6cfe760e8143076924ac8513622694aa3ccfd";

const MAX_EXTRACTED_MEMBER_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WhisperModelPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub filename: &'static str,
    pub download_url: &'static str,
    pub size_hint: &'static str,
    pub sha256: Option<&'static str>,
    pub github_release_fallback_url: Option<&'static str>,
}

pub fn builtin_whisper_presets() -> Vec<WhisperModelPreset> {
    vec![
        WhisperModelPreset {
            id: "tiny",
            label: "ggml-tiny (Fast / 75 MB)",
            filename: "ggml-tiny.bin",
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin",
            size_hint: "75 MB",
            sha256: None,
            github_release_fallback_url: None,
        },
        WhisperModelPreset {
            id: "base-q5_1",
            label: "ggml-base-q5_1 (Balanced / 59 MB)",
            filename: "ggml-base-q5_1.bin",
            download_url:
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
            size_hint: "59 MB",
            sha256: Some("422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898"),
            github_release_fallback_url: Some(
                "https://github.com/vibeunion/codex-native/releases/download/deps-v1/ggml-base-q5_1.bin",
            ),
        },
        WhisperModelPreset {
            id: "base",
            label: "ggml-base (Standard / 142 MB)",
            filename: "ggml-base.bin",
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
            size_hint: "142 MB",
            sha256: None,
            github_release_fallback_url: None,
        },
        WhisperModelPreset {
            id: "small-q5_1",
            label: "ggml-small-q5_1 (Recommended / 181 MB)",
            filename: "ggml-small-q5_1.bin",
            download_url:
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
            size_hint: "181 MB",
            sha256: Some("ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb"),
            github_release_fallback_url: Some(
                "https://github.com/vibeunion/codex-native/releases/download/deps-v2/ggml-small-q5_1.bin",
            ),
        },
    ]
}

pub fn whisper_model_download_candidates(
    preset: &WhisperModelPreset,
    proxy: &ProxyConfig,
) -> Vec<String> {
    let mut out = proxy.huggingface_url_candidates(preset.download_url);
    if let Some(gh_url) = preset.github_release_fallback_url {
        for cand in proxy.github_url_candidates_prioritized(gh_url) {
            if !out.iter().any(|existing| existing == &cand) {
                out.push(cand);
            }
        }
    }
    out
}

pub fn default_whisper_models_dir() -> PathBuf {
    cnx_protocol::paths::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("models")
        .join("whisper")
}

pub fn default_whisper_cli_bin_dir() -> PathBuf {
    cnx_protocol::paths::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("bin")
}

pub fn list_installed_whisper_models(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("bin"))
        })
        .collect();
    paths.sort();
    paths
}

pub async fn download_whisper_model(
    preset_id: &str,
    dest_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let preset = builtin_whisper_presets()
        .into_iter()
        .find(|p| p.id == preset_id)
        .with_context(|| format!("Unknown Whisper preset: {preset_id}"))?;
    let candidates = whisper_model_download_candidates(&preset, proxy);
    download_whisper_model_from_candidates(
        &candidates,
        preset.github_release_fallback_url,
        preset.filename,
        preset.sha256,
        1024 * 1024,
        dest_dir,
        proxy,
    )
    .await
}

pub fn windows_whisper_cli_release_asset(
    is_arm64: bool,
) -> (&'static str, &'static str, &'static str) {
    if is_arm64 {
        (
            WHISPER_BIN_WIN_ARM64_URL,
            WHISPER_BIN_WIN_ARM64_SHA256,
            "whisper-bin-win-cpu-arm64.zip",
        )
    } else {
        (
            WHISPER_BIN_WIN_X64_URL,
            WHISPER_BIN_WIN_X64_SHA256,
            "whisper-bin-x64.zip",
        )
    }
}

pub async fn download_and_install_whisper_cli_windows(
    dest_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let (raw_url, expected_sha256, archive_name) =
        windows_whisper_cli_release_asset(cfg!(target_arch = "aarch64"));
    let candidates = proxy.github_url_candidates_prioritized(raw_url);
    download_and_install_whisper_cli_from_candidates(
        &candidates,
        Some(raw_url),
        archive_name,
        Some(expected_sha256),
        64 * 1024,
        dest_dir,
        proxy,
    )
    .await
}

async fn download_and_install_whisper_cli_from_candidates(
    candidates: &[String],
    github_raw_url: Option<&str>,
    archive_name: &str,
    expected_sha256: Option<&str>,
    min_bytes: u64,
    dest_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let staging_dir = dest_dir.join(".whisper-cli-staging");
    let _ = tokio::fs::remove_dir_all(&staging_dir).await;
    tokio::fs::create_dir_all(&staging_dir).await?;
    let zip_path = download_whisper_model_from_candidates(
        candidates,
        github_raw_url,
        archive_name,
        expected_sha256,
        min_bytes,
        &staging_dir,
        proxy,
    )
    .await?;
    let zip_bytes = tokio::fs::read(&zip_path).await?;
    let dest = dest_dir.to_path_buf();
    let extracted =
        tokio::task::spawn_blocking(move || extract_whisper_cli_bundle_from_zip(&zip_bytes, &dest))
            .await
            .context("whisper-cli extraction task panicked")??;
    let _ = tokio::fs::remove_dir_all(&staging_dir).await;
    Ok(extracted)
}

fn read_le_u16(buf: &[u8], offset: usize) -> Result<u16> {
    let slice = buf
        .get(offset..offset + 2)
        .context("ZIP header truncated (u16)")?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_le_u32(buf: &[u8], offset: usize) -> Result<u32> {
    let slice = buf
        .get(offset..offset + 4)
        .context("ZIP header truncated (u32)")?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn should_extract_whisper_bundle_member(base_name: &str) -> bool {
    let lower = base_name.to_ascii_lowercase();
    lower == "whisper-cli.exe"
        || lower.ends_with(".dll")
        || lower.starts_with("license")
        || lower.starts_with("notice")
}

/// Extracts `whisper-cli.exe` and companion `*.dll` runtime libraries from an
/// official `whisper.cpp` Windows release ZIP into `dest_dir` without relying on
/// external `tar.exe` or PowerShell subprocesses.
pub fn extract_whisper_cli_bundle_from_zip(zip_bytes: &[u8], dest_dir: &Path) -> Result<PathBuf> {
    ensure!(zip_bytes.len() >= 22, "Invalid ZIP archive: file too small");
    let search_floor = zip_bytes.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    for idx in (search_floor..=zip_bytes.len() - 22).rev() {
        if &zip_bytes[idx..idx + 4] == b"PK\x05\x06" {
            let comment_len = read_le_u16(zip_bytes, idx + 20)? as usize;
            if idx + 22 + comment_len <= zip_bytes.len() {
                eocd_pos = Some(idx);
                break;
            }
        }
    }
    let eocd = eocd_pos.context("Invalid ZIP archive: End of Central Directory not found")?;
    let total_entries = read_le_u16(zip_bytes, eocd + 10)? as usize;
    let cd_size = read_le_u32(zip_bytes, eocd + 12)? as usize;
    let cd_offset = read_le_u32(zip_bytes, eocd + 16)? as usize;
    ensure!(
        cd_offset.saturating_add(cd_size) <= eocd,
        "Invalid ZIP archive: central directory out of bounds"
    );

    std::fs::create_dir_all(dest_dir)?;
    let mut pos = cd_offset;
    let mut cli_dest: Option<PathBuf> = None;

    for _ in 0..total_entries {
        ensure!(
            pos + 46 <= zip_bytes.len() && &zip_bytes[pos..pos + 4] == b"PK\x01\x02",
            "Invalid ZIP central directory entry"
        );
        let method = read_le_u16(zip_bytes, pos + 10)?;
        let comp_size = read_le_u32(zip_bytes, pos + 20)? as usize;
        let uncomp_size = read_le_u32(zip_bytes, pos + 24)? as usize;
        let name_len = read_le_u16(zip_bytes, pos + 28)? as usize;
        let extra_len = read_le_u16(zip_bytes, pos + 30)? as usize;
        let comment_len = read_le_u16(zip_bytes, pos + 32)? as usize;
        let local_offset = read_le_u32(zip_bytes, pos + 42)? as usize;

        let name_end = pos + 46 + name_len;
        let raw_name = std::str::from_utf8(
            zip_bytes
                .get(pos + 46..name_end)
                .context("ZIP entry filename out of bounds")?,
        )
        .unwrap_or("");
        pos = name_end + extra_len + comment_len;

        if raw_name.ends_with('/') || raw_name.ends_with('\\') {
            continue;
        }
        let base_name = raw_name.rsplit(['/', '\\']).next().unwrap_or("").trim();
        if base_name.is_empty()
            || base_name.contains("..")
            || !should_extract_whisper_bundle_member(base_name)
        {
            continue;
        }
        ensure!(
            uncomp_size <= MAX_EXTRACTED_MEMBER_BYTES,
            "ZIP member {base_name} exceeds size cap ({uncomp_size} bytes)"
        );

        ensure!(
            local_offset + 30 <= zip_bytes.len()
                && &zip_bytes[local_offset..local_offset + 4] == b"PK\x03\x04",
            "Invalid ZIP local file header for {base_name}"
        );
        let lf_name_len = read_le_u16(zip_bytes, local_offset + 26)? as usize;
        let lf_extra_len = read_le_u16(zip_bytes, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + lf_name_len + lf_extra_len;
        let data_end = data_start.saturating_add(comp_size);
        let payload = zip_bytes
            .get(data_start..data_end)
            .with_context(|| format!("ZIP payload out of bounds for {base_name}"))?;

        let decoded = match method {
            0 => payload.to_vec(),
            8 => {
                let mut decoder = DeflateDecoder::new(payload);
                let mut out = Vec::with_capacity(uncomp_size.min(16 * 1024 * 1024));
                (&mut decoder)
                    .take((MAX_EXTRACTED_MEMBER_BYTES + 1) as u64)
                    .read_to_end(&mut out)
                    .with_context(|| format!("Failed inflating {base_name}"))?;
                ensure!(
                    out.len() <= MAX_EXTRACTED_MEMBER_BYTES,
                    "Inflated {base_name} exceeded size cap"
                );
                out
            }
            other => bail!("Unsupported ZIP compression method {other} for {base_name}"),
        };
        ensure!(
            decoded.len() == uncomp_size,
            "ZIP size mismatch for {base_name}: expected {uncomp_size}, got {}",
            decoded.len()
        );

        let target = dest_dir.join(base_name);
        cnx_protocol::paths::write_atomic_file_secure(&target, &decoded, true)
            .with_context(|| format!("Failed writing {}", target.display()))?;
        if base_name.eq_ignore_ascii_case("whisper-cli.exe") {
            cli_dest = Some(target);
        }
    }

    cli_dest.context("whisper-cli.exe was not found in the downloaded whisper.cpp archive")
}

async fn download_whisper_model_from_candidates(
    candidates: &[String],
    github_raw_url: Option<&str>,
    filename: &str,
    expected_sha256: Option<&str>,
    min_bytes: u64,
    dest_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(dest_dir).await?;
    let client = proxy.build_reqwest_client_with_connect_timeout(300, 10)?;
    let out_path = dest_dir.join(filename);
    let mut errors = Vec::new();

    for url in candidates {
        match client.get(url).send().await {
            Ok(resp) => {
                if !resp.status().is_success() {
                    if let Some(raw_gh) = github_raw_url {
                        record_candidate_outcome(raw_gh, url, false);
                    }
                    errors.push(format!("{url}: HTTP {}", resp.status()));
                    continue;
                }
                if resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"))
                {
                    if let Some(raw_gh) = github_raw_url {
                        record_candidate_outcome(raw_gh, url, false);
                    }
                    errors.push(format!("{url}: returned text/html instead of binary"));
                    continue;
                }
                match stream_response_to_staged_file(
                    resp,
                    dest_dir,
                    filename,
                    min_bytes,
                    2 * 1024 * 1024 * 1024,
                )
                .await
                {
                    Ok(staged) => {
                        if staged.looks_like_html_file() {
                            if let Some(raw_gh) = github_raw_url {
                                record_candidate_outcome(raw_gh, url, false);
                            }
                            errors.push(format!("{url}: downloaded payload is an HTML error page"));
                            continue;
                        }
                        if let Some(expected) = expected_sha256 {
                            if !staged.sha256_hex.eq_ignore_ascii_case(expected) {
                                if let Some(raw_gh) = github_raw_url {
                                    record_candidate_outcome(raw_gh, url, false);
                                }
                                errors.push(format!(
                                    "{url}: SHA-256 mismatch (expected {expected}, got {})",
                                    staged.sha256_hex
                                ));
                                continue;
                            }
                        }
                        staged.commit(&out_path).await?;
                        if let Some(raw_gh) = github_raw_url {
                            record_candidate_outcome(raw_gh, url, true);
                        }
                        return Ok(out_path);
                    }
                    Err(err) => {
                        if let Some(raw_gh) = github_raw_url {
                            record_candidate_outcome(raw_gh, url, false);
                        }
                        errors.push(format!("{url}: {err}"));
                    }
                }
            }
            Err(err) => {
                if let Some(raw_gh) = github_raw_url {
                    record_candidate_outcome(raw_gh, url, false);
                }
                errors.push(format!("{url}: {err}"));
            }
        }
    }

    bail!(
        "Failed to download Whisper asset '{}' from {} endpoint(s): {}",
        filename,
        candidates.len(),
        errors.join(" | ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn presets_and_installed_model_listing_work() {
        let presets = builtin_whisper_presets();
        assert!(presets.iter().any(|p| p.id == "base-q5_1"));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ggml-base-q5_1.bin"), b"dummy").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"ignore").unwrap();
        let found = list_installed_whisper_models(dir.path());
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("ggml-base-q5_1.bin"));

        let base_q5 = presets.into_iter().find(|p| p.id == "base-q5_1").unwrap();
        let proxy = ProxyConfig {
            enable_builtin_gh_mirrors: true,
            ..Default::default()
        };
        let cands = whisper_model_download_candidates(&base_q5, &proxy);
        assert!(cands
            .iter()
            .any(|u| u.ends_with("/releases/download/deps-v1/ggml-base-q5_1.bin")));
        assert!(cands
            .iter()
            .any(|u| u.starts_with("https://hf-mirror.com/")));
        assert!(cands
            .iter()
            .any(|u| u.starts_with("https://gh-proxy.com/https://github.com/")));
    }

    fn build_synthetic_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut cd = Vec::new();
        for (name, data, deflate) in entries {
            let local_offset = buf.len() as u32;
            let (method, comp): (u16, Vec<u8>) = if *deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
                enc.write_all(data).unwrap();
                (8, enc.finish().unwrap())
            } else {
                (0, data.to_vec())
            };
            let name_bytes = name.as_bytes();
            // Local file header
            buf.extend_from_slice(b"PK\x03\x04");
            buf.extend_from_slice(&20u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&method.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u32.to_le_bytes());
            buf.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(name_bytes);
            buf.extend_from_slice(&comp);

            // Central directory entry
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }
        let cd_offset = buf.len() as u32;
        let cd_size = cd.len() as u32;
        buf.extend_from_slice(&cd);
        // EOCD
        buf.extend_from_slice(b"PK\x05\x06");
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        buf.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        buf.extend_from_slice(&cd_size.to_le_bytes());
        buf.extend_from_slice(&cd_offset.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf
    }

    #[test]
    fn extract_whisper_cli_bundle_flattens_release_exe_and_companion_dlls() {
        let zip_bytes = build_synthetic_zip(&[
            ("Release/whisper-cli.exe", b"MZ-whisper-cli-pe", true),
            ("Release/whisper.dll", b"MZ-whisper-dll", true),
            ("Release/ggml-cpu.dll", b"MZ-ggml-cpu-dll", false),
            ("Release/whisper-server.exe", b"MZ-unused-server", true),
        ]);
        let dest = tempfile::tempdir().unwrap();
        let cli_path = extract_whisper_cli_bundle_from_zip(&zip_bytes, dest.path()).unwrap();
        assert_eq!(cli_path, dest.path().join("whisper-cli.exe"));
        assert_eq!(std::fs::read(&cli_path).unwrap(), b"MZ-whisper-cli-pe");
        assert_eq!(
            std::fs::read(dest.path().join("whisper.dll")).unwrap(),
            b"MZ-whisper-dll"
        );
        assert_eq!(
            std::fs::read(dest.path().join("ggml-cpu.dll")).unwrap(),
            b"MZ-ggml-cpu-dll"
        );
        assert!(!dest.path().join("whisper-server.exe").exists());
    }

    async fn serve_model_once(status: &str, content_type: &str, body: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let status = status.to_string();
        let content_type = content_type.to_string();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut raw = Vec::new();
                let mut buf = [0u8; 1024];
                while let Ok(n) = stream.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if raw.windows(4).any(|w| w == b"\r\n\r\n") || raw.len() >= 16384 {
                        break;
                    }
                }
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            }
        });
        format!("http://{addr}/model.bin")
    }

    #[tokio::test]
    async fn whisper_download_falls_back_and_verifies_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let valid_bytes = b"ggml-valid-payload".to_vec();
        let expected_sha = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(&valid_bytes);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let html_ep = serve_model_once(
            "200 OK",
            "application/octet-stream",
            b"<!DOCTYPE html>oops".to_vec(),
        )
        .await;
        let bad_hash_ep = serve_model_once(
            "200 OK",
            "application/octet-stream",
            b"wrong-bytes".to_vec(),
        )
        .await;
        let good_ep =
            serve_model_once("200 OK", "application/octet-stream", valid_bytes.clone()).await;

        let out = download_whisper_model_from_candidates(
            &[html_ep, bad_hash_ep, good_ep],
            None,
            "ggml-base-q5_1.bin",
            Some(&expected_sha),
            1,
            dir.path(),
            &ProxyConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(out).unwrap(), valid_bytes);
    }

    #[tokio::test]
    async fn whisper_cli_download_verifies_sha256_and_extracts_dlls() {
        let dir = tempfile::tempdir().unwrap();
        let zip_bytes = build_synthetic_zip(&[
            ("Release/whisper-cli.exe", b"MZ-cli", true),
            ("Release/whisper.dll", b"MZ-dll", true),
        ]);
        let expected_sha = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(&zip_bytes);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let ep = serve_model_once("200 OK", "application/zip", zip_bytes).await;
        let cli = download_and_install_whisper_cli_from_candidates(
            &[ep],
            None,
            "whisper-bin-x64.zip",
            Some(&expected_sha),
            1,
            dir.path(),
            &ProxyConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(cli).unwrap(), b"MZ-cli");
        assert_eq!(
            std::fs::read(dir.path().join("whisper.dll")).unwrap(),
            b"MZ-dll"
        );
        assert!(!dir.path().join(".whisper-cli-staging").exists());
    }
}
