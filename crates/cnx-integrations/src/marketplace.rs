//! Remote GitHub `marketplace.json` curated catalog discovery, caching, and one-click installer.

use anyhow::{bail, Context, Result};
use cnx_mcp::{McpServerConfig, McpTransport};
use cnx_providers::proxy::ProxyConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_MARKETPLACE_REPO: &str = "vibeunion/codex-native-marketplace";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarketplaceItemKind {
    #[default]
    Skill,
    Mcp,
    Plugin,
    Agent,
    Prompt,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketplaceMcpSpec {
    pub command: String,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub transport: Option<String>,
    pub env_hints: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketplaceItem {
    pub id: String,
    pub kind: MarketplaceItemKind,
    pub name: String,
    pub name_zh: String,
    pub name_en: String,
    pub description: String,
    pub description_zh: String,
    pub description_en: String,
    pub category: String,
    pub category_zh: String,
    pub category_en: String,
    pub version: String,
    pub author: String,
    pub path: String,
    pub repository: Option<String>,
    pub tags: Vec<String>,
    pub mcp: Option<MarketplaceMcpSpec>,
}

impl MarketplaceItem {
    pub fn localized_name(&self, chinese: bool) -> &str {
        if chinese {
            first_non_empty(&self.name_zh, first_non_empty(&self.name, &self.name_en))
        } else {
            first_non_empty(&self.name_en, first_non_empty(&self.name, &self.name_zh))
        }
    }

    pub fn localized_description(&self, chinese: bool) -> &str {
        if chinese {
            first_non_empty(
                &self.description_zh,
                first_non_empty(&self.description, &self.description_en),
            )
        } else {
            first_non_empty(
                &self.description_en,
                first_non_empty(&self.description, &self.description_zh),
            )
        }
    }

    pub fn localized_category(&self, chinese: bool) -> &str {
        if chinese {
            first_non_empty(
                &self.category_zh,
                first_non_empty(&self.category, &self.category_en),
            )
        } else {
            first_non_empty(
                &self.category_en,
                first_non_empty(&self.category, &self.category_zh),
            )
        }
    }
}

fn first_non_empty<'a>(primary: &'a str, fallback: &'a str) -> &'a str {
    if primary.trim().is_empty() {
        fallback
    } else {
        primary
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketplaceIndex {
    pub schema_version: u32,
    pub name: String,
    pub name_zh: String,
    pub name_en: String,
    pub description: String,
    pub description_zh: String,
    pub description_en: String,
    pub repository: String,
    pub generated_at: String,
    pub items: Vec<MarketplaceItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketplaceSource {
    GitHubRepo {
        owner: String,
        repo: String,
        branch: String,
    },
    DirectIndexUrl(String),
}

impl MarketplaceSource {
    pub fn git_clone_url(&self) -> Option<String> {
        match self {
            Self::GitHubRepo { owner, repo, .. } => {
                Some(format!("https://github.com/{owner}/{repo}.git"))
            }
            Self::DirectIndexUrl(_) => None,
        }
    }
}

pub fn parse_marketplace_repo(input: &str) -> Result<MarketplaceSource> {
    let trimmed = input.trim();
    let effective = if trimmed.is_empty() {
        DEFAULT_MARKETPLACE_REPO
    } else {
        trimmed
    };

    if effective.starts_with("http://") || effective.starts_with("https://") {
        let parsed = reqwest::Url::parse(effective).context("Invalid marketplace URL")?;
        let host = parsed.host_str().unwrap_or("");
        if host.eq_ignore_ascii_case("github.com") {
            let mut segs: Vec<&str> = parsed
                .path_segments()
                .map(|it| it.filter(|s| !s.is_empty()).collect())
                .unwrap_or_default();
            if segs.len() >= 2 {
                let owner = segs.remove(0).to_string();
                let repo = segs.remove(0).trim_end_matches(".git").to_string();
                let branch = if segs.len() >= 2 && segs[0] == "tree" {
                    segs[1].to_string()
                } else {
                    "main".to_string()
                };
                if !owner.is_empty() && !repo.is_empty() {
                    return Ok(MarketplaceSource::GitHubRepo {
                        owner,
                        repo,
                        branch,
                    });
                }
            }
        }
        if effective.ends_with(".json") {
            return Ok(MarketplaceSource::DirectIndexUrl(effective.to_string()));
        }
        bail!("Unsupported marketplace URL: {effective}");
    }

    let (slug, branch) = match effective.split_once('@') {
        Some((s, b)) => {
            let b = b.trim();
            if b.is_empty() {
                bail!("Marketplace branch after '@' cannot be empty");
            }
            (s.trim(), b.to_string())
        }
        None => (effective, "main".to_string()),
    };
    let parts: Vec<&str> = slug.split('/').filter(|s| !s.trim().is_empty()).collect();
    if parts.len() != 2 {
        bail!("Marketplace repo must be 'owner/repo', 'owner/repo@branch', or GitHub URL");
    }
    Ok(MarketplaceSource::GitHubRepo {
        owner: parts[0].trim().to_string(),
        repo: parts[1].trim().trim_end_matches(".git").to_string(),
        branch,
    })
}

pub fn raw_index_url(repo_spec: &str) -> Result<String> {
    match parse_marketplace_repo(repo_spec)? {
        MarketplaceSource::GitHubRepo {
            owner,
            repo,
            branch,
        } => Ok(format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/{branch}/marketplace.json"
        )),
        MarketplaceSource::DirectIndexUrl(url) => Ok(url),
    }
}

pub fn raw_file_url(repo_spec: &str, rel_path: &str) -> Result<String> {
    let clean_rel = rel_path.trim().replace('\\', "/");
    if clean_rel.is_empty() || clean_rel.starts_with('/') {
        bail!("Marketplace asset path must be a non-empty relative path");
    }
    for segment in clean_rel.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            bail!("Invalid relative segment in marketplace path: {rel_path}");
        }
    }

    match parse_marketplace_repo(repo_spec)? {
        MarketplaceSource::GitHubRepo {
            owner,
            repo,
            branch,
        } => Ok(format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{clean_rel}"
        )),
        MarketplaceSource::DirectIndexUrl(index_url) => {
            let base = index_url
                .rsplit_once('/')
                .map(|(prefix, _)| prefix)
                .ok_or_else(|| anyhow::anyhow!("Cannot resolve relative path from {index_url}"))?;
            Ok(format!("{base}/{clean_rel}"))
        }
    }
}

fn looks_like_html_error_page(body: &str) -> bool {
    let head = body.trim_start();
    let prefix: String = head.chars().take(64).collect();
    let lower = prefix.to_ascii_lowercase();
    lower.starts_with("<!doctype html") || lower.starts_with("<html")
}

pub async fn fetch_marketplace_index(
    repo_spec: &str,
    proxy: &ProxyConfig,
) -> Result<MarketplaceIndex> {
    let raw_url = raw_index_url(repo_spec)?;
    let candidates = proxy.github_url_candidates(&raw_url);
    let client = proxy.build_reqwest_client_with_connect_timeout(12, 6)?;

    let mut errors = Vec::new();
    for url in &candidates {
        match client
            .get(url)
            .header("Accept", "application/json")
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                let body = cnx_providers::proxy::read_response_text_bounded(resp, 4 * 1024 * 1024)
                    .await
                    .unwrap_or_default();
                if !status.is_success() {
                    errors.push(format!("{url}: HTTP {status}"));
                    continue;
                }
                match serde_json::from_str::<MarketplaceIndex>(&body) {
                    Ok(idx) => return Ok(idx),
                    Err(err) => {
                        errors.push(format!("{url}: invalid marketplace.json ({err})"));
                    }
                }
            }
            Err(err) => errors.push(format!("{url}: {err}")),
        }
    }

    bail!(
        "Failed to fetch marketplace index from {} endpoint(s) (direct + gh-proxy fallbacks): {}",
        candidates.len(),
        errors.join(" | ")
    )
}

