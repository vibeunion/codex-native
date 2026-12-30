mod brand;
mod doctor;
mod icons;

use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    if let Some(runtime_manifest) = std::env::var_os("CARGO_MANIFEST_DIR") {
        if let Some(root) = Path::new(&runtime_manifest).parent().and_then(Path::parent) {
            if root.join("Cargo.toml").is_file() {
                return root.to_path_buf();
            }
        }
    }
    if let Ok(mut dir) = std::env::current_dir() {
        loop {
            if dir.join("oem").join("brand.toml").is_file() && dir.join("Cargo.toml").is_file() {
                return dir;
            }
            if !dir.pop() {
                break;
            }
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn usage() -> &'static str {
    "oem-prepare [--repo-root PATH] [--config PATH] [--github-env PATH] [--skip-icons] [--doctor]\n\
     oem-prepare --release-manifest DIR\n\n\
     Python-free OEM brand/icon preparation & production-readiness doctor for Codex Native."
}

struct Args {
    repo_root: Option<PathBuf>,
    config: Option<PathBuf>,
    github_env: Option<PathBuf>,
    skip_icons: bool,
    doctor_only: bool,
    release_manifest: Option<PathBuf>,
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        repo_root: None,
        config: None,
        github_env: None,
        skip_icons: false,
        doctor_only: false,
        release_manifest: None,
    };
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--repo-root" => {
                args.repo_root = Some(PathBuf::from(
                    iter.next().context("--repo-root requires a path")?,
                ));
            }
            "--config" => {
                args.config = Some(PathBuf::from(
                    iter.next().context("--config requires a path")?,
                ));
            }
            "--github-env" => {
                args.github_env = Some(PathBuf::from(
                    iter.next().context("--github-env requires a path")?,
                ));
            }
            "--skip-icons" => args.skip_icons = true,
            "--doctor" => args.doctor_only = true,
            "--release-manifest" => {
                args.release_manifest = Some(PathBuf::from(
                    iter.next()
                        .context("--release-manifest requires a directory")?,
                ));
            }
            "--help" | "-h" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => bail!("Unknown argument: {other}\n{}", usage()),
        }
    }
    Ok(args)
}

fn main() -> Result<()> {
    let args = parse_args()?;
    if let Some(dir) = args.release_manifest {
        let path = brand::write_release_manifest(&dir)?;
        println!("Wrote release manifest {}", path.display());
        return Ok(());
    }
    let repo_root = args.repo_root.unwrap_or_else(workspace_root);
    let config_path = args
        .config
        .unwrap_or_else(|| repo_root.join("oem").join("brand.toml"));
    let mut resolved: BTreeMap<String, String> =
        brand::resolve_brand_config(&repo_root, &config_path)?;
    if args.doctor_only {
        let report = doctor::run_oem_doctor(&repo_root, &config_path, &resolved)?;
        println!(
            "OEM doctor OK: slug={} bundle_id={} windows_app_id={} companions={} checks_passed={}",
            report.brand_slug,
            report.bundle_id,
            report.resolved_windows_app_id,
            report.companion_count,
            report.checks_passed
        );
        return Ok(());
    }
    if !args.skip_icons {
        match brand::load_logo_bytes(&repo_root, &resolved["APP_LOGO_PATH"])? {
            Some(logo_bytes) => {
                icons::generate_oem_icons(&repo_root, &logo_bytes)?;
                resolved.insert("APP_HAS_CUSTOM_LOGO".into(), "1".into());
            }
            None => {
                let has_logo = repo_root
                    .join("crates")
                    .join("cnx-desktop")
                    .join("assets")
                    .join("oem-logo.png")
                    .is_file();
                resolved.insert(
                    "APP_HAS_CUSTOM_LOGO".into(),
                    if has_logo { "1" } else { "0" }.into(),
                );
            }
        }
    }
    if let Some(env_path) = args.github_env {
        brand::write_env_lines(&env_path, &resolved)?;
    }
    for (key, value) in resolved {
        println!("{key}={value}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brand_resolution_matches_python_defaults_and_uuidv5() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("oem/brand.toml");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(
            &config,
            r#"
[brand]
name = "Codex Native"
slug = "codex-native"
bundle_id = "com.native.desktop"
[distribution]
github_repo = "vibeunion/codex-native"
homepage_url = "https://github.com/vibeunion/codex-native"
windows_app_id = "{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}"
"#,
        )
        .unwrap();
        let resolved = brand::resolve_brand_config_with_env(root.path(), &config, false).unwrap();
        assert_eq!(resolved["APP_BRAND_NAME"], "Codex Native");
        assert_eq!(resolved["APP_SLUG"], "codex-native");
        assert_eq!(
            resolved["APP_WINDOWS_APP_ID"],
            "{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}"
        );
        assert_eq!(
            resolved["APP_HOMEPAGE_URL"],
            "https://github.com/vibeunion/codex-native"
        );
    }

    #[test]
    fn helpers_match_expected_slug_scheme_and_timestamp() {
        assert_eq!(brand::slugify("  ACME Studio!! "), "acme-studio");
        assert_eq!(brand::sanitize_scheme("Acme_Studio"), "acmestudio");
        assert_eq!(
            brand::derive_windows_app_id("com.acme.desktop", ""),
            "{A1D40D09-59C1-5DE2-A7A4-1CD4457867A6}"
        );
    }

    #[test]
    fn workspace_oem_doctor_passes_on_live_repository() {
        let root = workspace_root();
        let config = root.join("oem/brand.toml");
        let resolved = brand::resolve_brand_config_with_env(&root, &config, false).unwrap();
        let report = doctor::run_oem_doctor(&root, &config, &resolved).unwrap();
        assert!(report.companion_count >= 4);
    }
}
