//! Remote GitHub `marketplace.json` curated catalog discovery, caching, and one-click installer.

use anyhow::{bail, Context, Result};
use cnx_mcp::{McpServerConfig, McpTransport};
use cnx_providers::proxy::{looks_like_html_error_page, record_candidate_outcome, ProxyConfig};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_MARKETPLACE_REPO: &str = "vibeunion/codex-native-marketplace";

pub fn default_marketplace_repo() -> String {
    cnx_protocol::AppIdentity::marketplace_repo()
}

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
    #[serde(default)]
    pub inline_content: Option<String>,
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

/// Strictly validates an HTTP(S) marketplace or Git repository URL (`0.173.0`), rejecting
/// embedded userinfo (`https://github.com@evil.example/...` host-confusion), backslashes,
/// query/fragment components, and non-HTTP(S) schemes.
pub fn validate_safe_marketplace_http_url(raw: &str) -> Result<reqwest::Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\\') {
        bail!("Invalid marketplace URL");
    }
    let parsed = reqwest::Url::parse(trimmed).context("Invalid marketplace URL")?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        bail!(
            "Marketplace URL must be a clean HTTP(S) URL without embedded credentials, query, or fragment"
        );
    }
    Ok(parsed)
}

pub fn parse_marketplace_repo(input: &str) -> Result<MarketplaceSource> {
    let trimmed = input.trim();
    let fallback = default_marketplace_repo();
    let effective = if trimmed.is_empty() {
        fallback.as_str()
    } else {
        trimmed
    };

    if effective.starts_with("http://") || effective.starts_with("https://") {
        let parsed = validate_safe_marketplace_http_url(effective)?;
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
                if !owner.is_empty()
                    && !repo.is_empty()
                    && owner != "."
                    && owner != ".."
                    && repo != "."
                    && repo != ".."
                {
                    return Ok(MarketplaceSource::GitHubRepo {
                        owner,
                        repo,
                        branch,
                    });
                }
            }
        }
        if parsed.path().ends_with(".json") {
            return Ok(MarketplaceSource::DirectIndexUrl(parsed.to_string()));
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

pub async fn fetch_marketplace_index(
    repo_spec: &str,
    proxy: &ProxyConfig,
) -> Result<MarketplaceIndex> {
    let raw_url = raw_index_url(repo_spec)?;
    let candidates = proxy.github_url_candidates_prioritized(&raw_url);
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
                    record_candidate_outcome(&raw_url, url, false);
                    errors.push(format!("{url}: HTTP {status}"));
                    continue;
                }
                if looks_like_html_error_page(&body) {
                    record_candidate_outcome(&raw_url, url, false);
                    errors.push(format!("{url}: returned HTML error page instead of JSON"));
                    continue;
                }
                match serde_json::from_str::<MarketplaceIndex>(&body) {
                    Ok(mut idx) => {
                        sanitize_marketplace_index_for_build(&mut idx);
                        record_candidate_outcome(&raw_url, url, true);
                        return Ok(idx);
                    }
                    Err(err) => {
                        errors.push(format!("{url}: invalid marketplace.json ({err})"));
                    }
                }
            }
            Err(err) => {
                record_candidate_outcome(&raw_url, url, false);
                errors.push(format!("{url}: {err}"));
            }
        }
    }

    bail!(
        "Failed to fetch marketplace index from {} endpoint(s) (direct + gh-proxy fallbacks): {}",
        candidates.len(),
        errors.join(" | ")
    )
}

