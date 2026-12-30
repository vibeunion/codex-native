//! Read-only parallel-safe Agent Tools for Reference Docs & Repo Wiki:
//! - `kb_list_sources`
//! - `kb_search`
//! - `kb_read_section`

use super::{default_docs_cache_dir, KnowledgeIndex};
use crate::codebase_index::EmbeddingConfig;
use crate::tools::Tool;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct KbListSourcesTool {
    workspace_dir: PathBuf,
    cache_dir: PathBuf,
}

impl KbListSourcesTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            cache_dir: default_docs_cache_dir(),
        }
    }

    pub fn with_cache_dir(mut self, cache_dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = cache_dir.into();
        self
    }
}

#[async_trait]
impl Tool for KbListSourcesTool {
    fn name(&self) -> &str {
        "kb_list_sources"
    }

    fn description(&self) -> &str {
        "List indexed Reference Docs (@docs), local PDF/Office/OpenAPI document packs, saved deliverables, and workspace Repo Wiki (.codex/wiki) available for `kb_search` and `kb_read_section`."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "description": "Optional filter: 'web', 'llms_txt', 'local_path', 'artifact', or 'wiki'"
                }
            }
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let kind_filter = arguments
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let ws = self.workspace_dir.clone();
        let cache_dir = self.cache_dir.clone();

        let (entries, sync_err) = tokio::task::spawn_blocking(move || -> Result<_> {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<_> {
                let sync_err =
                    super::ingest::sync_workspace_wiki_and_docs_manifest(&ws, &cache_dir)
                        .err()
                        .map(|e| format!("{e:#}"));
                let idx = KnowledgeIndex::open_in_cache_dir(&cache_dir)
                    .map_err(|e| anyhow!("Failed to open Reference Docs library index: {e:#}"))?;
                Ok((idx.list_sources(Some(&ws)), sync_err))
            }))
            .map_err(|_| anyhow!("Reference Docs library synchronization panicked"))?
        })
        .await??;

        let filtered: Vec<_> = entries
            .into_iter()
            .filter(|e| kind_filter.as_deref().is_none_or(|k| e.kind == k))
            .collect();
        if filtered.is_empty() {
            if let Some(err) = sync_err {
                return Ok(format!(
                    "No Reference Docs or Repo Wiki sources are indexed yet (sync warning: {err})."
                ));
            }
            return Ok(
                "No Reference Docs or Repo Wiki sources are currently indexed for this workspace."
                    .into(),
            );
        }

        let mut lines = Vec::with_capacity(filtered.len() + 1);
        lines.push(format!(
            "Indexed Reference Docs & Repo Wiki ({} source(s)):",
            filtered.len()
        ));
        for e in filtered {
            lines.push(format!(
                "- `@doc:{}` | title: \"{}\" | kind: {} | scope: {} | docs: {} | chunks: {} | chars: {} | origin: {}",
                e.slug,
                e.title,
                e.kind,
                e.scope,
                e.doc_count,
                e.chunk_count,
                e.char_count,
                e.url
            ));
        }
        if let Some(err) = sync_err {
            lines.push(format!("\n[Docs sync warning: {err}]"));
        }
        Ok(lines.join("\n"))
    }
}

pub struct KbSearchTool {
    workspace_dir: PathBuf,
    cache_dir: PathBuf,
}

impl KbSearchTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            cache_dir: default_docs_cache_dir(),
        }
    }

    pub fn with_cache_dir(mut self, cache_dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = cache_dir.into();
        self
    }
}

#[async_trait]
impl Tool for KbSearchTool {
    fn name(&self) -> &str {
        "kb_search"
    }

