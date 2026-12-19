#![recursion_limit = "256"]
#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod codebase_index;
pub mod codex_memories;
pub mod lsp;
pub mod multicall;
pub mod office_region;
pub mod skill_recorder;
pub mod skills;
pub mod tools;
pub mod visual_verify;
pub mod workspace_context;
pub mod workspace_search;

pub use codebase_index::{CodeSearchHit, CodebaseIndex, EmbeddingConfig, IndexSyncStats};
pub use lsp::LspManager;
pub use office_region::{
    build_pdf_attachment_index, markdown_table_to_csv, OfficeRegionRef, PagedPdfOutline,
    PAGED_PDF_THRESHOLD_PAGES,
};
pub use skill_recorder::{
    extract_steps_from_session, render_skill_markdown, sanitize_skill_slug, save_recorded_skill,
    RecordedStep, SkillRecording,
};
pub use skills::{
    discover_github_repo_skills, import_skills_from_local_dir, install_github_skill, CliExample,
    GitHubSkillEntry, Skill, SkillCategory, SkillRegistry,
};
pub use tools::kb::{
    default_docs_cache_dir, default_knowledge_db_path, format_knowledge_catalog_appendix,
    ingest::{
        generate_workspace_wiki_baseline_sync, ingest_local_paths_to_kb_sync, ingest_url_to_kb,
        save_artifact_to_kb_sync, sync_workspace_wiki_and_docs_manifest,
    },
    sanitize_doc_slug, workspace_scope_key, CachedDocEntry, KnowledgeChunkHit,
    KnowledgeDocumentInput, KnowledgeIndex, KnowledgeSectionView,
};
pub use tools::{Tool, ToolExecutionOutput, ToolRegistry, WorkspacePath};
pub use visual_verify::{
    compute_before_after_visual_diff, evaluate_responsive_viewport, render_annotated_image_bytes,
    AnnotationShapeKind, ImageVectorAnnotation, ResponsiveViewportAudit, ViewportPreset,
    VisualDiffReport,
};
pub use workspace_context::{
    build_prompt_context_breakdown, build_prompt_context_breakdown_full,
    discover_instructions_for_paths, estimate_tokens, PromptContextBreakdown, PromptContextItem,
    WorkspaceInstruction,
};
pub use workspace_search::{
    analyze_workspace_stats, apply_workspace_replace, preview_workspace_replace,
    scan_workspace_todos, LanguageStat, LargeFileStat, ReplaceFilePreview, ReplaceReport,
    SearchMatch, WorkspaceCodeStats, WorkspaceTodoItem, WorkspaceTodoReport,
};
