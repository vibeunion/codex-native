pub mod apply_patch;
pub mod ask_user;
pub mod bash;
pub mod browser;
pub mod calc;
pub mod codex_memory;
pub mod desktop;
pub mod exec_session;
pub mod file_guard;
pub mod fs;
pub mod image_gen;
pub mod image_utils;
pub mod lsp;
#[cfg(feature = "nsh-ui")]
pub mod nsh_ui;
pub mod office;
pub mod search;
pub mod semantic_search;
pub mod skill_read;
pub mod todo;
pub mod web;
mod workspace_path;

use crate::types::ImageAttachment;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;

pub(crate) use workspace_path::WorkspacePath;

#[derive(Debug, Clone, Default)]
pub struct ToolExecutionOutput {
    pub text: String,
    pub images: Vec<ImageAttachment>,
}

impl ToolExecutionOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
        }
    }

    pub fn with_images(text: impl Into<String>, images: Vec<ImageAttachment>) -> Self {
        Self {
            text: text.into(),
            images,
        }
    }
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters_schema(&self) -> Value;
    async fn execute(&self, arguments: Value) -> Result<String>;
    async fn execute_rich(&self, arguments: Value) -> Result<ToolExecutionOutput> {
        Ok(ToolExecutionOutput::text(self.execute(arguments).await?))
    }
}

#[derive(Default, Clone)]
pub struct ToolRegistry {
    tools: Vec<Arc<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self { tools: Vec::new() }
    }

    pub fn with_standard_tools(workspace_dir: impl Into<std::path::PathBuf>) -> Self {
        Self::with_standard_tools_with_process_manager(
            workspace_dir,
            Arc::new(crate::process_manager::ProcessManager::new()),
        )
    }

    pub fn with_standard_tools_with_process_manager(
        workspace_dir: impl Into<std::path::PathBuf>,
        process_manager: Arc<crate::process_manager::ProcessManager>,
    ) -> Self {
        let ws = workspace_dir.into();
        let mut registry = Self::new();
        registry.register(Arc::new(bash::BashTool::new(ws.clone())));
        registry.register(Arc::new(exec_session::ExecCommandTool::new(
            ws.clone(),
            Arc::clone(&process_manager),
        )));
        registry.register(Arc::new(exec_session::WriteStdinTool::new(Arc::clone(
            &process_manager,
        ))));
        registry.register(Arc::new(exec_session::StopProcessTool::new(
            process_manager,
        )));
        let lsp_mgr = Arc::new(crate::lsp::LspManager::new(ws.clone()));
        let read_tracker = Arc::new(file_guard::FileReadTracker::new());
        registry.register(Arc::new(
            fs::ReadFileTool::new(ws.clone()).with_read_tracker(Arc::clone(&read_tracker)),
        ));
        registry.register(Arc::new(
            fs::WriteFileTool::new(ws.clone())
                .with_read_tracker(Arc::clone(&read_tracker))
                .with_lsp(Arc::clone(&lsp_mgr)),
        ));
        registry.register(Arc::new(
            fs::EditFileTool::new(ws.clone())
                .with_read_tracker(Arc::clone(&read_tracker))
                .with_lsp(Arc::clone(&lsp_mgr)),
        ));
        registry.register(Arc::new(
            apply_patch::ApplyPatchTool::new(ws.clone())
                .with_read_tracker(read_tracker)
                .with_lsp(Arc::clone(&lsp_mgr)),
        ));
        registry.register(Arc::new(search::GrepTool::new(ws.clone())));
        registry.register(Arc::new(search::FindTool::new(ws.clone())));
        registry.register(Arc::new(semantic_search::SemanticSearchTool::new(ws.clone())));
        registry.register(Arc::new(calc::CalcTool::new()));
        registry.register(Arc::new(office::OfficeTool::new(ws.clone())));
        registry.register(Arc::new(todo::TodoTool::new()));
        registry.register(Arc::new(browser::BrowserTool::new(ws.clone())));
        registry.register(Arc::new(desktop::DesktopTool::new(ws)));
        registry.register(Arc::new(lsp::LspDefinitionTool::new(Arc::clone(&lsp_mgr))));
        registry.register(Arc::new(lsp::LspReferencesTool::new(Arc::clone(&lsp_mgr))));
        registry.register(Arc::new(lsp::LspHoverTool::new(Arc::clone(&lsp_mgr))));
        registry.register(Arc::new(lsp::LspDiagnosticsTool::new(Arc::clone(&lsp_mgr))));
        registry.register(Arc::new(lsp::LspRenameTool::new(lsp_mgr)));
        registry.register(Arc::new(web::WebSearchTool::new()));
        registry.register(Arc::new(web::FetchUrlTool));
        registry.register(Arc::new(ask_user::AskUserQuestionTool::new()));
        #[cfg(feature = "nsh-ui")]
        registry.register(Arc::new(nsh_ui::RenderNshUiTool::new()));
        registry
    }

    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        self.tools.retain(|existing| existing.name() != tool.name());
        self.tools.push(tool);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.iter().find(|t| t.name() == name).cloned()
    }

    pub fn iter_tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    pub fn to_schema_json(&self) -> Value {
        let tools: Vec<Value> = self
            .tools
            .iter()
            .map(|t| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": t.name(),
                        "description": t.description(),
                        "parameters": t.parameters_schema(),
                    }
                })
            })
            .collect();
        Value::Array(tools)
    }
}
