use anyhow::{bail, Context, Result};
use base64::Engine as _;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const UPSTREAM_BUNDLE_ID: &str = "com.native.desktop";
const UPSTREAM_GITHUB_REPO: &str = "vibeunion/codex-native";
const UPSTREAM_HOMEPAGE_URL: &str = "https://github.com/vibeunion/codex-native";
const UPSTREAM_WINDOWS_APP_ID: &str = "{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}";

pub fn slugify(value: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in value.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "codex-native".to_string()
    } else {
        trimmed
    }
}

#[path = "../../../oem/scheme.rs"]
mod scheme;
pub use scheme::sanitize_scheme;

pub fn derive_windows_app_id(bundle_id: &str, explicit_guid: &str) -> String {
    let raw = explicit_guid.trim();
    if !raw.is_empty() && bundle_id == UPSTREAM_BUNDLE_ID {
        return if raw.starts_with('{') {
            raw.to_string()
        } else {
            format!("{{{raw}}}")
        };
    }
    if !raw.is_empty() && raw != UPSTREAM_WINDOWS_APP_ID {
        return if raw.starts_with('{') {
            raw.to_string()
        } else {
            format!("{{{raw}}}")
        };
    }
    if bundle_id == UPSTREAM_BUNDLE_ID {
        return UPSTREAM_WINDOWS_APP_ID.to_string();
    }
    let derived = uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_DNS,
        format!("oem.installer.{bundle_id}").as_bytes(),
    );
    format!("{{{}}}", derived.to_string().to_ascii_uppercase())
}

fn env_or(name: &str, fallback: &str, use_process_env: bool) -> String {
    if !use_process_env {
        return fallback.trim().to_string();
    }
    let val = std::env::var(name).unwrap_or_default();
    let trimmed = val.trim();
    if trimmed.is_empty() {
        fallback.trim().to_string()
    } else {
        trimmed.to_string()
    }
}

fn toml_str(table: Option<&toml::Value>, section: &str, key: &str, fallback: &str) -> String {
    table
        .and_then(|value| value.get(section))
        .and_then(|value| value.get(key))
        .and_then(|value| value.as_str())
        .unwrap_or(fallback)
        .to_string()
}

pub fn resolve_brand_config(
    repo_root: &Path,
    config_path: &Path,
) -> Result<BTreeMap<String, String>> {
    resolve_brand_config_with_env(repo_root, config_path, true)
}