    fn description(&self) -> &str {
        "Search indexed Reference Docs (@docs), local PDF/Office/OpenAPI packs, saved deliverables, and Repo Wiki (.codex/wiki) using weighted SQLite FTS5 BM25 (+ optional BYOK embeddings). Returns ranked chunks with `chunk_id` and section breadcrumbs; follow up with `kb_read_section` to read complete sections or code examples."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Keywords, API/symbol name, error message, or domain concept to search"
                },
                "source": {
                    "type": "string",
                    "description": "Optional source slug (e.g. 'repo-wiki' or 'gpui-guide' without '@doc:' prefix) to restrict search"
                },
                "kind": {
                    "type": "string",
                    "description": "Optional source kind filter: 'web', 'llms_txt', 'local_path', 'artifact', or 'wiki'"
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 20,
                    "description": "Max matching chunks to return (default 6)"
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let query = arguments
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("kb_search requires a non-empty 'query'"))?
            .to_string();
        let source = arguments
            .get("source")
            .and_then(Value::as_str)
            .map(|s| s.trim().trim_start_matches("@doc:").to_string())
            .filter(|s| !s.is_empty());
        let kind = arguments
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let limit = arguments
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(6)
            .clamp(1, 20) as usize;

        let ws = self.workspace_dir.clone();
        let cache_dir = self.cache_dir.clone();
        let (idx, sync_err) =
            tokio::task::spawn_blocking(move || -> Result<(KnowledgeIndex, Option<String>)> {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                    || -> Result<(KnowledgeIndex, Option<String>)> {
                        let sync_err =
                            super::ingest::sync_workspace_wiki_and_docs_manifest(&ws, &cache_dir)
                                .err()
                                .map(|e| format!("{e:#}"));
                        let idx = KnowledgeIndex::open_in_cache_dir(&cache_dir).map_err(|e| {
                            anyhow!("Failed to open Reference Docs library index: {e:#}")
                        })?;
                        Ok((idx, sync_err))
                    },
                ))
                .map_err(|_| anyhow!("Reference Docs library search panicked"))?
            })
            .await??;

        let embed_cfg = EmbeddingConfig::from_environment();
        if let Some(cfg) = &embed_cfg {
            let _ = idx.embed_missing_chunks(cfg, source.as_deref(), 24).await;
        }
        let hits = idx
            .search_hybrid(
                &query,
                source.as_deref(),
                kind.as_deref(),
                Some(&self.workspace_dir),
                limit,
                embed_cfg.as_ref(),
            )
            .await;

        let flywheel_banner =
            super::flywheel::format_flywheel_priority_matches(&self.workspace_dir, &query);

        let sync_note = sync_err
            .as_ref()
            .map(|err| format!("\n\n[Docs sync warning: {err}]"))
            .unwrap_or_default();

        if hits.is_empty() {
            if let Some(priority) = flywheel_banner {
                return Ok(format!(
                    "{priority}\n\n(No additional fuzzy FTS5/Embedding chunks matched \"{query}\".){sync_note}"
                ));
            }
            return Ok(format!(
                "No Reference Docs or Repo Wiki chunks matched query: \"{query}\". Call `kb_list_sources` to check indexed slugs.{sync_note}"
            ));
        }

        let formatted = hits
            .into_iter()
            .enumerate()
            .map(|(i, h)| {
                let breadcrumb = if h.heading_path.is_empty() {
                    String::new()
                } else {
                    format!(" | section: {}", h.heading_path)
                };
                format!(
                    "{}. [chunk_id={}] @doc:{} ({}) — {}:{}-{}{} [{} score={:.3}]\n{}",
                    i + 1,
                    h.chunk_id,
                    h.source_slug,
                    h.kind,
                    h.doc_path,
                    h.start_line,
                    h.end_line,
                    breadcrumb,
                    h.match_mode,
                    h.score,
                    h.snippet
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");

        let body = if let Some(priority) = flywheel_banner {
            format!("{priority}\n\n{formatted}")
        } else {
            formatted
        };

        Ok(format!(
            "{body}{sync_note}\n\nTip: Call `kb_read_section` with `chunk_id` (and `include_neighbors: true` if needed) to read the complete untruncated section."
        ))
    }
}

pub struct KbReadSectionTool {
    workspace_dir: PathBuf,
    cache_dir: PathBuf,
}

impl KbReadSectionTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            cache_dir: default_docs_cache_dir(),
        }
    }

    pub fn with_cache_dir(mut self, cache_dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = cache_dir.into();
        self
    }
}