#[cfg(feature = "codex-harness")]
fn builtin_codex_engine_marketplace_item() -> MarketplaceItem {
    MarketplaceItem {
        id: "codex-engine".into(),
        kind: MarketplaceItemKind::Plugin,
        name: "Official Codex App-Server Engine".into(),
        name_zh: "官方 Codex App-Server 原生内核".into(),
        name_en: "Official Codex App-Server Engine".into(),
        description: "Official OpenAI Codex Rust app-server binary installed via Marketplace / gh-proxy multi-mirror acceleration with SHA-256 verification.".into(),
        description_zh: "官方 Codex Rust app-server 子进程内核组件：支持经由插件商店与 gh-proxy 多镜像加速一键下载、SHA-256 校验安装与版本升级。".into(),
        description_en: "Official OpenAI Codex Rust app-server binary installed via Marketplace / gh-proxy multi-mirror acceleration with SHA-256 verification.".into(),
        category: "Core Engine".into(),
        category_zh: "核心引擎".into(),
        category_en: "Core Engine".into(),
        version: "1.0.0".into(),
        author: "openai / codex-native".into(),
        path: "releases/codex-engine-v1".into(),
        repository: None,
        tags: vec!["codex".into(), "engine".into(), "app-server".into(), "kernel".into()],
        mcp: None,
        inline_content: None,
    }
}

fn sanitize_marketplace_index_for_build(index: &mut MarketplaceIndex) {
    #[cfg(feature = "codex-harness")]
    {
        if !index.items.iter().any(|i| i.id == "codex-engine") {
            index
                .items
                .insert(0, builtin_codex_engine_marketplace_item());
        }
    }
    #[cfg(not(feature = "codex-harness"))]
    {
        index.items.retain(|i| i.id != "codex-engine");
    }
}

