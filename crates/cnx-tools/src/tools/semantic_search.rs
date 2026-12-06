//! Hybrid FTS5 + optional embedding workspace search tool (`semantic_search`).

use super::Tool;
use crate::codebase_index::{CodebaseIndex, EmbeddingConfig};
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct SemanticSearchTool {
    workspace_dir: PathBuf,
}

impl SemanticSearchTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
        }
    }
}

#[async_trait]
impl Tool for SemanticSearchTool {
    fn name(&self) -> &str {
        "semantic_search"
    }

    fn description(&self) -> &str {
        "Incrementally index the workspace with SQLite FTS5 (+ optional local embeddings) and retrieve ranked code chunks by symbol, concept, or keywords."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Natural language or symbol query" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 25, "description": "Max results (default 8)" }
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
            .ok_or_else(|| anyhow::anyhow!("semantic_search requires a non-empty query"))?
            .to_string();
        let limit = arguments
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(8)
            .clamp(1, 25) as usize;

        let ws = self.workspace_dir.clone();
        let embed_cfg = EmbeddingConfig::from_environment();
        let mut idx = tokio::task::spawn_blocking(move || -> Result<CodebaseIndex> {
            let mut idx = CodebaseIndex::open_for_workspace(&ws)?;
            let _ = idx.sync_workspace(&ws)?;
            Ok(idx)
        })
        .await??;

        if let Some(cfg) = &embed_cfg {
            let _ = idx.embed_missing_chunks(cfg, 32).await;
        }
        let hits = idx.search_hybrid(&query, limit, embed_cfg.as_ref()).await;
        if hits.is_empty() {
            return Ok(format!("No indexed code chunks matched query: {query}"));
        }
        let formatted = hits
            .into_iter()
            .enumerate()
            .map(|(i, h)| {
                let sym = if h.symbol.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", h.symbol)
                };
                format!(
                    "{}. {}:{}-{}{} [{} score={:.3}]\n{}",
                    i + 1,
                    h.rel_path,
                    h.start_line,
                    h.end_line,
                    sym,
                    h.source,
                    h.score,
                    h.snippet
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        Ok(formatted)
    }
}
