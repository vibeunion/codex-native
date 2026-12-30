use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use cnx_providers::proxy::ProxyConfig;

use super::discovery::{parse_manifest, slugify};
use super::{
    load_managed_plugins_state, save_managed_plugins_state, validate_plugin_segment,
    CodexMarketplaceConfig, CodexMarketplaceSourceType, CodexPluginSource,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketplaceSyncOutcome {
    pub marketplace_name: String,
    pub revision: Option<String>,
    pub installed_plugins: Vec<String>,
}

pub(super) fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fn copy_inner(src: &Path, dst: &Path, depth: usize, count: &mut usize) -> Result<()> {
        anyhow::ensure!(depth <= 32, "Plugin directory nesting exceeds safety limit");
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() || entry.file_name() == ".git" {
                continue;
            }
            *count += 1;
            anyhow::ensure!(*count <= 8192, "Plugin file count exceeds safety limit");
            let src_path = entry.path();
            let target = dst.join(entry.file_name());
            if file_type.is_dir() {
                copy_inner(&src_path, &target, depth + 1, count)?;
            } else if file_type.is_file() {
                fs::copy(&src_path, &target)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if src_path.extension().and_then(|e| e.to_str()) == Some("sh") {
                        if let Ok(meta) = fs::metadata(&target) {
                            let mut perms = meta.permissions();
                            perms.set_mode(perms.mode() | 0o755);
                            let _ = fs::set_permissions(&target, perms);
                        }
                    }
                }
            }
        }
        Ok(())
    }
    let mut count = 0usize;
    copy_inner(src, dst, 0, &mut count)
}

pub(crate) fn normalize_git_clone_urls(
    raw: &str,
    proxy: &ProxyConfig,
) -> Result<(String, Vec<String>)> {
    let trimmed = raw.trim();
    anyhow::ensure!(!trimmed.is_empty(), "Marketplace Git URL must not be empty");
    if trimmed.contains("::") {
        bail!("Git transport helper prefixes (such as ext::) are forbidden in marketplace URLs");
    }
    let raw_url = if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        let parsed = crate::marketplace::validate_safe_marketplace_http_url(trimmed)?;
        parsed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("git@") {
        let Some((host, path)) = rest.split_once(':') else {
            bail!("Invalid SSH Git marketplace URL: {trimmed}");
        };
        if host.is_empty()
            || path.is_empty()
            || host.starts_with('-')
            || host.contains('@')
            || host.contains('/')
            || host.contains('\\')
            || host.chars().any(char::is_whitespace)
        {
            bail!("Unsafe SSH host in Git marketplace URL: {trimmed}");
        }
        trimmed.to_string()
    } else if trimmed.starts_with("file://") || Path::new(trimmed).exists() {
        trimmed.to_string()
    } else if !trimmed.contains("://") && !trimmed.contains('@') && trimmed.split('/').count() == 2
    {
        let mut parts = trimmed.split('/');
        let owner = parts.next().unwrap_or("").trim();
        let repo = parts.next().unwrap_or("").trim();
        if owner.is_empty()
            || repo.is_empty()
            || owner == "."
            || owner == ".."
            || repo == "."
            || repo == ".."
        {
            bail!("Invalid owner/repo marketplace slug: {trimmed}");
        }
        format!("https://github.com/{owner}/{repo}.git")
    } else {
        bail!("Unsupported Git marketplace URL: {trimmed}");
    };
    let candidates = proxy.github_url_candidates_prioritized(&raw_url);
    for cand in &candidates {
        if cand.starts_with("https://") || cand.starts_with("http://") {
            crate::marketplace::validate_safe_marketplace_http_url(cand)?;
        }
    }
    Ok((raw_url, candidates))
}

pub fn sync_git_marketplace(
    codex_home: &Path,
    mp: &CodexMarketplaceConfig,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    sync_git_marketplace_into_cache_dir(&codex_home.join("plugins").join("cache"), mp, proxy)
}

