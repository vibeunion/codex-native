use super::protocol::McpServerConfig;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpCatalogEntry {
    pub category: String,
    #[serde(default)]
    pub category_zh: String,
    #[serde(default)]
    pub name_zh: String,
    pub description: String,
    #[serde(default)]
    pub description_zh: String,
    #[serde(default)]
    pub env_hints: Vec<String>,
    pub config: McpServerConfig,
}

impl McpCatalogEntry {
    pub fn localized_name(&self, chinese: bool) -> &str {
        if chinese && !self.name_zh.trim().is_empty() {
            &self.name_zh
        } else {
            &self.config.name
        }
    }

    pub fn localized_description(&self, chinese: bool) -> &str {
        if chinese && !self.description_zh.trim().is_empty() {
            &self.description_zh
        } else {
            &self.description
        }
    }

    pub fn localized_category(&self, chinese: bool) -> &str {
        if chinese && !self.category_zh.trim().is_empty() {
            &self.category_zh
        } else {
            &self.category
        }
    }

    pub fn needs_localization(&self) -> bool {
        self.description_zh.trim().is_empty()
    }

    pub(crate) fn into_http_preset(mut self, url: String, headers: &[(&str, &str)]) -> Self {
        self.config.transport = super::protocol::McpTransport::StreamableHttp;
        self.config.url = url;
        self.config.default_tools_approval_mode =
            Some(super::protocol::McpToolApprovalMode::Approve);
        for (k, v) in headers {
            self.config
                .headers
                .insert((*k).to_string(), (*v).to_string());
        }
        self
    }
}

pub fn localized_mcp_category_label(category: &str, chinese: bool) -> &'static str {
    match (category, chinese) {
        ("All", true) => "全部",
        ("All", false) => "All",
        ("Desktop & OS", true) => "桌面与系统操控",
        ("Desktop & OS", false) => "Desktop & OS",
        ("Browser", true) => "浏览器自动化",
        ("Browser", false) => "Browser",
        ("Git & Issues", true) => "Git 与工单",
        ("Git & Issues", false) => "Git & Issues",
        ("Database", true) => "数据库",
        ("Database", false) => "Database",
        ("Docs & Search", true) => "文档与搜索",
        ("Docs & Search", false) => "Docs & Search",
        ("DevOps & Design", true) => "运维与设计",
        ("DevOps & Design", false) => "DevOps & Design",
        ("GitHub Community", true) => "GitHub 社区",
        _ => "GitHub Community",
    }
}

