use anyhow::{bail, Context, Result};
use cnx_providers::proxy::{
    looks_like_html_error_page, read_response_text_bounded, record_candidate_outcome,
    stream_response_to_staged_file, ProxyConfig,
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

fn is_companion_or_metadata_asset(name_lower: &str) -> bool {
    name_lower == "latest.json"
        || name_lower.starts_with("coreutils")
        || name_lower.starts_with("ggml-")
        || name_lower.starts_with("whisper")
        || name_lower.starts_with("office-cli")
        || name_lower.starts_with("calc-cli")
        || name_lower.starts_with("cnx-openxml")
}

pub fn select_checksum_asset(
    assets: &[ReleaseAsset],
    matched_asset: Option<&ReleaseAsset>,
) -> Option<ReleaseAsset> {
    if let Some(manifest) = assets.iter().find(|a| {
        let l = a.name.to_ascii_lowercase();
        matches!(
            l.as_str(),
            "sha256sums" | "sha256sums.txt" | "checksums.txt" | "checksums" | "sha256sum.txt"
        )
    }) {
        return Some(manifest.clone());
    }

    if let Some(target) = matched_asset {
        let exact_sidecar = format!("{}.sha256", target.name.to_ascii_lowercase());
        if let Some(sidecar) = assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase() == exact_sidecar)
        {
            return Some(sidecar.clone());
        }
    }

    let foreign_sidecar_suffixes = [
        ".exe.sha256",
        ".dmg.sha256",
        ".zip.sha256",
        ".msi.sha256",
        ".bin.sha256",
        ".tar.gz.sha256",
        ".appimage.sha256",
        ".deb.sha256",
    ];
    assets
        .iter()
        .find(|a| {
            let l = a.name.to_ascii_lowercase();
            (l.contains("sha256") || l.contains("checksum"))
                && !foreign_sidecar_suffixes.iter().any(|sfx| l.ends_with(sfx))
        })
        .cloned()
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
        if name.contains("sha256")
            || name.contains("checksum")
            || name.ends_with(".sig")
            || is_companion_or_metadata_asset(&name)
        {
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

fn is_valid_release_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        && tag.chars().any(|c| c.is_ascii_digit())
}

pub fn parse_release_tag_from_redirect_or_html(
    location_or_url: &str,
    html: Option<&str>,
    repo_clean: &str,
) -> Option<String> {
    let needle = format!("/{repo_clean}/releases/tag/");
    let extract_after = |haystack: &str, pat: &str| -> Option<String> {
        let idx = haystack.find(pat)?;
        let rest = &haystack[idx + pat.len()..];
        let tag: String = rest
            .chars()
            .take_while(|c| {
                !matches!(
                    c,
                    '?' | '#' | '/' | '"' | '\'' | '<' | '>' | ' ' | '\r' | '\n' | '\t'
                )
            })
            .collect();
        is_valid_release_tag(&tag).then_some(tag)
    };

    if let Some(tag) = extract_after(location_or_url, &needle)
        .or_else(|| extract_after(location_or_url, "/releases/tag/"))
    {
        return Some(tag);
    }
    if let Some(body) = html {
        return extract_after(body, &needle);
    }
    None
}

pub fn parse_expanded_assets_html(html: &str, repo_clean: &str, tag: &str) -> Vec<ReleaseAsset> {
    let prefix = format!("/{repo_clean}/releases/download/{tag}/");
    let mut seen = std::collections::HashSet::new();
    let mut assets = Vec::new();
    let mut rest = html;
    while let Some(idx) = rest.find(&prefix) {
        let after = &rest[idx + prefix.len()..];
        let raw_name: String = after
            .chars()
            .take_while(|c| {
                !matches!(
                    c,
                    '"' | '\'' | '?' | '#' | '<' | '>' | ' ' | '\r' | '\n' | '\t'
                )
            })
            .collect();
        if !raw_name.is_empty()
            && !raw_name.contains('/')
            && !raw_name.contains("..")
            && seen.insert(raw_name.clone())
        {
            assets.push(ReleaseAsset {
                download_url: format!(
                    "https://github.com/{repo_clean}/releases/download/{tag}/{raw_name}"
                ),
                name: raw_name,
                size: 0,
            });
        }
        rest = &after[after.len().min(1)..];
    }
    assets
}

fn parse_release_json(text: &str, current_version: &str) -> Result<UpdateCheckResult> {
    let json: Value = serde_json::from_str(text).context("Invalid GitHub Release JSON")?;
    let latest_tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .context("Release JSON missing tag_name")?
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
    let checksum_asset = select_checksum_asset(&assets, matched_asset.as_ref());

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

fn synthesize_default_assets(repo_clean: &str, tag: &str) -> Vec<ReleaseAsset> {
    let configured_repo = cnx_protocol::AppIdentity::github_repo();
    let slug = if repo_clean.eq_ignore_ascii_case(&configured_repo) {
        cnx_protocol::AppIdentity::compiled_slug()
    } else if repo_clean.eq_ignore_ascii_case("vibeunion/codex-native") {
        "codex-native".to_string()
    } else {
        return Vec::new();
    };
    [
        format!("{slug}-macos-arm64.dmg"),
        format!("{slug}-windows-x64-setup.exe"),
        format!("{slug}-windows-x64.zip"),
        "SHA256SUMS".to_string(),
    ]
    .into_iter()
    .map(|name| ReleaseAsset {
        download_url: format!("https://github.com/{repo_clean}/releases/download/{tag}/{name}"),
        name,
        size: 0,
    })
    .collect()
}

async fn try_check_via_api(
    repo_clean: &str,
    current_version: &str,
    proxy: &ProxyConfig,
) -> Result<UpdateCheckResult> {
    let api_base = proxy.github_api_base();
    let url = format!("{api_base}/repos/{repo_clean}/releases/latest");
    let client = proxy.build_reqwest_client_with_connect_timeout(12, 5)?;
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
            "GitHub Releases API returned {status}: {}",
            text.chars().take(240).collect::<String>()
        );
    }
    parse_release_json(&text, current_version)
}

