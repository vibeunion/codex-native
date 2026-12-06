use anyhow::{bail, Result};
use async_trait::async_trait;
use regex::Regex;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

use super::Tool;

const MAX_WEB_BYTES: usize = 256 * 1024;
const MAX_SEARCH_RESPONSE_BYTES: usize = 512 * 1024;
const MAX_WEB_CHARS: usize = 16_000;

async fn read_response_bytes_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let cap_hint = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(8192, |n| n.min(max_bytes));
    let mut out = Vec::with_capacity(cap_hint);
    while let Some(chunk) = resp.chunk().await? {
        let remaining = max_bytes.saturating_sub(out.len());
        if remaining == 0 {
            break;
        }
        if chunk.len() >= remaining {
            out.extend_from_slice(&chunk[..remaining]);
            break;
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub(crate) async fn read_response_bytes_strict(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    if let Some(len) = resp.content_length() {
        anyhow::ensure!(
            len <= max_bytes as u64,
            "Response size ({len} bytes) exceeds {max_bytes}-byte limit"
        );
    }
    let cap_hint = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(8192, |n| n.min(max_bytes));
    let mut out = Vec::with_capacity(cap_hint);
    while let Some(chunk) = resp.chunk().await? {
        anyhow::ensure!(
            out.len().saturating_add(chunk.len()) <= max_bytes,
            "Response body exceeds {max_bytes}-byte limit"
        );
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub fn validate_public_http_url(raw: &str) -> Result<Url> {
    cnx_providers::proxy::validate_public_http_url(raw)
}

fn starts_with_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack.len() >= needle.len()
        && haystack.as_bytes()[..needle.len()].eq_ignore_ascii_case(needle.as_bytes())
}

fn find_ignored_html_block_end(rest_after_lt: &str) -> Option<usize> {
    let tag_name = ["script", "style", "noscript", "svg"]
        .into_iter()
        .find(|&tag| {
            starts_with_ignore_ascii_case(rest_after_lt, tag)
                && rest_after_lt
                    .as_bytes()
                    .get(tag.len())
                    .is_some_and(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/'))
        })?;
    let open_gt = rest_after_lt.find('>')?;
    let mut scan = open_gt + 1;
    while let Some(rel_close) = rest_after_lt[scan..].find("</") {
        let after_slash = scan + rel_close + 2;
        let tail = &rest_after_lt[after_slash..];
        if starts_with_ignore_ascii_case(tail, tag_name) {
            let after_name = &tail[tag_name.len()..];
            if let Some(gt_rel) = after_name.find('>') {
                if after_name[..gt_rel]
                    .bytes()
                    .all(|b| b.is_ascii_whitespace())
                {
                    return Some(1 + after_slash + tag_name.len() + gt_rel + 1);
                }
            }
        }
        scan = after_slash;
    }
    None
}

pub fn html_to_readable_text(html: &str, max_chars: usize) -> String {
    const ENTITIES: [(&str, char); 6] = [
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&#39;", '\''),
        ("&nbsp;", ' '),
    ];

    let mut out = String::with_capacity(max_chars.min(html.len()).min(16_384));
    let mut emitted_chars = 0usize;
    let mut pending_newline = false;
    let mut pending_space = false;
    let mut truncated = false;

    let mut push_char = |ch: char| -> bool {
        if ch == '\n' {
            if !out.is_empty() {
                pending_newline = true;
            }
            pending_space = false;
            return true;
        }
        if ch.is_whitespace() || ch == '\u{00a0}' {
            if !out.is_empty() && !pending_newline {
                pending_space = true;
            }
            return true;
        }
        if pending_newline && !out.is_empty() {
            if emitted_chars >= max_chars {
                truncated = true;
                return false;
            }
            out.push('\n');
            emitted_chars += 1;
            pending_newline = false;
            pending_space = false;
        } else if pending_space && !out.is_empty() {
            if emitted_chars >= max_chars {
                truncated = true;
                return false;
            }
            out.push(' ');
            emitted_chars += 1;
            pending_space = false;
        }
        if emitted_chars >= max_chars {
            truncated = true;
            return false;
        }
        out.push(ch);
        emitted_chars += 1;
        true
    };

    let bytes = html.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &html[i..];
        match bytes[i] {
            b'<' => {
                if let Some(skip_len) = find_ignored_html_block_end(&rest[1..]) {
                    let _ = push_char(' ');
                    i += skip_len;
                    continue;
                }
                if let Some(rel_gt) = rest[1..].find('>') {
                    let _ = push_char('\n');
                    i += 1 + rel_gt + 1;
                    continue;
                }
                if !push_char('<') {
                    break;
                }
                i += 1;
            }
            b'&' => {
                if let Some((pat, ch)) = ENTITIES.iter().find(|(pat, _)| rest.starts_with(pat)) {
                    if !push_char(*ch) {
                        break;
                    }
                    i += pat.len();
                } else {
                    if !push_char('&') {
                        break;
                    }
                    i += 1;
                }
            }
            _ => {
                let ch = rest.chars().next().unwrap();
                if !push_char(ch) {
                    break;
                }
                i += ch.len_utf8();
            }
        }
    }

    if truncated {
        out.push_str("\n...[truncated]");
    }
    out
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
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    static SNIPPET_RE: OnceLock<Regex> = OnceLock::new();
    let link_re = LINK_RE.get_or_init(|| {
        Regex::new(r#"(?is)<a[^>]*class="[^"]*result__a[^"]*"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#)
            .expect("ddg link regex")
    });
    let snippet_re = SNIPPET_RE.get_or_init(|| {
        Regex::new(
            r#"(?is)<(?:a|div)[^>]*class="[^"]*result__snippet[^"]*"[^>]*>(.*?)</(?:a|div)>"#,
        )
        .expect("ddg snippet regex")
    });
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
        let max_chars = arguments
            .get("max_chars")
            .and_then(|v| v.as_u64())
            .unwrap_or(12_000)
            .clamp(500, MAX_WEB_CHARS as u64) as usize;
        let (url, resp) =
            cnx_providers::proxy::fetch_public_url_guarded(raw_url, None, 15, 10).await?;
        let status = resp.status();
        let bytes = read_response_bytes_bounded(resp, MAX_WEB_BYTES).await?;
        let text = html_to_readable_text(&String::from_utf8_lossy(&bytes), max_chars);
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
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)?
                        .trim()
                        .to_string();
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
                        Some(SearchHit {
                            title,
                            url,
                            snippet,
                        })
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
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)?
                        .trim()
                        .to_string();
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
                        Some(SearchHit {
                            title,
                            url,
                            snippet,
                        })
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
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)?
                        .trim()
                        .to_string();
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
                        Some(SearchHit {
                            title,
                            url,
                            snippet,
                        })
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
        let bytes = read_response_bytes_bounded(resp, MAX_SEARCH_RESPONSE_BYTES).await?;
        let body = String::from_utf8_lossy(&bytes);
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
        let bytes = read_response_bytes_bounded(resp, MAX_SEARCH_RESPONSE_BYTES).await?;
        let body = String::from_utf8_lossy(&bytes);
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
        let bytes = read_response_bytes_bounded(resp, MAX_SEARCH_RESPONSE_BYTES).await?;
        let body = String::from_utf8_lossy(&bytes);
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
        let bytes = read_response_bytes_bounded(resp, MAX_SEARCH_RESPONSE_BYTES).await?;
        let body = String::from_utf8_lossy(&bytes);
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

        let client = cnx_providers::proxy::default_http_client(15, 10)?;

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

    #[test]
    fn html_to_readable_text_collapses_whitespace_decodes_entities_and_truncates() {
        let html =
            "<svg><text>hidden</text></svg><p>Alpha &lt;1&gt;\t\t&nbsp;  Beta</p><p>Gamma</p>";
        assert_eq!(html_to_readable_text(html, 100), "Alpha <1> Beta\nGamma");
        assert_eq!(html_to_readable_text(html, 9), "Alpha <1>\n...[truncated]");
    }
}