pub fn sync_git_marketplace_to_managed(
    managed_plugins_root: &Path,
    mp: &CodexMarketplaceConfig,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    let outcome =
        sync_git_marketplace_into_cache_dir(&managed_plugins_root.join("cache"), mp, proxy)?;
    let mut state = load_managed_plugins_state(managed_plugins_root);
    let mut updated_mp = mp.clone();
    updated_mp.source_origin = CodexPluginSource::ManagedLocal;
    if let Some(ref rev) = outcome.revision {
        updated_mp.last_revision = Some(rev.clone());
    }
    if let Some(existing) = state
        .marketplaces
        .iter_mut()
        .find(|m| m.name == updated_mp.name)
    {
        if !updated_mp.sparse_paths.is_empty() && !existing.sparse_paths.is_empty() {
            let mut merged = existing.sparse_paths.clone();
            for sp in &updated_mp.sparse_paths {
                if !merged.contains(sp) {
                    merged.push(sp.clone());
                }
            }
            updated_mp.sparse_paths = merged;
        }
        *existing = updated_mp;
    } else {
        state.marketplaces.push(updated_mp);
    }
    for pid in &outcome.installed_plugins {
        state.enabled.entry(pid.clone()).or_insert(true);
    }
    save_managed_plugins_state(managed_plugins_root, &state)?;
    Ok(outcome)
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn validate_git_arg_token(raw: &str, field: &str, allow_spaces: bool) -> Result<()> {
    let trimmed = raw.trim();
    anyhow::ensure!(!trimmed.is_empty(), "{field} must not be empty");
    anyhow::ensure!(!trimmed.starts_with('-'), "{field} must not start with '-'");
    anyhow::ensure!(
        !trimmed.contains('\0') && !trimmed.contains('\r') && !trimmed.contains('\n'),
        "{field} contains invalid control characters"
    );
    if !allow_spaces {
        anyhow::ensure!(
            !trimmed.chars().any(char::is_whitespace),
            "{field} must not contain whitespace"
        );
    }
    Ok(())
}

fn sync_git_marketplace_into_cache_dir(
    cache_root: &Path,
    mp: &CodexMarketplaceConfig,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    if mp.source_type != CodexMarketplaceSourceType::Git {
        bail!(
            "Marketplace '{}' is local and does not support Git sync",
            mp.name
        );
    }
    validate_git_arg_token(&mp.source, "Marketplace Git URL", true)?;
    if let Some(git_ref) = mp
        .git_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        validate_git_arg_token(git_ref, "Marketplace git_ref", false)?;
    }
    for sp in &mp.sparse_paths {
        validate_git_arg_token(sp, "Marketplace sparse_path", true)?;
        anyhow::ensure!(
            !Path::new(sp).components().any(|c| matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )),
            "Invalid sparse_path '{sp}'"
        );
    }

    let (raw_clone_url, clone_candidates) = normalize_git_clone_urls(&mp.source, proxy)?;
    for candidate in &clone_candidates {
        validate_git_arg_token(candidate, "Marketplace clone URL", true)?;
    }
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!(
        "codex-mp-sync-{}-{seq}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _tmp_guard = TempDirGuard(tmp_dir.clone());

    let mut clone_errors = Vec::new();
    let mut cloned = false;
    for clone_url in &clone_candidates {
        let _ = fs::remove_dir_all(&tmp_dir);
        let mut cmd = Command::new("git");
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.args(["-c", "protocol.ext.allow=never"]);
        if clone_url.starts_with("https://") {
            cmd.args(["-c", "protocol.allow=https"]);
        } else if clone_url.starts_with("http://") {
            cmd.args(["-c", "protocol.allow=http:https"]);
        }
        cmd.arg("clone").arg("--depth").arg("1");
        if !mp.sparse_paths.is_empty() {
            cmd.arg("--filter=blob:none").arg("--sparse");
        }
        if let Some(git_ref) = mp
            .git_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            cmd.arg("--branch").arg(git_ref);
        }
        cmd.arg("--").arg(clone_url).arg(&tmp_dir);
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.env("GIT_HTTP_LOW_SPEED_LIMIT", "1000");
        cmd.env("GIT_HTTP_LOW_SPEED_TIME", "10");
        proxy.apply_to_command(&mut cmd);

        match crate::worktree::run_cmd_bounded(
            &mut cmd,
            "git clone",
            None,
            std::time::Duration::from_secs(60),
            256 * 1024,
            256 * 1024,
        ) {
            Ok(out) if out.status.success() => {
                cnx_providers::proxy::record_candidate_outcome(&raw_clone_url, clone_url, true);
                cloned = true;
                break;
            }
            Ok(out) => {
                cnx_providers::proxy::record_candidate_outcome(&raw_clone_url, clone_url, false);
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                clone_errors.push(format!("{clone_url}: {stderr}"));
            }
            Err(err) => {
                cnx_providers::proxy::record_candidate_outcome(&raw_clone_url, clone_url, false);
                clone_errors.push(format!("{clone_url}: {err}"));
            }
        }
    }

    if !cloned {
        bail!("git clone failed: {}", clone_errors.join(" | "));
    }

    if !mp.sparse_paths.is_empty() {
        let mut sp_cmd = Command::new("git");
        cnx_protocol::process::hide_std_console_window(&mut sp_cmd);
        sp_cmd
            .current_dir(&tmp_dir)
            .arg("sparse-checkout")
            .arg("set")
            .arg("--")
            .args(&mp.sparse_paths)
            .env("GIT_TERMINAL_PROMPT", "0");
        proxy.apply_to_command(&mut sp_cmd);
        let _ = crate::worktree::run_cmd_bounded(
            &mut sp_cmd,
            "git sparse-checkout",
            None,
            std::time::Duration::from_secs(30),
            64 * 1024,
            64 * 1024,
        );
    }

    let mut rev_cmd = Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut rev_cmd);
    rev_cmd.current_dir(&tmp_dir).args(["rev-parse", "HEAD"]);
    let rev_out = crate::worktree::run_cmd_bounded(
        &mut rev_cmd,
        "git rev-parse",
        None,
        std::time::Duration::from_secs(10),
        16 * 1024,
        16 * 1024,
    )
    .ok();
    let revision = rev_out
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let scan_roots: Vec<PathBuf> = if mp.sparse_paths.is_empty() {
        vec![tmp_dir.clone()]
    } else {
        let scoped: Vec<PathBuf> = mp
            .sparse_paths
            .iter()
            .map(|sp| tmp_dir.join(sp))
            .filter(|p| p.is_dir())
            .collect();
        if scoped.is_empty() {
            vec![tmp_dir.clone()]
        } else {
            scoped
        }
    };

    let installed_plugins =
        install_plugins_from_roots_into_cache(&scan_roots, cache_root, &mp.name, &mp.source)?;

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(MarketplaceSyncOutcome {
        marketplace_name: mp.name.clone(),
        revision,
        installed_plugins,
    })
}

