use anyhow::{bail, Context, Result};
use cnx_providers::proxy::{
    read_response_text_bounded, stream_response_to_staged_file, ProxyConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub release_notes: String,
    pub published_at: String,
    pub matched_asset: Option<ReleaseAsset>,
    pub checksum_asset: Option<ReleaseAsset>,
}

fn normalize_semver(raw: &str) -> Option<(u64, u64, u64, String)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, pre) = trimmed
        .split_once('-')
        .map_or((trimmed, ""), |(c, p)| (c, p));
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, pre.to_string()))
}

/// Compare two version strings; returns `true` when `latest` is strictly newer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some(cur), Some(lat)) = (normalize_semver(current), normalize_semver(latest)) else {
        return false;
    };
    if (lat.0, lat.1, lat.2) != (cur.0, cur.1, cur.2) {
        return (lat.0, lat.1, lat.2) > (cur.0, cur.1, cur.2);
    }
    // Same numeric triple: stable (empty prerelease) > prerelease.
    match (cur.3.is_empty(), lat.3.is_empty()) {
        (false, true) => true,
        (true, false) => false,
        (false, false) => lat.3 > cur.3,
        (true, true) => false,
    }
}

pub fn select_platform_asset(
    assets: &[ReleaseAsset],
    os: &str,
    arch: &str,
) -> Option<ReleaseAsset> {
    let os_l = os.to_ascii_lowercase();
    let arch_aliases: &[&str] = match arch.to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" => &["arm64", "aarch64", "universal"],
        "x86_64" | "amd64" => &["x86_64", "x64", "amd64", "universal"],
        _ => &[arch],
    };

    let mut best: Option<(usize, &ReleaseAsset)> = None;
    for asset in assets {
        let name = asset.name.to_ascii_lowercase();
        if name.contains("sha256") || name.contains("checksum") || name.ends_with(".sig") {
            continue;
        }
        let os_ok = match os_l.as_str() {
            "macos" => {
                name.contains("darwin")
                    || name.contains("macos")
                    || name.contains("apple")
                    || name.ends_with(".dmg")
            }
            "windows" => {
                name.contains("windows")
                    || name.contains("win64")
                    || name.ends_with(".msi")
                    || name.ends_with(".exe")
            }
            "linux" => {
                name.contains("linux") || name.ends_with(".appimage") || name.ends_with(".deb")
            }
            _ => false,
        };
        if !os_ok {
            continue;
        }
        let arch_score = if arch_aliases.iter().any(|a| name.contains(a)) {
            100usize
        } else {
            0usize
        };
        let ext_score =
            if name.ends_with(".dmg") || name.ends_with(".msi") || name.ends_with(".appimage") {
                30usize
            } else if name.ends_with(".tar.gz") || name.ends_with(".zip") || name.ends_with(".deb")
            {
                20usize
            } else {
                10usize
            };
        let score = arch_score + ext_score;
        if best.is_none_or(|(b, _)| score > b) {
            best = Some((score, asset));
        }
    }
    best.map(|(_, a)| a.clone())
}

pub fn parse_sha256_manifest(manifest: &str, filename: &str) -> Option<String> {
    let target = filename.trim();
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Standard `<hex>  <filename>` or `<hex> *<filename>`
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let rest = parts.next().unwrap_or("").trim_start_matches('*');
        if (rest == target || rest.ends_with(&format!("/{target}")))
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn default_updates_download_dir() -> PathBuf {
    cnx_protocol::paths::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("updates")
}

pub async fn check_github_release(
    repo: &str,
    current_version: &str,
    proxy: &ProxyConfig,
) -> Result<UpdateCheckResult> {
    let repo_clean = repo.trim().trim_matches('/');
    let mut parts = repo_clean.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        bail!("GitHub repository must be in 'owner/repo' format");
    };
    let valid_seg = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    anyhow::ensure!(
        valid_seg(owner) && valid_seg(name),
        "Invalid GitHub repository owner/name: '{repo_clean}'"
    );
    let api_base = proxy.github_api_base();
    let url = format!("{api_base}/repos/{repo_clean}/releases/latest");
    let client = proxy.build_reqwest_client(20)?;
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .with_context(|| format!("Failed to check GitHub Releases at {url}"))?;
    let status = resp.status();
    let text = read_response_text_bounded(resp, 512 * 1024)
        .await
        .unwrap_or_default();
    if !status.is_success() {
        bail!(
            "GitHub Releases check returned {status}: {}",
            text.chars().take(240).collect::<String>()
        );
    }
    let json: Value = serde_json::from_str(&text).context("Invalid GitHub Release JSON")?;
    let latest_tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("0.0.0")
        .to_string();
    let release_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let release_notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(2000)
        .collect();
    let published_at = json
        .get("published_at")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let assets: Vec<ReleaseAsset> = json
        .get("assets")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(ReleaseAsset {
                        name: item.get("name")?.as_str()?.to_string(),
                        download_url: item.get("browser_download_url")?.as_str()?.to_string(),
                        size: item.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let matched_asset =
        select_platform_asset(&assets, std::env::consts::OS, std::env::consts::ARCH);
    let checksum_asset = assets
        .iter()
        .find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.contains("sha256") || l.contains("checksum")
        })
        .cloned();

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        has_update: is_newer_version(current_version, &latest_tag),
        latest_version: latest_tag,
        release_url,
        release_notes,
        published_at,
        matched_asset,
        checksum_asset,
    })
}

