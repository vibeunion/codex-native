use anyhow::{Context, Result};
use cnx_providers::proxy::{read_response_text_bounded, ProxyConfig};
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
    cnx_protocol::paths::user_home_dir()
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

const MAX_CLEAN_DOC_CHARS: usize = 65_536;

fn find_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> Option<usize> {
    if needle_lower.is_empty() || haystack.len() < needle_lower.len() {
        return None;
    }
    haystack
        .windows(needle_lower.len())
        .position(|w| w.eq_ignore_ascii_case(needle_lower))
}

fn tag_boundary_is_block(tag_raw: &[u8]) -> bool {
    let trimmed = tag_raw
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|start| &tag_raw[start..])
        .unwrap_or(&[]);
    let after_slash = trimmed.strip_prefix(b"/").unwrap_or(trimmed);
    let name_end = after_slash
        .iter()
        .position(|b| b.is_ascii_whitespace() || *b == b'/')
        .unwrap_or(after_slash.len());
    let name = &after_slash[..name_end];
    name.eq_ignore_ascii_case(b"p")
        || name.eq_ignore_ascii_case(b"div")
        || name.eq_ignore_ascii_case(b"br")
        || name.eq_ignore_ascii_case(b"li")
        || name.eq_ignore_ascii_case(b"tr")
        || name.eq_ignore_ascii_case(b"h1")
        || name.eq_ignore_ascii_case(b"h2")
        || name.eq_ignore_ascii_case(b"h3")
        || name.eq_ignore_ascii_case(b"h4")
        || name.eq_ignore_ascii_case(b"h5")
        || name.eq_ignore_ascii_case(b"h6")
        || name.eq_ignore_ascii_case(b"pre")
        || name.eq_ignore_ascii_case(b"section")
        || name.eq_ignore_ascii_case(b"article")
        || name.eq_ignore_ascii_case(b"blockquote")
        || name.eq_ignore_ascii_case(b"hr")
}

fn match_ignored_block_end(bytes: &[u8]) -> Option<&'static [u8]> {
    let rest_after = |tag_len: usize| {
        bytes
            .get(tag_len)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
    };
    if bytes.len() > 7 && bytes[..7].eq_ignore_ascii_case(b"<script") && rest_after(7) {
        Some(b"</script>")
    } else if bytes.len() > 6 && bytes[..6].eq_ignore_ascii_case(b"<style") && rest_after(6) {
        Some(b"</style>")
    } else if bytes.len() > 9 && bytes[..9].eq_ignore_ascii_case(b"<noscript") && rest_after(9) {
        Some(b"</noscript>")
    } else {
        None
    }
}

fn decode_entity_at(rest: &[u8]) -> Option<(char, usize)> {
    const ENTITIES: &[(&[u8], char)] = &[
        (b"&amp;", '&'),
        (b"&lt;", '<'),
        (b"&gt;", '>'),
        (b"&quot;", '"'),
        (b"&#39;", '\''),
        (b"&apos;", '\''),
        (b"&nbsp;", ' '),
    ];
    for &(pat, ch) in ENTITIES {
        if rest.starts_with(pat) {
            return Some((ch, pat.len()));
        }
    }
    None
}

fn push_clean_char(
    ch: char,
    out: &mut String,
    out_chars: &mut usize,
    pending_newlines: &mut usize,
    pending_space: &mut bool,
    max_chars: usize,
) -> bool {
    if ch == '\n' {
        *pending_space = false;
        if !out.is_empty() {
            *pending_newlines = (*pending_newlines + 1).min(2);
        }
        return true;
    }
    if ch.is_whitespace() {
        if !out.is_empty() && *pending_newlines == 0 {
            *pending_space = true;
        }
        return true;
    }
    while *pending_newlines > 0 {
        if *out_chars >= max_chars {
            return false;
        }
        out.push('\n');
        *out_chars += 1;
        *pending_newlines -= 1;
    }
    if *pending_space {
        if *out_chars >= max_chars {
            return false;
        }
        out.push(' ');
        *out_chars += 1;
        *pending_space = false;
    }
    if *out_chars >= max_chars {
        return false;
    }
    out.push(ch);
    *out_chars += 1;
    true
}

