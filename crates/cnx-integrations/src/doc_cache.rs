//! Reference Docs & Repo Wiki integration facade backed by `cnx_tools::tools::kb::KnowledgeIndex`.
//! Preserves 100% backward compatibility with `doc_cache` callers while upgrading single-page
//! flat `.txt` snapshots to multi-page / PDF / Office / OpenAPI / Repo Wiki SQLite FTS5 + RRF indexing.

use anyhow::Result;
use cnx_providers::proxy::ProxyConfig;
pub use cnx_tools::tools::kb::{
    chunker::extract_html_title,
    default_docs_cache_dir, format_knowledge_catalog_appendix,
    ingest::{
        generate_workspace_wiki_baseline_sync, ingest_local_paths_to_kb_sync, ingest_url_to_kb,
        save_artifact_to_kb_sync, sync_workspace_wiki_and_docs_manifest,
    },
    sanitize_doc_slug, CachedDocEntry, KnowledgeChunkHit, KnowledgeDocumentInput, KnowledgeIndex,
    KnowledgeSectionView,
};
use std::path::Path;

const LEGACY_MAX_CLEAN_DOC_CHARS: usize = 65_536;

pub fn html_to_clean_text(html: &str) -> String {
    cnx_tools::tools::kb::chunker::html_to_structured_markdown(html, LEGACY_MAX_CLEAN_DOC_CHARS)
}

pub fn save_cached_doc_raw(
    cache_dir: &Path,
    url: &str,
    slug_hint: Option<&str>,
    title: &str,
    clean_text: &str,
) -> Result<CachedDocEntry> {
    save_cached_doc_scoped(cache_dir, url, slug_hint, title, clean_text, "global", None)
}

pub fn save_cached_doc_scoped(
    cache_dir: &Path,
    url: &str,
    slug_hint: Option<&str>,
    title: &str,
    clean_text: &str,
    scope: &str,
    workspace: Option<&Path>,
) -> Result<CachedDocEntry> {
    let derived_slug = slug_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(sanitize_doc_slug)
        .unwrap_or_else(|| {
            sanitize_doc_slug(
                url.trim()
                    .trim_start_matches("https://")
                    .trim_start_matches("http://"),
            )
        });
    let idx = KnowledgeIndex::open_in_cache_dir(cache_dir)?;
    idx.upsert_source_documents(
        &derived_slug,
        title,
        url,
        "web",
        scope,
        workspace,
        &[KnowledgeDocumentInput {
            doc_path: url.trim().to_string(),
            content: clean_text.to_string(),
        }],
    )
}

pub async fn fetch_and_cache_doc(
    url: &str,
    slug_hint: Option<&str>,
    cache_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<CachedDocEntry> {
    ingest_url_to_kb(url, slug_hint, "global", None, cache_dir, proxy).await
}

pub async fn fetch_and_cache_doc_scoped(
    url: &str,
    slug_hint: Option<&str>,
    scope: &str,
    workspace: Option<&Path>,
    cache_dir: &Path,
    proxy: &ProxyConfig,
) -> Result<CachedDocEntry> {
    ingest_url_to_kb(url, slug_hint, scope, workspace, cache_dir, proxy).await
}

pub fn list_cached_docs(cache_dir: &Path) -> Vec<CachedDocEntry> {
    list_cached_docs_for_workspace(cache_dir, None)
}

pub fn list_cached_docs_for_workspace(
    cache_dir: &Path,
    workspace: Option<&Path>,
) -> Vec<CachedDocEntry> {
    KnowledgeIndex::open_in_cache_dir(cache_dir)
        .map(|idx| idx.list_sources(workspace))
        .unwrap_or_default()
}

pub fn load_cached_doc_text(cache_dir: &Path, slug: &str, max_chars: usize) -> Result<String> {
    load_cached_doc_text_for_workspace(cache_dir, slug, None, max_chars)
}

pub fn load_cached_doc_text_for_workspace(
    cache_dir: &Path,
    slug: &str,
    workspace: Option<&Path>,
    max_chars: usize,
) -> Result<String> {
    let idx = KnowledgeIndex::open_in_cache_dir(cache_dir)?;
    idx.load_source_text(slug, workspace, max_chars)
}

pub fn delete_cached_doc(cache_dir: &Path, slug: &str) -> Result<()> {
    delete_cached_doc_for_workspace(cache_dir, slug, None)
}

pub fn delete_cached_doc_for_workspace(
    cache_dir: &Path,
    slug: &str,
    workspace: Option<&Path>,
) -> Result<()> {
    let idx = KnowledgeIndex::open_in_cache_dir(cache_dir)?;
    let _ = idx.delete_source(slug, workspace)?;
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
        assert!(text.contains("# GPUI"));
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
        assert!(cleaned.contains("One <two> \"three\" 'four'"));
        assert!(cleaned.contains("Next"));

        let huge = format!("<p>{}</p>", "a".repeat(LEGACY_MAX_CLEAN_DOC_CHARS + 500));
        assert!(html_to_clean_text(&huge).chars().count() <= LEGACY_MAX_CLEAN_DOC_CHARS);
    }
}
