#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod agent_config;
#[cfg(feature = "codex-harness")]
pub mod bundled_harness;
pub mod cli_handoff;
pub mod codex_automations;
#[cfg(feature = "codex-harness")]
pub mod codex_engine;
pub mod codex_import;
pub mod codex_plugins;
pub mod cross_import;
pub mod custom_prompts;
pub mod dev_server;
pub mod doc_cache;
pub mod doctor;
pub mod gist_sync;
pub mod git_hooks;
pub mod github_actions;
pub mod ide_context;
pub mod keep_awake;
pub mod local_memory;
pub mod marketplace;
pub mod multi_root;
pub mod project_tasks;
pub mod remote_control;
pub mod rewind;
pub mod skill_eval;
pub mod team_config;
pub mod transcript_search;
pub mod updater;
pub mod voice_models;
pub mod worktree;