pub fn html_to_clean_text(html: &str) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len().min(MAX_CLEAN_DOC_CHARS));
    let mut out_chars = 0usize;
    let mut pending_newlines = 0usize;
    let mut pending_space = false;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(close_tag) = match_ignored_block_end(&bytes[i..]) {
                if let Some(end) = find_ascii_ci(&bytes[i..], close_tag) {
                    i += end + close_tag.len();
                    continue;
                }
            }
            let Some(rel_gt) = bytes[i + 1..].iter().position(|&b| b == b'>') else {
                break;
            };
            let is_block = tag_boundary_is_block(&bytes[i + 1..i + 1 + rel_gt]);
            let boundary = if is_block { '\n' } else { ' ' };
            if !push_clean_char(
                boundary,
                &mut out,
                &mut out_chars,
                &mut pending_newlines,
                &mut pending_space,
                MAX_CLEAN_DOC_CHARS,
            ) {
                break;
            }
            i += 1 + rel_gt + 1;
            continue;
        }

        if bytes[i] == b'&' {
            if let Some((decoded_ch, adv)) = decode_entity_at(&bytes[i..]) {
                if !push_clean_char(
                    decoded_ch,
                    &mut out,
                    &mut out_chars,
                    &mut pending_newlines,
                    &mut pending_space,
                    MAX_CLEAN_DOC_CHARS,
                ) {
                    break;
                }
                i += adv;
                continue;
            }
        }

        let Some(ch) = html[i..].chars().next() else {
            break;
        };
        if !push_clean_char(
            ch,
            &mut out,
            &mut out_chars,
            &mut pending_newlines,
            &mut pending_space,
            MAX_CLEAN_DOC_CHARS,
        ) {
            break;
        }
        i += ch.len_utf8();
    }
    out
}

fn extract_html_title(html: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let start = find_ascii_ci(bytes, b"<title")?;
    let after_open = html[start..].find('>')? + start + 1;
    let close = find_ascii_ci(&bytes[after_open..], b"</title>")? + after_open;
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
    let trimmed = url.trim();
    let parsed = cnx_providers::proxy::validate_public_http_url(trimmed)
        .context("Documentation URL blocked or invalid")?;
    let candidates = proxy.github_url_candidates_prioritized(trimmed);
    let reject_raw_html = trimmed.starts_with("https://raw.githubusercontent.com/");

    let mut errors = Vec::new();
    let mut fetched_body: Option<String> = None;
    for fetch_url in &candidates {
        match cnx_providers::proxy::fetch_public_url_guarded(fetch_url, Some(proxy), 25, 8).await {
            Ok((_final_url, resp)) => {
                let status = resp.status();
                if !status.is_success() {
                    cnx_providers::proxy::record_candidate_outcome(trimmed, fetch_url, false);
                    errors.push(format!("{fetch_url}: HTTP {status}"));
                    continue;
                }
                match read_response_text_bounded(resp, 2 * 1024 * 1024).await {
                    Ok(body) => {
                        if reject_raw_html
                            && cnx_providers::proxy::looks_like_html_error_page(&body)
                        {
                            cnx_providers::proxy::record_candidate_outcome(
                                trimmed, fetch_url, false,
                            );
                            errors.push(format!(
                                "{fetch_url}: returned HTML error page instead of raw document"
                            ));
                            continue;
                        }
                        cnx_providers::proxy::record_candidate_outcome(trimmed, fetch_url, true);
                        fetched_body = Some(body);
                        break;
                    }
                    Err(err) => {
                        cnx_providers::proxy::record_candidate_outcome(trimmed, fetch_url, false);
                        errors.push(format!("{fetch_url}: {err}"));
                    }
                }
            }
            Err(err) => {
                cnx_providers::proxy::record_candidate_outcome(trimmed, fetch_url, false);
                errors.push(format!("{fetch_url}: {err}"));
            }
        }
    }

    let body = fetched_body.ok_or_else(|| {
        anyhow::anyhow!(
            "Failed to fetch documentation {} from {} endpoint(s): {}",
            trimmed,
            candidates.len(),
            errors.join(" | ")
        )
    })?;
    let body_bytes = body.as_bytes();
    let (title, clean_text) = if find_ascii_ci(body_bytes, b"<html").is_some()
        || find_ascii_ci(body_bytes, b"<body").is_some()
        || find_ascii_ci(body_bytes, b"<div").is_some()
    {
        let title = extract_html_title(&body)
            .unwrap_or_else(|| parsed.host_str().unwrap_or("doc").to_string());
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
    save_cached_doc_raw(cache_dir, trimmed, slug_hint, &title, &clean_text)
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

        let mixed = "<SCRIPT>ignored()</SCRIPT><STYLE>.x{}</STYLE><p>One &nbsp;&lt;two&gt; &quot;three&quot; &#39;four&#39;</p><div></div><div></div><p>Next</p>";
        let cleaned = html_to_clean_text(mixed);
        assert_eq!(cleaned, "One <two> \"three\" 'four'\n\nNext");

        let huge = format!("<p>{}</p>", "a".repeat(MAX_CLEAN_DOC_CHARS + 500));
        assert_eq!(
            html_to_clean_text(&huge).chars().count(),
            MAX_CLEAN_DOC_CHARS
        );
    }
}