fn install_plugins_from_dir_into_cache(
    source_dir: &Path,
    cache_root: &Path,
    mp_name: &str,
    source_label: &str,
) -> Result<Vec<String>> {
    install_plugins_from_roots_into_cache(
        &[source_dir.to_path_buf()],
        cache_root,
        mp_name,
        source_label,
    )
}

fn install_plugins_from_roots_into_cache(
    roots: &[PathBuf],
    cache_root: &Path,
    mp_name: &str,
    source_label: &str,
) -> Result<Vec<String>> {
    let mp_seg = validate_plugin_segment(mp_name, "marketplace")?;
    let mut installed_plugins = Vec::new();
    let mut stack = roots.to_vec();
    let mut visited_dirs = 0usize;
    while let Some(dir) = stack.pop() {
        visited_dirs += 1;
        if visited_dirs > 4096 {
            bail!("Marketplace repository directory traversal exceeded safety limit");
        }
        if dir.join(".codex-plugin").join("plugin.json").is_file()
            || dir.join("plugin.json").is_file()
        {
            if let Some((mut manifest, _)) = parse_manifest(&dir) {
                if manifest.name.is_empty() {
                    manifest.name = dir
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("plugin")
                        .to_string();
                }
                let ver = if manifest.version.is_empty() {
                    "0.1.0".to_string()
                } else {
                    manifest.version.clone()
                };
                let name_seg = validate_plugin_segment(&manifest.name, "plugin name")?;
                let ver_seg = validate_plugin_segment(&ver, "plugin version")?;
                let dest_dir = cache_root.join(&mp_seg).join(&name_seg).join(&ver_seg);
                let stage_dir = cache_root
                    .join(&mp_seg)
                    .join(&name_seg)
                    .join(format!(".staging-{ver_seg}"));
                let _ = fs::remove_dir_all(&stage_dir);
                copy_dir_recursive(&dir, &stage_dir)?;
                let _ = fs::remove_dir_all(&dest_dir);
                fs::rename(&stage_dir, &dest_dir)?;
                installed_plugins.push(format!("{name_seg}@{mp_seg}"));
                continue;
            }
        }
        if let Ok(rd) = fs::read_dir(&dir) {
            for entry in rd.flatten() {
                if entry.file_type().is_ok_and(|ft| ft.is_dir()) && entry.file_name() != ".git" {
                    stack.push(entry.path());
                }
            }
        }
    }

    if installed_plugins.is_empty() {
        bail!(
            "No Codex plugins (.codex-plugin/plugin.json) found in '{}'",
            source_label
        );
    }
    installed_plugins.sort();
    installed_plugins.dedup();
    Ok(installed_plugins)
}