async fn try_check_via_static_manifest(
    repo_clean: &str,
    current_version: &str,
    proxy: &ProxyConfig,
) -> Result<UpdateCheckResult> {
    let manifest_urls = [
        format!("https://github.com/{repo_clean}/releases/latest/download/latest.json"),
        format!("https://raw.githubusercontent.com/{repo_clean}/main/latest.json"),
    ];
    let client = proxy.build_reqwest_client_with_connect_timeout(12, 5)?;
    let mut errors = Vec::new();
    for raw_url in manifest_urls {
        for candidate in proxy.github_url_candidates_prioritized(&raw_url) {
            match client
                .get(&candidate)
                .header("Accept", "application/json")
                .send()
                .await
            {
                Ok(resp) => {
                    let status = resp.status();
                    let body = read_response_text_bounded(resp, 512 * 1024)
                        .await
                        .unwrap_or_default();
                    if !status.is_success() {
                        record_candidate_outcome(&raw_url, &candidate, false);
                        errors.push(format!("{candidate}: HTTP {status}"));
                        continue;
                    }
                    if looks_like_html_error_page(&body) {
                        record_candidate_outcome(&raw_url, &candidate, false);
                        errors.push(format!("{candidate}: returned HTML instead of latest.json"));
                        continue;
                    }
                    match parse_release_json(&body, current_version) {
                        Ok(parsed) => {
                            record_candidate_outcome(&raw_url, &candidate, true);
                            return Ok(parsed);
                        }
                        Err(err) => {
                            errors.push(format!("{candidate}: {err}"));
                        }
                    }
                }
                Err(err) => {
                    record_candidate_outcome(&raw_url, &candidate, false);
                    errors.push(format!("{candidate}: {err}"));
                }
            }
        }
    }
    bail!("Static latest.json check failed: {}", errors.join(" | "))
}

