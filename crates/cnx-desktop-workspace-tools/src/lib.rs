//! Pure-GPUI desktop workspace tools crate:
//! - Pure-leaf `cdp_canvas` live CDP browser canvas controller (Zero WebView)
//! - `DOMAIN_REVIEW` state slots: `FileDevToolsState`, `OpenFileTab`, `WorkspaceOpsState`,
//!   `DevPreviewInputs`, and `DevPreviewState`
//! - `WorkspaceToolsHost`-decoupled action dispatchers

pub mod cdp_canvas;
pub mod state;

pub use cdp_canvas::{
    cdp_runtime_activation_messages, parse_cdp_event_frame,
    resolve_dom_element_to_workspace_source, BrowserCanvasEvent, PureGpuiBrowserController,
};
pub use state::{
    dispatch_attach_dom_source, dispatch_close_file_tab, dispatch_open_or_focus_file_tab,
    dispatch_record_preview_pin_location, DevPreviewInputs, DevPreviewState, FileDevToolsState,
    OpenFileTab, WorkspaceOpsState,
};