pub fn load_cached_index(path: &Path) -> Option<MarketplaceIndex> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<MarketplaceIndex>(&bytes).ok()
}

pub fn save_cached_index(path: &Path, index: &MarketplaceIndex) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let encoded = serde_json::to_vec_pretty(index)?;
    fs::write(path, encoded)?;
    Ok(())
}

pub fn build_marketplace_mcp_config(item: &MarketplaceItem) -> Result<McpServerConfig> {
    let spec = item
        .mcp
        .as_ref()
        .context("Marketplace item does not include an MCP specification")?;
    let mut env = HashMap::new();
    for key in &spec.env_hints {
        if !key.trim().is_empty() {
            env.insert(key.trim().to_string(), String::new());
        }
    }

    let transport = match spec.transport.as_deref() {
        Some("sse") => McpTransport::Sse,
        Some("streamable_http") | Some("http") => McpTransport::StreamableHttp,
        _ if spec.url.as_deref().is_some_and(|u| !u.trim().is_empty()) => {
            McpTransport::StreamableHttp
        }
        _ => McpTransport::Stdio,
    };

    let command = match spec.command.trim() {
        "npx" if cfg!(target_os = "windows") => "npx.cmd".to_string(),
        "uvx" if cfg!(target_os = "windows") => "uvx.exe".to_string(),
        other => other.to_string(),
    };

    let display_name = first_non_empty(&item.name_en, &item.name).to_string();
    Ok(McpServerConfig {
        id: item.id.clone(),
        name: if display_name.is_empty() {
            item.id.clone()
        } else {
            display_name
        },
        transport,
        command,
        args: spec.args.clone(),
        url: spec.url.clone().unwrap_or_default(),
        env,
        enabled: false,
        source: Some("marketplace".into()),
        ..Default::default()
    })
}