pub fn resolve_brand_config_with_env(
    repo_root: &Path,
    config_path: &Path,
    use_process_env: bool,
) -> Result<BTreeMap<String, String>> {
    let data = if config_path.is_file() {
        let raw = fs::read_to_string(config_path)
            .with_context(|| format!("Failed to read OEM config {}", config_path.display()))?;
        Some(
            toml::from_str::<toml::Value>(&raw)
                .with_context(|| format!("Invalid TOML in {}", config_path.display()))?,
        )
    } else {
        None
    };
    let table = data.as_ref();

    let toml_brand_name = toml_str(table, "brand", "name", "Codex Native");
    let brand_name = env_or("APP_BRAND_NAME", &toml_brand_name, use_process_env);
    let default_slug = if brand_name == toml_brand_name {
        toml_str(table, "brand", "slug", "codex-native")
    } else {
        slugify(&brand_name)
    };
    let slug = slugify(&env_or("APP_SLUG", &default_slug, use_process_env));
    let toml_exe_name = toml_str(table, "brand", "exe_name", "");
    let default_exe_name = if brand_name == toml_brand_name && !toml_exe_name.trim().is_empty() {
        &toml_exe_name
    } else {
        &slug
    };
    let exe_name = slugify(&env_or("APP_EXE_NAME", default_exe_name, use_process_env));
    let agent_name_env = env_or("APP_AGENT_NAME", "", use_process_env);
    let agent_name = if !agent_name_env.is_empty() {
        agent_name_env
    } else if brand_name == toml_brand_name {
        toml_str(table, "brand", "agent_name", &format!("{brand_name} Agent"))
    } else {
        format!("{brand_name} Agent")
    };
    let description = env_or(
        "APP_DESCRIPTION",
        &toml_str(table, "brand", "description", "Native AI coding desktop"),
        use_process_env,
    );
    let toml_bundle = toml_str(table, "brand", "bundle_id", "");
    let toml_bundle = toml_bundle.trim();
    let default_bundle = if !toml_bundle.is_empty() && toml_bundle != UPSTREAM_BUNDLE_ID {
        toml_bundle.to_string()
    } else if slug == "codex-native" {
        UPSTREAM_BUNDLE_ID.to_string()
    } else {
        format!("com.{}.desktop", slug.replace('-', ""))
    };
    let bundle_id = env_or("APP_BUNDLE_ID", &default_bundle, use_process_env);
    let toml_publisher = toml_str(table, "brand", "publisher", "");
    let toml_publisher = toml_publisher.trim();
    let default_publisher = if !toml_publisher.is_empty() && toml_publisher != "Codex Native Team" {
        toml_publisher.to_string()
    } else if brand_name == "Codex Native" {
        "Codex Native Team".to_string()
    } else {
        format!("{brand_name} Team")
    };
    let publisher = env_or("APP_PUBLISHER", &default_publisher, use_process_env);
    let toml_scheme = toml_str(table, "brand", "url_scheme", "");
    let default_scheme = scheme::default_scheme(&slug, &toml_scheme);
    let url_scheme = sanitize_scheme(&env_or("APP_URL_SCHEME", &default_scheme, use_process_env));

    let toml_gh_repo = toml_str(table, "distribution", "github_repo", UPSTREAM_GITHUB_REPO);
    let toml_gh_repo = toml_gh_repo.trim();
    let mut gh_repo_env = env_or("APP_GITHUB_REPO", "", use_process_env);
    if gh_repo_env.is_empty() {
        if !toml_gh_repo.is_empty() && toml_gh_repo != UPSTREAM_GITHUB_REPO {
            gh_repo_env = toml_gh_repo.to_string();
        } else {
            gh_repo_env = env_or(
                "GITHUB_REPOSITORY",
                if toml_gh_repo.is_empty() {
                    UPSTREAM_GITHUB_REPO
                } else {
                    toml_gh_repo
                },
                use_process_env,
            );
        }
    }
    let marketplace_repo = env_or(
        "APP_MARKETPLACE_REPO",
        &toml_str(
            table,
            "distribution",
            "marketplace_repo",
            "vibeunion/codex-native-marketplace",
        ),
        use_process_env,
    );
    let toml_homepage = toml_str(table, "distribution", "homepage_url", "");
    let toml_homepage = toml_homepage.trim();
    let default_homepage = if !toml_homepage.is_empty()
        && (toml_homepage != UPSTREAM_HOMEPAGE_URL || gh_repo_env == UPSTREAM_GITHUB_REPO)
    {
        toml_homepage.to_string()
    } else {
        format!("https://github.com/{gh_repo_env}")
    };
    let homepage_url = env_or("APP_HOMEPAGE_URL", &default_homepage, use_process_env);
    let windows_app_id = derive_windows_app_id(
        &bundle_id,
        &env_or(
            "APP_WINDOWS_APP_ID",
            &toml_str(table, "distribution", "windows_app_id", ""),
            use_process_env,
        ),
    );

    let mut logo_png = env_or(
        "APP_LOGO_PATH",
        &toml_str(table, "assets", "logo_png", ""),
        use_process_env,
    );
    if logo_png.is_empty() && repo_root.join("oem").join("logo.png").is_file() {
        logo_png = "oem/logo.png".to_string();
    }
    let gateway_url = env_or(
        "APP_CONTROL_PLANE_URL",
        &toml_str(table, "enterprise", "default_gateway_url", ""),
        use_process_env,
    );
    let policy_keys = env_or(
        "APP_POLICY_PUBLIC_KEYS",
        &toml_str(table, "enterprise", "policy_public_keys", ""),
        use_process_env,
    );

    let provider_name = env_or(
        "APP_DEFAULT_PROVIDER_NAME",
        &toml_str(table, "provider", "name", ""),
        use_process_env,
    );
    let provider_base_url = env_or(
        "APP_DEFAULT_PROVIDER_BASE_URL",
        &toml_str(table, "provider", "base_url", ""),
        use_process_env,
    );
    let provider_wire_api = env_or(
        "APP_DEFAULT_PROVIDER_WIRE_API",
        &toml_str(table, "provider", "wire_api", "chat_completions"),
        use_process_env,
    );
    let provider_model = env_or(
        "APP_DEFAULT_PROVIDER_MODEL",
        &toml_str(table, "provider", "model", ""),
        use_process_env,
    );
    let provider_api_key = if use_process_env {
        std::env::var("APP_PROVIDER_API_KEY")
            .unwrap_or_default()
            .trim()
            .to_string()
    } else {
        String::new()
    };

    let mut resolved = BTreeMap::new();
    resolved.insert("APP_BRAND_NAME".into(), brand_name);
    resolved.insert("APP_AGENT_NAME".into(), agent_name);
    resolved.insert("APP_DESCRIPTION".into(), description);
    resolved.insert("APP_SLUG".into(), slug);
    resolved.insert("APP_EXE_NAME".into(), exe_name);
    resolved.insert("APP_BUNDLE_ID".into(), bundle_id);
    resolved.insert("APP_PUBLISHER".into(), publisher);
    resolved.insert("APP_URL_SCHEME".into(), url_scheme);
    resolved.insert("APP_GITHUB_REPO".into(), gh_repo_env);
    resolved.insert("APP_MARKETPLACE_REPO".into(), marketplace_repo);
    resolved.insert("APP_HOMEPAGE_URL".into(), homepage_url);
    resolved.insert("APP_WINDOWS_APP_ID".into(), windows_app_id);
    resolved.insert("APP_LOGO_PATH".into(), logo_png);
    resolved.insert("APP_CONTROL_PLANE_URL".into(), gateway_url);
    resolved.insert("APP_POLICY_PUBLIC_KEYS".into(), policy_keys);
    resolved.insert("APP_DEFAULT_PROVIDER_NAME".into(), provider_name);
    resolved.insert("APP_DEFAULT_PROVIDER_BASE_URL".into(), provider_base_url);
    resolved.insert("APP_DEFAULT_PROVIDER_WIRE_API".into(), provider_wire_api);
    resolved.insert("APP_DEFAULT_PROVIDER_MODEL".into(), provider_model);
    resolved.insert("APP_PROVIDER_API_KEY".into(), provider_api_key);
    Ok(resolved)
}

