//! Agent tools backed by `crate::lsp::LspManager`.

use super::Tool;
use crate::lsp::LspManager;
use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;

pub struct LspDefinitionTool {
    manager: Arc<LspManager>,
}

impl LspDefinitionTool {
    pub fn new(manager: Arc<LspManager>) -> Self {
        Self { manager }
    }
}

#[async_trait]
impl Tool for LspDefinitionTool {
    fn name(&self) -> &str {
        "lsp_definition"
    }

    fn description(&self) -> &str {
        "Resolve go-to-definition for a symbol at a 1-based line and column using a local LSP server (rust-analyzer, typescript-language-server, pyright, gopls, clangd)."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Workspace-relative or absolute file path" },
                "line": { "type": "integer", "minimum": 1, "description": "1-based line number" },
                "character": { "type": "integer", "minimum": 1, "description": "1-based column number" }
            },
            "required": ["path", "line", "character"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let path = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("lsp_definition requires path"))?;
        let line = arguments
            .get("line")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow::anyhow!("lsp_definition requires line"))?
            as u32;
        let col = arguments
            .get("character")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow::anyhow!("lsp_definition requires character"))?
            as u32;
        let locs = self.manager.definition(path, line, col).await?;
        if locs.is_empty() {
            return Ok("No definition location returned by LSP server.".into());
        }
        Ok(locs
            .into_iter()
            .map(|l| format!("{}:{}:{}", l.file, l.line, l.col))
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

pub struct LspReferencesTool {
    manager: Arc<LspManager>,
}

impl LspReferencesTool {
    pub fn new(manager: Arc<LspManager>) -> Self {
        Self { manager }
    }
}

#[async_trait]
impl Tool for LspReferencesTool {
    fn name(&self) -> &str {
        "lsp_references"
    }

    fn description(&self) -> &str {
        "Find semantic references across the workspace for a symbol at a 1-based line and column using LSP."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "line": { "type": "integer", "minimum": 1 },
                "character": { "type": "integer", "minimum": 1 },
                "include_declaration": { "type": "boolean" }
            },
            "required": ["path", "line", "character"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let path = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("lsp_references requires path"))?;
        let line = arguments
            .get("line")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow::anyhow!("lsp_references requires line"))?
            as u32;
        let col = arguments
            .get("character")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow::anyhow!("lsp_references requires character"))?
            as u32;
        let include_decl = arguments
            .get("include_declaration")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let locs = self
            .manager
            .references(path, line, col, include_decl)
            .await?;
        if locs.is_empty() {
            return Ok("No references returned by LSP server.".into());
        }
        Ok(locs
            .into_iter()
            .take(100)
            .map(|l| format!("{}:{}:{}", l.file, l.line, l.col))
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

pub struct LspHoverTool {
    manager: Arc<LspManager>,
}

impl LspHoverTool {
    pub fn new(manager: Arc<LspManager>) -> Self {
        Self { manager }
    }
}

#[async_trait]
impl Tool for LspHoverTool {
    fn name(&self) -> &str {
        "lsp_hover"
    }

    fn description(&self) -> &str {
        "Inspect type signature and documentation at a 1-based line and column using LSP hover."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "line": { "type": "integer", "minimum": 1 },
                "character": { "type": "integer", "minimum": 1 }
            },
            "required": ["path", "line", "character"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let path = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("lsp_hover requires path"))?;
        let line = arguments
            .get("line")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow::anyhow!("lsp_hover requires line"))? as u32;
        let col = arguments
            .get("character")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow::anyhow!("lsp_hover requires character"))?
            as u32;
        let text = self.manager.hover(path, line, col).await?;
        if text.is_empty() {
            Ok("No hover information available at this position.".into())
        } else {
            Ok(text)
        }
    }
}

pub struct LspDiagnosticsTool {
    manager: Arc<LspManager>,
}

impl LspDiagnosticsTool {
    pub fn new(manager: Arc<LspManager>) -> Self {
        Self { manager }
    }
}

#[async_trait]
impl Tool for LspDiagnosticsTool {
    fn name(&self) -> &str {
        "lsp_diagnostics"
    }

    fn description(&self) -> &str {
        "Retrieve compiler/type diagnostics published by the language server for a file or all currently tracked files."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Optional file path to open and inspect" }
            }
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let path = arguments.get("path").and_then(Value::as_str);
        let diags = self.manager.diagnostics(path).await?;
        if diags.is_empty() {
            return Ok("No LSP diagnostics reported.".into());
        }
        Ok(diags
            .into_iter()
            .map(|d| {
                format!(
                    "[{}] {}:{}:{}: {}",
                    d.severity, d.file, d.line, d.col, d.message
                )
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

pub struct LspRenameTool {
    manager: Arc<LspManager>,
}

impl LspRenameTool {
    pub fn new(manager: Arc<LspManager>) -> Self {
        Self { manager }
    }
}

#[async_trait]
impl Tool for LspRenameTool {
    fn name(&self) -> &str {
        "lsp_rename"
    }

    fn description(&self) -> &str {
        "Perform a semantic cross-file symbol rename via LSP textDocument/rename."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "line": { "type": "integer", "minimum": 1 },
                "character": { "type": "integer", "minimum": 1 },
                "new_name": { "type": "string" },
                "apply": { "type": "boolean", "description": "Apply edits directly to workspace files (default true)" }
            },
            "required": ["path", "line", "character", "new_name"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let path = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("lsp_rename requires path"))?;
        let line = arguments
            .get("line")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow::anyhow!("lsp_rename requires line"))? as u32;
        let col = arguments
            .get("character")
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow::anyhow!("lsp_rename requires character"))?
            as u32;
        let new_name = arguments
            .get("new_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("lsp_rename requires non-empty new_name"))?;
        if new_name.chars().any(char::is_whitespace) {
            bail!("lsp_rename new_name must not contain whitespace");
        }
        let apply = arguments
            .get("apply")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let res = self
            .manager
            .rename(path, line, col, new_name, apply)
            .await?;
        Ok(serde_json::to_string_pretty(&res)?)
    }
}