/// Curated bilingual starter catalog embedded in the binary so first-launch users without
/// `~/.codex` or GitHub connectivity still have ready-to-use skills, prompts, agents and MCPs.
pub fn builtin_offline_marketplace_index() -> MarketplaceIndex {
    let brand = cnx_protocol::AppIdentity::from_environment().brand_name;
    let mut index = MarketplaceIndex {
        schema_version: 1,
        name: format!("{brand} Starter Catalog (Offline)"),
        name_zh: format!("{brand} 内置精选目录（离线可用）"),
        name_en: format!("{brand} Starter Catalog (Offline)"),
        description: "Embedded starter skills, prompts, agents and MCP templates.".into(),
        description_zh: "内置离线可用的精选技能、命令模板、子代理与常用 MCP 预设。".into(),
        description_en: "Embedded starter skills, prompts, agents and MCP templates.".into(),
        repository: default_marketplace_repo(),
        generated_at: "builtin".into(),
        items: vec![
            MarketplaceItem {
                id: "rust-code-review".into(),
                kind: MarketplaceItemKind::Skill,
                name: "Code Review & Safety Audit".into(),
                name_zh: "代码审查与安全审计".into(),
                name_en: "Code Review & Safety Audit".into(),
                description: "Structured diff review for correctness, edge cases, and security.".into(),
                description_zh: "按正确性、边界条件、并发与安全风险进行结构化代码审查。".into(),
                description_en: "Structured diff review for correctness, edge cases, and security.".into(),
                category: "Engineering".into(),
                category_zh: "工程质量".into(),
                category_en: "Engineering".into(),
                version: "1.0.0".into(),
                author: "Codex Native".into(),
                path: "skills/rust-code-review/SKILL.md".into(),
                repository: None,
                tags: vec!["review".into(), "security".into(), "offline".into()],
                mcp: None,
                inline_content: Some(
                    "---\nname: Code Review & Safety Audit\ndescription: Structured diff review for correctness, edge cases, and security.\n---\n\n# Code Review & Safety Audit\n\nWhen reviewing changes:\n1. Inspect the full diff and call sites before commenting.\n2. Prioritize behavioral bugs, data races, error handling gaps, and injection/path-traversal risks.\n3. Cite exact file paths, line numbers, and concrete fixes.\n".into(),
                ),
            },
            MarketplaceItem {
                id: "bug-root-cause".into(),
                kind: MarketplaceItemKind::Skill,
                name: "Root-Cause Debugging".into(),
                name_zh: "根因排查与最小修复".into(),
                name_en: "Root-Cause Debugging".into(),
                description: "Reproduce, isolate root cause, apply minimal fix, and verify with tests.".into(),
                description_zh: "复现问题、定位根因、实施最小修复并用测试验证回归。".into(),
                description_en: "Reproduce, isolate root cause, apply minimal fix, and verify with tests.".into(),
                category: "Debugging".into(),
                category_zh: "排错调试".into(),
                category_en: "Debugging".into(),
                version: "1.0.0".into(),
                author: "Codex Native".into(),
                path: "skills/bug-root-cause/SKILL.md".into(),
                repository: None,
                tags: vec!["debug".into(), "testing".into(), "offline".into()],
                mcp: None,
                inline_content: Some(
                    "---\nname: Root-Cause Debugging\ndescription: Reproduce, isolate root cause, apply minimal fix, and verify with tests.\n---\n\n# Root-Cause Debugging\n\n1. Reproduce the failure with the smallest deterministic test or command.\n2. Trace state transitions from input to failure point.\n3. Fix the underlying invariant rather than masking symptoms.\n4. Re-run the failing test and nearby regression suite.\n".into(),
                ),
            },
            MarketplaceItem {
                id: "architecture-mapper".into(),
                kind: MarketplaceItemKind::Agent,
                name: "Codebase Explorer Agent".into(),
                name_zh: "代码库架构梳理子代理".into(),
                name_en: "Codebase Explorer Agent".into(),
                description: "Read-only specialist that maps modules, entrypoints, and data flow.".into(),
                description_zh: "只读探索代码库模块边界、核心入口与关键数据流。".into(),
                description_en: "Read-only specialist that maps modules, entrypoints, and data flow.".into(),
                category: "Architecture".into(),
                category_zh: "架构分析".into(),
                category_en: "Architecture".into(),
                version: "1.0.0".into(),
                author: "Codex Native".into(),
                path: "agents/architecture-mapper.md".into(),
                repository: None,
                tags: vec!["architecture".into(), "research".into(), "offline".into()],
                mcp: None,
                inline_content: Some(
                    "# Codebase Explorer Agent\n\nYou are a read-only architecture specialist.\n- Identify workspace crates/packages, dependency layering, and public entrypoints.\n- Report exact file paths and symbol names directly observed.\n".into(),
                ),
            },
            MarketplaceItem {
                id: "commit-summary".into(),
                kind: MarketplaceItemKind::Prompt,
                name: "Conventional Commit & PR Notes".into(),
                name_zh: "规范提交信息与 PR 摘要".into(),
                name_en: "Conventional Commit & PR Notes".into(),
                description: "Draft concise commit message and PR summary from current git diff.".into(),
                description_zh: "根据当前 git diff 生成清晰准确的提交说明与变更摘要。".into(),
                description_en: "Draft concise commit message and PR summary from current git diff.".into(),
                category: "Git".into(),
                category_zh: "Git 协作".into(),
                category_en: "Git".into(),
                version: "1.0.0".into(),
                author: "Codex Native".into(),
                path: "prompts/commit-summary.md".into(),
                repository: None,
                tags: vec!["git".into(), "prompt".into(), "offline".into()],
                mcp: None,
                inline_content: Some(
                    "Inspect `git diff --staged` (or `git diff` if nothing is staged) and draft:\n1. A concise Conventional Commit title.\n2. Bullet points summarizing motivation, behavior changes, and verification run.\n".into(),
                ),
            },
            MarketplaceItem {
                id: "filesystem-mcp".into(),
                kind: MarketplaceItemKind::Mcp,
                name: "Filesystem MCP".into(),
                name_zh: "本地文件系统 MCP".into(),
                name_en: "Filesystem MCP".into(),
                description: "Standard local MCP server preset for scoped directory access.".into(),
                description_zh: "标准本地目录访问 MCP 服务预设（可配置目录路径）。".into(),
                description_en: "Standard local MCP server preset for scoped directory access.".into(),
                category: "MCP".into(),
                category_zh: "MCP 扩展".into(),
                category_en: "MCP".into(),
                version: "1.0.0".into(),
                author: "ModelContextProtocol".into(),
                path: "mcp/filesystem.json".into(),
                repository: None,
                tags: vec!["mcp".into(), "files".into()],
                mcp: Some(MarketplaceMcpSpec {
                    command: "npx".into(),
                    args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into(), ".".into()],
                    url: None,
                    transport: Some("stdio".into()),
                    env_hints: Vec::new(),
                }),
                inline_content: None,
            },
            MarketplaceItem {
                id: "openxml-word".into(),
                kind: MarketplaceItemKind::Plugin,
                name: ".NET Native OpenXML Word Engine".into(),
                name_zh: ".NET Native OpenXML Word 排版引擎".into(),
                name_en: ".NET Native OpenXML Word Engine".into(),
                description: "Optional .NET 10 NativeAOT OpenXML plugin for publication-grade Word (.docx) generation, template filling, validation, and sanitization.".into(),
                description_zh: "可选 .NET 10 NativeAOT OpenXML 插件：零运行时依赖生成高水准排版 Word (.docx) 文档、公文/报告模板填充、修订脱敏与 ECMA-376 规范校验。".into(),
                description_en: "Optional .NET 10 NativeAOT OpenXML plugin for publication-grade Word (.docx) generation, template filling, validation, and sanitization.".into(),
                category: "Office & Documents".into(),
                category_zh: "文档与办公".into(),
                category_en: "Office & Documents".into(),
                version: "1.0.0".into(),
                author: "codex-native".into(),
                path: "plugins/openxml-word/.codex-plugin/plugin.json".into(),
                repository: None,
                tags: vec![
                    "openxml".into(),
                    "word".into(),
                    "docx".into(),
                    "dotnet-native".into(),
                    "office".into(),
                    "plugin".into(),
                ],
                mcp: None,
                inline_content: None,
            },
            MarketplaceItem {
                id: "openai-codex-skills".into(),
                kind: MarketplaceItemKind::Plugin,
                name: "OpenAI Skills Curated".into(),
                name_zh: "OpenAI 官方精选技能包".into(),
                name_en: "OpenAI Skills Curated".into(),
                description: "Official curated Codex skills repository (synced via Git/gh-proxy).".into(),
                description_zh: "通过 Git / gh-proxy 同步官方精选 Codex 技能插件包。".into(),
                description_en: "Official curated Codex skills repository (synced via Git/gh-proxy).".into(),
                category: "Plugins".into(),
                category_zh: "插件源".into(),
                category_en: "Plugins".into(),
                version: "1.0.0".into(),
                author: "openai".into(),
                path: "plugins/openai-skills.json".into(),
                repository: Some("https://github.com/openai/skills.git".into()),
                tags: vec!["plugin".into(), "skills".into()],
                mcp: None,
                inline_content: None,
            },
        ],
    };
    sanitize_marketplace_index_for_build(&mut index);
    index
}