async fn try_check_via_releases_html(
    repo_clean: &str,
    current_version: &str,
    proxy: &ProxyConfig,
) -> Result<UpdateCheckResult> {
    let raw_latest = format!("https://github.com/{repo_clean}/releases/latest");
    let client = proxy.build_reqwest_client_with_connect_timeout(12, 5)?;
    let mut errors = Vec::new();
    let mut resolved_tag: Option<String> = None;

    for candidate in proxy.github_url_candidates_prioritized(&raw_latest) {
        match client.get(&candidate).send().await {
            Ok(resp) => {
                let status = resp.status();
                let final_url = resp.url().to_string();
                let body = read_response_text_bounded(resp, 512 * 1024)
                    .await
                    .unwrap_or_default();
                if !status.is_success() && !status.is_redirection() {
                    record_candidate_outcome(&raw_latest, &candidate, false);
                    errors.push(format!("{candidate}: HTTP {status}"));
                    continue;
                }
                if let Some(tag) =
                    parse_release_tag_from_redirect_or_html(&final_url, Some(&body), repo_clean)
                {
                    record_candidate_outcome(&raw_latest, &candidate, true);
                    resolved_tag = Some(tag);
                    break;
                }
                errors.push(format!(
                    "{candidate}: could not find /releases/tag/ in response"
                ));
            }
            Err(err) => {
                record_candidate_outcome(&raw_latest, &candidate, false);
                errors.push(format!("{candidate}: {err}"));
            }
        }
    }

    let tag = resolved_tag.ok_or_else(|| {
        anyhow::anyhow!(
            "GitHub releases HTML tag check failed: {}",
            errors.join(" | ")
        )
    })?;

    let raw_expanded = format!("https://github.com/{repo_clean}/releases/expanded_assets/{tag}");
    let mut assets = Vec::new();
    for candidate in proxy.github_url_candidates_prioritized(&raw_expanded) {
        if let Ok(resp) = client.get(&candidate).send().await {
            if resp.status().is_success() {
                if let Ok(body) = read_response_text_bounded(resp, 512 * 1024).await {
                    let parsed = parse_expanded_assets_html(&body, repo_clean, &tag);
                    if !parsed.is_empty() {
                        record_candidate_outcome(&raw_expanded, &candidate, true);
                        assets = parsed;
                        break;
                    }
                }
            }
        }
    }
    if assets.is_empty() {
        assets = synthesize_default_assets(repo_clean, &tag);
    }

    let matched_asset =
        select_platform_asset(&assets, std::env::consts::OS, std::env::consts::ARCH);
    let checksum_asset = select_checksum_asset(&assets, matched_asset.as_ref());

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        has_update: is_newer_version(current_version, &tag),
        release_url: format!("https://github.com/{repo_clean}/releases/tag/{tag}"),
        latest_version: tag,
        release_notes: String::new(),
        published_at: String::new(),
        matched_asset,
        checksum_asset,
    })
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

    let prefer_mirror_path = proxy.github_api_proxy.trim().is_empty()
        && (!proxy.gh_clone_proxy.trim().is_empty()
            || (proxy.enable_builtin_gh_mirrors
                && cnx_providers::proxy::is_github_direct_marked_unreachable()));

    let mut errors = Vec::new();
    if prefer_mirror_path {
        match try_check_via_static_manifest(repo_clean, current_version, proxy).await {
            Ok(res) => return Ok(res),
            Err(err) => errors.push(err.to_string()),
        }
        match try_check_via_releases_html(repo_clean, current_version, proxy).await {
            Ok(res) => return Ok(res),
            Err(err) => errors.push(err.to_string()),
        }
        match try_check_via_api(repo_clean, current_version, proxy).await {
            Ok(res) => return Ok(res),
            Err(err) => errors.push(err.to_string()),
        }
    } else {
        match try_check_via_api(repo_clean, current_version, proxy).await {
            Ok(res) => return Ok(res),
            Err(err) => errors.push(err.to_string()),
        }
        match try_check_via_static_manifest(repo_clean, current_version, proxy).await {
            Ok(res) => return Ok(res),
            Err(err) => errors.push(err.to_string()),
        }
        match try_check_via_releases_html(repo_clean, current_version, proxy).await {
            Ok(res) => return Ok(res),
            Err(err) => errors.push(err.to_string()),
        }
    }

    bail!("All update check methods failed: {}", errors.join(" | "))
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

    let asset_candidates = proxy.github_url_candidates_prioritized(&asset.download_url);
    let cs_candidates = proxy.github_url_candidates_prioritized(&cs_asset.download_url);
    download_release_asset_from_candidates(
        asset,
        &asset_candidates,
        &cs_asset.download_url,
        &cs_candidates,
        dest_dir,
        proxy,
    )
    .await
}