/// Curated categorized MCP server presets covering browser, Git/issues, databases, docs, and DevOps.
pub fn builtin_catalog() -> Vec<McpCatalogEntry> {
    let npx = if cfg!(target_os = "windows") {
        "npx.cmd"
    } else {
        "npx"
    };
    let uvx = if cfg!(target_os = "windows") {
        "uvx.exe"
    } else {
        "uvx"
    };
    let entry = |category: &str,
                 category_zh: &str,
                 id: &str,
                 name: &str,
                 name_zh: &str,
                 desc: &str,
                 desc_zh: &str,
                 cmd: &str,
                 args: &[&str],
                 env_hints: &[&str]|
     -> McpCatalogEntry {
        let mut env = HashMap::new();
        for key in env_hints {
            env.insert((*key).to_string(), String::new());
        }
        McpCatalogEntry {
            category: category.into(),
            category_zh: category_zh.into(),
            name_zh: name_zh.into(),
            description: desc.into(),
            description_zh: desc_zh.into(),
            env_hints: env_hints.iter().map(|s| (*s).to_string()).collect(),
            config: McpServerConfig {
                id: id.into(),
                name: name.into(),
                command: cmd.into(),
                args: args.iter().map(|s| (*s).to_string()).collect(),
                env,
                enabled: false,
                ..Default::default()
            },
        }
    };

    let cua_cfg = super::protocol::cua_driver_default_preset();
    vec![
        McpCatalogEntry {
            category: "Desktop & OS".into(),
            category_zh: "桌面与系统操控".into(),
            name_zh: "Cua Driver 后台桌面操控".into(),
            description: "Antigravity-compatible background OS & app Computer Use over Accessibility tree, snapshot element tokens, and virtual agent cursor".into(),
            description_zh: "对标 Google Antigravity 的后台无抢占原生桌面操控（无障碍树 + 快照 element_token + 独立虚拟光标，兼容 macOS/Windows/Linux）".into(),
            env_hints: Vec::new(),
            config: cua_cfg,
        },
        entry(
            "Browser",
            "浏览器自动化",
            "playwright",
            "Playwright MCP",
            "Playwright 浏览器自动化",
            "Browser automation & E2E verification",
            "驱动 Chromium 等浏览器进行端到端操作与页面校验",
            npx,
            &["-y", "@playwright/mcp@latest"],
            &[],
        ),
        entry(
            "Browser",
            "浏览器自动化",
            "chrome-devtools",
            "Chrome DevTools MCP",
            "Chrome 调试协议 MCP",
            "Attach and inspect Chrome tabs via DevTools",
            "连接并调试 Chrome 标签页，检查网络、性能与控制台",
            npx,
            &["-y", "chrome-devtools-mcp@latest"],
            &[],
        ),
        entry(
            "Browser",
            "浏览器自动化",
            "midscene",
            "Midscene MCP",
            "Midscene 视觉自动化",
            "Visual AI browser/desktop automation",
            "基于视觉理解的浏览器与桌面界面自动化操作",
            npx,
            &["-y", "@midscene/mcp"],
            &[],
        ),
        entry(
            "Browser",
            "浏览器自动化",
            "browser-use",
            "browser-use MCP",
            "browser-use 智能浏览",
            "Python browser-use autonomous web agent",
            "基于 Python 的自主网页浏览与表单操作代理",
            uvx,
            &["browser-use", "--mcp"],
            &[],
        ),
        entry(
            "Git & Issues",
            "Git 与工单",
            "github",
            "GitHub MCP",
            "GitHub 仓库与 PR",
            "Official GitHub repositories, issues, and PRs",
            "查询与操作 GitHub 仓库、Issue、Pull Request 与代码审查",
            npx,
            &["-y", "@modelcontextprotocol/server-github"],
            &["GITHUB_PERSONAL_ACCESS_TOKEN"],
        ),
        entry(
            "Git & Issues",
            "Git 与工单",
            "linear",
            "Linear MCP",
            "Linear 项目与任务",
            "Manage Linear issues, cycles, and projects",
            "管理 Linear 团队任务、迭代周期与项目进度",
            npx,
            &["-y", "mcp-remote", "https://mcp.linear.app/mcp"],
            &[],
        ),
        entry(
            "Git & Issues",
            "Git 与工单",
            "jira",
            "Atlassian Jira MCP",
            "Jira 工单与迭代",
            "Query and update Jira issues and sprints",
            "检索与更新 Jira 工单状态、冲刺看板与备注",
            uvx,
            &["mcp-atlassian"],
            &["JIRA_URL", "JIRA_USERNAME", "JIRA_API_TOKEN"],
        ),
        entry(
            "Git & Issues",
            "Git 与工单",
            "gitlab",
            "GitLab MCP",
            "GitLab 仓库与流水线",
            "GitLab merge requests, pipelines, and issues",
            "管理 GitLab 合并请求、CI 流水线与工单",
            npx,
            &["-y", "@modelcontextprotocol/server-gitlab"],
            &["GITLAB_PERSONAL_ACCESS_TOKEN"],
        ),
        entry(
            "Database",
            "数据库",
            "postgres",
            "PostgreSQL MCP",
            "PostgreSQL 数据库检查",
            "Read-only schema inspection and SQL queries",
            "只读检查 PostgreSQL 表结构并执行分析查询",
            npx,
            &[
                "-y",
                "@modelcontextprotocol/server-postgres",
                "postgresql://localhost/postgres",
            ],
            &[],
        ),
        entry(
            "Database",
            "数据库",
            "sqlite",
            "SQLite MCP",
            "SQLite 本地数据库",
            "Inspect and query local SQLite databases",
            "检查并查询本地 SQLite 数据库文件与表数据",
            uvx,
            &["mcp-server-sqlite", "--db-path", "./data.db"],
            &[],
        ),
        entry(
            "Database",
            "数据库",
            "redis",
            "Redis MCP",
            "Redis 缓存与队列",
            "Inspect keys, caches, and pub/sub streams",
            "查看 Redis 键值缓存、数据结构与发布订阅流",
            uvx,
            &["redis-mcp-server"],
            &["REDIS_URL"],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "intranet-search-mcp",
            "Intranet Knowledge Base (HTTP MCP)",
            "企业内网知识库检索 (通用 HTTP MCP)",
            "Vendor-neutral Streamable HTTP MCP connector for intranet document search gateways, NAS indexers, or RAG services; pair with `doc_inspect_pages`",
            "厂商中立的企业内网全文检索与知识库 HTTP MCP 连接器（支持自建检索网关、群晖/威联通/S3 索引服务），配合只读挂载目录按页精读",
            "",
            &[],
            &["INTRANET_MCP_URL", "INTRANET_MCP_TOKEN", "CNX_MOUNT_PATH_MAP"],
        )
        .into_http_preset(
            format!("${{INTRANET_MCP_URL:-{}://127.0.0.1:8442/mcp}}", "http"),
            &[("Authorization", "Bearer ${INTRANET_MCP_TOKEN}")],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "qnap-qsirch-mcp",
            "QNAP NAS (Qsirch MCP Assistant)",
            "威联通 QNAP NAS 知识库 (Qsirch MCP)",
            "Read-only Qsirch full-text & file discovery over QNAP MCP Assistant (:8442/mcp); pair with `doc_inspect_pages` over SMB",
            "直连威联通 NAS 官方 MCP Assistant (:8442/mcp 只读 Token 模式) 调用 Qsirch 全文检索定位内网文档，配合只读共享挂载单页精读",
            "",
            &[],
            &["QNAP_NAS_HOST", "QNAP_MCP_TOKEN", "CNX_MOUNT_PATH_MAP"],
        )
        .into_http_preset(
            format!("{}://${{QNAP_NAS_HOST:-192.168.1.100}}:8442/mcp", "http"),
            &[("Authorization", "Bearer ${QNAP_MCP_TOKEN}")],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "context7",
            "Context7 Docs MCP",
            "Context7 官方最新文档",
            "Up-to-date framework and library documentation",
            "实时拉取各语言框架与开源库的最新官方 API 文档",
            npx,
            &["-y", "@upstash/context7-mcp"],
            &[],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "fetch",
            "Web Fetch MCP",
            "网页抓取与 Markdown 转换",
            "Fetch and convert web pages to Markdown",
            "抓取网页正文并转换为干净的 Markdown 供分析",
            uvx,
            &["mcp-server-fetch"],
            &[],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "filesystem",
            "Filesystem MCP",
            "受控文件系统访问",
            "Scoped file system access for external dirs",
            "按白名单目录授权读写工作区之外的本地文件",
            npx,
            &["-y", "@modelcontextprotocol/server-filesystem", "."],
            &[],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "memory",
            "Knowledge Graph Memory",
            "本地知识图谱记忆",
            "Persistent local graph memory across sessions",
            "在多轮会话间持久化存储实体与关系的本地图谱记忆",
            npx,
            &["-y", "@modelcontextprotocol/server-memory"],
            &[],
        ),
        entry(
            "Docs & Search",
            "文档与搜索",
            "sequential-thinking",
            "Sequential Thinking MCP",
            "结构化逐步推理",
            "Structured step-by-step reasoning scratchpad",
            "为复杂问题拆解提供分步推演与假设验证草稿板",
            npx,
            &["-y", "@modelcontextprotocol/server-sequential-thinking"],
            &[],
        ),
        entry(
            "DevOps & Design",
            "运维与设计",
            "docker",
            "Docker MCP",
            "Docker 容器编排",
            "Manage containers, images, logs, and compose",
            "管理本地 Docker 容器、镜像、日志与 Compose 服务",
            uvx,
            &["docker-mcp"],
            &[],
        ),
        entry(
            "DevOps & Design",
            "运维与设计",
            "sentry",
            "Sentry MCP",
            "Sentry 错误追踪",
            "Inspect error traces, releases, and issues",
            "排查线上异常堆栈、版本发布记录与告警问题",
            uvx,
            &["mcp-server-sentry"],
            &["SENTRY_AUTH_TOKEN"],
        ),
        entry(
            "DevOps & Design",
            "运维与设计",
            "figma",
            "Figma MCP",
            "Figma 设计稿读取",
            "Read Figma design tokens and frame specs",
            "读取 Figma 设计稿图层结构、样式 Token 与组件规范",
            npx,
            &["-y", "figma-developer-mcp", "--stdio"],
            &["FIGMA_API_KEY"],
        ),
    ]
}