/// Offline import: install one local Codex plugin folder or a folder of plugins into managed storage.
pub fn install_local_plugins_to_managed(
    managed_plugins_root: &Path,
    name_opt: Option<&str>,
    local_dir: &Path,
) -> Result<MarketplaceSyncOutcome> {
    anyhow::ensure!(
        local_dir.is_dir(),
        "Local plugin folder does not exist: {}",
        local_dir.display()
    );
    let mp_name = name_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(slugify)
        .unwrap_or_else(|| {
            let tail = local_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("local-plugins");
            slugify(tail)
        });
    let label = local_dir.display().to_string();
    let installed_plugins = install_plugins_from_dir_into_cache(
        local_dir,
        &managed_plugins_root.join("cache"),
        &mp_name,
        &label,
    )?;

    let mut state = load_managed_plugins_state(managed_plugins_root);
    let updated_mp = CodexMarketplaceConfig {
        name: mp_name.clone(),
        source_type: CodexMarketplaceSourceType::Local,
        source: label,
        git_ref: None,
        sparse_paths: Vec::new(),
        last_updated: None,
        last_revision: None,
        source_origin: CodexPluginSource::ManagedLocal,
    };
    if let Some(existing) = state
        .marketplaces
        .iter_mut()
        .find(|m| m.name == updated_mp.name)
    {
        *existing = updated_mp;
    } else {
        state.marketplaces.push(updated_mp);
    }
    for pid in &installed_plugins {
        state.enabled.entry(pid.clone()).or_insert(true);
    }
    save_managed_plugins_state(managed_plugins_root, &state)?;

    Ok(MarketplaceSyncOutcome {
        marketplace_name: mp_name,
        revision: None,
        installed_plugins,
    })
}

fn build_git_marketplace_config(
    name_opt: Option<&str>,
    repo_url: &str,
    git_ref: Option<&str>,
    source_origin: CodexPluginSource,
) -> CodexMarketplaceConfig {
    let derived_name = name_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(slugify)
        .unwrap_or_else(|| {
            let tail = repo_url
                .trim()
                .trim_end_matches('/')
                .trim_end_matches(".git")
                .rsplit('/')
                .next()
                .unwrap_or("custom-marketplace");
            slugify(tail)
        });
    CodexMarketplaceConfig {
        name: derived_name,
        source_type: CodexMarketplaceSourceType::Git,
        source: repo_url.trim().to_string(),
        git_ref: git_ref.map(str::to_string),
        sparse_paths: Vec::new(),
        last_updated: None,
        last_revision: None,
        source_origin,
    }
}

pub fn install_marketplace_from_url(
    codex_home: &Path,
    name_opt: Option<&str>,
    repo_url: &str,
    git_ref: Option<&str>,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    let mp = build_git_marketplace_config(
        name_opt,
        repo_url,
        git_ref,
        CodexPluginSource::ExternalCodexHome,
    );
    sync_git_marketplace(codex_home, &mp, proxy)
}

pub fn install_marketplace_from_url_to_managed(
    managed_plugins_root: &Path,
    name_opt: Option<&str>,
    repo_url: &str,
    git_ref: Option<&str>,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    install_marketplace_plugin_subpath_to_managed(
        managed_plugins_root,
        name_opt,
        repo_url,
        git_ref,
        None,
        proxy,
    )
}

pub fn install_marketplace_plugin_subpath_to_managed(
    managed_plugins_root: &Path,
    name_opt: Option<&str>,
    repo_url: &str,
    git_ref: Option<&str>,
    plugin_subpath: Option<&str>,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    let mut mp =
        build_git_marketplace_config(name_opt, repo_url, git_ref, CodexPluginSource::ManagedLocal);
    if let Some(sub) = plugin_subpath.map(str::trim).filter(|s| !s.is_empty()) {
        mp.sparse_paths = vec![sub.to_string()];
    }
    sync_git_marketplace_to_managed(managed_plugins_root, &mp, proxy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_git_clone_urls_rejects_host_confusion_and_ext_transport() {
        let proxy = ProxyConfig::default();
        let host_confused = format!("{}github.com@127.0.0.1/acme/plugins.git", "https://");
        assert!(normalize_git_clone_urls(&host_confused, &proxy).is_err());
        assert!(normalize_git_clone_urls("ext::sh -c echo", &proxy).is_err());
        assert!(normalize_git_clone_urls("git@-oProxyCommand=id:acme/repo.git", &proxy).is_err());
        let (ok_url, _) = normalize_git_clone_urls("openai/skills", &proxy).unwrap();
        assert_eq!(ok_url, "https://github.com/openai/skills.git");
    }
}