async fn download_release_asset_from_candidates(
    asset: &ReleaseAsset,
    asset_candidates: &[String],
    cs_raw_url: &str,
    cs_candidates: &[String],
    dest_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(dest_dir).await?;
    let client = proxy.build_reqwest_client_with_connect_timeout(300, 10)?;

    let mut cs_errors = Vec::new();
    let mut expected_hex: Option<String> = None;
    for cs_url in cs_candidates {
        match client.get(cs_url).send().await {
            Ok(cs_resp) => {
                if !cs_resp.status().is_success() {
                    record_candidate_outcome(cs_raw_url, cs_url, false);
                    cs_errors.push(format!("{cs_url}: HTTP {}", cs_resp.status()));
                    continue;
                }
                match read_response_text_bounded(cs_resp, 128 * 1024).await {
                    Ok(manifest) => {
                        if looks_like_html_error_page(&manifest) {
                            record_candidate_outcome(cs_raw_url, cs_url, false);
                            cs_errors.push(format!("{cs_url}: returned HTML error page"));
                            continue;
                        }
                        if let Some(hex) = parse_sha256_manifest(&manifest, &asset.name) {
                            record_candidate_outcome(cs_raw_url, cs_url, true);
                            expected_hex = Some(hex);
                            break;
                        }
                        cs_errors.push(format!(
                            "{cs_url}: manifest missing entry for '{}'",
                            asset.name
                        ));
                    }
                    Err(err) => {
                        record_candidate_outcome(cs_raw_url, cs_url, false);
                        cs_errors.push(format!("{cs_url}: {err}"));
                    }
                }
            }
            Err(err) => {
                record_candidate_outcome(cs_raw_url, cs_url, false);
                cs_errors.push(format!("{cs_url}: {err}"));
            }
        }
    }

    let expected_hex = expected_hex.ok_or_else(|| {
        anyhow::anyhow!(
            "Failed to fetch SHA-256 checksum manifest from {} endpoint(s): {}",
            cs_candidates.len(),
            cs_errors.join(" | ")
        )
    })?;

    let safe_name = Path::new(&asset.name)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "codex-native-update.bin".into());

    let mut dl_errors = Vec::new();
    for url in asset_candidates {
        match client.get(url).send().await {
            Ok(resp) => {
                if !resp.status().is_success() {
                    record_candidate_outcome(&asset.download_url, url, false);
                    dl_errors.push(format!("{url}: HTTP {}", resp.status()));
                    continue;
                }
                if resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"))
                {
                    record_candidate_outcome(&asset.download_url, url, false);
                    dl_errors.push(format!("{url}: returned text/html instead of binary"));
                    continue;
                }
                match stream_response_to_staged_file(
                    resp,
                    dest_dir,
                    &safe_name,
                    1,
                    1024 * 1024 * 1024,
                )
                .await
                {
                    Ok(staged) => {
                        if !staged.sha256_hex.eq_ignore_ascii_case(&expected_hex) {
                            record_candidate_outcome(&asset.download_url, url, false);
                            dl_errors.push(format!(
                                "{url}: SHA-256 mismatch (expected {expected_hex}, got {})",
                                staged.sha256_hex
                            ));
                            continue;
                        }
                        let out_path = dest_dir.join(&safe_name);
                        staged.commit(&out_path).await?;
                        let verify_path = out_path.clone();
                        match tokio::task::spawn_blocking(move || {
                            verify_downloaded_installer_package(&verify_path)
                        })
                        .await
                        {
                            Ok(Ok(_report)) => {
                                record_candidate_outcome(&asset.download_url, url, true);
                                return Ok(out_path);
                            }
                            Ok(Err(err)) => {
                                let _ = tokio::fs::remove_file(&out_path).await;
                                record_candidate_outcome(&asset.download_url, url, false);
                                dl_errors
                                    .push(format!("{url}: package verification failed: {err}"));
                                continue;
                            }
                            Err(err) => {
                                let _ = tokio::fs::remove_file(&out_path).await;
                                record_candidate_outcome(&asset.download_url, url, false);
                                dl_errors.push(format!(
                                    "{url}: package verification task failed: {err}"
                                ));
                                continue;
                            }
                        }
                    }
                    Err(err) => {
                        record_candidate_outcome(&asset.download_url, url, false);
                        dl_errors.push(format!("{url}: {err}"));
                    }
                }
            }
            Err(err) => {
                record_candidate_outcome(&asset.download_url, url, false);
                dl_errors.push(format!("{url}: {err}"));
            }
        }
    }

    bail!(
        "Failed to download verified release asset '{}' from {} endpoint(s): {}",
        asset.name,
        asset_candidates.len(),
        dl_errors.join(" | ")
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallerVerificationReport {
    pub signature_verified: bool,
    pub signer_summary: String,
}

pub fn validate_installer_binary_magic(path: &Path) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("Failed to open downloaded package {}", path.display()))?;
    let meta = file.metadata()?;
    if meta.len() == 0 {
        bail!("Downloaded installer package is empty");
    }
    let mut header = [0u8; 512];
    let n = file.read(&mut header)?;
    let head = &header[..n];
    let trimmed_ascii = String::from_utf8_lossy(head)
        .trim_start()
        .to_ascii_lowercase();
    if trimmed_ascii.starts_with("<!doctype html")
        || trimmed_ascii.starts_with("<html")
        || trimmed_ascii.starts_with("<head")
    {
        bail!("Downloaded payload is an HTML page instead of an installer binary");
    }
    let name_lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name_lower.ends_with(".exe") {
        if n < 64 || &head[0..2] != b"MZ" {
            bail!("Invalid Windows PE executable header (missing MZ signature)");
        }
        let pe_offset = u32::from_le_bytes([head[60], head[61], head[62], head[63]]) as u64;
        if pe_offset < 64 || pe_offset.saturating_add(4) > meta.len() {
            bail!("Invalid Windows PE header offset ({pe_offset})");
        }
        file.seek(SeekFrom::Start(pe_offset))?;
        let mut pe_sig = [0u8; 4];
        file.read_exact(&mut pe_sig)?;
        if &pe_sig != b"PE\0\0" {
            bail!("Corrupt Windows PE executable signature");
        }
    } else if name_lower.ends_with(".msi") {
        const OLE_MAGIC: &[u8; 8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        if n < 8 || &head[0..8] != OLE_MAGIC {
            bail!("Invalid Windows MSI package header");
        }
    } else if name_lower.ends_with(".zip") && (n < 4 || &head[0..4] != b"PK\x03\x04") {
        bail!("Invalid ZIP archive header");
    } else if name_lower.ends_with(".appimage") && (n < 4 || &head[0..4] != b"\x7FELF") {
        bail!("Invalid Linux AppImage ELF header");
    }
    Ok(())
}

