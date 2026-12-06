use anyhow::{bail, Context, Result};
use cnx_providers::proxy::{stream_response_to_staged_file, ProxyConfig};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WhisperModelPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub filename: &'static str,
    pub download_url: &'static str,
    pub size_hint: &'static str,
}

pub fn builtin_whisper_presets() -> Vec<WhisperModelPreset> {
    vec![
        WhisperModelPreset {
            id: "tiny",
            label: "ggml-tiny (Fast / 75 MB)",
            filename: "ggml-tiny.bin",
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin",
            size_hint: "75 MB",
        },
        WhisperModelPreset {
            id: "base-q5_1",
            label: "ggml-base-q5_1 (Balanced / 59 MB)",
            filename: "ggml-base-q5_1.bin",
            download_url:
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
            size_hint: "59 MB",
        },
        WhisperModelPreset {
            id: "base",
            label: "ggml-base (Standard / 142 MB)",
            filename: "ggml-base.bin",
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
            size_hint: "142 MB",
        },
        WhisperModelPreset {
            id: "small-q5_1",
            label: "ggml-small-q5_1 (Accurate / 181 MB)",
            filename: "ggml-small-q5_1.bin",
            download_url:
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
            size_hint: "181 MB",
        },
    ]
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
    tokio::fs::create_dir_all(dest_dir).await?;
    let client = proxy.build_reqwest_client(300)?;
    let url = proxy.rewrite_github_url(preset.download_url);
    let resp = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("Failed to download Whisper model from {url}"))?;
    if !resp.status().is_success() {
        bail!("Whisper model download returned HTTP {}", resp.status());
    }
    let out_path = dest_dir.join(preset.filename);
    let staged = stream_response_to_staged_file(
        resp,
        dest_dir,
        preset.filename,
        1025,
        2 * 1024 * 1024 * 1024,
    )
    .await?;
    staged.commit(&out_path).await?;
    Ok(out_path)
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
    }
}