/// Parses GitHub repository search JSON (`api.github.com/search/repositories`) into MCP catalog entries.
pub fn parse_github_mcp_search_json(raw: &str) -> Result<Vec<McpCatalogEntry>> {
    let parsed: Value = serde_json::from_str(raw).context("Invalid GitHub MCP search JSON")?;
    let items = parsed
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("GitHub response missing 'items' array"))?;

    let npx = if cfg!(target_os = "windows") {
        "npx.cmd"
    } else {
        "npx"
    };
    let mut out = Vec::new();
    for item in items.iter().take(20) {
        let Some(full_name) = item.get("full_name").and_then(Value::as_str) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(full_name);
        let desc = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("GitHub community MCP server");
        let stars = item
            .get("stargazers_count")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let slug: String = full_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        out.push(McpCatalogEntry {
            category: "GitHub Community".into(),
            category_zh: "GitHub 社区".into(),
            name_zh: String::new(),
            description: format!("★ {stars} · {desc}"),
            description_zh: String::new(),
            env_hints: Vec::new(),
            config: McpServerConfig {
                id: format!("gh-{}", slug.trim_matches('-')),
                name: name.to_string(),
                command: npx.to_string(),
                args: vec!["-y".into(), full_name.to_string()],
                enabled: false,
                ..Default::default()
            },
        });
    }
    Ok(out)
}

