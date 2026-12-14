use anyhow::{bail, Context, Result};
use cnx_providers::proxy::{record_candidate_outcome, stream_response_to_staged_file, ProxyConfig};
use std::path::{Path, PathBuf};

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
            label: "ggml-small-q5_1 (Accurate / 181 MB)",
            filename: "ggml-small-q5_1.bin",
            download_url:
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
            size_hint: "181 MB",
            sha256: None,
            github_release_fallback_url: None,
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
                    errors.push(format!("{url}: returned text/html instead of model binary"));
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
        "Failed to download Whisper model '{}' from {} endpoint(s): {}",
        filename,
        candidates.len(),
        errors.join(" | ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
