//! Multi-source Reference Docs & Repo Wiki ingestion:
//! 1. Web docs with automatic `/llms-full.txt` & `/llms.txt` probing + bounded same-prefix crawl.
//! 2. Local non-code files & directories (`.md`, `.mdx`, `.txt`, `.rst`, `.json`, `.yaml`, `.toml`,
//!    `.proto`, `.sql`, `.csv`, `.tsv`, plus pure-Rust `.pdf`, `.docx`, `.xlsx`, `.pptx`).
//! 3. WorkBuddy-style 1-click Deliverable Save-Back (`.codex/docs/<slug>.md` / `artifacts/<slug>.md`).
//! 4. Qoder-style `.codex/wiki/*.md` Repo Wiki auto-sync & baseline synthesis + `.codex/docs.toml`.

use super::chunker::{extract_html_title, extract_same_prefix_links, html_to_structured_markdown};
use super::{sanitize_doc_slug, CachedDocEntry, KnowledgeDocumentInput, KnowledgeIndex};
use crate::tools::office::{
    extract_pdf_preview_background_safe, DocxReader, PptxReader, XlsxReader,
};
use anyhow::{bail, Context, Result};
use cnx_providers::proxy::{read_response_text_bounded, ProxyConfig};
use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_SINGLE_FETCH_BYTES: usize = 3 * 1024 * 1024;
const MAX_CRAWL_PAGES: usize = 12;
const MAX_TOTAL_CRAWL_CHARS: usize = 1_200_000;
const MAX_SINGLE_PAGE_CHARS: usize = 240_000;
const MAX_LOCAL_TEXT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LOCAL_FILES_PER_SOURCE: usize = 160;
const SKIP_LOCAL_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".next",
    "dist",
    "build",
    ".codex-native",
    "__pycache__",
    ".venv",
    "venv",
];

fn looks_like_html(body: &str) -> bool {
    let head = &body.as_bytes()[..body.len().min(4096)];
    let has_ci = |needle: &[u8]| {
        head.windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
    };
    has_ci(b"<!doctype html") || has_ci(b"<html") || has_ci(b"<body") || has_ci(b"<head")
}

