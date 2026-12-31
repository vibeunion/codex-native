#![recursion_limit = "1024"]
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

#[cfg(all(target_os = "linux", not(target_env = "musl")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use cnx_runtime::skills::{SkillCategory, SkillRegistry};
use cnx_runtime::{
    auth::CredentialStore, AgentEvent, AppIdentity, EngineKind, Message, ModelConfig, PiAgent,
    PolicyProfile, Session,
};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::select::SelectEvent;
use gpui_kit::component::*;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
mod agentconfig_sync;
mod app_state;
mod automation_ui;
mod bootstrap;
pub(crate) mod brand_icons;
mod command_palette;
mod diagnostics;
mod execution;
mod file_summary;
mod floating_hud;
mod generative_ui;
mod headless_platform;
mod installer;
mod interactions;
mod kernel_host;
#[cfg(target_os = "linux")]
mod linux_tray;
mod native_tray;
mod notifications;
#[cfg(feature = "nsh-ui")]
mod nsh_runtime;
mod open_external;
mod panels;
mod popout_window;
mod projects;
mod provider_actions;
mod save_actions;
mod screenshot_capture;
mod settings;
mod single_instance;
mod skill_capture;
mod skill_i18n;
mod sub_views;
mod ui_primitives;
mod ui_state;
mod ui_test_driver;
mod voice_input;
mod window_geometry;
mod windows_tray;
mod workbench;
mod workflow_pane;
mod workflow_timeline;
mod workflow_view;
pub(crate) use cnx_app::{
    agentconfig_links, agentconfig_sources, codex_import, desktop_state, file_browser, fts_index,
    github, i18n, review, session_store, task_state, workspace_trust, workspace_watch,
};
pub(crate) use cnx_desktop_kernel::{
    extension_slots, frame_telemetry, inline_annotations, mermaid, syntax, theme, toast_stack,
    trajectory_model, transcript_scroll, ui_action, usage_stats_model, widget_state_model,
};
pub(crate) use cnx_desktop_terminal::{pty_terminal, terminal_split};
pub(crate) use cnx_desktop_workspace_tools::cdp_canvas;
use i18n::{I18nText, Language};
use theme::{ThemeColors, ThemePreference};
pub(crate) use ui_state::{
    CachedDiskSkills, CachedGeneralContext, CachedSubagentProfiles, CachedWorkspaceHooks,
    CachedWorkspaceTrust,
};

