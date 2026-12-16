#![recursion_limit = "256"]
#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod codebase_index;
pub mod codex_memories;
pub mod lsp;
pub mod skill_recorder;
pub mod skills;
pub mod tools;
pub mod workspace_context;
pub mod workspace_search;

pub use codebase_index::{CodeSearchHit, CodebaseIndex, EmbeddingConfig, IndexSyncStats};
pub use lsp::LspManager;
pub use skill_recorder::{
    extract_steps_from_session, render_skill_markdown, sanitize_skill_slug, save_recorded_skill,
    RecordedStep, SkillRecording,
};
pub use skills::{
    discover_github_repo_skills, import_skills_from_local_dir, install_github_skill, CliExample,
    GitHubSkillEntry, Skill, SkillCategory, SkillRegistry,
};
pub use tools::{Tool, ToolExecutionOutput, ToolRegistry, WorkspacePath};
pub use workspace_context::{
    build_prompt_context_breakdown, discover_instructions_for_paths, estimate_tokens,
    PromptContextBreakdown, PromptContextItem, WorkspaceInstruction,
};
pub use workspace_search::{
    analyze_workspace_stats, apply_workspace_replace, preview_workspace_replace,
    scan_workspace_todos, LanguageStat, LargeFileStat, ReplaceFilePreview, ReplaceReport,
    SearchMatch, WorkspaceCodeStats, WorkspaceTodoItem, WorkspaceTodoReport,
};
