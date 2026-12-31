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
pub mod kb;
pub mod lsp;
pub mod memory_tool;
#[cfg(feature = "nsh-ui")]
pub mod nsh_ui;
pub mod ocr;
pub mod office;
pub mod schedule_followup;
pub mod search;
pub mod semantic_search;
pub mod skill_read;
pub mod todo;
pub mod web;
mod workspace_path;

pub use cnx_protocol::tool::{Tool, ToolExecutionOutput, ToolRegistry};
use std::sync::Arc;

pub use workspace_path::WorkspacePath;

pub fn standard_tools(workspace_dir: impl Into<std::path::PathBuf>) -> ToolRegistry {
    standard_tools_with_process_manager(
        workspace_dir,
        Arc::new(cnx_sandbox::process_manager::ProcessManager::new()),
    )
}

pub fn standard_tools_with_process_manager(
    workspace_dir: impl Into<std::path::PathBuf>,
    process_manager: Arc<cnx_sandbox::process_manager::ProcessManager>,
) -> ToolRegistry {
    let ws = workspace_dir.into();
    let mut registry = ToolRegistry::new();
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
    let read_tracker = Arc::new(file_guard::FileReadTracker::for_workspace(&ws));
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
    registry.register(Arc::new(semantic_search::SemanticSearchTool::new(
        ws.clone(),
    )));
    registry.register(Arc::new(kb::tools::KbListSourcesTool::new(ws.clone())));
    registry.register(Arc::new(kb::tools::KbSearchTool::new(ws.clone())));
    registry.register(Arc::new(kb::tools::KbReadSectionTool::new(ws.clone())));
    registry.register(Arc::new(kb::inspect::DocInspectPagesTool::new(ws.clone())));
    registry.register(Arc::new(kb::flywheel::KbFlywheelTool::new(ws.clone())));
    registry.register(Arc::new(calc::CalcTool::new()));
    registry.register(Arc::new(office::OfficeTool::new(ws.clone())));
    registry.register(Arc::new(todo::TodoTool::new()));
    registry.register(Arc::new(memory_tool::MemoryTool::new(ws.clone())));
    registry.register(Arc::new(schedule_followup::ScheduleFollowupTool::new()));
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