#[async_trait]
impl Tool for KbReadSectionTool {
    fn name(&self) -> &str {
        "kb_read_section"
    }

    fn description(&self) -> &str {
        "Read the full untruncated content of a Reference Doc or Repo Wiki chunk by `chunk_id` (from `kb_search`) or by `(source, section)`, optionally expanding adjacent chunks (`include_neighbors: true`)."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "chunk_id": {
                    "type": "integer",
                    "description": "Exact chunk_id returned by `kb_search`"
                },
                "source": {
                    "type": "string",
                    "description": "Optional source slug (e.g. 'repo-wiki' or 'gpui-guide') when reading by section heading"
                },
                "section": {
                    "type": "string",
                    "description": "Optional heading or phrase to locate within `source` when `chunk_id` is omitted"
                },
                "include_neighbors": {
                    "type": "boolean",
                    "description": "If true, also include immediately preceding and following chunks from the same document (default false)"
                }
            }
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let chunk_id = arguments.get("chunk_id").and_then(Value::as_i64);
        let source = arguments
            .get("source")
            .and_then(Value::as_str)
            .map(|s| s.trim().trim_start_matches("@doc:").to_string())
            .filter(|s| !s.is_empty());
        let section = arguments
            .get("section")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let include_neighbors = arguments
            .get("include_neighbors")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let ws = self.workspace_dir.clone();
        let cache_dir = self.cache_dir.clone();
        let view = tokio::task::spawn_blocking(move || -> Result<_> {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<_> {
                let idx = KnowledgeIndex::open_in_cache_dir(&cache_dir)
                    .map_err(|e| anyhow!("Failed to open Reference Docs library index: {e:#}"))?;
                idx.read_section(
                    chunk_id,
                    source.as_deref(),
                    section.as_deref(),
                    Some(&ws),
                    include_neighbors,
                )
            }))
            .map_err(|_| anyhow!("Reference Docs library read_section panicked"))?
        })
        .await??;

        let nav = format!(
            "prev_chunk_id={} | next_chunk_id={}",
            view.prev_chunk_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "none".into()),
            view.next_chunk_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "none".into()),
        );
        Ok(format!(
            "📖 @doc:{} (\"{}\") — {}:{}-{}{}\n[chunk_id={} | {}]\n\n{}",
            view.source_slug,
            view.source_title,
            view.doc_path,
            view.start_line,
            view.end_line,
            if view.heading_path.is_empty() {
                String::new()
            } else {
                format!(" | {}", view.heading_path)
            },
            view.chunk_id,
            nav,
            view.content
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::kb::KnowledgeDocumentInput;

    #[tokio::test]
    async fn kb_tools_list_search_and_read_section_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        let idx = KnowledgeIndex::open_in_cache_dir(&cache).unwrap();
        idx.upsert_source_documents(
            "blade-metal",
            "Blade Metal Renderer Guide",
            "https://example.com/blade",
            "web",
            "workspace",
            Some(&ws),
            &[KnowledgeDocumentInput {
                doc_path: "blade/pipeline.md".into(),
                content: "# Blade Pipeline\n\n## Surface Config\n\nUse `SurfaceInfo::srgb()` for macOS Metal swapchains.\n".into(),
            }],
        )
        .unwrap();

        let list_tool = KbListSourcesTool::new(&ws).with_cache_dir(&cache);
        let listed = list_tool.execute(json!({})).await.unwrap();
        assert!(listed.contains("@doc:blade-metal"), "listed={listed}");

        let search_tool = KbSearchTool::new(&ws).with_cache_dir(&cache);
        let hits = search_tool
            .execute(json!({ "query": "SurfaceInfo swapchains" }))
            .await
            .unwrap();
        assert!(hits.contains("chunk_id="), "hits={hits}");
        assert!(hits.contains("@doc:blade-metal"), "hits={hits}");

        let read_tool = KbReadSectionTool::new(&ws).with_cache_dir(&cache);
        let full = read_tool
            .execute(json!({ "source": "blade-metal", "section": "Surface Config" }))
            .await
            .unwrap();
        assert!(full.contains("SurfaceInfo::srgb()"), "full={full}");
    }
}