pub fn load_logo_bytes(repo_root: &Path, resolved_logo_path: &str) -> Result<Option<Vec<u8>>> {
    let b64 = std::env::var("APP_LOGO_BASE64")
        .unwrap_or_default()
        .trim()
        .to_string();
    if !b64.is_empty() {
        let payload = if b64.to_ascii_lowercase().starts_with("data:") {
            b64.split_once(',').map(|(_, rest)| rest).unwrap_or(&b64)
        } else {
            &b64
        };
        let clean: String = payload.chars().filter(|ch| !ch.is_whitespace()).collect();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&clean)
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&clean))
            .context("Failed to decode APP_LOGO_BASE64")?;
        return Ok(Some(decoded));
    }
    let url = std::env::var("APP_LOGO_URL")
        .unwrap_or_default()
        .trim()
        .to_string();
    if !url.is_empty() {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent("Codex-Native-OEM-Builder/1.0")
            .build()
            .context("Failed to build HTTP client for APP_LOGO_URL")?;
        let response = client
            .get(&url)
            .send()
            .with_context(|| format!("Failed to download APP_LOGO_URL {url}"))?
            .error_for_status()
            .with_context(|| format!("APP_LOGO_URL returned an error: {url}"))?;
        return Ok(Some(response.bytes()?.to_vec()));
    }
    if !resolved_logo_path.is_empty() {
        let candidate = Path::new(resolved_logo_path);
        let path = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            repo_root.join(candidate)
        };
        if !path.is_file() {
            bail!("Configured OEM logo PNG not found: {}", path.display());
        }
        return Ok(Some(fs::read(&path)?));
    }
    Ok(None)
}

pub fn write_env_lines(target: &Path, resolved: &BTreeMap<String, String>) -> Result<()> {
    let mut lines = Vec::new();
    for (key, val) in resolved {
        if val.contains('\n') {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let delim = format!("EOF_{:x}_{:x}", std::process::id(), nanos);
            lines.push(format!("{key}<<{delim}\n{val}\n{delim}"));
        } else {
            lines.push(format!("{key}={val}"));
        }
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(target)
        .with_context(|| format!("Failed to open {}", target.display()))?;
    writeln!(file, "{}", lines.join("\n"))?;
    Ok(())
}

fn format_utc_timestamp(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

pub fn write_release_manifest(dir: &Path) -> Result<PathBuf> {
    let repo = std::env::var("APP_GITHUB_REPO")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            std::env::var("GITHUB_REPOSITORY")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .context("APP_GITHUB_REPO or GITHUB_REPOSITORY is required")?;
    let tag = std::env::var("GITHUB_REF_NAME")
        .or_else(|_| {
            std::env::var("GITHUB_REF").map(|r| r.trim_start_matches("refs/tags/").to_string())
        })
        .context("GITHUB_REF_NAME is required")?;
    let mut entries: Vec<_> = fs::read_dir(dir)
        .with_context(|| format!("Failed to list {}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file())
        .filter(|path| path.file_name().and_then(|n| n.to_str()) != Some("latest.json"))
        .collect();
    entries.sort();
    let mut assets = Vec::new();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("Non-UTF8 release asset filename")?
            .to_string();
        let size = fs::metadata(&path)?.len();
        assets.push(serde_json::json!({
            "name": name,
            "size": size,
            "browser_download_url": format!("https://github.com/{repo}/releases/download/{tag}/{name}"),
        }));
    }
    let manifest = serde_json::json!({
        "tag_name": tag,
        "html_url": format!("https://github.com/{repo}/releases/tag/{tag}"),
        "published_at": format_utc_timestamp(SystemTime::now()),
        "body": "",
        "assets": assets,
    });
    let path = dir.join("latest.json");
    fs::write(&path, serde_json::to_string_pretty(&manifest)?)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_utc_timestamp_like_python_strftime() {
        assert_eq!(format_utc_timestamp(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_utc_timestamp(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
            "2023-11-14T22:13:20Z"
        );
        assert_eq!(
            format_utc_timestamp(UNIX_EPOCH + Duration::from_secs(1_709_164_800)),
            "2024-02-29T00:00:00Z"
        );
    }

    #[test]
    fn empty_logo_path_returns_none_without_env_overrides() {
        // Environment overrides take precedence; without them and without a configured
        // path there is nothing to load.
        if std::env::var("APP_LOGO_BASE64").is_ok() || std::env::var("APP_LOGO_URL").is_ok() {
            return;
        }
        let root = Path::new("/nonexistent-repo-root");
        assert!(load_logo_bytes(root, "").unwrap().is_none());
    }
}
