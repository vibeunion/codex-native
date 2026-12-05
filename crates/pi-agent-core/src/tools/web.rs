use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use regex::Regex;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use super::Tool;

const MAX_WEB_BYTES: usize = 256 * 1024;
const MAX_WEB_CHARS: usize = 16_000;

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_v4(v4),
        IpAddr::V6(v6) => is_forbidden_v6(v6),
    }
}

fn is_forbidden_v4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || (octets[0] == 100 && (octets[1] & 0b1100_0000) == 64)
}

fn is_forbidden_v6(ip: Ipv6Addr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || (ip.segments()[0] & 0xfe00) == 0xfc00
        || (ip.segments()[0] & 0xffc0) == 0xfe80
}

pub fn validate_public_http_url(raw: &str) -> Result<Url> {
    let parsed = Url::parse(raw.trim()).context("Invalid URL")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("Only HTTP and HTTPS URLs are permitted");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("URL credentials are not allowed");
    }
    let Some(host) = parsed.host_str() else {
        bail!("URL host is missing");
    };
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") || lower.ends_with(".internal") {
        bail!("Local or internal hosts are blocked");
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            bail!("Private or loopback IP addresses are blocked");
        }
    }
    Ok(parsed)
}

pub fn html_to_readable_text(html: &str, max_chars: usize) -> String {
    let script_re =
        Regex::new(r"(?is)<(script|style|noscript|svg)[^>]*>.*?</(script|style|noscript|svg)>")
            .expect("script regex");
    let tag_re = Regex::new(r"(?s)<[^>]+>").expect("tag regex");
    let stripped = script_re.replace_all(html, " ");
    let no_tags = tag_re.replace_all(&stripped, "\n");
    let decoded = no_tags
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    let mut lines = Vec::new();
    for line in decoded.lines() {
        let trimmed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !trimmed.is_empty() {
            lines.push(trimmed);
        }
    }
    let joined = lines.join("\n");
    if joined.chars().count() > max_chars {
        let prefix: String = joined.chars().take(max_chars).collect();
        format!("{prefix}\n...[truncated]")
    } else {
        joined
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

fn decode_ddg_href(raw_href: &str) -> String {
    if let Ok(parsed) = Url::parse(&format!("https://duckduckgo.com{raw_href}")) {
        for (k, v) in parsed.query_pairs() {
            if k == "uddg" && !v.trim().is_empty() {
                return v.into_owned();
            }
        }
    }
    raw_href.to_string()
}

pub fn parse_duckduckgo_html(html: &str, limit: usize) -> Vec<SearchHit> {
    let link_re =
        Regex::new(r#"(?is)<a[^>]*class="[^"]*result__a[^"]*"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#)
            .expect("ddg link regex");
    let snippet_re = Regex::new(
        r#"(?is)<(?:a|div)[^>]*class="[^"]*result__snippet[^"]*"[^>]*>(.*?)</(?:a|div)>"#,
    )
    .expect("ddg snippet regex");
    let snippets: Vec<String> = snippet_re
        .captures_iter(html)
        .filter_map(|cap| cap.get(1).map(|m| html_to_readable_text(m.as_str(), 400)))
        .collect();

    let mut hits = Vec::new();
    for (idx, cap) in link_re.captures_iter(html).enumerate() {
        if hits.len() >= limit {
            break;
        }
        let href = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let title_raw = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let title = html_to_readable_text(title_raw, 200);
        let url = decode_ddg_href(href);
        if title.is_empty() || url.is_empty() {
            continue;
        }
        let snippet = snippets.get(idx).cloned().unwrap_or_default();
        hits.push(SearchHit {
            title,
            url,
            snippet,
        });
    }
    hits
}

pub struct FetchUrlTool;

#[async_trait]
impl Tool for FetchUrlTool {
    fn name(&self) -> &str {
        "fetch_url"
    }

    fn description(&self) -> &str {
        "Fetch a public HTTP/HTTPS web page or documentation URL and extract readable text without launching a full browser."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "Public HTTP(S) URL to fetch"
                },
                "max_chars": {
                    "type": "integer",
                    "description": "Maximum readable characters to return (default 12000)",
                    "default": 12000
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let raw_url = arguments
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing required 'url' argument"))?;
        let url = validate_public_http_url(raw_url)?;
        let max_chars = arguments
            .get("max_chars")
            .and_then(|v| v.as_u64())
            .unwrap_or(12_000)
            .clamp(500, MAX_WEB_CHARS as u64) as usize;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("codex-native/0.2")
            .build()?;
        let resp = client.get(url.clone()).send().await?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        let bounded = &bytes[..bytes.len().min(MAX_WEB_BYTES)];
        let text = html_to_readable_text(&String::from_utf8_lossy(bounded), max_chars);
        if !status.is_success() {
            bail!("HTTP {status} from {url}: {text}");
        }
        if text.is_empty() {
            Ok(format!("Fetched {url} (empty readable body)"))
        } else {
            Ok(format!("URL: {url}\n\n{text}"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSearchBackend {
    #[default]
    Auto,
    DuckDuckGo,
    Searxng,
    Brave,
    Tavily,
}

impl WebSearchBackend {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::DuckDuckGo,
        Self::Searxng,
        Self::Brave,
        Self::Tavily,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动回退 (SearXNG/Tavily/Brave/DDG)",
            Self::DuckDuckGo => "DuckDuckGo 免密钥",
            Self::Searxng => "自建 SearXNG",
            Self::Brave => "Brave Search API",
            Self::Tavily => "Tavily Search API",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Auto => "Auto Fallback",
            Self::DuckDuckGo => "DuckDuckGo (No Key)",
            Self::Searxng => "Self-hosted SearXNG",
            Self::Brave => "Brave Search API",
            Self::Tavily => "Tavily Search API",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSearchConfig {
    pub backend: WebSearchBackend,
    pub searxng_url: String,
    pub brave_api_key: Option<String>,
    pub tavily_api_key: Option<String>,
}

pub fn parse_searxng_json(raw: &str, limit: usize) -> Vec<SearchHit> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    val.get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(limit)
                .filter_map(|item| {
                    let title = item.get("title").and_then(Value::as_str)?.trim().to_string();
                    let url = item.get("url").and_then(Value::as_str)?.trim().to_string();
                    let snippet = item
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if title.is_empty() || url.is_empty() {
                        None
                    } else {
                        Some(SearchHit { title, url, snippet })
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_brave_json(raw: &str, limit: usize) -> Vec<SearchHit> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    val.pointer("/web/results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(limit)
                .filter_map(|item| {
                    let title = item.get("title").and_then(Value::as_str)?.trim().to_string();
                    let url = item.get("url").and_then(Value::as_str)?.trim().to_string();
                    let snippet = item
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if title.is_empty() || url.is_empty() {
                        None
                    } else {
                        Some(SearchHit { title, url, snippet })
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_tavily_json(raw: &str, limit: usize) -> Vec<SearchHit> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    val.get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(limit)
                .filter_map(|item| {
                    let title = item.get("title").and_then(Value::as_str)?.trim().to_string();
                    let url = item.get("url").and_then(Value::as_str)?.trim().to_string();
                    let snippet = item
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if title.is_empty() || url.is_empty() {
                        None
                    } else {
                        Some(SearchHit { title, url, snippet })
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Default, Clone)]
pub struct WebSearchTool {
    pub config: WebSearchConfig,
}

impl WebSearchTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_config(config: WebSearchConfig) -> Self {
        Self { config }
    }

    async fn search_duckduckgo(
        client: &reqwest::Client,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let mut search_url = Url::parse("https://html.duckduckgo.com/html/")?;
        search_url.query_pairs_mut().append_pair("q", query);
        let resp = client.get(search_url).send().await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            bail!("DuckDuckGo HTTP error {status}");
        }
        Ok(parse_duckduckgo_html(&body, limit))
    }

    async fn search_searxng(
        client: &reqwest::Client,
        base_url: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let trimmed = base_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            bail!("SearXNG URL is not configured");
        }
        let mut url = Url::parse(&format!("{trimmed}/search"))?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("format", "json");
        let resp = client.get(url).send().await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            bail!("SearXNG HTTP error {status}");
        }
        Ok(parse_searxng_json(&body, limit))
    }

    async fn search_brave(
        client: &reqwest::Client,
        api_key: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let env_key = std::env::var("BRAVE_API_KEY").ok();
        let effective = api_key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .or_else(|| env_key.as_deref().map(str::trim).filter(|k| !k.is_empty()))
            .ok_or_else(|| anyhow::anyhow!("Brave Search API key not configured"))?;
        let mut url = Url::parse("https://api.search.brave.com/res/v1/web/search")?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("count", &limit.to_string());
        let resp = client
            .get(url)
            .header("X-Subscription-Token", effective)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            bail!("Brave Search HTTP error {status}");
        }
        Ok(parse_brave_json(&body, limit))
    }

    async fn search_tavily(
        client: &reqwest::Client,
        api_key: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let env_key = std::env::var("TAVILY_API_KEY").ok();
        let effective = api_key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .or_else(|| env_key.as_deref().map(str::trim).filter(|k| !k.is_empty()))
            .ok_or_else(|| anyhow::anyhow!("Tavily API key not configured"))?;
        let resp = client
            .post("https://api.tavily.com/search")
            .json(&serde_json::json!({
                "api_key": effective,
                "query": query,
                "max_results": limit,
            }))
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            bail!("Tavily HTTP error {status}");
        }
        Ok(parse_tavily_json(&body, limit))
    }
}

#[async_trait]
impl Tool for WebSearchTool {
    fn name(&self) -> &str {
        "web_search"
    }

    fn description(&self) -> &str {
        "Search the web for documentation, APIs, errors, or recent information and return top result URLs and snippets."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query keywords"
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum search results to return (default 6, max 10)",
                    "default": 6
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let query = arguments
            .get("query")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Missing required 'query' argument"))?;
        let limit = arguments
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(6)
            .clamp(1, 10) as usize;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("codex-native/0.2")
            .build()?;

        let hits = match self.config.backend {
            WebSearchBackend::Searxng => {
                Self::search_searxng(&client, &self.config.searxng_url, query, limit).await?
            }
            WebSearchBackend::Brave => {
                Self::search_brave(&client, self.config.brave_api_key.as_deref(), query, limit)
                    .await?
            }
            WebSearchBackend::Tavily => {
                Self::search_tavily(&client, self.config.tavily_api_key.as_deref(), query, limit)
                    .await?
            }
            WebSearchBackend::DuckDuckGo => Self::search_duckduckgo(&client, query, limit).await?,
            WebSearchBackend::Auto => {
                let mut found = Vec::new();
                if !self.config.searxng_url.trim().is_empty() {
                    if let Ok(h) =
                        Self::search_searxng(&client, &self.config.searxng_url, query, limit).await
                    {
                        found = h;
                    }
                }
                if found.is_empty() {
                    if let Ok(h) = Self::search_tavily(
                        &client,
                        self.config.tavily_api_key.as_deref(),
                        query,
                        limit,
                    )
                    .await
                    {
                        found = h;
                    }
                }
                if found.is_empty() {
                    if let Ok(h) = Self::search_brave(
                        &client,
                        self.config.brave_api_key.as_deref(),
                        query,
                        limit,
                    )
                    .await
                    {
                        found = h;
                    }
                }
                if found.is_empty() {
                    found = Self::search_duckduckgo(&client, query, limit)
                        .await
                        .unwrap_or_default();
                }
                found
            }
        };

        if hits.is_empty() {
            return Ok(format!("No web results found for \"{query}\"."));
        }
        let mut out = format!("Web search results for \"{query}\":\n");
        for (idx, hit) in hits.iter().enumerate() {
            out.push_str(&format!(
                "\n{}. {}\n   URL: {}\n   {}",
                idx + 1,
                hit.title,
                hit.url,
                hit.snippet
            ));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_public_http_url_blocks_local_and_private_targets() {
        assert!(validate_public_http_url("https://doc.rust-lang.org/std/").is_ok());
        for bad in [
            "file:///etc/passwd",
            "http://localhost:8080/admin",
            "http://127.0.0.1:3000",
            "http://169.254.169.254/latest/meta-data",
            "http://192.168.1.10",
            "https://user:pass@example.com",
        ] {
            assert!(
                validate_public_http_url(bad).is_err(),
                "should reject {bad}"
            );
        }
    }

    #[test]
    fn html_to_readable_text_strips_scripts_and_tags() {
        let html = "<html><head><style>body{}</style><script>alert(1)</script></head><body><h1>Hello &amp; Welcome</h1><p>Rust docs</p></body></html>";
        let text = html_to_readable_text(html, 1000);
        assert!(text.contains("Hello & Welcome"));
        assert!(text.contains("Rust docs"));
        assert!(!text.contains("alert(1)"));
        assert!(!text.contains("<h1>"));
    }

    #[test]
    fn parse_duckduckgo_html_extracts_decoded_links_and_snippets() {
        let sample = r#"
            <div class="result">
              <a class="result__a" href="/l/?uddg=https%3A%2F%2Fdoc.rust-lang.org%2Fbook%2F">The Rust Book</a>
              <a class="result__snippet">Learn Rust programming language cleanly.</a>
            </div>
        "#;
        let hits = parse_duckduckgo_html(sample, 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "The Rust Book");
        assert_eq!(hits[0].url, "https://doc.rust-lang.org/book/");
        assert!(hits[0].snippet.contains("Learn Rust"));
    }
}