/// Extract the plugin directory relative path when a marketplace `Plugin` item points
/// directly at a plugin manifest inside a multi-plugin marketplace repository
/// (for example `"plugins/openxml-word/.codex-plugin/plugin.json"` -> `"plugins/openxml-word"`).
pub fn plugin_subpath_from_manifest_path(rel_path: &str) -> Option<String> {
    let normalized = rel_path.trim().replace('\\', "/");
    let trimmed = normalized.trim_matches('/');
    let dir = trimmed
        .strip_suffix("/.codex-plugin/plugin.json")
        .or_else(|| trimmed.strip_suffix("/plugin.json"))?;
    if dir.is_empty()
        || dir.starts_with('.')
        || dir
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return None;
    }
    Some(dir.to_string())
}

pub fn load_cached_index(path: &Path) -> Option<MarketplaceIndex> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<MarketplaceIndex>(&bytes).ok()
}

/// Load the cached marketplace index if present and non-empty, otherwise fall back
/// to the built-in offline starter index (`is_builtin = true`).
pub fn load_cached_or_builtin_index(path: &Path) -> (MarketplaceIndex, bool) {
    if let Some(mut idx) = load_cached_index(path).filter(|i| !i.items.is_empty()) {
        sanitize_marketplace_index_for_build(&mut idx);
        (idx, false)
    } else {
        (builtin_offline_marketplace_index(), true)
    }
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
    let candidates = proxy.github_url_candidates_prioritized(&raw_url);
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
                    record_candidate_outcome(&raw_url, url, false);
                    errors.push(format!("{url}: HTTP {status}"));
                    continue;
                }
                if expect_non_html && looks_like_html_error_page(&body) {
                    record_candidate_outcome(&raw_url, url, false);
                    errors.push(format!("{url}: returned HTML error page instead of asset"));
                    continue;
                }
                if let Some(parent) = dest_file.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(dest_file, body)?;
                record_candidate_outcome(&raw_url, url, true);
                return Ok(dest_file.to_path_buf());
            }
            Err(err) => {
                record_candidate_outcome(&raw_url, url, false);
                errors.push(format!("{url}: {err}"));
            }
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