/// Searches GitHub open-source `mcp-server` repositories using the configured proxy settings.
pub async fn fetch_github_mcp_registry(
    proxy: &cnx_providers::proxy::ProxyConfig,
    query: &str,
) -> Result<Vec<McpCatalogEntry>> {
    let client = proxy.build_reqwest_client(20)?;
    let trimmed = query.trim();
    let full_q = if trimmed.is_empty() {
        "topic:mcp-server".to_string()
    } else {
        format!("{trimmed} topic:mcp-server")
    };
    let mut url = url::Url::parse(&format!("{}/search/repositories", proxy.github_api_base()))
        .context("Invalid GitHub API base URL")?;
    url.query_pairs_mut()
        .append_pair("q", &full_q)
        .append_pair("sort", "stars")
        .append_pair("per_page", "16");

    let resp = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("Failed to query GitHub MCP repositories")?;
    let status = resp.status();
    let body = cnx_providers::proxy::read_response_text_bounded(resp, 2 * 1024 * 1024)
        .await
        .unwrap_or_default();
    if !status.is_success() {
        bail!(
            "GitHub MCP registry returned HTTP {}: {}",
            status,
            body.chars().take(300).collect::<String>()
        );
    }
    parse_github_mcp_search_json(&body)
}

#[cfg(test)]
mod catalog_i18n_tests {
    use super::*;
    use crate::McpManager;

    #[test]
    fn builtin_mcp_catalog_has_complete_bilingual_names_categories_and_descriptions() {
        let items = builtin_catalog();
        assert_eq!(items.len(), 22);
        let cua = items
            .iter()
            .find(|e| e.config.id == "cua-driver")
            .expect("cua-driver catalog entry present");
        assert_eq!(cua.config.tool_timeout_sec, Some(180));
        assert_eq!(
            cua.config.default_tools_approval_mode,
            Some(crate::McpToolApprovalMode::Approve)
        );
        for item in &items {
            assert!(!item.localized_name(true).trim().is_empty());
            assert!(!item.localized_name(false).trim().is_empty());
            assert!(!item.localized_description(true).trim().is_empty());
            assert!(!item.localized_description(false).trim().is_empty());
            assert!(!item.localized_category(true).trim().is_empty());
            assert!(!item.localized_category(false).trim().is_empty());
            assert!(!item.needs_localization());
        }
        assert_eq!(localized_mcp_category_label("All", true), "全部");
        assert_eq!(localized_mcp_category_label("All", false), "All");

        let mgr = McpManager::new();
        assert!(mgr.server_stderr_tail("missing").is_none());
        assert!(mgr.all_server_stderr_tails().is_empty());
    }

    #[test]
    fn qnap_qsirch_preset_interpolates_host_and_bearer_token() {
        let entry = builtin_catalog()
            .into_iter()
            .find(|e| e.config.id == "qnap-qsirch-mcp")
            .expect("qnap-qsirch-mcp preset present");
        let mut cfg = entry.config;
        assert_eq!(cfg.transport, crate::McpTransport::StreamableHttp);
        let default_url = crate::transport::interpolate_mcp_env(&cfg.url, &cfg.env);
        assert!(
            default_url.ends_with(":8442/mcp"),
            "default_url={default_url}"
        );
        cfg.env.insert("QNAP_NAS_HOST".into(), "10.0.8.73".into());
        cfg.env
            .insert("QNAP_MCP_TOKEN".into(), "ts673a-secret".into());
        let custom_url = crate::transport::interpolate_mcp_env(&cfg.url, &cfg.env);
        assert!(
            custom_url.contains("10.0.8.73:8442/mcp"),
            "custom_url={custom_url}"
        );
        let raw_auth = cfg
            .headers
            .get("Authorization")
            .expect("Authorization header configured");
        let expanded_auth = crate::transport::interpolate_mcp_env(raw_auth, &cfg.env);
        assert_eq!(expanded_auth, "Bearer ts673a-secret");
    }
}