async fn fetch_guarded_text(
    target_url: &str,
    proxy: &ProxyConfig,
    max_bytes: usize,
) -> Result<String> {
    let trimmed = target_url.trim();
    cnx_providers::proxy::validate_public_http_url(trimmed)
        .context("Documentation URL blocked or invalid")?;
    let candidates = proxy.github_url_candidates_prioritized(trimmed);
    let reject_raw_html = trimmed.starts_with("https://raw.githubusercontent.com/")
        || trimmed.ends_with("/llms.txt")
        || trimmed.ends_with("/llms-full.txt");

    let mut errors = Vec::new();
    for fetch_url in &candidates {
        match cnx_providers::proxy::fetch_public_url_guarded(fetch_url, Some(proxy), 22, 6).await {
            Ok((_final_url, resp)) => {
                let status = resp.status();
                if !status.is_success() {
                    cnx_providers::proxy::record_candidate_outcome(trimmed, fetch_url, false);
                    errors.push(format!("{fetch_url}: HTTP {status}"));
                    continue;
                }
                match read_response_text_bounded(resp, max_bytes).await {
                    Ok(body) => {
                        if reject_raw_html
                            && (cnx_providers::proxy::looks_like_html_error_page(&body)
                                || looks_like_html(&body))
                        {
                            cnx_providers::proxy::record_candidate_outcome(
                                trimmed, fetch_url, false,
                            );
                            errors.push(format!(
                                "{fetch_url}: returned HTML instead of raw text/markdown"
                            ));
                            continue;
                        }
                        cnx_providers::proxy::record_candidate_outcome(trimmed, fetch_url, true);
                        return Ok(body);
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
    bail!(
        "Failed to fetch {} from {} endpoint(s): {}",
        trimmed,
        candidates.len(),
        errors.join(" | ")
    )
}

fn extract_markdown_links_from_llms_txt(
    llms_txt: &str,
    base_url: &url::Url,
    max_links: usize,
) -> Vec<String> {
    let base_host = base_url.host_str().unwrap_or("");
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in llms_txt.lines() {
        if out.len() >= max_links {
            break;
        }
        let mut rest = line;
        while let Some(open) = rest.find("](") {
            let after = &rest[open + 2..];
            let Some(close) = after.find(')') else {
                break;
            };
            let raw_target = after[..close].split_whitespace().next().unwrap_or("");
            rest = &after[close + 1..];
            if let Ok(mut resolved) = base_url.join(raw_target) {
                if matches!(resolved.scheme(), "http" | "https")
                    && resolved.host_str() == Some(base_host)
                {
                    resolved.set_fragment(None);
                    let s = resolved.to_string();
                    if seen.insert(s.clone()) {
                        out.push(s);
                    }
                }
            }
        }
    }
    out
}

fn derive_first_heading_title(markdown: &str) -> Option<String> {
    markdown
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(|l| {
            l.trim_start_matches('#')
                .trim()
                .chars()
                .take(120)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
}

/// Fetch and index a Web documentation URL into `KnowledgeIndex`.
/// Automatically probes `/llms-full.txt` and `/llms.txt` on doc sites, or falls back to
/// bounded same-prefix multi-page HTML-to-Markdown crawling (`<= 12` pages).
pub async fn ingest_url_to_kb(
    url: &str,
    slug_hint: Option<&str>,
    scope: &str,
    workspace: Option<&Path>,
    cache_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<CachedDocEntry> {
    let trimmed = url.trim();
    let parsed = cnx_providers::proxy::validate_public_http_url(trimmed)
        .context("Documentation URL blocked or invalid")?;
    let derived_slug = slug_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_doc_slug)
        .unwrap_or_else(|| {
            sanitize_doc_slug(
                trimmed
                    .trim_start_matches("https://")
                    .trim_start_matches("http://"),
            )
        });

    let lower_path = parsed.path().to_ascii_lowercase();
    let is_explicit_raw = lower_path.ends_with(".md")
        || lower_path.ends_with(".txt")
        || lower_path.ends_with(".json")
        || lower_path.ends_with(".yaml")
        || lower_path.ends_with(".yml");

    // 1. Auto-probe /llms-full.txt and /llms.txt on documentation roots/sites when not already raw.
    if !is_explicit_raw && parsed.host_str() != Some("raw.githubusercontent.com") {
        let mut probe_candidates = Vec::new();
        if let Ok(u) = parsed.join("llms-full.txt") {
            probe_candidates.push((u.to_string(), true));
        }
        if let Ok(u) = parsed.join("/llms-full.txt") {
            let s = u.to_string();
            if !probe_candidates.iter().any(|(x, _)| x == &s) {
                probe_candidates.push((s, true));
            }
        }
        if let Ok(u) = parsed.join("llms.txt") {
            probe_candidates.push((u.to_string(), false));
        }
        if let Ok(u) = parsed.join("/llms.txt") {
            let s = u.to_string();
            if !probe_candidates.iter().any(|(x, _)| x == &s) {
                probe_candidates.push((s, false));
            }
        }

        for (probe_url, is_full) in probe_candidates {
            let Ok(llms_body) = fetch_guarded_text(&probe_url, proxy, MAX_SINGLE_FETCH_BYTES).await
            else {
                continue;
            };
            if llms_body.trim().chars().count() < 200 || looks_like_html(&llms_body) {
                continue;
            }
            let title = derive_first_heading_title(&llms_body)
                .unwrap_or_else(|| parsed.host_str().unwrap_or("llms-docs").to_string());
            let mut docs = vec![KnowledgeDocumentInput {
                doc_path: probe_url.clone(),
                content: llms_body.clone(),
            }];
            if !is_full {
                if let Ok(p_base) = url::Url::parse(&probe_url) {
                    let sub_links = extract_markdown_links_from_llms_txt(
                        &llms_body,
                        &p_base,
                        MAX_CRAWL_PAGES.saturating_sub(1),
                    );
                    let mut total_chars = llms_body.chars().count();
                    for link in sub_links {
                        if total_chars >= MAX_TOTAL_CRAWL_CHARS {
                            break;
                        }
                        if let Ok(sub_body) =
                            fetch_guarded_text(&link, proxy, MAX_SINGLE_FETCH_BYTES).await
                        {
                            let cleaned = if looks_like_html(&sub_body) {
                                html_to_structured_markdown(&sub_body, MAX_SINGLE_PAGE_CHARS)
                            } else {
                                sub_body.chars().take(MAX_SINGLE_PAGE_CHARS).collect()
                            };
                            if cleaned.chars().count() >= 64 {
                                total_chars += cleaned.chars().count();
                                docs.push(KnowledgeDocumentInput {
                                    doc_path: link,
                                    content: cleaned,
                                });
                            }
                        }
                        tokio::task::yield_now().await;
                    }
                }
            }
            let docs_owned = docs;
            let cache_dir_owned = cache_dir.to_path_buf();
            let ws_owned = workspace.map(Path::to_path_buf);
            let scope_owned = scope.to_string();
            let origin_owned = trimmed.to_string();
            return tokio::task::spawn_blocking(move || {
                let idx = KnowledgeIndex::open_in_cache_dir(&cache_dir_owned)?;
                idx.upsert_source_documents(
                    &derived_slug,
                    &title,
                    &origin_owned,
                    "llms_txt",
                    &scope_owned,
                    ws_owned.as_deref(),
                    &docs_owned,
                )
            })
            .await
            .context("KnowledgeIndex llms.txt write panicked")?;
        }
    }

    // 2. Fetch primary URL and optionally crawl bounded same-prefix subpages if HTML.
    let first_body = fetch_guarded_text(trimmed, proxy, MAX_SINGLE_FETCH_BYTES).await?;
    let mut docs = Vec::new();
    let (title, kind) = if looks_like_html(&first_body) {
        let root_title = extract_html_title(&first_body)
            .unwrap_or_else(|| parsed.host_str().unwrap_or("doc").to_string());
        let first_md = html_to_structured_markdown(&first_body, MAX_SINGLE_PAGE_CHARS);
        let mut total_chars = first_md.chars().count();
        docs.push(KnowledgeDocumentInput {
            doc_path: trimmed.to_string(),
            content: first_md,
        });

        let mut queue: VecDeque<String> =
            extract_same_prefix_links(&first_body, &parsed, MAX_CRAWL_PAGES * 2)
                .into_iter()
                .collect();
        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(trimmed.to_string());

        while docs.len() < MAX_CRAWL_PAGES && total_chars < MAX_TOTAL_CRAWL_CHARS {
            let Some(next_url) = queue.pop_front() else {
                break;
            };
            if !visited.insert(next_url.clone()) {
                continue;
            }
            if let Ok(sub_html) = fetch_guarded_text(&next_url, proxy, MAX_SINGLE_FETCH_BYTES).await
            {
                let sub_md = if looks_like_html(&sub_html) {
                    html_to_structured_markdown(&sub_html, MAX_SINGLE_PAGE_CHARS)
                } else {
                    sub_html.chars().take(MAX_SINGLE_PAGE_CHARS).collect()
                };
                if sub_md.chars().count() >= 80 {
                    total_chars += sub_md.chars().count();
                    docs.push(KnowledgeDocumentInput {
                        doc_path: next_url,
                        content: sub_md,
                    });
                }
            }
            tokio::task::yield_now().await;
        }
        (
            root_title,
            if lower_path.contains("llms") {
                "llms_txt"
            } else {
                "web"
            },
        )
    } else {
        let root_title = derive_first_heading_title(&first_body)
            .unwrap_or_else(|| parsed.host_str().unwrap_or("doc").to_string());
        let kind = if lower_path.contains("llms") {
            "llms_txt"
        } else {
            "web"
        };
        docs.push(KnowledgeDocumentInput {
            doc_path: trimmed.to_string(),
            content: first_body.chars().take(MAX_TOTAL_CRAWL_CHARS).collect(),
        });
        (root_title, kind)
    };

    let cache_dir_owned = cache_dir.to_path_buf();
    let ws_owned = workspace.map(Path::to_path_buf);
    let scope_owned = scope.to_string();
    let origin_owned = trimmed.to_string();
    tokio::task::spawn_blocking(move || {
        let idx = KnowledgeIndex::open_in_cache_dir(&cache_dir_owned)?;
        idx.upsert_source_documents(
            &derived_slug,
            &title,
            &origin_owned,
            kind,
            &scope_owned,
            ws_owned.as_deref(),
            &docs,
        )
    })
    .await
    .context("KnowledgeIndex web write panicked")?
}

fn is_supported_local_kb_ext(ext: &str) -> bool {
    matches!(
        ext,
        "md" | "mdx"
            | "txt"
            | "rst"
            | "json"
            | "yaml"
            | "yml"
            | "toml"
            | "proto"
            | "sql"
            | "csv"
            | "tsv"
            | "pdf"
            | "docx"
            | "xlsx"
            | "pptx"
    )
}

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Result<String> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    if meta.len() > max_bytes {
        bail!("File exceeds {} MiB limit", max_bytes / (1024 * 1024));
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    (&mut f).take(max_bytes + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes || buf[..buf.len().min(4096)].contains(&0) {
        bail!("Binary or oversized file");
    }
    Ok(String::from_utf8(buf)?)
}

fn extract_local_file_markdown(path: &Path) -> Result<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        extract_local_file_markdown_inner(path)
    }))
    .map_err(|_| {
        anyhow::anyhow!(
            "Document parser panicked while reading '{}'",
            path.display()
        )
    })?
}

fn extract_local_file_markdown_inner(path: &Path) -> Result<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => {
            let preview = extract_pdf_preview_background_safe(path, MAX_SINGLE_PAGE_CHARS)?;
            if preview.text.trim().chars().count() < 16 {
                bail!(
                    "PDF '{}' has no extractable text layer and system OCR fallback produced no text",
                    path.display()
                );
            }
            Ok(format!(
                "# {}\n\n{}",
                path.file_name().and_then(|s| s.to_str()).unwrap_or("PDF"),
                preview.text
            ))
        }
        "docx" => {
            let text = DocxReader::extract_text_from_file(path)?;
            Ok(format!(
                "# {}\n\n{}",
                path.file_name().and_then(|s| s.to_str()).unwrap_or("DOCX"),
                text
            ))
        }
        "xlsx" => {
            let preview = XlsxReader::extract_preview_from_file(path, None, 250)?;
            Ok(format!(
                "# {}\n\n{}",
                path.file_name().and_then(|s| s.to_str()).unwrap_or("XLSX"),
                preview.to_markdown_summary()
            ))
        }
        "pptx" => {
            let preview = PptxReader::extract_preview_from_file(path)?;
            Ok(format!(
                "# {}\n\n{}",
                path.file_name().and_then(|s| s.to_str()).unwrap_or("PPTX"),
                preview.to_markdown_summary()
            ))
        }
        "json" | "yaml" | "yml" | "toml" | "proto" | "sql" => {
            let raw = read_bounded_utf8(path, MAX_LOCAL_TEXT_BYTES)?;
            let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("spec");
            Ok(format!("# {fname}\n\n```{ext}\n{}\n```", raw.trim()))
        }
        _ => read_bounded_utf8(path, MAX_LOCAL_TEXT_BYTES),
    }
}

fn collect_local_files(roots: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
    let mut collected = Vec::new();
    for root in roots {
        let Ok(meta) = std::fs::symlink_metadata(root) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            let base = root.parent().unwrap_or(Path::new("")).to_path_buf();
            collected.push((base, root.clone()));
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<PathBuf> = rd
                .flatten()
                .filter_map(|e| {
                    let ft = e.file_type().ok()?;
                    (!ft.is_symlink()).then(|| e.path())
                })
                .collect();
            children.sort();
            for p in children {
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.starts_with('.') || SKIP_LOCAL_DIRS.contains(&name) {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else if p.is_file() {
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if is_supported_local_kb_ext(&ext) {
                        collected.push((root.clone(), p));
                        if collected.len() >= MAX_LOCAL_FILES_PER_SOURCE {
                            return collected;
                        }
                    }
                }
            }
        }
    }
    collected
}

/// Index one or more local files or reference directories (`.md`, `.pdf`, `.docx`, `.xlsx`, `.pptx`, OpenAPI `.json`/`.yaml`, etc.)
/// into `KnowledgeIndex`. Runs synchronously; call from `spawn_blocking` / background executor.
pub fn ingest_local_paths_to_kb_sync(
    paths: &[PathBuf],
    title_hint: Option<&str>,
    slug_hint: Option<&str>,
    kind_override: Option<&str>,
    scope: &str,
    workspace: Option<&Path>,
    cache_dir: &Path,
) -> Result<CachedDocEntry> {
    if paths.is_empty() {
        bail!("No local paths selected for indexing");
    }
    let first = &paths[0];
    let default_name = first
        .file_stem()
        .or_else(|| first.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("local-docs");
    let slug = slug_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_doc_slug)
        .unwrap_or_else(|| sanitize_doc_slug(default_name));
    let title = title_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if paths.len() == 1 {
                first
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(default_name)
                    .to_string()
            } else {
                format!("{default_name} (+{} items)", paths.len() - 1)
            }
        });

    let files = collect_local_files(paths);
    if files.is_empty() {
        bail!(
            "No supported reference documents (.md/.txt/.pdf/.docx/.xlsx/.pptx/.json/.yaml/.toml/.sql/.csv) found in {}",
            first.display()
        );
    }

    let mut docs = Vec::with_capacity(files.len());
    let mut last_err: Option<anyhow::Error> = None;
    let mut total_chars = 0usize;
    for (base, file_path) in &files {
        if total_chars >= MAX_TOTAL_CRAWL_CHARS {
            break;
        }
        match extract_local_file_markdown(file_path) {
            Ok(md) if !md.trim().is_empty() => {
                let rel = file_path
                    .strip_prefix(base)
                    .unwrap_or(file_path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let capped: String = md
                    .chars()
                    .take(MAX_TOTAL_CRAWL_CHARS.saturating_sub(total_chars))
                    .collect();
                total_chars += capped.chars().count();
                docs.push(KnowledgeDocumentInput {
                    doc_path: rel,
                    content: capped,
                });
            }
            Ok(_) => {}
            Err(err) => {
                last_err = Some(err);
            }
        }
    }

    if docs.is_empty() {
        if let Some(err) = last_err {
            return Err(err);
        }
        bail!("Selected files contained no extractable text");
    }

    let origin = first.to_string_lossy().to_string();
    let idx = KnowledgeIndex::open_in_cache_dir(cache_dir)?;
    idx.upsert_source_documents(
        &slug,
        &title,
        &origin,
        kind_override.unwrap_or("local_path"),
        scope,
        workspace,
        &docs,
    )
}

/// WorkBuddy-inspired 1-click Deliverable Save-Back: saves an assistant deliverable / research synthesis
/// as a durable Markdown file (`.codex/docs/<slug>.md` for workspace scope or `<cache_dir>/artifacts/<slug>.md`
/// for global scope) and indexes it immediately into `KnowledgeIndex`.
pub fn save_artifact_to_kb_sync(
    title: &str,
    slug_hint: Option<&str>,
    markdown_content: &str,
    scope: &str,
    workspace: Option<&Path>,
    cache_dir: &Path,
) -> Result<(CachedDocEntry, PathBuf)> {
    let trimmed = markdown_content.trim();
    if trimmed.is_empty() {
        bail!("Cannot archive an empty message into Reference Docs");
    }
    let clean_title = if title.trim().is_empty() {
        derive_first_heading_title(trimmed).unwrap_or_else(|| "Saved Deliverable".into())
    } else {
        title.trim().chars().take(120).collect()
    };
    let slug = slug_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_doc_slug)
        .unwrap_or_else(|| sanitize_doc_slug(&clean_title));

    let target_dir = if scope == "workspace" {
        if let Some(ws) = workspace {
            ws.join(".codex").join("docs")
        } else {
            cache_dir.join("artifacts")
        }
    } else {
        cache_dir.join("artifacts")
    };
    std::fs::create_dir_all(&target_dir)?;
    let file_path = target_dir.join(format!("{slug}.md"));
    let body_with_heading = if trimmed.starts_with('#') {
        format!("{trimmed}\n")
    } else {
        format!("# {clean_title}\n\n{trimmed}\n")
    };
    std::fs::write(&file_path, &body_with_heading)?;

    let idx = KnowledgeIndex::open_in_cache_dir(cache_dir)?;
    let entry = idx.upsert_source_documents(
        &slug,
        &clean_title,
        &file_path.to_string_lossy(),
        "artifact",
        scope,
        workspace,
        &[KnowledgeDocumentInput {
            doc_path: format!("{slug}.md"),
            content: body_with_heading,
        }],
    )?;
    Ok((entry, file_path))
}

