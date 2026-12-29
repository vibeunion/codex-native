use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const UPSTREAM_BUNDLE_ID: &str = "com.native.desktop";
const UPSTREAM_WINDOWS_APP_ID: &str = "{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}";

#[derive(Debug, Clone)]
pub struct DoctorReport {
    pub brand_slug: String,
    pub bundle_id: String,
    pub resolved_windows_app_id: String,
    pub companion_count: usize,
    pub checks_passed: usize,
}

fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_url_host(raw: &str) -> Result<String> {
    let parsed = reqwest::Url::parse(raw).with_context(|| format!("invalid URL `{raw}`"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("unsupported URL scheme in `{raw}` (expected http or https)");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("embedded credentials are forbidden in OEM config URL `{raw}`");
    }
    let host = parsed
        .host_str()
        .context("URL missing host")?
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    Ok(host)
}

fn host_matches_allow_rule(host: &str, rule: &str) -> bool {
    let r = rule.trim().to_ascii_lowercase();
    if r.is_empty() {
        return false;
    }
    if let Some(suffix) = r.strip_prefix("*.") {
        host.ends_with(&format!(".{suffix}"))
    } else {
        host == r
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

/// Runs production-readiness preflight checks across `oem/brand.toml`,
/// `oem/companions.toml`, `scripts/installer.iss`, `crates/cnx-integrations/src/voice_models.rs`,
/// `.github/workflows/build.yml`, and optional `.cnb.yml`.
pub fn run_oem_doctor(
    repo_root: &Path,
    brand_config_path: &Path,
    resolved: &BTreeMap<String, String>,
) -> Result<DoctorReport> {
    let mut failures: Vec<String> = Vec::new();
    let mut checks_passed = 0usize;

    // 1. Validate oem/brand.toml invariants (AppId collision, URL hygiene, intranet host allowlist)
    if !brand_config_path.is_file() {
        failures.push(format!(
            "missing OEM brand config: {}",
            brand_config_path.display()
        ));
    } else {
        let raw = fs::read_to_string(brand_config_path)
            .with_context(|| format!("failed reading {}", brand_config_path.display()))?;
        let doc: toml::Value = toml::from_str(&raw)
            .with_context(|| format!("invalid TOML in {}", brand_config_path.display()))?;
        checks_passed += 1;

        let toml_bundle_id = doc
            .get("brand")
            .and_then(|b| b.get("bundle_id"))
            .and_then(toml::Value::as_str)
            .unwrap_or("")
            .trim();
        let toml_win_app_id = doc
            .get("distribution")
            .and_then(|d| d.get("windows_app_id"))
            .and_then(toml::Value::as_str)
            .unwrap_or("")
            .trim();

        if !toml_bundle_id.is_empty()
            && toml_bundle_id != UPSTREAM_BUNDLE_ID
            && toml_win_app_id.eq_ignore_ascii_case(UPSTREAM_WINDOWS_APP_ID)
        {
            failures.push(format!(
                "OEM brand `{toml_bundle_id}` in {} hardcodes upstream windows_app_id `{UPSTREAM_WINDOWS_APP_ID}` (causes Windows Uninstall registry collision with Codex Native; set `windows_app_id = \"\"` to derive a deterministic OEM UUIDv5 or provide a dedicated GUID)",
                brand_config_path.display()
            ));
        } else {
            checks_passed += 1;
        }

        // Forbid committed API secrets inside oem/brand.toml
        if let Some(provider_tbl) = doc.get("provider").and_then(toml::Value::as_table) {
            for forbidden_secret_key in ["api_key", "secret", "token", "password"] {
                if provider_tbl
                    .get(forbidden_secret_key)
                    .and_then(toml::Value::as_str)
                    .is_some_and(|v| !v.trim().is_empty())
                {
                    failures.push(format!(
                        "`[provider].{forbidden_secret_key}` must never be committed in {}",
                        brand_config_path.display()
                    ));
                }
            }
            if provider_tbl
                .get("model")
                .and_then(toml::Value::as_str)
                .is_some_and(|m| m.trim().to_ascii_lowercase().starts_with("sensenova"))
                && !provider_tbl
                    .get("base_url")
                    .and_then(toml::Value::as_str)
                    .is_some_and(|u| u.to_ascii_lowercase().contains("sensenova"))
            {
                failures.push(
                    "`[provider].model` references `sensenova*` without a matching SenseNova `base_url`"
                        .to_string(),
                );
            }
            checks_passed += 1;
        }

        let net_mode = doc
            .get("network")
            .and_then(|n| n.get("mode"))
            .and_then(toml::Value::as_str)
            .unwrap_or("standard")
            .trim()
            .to_ascii_lowercase();
        let allow_rules: Vec<String> = doc
            .get("network")
            .and_then(|n| n.get("allow_hosts"))
            .and_then(toml::Value::as_str)
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        for (label, raw_url) in [
            (
                "distribution.homepage_url",
                doc.get("distribution")
                    .and_then(|d| d.get("homepage_url"))
                    .and_then(toml::Value::as_str)
                    .unwrap_or(""),
            ),
            (
                "provider.base_url",
                doc.get("provider")
                    .and_then(|p| p.get("base_url"))
                    .and_then(toml::Value::as_str)
                    .unwrap_or(""),
            ),
            (
                "updates.base_url",
                doc.get("updates")
                    .and_then(|u| u.get("base_url"))
                    .and_then(toml::Value::as_str)
                    .unwrap_or(""),
            ),
            (
                "enterprise.default_gateway_url",
                doc.get("enterprise")
                    .and_then(|e| e.get("default_gateway_url"))
                    .and_then(toml::Value::as_str)
                    .unwrap_or(""),
            ),
        ] {
            let trimmed = raw_url.trim();
            if trimmed.is_empty() {
                continue;
            }
            match parse_url_host(trimmed) {
                Ok(host) => {
                    checks_passed += 1;
                    if matches!(net_mode.as_str(), "intranet" | "air_gapped")
                        && matches!(label, "provider.base_url" | "updates.base_url")
                        && !is_loopback_host(&host)
                        && !allow_rules
                            .iter()
                            .any(|rule| host_matches_allow_rule(&host, rule))
                    {
                        failures.push(format!(
                            "`{label}` host `{host}` is not listed in `[network].allow_hosts` (`{}`) while `network.mode = \"{net_mode}\"`",
                            allow_rules.join(",")
                        ));
                    }
                }
                Err(err) => failures.push(format!("invalid `{label}`: {err}")),
            }
        }
    }

    let resolved_bundle = resolved.get("APP_BUNDLE_ID").cloned().unwrap_or_default();
    let resolved_win_app_id = resolved
        .get("APP_WINDOWS_APP_ID")
        .cloned()
        .unwrap_or_default();
    if resolved_bundle != UPSTREAM_BUNDLE_ID
        && resolved_win_app_id.eq_ignore_ascii_case(UPSTREAM_WINDOWS_APP_ID)
    {
        failures.push(format!(
            "resolved APP_WINDOWS_APP_ID for `{resolved_bundle}` collided with upstream `{UPSTREAM_WINDOWS_APP_ID}`"
        ));
    }

    // 2. Validate Companion Manifest SSOT (`oem/companions.toml`) and cross-file SHA-256 parity
    let companions_path = repo_root.join("oem").join("companions.toml");
    let mut companion_count = 0usize;
    if !companions_path.is_file() {
        failures.push(format!(
            "missing companion SSOT manifest: {}",
            companions_path.display()
        ));
    } else {
        let raw_comp = fs::read_to_string(&companions_path)
            .with_context(|| format!("failed reading {}", companions_path.display()))?;
        let comp_doc: toml::Value = toml::from_str(&raw_comp)
            .with_context(|| format!("invalid TOML in {}", companions_path.display()))?;
        let Some(comp_tbl) = comp_doc.get("companions").and_then(toml::Value::as_table) else {
            bail!(
                "`[companions]` table missing in {}",
                companions_path.display()
            );
        };
        companion_count = comp_tbl.len();
        if companion_count < 4 {
            failures.push(format!(
                "expected at least 4 entries in `[companions]`, found {companion_count}"
            ));
        }

        let mut expected_hashes: Vec<(&str, String)> = Vec::new();
        for (id, entry) in comp_tbl {
            let rel_path = entry
                .get("relative_install_path")
                .and_then(toml::Value::as_str)
                .unwrap_or("")
                .trim();
            if rel_path.is_empty() || rel_path.starts_with('/') || rel_path.contains("..") {
                failures.push(format!(
                    "companion `{id}` has invalid `relative_install_path`: `{rel_path}`"
                ));
            }
            let sha = entry
                .get("sha256")
                .and_then(toml::Value::as_str)
                .unwrap_or("");
            let archive_sha = entry
                .get("archive_sha256")
                .and_then(toml::Value::as_str)
                .unwrap_or("");
            if sha.is_empty() && archive_sha.is_empty() {
                failures.push(format!(
                    "companion `{id}` must declare `sha256` or `archive_sha256`"
                ));
            }
            if !sha.is_empty() {
                if !is_valid_sha256_hex(sha) {
                    failures.push(format!("companion `{id}` has invalid sha256 `{sha}`"));
                } else {
                    expected_hashes.push((id.as_str(), sha.to_ascii_lowercase()));
                }
            }
            if !archive_sha.is_empty() {
                if !is_valid_sha256_hex(archive_sha) {
                    failures.push(format!(
                        "companion `{id}` has invalid archive_sha256 `{archive_sha}`"
                    ));
                } else {
                    expected_hashes.push((id.as_str(), archive_sha.to_ascii_lowercase()));
                }
            }
            checks_passed += 1;
        }

        // Cross-verify voice_models.rs SHA-256 constants if workspace source is present
        let voice_models_rs = repo_root
            .join("crates")
            .join("cnx-integrations")
            .join("src")
            .join("voice_models.rs");
        if voice_models_rs.is_file() {
            let vm_src = fs::read_to_string(&voice_models_rs)?.to_ascii_lowercase();
            for key in [
                "whisper_model",
                "whisper_cli_win_x64",
                "whisper_cli_win_arm64",
            ] {
                for (cid, hash) in &expected_hashes {
                    if *cid == key && !vm_src.contains(hash) {
                        failures.push(format!(
                            "SHA-256 drift: `{key}` hash `{hash}` in oem/companions.toml not found in {}",
                            voice_models_rs.display()
                        ));
                    }
                }
            }
            checks_passed += 1;
        }

        // Cross-verify Windows packaging pipelines (`.github/workflows/build.yml` and optional `.cnb.yml`)
        for (pipeline_rel, required_keys) in [
            (
                ".github/workflows/build.yml",
                &[
                    "whisper_model",
                    "whisper_cli_win_x64",
                    "coreutils_win_x64",
                    "inno_setup_win_x64",
                ][..],
            ),
            (
                ".cnb.yml",
                &[
                    "whisper_model",
                    "whisper_cli_win_x64",
                    "coreutils_win_x64",
                    "inno_setup_win_x64",
                ][..],
            ),
        ] {
            let p_path = repo_root.join(pipeline_rel);
            if p_path.is_file() {
                let mut p_src = fs::read_to_string(&p_path)?.to_ascii_lowercase();
                if pipeline_rel == ".cnb.yml" {
                    let extracted = repo_root
                        .join("scripts")
                        .join("windows")
                        .join("ci-package.ps1");
                    if let Ok(extra) = fs::read_to_string(&extracted) {
                        p_src.push_str(&extra.to_ascii_lowercase());
                    }
                }
                for req_key in required_keys {
                    for (cid, hash) in &expected_hashes {
                        if cid == req_key && !p_src.contains(hash) {
                            failures.push(format!(
                                "SHA-256 drift: `{req_key}` hash `{hash}` in oem/companions.toml missing from {pipeline_rel}"
                            ));
                        }
                    }
                }
                if !p_src.contains("whisper\\whisper-cli.exe")
                    && !p_src.contains("whisper/whisper-cli.exe")
                {
                    failures.push(format!(
                        "{pipeline_rel} is missing bundled `whisper/whisper-cli.exe` packaging or `--install` verification"
                    ));
                }
                checks_passed += 1;
            }
        }

        // Cross-verify Inno Setup installer script (`scripts/installer.iss`)
        let iss_path = repo_root.join("scripts").join("installer.iss");
        if iss_path.is_file() {
            let iss_src = fs::read_to_string(&iss_path)?;
            for required_dir in [r"{app}\models", r"{app}\coreutils", r"{app}\whisper"] {
                if !iss_src.contains(required_dir) {
                    failures.push(format!(
                        "scripts/installer.iss missing `[Files]` destination `{required_dir}` required by oem/companions.toml"
                    ));
                }
            }
            checks_passed += 1;
        }
    }

    if !failures.is_empty() {
        bail!(
            "OEM production readiness check (`--doctor`) failed ({} issue(s)):\n  - {}",
            failures.len(),
            failures.join("\n  - ")
        );
    }

    Ok(DoctorReport {
        brand_slug: resolved.get("APP_SLUG").cloned().unwrap_or_default(),
        bundle_id: resolved_bundle,
        resolved_windows_app_id: resolved_win_app_id,
        companion_count,
        checks_passed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brand;

    fn write_minimal_companions(root: &Path) {
        let dir = root.join("oem");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("companions.toml"),
            r#"
schema_version = 1
[companions.whisper_model]
version = "base-q5_1"
relative_install_path = "models/ggml-base-q5_1.bin"
sha256 = "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898"

[companions.whisper_cli_win_x64]
version = "b5907"
relative_install_path = "whisper/whisper-cli.exe"
archive_sha256 = "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b"

[companions.coreutils_win_x64]
version = "2026.9.3"
relative_install_path = "coreutils/coreutils.exe"
sha256 = "ce0b117da06f8df2c221b2ab1a8a06f0c8ef5002ffab84912b8e2dcbe3263f8a"

[companions.inno_setup_win_x64]
version = "7.1.1"
relative_install_path = "build-tool/ISCC.exe"
sha256 = "8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0"
"#,
        )
        .unwrap();
    }

    #[test]
    fn doctor_rejects_oem_bundle_reusing_upstream_windows_app_id() {
        let tmp = tempfile::tempdir().unwrap();
        write_minimal_companions(tmp.path());
        let brand_path = tmp.path().join("oem/brand.toml");
        fs::write(
            &brand_path,
            r#"
[brand]
name = "Anyong"
slug = "anyong"
bundle_id = "cn.aizhuliren.anyong.desktop"
[distribution]
homepage_url = "https://cnb.cool/aizhuliren/xgic/anyong-agent"
windows_app_id = "{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}"
"#,
        )
        .unwrap();
        let resolved =
            brand::resolve_brand_config_with_env(tmp.path(), &brand_path, false).unwrap();
        let err = run_oem_doctor(tmp.path(), &brand_path, &resolved).unwrap_err();
        assert!(
            err.to_string().contains("windows_app_id"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn doctor_rejects_intranet_update_host_missing_from_allow_hosts() {
        let tmp = tempfile::tempdir().unwrap();
        write_minimal_companions(tmp.path());
        let brand_path = tmp.path().join("oem/brand.toml");
        fs::write(
            &brand_path,
            r#"
[brand]
name = "Anyong"
slug = "anyong"
bundle_id = "cn.aizhuliren.anyong.desktop"
[distribution]
homepage_url = "https://cnb.cool/aizhuliren/xgic/anyong-agent"
windows_app_id = ""
[network]
mode = "intranet"
allow_hosts = "192.168.1.47,cnb.cool"
[updates]
channel = "internal_server"
base_url = "https://192.168.1.49:8010/v1/AUTH_s3/soft"
[provider]
name = "GW"
base_url = "http://192.168.1.47:9010/v1"
model = "deepseek-v4-flash"
"#,
        )
        .unwrap();
        let resolved =
            brand::resolve_brand_config_with_env(tmp.path(), &brand_path, false).unwrap();
        let err = run_oem_doctor(tmp.path(), &brand_path, &resolved).unwrap_err();
        assert!(
            err.to_string().contains("192.168.1.49"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn doctor_accepts_clean_oem_config_with_derived_uuidv5_and_matching_allow_hosts() {
        let tmp = tempfile::tempdir().unwrap();
        write_minimal_companions(tmp.path());
        let brand_path = tmp.path().join("oem/brand.toml");
        fs::write(
            &brand_path,
            r#"
[brand]
name = "Anyong"
slug = "anyong"
bundle_id = "cn.aizhuliren.anyong.desktop"
[distribution]
homepage_url = "https://cnb.cool/aizhuliren/xgic/anyong-agent"
windows_app_id = ""
[network]
mode = "intranet"
allow_hosts = "192.168.1.47,192.168.1.49,cnb.cool,*.cnb.cool"
[updates]
channel = "internal_server"
base_url = "https://192.168.1.49:8010/v1/AUTH_s3/soft"
[provider]
name = "GW"
base_url = "http://192.168.1.47:9010/v1"
model = "deepseek-v4-flash"
"#,
        )
        .unwrap();
        let resolved =
            brand::resolve_brand_config_with_env(tmp.path(), &brand_path, false).unwrap();
        let report = run_oem_doctor(tmp.path(), &brand_path, &resolved).unwrap();
        assert_ne!(report.resolved_windows_app_id, UPSTREAM_WINDOWS_APP_ID);
        assert_eq!(report.companion_count, 4);
    }

    #[test]
    fn doctor_scans_extracted_cnb_package_script_for_companion_hashes() {
        let tmp = tempfile::tempdir().unwrap();
        write_minimal_companions(tmp.path());
        let brand_path = tmp.path().join("oem/brand.toml");
        fs::write(
            &brand_path,
            r#"
[brand]
name = "Anyong"
slug = "anyong"
bundle_id = "cn.aizhuliren.anyong.desktop"
[distribution]
windows_app_id = ""
"#,
        )
        .unwrap();
        fs::write(
            tmp.path().join(".cnb.yml"),
            "main:\n  push:\n    - stages:\n        - script: pwsh -File scripts/windows/ci-package.ps1\n",
        )
        .unwrap();
        let win_scripts = tmp.path().join("scripts/windows");
        fs::create_dir_all(&win_scripts).unwrap();
        fs::write(
            win_scripts.join("ci-package.ps1"),
            r#"
$whisperModel = "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898"
$whisperCli = "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b"
$coreutils = "ce0b117da06f8df2c221b2ab1a8a06f0c8ef5002ffab84912b8e2dcbe3263f8a"
$inno = "8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0"
$bin = "whisper/whisper-cli.exe"
"#,
        )
        .unwrap();
        let resolved =
            brand::resolve_brand_config_with_env(tmp.path(), &brand_path, false).unwrap();
        let report = run_oem_doctor(tmp.path(), &brand_path, &resolved).unwrap();
        assert!(report.checks_passed >= 5);
    }
}
