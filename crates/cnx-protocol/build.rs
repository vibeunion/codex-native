use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;

#[path = "../../oem/scheme.rs"]
mod scheme;

const UPSTREAM_BRAND_NAME: &str = "Codex Native";
const UPSTREAM_GITHUB_REPO: &str = "vibeunion/codex-native";
const UPSTREAM_HOMEPAGE_URL: &str = "https://github.com/vibeunion/codex-native";

fn parse_simple_toml(raw: &str) -> HashMap<String, String> {
    let mut section = String::new();
    let mut out = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_string();
            continue;
        }
        let Some((key, rest)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let mut val = rest.trim();
        if let Some(stripped) = val.strip_prefix('"') {
            if let Some(end_quote) = stripped.find('"') {
                val = &stripped[..end_quote];
            }
        } else if let Some(hash_idx) = val.find('#') {
            val = val[..hash_idx].trim();
        }
        let full_key = if section.is_empty() {
            key.to_string()
        } else {
            format!("{section}.{key}")
        };
        out.insert(full_key, val.to_string());
    }
    out
}

fn slugify(value: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in value.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "codex-native".to_string()
    } else {
        out
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn emit_baked(name: &str, value: &str) {
    println!("cargo:rerun-if-env-changed={name}");
    println!("cargo:rustc-env=CNX_BAKED_{name}={value}");
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let brand_toml_path = manifest_dir
        .join("..")
        .join("..")
        .join("oem")
        .join("brand.toml");
    println!("cargo:rerun-if-changed={}", brand_toml_path.display());

    let parsed = fs::read_to_string(&brand_toml_path)
        .ok()
        .map(|raw| parse_simple_toml(&raw))
        .unwrap_or_default();

    let toml_get = |k: &str, default: &str| -> String {
        parsed
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| default.to_string())
    };

    let toml_brand = toml_get("brand.name", UPSTREAM_BRAND_NAME);
    let brand_name = non_empty_env("APP_BRAND_NAME").unwrap_or_else(|| toml_brand.clone());
    let default_slug = if brand_name == toml_brand {
        toml_get("brand.slug", "codex-native")
    } else {
        slugify(&brand_name)
    };
    let slug = slugify(&non_empty_env("APP_SLUG").unwrap_or(default_slug));

    let agent_name = non_empty_env("APP_AGENT_NAME").unwrap_or_else(|| {
        if brand_name == toml_brand {
            toml_get("brand.agent_name", &format!("{brand_name} Agent"))
        } else {
            format!("{brand_name} Agent")
        }
    });
    let description = non_empty_env("APP_DESCRIPTION")
        .unwrap_or_else(|| toml_get("brand.description", "Native AI coding desktop"));
    let toml_bundle = toml_get("brand.bundle_id", "");
    let default_bundle = if !toml_bundle.is_empty() && toml_bundle != "com.native.desktop" {
        toml_bundle
    } else if slug == "codex-native" {
        "com.native.desktop".to_string()
    } else {
        format!("com.{}.desktop", slug.replace('-', ""))
    };
    let bundle_id = non_empty_env("APP_BUNDLE_ID").unwrap_or(default_bundle);
    let toml_publisher = toml_get("brand.publisher", "");
    let publisher = non_empty_env("APP_PUBLISHER").unwrap_or_else(|| {
        if !toml_publisher.is_empty() && toml_publisher != "Codex Native Team" {
            toml_publisher
        } else if brand_name == UPSTREAM_BRAND_NAME {
            "Codex Native Team".to_string()
        } else {
            format!("{brand_name} Team")
        }
    });
    let toml_scheme = toml_get("brand.url_scheme", "");
    let default_scheme = scheme::default_scheme(&slug, &toml_scheme);
    let url_scheme =
        scheme::sanitize_scheme(&non_empty_env("APP_URL_SCHEME").unwrap_or(default_scheme));
    let toml_exe_name = toml_get("brand.exe_name", "");
    let default_exe_name = if brand_name != toml_brand || toml_exe_name.is_empty() {
        slug.clone()
    } else {
        toml_exe_name
    };
    let exe_name = slugify(&non_empty_env("APP_EXE_NAME").unwrap_or(default_exe_name));

    let toml_repo = toml_get("distribution.github_repo", UPSTREAM_GITHUB_REPO);
    let github_repo = non_empty_env("APP_GITHUB_REPO").unwrap_or_else(|| {
        if toml_repo != UPSTREAM_GITHUB_REPO {
            toml_repo
        } else {
            non_empty_env("GITHUB_REPOSITORY").unwrap_or(toml_repo)
        }
    });
    let marketplace_repo = non_empty_env("APP_MARKETPLACE_REPO").unwrap_or_else(|| {
        toml_get(
            "distribution.marketplace_repo",
            "vibeunion/codex-native-marketplace",
        )
    });
    let toml_home = toml_get("distribution.homepage_url", UPSTREAM_HOMEPAGE_URL);
    let default_home = if toml_home != UPSTREAM_HOMEPAGE_URL || github_repo == UPSTREAM_GITHUB_REPO
    {
        toml_home
    } else {
        format!("https://github.com/{github_repo}")
    };
    let homepage_url = non_empty_env("APP_HOMEPAGE_URL").unwrap_or(default_home);
    let control_plane_url = non_empty_env("APP_CONTROL_PLANE_URL")
        .unwrap_or_else(|| toml_get("enterprise.default_gateway_url", ""));
    let policy_public_keys = non_empty_env("APP_POLICY_PUBLIC_KEYS")
        .unwrap_or_else(|| toml_get("enterprise.policy_public_keys", ""));
    let provider_name =
        non_empty_env("APP_DEFAULT_PROVIDER_NAME").unwrap_or_else(|| toml_get("provider.name", ""));
    let provider_base_url = non_empty_env("APP_DEFAULT_PROVIDER_BASE_URL")
        .unwrap_or_else(|| toml_get("provider.base_url", ""));
    let provider_wire_api = non_empty_env("APP_DEFAULT_PROVIDER_WIRE_API")
        .unwrap_or_else(|| toml_get("provider.wire_api", "chat_completions"));
    let provider_model = non_empty_env("APP_DEFAULT_PROVIDER_MODEL")
        .unwrap_or_else(|| toml_get("provider.model", ""));
    let provider_api_key = non_empty_env("APP_PROVIDER_API_KEY").unwrap_or_default();

    emit_baked("APP_BRAND_NAME", &brand_name);
    emit_baked("APP_AGENT_NAME", &agent_name);
    emit_baked("APP_DESCRIPTION", &description);
    emit_baked("APP_SLUG", &slug);
    emit_baked("APP_BUNDLE_ID", &bundle_id);
    emit_baked("APP_PUBLISHER", &publisher);
    emit_baked("APP_URL_SCHEME", &url_scheme);
    emit_baked("APP_EXE_NAME", &exe_name);
    emit_baked("APP_GITHUB_REPO", &github_repo);
    emit_baked("APP_MARKETPLACE_REPO", &marketplace_repo);
    emit_baked("APP_HOMEPAGE_URL", &homepage_url);
    emit_baked("APP_CONTROL_PLANE_URL", &control_plane_url);
    emit_baked("APP_POLICY_PUBLIC_KEYS", &policy_public_keys);
    emit_baked("APP_DEFAULT_PROVIDER_NAME", &provider_name);
    emit_baked("APP_DEFAULT_PROVIDER_BASE_URL", &provider_base_url);
    emit_baked("APP_DEFAULT_PROVIDER_WIRE_API", &provider_wire_api);
    emit_baked("APP_DEFAULT_PROVIDER_MODEL", &provider_model);
    emit_baked("APP_PROVIDER_API_KEY", &provider_api_key);
}