fn parse_simple_docs_toml_paths(raw: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in raw.lines() {
        let stripped = line.split('#').next().unwrap_or("").trim();
        if stripped.is_empty() {
            continue;
        }
        let Some((key, val)) = stripped.split_once('=') else {
            // Also catch quoted items on multi-line `paths = [ ... ]` arrays.
            let q = stripped.trim_matches(',').trim();
            if (q.starts_with('"') && q.ends_with('"'))
                || (q.starts_with('\'') && q.ends_with('\''))
            {
                let inner = q[1..q.len() - 1].trim();
                if !inner.is_empty() {
                    paths.push(inner.to_string());
                }
            }
            continue;
        };
        let k = key.trim();
        if k != "path" && k != "paths" {
            continue;
        }
        let mut rest = val.trim();
        while let Some(q_idx) = rest.find(['"', '\'']) {
            let quote = rest.as_bytes()[q_idx] as char;
            let after = &rest[q_idx + 1..];
            let Some(end_idx) = after.find(quote) else {
                break;
            };
            let item = after[..end_idx].trim();
            if !item.is_empty() {
                paths.push(item.to_string());
            }
            rest = &after[end_idx + 1..];
        }
    }
    paths
}

/// Auto-sync `<workspace>/.codex/wiki/*.md` (Qoder-style Repo Wiki) and any local paths declared in
/// `<workspace>/.codex/docs.toml` into `KnowledgeIndex` (`scope = "workspace"`).
pub fn sync_workspace_wiki_and_docs_manifest(
    workspace: &Path,
    cache_dir: &Path,
) -> Result<Vec<CachedDocEntry>> {
    let idx = KnowledgeIndex::open_in_cache_dir(cache_dir)?;
    let mut synced = Vec::new();

    // 1. Sync `.codex/wiki/*.md` as slug `repo-wiki` (`kind = "wiki"`).
    let wiki_dir = workspace.join(".codex").join("wiki");
    if wiki_dir.is_dir() {
        let wiki_files = collect_local_files(std::slice::from_ref(&wiki_dir));
        let mut wiki_docs = Vec::new();
        for (_, fp) in wiki_files {
            if fp.extension().and_then(|e| e.to_str()) == Some("md") {
                if let Ok(md) = read_bounded_utf8(&fp, MAX_LOCAL_TEXT_BYTES) {
                    if !md.trim().is_empty() {
                        let rel = fp
                            .strip_prefix(workspace)
                            .unwrap_or(&fp)
                            .to_string_lossy()
                            .replace('\\', "/");
                        wiki_docs.push(KnowledgeDocumentInput {
                            doc_path: rel,
                            content: md,
                        });
                    }
                }
            }
        }
        if !wiki_docs.is_empty() {
            let entry = idx.upsert_source_documents(
                "repo-wiki",
                "Repo Wiki (.codex/wiki)",
                &wiki_dir.to_string_lossy(),
                "wiki",
                "workspace",
                Some(workspace),
                &wiki_docs,
            )?;
            synced.push(entry);
        } else {
            let _ = idx.delete_source("repo-wiki", Some(workspace));
        }
    }

    // 2. Sync `.codex/docs/*.md` saved workspace artifacts.
    let saved_docs_dir = workspace.join(".codex").join("docs");
    if saved_docs_dir.is_dir() {
        if let Ok(rd) = std::fs::read_dir(&saved_docs_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) != Some("md") {
                    continue;
                }
                let Ok(md) = read_bounded_utf8(&p, MAX_LOCAL_TEXT_BYTES) else {
                    continue;
                };
                if md.trim().is_empty() {
                    continue;
                }
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("artifact");
                let title = derive_first_heading_title(&md).unwrap_or_else(|| stem.to_string());
                if let Ok(saved) = idx.upsert_source_documents(
                    stem,
                    &title,
                    &p.to_string_lossy(),
                    "artifact",
                    "workspace",
                    Some(workspace),
                    &[KnowledgeDocumentInput {
                        doc_path: format!(".codex/docs/{stem}.md"),
                        content: md,
                    }],
                ) {
                    synced.push(saved);
                }
            }
        }
    }

    // 3. Sync declarative `.codex/docs.toml` local paths (`paths = ["docs/api", "specs/openapi.yaml"]`).
    let manifest_path = workspace.join(".codex").join("docs.toml");
    if manifest_path.is_file() {
        if let Ok(raw_toml) = read_bounded_utf8(&manifest_path, 256 * 1024) {
            for rel_str in parse_simple_docs_toml_paths(&raw_toml) {
                let candidate = workspace.join(&rel_str);
                let Ok(canon_ws) = std::fs::canonicalize(workspace) else {
                    continue;
                };
                let Ok(canon_target) = std::fs::canonicalize(&candidate) else {
                    continue;
                };
                if !canon_target.starts_with(&canon_ws) {
                    continue;
                }
                let slug = sanitize_doc_slug(&rel_str);
                if let Ok(entry) = ingest_local_paths_to_kb_sync(
                    &[canon_target],
                    Some(&rel_str),
                    Some(&slug),
                    Some("local_path"),
                    "workspace",
                    Some(workspace),
                    cache_dir,
                ) {
                    synced.push(entry);
                }
            }
        }
    }

    Ok(synced)
}

