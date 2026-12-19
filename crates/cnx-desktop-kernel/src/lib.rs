//! Pure-GPUI desktop kernel layer: typed state slots, domain render epochs,
//! narrow host capability traits, buffered cross-domain effects, and zero-SCC leaf UI models.

#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod effects;
pub mod epochs;
pub mod extension_slots;
pub mod frame_telemetry;
pub mod inline_annotations;
pub mod mermaid;
pub mod slots;
pub mod syntax;
pub mod theme;
pub mod toast_stack;
pub mod trajectory_model;
pub mod transcript_scroll;
pub mod ui_action;
pub mod usage_stats_model;
pub mod widget_state_model;

pub use effects::{
    DesktopHost, HostEffectSink, KernelEffect, ReviewHost, SettingsHost, ShellKernel,
    ShellSnapshot, TerminalHost, WorkbenchHost, WorkflowsHost, WorkspaceToolsHost,
};
pub use epochs::{
    should_wake_sub_view, DomainRenderEpochs, DOMAIN_ALL, DOMAIN_COMPOSER, DOMAIN_OVERLAY,
    DOMAIN_REVIEW, DOMAIN_SETTINGS, DOMAIN_SIDEBAR, DOMAIN_TERMINAL, DOMAIN_TRANSCRIPT,
};
pub use slots::{ExtensionStateSlots, SlotKey, StateSlot};
