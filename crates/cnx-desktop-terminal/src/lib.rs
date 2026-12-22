//! Pure-GPUI terminal domain sub-crate: PTY session manager & incremental ANSI parser,
//! recursive binary pane split tree, `TerminalUiState` typed state slot, `TerminalHost`-decoupled
//! triage/navigation dispatchers, and epoch-gated `TerminalDrawerView` sub-view.

#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod drawer_view;
pub mod log_mode;
pub mod pty_terminal;
pub mod state;
pub mod terminal_split;

pub use drawer_view::{TerminalDrawerHost, TerminalDrawerView};
pub use log_mode::{push_log_mode_entry, run_log_mode_command, LogModeEntry};
pub use pty_terminal::{CachedPtyLine, PtyManager, PtyTab};
pub use state::{
    dispatch_compiler_file_jump, dispatch_nonzero_exit_triage, dispatch_terminal_fix_request,
    TerminalUiState,
};
pub use terminal_split::{
    compute_pty_grid_dims, detect_shell_short_name, effective_terminal_drawer_height, SplitAxis,
    TerminalPaneRuntime, TerminalSplitNode, TerminalWorkspaceTab, DEFAULT_TERMINAL_HEIGHT_PX,
    MAX_PERSISTED_SPLIT_DEPTH, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO,
};