/// Synthesize or refresh deterministic Pure-Rust baseline Repo Wiki cards (`overview.md` + `architecture.md`)
/// inside `<workspace>/.codex/wiki/` and index them into `KnowledgeIndex`.
pub fn generate_workspace_wiki_baseline_sync(
    workspace: &Path,
    cache_dir: &Path,
) -> Result<(CachedDocEntry, Vec<PathBuf>)> {
    let wiki_dir = workspace.join(".codex").join("wiki");
    std::fs::create_dir_all(&wiki_dir)?;

    let repo_name = workspace
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("workspace");

    // Inspect top-level layout, Cargo workspace crates / JS packages / Python / Go manifests.
    let mut top_dirs = Vec::new();
    let mut manifests = Vec::new();
    if let Ok(rd) = std::fs::read_dir(workspace) {
        let mut names: Vec<(String, bool)> = rd
            .flatten()
            .filter_map(|e| {
                let ft = e.file_type().ok()?;
                if ft.is_symlink() {
                    return None;
                }
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') || SKIP_LOCAL_DIRS.contains(&name.as_str()) {
                    return None;
                }
                Some((name, ft.is_dir()))
            })
            .collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, is_dir) in names {
            if is_dir {
                top_dirs.push(name);
            } else if matches!(
                name.as_str(),
                "Cargo.toml"
                    | "package.json"
                    | "pnpm-workspace.yaml"
                    | "pyproject.toml"
                    | "go.mod"
                    | "Makefile"
                    | "justfile"
                    | "AGENTS.md"
                    | "CLAUDE.md"
                    | "README.md"
            ) {
                manifests.push(name);
            }
        }
    }

    let mut sub_modules = Vec::new();
    for container in ["crates", "packages", "apps", "services", "src"] {
        let dir = workspace.join(container);
        if !dir.is_dir() {
            continue;
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut entries: Vec<String> = rd
                .flatten()
                .filter_map(|e| {
                    let ft = e.file_type().ok()?;
                    (!ft.is_symlink() && ft.is_dir())
                        .then(|| format!("{container}/{}", e.file_name().to_string_lossy()))
                })
                .collect();
            entries.sort();
            for item in entries.into_iter().take(32) {
                // Check if Cargo.toml has a description
                let desc = std::fs::read_to_string(workspace.join(&item).join("Cargo.toml"))
                    .ok()
                    .and_then(|toml_text| {
                        toml_text.lines().find_map(|l| {
                            let t = l.trim();
                            t.strip_prefix("description")
                                .and_then(|r| r.trim().strip_prefix('='))
                                .map(|v| v.trim().trim_matches('"').to_string())
                        })
                    });
                if let Some(d) = desc {
                    sub_modules.push(format!("- `{item}` — {d}"));
                } else {
                    sub_modules.push(format!("- `{item}`"));
                }
            }
        }
    }

    let readme_headings: Vec<String> = ["AGENTS.md", "README.md"]
        .iter()
        .filter_map(|name| read_bounded_utf8(&workspace.join(name), 256 * 1024).ok())
        .flat_map(|text| {
            text.lines()
                .filter(|l| l.starts_with("# ") || l.starts_with("## "))
                .take(16)
                .map(|l| format!("- {}", l.trim()))
                .collect::<Vec<_>>()
        })
        .collect();

    let overview_path = wiki_dir.join("overview.md");
    let overview_md = format!(
        "# {repo_name} — Repo Wiki Overview\n\n\
         ## Top-Level Manifests & Entrypoints\n\n\
         {}\n\n\
         ## Directory Topology\n\n\
         {}\n\n\
         ## Key Documentation Headings\n\n\
         {}\n",
        if manifests.is_empty() {
            "- (No standard manifest detected at root)".into()
        } else {
            manifests
                .iter()
                .map(|m| format!("- `{m}`"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        if top_dirs.is_empty() {
            "- (Single-directory workspace)".into()
        } else {
            top_dirs
                .iter()
                .map(|d| format!("- `{d}/`"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        if readme_headings.is_empty() {
            "- Run `/wiki <topic>` in chat to synthesize deep module cards.".into()
        } else {
            readme_headings.join("\n")
        }
    );
    std::fs::write(&overview_path, overview_md)?;

    let arch_path = wiki_dir.join("architecture.md");
    let arch_md = format!(
        "# {repo_name} — Module & Crate Map\n\n\
         ## Discovered Modules & Packages\n\n\
         {}\n\n\
         ## Maintaining Knowledge Cards\n\n\
         - Place team conventions, ADR summaries, or subsystem cards in `.codex/wiki/<topic>.md`.\n\
         - Use `/wiki <topic>` in Codex Native to have the Agent trace call graphs and write a verified Knowledge Card.\n\
         - All `.codex/wiki/*.md` files are automatically indexed into `@doc:repo-wiki` (`kb_search` / `kb_read_section`).\n",
        if sub_modules.is_empty() {
            "- Root-level source tree".into()
        } else {
            sub_modules.join("\n")
        }
    );
    std::fs::write(&arch_path, arch_md)?;

    let synced = sync_workspace_wiki_and_docs_manifest(workspace, cache_dir)?;
    let wiki_entry = synced
        .into_iter()
        .find(|e| e.slug == "repo-wiki")
        .ok_or_else(|| anyhow::anyhow!("Failed to index generated Repo Wiki"))?;
    Ok((wiki_entry, vec![overview_path, arch_path]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_ingest_artifact_saveback_and_repo_wiki_sync_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().join("cache");
        let ws = dir.path().join("project");
        std::fs::create_dir_all(ws.join("specs")).unwrap();
        std::fs::create_dir_all(ws.join("crates/core")).unwrap();
        std::fs::write(
            ws.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/core\"]\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("crates/core/Cargo.toml"),
            "[package]\nname = \"core\"\ndescription = \"Core state machine\"\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("specs/openapi.yaml"),
            "openapi: 3.1.0\npaths:\n  /v1/orders:\n    post:\n      summary: Create order\n",
        )
        .unwrap();

        // 1. Local OpenAPI spec indexing
        let local_entry = ingest_local_paths_to_kb_sync(
            &[ws.join("specs")],
            Some("Order OpenAPI Specs"),
            Some("order-openapi"),
            None,
            "workspace",
            Some(&ws),
            &cache_dir,
        )
        .unwrap();
        assert_eq!(local_entry.slug, "order-openapi");
        assert_eq!(local_entry.kind, "local_path");

        // 2. 1-Click Deliverable Save-Back
        let (art_entry, art_path) = save_artifact_to_kb_sync(
            "延迟毛刺排查结论",
            Some("latency-rca"),
            "## 根因\n\nWAL checkpoint 与主线程锁竞争。",
            "workspace",
            Some(&ws),
            &cache_dir,
        )
        .unwrap();
        assert!(art_path.exists());
        assert_eq!(art_entry.kind, "artifact");

        // 3. Repo Wiki baseline generation & sync
        let (wiki_entry, wiki_files) =
            generate_workspace_wiki_baseline_sync(&ws, &cache_dir).unwrap();
        assert_eq!(wiki_entry.slug, "repo-wiki");
        assert_eq!(wiki_entry.kind, "wiki");
        assert_eq!(wiki_files.len(), 2);

        let idx = KnowledgeIndex::open_in_cache_dir(&cache_dir).unwrap();
        let hits = idx.search_fts("Core state machine", Some("repo-wiki"), None, Some(&ws), 5);
        assert!(!hits.is_empty());
        let oapi_hits = idx.search_fts("/v1/orders", None, None, Some(&ws), 5);
        assert!(!oapi_hits.is_empty());
    }
}