pub async fn install_marketplace_text_asset(
    repo_spec: &str,
    rel_path: &str,
    dest_file: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let raw_url = raw_file_url(repo_spec, rel_path)?;
    let candidates = proxy.github_url_candidates(&raw_url);
    let client = proxy.build_reqwest_client_with_connect_timeout(15, 6)?;
    let expect_non_html = rel_path.ends_with(".md") || rel_path.ends_with(".json");

    let mut errors = Vec::new();
    for url in &candidates {
        match client.get(url).send().await {
            Ok(resp) => {
                let status = resp.status();
                let body = cnx_providers::proxy::read_response_text_bounded(resp, 2 * 1024 * 1024)
                    .await
                    .unwrap_or_default();
                if !status.is_success() {
                    errors.push(format!("{url}: HTTP {status}"));
                    continue;
                }
                if expect_non_html && looks_like_html_error_page(&body) {
                    errors.push(format!("{url}: returned HTML error page instead of asset"));
                    continue;
                }
                if let Some(parent) = dest_file.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(dest_file, body)?;
                return Ok(dest_file.to_path_buf());
            }
            Err(err) => errors.push(format!("{url}: {err}")),
        }
    }

    bail!(
        "Failed to download marketplace asset '{}' from {} endpoint(s): {}",
        rel_path,
        candidates.len(),
        errors.join(" | ")
    )
}

fn clean_asset_slug(id: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in id.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let out = slug.trim_matches('-').to_string();
    if out.is_empty() {
        "marketplace-item".into()
    } else {
        out
    }
}

pub async fn install_marketplace_skill(
    repo_spec: &str,
    item: &MarketplaceItem,
    skills_root: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let slug = clean_asset_slug(&item.id);
    let dest = skills_root.join(slug).join("SKILL.md");
    install_marketplace_text_asset(repo_spec, &item.path, &dest, proxy).await
}

pub async fn install_marketplace_agent(
    repo_spec: &str,
    item: &MarketplaceItem,
    agents_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let slug = clean_asset_slug(&item.id);
    let dest = agents_dir.join(format!("{slug}.md"));
    install_marketplace_text_asset(repo_spec, &item.path, &dest, proxy).await
}