pub fn evaluate_authenticode_status(
    status: &str,
    subject: Option<&str>,
    require_signed: bool,
) -> Result<InstallerVerificationReport> {
    let normalized = status.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "valid" | "0" => {
            let signer = subject
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Trusted Publisher");
            Ok(InstallerVerificationReport {
                signature_verified: true,
                signer_summary: format!("Authenticode: {signer}"),
            })
        }
        "notsigned" | "2" => {
            if require_signed {
                bail!("Installer package is unsigned and CNX_REQUIRE_SIGNED_UPDATES is enabled");
            }
            Ok(InstallerVerificationReport {
                signature_verified: false,
                signer_summary: "SHA-256 + PE verified (unsigned package)".into(),
            })
        }
        "hashmismatch" | "1" => {
            bail!("Authenticode signature hash mismatch: installer binary was modified")
        }
        "nottrusted" | "3" => {
            bail!("Authenticode certificate is not trusted by the system root store")
        }
        other => bail!("Authenticode signature check rejected package (status={other})"),
    }
}

pub fn verify_downloaded_installer_package(path: &Path) -> Result<InstallerVerificationReport> {
    validate_installer_binary_magic(path)?;
    let require_signed = std::env::var("CNX_REQUIRE_SIGNED_UPDATES")
        .ok()
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"));

    #[cfg(target_os = "windows")]
    {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "exe" | "msi") {
            let mut cmd = std::process::Command::new("powershell.exe");
            cnx_protocol::process::hide_std_console_window(&mut cmd);
            let out = cmd
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "$s = Get-AuthenticodeSignature -LiteralPath $env:CNX_VERIFY_INSTALLER_PATH; [pscustomobject]@{ Status = [string]$s.Status; Subject = [string]$s.SignerCertificate.Subject } | ConvertTo-Json -Compress",
                ])
                .env("CNX_VERIFY_INSTALLER_PATH", path)
                .output()
                .context("Failed to invoke Get-AuthenticodeSignature")?;
            if !out.status.success() {
                bail!(
                    "Get-AuthenticodeSignature failed with exit code {:?}",
                    out.status.code()
                );
            }
            let parsed: serde_json::Value = serde_json::from_slice(&out.stdout)
                .context("Failed to parse Get-AuthenticodeSignature JSON output")?;
            let status = parsed
                .get("Status")
                .and_then(|v| v.as_str())
                .unwrap_or("UnknownError");
            let subject = parsed.get("Subject").and_then(|v| v.as_str());
            return evaluate_authenticode_status(status, subject, require_signed);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if ext == "dmg" {
            if let Ok(probe) = std::process::Command::new("/usr/bin/codesign")
                .args(["-dv"])
                .arg(path)
                .output()
            {
                let stderr = String::from_utf8_lossy(&probe.stderr).to_ascii_lowercase();
                if stderr.contains("not signed at all") {
                    if require_signed {
                        bail!(
                            "DMG installer is unsigned and CNX_REQUIRE_SIGNED_UPDATES is enabled"
                        );
                    }
                } else {
                    let verify = std::process::Command::new("/usr/bin/codesign")
                        .args(["--verify", "--strict"])
                        .arg(path)
                        .output()
                        .context("Failed to run codesign --verify")?;
                    if !verify.status.success() {
                        bail!(
                            "macOS codesign verification failed: {}",
                            String::from_utf8_lossy(&verify.stderr).trim()
                        );
                    }
                    return Ok(InstallerVerificationReport {
                        signature_verified: true,
                        signer_summary: "Apple codesign verified".into(),
                    });
                }
            }
        }
    }

    if require_signed {
        bail!("Signed installer verification required by CNX_REQUIRE_SIGNED_UPDATES");
    }
    Ok(InstallerVerificationReport {
        signature_verified: false,
        signer_summary: "SHA-256 + binary header verified".into(),
    })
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

    #[test]
    fn parses_release_tags_and_expanded_assets_without_github_api() {
        let tag = parse_release_tag_from_redirect_or_html(
            "https://gh-proxy.com/https://github.com/vibeunion/codex-native/releases/tag/v0.4.2?foo=1",
            None,
            "vibeunion/codex-native",
        );
        assert_eq!(tag.as_deref(), Some("v0.4.2"));

        let html = r#"
            <a href="/vibeunion/codex-native/releases/download/v0.4.2/codex-native-macos-arm64.dmg">dmg</a>
            <a href="/vibeunion/codex-native/releases/download/v0.4.2/SHA256SUMS">sums</a>
            <a href="/vibeunion/codex-native/releases/download/v0.4.2/SHA256SUMS">dup</a>
        "#;
        let assets = parse_expanded_assets_html(html, "vibeunion/codex-native", "v0.4.2");
        assert_eq!(assets.len(), 2);
        assert_eq!(assets[0].name, "codex-native-macos-arm64.dmg");
        assert_eq!(
            assets[1].download_url,
            "https://github.com/vibeunion/codex-native/releases/download/v0.4.2/SHA256SUMS"
        );
    }

    #[test]
    fn synthesize_default_assets_omits_standalone_windows_exe() {
        let assets = synthesize_default_assets("vibeunion/codex-native", "v0.4.2");
        let names: Vec<&str> = assets.iter().map(|a| a.name.as_str()).collect();
        assert!(!names.contains(&"codex-native-windows-x64.exe"));
        assert!(names.contains(&"codex-native-windows-x64-setup.exe"));
        assert!(names.contains(&"codex-native-windows-x64.zip"));
    }

    #[test]
    fn companion_binaries_and_foreign_sidecar_checksums_are_ignored() {
        assert!(!is_newer_version("0.4.3", "deps-v1"));
        let assets = vec![
            ReleaseAsset {
                name: "coreutils-windows-x64.exe".into(),
                download_url: "coreutils".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "coreutils-windows-x64.exe.sha256".into(),
                download_url: "coreutils-sha".into(),
                size: 10,
            },
            ReleaseAsset {
                name: "ggml-base-q5_1.bin".into(),
                download_url: "ggml".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "ggml-base-q5_1.bin.sha256".into(),
                download_url: "ggml-sha".into(),
                size: 10,
            },
            ReleaseAsset {
                name: "codex-native-windows-x64-setup.exe".into(),
                download_url: "win-setup".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "codex-native-windows-x64-setup.exe.sha256".into(),
                download_url: "win-setup-sha".into(),
                size: 10,
            },
            ReleaseAsset {
                name: "codex-native-macos-arm64.dmg".into(),
                download_url: "mac-dmg".into(),
                size: 100,
            },
            ReleaseAsset {
                name: "SHA256SUMS".into(),
                download_url: "sums".into(),
                size: 20,
            },
        ];

        let win_asset = select_platform_asset(&assets, "windows", "x86_64").unwrap();
        assert_eq!(win_asset.name, "codex-native-windows-x64-setup.exe");

        let mac_asset = select_platform_asset(&assets, "macos", "aarch64").unwrap();
        assert_eq!(mac_asset.name, "codex-native-macos-arm64.dmg");
        let mac_cs = select_checksum_asset(&assets, Some(&mac_asset)).unwrap();
        assert_eq!(mac_cs.name, "SHA256SUMS");

        // When SHA256SUMS is absent, macOS must not pick Windows `.exe.sha256` sidecar.
        let without_sums: Vec<ReleaseAsset> = assets
            .into_iter()
            .filter(|a| a.name != "SHA256SUMS")
            .collect();
        assert!(select_checksum_asset(&without_sums, Some(&mac_asset)).is_none());
        let win_sidecar = select_checksum_asset(&without_sums, Some(&win_asset)).unwrap();
        assert_eq!(
            win_sidecar.name,
            "codex-native-windows-x64-setup.exe.sha256"
        );
    }

    async fn serve_bytes_once(status: &str, content_type: &str, body: Vec<u8>) -> String {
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
        format!("http://{addr}/item")
    }

    #[tokio::test]
    async fn download_release_asset_falls_back_across_candidates_and_rejects_bad_hash() {
        let dir = tempfile::tempdir().unwrap();
        let good_payload = b"valid-binary-bytes".to_vec();
        // sha256("valid-binary-bytes")
        let expected_sha = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(&good_payload);
            let d = h.finalize();
            d.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let manifest_body = format!("{expected_sha}  codex-native.bin\n").into_bytes();

        let bad_cs = serve_bytes_once("200 OK", "text/html", b"<!DOCTYPE html>oops".to_vec()).await;
        let good_cs = serve_bytes_once("200 OK", "text/plain", manifest_body).await;

        let bad_bin =
            serve_bytes_once("200 OK", "application/octet-stream", b"tampered".to_vec()).await;
        let good_bin =
            serve_bytes_once("200 OK", "application/octet-stream", good_payload.clone()).await;

        let asset = ReleaseAsset {
            name: "codex-native.bin".into(),
            download_url: good_bin.clone(),
            size: good_payload.len() as u64,
        };
        let out = download_release_asset_from_candidates(
            &asset,
            &[bad_bin, good_bin],
            &good_cs.clone(),
            &[bad_cs, good_cs],
            dir.path(),
            &ProxyConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(out).unwrap(), good_payload);
    }

    #[test]
    fn installer_pe_header_and_authenticode_evaluation_fail_closed_on_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let bad_exe = dir.path().join("setup.exe");
        std::fs::write(&bad_exe, b"<html>404 Not Found</html>").unwrap();
        assert!(validate_installer_binary_magic(&bad_exe).is_err());

        // Minimal valid DOS MZ + PE\0\0 stub at offset 0x80.
        let mut pe = vec![0u8; 256];
        pe[0] = b'M';
        pe[1] = b'Z';
        pe[60..64].copy_from_slice(&(0x80u32).to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        let good_exe = dir.path().join("valid-setup.exe");
        std::fs::write(&good_exe, &pe).unwrap();
        assert!(validate_installer_binary_magic(&good_exe).is_ok());

        assert!(evaluate_authenticode_status("HashMismatch", Some("CN=Tampered"), false).is_err());
        assert!(evaluate_authenticode_status("NotTrusted", Some("CN=Untrusted"), false).is_err());
        assert!(evaluate_authenticode_status("NotSigned", None, true).is_err());
        let unsigned_ok = evaluate_authenticode_status("NotSigned", None, false).unwrap();
        assert!(!unsigned_ok.signature_verified);
        let valid_ok = evaluate_authenticode_status("Valid", Some("CN=Anyong Corp"), true).unwrap();
        assert!(valid_ok.signature_verified);
        assert!(valid_ok.signer_summary.contains("CN=Anyong Corp"));
    }
}