pub async fn download_release_asset(
    asset: &ReleaseAsset,
    checksum_asset: Option<&ReleaseAsset>,
    dest_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let cs_asset = checksum_asset
        .context("Refusing unverified release download: checksum manifest asset is missing")?;
    let allow_http_loopback_test = cfg!(test)
        && (asset.download_url.starts_with("http://127.0.0.1:")
            || asset.download_url.starts_with("http://[::1]:"));
    anyhow::ensure!(
        asset.download_url.starts_with("https://") || allow_http_loopback_test,
        "Release asset URL must use https://"
    );
    anyhow::ensure!(
        cs_asset.download_url.starts_with("https://") || allow_http_loopback_test,
        "Release checksum manifest URL must use https://"
    );

    tokio::fs::create_dir_all(dest_dir).await?;
    let client = proxy.build_reqwest_client(300)?;
    let url = proxy.rewrite_github_url(&asset.download_url);
    let resp = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("Failed to download release asset {url}"))?;
    if !resp.status().is_success() {
        bail!("Release asset download returned HTTP {}", resp.status());
    }
    let safe_name = Path::new(&asset.name)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "codex-native-update.bin".into());
    let staged =
        stream_response_to_staged_file(resp, dest_dir, &safe_name, 1, 1024 * 1024 * 1024).await?;

    let cs_url = proxy.rewrite_github_url(&cs_asset.download_url);
    let cs_resp = client
        .get(&cs_url)
        .send()
        .await
        .with_context(|| format!("Failed to fetch SHA-256 checksum manifest {cs_url}"))?;
    if !cs_resp.status().is_success() {
        bail!(
            "SHA-256 checksum manifest download returned HTTP {}",
            cs_resp.status()
        );
    }
    let manifest = read_response_text_bounded(cs_resp, 128 * 1024)
        .await
        .context("Failed to read SHA-256 checksum manifest")?;
    let expected_hex = parse_sha256_manifest(&manifest, &asset.name).with_context(|| {
        format!(
            "Checksum manifest did not contain an entry for '{}'",
            asset.name
        )
    })?;
    anyhow::ensure!(
        staged.sha256_hex.eq_ignore_ascii_case(&expected_hex),
        "SHA-256 verification failed for {}: expected {expected_hex}, got {}",
        asset.name,
        staged.sha256_hex
    );

    let out_path = dest_dir.join(safe_name);
    staged.commit(&out_path).await?;
    Ok(out_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_and_asset_matching_work() {
        assert!(is_newer_version("0.2.0", "v0.2.1"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer_version("0.3.0", "v0.2.9"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));

        let assets = vec![
            ReleaseAsset {
                name: "codex-native-linux-x86_64.AppImage".into(),
                download_url: "https://example.com/linux".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "codex-native-macos-arm64.dmg".into(),
                download_url: "https://example.com/mac-arm64".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "SHA256SUMS.txt".into(),
                download_url: "https://example.com/sums".into(),
                size: 10,
            },
        ];
        let picked = select_platform_asset(&assets, "macos", "aarch64").unwrap();
        assert_eq!(picked.name, "codex-native-macos-arm64.dmg");

        let manifest = "a".repeat(64) + "  codex-native-macos-arm64.dmg\n";
        assert_eq!(
            parse_sha256_manifest(&manifest, "codex-native-macos-arm64.dmg"),
            Some("a".repeat(64))
        );
    }

    #[tokio::test]
    async fn download_release_asset_fails_closed_without_checksum() {
        let dir = tempfile::tempdir().unwrap();
        let asset = ReleaseAsset {
            name: "codex-native.bin".into(),
            download_url: "https://example.com/codex-native.bin".into(),
            size: 3,
        };
        let err = download_release_asset(&asset, None, dir.path(), &ProxyConfig::default())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("checksum"));
        assert!(!dir.path().join("codex-native.bin").exists());
    }
}