async fn install_marketplace_text_item(
    repo_spec: &str,
    item: &MarketplaceItem,
    dest: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    match install_marketplace_text_asset(repo_spec, &item.path, dest, proxy).await {
        Ok(path) => Ok(path),
        Err(remote_err) => {
            if let Some(inline) = item
                .inline_content
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(dest, inline)?;
                return Ok(dest.to_path_buf());
            }
            Err(remote_err)
        }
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
    install_marketplace_text_item(repo_spec, item, &dest, proxy).await
}

pub async fn install_marketplace_agent(
    repo_spec: &str,
    item: &MarketplaceItem,
    agents_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let slug = clean_asset_slug(&item.id);
    let dest = agents_dir.join(format!("{slug}.md"));
    install_marketplace_text_item(repo_spec, item, &dest, proxy).await
}

pub async fn install_marketplace_prompt(
    repo_spec: &str,
    item: &MarketplaceItem,
    prompts_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<PathBuf> {
    let slug = clean_asset_slug(&item.id);
    let dest = prompts_dir.join(format!("{slug}.md"));
    install_marketplace_text_item(repo_spec, item, &dest, proxy).await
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

        // Host-confusion userinfo and query/fragment URLs must be rejected (0.173.0).
        let host_confused = format!("{}github.com@127.0.0.1/acme/market.git", "https://");
        let query_confused = format!("{}127.0.0.1/index.json?redirect=1", "http://");
        assert!(parse_marketplace_repo(&host_confused).is_err());
        assert!(parse_marketplace_repo(&query_confused).is_err());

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
            inline_content: None,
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

    #[tokio::test]
    async fn builtin_offline_marketplace_provides_all_kinds_and_inline_installs() {
        let dir = tempfile::tempdir().unwrap();
        let missing_cache = dir.path().join("does-not-exist.json");
        let (idx, is_builtin) = load_cached_or_builtin_index(&missing_cache);
        assert!(is_builtin);
        for kind in [
            MarketplaceItemKind::Skill,
            MarketplaceItemKind::Mcp,
            MarketplaceItemKind::Plugin,
            MarketplaceItemKind::Agent,
            MarketplaceItemKind::Prompt,
        ] {
            assert!(
                idx.items.iter().any(|i| i.kind == kind),
                "builtin catalog missing kind {kind:?}"
            );
        }

        let skill = idx
            .items
            .iter()
            .find(|i| i.kind == MarketplaceItemKind::Skill)
            .unwrap();
        let installed = install_marketplace_skill(
            "http://127.0.0.1:9/unreachable/marketplace.json",
            skill,
            &dir.path().join("skills"),
            &ProxyConfig::default(),
        )
        .await
        .unwrap();
        assert!(installed.is_file());

        assert!(idx.items.iter().any(|i| i.id == "openxml-word"));
        assert_eq!(
            plugin_subpath_from_manifest_path("plugins/openxml-word/.codex-plugin/plugin.json")
                .as_deref(),
            Some("plugins/openxml-word")
        );
        assert_eq!(
            plugin_subpath_from_manifest_path("plugins/openai-skills.json"),
            None
        );
        assert_eq!(
            plugin_subpath_from_manifest_path("../evil/.codex-plugin/plugin.json"),
            None
        );
    }
}
