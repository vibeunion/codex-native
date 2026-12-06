use crate::codex_memories::search_codex_memories;
use crate::tools::Tool;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct SearchCodexMemoryTool {
    codex_home: PathBuf,
}

impl SearchCodexMemoryTool {
    pub fn new(codex_home: PathBuf) -> Self {
        Self { codex_home }
    }
}

#[async_trait]
impl Tool for SearchCodexMemoryTool {
    fn name(&self) -> &str {
        "search_codex_memory"
    }

    fn description(&self) -> &str {
        "Search long-term Codex memories (~/.codex/memories and rollout summaries) for historical project context, preferences, and prior decisions."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Keywords or phrase to search in Codex long-term memories"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maximum number of hits to return (default 6, max 20)",
                    "default": 6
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
            .ok_or_else(|| anyhow::anyhow!("Missing required 'query' parameter"))?;
        let max_results = arguments
            .get("max_results")
            .and_then(Value::as_u64)
            .unwrap_or(6)
            .clamp(1, 20) as usize;

        let hits = search_codex_memories(&self.codex_home, query, max_results);
        if hits.is_empty() {
            return Ok(format!("No Codex memory entries matched '{query}'."));
        }

        let mut out = format!(
            "Found {} Codex memory match(es) for '{query}':\n",
            hits.len()
        );
        for (idx, hit) in hits.into_iter().enumerate() {
            out.push_str(&format!(
                "\n{}. [{}] {}\n{}\n",
                idx + 1,
                hit.source,
                hit.heading,
                hit.snippet
            ));
        }
        Ok(out.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn search_codex_memory_tool_returns_matching_snippets() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("memories")).unwrap();
        std::fs::write(
            dir.path().join("memories/MEMORY.md"),
            "# Relay Config\nAlways use CARGO_TARGET_DIR=/Volumes/space/cargo-target.",
        )
        .unwrap();

        let tool = SearchCodexMemoryTool::new(dir.path().to_path_buf());
        let out = tool
            .execute(json!({ "query": "CARGO_TARGET_DIR" }))
            .await
            .unwrap();
        assert!(out.contains("Relay Config"));
        assert!(out.contains("/Volumes/space/cargo-target"));
    }
}
