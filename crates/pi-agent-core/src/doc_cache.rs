use crate::proxy::ProxyConfig;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedDocEntry {
    pub slug: String,
    pub title: String,
    pub url: String,
    pub fetched_at: u64,
    pub char_count: usize,
}

pub fn default_docs_cache_dir() -> PathBuf {
    crate::workspace_context::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("docs_cache")
}

pub fn sanitize_doc_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let clean = out.trim_matches('-').to_string();
    if clean.is_empty() {
        "doc".into()
    } else {
        clean.chars().take(48).collect()
    }
}

pub fn html_to_clean_text(html: &str) -> String {
    // Strip <script>...</script> and <style>...</style> blocks (case-insensitive).
    let lower = html.to_ascii_lowercase();
    let mut without_blocks = String::with_capacity(html.len());
    let mut idx = 0usize;
    while idx < html.len() {
        let rest_lower = &lower[idx..];
        if rest_lower.starts_with("<script") {
            if let Some(end) = rest_lower.find("</script>") {
                idx += end + "</script>".len();
                continue;
            }
        }
        if rest_lower.starts_with("<style") {
            if let Some(end) = rest_lower.find("</style>") {
                idx += end + "</style>".len();
                continue;
            }
        }
        if let Some(ch) = html[idx..].chars().next() {
            without_blocks.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }

    // Strip HTML tags and insert newlines for block boundaries.
    let mut plain = String::with_capacity(without_blocks.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in without_blocks.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
            continue;
        }
        if ch == '>' && in_tag {
            in_tag = false;
            let t = tag_buf.trim().to_ascii_lowercase();
            let name = t.split_whitespace().next().unwrap_or("").trim_start_matches('/');
            if matches!(
                name,
                "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "section"
            ) {
                plain.push('\n');
            } else {
                plain.push(' ');
            }
            continue;
        }
        if in_tag {
            tag_buf.push(ch);
        } else {
            plain.push(ch);
        }
    }

    let decoded = plain
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    let mut collapsed = Vec::new();
    let mut blank_run = 0usize;
    for line in decoded.lines() {
        let trimmed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !collapsed.is_empty() {
                collapsed.push(String::new());
            }
        } else {
            blank_run = 0;
            collapsed.push(trimmed);
        }
    }
    collapsed.join("\n").trim().to_string()
}

fn extract_html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let after_open = html[start..].find('>')? + start + 1;
    let close = lower[after_open..].find("</title>")? + after_open;
    let t = html_to_clean_text(&html[after_open..close]);
    (!t.is_empty()).then_some(t)
}

pub fn save_cached_doc_raw(
    cache_dir: &Path,
    url: &str,
    slug_hint: Option<&str>,
    title: &str,
    clean_text: &str,
) -> Result<CachedDocEntry> {
    std::fs::create_dir_all(cache_dir)?;
    let derived_slug = slug_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_doc_slug)
        .unwrap_or_else(|| {
            let trimmed = url
                .trim()
                .trim_start_matches("https://")
                .trim_start_matches("http://");
            sanitize_doc_slug(trimmed)
        });
    let truncated: String = clean_text.chars().take(65_536).collect();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let entry = CachedDocEntry {
        slug: derived_slug.clone(),
        title: if title.trim().is_empty() {
            derived_slug.clone()
        } else {
            title.trim().chars().take(120).collect()
        },
        url: url.trim().to_string(),
        fetched_at: now,
        char_count: truncated.chars().count(),
    };
    std::fs::write(
        cache_dir.join(format!("{derived_slug}.json")),
        serde_json::to_string_pretty(&entry)?,
    )?;
    std::fs::write(cache_dir.join(format!("{derived_slug}.txt")), truncated)?;
    Ok(entry)
}

pub async fn fetch_and_cache_doc(
    url: &str,
    slug_hint: Option<&str>,
    cache_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<CachedDocEntry> {
    let parsed = reqwest::Url::parse(url.trim()).context("Invalid documentation URL")?;
    anyhow::ensure!(
        matches!(parsed.scheme(), "http" | "https"),
        "Documentation URL must use http:// or https://"
    );
    let client = proxy.build_reqwest_client(30)?;
    let fetch_url = proxy.rewrite_github_url(url.trim());
    let resp = client
        .get(&fetch_url)
        .send()
        .await
        .with_context(|| format!("Failed to fetch documentation {fetch_url}"))?;
    if !resp.status().is_success() {
        bail!("Documentation fetch returned HTTP {}", resp.status());
    }
    let body = resp.text().await?;
    let lower = body.to_ascii_lowercase();
    let (title, clean_text) = if lower.contains("<html") || lower.contains("<body") || lower.contains("<div") {
        let title = extract_html_title(&body).unwrap_or_else(|| parsed.host_str().unwrap_or("doc").to_string());
        (title, html_to_clean_text(&body))
    } else {
        let title = body
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("doc")
            .trim_start_matches('#')
            .trim()
            .to_string();
        (title, body)
    };
    save_cached_doc_raw(cache_dir, url.trim(), slug_hint, &title, &clean_text)
}

pub fn list_cached_docs(cache_dir: &Path) -> Vec<CachedDocEntry> {
    let Ok(rd) = std::fs::read_dir(cache_dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(parsed) = serde_json::from_str::<CachedDocEntry>(&raw) {
                    entries.push(parsed);
                }
            }
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.fetched_at));
    entries
}

pub fn load_cached_doc_text(cache_dir: &Path, slug: &str, max_chars: usize) -> Result<String> {
    let clean = sanitize_doc_slug(slug);
    let path = cache_dir.join(format!("{clean}.txt"));
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("Cached doc '{clean}' not found"))?;
    Ok(raw.chars().take(max_chars).collect())
}

pub fn delete_cached_doc(cache_dir: &Path, slug: &str) -> Result<()> {
    let clean = sanitize_doc_slug(slug);
    let json_path = cache_dir.join(format!("{clean}.json"));
    let txt_path = cache_dir.join(format!("{clean}.txt"));
    if json_path.exists() {
        std::fs::remove_file(json_path)?;
    }
    if txt_path.exists() {
        std::fs::remove_file(txt_path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_cleaning_and_doc_cache_roundtrip() {
        let html = "<html><head><title>GPUI Guide</title><style>body{color:red}</style></head><body><script>alert(1)</script><h1>GPUI</h1><p>Fast &amp; reactive UI.</p></body></html>";
        let title = extract_html_title(html).unwrap();
        assert_eq!(title, "GPUI Guide");
        let text = html_to_clean_text(html);
        assert!(text.contains("GPUI"));
        assert!(text.contains("Fast & reactive UI."));
        assert!(!text.contains("alert(1)"));
        assert!(!text.contains("color:red"));

        let dir = tempfile::tempdir().unwrap();
        let saved = save_cached_doc_raw(
            dir.path(),
            "https://docs.example.com/gpui",
            Some("gpui-guide"),
            &title,
            &text,
        )
        .unwrap();
        assert_eq!(saved.slug, "gpui-guide");
        assert_eq!(list_cached_docs(dir.path()).len(), 1);
        let loaded = load_cached_doc_text(dir.path(), "gpui-guide", 4000).unwrap();
        assert!(loaded.contains("Fast & reactive UI."));
        delete_cached_doc(dir.path(), "gpui-guide").unwrap();
        assert!(list_cached_docs(dir.path()).is_empty());
    }
}
