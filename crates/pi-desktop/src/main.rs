#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::*;
use gpui_kit::*;
use pi_agent_core::skills::{SkillCategory, SkillRegistry};
use pi_agent_core::{
    auth::CredentialStore, AgentEvent, AppIdentity, EngineKind, Message, ModelConfig, PiAgent,
    PolicyProfile, Session,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
mod agentconfig_links;
mod agentconfig_sources;
mod agentconfig_sync;
mod automation_ui;
mod codex_import;
mod desktop_state;
mod execution;
mod file_summary;
mod floating_hud;
mod generative_ui;
mod i18n;
mod installer;
mod interactions;
mod panels;
mod projects;
mod review;
mod settings;
mod task_state;
mod theme;
mod transcript_scroll;
mod voice_input;
mod workbench;
mod workflow_pane;
mod workflow_timeline;
mod workflow_view;
use i18n::{I18nText, Language};
use theme::{ThemeColors, ThemePreference};

const MODELS: &[(&str, &str)] = &[
    ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
    ("GLM 5.2", "glm-5.2"),
    ("Kimi K3", "kimi-k3"),
    ("DeepSeek V4 Flash", "deepseek-v4-flash"),
    ("DeepSeek V4.1 Flash", "deepseek-v4.1-flash"),
    ("Claude 3.7 Sonnet", "claude-3-7-sonnet-20250219"),
    ("GPT-4o", "gpt-4o"),
];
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

pub struct PiDesktopApp {
    pub identity: AppIdentity,
    pub artifact_pane: Option<ArtifactPaneState>,
    pub artifact_visible: bool,
    pub artifact_view_mode: ArtifactViewMode,
    workspace_dir: PathBuf,
    project_menu: Entity<gpui_kit::component::list::ListState<projects::ProjectList>>,
    project_menu_open: bool,
    project_selecting: bool,
    project_navigation_generation: u64,
    project_error: String,
    project_trigger_focus: FocusHandle,
    project_selection: Option<Task<()>>,
    session: Session,
    session_history: HashMap<String, Session>,
    task_states: HashMap<String, task_state::TaskState>,
    review: review::ReviewState,
    review_visible: bool,
    workflow_pane: Option<workflow_pane::WorkflowPane>,
    terminal_visible: bool,
    terminal_input: Entity<InputState>,
    review_search: Entity<InputState>,
    review_files_scroll: ScrollHandle,
    review_diff_scroll: ScrollHandle,
    terminal_output_scroll: ScrollHandle,
    conversations: Vec<ConversationItem>,
    drafts: HashMap<String, String>,
    draft_skills: HashMap<String, Vec<String>>,
    draft_files: HashMap<String, Vec<String>>,
    expanded_tools: HashSet<String>,
    hovered_message: Option<String>,
    hovered_reasoning: Option<String>,
    hovered_tool: Option<String>,
    copied_message: Option<String>,
    message_feedback: HashMap<String, MessageFeedback>,
    agent: Arc<PiAgent>,
    workflow_controls: pi_agent_core::workflow_control::WorkflowControls,
    input_state: Entity<TextareaState>,
    voice_input: Arc<voice_input::VoiceInputController>,
    voice_status: voice_input::VoiceStatus,
    voice_prefix: Option<String>,
    settings_general_language: Entity<SelectState<settings::SettingsChoices>>,
    settings_engine: Entity<SelectState<settings::SettingsChoices>>,
    settings_auth_provider: Entity<SelectState<settings::SettingsChoices>>,
    settings_appearance_theme: Entity<SelectState<settings::SettingsChoices>>,
    settings_footer_language: Entity<SelectState<settings::SettingsChoices>>,
    settings_footer_theme: Entity<SelectState<settings::SettingsChoices>>,
    settings_base_input: Entity<InputState>,
    settings_key_input: Entity<InputState>,
    settings_model_input: Entity<InputState>,
    settings_font_input: Entity<InputState>,
    agentconfig_password_input: Entity<InputState>,
    agentconfig_backup_password_input: Entity<InputState>,
    agentconfig_url_input: Entity<InputState>,
    agentconfig_model_select: Entity<SelectState<Vec<SharedString>>>,
    search_input: Entity<InputState>,
    skill_search_input: Entity<InputState>,
    shortcut_search_input: Entity<InputState>,
    selected_nav: &'static str,
    show_settings: bool,
    settings_section: settings::Section,
    sidebar_visible: bool,
    search_open: bool,
    task_filter: workbench::TaskFilter,
    nav_back_stack: Vec<String>,
    nav_forward_stack: Vec<String>,
    show_onboard_banner: bool,
    show_powershell_upgrade_banner: bool,
    show_quick_actions: bool,
    powershell_info: installer::windows_tools::PowerShellInfo,
    coreutils_status: installer::windows_tools::CoreutilsStatus,
    language: Language,
    theme_preference: ThemePreference,
    preferences: desktop_state::Preferences,
    api_base: String,
    api_key: String,
    model_identifier: String,
    settings_saved: bool,
    settings_error: String,
    agentconfig_pending_raw: Option<String>,
    agentconfig_pending_preview: Option<pi_agent_core::agent_config::AgentConfigPreview>,
    agentconfig_resolved_import: Option<pi_agent_core::agent_config::ImportedConfig>,
    agentconfig_status: String,
    agentconfig_utility_status: String,
    agentconfig_backup_expanded: bool,
    agentconfig_configurations: Vec<agentconfig_sources::Configuration>,
    agentconfig_pending_source: Option<String>,
    agentconfig_source_checked_at: Option<u64>,
    agentconfig_pending_target: Option<String>,
    agentconfig_pending_original: Option<String>,
    agentconfig_fetch_generation: u64,
    agentconfig_fetching: bool,
    agentconfig_fetch_abort: Option<tokio::task::AbortHandle>,
    agentconfig_remove_target: Option<String>,
    codex_import_discovery: Option<pi_agent_core::codex_import::CodexDiscovery>,
    codex_import_selected_projects: HashSet<PathBuf>,
    codex_import_include_archived: bool,
    codex_import_update_existing: bool,
    codex_import_scanning: bool,
    codex_import_running: bool,
    codex_import_status: String,
    codex_import_error: String,
    codex_import_candidate: Option<pi_agent_core::codex_config::CodexImportedConfig>,
    status_message: String,
    tokens_used: usize,
    is_executing: bool,
    run_error: Option<String>,
    run_stopped: bool,
    run_generation: u64,
    active_runs: HashMap<String, execution::ActiveRun>,
    unread_completed_sessions: HashSet<String>,
    session_always_approved_tools: HashMap<String, HashSet<String>>,
    active_automation_tool: Option<automation_ui::ActiveAutomationTool>,
    floating_hud_window: Option<WindowHandle<floating_hud::FloatingHudView>>,
    floating_hud_state: Option<Arc<std::sync::Mutex<floating_hud::HudSnapshot>>>,
    floating_hud_stop_tx: tokio::sync::mpsc::UnboundedSender<()>,
    permissions_report: pi_agent_core::tools::desktop::DesktopPermissionsReport,
    permissions_notice: String,
    permissions_poll_task: Option<Task<()>>,
    _global_abort_hotkey: automation_ui::GlobalAbortHotkey,
    mcp_manager: Arc<pi_agent_core::mcp::McpManager>,
    tool_image_cache: std::cell::RefCell<HashMap<String, Arc<gpui_kit::Image>>>,
    runtime: tokio::runtime::Runtime,
    skill_registry: SkillRegistry,
    skill_category: Option<SkillCategory>,
    workspace_files: Vec<String>,
    workspace_files_loaded: bool,
    store: desktop_state::Store,
    storage_error: String,
    storage_read_failed: bool,
    save_task: Option<Task<()>>,
    root_focus: FocusHandle,
    transcript_focus: FocusHandle,
    scroll: ScrollHandle,
    scroll_pinned: bool,
    scroll_memory: HashMap<String, (ScrollHandle, bool)>,
    tool_output_scroll: std::cell::RefCell<HashMap<String, ScrollHandle>>,
    reasoning_scroll_follow:
        std::cell::RefCell<HashMap<String, std::rc::Rc<std::cell::Cell<bool>>>>,
    workflow_scroll: std::cell::RefCell<HashMap<String, workflow_timeline::Viewport>>,
    workflow_card_focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    message_action_focus: std::cell::RefCell<HashMap<String, FocusHandle>>,
    reasoning_summary_rolls: std::cell::RefCell<HashMap<String, workbench::ReasoningSummaryRoll>>,
    /// Deadline of the detached hold timer. A later render must not schedule a second wake for the same slot.
    reasoning_roll_wake: std::cell::RefCell<Option<std::time::Instant>>,
    _subscriptions: Vec<Subscription>,
    automations: Vec<desktop_state::Automation>,
    automation_name: Entity<InputState>,
    automation_prompt: Entity<TextareaState>,
    automation_minutes: Entity<InputState>,
    automation_form: bool,
    automation_editing: Option<String>,
    automation_error: String,
    timer: Option<Task<()>>,
    /// Wakes the empty draft when the local greeting hour changes.
    greeting_refresh: std::cell::RefCell<Option<Task<()>>>,
    copy_reset: std::cell::RefCell<Option<Task<()>>>,
}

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
impl PiDesktopApp {
    pub(crate) fn cached_tool_image(
        &self,
        key: &str,
        attachment: &pi_agent_core::ImageAttachment,
    ) -> Option<Arc<gpui_kit::Image>> {
        if let Some(existing) = self.tool_image_cache.borrow().get(key).cloned() {
            return Some(existing);
        }
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&attachment.data_base64)
            .ok()?;
        if bytes.is_empty() {
            return None;
        }
        let fmt = if attachment.mime_type.eq_ignore_ascii_case("image/jpeg")
            || attachment.mime_type.eq_ignore_ascii_case("image/jpg")
        {
            gpui_kit::ImageFormat::Jpeg
        } else {
            gpui_kit::ImageFormat::Png
        };
        let image = Arc::new(gpui_kit::Image::from_bytes(fmt, bytes));
        let mut cache = self.tool_image_cache.borrow_mut();
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(key.to_string(), image.clone());
        Some(image)
    }

    fn ui_text(&self, base: f32) -> Pixels {
        px(desktop_state::ui_text_px(
            base,
            self.preferences.ui_font_size_px,
        ))
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let workspace_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::for_workspace(workspace_dir, false, None, window, cx)
    }

    fn for_workspace(
        workspace_dir: PathBuf,
        start_task: bool,
        runtime_key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let identity = AppIdentity::from_environment();
        let store = desktop_state::Store::for_workspace(&workspace_dir);
        let (saved, storage_error) = match store.load() {
            Ok(saved) => (saved, String::new()),
            Err(error) => (
                desktop_state::SavedDesktop::default(),
                format!("History could not be read: {error}"),
            ),
        };
        let mut saved = saved;
        workflow_view::migrate_disclosures(&mut saved);
        saved.skip_missed_automations(desktop_state::now());
        for state in saved.task_states.values_mut() {
            state.queue_paused = true;
            for workflow in &mut state.workflows {
                workflow.interrupt();
            }
        }
        for session in saved.sessions.values_mut() {
            if !session.engine.is_compiled() {
                session.set_engine(EngineKind::default());
            }
            execution::reconcile_interrupted_tools(&mut session.messages);
        }
        let mut preferences = saved.preferences.clone();
        if !preferences.engine.is_compiled() {
            preferences.engine = EngineKind::default();
            preferences.policy_profile = PolicyProfile::default();
        }
        let language = preferences.language;
        let api_base = std::env::var("OPENAI_BASE_URL")
            .ok()
            .or(preferences.api_base.clone())
            .unwrap_or_else(|| "https://token.sensenova.cn/v1".into());
        let credential_store = CredentialStore::new(CredentialStore::default_path());
        let oauth_token = preferences
            .auth_provider
            .filter(|provider| provider.supplies_model_credential())
            .and_then(|provider| {
                credential_store
                    .load()
                    .ok()
                    .and_then(|records| records.get(&provider).cloned())
                    .map(|record| record.access_token)
            });
        let stored_api_key = if preferences.auth_provider.is_none() {
            credential_store
                .load_api_key()
                .ok()
                .flatten()
                .filter(|record| record.matches_api_base(&api_base))
                .map(|record| record.api_key)
        } else {
            None
        };
        let api_key = runtime_key.unwrap_or_else(|| {
            let configured = preferences.startup_api_key(
                std::env::var("SENSENOVA_API_KEY")
                    .or_else(|_| std::env::var("OPENAI_API_KEY"))
                    .ok(),
            );
            if !configured.trim().is_empty() {
                configured
            } else if let Some(stored) = stored_api_key.filter(|key| !key.trim().is_empty()) {
                stored
            } else {
                oauth_token.unwrap_or_default()
            }
        });
        let codex_import_candidate =
            if api_key.trim().is_empty() && !preferences.codex_import_prompt_dismissed {
                pi_agent_core::codex_config::discover_default()
                    .ok()
                    .flatten()
                    .filter(|config| config.has_importable_data())
            } else {
                None
            };
        let model_identifier = preferences.model.clone();
        let agent = Arc::new(PiAgent::new(workspace_dir.clone(), ModelConfig::default()));
        let input_state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .submit_on_enter(true)
                .placeholder(language.text().input_placeholder_for(&identity))
        });
        let voice_input = Arc::new(voice_input::VoiceInputController::new(
            voice_input::VoiceInputConfig::from_environment(),
        ));
        let terminal_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("输入命令 / Enter command"));
        let review_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索文件 / Search files"));
        let settings_general_language = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(vec!["中文".into(), "English".into()]),
                Some(IndexPath::new(if language == Language::Chinese {
                    0
                } else {
                    1
                })),
                window,
                cx,
            )
        });
        let settings_appearance_theme = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::theme_labels(language)),
                Some(IndexPath::new(settings::theme_index(preferences.theme))),
                window,
                cx,
            )
        });
        let settings_engine = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::engine_labels(language)),
                Some(IndexPath::new(settings::engine_index(preferences.engine))),
                window,
                cx,
            )
        });
        let settings_auth_provider = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::auth_provider_labels(language)),
                Some(IndexPath::new(settings::auth_provider_index(
                    preferences.auth_provider,
                ))),
                window,
                cx,
            )
        });
        let settings_footer_language = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(vec!["中文".into(), "English".into()]),
                Some(IndexPath::new(if language == Language::Chinese {
                    0
                } else {
                    1
                })),
                window,
                cx,
            )
        });
        let settings_footer_theme = cx.new(|cx| {
            SelectState::new(
                settings::settings_choices(settings::theme_labels(language)),
                Some(IndexPath::new(settings::theme_index(preferences.theme))),
                window,
                cx,
            )
        });
        let settings_base_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://api.example.com/v1"));
        let settings_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(language.text().api_key_placeholder)
        });
        let settings_model_input = cx.new(|cx| InputState::new(window, cx));
        let agentconfig_password_input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let agentconfig_backup_password_input =
            cx.new(|cx| InputState::new(window, cx).masked(true));
        let agentconfig_url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/team.acfg"));
        let agentconfig_model_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let settings_font_input = cx.new(|cx| InputState::new(window, cx));
        settings_font_input.update(cx, |input, cx| {
            input.set_value(
                desktop_state::commit_ui_font_size(&preferences.ui_font_size_px.to_string(), 14)
                    .to_string(),
                window,
                cx,
            )
        });
        settings_base_input.update(cx, |input, cx| {
            input.set_value(api_base.clone(), window, cx)
        });
        settings_model_input.update(cx, |input, cx| {
            input.set_value(model_identifier.clone(), window, cx)
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if language == Language::Chinese {
                "搜索任务..."
            } else {
                "Search tasks..."
            })
        });
        let skill_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索技能 / Search skills"));
        let shortcut_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if language == Language::Chinese {
                "搜索快捷键..."
            } else {
                "Search shortcuts..."
            })
        });
        let mut session_history = saved.sessions;
        let mut session = projects::project_session(
            &session_history,
            &saved.active_id,
            start_task,
            language.text().new_conversation,
        );
        if session.messages.is_empty() {
            session.set_engine(preferences.engine);
        }
        session_history.insert(session.id.clone(), session.clone());
        let mut restored: Vec<_> = session_history.values().cloned().collect();
        restored.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        let conversations = restored
            .into_iter()
            .map(|entry| ConversationItem {
                is_active: entry.id == session.id,
                id: entry.id,
                title: entry.title,
            })
            .collect();
        input_state.update(cx, |input, cx| {
            input.set_value(
                saved.drafts.get(&session.id).cloned().unwrap_or_default(),
                window,
                cx,
            );
            input.focus(window, cx);
        });
        let mut subscriptions =
            vec![
                cx.subscribe_in(&input_state, window, |this, _, event, window, cx| {
                    match event {
                        InputEvent::PressEnter { shift: false, .. } => {
                            this.trigger_send(window, cx)
                        }
                        InputEvent::Change => {
                            let value = this.input_state.read(cx).value().to_string();
                            if !this.workspace_files_loaded && value.contains('@') {
                                this.ensure_workspace_files_loaded();
                            }
                            this.drafts.insert(this.session.id.clone(), value);
                            this.schedule_save(cx);
                        }
                        _ => {}
                    }
                    cx.notify();
                }),
            ];
        let project_menu = cx.new(|cx| {
            gpui_kit::component::list::ListState::new(
                projects::ProjectList::new(vec![workspace_dir.clone()], workspace_dir.clone()),
                window,
                cx,
            )
            .searchable(true)
        });
        subscriptions.push(cx.subscribe_in(
            &project_menu,
            window,
            |this, list, event, window, cx| {
                use gpui_kit::component::list::ListEvent;
                match event {
                    ListEvent::Confirm(index) => {
                        let path = list.read(cx).delegate().path_at(*index).cloned();
                        if let Some(path) = path {
                            this.select_project(Some(path), window, cx);
                        }
                    }
                    ListEvent::Cancel => {
                        this.project_menu_open = false;
                        this.project_trigger_focus.focus(window, cx);
                        cx.notify();
                    }
                    _ => {}
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &agentconfig_url_input,
            window,
            |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.import_agentconfig_url(window, cx);
                } else if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &agentconfig_model_select,
            |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if matches!(event, SelectEvent::Confirm(_)) {
                    this.agentconfig_resolved_import = None;
                    this.agentconfig_status.clear();
                    if this
                        .agentconfig_pending_preview
                        .as_ref()
                        .is_some_and(|preview| !preview.requires_password)
                    {
                        this.preview_agentconfig(cx);
                    }
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &agentconfig_password_input,
            |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && this
                        .agentconfig_pending_preview
                        .as_ref()
                        .is_some_and(|preview| preview.requires_password)
                {
                    this.agentconfig_resolved_import = None;
                    this.agentconfig_status.clear();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &agentconfig_password_input,
            window,
            |this, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.preview_agentconfig(cx);
                }
            },
        ));
        subscriptions.push(
            cx.subscribe(&shortcut_search_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        subscriptions.push(cx.subscribe(
            &agentconfig_backup_password_input,
            |_, _, _: &InputEvent, cx| cx.notify(),
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_general_language,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_language(
                        if value.as_ref() == "中文" {
                            Language::Chinese
                        } else {
                            Language::English
                        },
                        window,
                        cx,
                    );
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_footer_language,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_language(
                        if value.as_ref() == "中文" {
                            Language::Chinese
                        } else {
                            Language::English
                        },
                        window,
                        cx,
                    );
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_engine,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, _, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_engine(value, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_auth_provider,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, _, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_auth_provider(value, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_appearance_theme,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_theme(value, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &settings_footer_theme,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_theme(value, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &search_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    if this.search_open {
                        let query = this.search_input.read(cx).value().trim().to_lowercase();
                        let target_id = this
                            .conversations
                            .iter()
                            .find(|entry| {
                                if query.is_empty() {
                                    true
                                } else {
                                    entry.title.to_lowercase().contains(&query)
                                }
                            })
                            .map(|entry| entry.id.clone());
                        if let Some(id) = target_id {
                            this.activate_conversation(&id, window, cx);
                            this.search_open = false;
                            this.focus_composer(window, cx);
                            cx.notify();
                        }
                    }
                } else {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(
            cx.subscribe(&skill_search_input, |_, _, _event: &InputEvent, cx| {
                cx.notify()
            }),
        );
        subscriptions.push(cx.subscribe_in(
            &settings_font_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let next = desktop_state::commit_ui_font_size(
                    &input.read(cx).value(),
                    this.preferences.ui_font_size_px,
                );
                this.preferences.ui_font_size_px = next;
                this.settings_saved = false;
                input.update(cx, |field, cx| {
                    field.set_value(next.to_string(), window, cx)
                });
                cx.notify();
            },
        ));
        for field in [
            &settings_base_input,
            &settings_key_input,
            &settings_model_input,
        ] {
            subscriptions.push(cx.subscribe(field, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.settings_saved = false;
                }
                cx.notify();
            }));
        }
        subscriptions.push(cx.on_app_quit(|this, cx| {
            this.drafts.insert(
                this.session.id.clone(),
                this.input_state.read(cx).value().to_string(),
            );
            this.persist_active_session();
            async {}
        }));
        subscriptions.push(cx.on_release(|this, cx| {
            this.drafts.insert(
                this.session.id.clone(),
                this.input_state.read(cx).value().to_string(),
            );
            this.persist_active_session();
        }));
        subscriptions.push(cx.on_focus_lost(window, |this, window, cx| {
            this.root_focus.focus(window, cx);
        }));
        subscriptions.push(cx.subscribe_in(
            &terminal_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.run_terminal(window, cx);
                }
            },
        ));
        subscriptions
            .push(cx.subscribe(&review_search, |_, _, _event: &InputEvent, cx| cx.notify()));
        let skill_registry = SkillRegistry::with_workspace_skills(&workspace_dir);
        let (global_abort_hotkey, mut abort_hotkey_rx) =
            automation_ui::GlobalAbortHotkey::register();
        let (hud_stop_tx, mut hud_stop_rx) = tokio::sync::mpsc::unbounded_channel();
        let mcp_manager = Arc::new(pi_agent_core::mcp::McpManager::new());
        let runtime = tokio::runtime::Runtime::new().expect("desktop runtime");
        let enabled_mcp_servers: Vec<_> = preferences
            .mcp_servers
            .iter()
            .filter(|s| s.enabled)
            .cloned()
            .collect();
        for server in enabled_mcp_servers {
            let mgr = mcp_manager.clone();
            runtime.spawn(async move {
                let _ = mgr.connect_server(server).await;
            });
        }
        cx.spawn(async move |this, cx| {
            while abort_hotkey_rx.recv().await.is_some() {
                let ok = this.update(cx, |this, cx| {
                    this.stop_all_executing_runs(cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while hud_stop_rx.recv().await.is_some() {
                let ok = this.update(cx, |this, cx| {
                    this.stop_all_executing_runs(cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut app = Self {
            identity,
            workspace_dir,
            project_menu,
            project_menu_open: false,
            project_selecting: false,
            project_navigation_generation: 0,
            project_error: String::new(),
            project_trigger_focus: cx.focus_handle(),
            project_selection: None,
            session,
            session_history,
            task_states: saved.task_states,
            review: review::ReviewState::default(),
            review_visible: false,
            workflow_pane: None,
            terminal_visible: false,
            terminal_input,
            review_search,
            review_files_scroll: ScrollHandle::new(),
            review_diff_scroll: ScrollHandle::new(),
            terminal_output_scroll: ScrollHandle::new(),
            conversations,
            drafts: saved.drafts,
            draft_skills: saved.draft_skills,
            draft_files: saved.draft_files,
            expanded_tools: saved.expanded_tools,
            hovered_message: None,
            hovered_reasoning: None,
            hovered_tool: None,
            copied_message: None,
            message_feedback: HashMap::new(),
            artifact_pane: None,
            artifact_visible: false,
            artifact_view_mode: ArtifactViewMode::Preview,
            agent,
            workflow_controls: Default::default(),
            input_state,
            voice_input,
            voice_status: voice_input::VoiceStatus::Idle,
            voice_prefix: None,
            settings_general_language,
            settings_engine,
            settings_auth_provider,
            settings_appearance_theme,
            settings_footer_language,
            settings_footer_theme,
            settings_base_input,
            settings_key_input,
            settings_model_input,
            settings_font_input,
            agentconfig_password_input,
            agentconfig_backup_password_input,
            agentconfig_url_input,
            agentconfig_model_select,
            search_input,
            skill_search_input,
            shortcut_search_input,
            selected_nav: "chat",
            show_settings: false,
            settings_section: settings::section_from_key(preferences.settings_section.as_deref()),
            sidebar_visible: true,
            search_open: false,
            task_filter: workbench::TaskFilter::All,
            nav_back_stack: Vec::new(),
            nav_forward_stack: Vec::new(),
            show_onboard_banner: true,
            show_powershell_upgrade_banner: true,
            show_quick_actions: true,
            powershell_info: installer::windows_tools::PowerShellInfo::not_detected(),
            coreutils_status: installer::InstallInfo::new()
                .ok()
                .map(|info| installer::windows_tools::detect_coreutils_status(&info.install_dir))
                .unwrap_or(installer::windows_tools::CoreutilsStatus::NotInstalled),
            language,
            theme_preference: preferences.theme,
            preferences,
            api_base,
            api_key,
            model_identifier,
            settings_saved: false,
            settings_error: String::new(),
            agentconfig_pending_raw: None,
            agentconfig_pending_preview: None,
            agentconfig_resolved_import: None,
            agentconfig_status: String::new(),
            agentconfig_utility_status: String::new(),
            agentconfig_backup_expanded: false,
            agentconfig_configurations: saved.agentconfig_configurations,
            agentconfig_pending_source: None,
            agentconfig_source_checked_at: None,
            agentconfig_pending_target: None,
            agentconfig_pending_original: None,
            agentconfig_fetch_generation: 0,
            agentconfig_fetching: false,
            agentconfig_fetch_abort: None,
            agentconfig_remove_target: None,
            codex_import_discovery: None,
            codex_import_selected_projects: HashSet::new(),
            codex_import_include_archived: false,
            codex_import_update_existing: false,
            codex_import_scanning: false,
            codex_import_running: false,
            codex_import_status: String::new(),
            codex_import_error: String::new(),
            codex_import_candidate,
            status_message: String::new(),
            tokens_used: 0,
            is_executing: false,
            run_error: None,
            run_stopped: false,
            run_generation: 0,
            active_runs: HashMap::new(),
            unread_completed_sessions: HashSet::new(),
            session_always_approved_tools: HashMap::new(),
            active_automation_tool: None,
            floating_hud_window: None,
            floating_hud_state: None,
            floating_hud_stop_tx: hud_stop_tx,
            permissions_report: pi_agent_core::tools::desktop::check_permissions(),
            permissions_notice: String::new(),
            permissions_poll_task: None,
            _global_abort_hotkey: global_abort_hotkey,
            mcp_manager,
            tool_image_cache: std::cell::RefCell::new(HashMap::new()),
            runtime,
            skill_registry,
            skill_category: None,
            workspace_files: Vec::new(),
            workspace_files_loaded: false,
            store,
            storage_read_failed: !storage_error.is_empty(),
            storage_error,
            save_task: None,
            root_focus: cx.focus_handle(),
            transcript_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            scroll_pinned: true,
            scroll_memory: HashMap::new(),
            tool_output_scroll: std::cell::RefCell::new(HashMap::new()),
            reasoning_scroll_follow: std::cell::RefCell::new(HashMap::new()),
            workflow_scroll: std::cell::RefCell::new(HashMap::new()),
            workflow_card_focus: std::cell::RefCell::new(HashMap::new()),
            message_action_focus: std::cell::RefCell::new(HashMap::new()),
            reasoning_summary_rolls: std::cell::RefCell::new(HashMap::new()),
            reasoning_roll_wake: std::cell::RefCell::new(None),
            _subscriptions: subscriptions,
            automations: saved.automations,
            automation_name: cx.new(|cx| InputState::new(window, cx)),
            automation_prompt: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(5, 7)
                    .submit_on_enter(false)
            }),
            automation_minutes: cx.new(|cx| InputState::new(window, cx).placeholder("60")),
            automation_form: false,
            automation_editing: None,
            automation_error: String::new(),
            timer: None,
            greeting_refresh: std::cell::RefCell::new(None),
            copy_reset: std::cell::RefCell::new(None),
        };
        app.restore_task_state();
        app.start_timer(window, cx);
        #[cfg(target_os = "windows")]
        {
            let probe = cx
                .background_executor()
                .spawn(async move { installer::windows_tools::detect_powershell_info() });
            cx.spawn(async move |this, cx| {
                let info = probe.await;
                let _ = this.update(cx, |this, cx| {
                    this.powershell_info = info;
                    cx.notify();
                });
            })
            .detach();
        }
        window.activate_window();
        cx.activate(true);
        app
    }
    pub fn t(&self) -> &'static I18nText {
        self.language.text()
    }
    fn tr(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.language == Language::Chinese {
            zh
        } else {
            en
        }
    }
    pub fn current_model(&self) -> String {
        MODELS
            .iter()
            .find(|(_, id)| *id == self.model_identifier)
            .map(|(name, _)| name.to_string())
            .unwrap_or_else(|| self.model_identifier.clone())
    }
    pub fn toggle_tool_expansion(&mut self, id: &str) {
        if !self.expanded_tools.remove(id) {
            self.expanded_tools.insert(id.to_string());
        }
        self.persist_active_session();
    }
    pub fn trigger_quick_task(&mut self, kind: &str, cx: &mut Context<Self>) {
        let command = match kind {
            "test" => "cargo test -p pi-agent-core",
            "clippy" => "cargo clippy -p pi-agent-core",
            "build" => "cargo check -p pi-desktop",
            _ => return,
        };
        self.submit_prompt(format!("$ {command}"), cx);
    }
}
fn main() {
    match installer::handle_cli_args() {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            eprintln!("Startup command failed: {error:#}");
            std::process::exit(1);
        }
    }
    installer::windows_tools::prepend_bundled_coreutils_to_process_path();
    tracing_subscriber::fmt::init();
    let identity = AppIdentity::from_environment();
    let (url_sender, mut url_receiver) = tokio::sync::mpsc::channel(16);
    for argument in std::env::args().skip(1) {
        agentconfig_links::enqueue_url(&url_sender, argument);
    }
    let application = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    application.on_open_urls(move |urls| {
        for url in urls {
            agentconfig_links::enqueue_url(&url_sender, url);
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        interactions::bind_keys(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1200.), px(800.)),
                cx,
            ))),
            window_min_size: Some(size(px(480.), px(640.))),
            titlebar: Some(TitlebarOptions {
                title: Some(identity.brand_name.clone().into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(22.), px(23.))),
            }),
            ..Default::default()
        };
        let (window_handle, view) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| projects::DesktopShell::new(window, cx))
        })
        .expect("open workbench");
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
    });
}