pub async fn install_marketplace_prompt(
    repo_spec: &str,
    item: &MarketplaceItem,
    prompts_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let slug = clean_asset_slug(&item.id);
    let dest = prompts_dir.join(format!("{slug}.md"));
    install_marketplace_text_asset(repo_spec, &item.path, &dest, proxy).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_marketplace_sources_and_rejects_traversal() {
        assert_eq!(
            parse_marketplace_repo("").unwrap(),
            MarketplaceSource::GitHubRepo {
                owner: "vibeunion".into(),
                repo: "codex-native-marketplace".into(),
                branch: "main".into(),
            }
        );
        assert_eq!(
            parse_marketplace_repo("acme/skills@v2").unwrap(),
            MarketplaceSource::GitHubRepo {
                owner: "acme".into(),
                repo: "skills".into(),
                branch: "v2".into(),
            }
        );
        assert_eq!(
            raw_index_url("https://github.com/acme/market.git").unwrap(),
            "https://raw.githubusercontent.com/acme/market/main/marketplace.json"
        );
        assert_eq!(
            raw_file_url("acme/market", "skills/audit/SKILL.md").unwrap(),
            "https://raw.githubusercontent.com/acme/market/main/skills/audit/SKILL.md"
        );
        assert!(raw_file_url("acme/market", "../secrets.txt").is_err());
        assert!(raw_file_url("acme/market", "/etc/passwd").is_err());

        let proxy = ProxyConfig::default();
        let idx_url = raw_index_url("").unwrap();
        let candidates = proxy.github_url_candidates(&idx_url);
        assert_eq!(
            candidates,
            vec!["https://raw.githubusercontent.com/vibeunion/codex-native-marketplace/main/marketplace.json"]
        );
        let opted_in_proxy = ProxyConfig {
            enable_builtin_gh_mirrors: true,
            ..Default::default()
        };
        let opted_in_candidates = opted_in_proxy.github_url_candidates(&idx_url);
        assert!(opted_in_candidates
            .iter()
            .any(|u| u.starts_with("https://gh-proxy.com/https://raw.githubusercontent.com/")));
        assert!(looks_like_html_error_page("  <!DOCTYPE html><html></html>"));
        assert!(!looks_like_html_error_page("---\nname: skill\n---\n"));
    }

    #[test]
    fn builds_mcp_config_and_roundtrips_cache() {
        let item = MarketplaceItem {
            id: "playwright".into(),
            kind: MarketplaceItemKind::Mcp,
            name: "Playwright".into(),
            name_zh: "Playwright 浏览器自动化".into(),
            name_en: "Playwright MCP".into(),
            description: "Browser automation".into(),
            description_zh: "浏览器端到端自动化".into(),
            description_en: "Browser E2E automation".into(),
            category: "Browser".into(),
            category_zh: "浏览器".into(),
            category_en: "Browser".into(),
            version: "1.0.0".into(),
            author: "vibeunion".into(),
            path: "mcp/playwright.json".into(),
            repository: None,
            tags: vec!["browser".into()],
            mcp: Some(MarketplaceMcpSpec {
                command: "npx".into(),
                args: vec!["-y".into(), "@playwright/mcp@latest".into()],
                url: None,
                transport: None,
                env_hints: vec!["DEMO_KEY".into()],
            }),
        };

        assert_eq!(item.localized_name(true), "Playwright 浏览器自动化");
        assert_eq!(item.localized_name(false), "Playwright MCP");
        let cfg = build_marketplace_mcp_config(&item).unwrap();
        assert_eq!(cfg.id, "playwright");
        assert!(cfg.env.contains_key("DEMO_KEY"));
        assert!(!cfg.enabled);

        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("marketplace_cache.json");
        let index = MarketplaceIndex {
            schema_version: 1,
            name: "Test Market".into(),
            items: vec![item],
            ..Default::default()
        };
        save_cached_index(&cache_path, &index).unwrap();
        let loaded = load_cached_index(&cache_path).unwrap();
        assert_eq!(loaded, index);
    }

    #[test]
    fn repo_marketplace_template_json_deserializes_with_bilingual_entries() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let market_json = manifest_dir.join("../../marketplace/marketplace.json");
        if !market_json.is_file() {
            return;
        }
        let raw = fs::read_to_string(&market_json).unwrap();
        let idx: MarketplaceIndex = serde_json::from_str(&raw).unwrap();
        assert!(!idx.items.is_empty());
        for kind in [
            MarketplaceItemKind::Skill,
            MarketplaceItemKind::Mcp,
            MarketplaceItemKind::Plugin,
            MarketplaceItemKind::Agent,
            MarketplaceItemKind::Prompt,
        ] {
            assert!(
                idx.items.iter().any(|i| i.kind == kind),
                "missing kind {kind:?} in marketplace.json"
            );
        }
        for item in &idx.items {
            assert!(
                !item.name_zh.trim().is_empty(),
                "missing name_zh: {}",
                item.id
            );
            assert!(
                !item.name_en.trim().is_empty(),
                "missing name_en: {}",
                item.id
            );
            assert!(
                !item.description_zh.trim().is_empty(),
                "missing description_zh: {}",
                item.id
            );
            assert!(
                !item.description_en.trim().is_empty(),
                "missing description_en: {}",
                item.id
            );
        }
    }
}