const MODELS: &[(&str, &str)] = cnx_app::DEFAULT_MODELS;
#[derive(Clone)]
pub struct ConversationItem {
    pub id: String,
    pub title: String,
    pub is_active: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageFeedback {
    Like,
    Dislike,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArtifactPaneState {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ArtifactViewMode {
    #[default]
    Preview,
    Code,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RightPanelTab {
    Summary,
    #[default]
    Diff,
    Files,
    Search,
    Preview,
    GitHub,
    Worktrees,
    Checkpoints,
    Problems,
    Logs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PreviewInteractionMode {
    #[default]
    Annotate,
    Interact,
}

pub struct PendingMcpElicitation {
    pub server_id: String,
    pub message: String,
    pub schema_preview: String,
    pub responder: Option<tokio::sync::oneshot::Sender<cnx_runtime::McpElicitationResponse>>,
}

pub struct PendingMcpSampling {
    pub server_id: String,
    pub prompt_preview: String,
    pub system_prompt: Option<String>,
    pub max_tokens: Option<u32>,
    pub messages: Vec<cnx_runtime::McpSamplingMessage>,
    pub responder: Option<tokio::sync::oneshot::Sender<cnx_runtime::McpSamplingResponse>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum SidebarStatusFilter {
    #[default]
    All,
    Running,
    NeedsApproval,
    Pending,
    Unread,
    Pinned,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThreadViewFilter {
    #[default]
    All,
    PinnedOnly,
    CodeOnly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastedSnippetChip {
    pub id: String,
    pub title: String,
    pub line_count: usize,
    pub byte_len: usize,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityEventKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct ActivityEvent {
    pub id: u64,
    pub timestamp_ms: i64,
    pub kind: ActivityEventKind,
    pub title: String,
    pub detail: String,
    pub session_id: Option<String>,
}

pub(crate) fn shared_desktop_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| tokio::runtime::Runtime::new().expect("desktop runtime"))
}

struct PiDesktopApp {
    pub identity: AppIdentity,
    pub artifact_pane: Option<ArtifactPaneState>,
    pub artifact_visible: bool,
    pub artifact_view_mode: ArtifactViewMode,
    workspace_dir: PathBuf,
    project_nav: ui_state::ProjectNavState,
    session: Session,
    session_history: HashMap<String, Session>,
    session_summaries: HashMap<String, desktop_state::SessionSummary>,
    session_lru: std::collections::VecDeque<String>,
    task_states: HashMap<String, task_state::TaskState>,
    review: review::ReviewState,
    workflow_pane: Option<workflow_pane::WorkflowPane>,
    conversations: Vec<ConversationItem>,
    draft_state: ui_state::DraftState,
    plan_mode_sessions: HashSet<String>,
    pty_manager: pty_terminal::PtyManager,
    project_overrides: desktop_state::ProjectOverrides,
    #[allow(dead_code)]
    skill_i18n_cache: skill_i18n::SkillTranslationCache,
    follow_up_queues: HashMap<String, Vec<desktop_state::QueuedPromptItem>>,
    activity: ui_state::ActivityState,
    agent: Arc<PiAgent>,
    workflow_controls: cnx_runtime::workflow_control::WorkflowControls,
    input_state: Entity<TextareaState>,
    settings_ui: ui_state::SettingsUiState,
    sidebar: ui_state::SidebarState,
    language: Language,
    theme_preference: ThemePreference,
    preferences: desktop_state::Preferences,
    api_base: String,
    api_key: String,
    legacy_fallback: Option<cnx_runtime::auth::StoredApiKey>,
    model_identifier: String,
    provider_ui: ui_state::ProviderUiState,
    status_message: String,
    tokens_used: usize,
    is_executing: bool,
    run_error: Option<String>,
    run_stopped: bool,
    run_generation: u64,
    active_runs: HashMap<String, execution::ActiveRun>,
    unread_completed_sessions: HashSet<String>,
    session_always_approved_tools: HashMap<String, HashSet<String>>,
    mcp_manager: Arc<cnx_runtime::mcp::McpManager>,
    runtime: &'static tokio::runtime::Runtime,
    skill_registry: SkillRegistry,
    skill_category: Option<SkillCategory>,
    caches: ui_state::RenderCaches,
    sub_views: ui_state::SubViews,
    scroll_ui: ui_state::ScrollUiState,
    overlay_ui: ui_state::OverlayUiState,
    transcript_ui: ui_state::TranscriptUiState,
    native_ui: ui_state::NativePlatformState,
    ws_index: ui_state::WorkspaceIndexState,
    persistence: ui_state::PersistenceState,
    _subscriptions: Vec<Subscription>,
    #[cfg(feature = "nsh-ui")]
    nsh_surfaces: std::cell::RefCell<nsh_runtime::NshSurfaceCache>,
    #[cfg(feature = "nsh-ui")]
    _nsh_submission_poll: Option<Task<()>>,
    gh: app_state::GitHubState,
    git_tools: app_state::GitToolsState,
    dev_tools: app_state::FileDevToolsState,
    agentconfig: app_state::AgentConfigState,
    codex_import: app_state::CodexImportState,
    sync_remote: app_state::SyncRemoteState,
    review_ui: app_state::ReviewUiState,
    terminal_ui: app_state::TerminalUiState,
    auto_state: app_state::AutomationState,
    mcp_ui: app_state::McpUiState,
    skill_prompt: app_state::SkillPromptState,
    policy_hooks: app_state::PolicyHooksState,
    ws_ops: app_state::WorkspaceOpsState,
    dev_preview: app_state::DevPreviewState,
    codex_eco: app_state::CodexEcosystemState,
    aux_ui: app_state::AuxUiState,
    kernel_bridge: kernel_host::KernelBridgeState,
}

#[allow(dead_code)]
fn mask_api_key(key: &str, language: Language) -> String {
    if key.trim().is_empty() {
        match language {
            Language::Chinese => "未配置",
            Language::English => "Not configured",
        }
        .into()
    } else {
        "••••••••".into()
    }
}
fn main() {
    if let Some(exit_code) = cnx_runtime::maybe_run_windows_sandbox_helper_from_args() {
        std::process::exit(exit_code);
    }
    if let Some(exit_code) = cnx_runtime::multicall::maybe_run_multicall_from_env() {
        std::process::exit(exit_code);
    }
    match installer::handle_cli_args() {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            eprintln!("Startup command failed: {error:#}");
            std::process::exit(1);
        }
    }
    installer::windows_tools::prepend_bundled_coreutils_to_process_path();
    diagnostics::init_logging();
    installer::spawn_background_windows_shortcut_hygiene();
    diagnostics::install_panic_hook();
    diagnostics::install_native_crash_handler();
    let cli_payload = single_instance::parse_cli_launch_args(std::env::args().skip(1));
    let ipc_sock = single_instance::default_ipc_socket_path();
    if single_instance::try_forward_to_running_instance(&ipc_sock, &cli_payload) {
        return;
    }
    let _ = diagnostics::init_process_crash_sentinel();
    diagnostics::apply_windows_compat_rendering_env();

    let identity = AppIdentity::from_environment();
    let (url_sender, mut url_receiver) = tokio::sync::mpsc::channel(16);
    let (cli_sender, mut cli_receiver) = tokio::sync::mpsc::channel(16);
    // AgentConfig URLs in the initial argv are delivered by the bounded URL queue
    // below, so keep them out of the local CLI payload to avoid handling them twice.
    let mut local_payload = cli_payload;
    local_payload.url = None;
    if !local_payload.is_empty() {
        let _ = cli_sender.try_send(local_payload);
    }
    single_instance::start_ipc_listener(ipc_sock, cli_sender.clone());
    for argument in std::env::args().skip(1) {
        agentconfig_links::enqueue_url(&url_sender, argument);
    }
    #[cfg(feature = "nsh-ui")]
    nsh_runtime::init_ui_sets();
    let headless_test = headless_platform::is_headless_requested();
    let application = if headless_test {
        headless_platform::headless_application()
    } else {
        gpui_kit::application()
    }
    .with_assets(gpui_kit::assets::AllAssets);
    let cli_sender_urls = cli_sender.clone();
    application.on_open_urls(move |urls| {
        for url in urls {
            if let Some(deep) = single_instance::parse_codex_deep_link(&url) {
                let _ = cli_sender_urls.try_send(deep);
            } else {
                agentconfig_links::enqueue_url(&url_sender, url);
            }
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        // Replace gpui-kit's built-in placeholder font family with the real platform
        // UI/mono fonts so production builds never try to load the debug
        // "gpui-kit-font-that-is-not-installed" family at startup.
        Theme::update(cx, |theme| {
            theme.font_family = crate::theme::UI_FONT_FAMILY.into();
            theme.mono_font_family = crate::theme::MONO_FONT_FAMILY.into();
        });
        interactions::bind_keys(cx);
        let visible_display_size = if headless_test {
            None
        } else {
            cx.primary_display().map(|d| d.visible_bounds().size)
        };
        let (initial_size, clamped_min_size) = window_geometry::clamp_initial_window_size(
            size(px(1200.), px(800.)),
            size(px(480.), px(520.)),
            visible_display_size,
        );
        let initial_bounds = if headless_test || visible_display_size.is_none() {
            Bounds::new(point(px(0.), px(0.)), initial_size)
        } else {
            Bounds::centered(None, initial_size, cx)
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(initial_bounds)),
            window_min_size: Some(clamped_min_size),
            focus: !headless_test,
            show: !headless_test,
            titlebar: Some(TitlebarOptions {
                title: Some(identity.brand_name.clone().into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(22.), px(23.))),
            }),
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        cx.spawn(async move |cx| {
            let (window_handle, view) = match cx
                .update(|cx| {
                    gpui_kit::open_window(options, cx, |window, cx| {
                        cx.new(|cx| projects::DesktopShell::new(window, cx))
                    })
                })
                .await
            {
                Ok(pair) => pair,
                Err(err) => {
                    diagnostics::persist_windows_disable_dcomp_flag();
                    diagnostics::record_startup_failure(
                        "open_workbench_window",
                        &format!("{err:#}"),
                    );
                    std::process::exit(1);
                }
            };
            diagnostics::mark_startup_window_opened();
            cx.update(|cx| ui_test_driver::maybe_start(window_handle, view.clone(), cx));
            let view_cli = view.clone();
            cx.spawn(async move |cx| {
                while let Some(url) = url_receiver.recv().await {
                    if cx
                        .update_window(window_handle, |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.receive_agentconfig_url(&url, window, cx);
                            });
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn(async move |cx| {
                while let Some(payload) = cli_receiver.recv().await {
                    if cx
                        .update_window(window_handle, |_, window, cx| {
                            view_cli.update(cx, |this, cx| {
                                this.handle_cli_launch(payload, window, cx);
                            });
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        })
        .detach();
    });
    diagnostics::finalize_process_clean_shutdown();
}
