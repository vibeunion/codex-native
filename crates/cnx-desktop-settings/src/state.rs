//! Typed `DOMAIN_SETTINGS` state slots (`SettingsUiState`, `ProviderUiState`, `AgentConfigState`,
//! `CodexImportState`, `SyncRemoteState`, `McpUiState`, `PolicyHooksState`, `CodexEcosystemState`),
//! lazy input bundle initializers, and narrow `SettingsHost`-decoupled action dispatchers.

use crate::navigation::{
    auth_provider_index, auth_provider_labels, engine_index, engine_labels,
    oauth_only_provider_labels, section_from_key, theme_index, theme_labels, ModelStatusFilter,
    ProviderNavSelection, SettingsSection,
};
use crate::search_index::{
    filter_settings_search, visible_settings_nav_section_keys, SettingsSearchEntry,
};
use crate::select_motion::{settings_choices, SettingsChoices};
use cnx_app::{
    agentconfig_sources, desktop_state,
    i18n::{I18nText, Language},
};
use cnx_desktop_kernel::{
    usage_stats_model::{UsageActivityMode, UsageTrendRange},
    SettingsHost, StateSlot, DOMAIN_COMPOSER, DOMAIN_SETTINGS,
};
use cnx_runtime::auth::CredentialStore;
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::select::SelectState;
use gpui_kit::component::IndexPath;
use gpui_kit::gpui::{App, AppContext, Context, Entity, SharedString, Task, Window};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

fn new_input<V: 'static>(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

fn new_masked_input<V: 'static>(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder(placeholder)
    })
}

fn new_prefilled_input<V: 'static>(
    placeholder: impl Into<SharedString>,
    initial: Option<String>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder);
        if let Some(val) = initial {
            s.set_value(val, window, cx);
        }
        s
    })
}

fn non_empty(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_string())
}

pub struct SettingsUiState {
    pub settings_general_language: Entity<SelectState<SettingsChoices>>,
    pub settings_engine: Entity<SelectState<SettingsChoices>>,
    pub settings_auth_provider: Entity<SelectState<SettingsChoices>>,
    pub settings_appearance_theme: Entity<SelectState<SettingsChoices>>,
    pub settings_footer_language: Entity<SelectState<SettingsChoices>>,
    pub settings_footer_theme: Entity<SelectState<SettingsChoices>>,
    pub settings_search_input: Entity<InputState>,
    pub settings_base_input: Entity<InputState>,
    pub settings_key_input: Entity<InputState>,
    pub settings_model_input: Entity<InputState>,
    pub settings_font_input: Entity<InputState>,
    pub settings_code_font_input: Entity<InputState>,
    pub settings_terminal_font_input: Entity<InputState>,
    pub usage_activity_mode: UsageActivityMode,
    pub usage_trend_range: UsageTrendRange,
    pub usage_hovered_cell: Option<(usize, usize)>,
    pub usage_hovered_trend_day: Option<usize>,
    pub show_settings: bool,
    pub settings_section: SettingsSection,
    pub settings_expanded_cards: HashSet<&'static str>,
    pub settings_saved: bool,
    pub settings_error: String,
    pub general_category_filter: u8,
    pub extensions_tab: usize,
    pub usage_tab: usize,
    pub subagent_form_open: bool,
    pub custom_prompt_form_open: bool,
    pub rule_form_open: bool,
    pub hook_form_open: bool,
    pub shortcut_editor_open: bool,
    pub update_repo_editor_open: bool,
}

impl StateSlot for SettingsUiState {
    const DOMAIN_MASK: u8 = DOMAIN_SETTINGS;
}

impl SettingsUiState {
    pub fn new<V: 'static>(
        preferences: &desktop_state::Preferences,
        api_base: &str,
        model_identifier: &str,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let language = preferences.language;
        let settings_general_language = cx.new(|cx| {
            SelectState::new(
                settings_choices(vec!["中文".into(), "English".into()]),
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
                settings_choices(theme_labels(language)),
                Some(IndexPath::new(theme_index(preferences.theme))),
                window,
                cx,
            )
        });
        let settings_engine = cx.new(|cx| {
            SelectState::new(
                settings_choices(engine_labels(language)),
                Some(IndexPath::new(engine_index(preferences.engine))),
                window,
                cx,
            )
        });
        let settings_auth_provider = cx.new(|cx| {
            SelectState::new(
                settings_choices(auth_provider_labels(language)),
                Some(IndexPath::new(auth_provider_index(
                    preferences.auth_provider,
                ))),
                window,
                cx,
            )
        });
        let settings_footer_language = cx.new(|cx| {
            SelectState::new(
                settings_choices(vec!["中文".into(), "English".into()]),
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
                settings_choices(theme_labels(language)),
                Some(IndexPath::new(theme_index(preferences.theme))),
                window,
                cx,
            )
        });
        let settings_search_ph = match language {
            Language::Chinese => "搜索所有设置项...",
            Language::English => "Search settings...",
        };
        let settings_search_input = new_input(settings_search_ph, window, cx);
        let settings_base_input = new_prefilled_input(
            "https://api.example.com/v1",
            Some(api_base.to_string()),
            window,
            cx,
        );
        let settings_key_input = new_masked_input(language.text().api_key_placeholder, window, cx);
        let settings_model_input =
            new_prefilled_input("", Some(model_identifier.to_string()), window, cx);
        let font_val =
            desktop_state::commit_ui_font_size(&preferences.ui_font_size_px.to_string(), 14)
                .to_string();
        let settings_font_input = new_prefilled_input("", Some(font_val), window, cx);
        let code_font_val =
            desktop_state::commit_code_font_size(&preferences.code_font_size_px.to_string(), 13)
                .to_string();
        let settings_code_font_input = new_prefilled_input("", Some(code_font_val), window, cx);
        let term_font_val = desktop_state::commit_terminal_font_size(
            &preferences.terminal_font_size_px.to_string(),
            13,
        )
        .to_string();
        let settings_terminal_font_input = new_prefilled_input("", Some(term_font_val), window, cx);

        Self {
            settings_general_language,
            settings_engine,
            settings_auth_provider,
            settings_appearance_theme,
            settings_footer_language,
            settings_footer_theme,
            settings_search_input,
            settings_base_input,
            settings_key_input,
            settings_model_input,
            settings_font_input,
            settings_code_font_input,
            settings_terminal_font_input,
            usage_activity_mode: UsageActivityMode::Daily,
            usage_trend_range: UsageTrendRange::Days30,
            usage_hovered_cell: None,
            usage_hovered_trend_day: None,
            show_settings: false,
            settings_section: section_from_key(preferences.settings_section.as_deref()),
            settings_expanded_cards: HashSet::new(),
            settings_saved: false,
            settings_error: String::new(),
            general_category_filter: 0,
            extensions_tab: 0,
            usage_tab: 0,
            subagent_form_open: false,
            custom_prompt_form_open: false,
            rule_form_open: false,
            hook_form_open: false,
            shortcut_editor_open: false,
            update_repo_editor_open: false,
        }
    }

    pub fn active_search_hit_count(&self, cx: &App) -> usize {
        let query = self.settings_search_input.read(cx).value();
        filter_settings_search(query.as_ref()).len()
    }

    pub fn visible_nav_section_keys(&self, expert_mode: bool, cx: &App) -> Vec<&'static str> {
        let query = self.settings_search_input.read(cx).value();
        let search_active = !query.trim().is_empty();
        visible_settings_nav_section_keys(self.settings_section, expert_mode, search_active)
    }

    pub fn toggle_expanded_card(&mut self, id: &'static str) -> bool {
        if self.settings_expanded_cards.remove(id) {
            false
        } else {
            self.settings_expanded_cards.insert(id);
            true
        }
    }
}

pub struct ProviderUiState {
    pub provider_registry_store: cnx_runtime::provider_registry::ProviderRegistryStore,
    pub provider_registry: cnx_runtime::provider_registry::ProviderRegistry,
    pub selected_node: ProviderNavSelection,
    pub loaded_channel_id: Option<String>,
    pub account_label_input: Entity<InputState>,
    pub account_oauth_provider: Entity<SelectState<SettingsChoices>>,
    pub channel_name_input: Entity<InputState>,
    pub channel_base_input: Entity<InputState>,
    pub channel_key_input: Entity<InputState>,
    pub channel_wire_api: cnx_runtime::provider_registry::WireApi,
    pub channel_fetching_id: Option<String>,
    pub model_search_input: Entity<InputState>,
    pub model_status_filter: ModelStatusFilter,
    pub custom_model_input: Entity<InputState>,
    pub discovery_open: bool,
    pub discovery_channel_id: Option<String>,
    pub discovered_models: Vec<cnx_runtime::FetchedModelInfo>,
    pub discovery_selected_ids: HashSet<String>,
    pub discovery_search_input: Entity<InputState>,
    pub discovery_vendor_filter: Option<String>,
    pub discovery_unadded_only: bool,
    pub discovery_hide_legacy: bool,
    pub probing_model_key: Option<String>,
    pub model_probe_results: HashMap<String, cnx_runtime::ModelProbeResult>,
    pub editing_metadata_model_key: Option<String>,
    pub meta_display_name_input: Entity<InputState>,
    pub meta_context_window_input: Entity<InputState>,
    pub meta_max_output_input: Entity<InputState>,
    pub meta_vision_override: Option<bool>,
    pub ccswitch_link_input: Entity<InputState>,
    pub ccswitch_preview: Option<cnx_runtime::ccswitch::CcswitchCodexProvider>,
    pub ccswitch_activate: bool,
    pub ccswitch_error: String,
    pub active_model_picker_open: bool,
    pub active_model_picker_cursor: usize,
}

impl StateSlot for ProviderUiState {
    const DOMAIN_MASK: u8 = DOMAIN_SETTINGS;
}

impl ProviderUiState {
    pub fn new<V: 'static>(
        language: Language,
        provider_registry_store: cnx_runtime::provider_registry::ProviderRegistryStore,
        provider_registry: cnx_runtime::provider_registry::ProviderRegistry,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let t = language.text();
        let selected_node = provider_registry
            .active_model()
            .and_then(|m| match &m.source {
                cnx_runtime::provider_registry::ModelSource::Channel { channel_id } => {
                    Some(ProviderNavSelection::Channel(channel_id.clone()))
                }
                cnx_runtime::provider_registry::ModelSource::Account { account_id } => {
                    provider_registry
                        .accounts
                        .iter()
                        .find(|a| a.id == *account_id)
                        .map(|a| ProviderNavSelection::OAuthPool(a.provider))
                }
                cnx_runtime::provider_registry::ModelSource::ProviderPool { provider } => {
                    Some(ProviderNavSelection::OAuthPool(*provider))
                }
            })
            .or_else(|| {
                provider_registry
                    .channels
                    .first()
                    .map(|c| ProviderNavSelection::Channel(c.id.clone()))
            })
            .or_else(|| {
                provider_registry
                    .accounts
                    .first()
                    .map(|a| ProviderNavSelection::OAuthPool(a.provider))
            })
            .unwrap_or(ProviderNavSelection::AddTemplatePicker);

        let (loaded_channel_id, init_name, init_base, init_wire, init_key) =
            if let ProviderNavSelection::Channel(ref ch_id) = selected_node {
                if let Some(ch) = provider_registry.channels.iter().find(|c| c.id == *ch_id) {
                    let creds = CredentialStore::new(CredentialStore::default_path());
                    let saved_key = creds
                        .get_channel_key(&ch.id)
                        .ok()
                        .flatten()
                        .map(|k| k.api_key);
                    (
                        Some(ch.id.clone()),
                        Some(ch.name.clone()),
                        Some(ch.base_url.clone()),
                        ch.wire_api,
                        saved_key,
                    )
                } else {
                    (
                        None,
                        None,
                        None,
                        cnx_runtime::provider_registry::WireApi::ChatCompletions,
                        None,
                    )
                }
            } else {
                (
                    None,
                    None,
                    None,
                    cnx_runtime::provider_registry::WireApi::ChatCompletions,
                    None,
                )
            };

        let channel_name_input = new_prefilled_input(t.ph_channel_name, init_name, window, cx);
        let channel_base_input =
            new_prefilled_input("https://api.example.com/v1", init_base, window, cx);
        let channel_key_input = new_masked_input(t.api_key_placeholder, window, cx);
        if let Some(secret) = init_key.filter(|s| !s.trim().is_empty()) {
            channel_key_input.update(cx, |inp, cx| inp.set_value(secret, window, cx));
        }

        let account_oauth_provider = cx.new(|cx| {
            SelectState::new(
                settings_choices(oauth_only_provider_labels(language)),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let discovery_search_ph = match language {
            Language::Chinese => "搜索远程模型 ID / 厂商（如 claude、gpt-5、deepseek）...",
            Language::English => "Filter remote models by ID or vendor...",
        };
        Self {
            provider_registry_store,
            provider_registry,
            selected_node,
            loaded_channel_id,
            account_label_input: new_input(t.ph_account_label, window, cx),
            account_oauth_provider,
            channel_name_input,
            channel_base_input,
            channel_key_input,
            channel_wire_api: init_wire,
            channel_fetching_id: None,
            model_search_input: new_input(t.ph_model_search, window, cx),
            model_status_filter: ModelStatusFilter::All,
            custom_model_input: new_input(t.ph_custom_model, window, cx),
            discovery_open: false,
            discovery_channel_id: None,
            discovered_models: Vec::new(),
            discovery_selected_ids: HashSet::new(),
            discovery_search_input: new_input(discovery_search_ph, window, cx),
            discovery_vendor_filter: None,
            discovery_unadded_only: false,
            discovery_hide_legacy: true,
            probing_model_key: None,
            model_probe_results: HashMap::new(),
            editing_metadata_model_key: None,
            meta_display_name_input: new_input("Display Name", window, cx),
            meta_context_window_input: new_input("128000", window, cx),
            meta_max_output_input: new_input("16384", window, cx),
            meta_vision_override: None,
            ccswitch_link_input: new_masked_input(
                "ccswitch://v1/import?resource=provider&app=codex&...",
                window,
                cx,
            ),
            ccswitch_preview: None,
            ccswitch_activate: false,
            ccswitch_error: String::new(),
            active_model_picker_open: false,
            active_model_picker_cursor: 0,
        }
    }
}

pub struct AgentConfigState {
    pub agentconfig_password_input: Entity<InputState>,
    pub agentconfig_backup_password_input: Entity<InputState>,
    pub agentconfig_url_input: Entity<InputState>,
    pub agentconfig_model_select: Entity<SelectState<Vec<SharedString>>>,
    pub agentconfig_pending_raw: Option<String>,
    pub agentconfig_pending_preview: Option<cnx_runtime::agent_config::AgentConfigPreview>,
    pub agentconfig_resolved_import: Option<cnx_runtime::agent_config::ImportedConfig>,
    pub agentconfig_status: String,
    pub agentconfig_utility_status: String,
    pub agentconfig_backup_expanded: bool,
    pub agentconfig_configurations: Vec<agentconfig_sources::Configuration>,
    pub agentconfig_pending_source: Option<String>,
    pub agentconfig_source_checked_at: Option<u64>,
    pub agentconfig_pending_target: Option<String>,
    pub agentconfig_pending_original: Option<String>,
    pub agentconfig_fetch_generation: u64,
    pub agentconfig_fetching: bool,
    pub agentconfig_fetch_abort: Option<tokio::task::AbortHandle>,
    pub agentconfig_remove_target: Option<String>,
}

impl StateSlot for AgentConfigState {
    const DOMAIN_MASK: u8 = DOMAIN_SETTINGS;
}

impl AgentConfigState {
    pub fn new<V: 'static>(
        agentconfig_configurations: Vec<agentconfig_sources::Configuration>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        Self {
            agentconfig_password_input: cx.new(|cx| InputState::new(window, cx).masked(true)),
            agentconfig_backup_password_input: cx
                .new(|cx| InputState::new(window, cx).masked(true)),
            agentconfig_url_input: new_input("https://example.com/team.acfg", window, cx),
            agentconfig_model_select: cx
                .new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx)),
            agentconfig_pending_raw: None,
            agentconfig_pending_preview: None,
            agentconfig_resolved_import: None,
            agentconfig_status: String::new(),
            agentconfig_utility_status: String::new(),
            agentconfig_backup_expanded: false,
            agentconfig_configurations,
            agentconfig_pending_source: None,
            agentconfig_source_checked_at: None,
            agentconfig_pending_target: None,
            agentconfig_pending_original: None,
            agentconfig_fetch_generation: 0,
            agentconfig_fetching: false,
            agentconfig_fetch_abort: None,
            agentconfig_remove_target: None,
        }
    }
}

#[derive(Default)]
pub struct CodexImportState {
    pub codex_import_discovery: Option<cnx_runtime::codex_import::CodexDiscovery>,
    pub codex_import_selected_projects: HashSet<PathBuf>,
    pub codex_import_relocations: HashMap<PathBuf, PathBuf>,
    pub codex_import_include_archived: bool,
    pub codex_import_include_exec: bool,
    pub codex_import_update_existing: bool,
    pub codex_import_full_migration: bool,
    pub codex_import_scanning: bool,
    pub codex_import_running: bool,
    pub codex_import_status: String,
    pub codex_import_error: String,
    pub codex_import_candidate: Option<cnx_runtime::codex_config::CodexImportedConfig>,
}

impl StateSlot for CodexImportState {
    const DOMAIN_MASK: u8 = DOMAIN_SETTINGS;
}

impl CodexImportState {
    pub fn new() -> Self {
        Self {
            codex_import_full_migration: true,
            ..Self::default()
        }
    }
}

pub struct SyncRemoteInputs {
    pub proxy_http_input: Entity<InputState>,
    pub proxy_https_input: Entity<InputState>,
    pub proxy_all_input: Entity<InputState>,
    pub proxy_gh_clone_input: Entity<InputState>,
    pub proxy_gh_api_input: Entity<InputState>,
    pub gist_id_input: Entity<InputState>,
    pub gist_passphrase_input: Entity<InputState>,
    pub gist_token_input: Entity<InputState>,
    pub remote_endpoint_input: Entity<InputState>,
    pub remote_token_input: Entity<InputState>,
    pub remote_image_input: Entity<InputState>,
    pub remote_repo_input: Entity<InputState>,
    pub direct_remote_target_input: Entity<InputState>,
    pub direct_remote_dir_input: Entity<InputState>,
    pub direct_remote_port_input: Entity<InputState>,
    pub direct_remote_key_input: Entity<InputState>,
    pub update_repo_input: Entity<InputState>,
    pub extra_repo_input: Entity<InputState>,
    pub doc_url_input: Entity<InputState>,
    pub doc_slug_input: Entity<InputState>,
    pub marketplace_repo_input: Entity<InputState>,
    pub marketplace_search_input: Entity<InputState>,
    pub mcp_registry_search_input: Entity<InputState>,
    pub browser_cdp_url_input: Entity<InputState>,
    pub memory_title_input: Entity<InputState>,
    pub memory_content_input: Entity<InputState>,
    pub memory_search_input: Entity<InputState>,
    pub memory_edit_title_input: Entity<InputState>,
    pub memory_edit_content_input: Entity<InputState>,
    pub remote_ctrl_port_input: Entity<InputState>,
    pub remote_ctrl_host_input: Entity<InputState>,
    pub remote_ctrl_webhook_input: Entity<InputState>,
    pub remote_ctrl_relay_url_input: Entity<InputState>,
    pub remote_ctrl_relay_key_input: Entity<InputState>,
    pub remote_ctrl_relay_upgrade_input: Entity<InputState>,
}

pub struct SyncRemoteState {
    pub inputs: Option<SyncRemoteInputs>,
    pub proxy_notice: String,
    pub proxy_probing: bool,
    pub gist_sync_busy: bool,
    pub gist_sync_status: String,
    pub gist_poll_task: Option<Task<()>>,
    pub gist_sync_dirty_at: Option<u64>,
    pub remote_sandboxes: Vec<cnx_runtime::RemoteSandboxInfo>,
    pub remote_busy: bool,
    pub remote_notice: String,
    pub remote_files_cache: Vec<String>,
    pub remote_full_diff_cache: String,
    pub remote_file_preview_loading: bool,
    pub direct_remote_busy: bool,
    pub direct_remote_notice: String,
    pub update_checking: bool,
    pub update_downloading: bool,
    pub update_info: Option<cnx_runtime::UpdateCheckResult>,
    pub update_notice: String,
    pub update_downloaded_path: Option<PathBuf>,
    pub multi_root_statuses: Vec<cnx_runtime::MultiRootRepoStatus>,
    pub multi_root_busy: bool,
    pub multi_root_notice: String,
    pub cached_docs: Vec<cnx_runtime::CachedDocEntry>,
    pub doc_cache_busy: bool,
    pub doc_scope_workspace: bool,
    pub doc_cache_notice: String,
    pub marketplace_kind_filter: Option<cnx_runtime::marketplace::MarketplaceItemKind>,
    pub marketplace_index: Option<cnx_runtime::marketplace::MarketplaceIndex>,
    pub marketplace_loading: bool,
    pub marketplace_notice: String,
    pub marketplace_installing_id: Option<String>,
    pub mcp_catalog_category: String,
    pub mcp_registry_results: Vec<cnx_runtime::mcp::McpCatalogEntry>,
    pub mcp_registry_loading: bool,
    pub mcp_registry_notice: String,
    pub browser_cdp_probe: Option<cnx_runtime::ChromeCdpProbe>,
    pub browser_cdp_notice: String,
    pub browser_bridge_status: Option<cnx_runtime::BrowserBridgeStatus>,
    pub browser_native_debug: Option<cnx_runtime::BrowserNativeDebugInfo>,
    pub browser_bridge_busy: bool,
    pub local_memories: Vec<cnx_runtime::MemoryItem>,
    pub memory_editing_id: Option<String>,
    pub memory_scope_workspace: bool,
    pub memory_notice: String,
    pub memory_consolidating: bool,
    pub remote_ctrl_notice: String,
    pub ssh_discovered_hosts: Vec<cnx_runtime::SshHostEntry>,
}

impl StateSlot for SyncRemoteState {
    const DOMAIN_MASK: u8 = DOMAIN_SETTINGS;
}

impl Default for SyncRemoteState {
    fn default() -> Self {
        Self::new()
    }
}

impl SyncRemoteState {
    pub fn new() -> Self {
        Self {
            inputs: None,
            proxy_notice: String::new(),
            proxy_probing: false,
            gist_sync_busy: false,
            gist_sync_status: String::new(),
            gist_poll_task: None,
            gist_sync_dirty_at: None,
            remote_sandboxes: Vec::new(),
            remote_busy: false,
            remote_notice: String::new(),
            remote_files_cache: Vec::new(),
            remote_full_diff_cache: String::new(),
            remote_file_preview_loading: false,
            direct_remote_busy: false,
            direct_remote_notice: String::new(),
            update_checking: false,
            update_downloading: false,
            update_info: None,
            update_notice: String::new(),
            update_downloaded_path: None,
            multi_root_statuses: Vec::new(),
            multi_root_busy: false,
            multi_root_notice: String::new(),
            cached_docs: Vec::new(),
            doc_cache_busy: false,
            doc_scope_workspace: true,
            doc_cache_notice: String::new(),
            marketplace_kind_filter: None,
            marketplace_index: None,
            marketplace_loading: false,
            marketplace_notice: String::new(),
            marketplace_installing_id: None,
            mcp_catalog_category: "All".into(),
            mcp_registry_results: Vec::new(),
            mcp_registry_loading: false,
            mcp_registry_notice: String::new(),
            browser_cdp_probe: None,
            browser_cdp_notice: String::new(),
            browser_bridge_status: None,
            browser_native_debug: None,
            browser_bridge_busy: false,
            local_memories: Vec::new(),
            memory_editing_id: None,
            memory_scope_workspace: true,
            memory_notice: String::new(),
            memory_consolidating: false,
            remote_ctrl_notice: String::new(),
            ssh_discovered_hosts: Vec::new(),
        }
    }

    pub fn ensure_inputs<V: 'static>(
        &mut self,
        t: &'static I18nText,
        preferences: &desktop_state::Preferences,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        if self.inputs.is_some() {
            return;
        }
        let gist_passphrase_input = new_masked_input(t.ph_gist_passphrase, window, cx);
        let gist_token_input = new_masked_input(t.ph_gist_token, window, cx);
        let remote_token_input = new_masked_input("SANDBOX_BEARER_TOKEN", window, cx);
        let remote_ctrl_relay_key_input = new_masked_input("cnxp_<key_id>_<secret>", window, cx);
        self.inputs = Some(SyncRemoteInputs {
            proxy_http_input: new_prefilled_input(
                "http://127.0.0.1:7890",
                Some(preferences.proxy.http_proxy.clone()),
                window,
                cx,
            ),
            proxy_https_input: new_prefilled_input(
                "http://127.0.0.1:7890",
                Some(preferences.proxy.https_proxy.clone()),
                window,
                cx,
            ),
            proxy_all_input: new_prefilled_input(
                "socks5://127.0.0.1:1080",
                Some(preferences.proxy.all_proxy.clone()),
                window,
                cx,
            ),
            proxy_gh_clone_input: new_prefilled_input(
                "https://gh-proxy.com/",
                Some(preferences.proxy.gh_clone_proxy.clone()),
                window,
                cx,
            ),
            proxy_gh_api_input: new_prefilled_input(
                "https://api.github.com",
                Some(preferences.proxy.github_api_proxy.clone()),
                window,
                cx,
            ),
            gist_id_input: new_prefilled_input(
                t.ph_gist_id,
                Some(preferences.gist_sync.gist_id.clone()),
                window,
                cx,
            ),
            gist_passphrase_input: gist_passphrase_input.clone(),
            gist_token_input: gist_token_input.clone(),
            remote_endpoint_input: new_prefilled_input(
                "http://127.0.0.1:7433",
                Some(preferences.remote_sandbox.endpoint_url.clone()),
                window,
                cx,
            ),
            remote_token_input: remote_token_input.clone(),
            remote_image_input: new_prefilled_input(
                "ubuntu:24.04",
                Some(preferences.remote_sandbox.default_image.clone()),
                window,
                cx,
            ),
            remote_repo_input: new_input(t.ph_remote_repo, window, cx),
            direct_remote_target_input: new_prefilled_input(
                t.ph_direct_remote_target,
                non_empty(&preferences.direct_remote.target),
                window,
                cx,
            ),
            direct_remote_dir_input: new_prefilled_input(
                "/workspace",
                Some(preferences.direct_remote.remote_workdir.clone()),
                window,
                cx,
            ),
            direct_remote_port_input: new_prefilled_input(
                "22",
                Some(preferences.direct_remote.ssh_port.to_string()),
                window,
                cx,
            ),
            direct_remote_key_input: new_prefilled_input(
                t.ph_direct_remote_key,
                non_empty(&preferences.direct_remote.identity_file),
                window,
                cx,
            ),
            update_repo_input: new_prefilled_input(
                t.ph_update_repo,
                non_empty(&preferences.update_repo),
                window,
                cx,
            ),
            extra_repo_input: new_input(t.ph_extra_repo, window, cx),
            doc_url_input: new_input("https://docs.example.com/guide", window, cx),
            doc_slug_input: new_input(t.ph_doc_slug, window, cx),
            marketplace_repo_input: new_prefilled_input(
                t.market_repo_placeholder,
                non_empty(&preferences.marketplace_repo),
                window,
                cx,
            ),
            marketplace_search_input: new_input(t.market_search_placeholder, window, cx),
            mcp_registry_search_input: new_input(t.ph_mcp_registry_search, window, cx),
            browser_cdp_url_input: new_prefilled_input(
                "http://127.0.0.1:9222",
                non_empty(&preferences.browser_cdp_url),
                window,
                cx,
            ),
            memory_title_input: new_input(t.ph_memory_title, window, cx),
            memory_content_input: new_input(t.ph_memory_content, window, cx),
            memory_search_input: new_input(
                if t.settings == "设置" {
                    "过滤记忆…"
                } else {
                    "Filter memories..."
                },
                window,
                cx,
            ),
            memory_edit_title_input: new_input(t.ph_memory_title, window, cx),
            memory_edit_content_input: new_input(t.ph_memory_content, window, cx),
            remote_ctrl_port_input: new_prefilled_input(
                "8788",
                Some(preferences.remote_control.bind_port.to_string()),
                window,
                cx,
            ),
            remote_ctrl_host_input: new_prefilled_input(
                "Optional LAN / Mesh Hostname",
                non_empty(&preferences.remote_control.advertise_host),
                window,
                cx,
            ),
            remote_ctrl_webhook_input: new_prefilled_input(
                "Optional Notification Endpoint",
                non_empty(&preferences.remote_control.push_webhook_url),
                window,
                cx,
            ),
            remote_ctrl_relay_url_input: new_prefilled_input(
                "wss://<your-relay-node>:8790",
                non_empty(&preferences.remote_control.relay_endpoint),
                window,
                cx,
            ),
            remote_ctrl_relay_key_input: remote_ctrl_relay_key_input.clone(),
            remote_ctrl_relay_upgrade_input: new_prefilled_input(
                "Optional Renewal / Billing Page URL",
                non_empty(&preferences.remote_control.relay_upgrade_url),
                window,
                cx,
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let secrets = cx
                .background_executor()
                .spawn(async move {
                    let store = CredentialStore::new(CredentialStore::default_path());
                    (
                        store
                            .get_named_secret("gist_sync_passphrase")
                            .ok()
                            .flatten(),
                        store.get_named_secret("gist_sync_token").ok().flatten(),
                        store
                            .get_named_secret("remote_sandbox_token")
                            .ok()
                            .flatten(),
                        store
                            .get_named_secret("remote_relay_license_key")
                            .ok()
                            .flatten(),
                    )
                })
                .await;
            let _ = this.update_in(cx, |_, window, cx| {
                if let Some(val) = secrets.0 {
                    if gist_passphrase_input.read(cx).value().is_empty() {
                        gist_passphrase_input.update(cx, |s, cx| s.set_value(val, window, cx));
                    }
                }
                if let Some(val) = secrets.1 {
                    if gist_token_input.read(cx).value().is_empty() {
                        gist_token_input.update(cx, |s, cx| s.set_value(val, window, cx));
                    }
                }
                if let Some(val) = secrets.2 {
                    if remote_token_input.read(cx).value().is_empty() {
                        remote_token_input.update(cx, |s, cx| s.set_value(val, window, cx));
                    }
                }
                if let Some(val) = secrets.3 {
                    if remote_ctrl_relay_key_input.read(cx).value().is_empty() {
                        remote_ctrl_relay_key_input
                            .update(cx, |s, cx| s.set_value(val, window, cx));
                    }
                }
            });
        })
        .detach();
    }
}

pub struct McpUiInputs {
    pub mcp_name_input: Entity<InputState>,
    pub mcp_command_or_url_input: Entity<InputState>,
    pub mcp_args_input: Entity<InputState>,
    pub mcp_header_input: Entity<InputState>,
    pub mcp_inspector_tool_input: Entity<InputState>,
    pub mcp_inspector_args_input: Entity<TextareaState>,
    pub mcp_secret_env_key_input: Entity<InputState>,
    pub mcp_secret_name_input: Entity<InputState>,
    pub mcp_elicitation_input: Entity<InputState>,
}

pub struct McpUiState {
    pub selected_mcp_nav: String,
    pub mcp_form_open: bool,
    pub mcp_transport: cnx_runtime::mcp::McpTransport,
    pub mcp_notice: String,
    pub mcp_inspector_server_id: Option<String>,
    pub mcp_inspector_output: String,
    pub mcp_resource_preview: Option<(String, String, String)>,
    pub mcp_logs_expanded: HashSet<String>,
    pub mcp_logs_snapshot: HashMap<String, String>,
    pub inputs: Option<McpUiInputs>,
}

impl StateSlot for McpUiState {
    const DOMAIN_MASK: u8 = DOMAIN_SETTINGS;
}

impl Default for McpUiState {
    fn default() -> Self {
        Self::new()
    }
}

impl McpUiState {
    pub fn new() -> Self {
        Self {
            selected_mcp_nav: String::new(),
            mcp_form_open: false,
            mcp_transport: cnx_runtime::mcp::McpTransport::StreamableHttp,
            mcp_notice: String::new(),
            mcp_inspector_server_id: None,
            mcp_inspector_output: String::new(),
            mcp_resource_preview: None,
            mcp_logs_expanded: HashSet::new(),
            mcp_logs_snapshot: HashMap::new(),
            inputs: None,
        }
    }

    pub fn ensure_inputs<V: 'static>(
        &mut self,
        t: &'static I18nText,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        if self.inputs.is_some() {
            return;
        }
        self.inputs = Some(McpUiInputs {
            mcp_name_input: new_input("GitHub MCP", window, cx),
            mcp_command_or_url_input: new_input(t.ph_mcp_command_or_url, window, cx),
            mcp_args_input: new_input("-y @modelcontextprotocol/...", window, cx),
            mcp_header_input: new_input("Authorization=Bearer ...", window, cx),
            mcp_inspector_tool_input: new_input(t.ph_mcp_inspector_tool, window, cx),
            mcp_inspector_args_input: cx.new(|cx| {
                let mut s = TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder("{\"key\": \"value\"}");
                s.set_value("{}", window, cx);
                s
            }),
            mcp_secret_env_key_input: new_input(t.ph_mcp_secret_env, window, cx),
            mcp_secret_name_input: new_input(t.ph_mcp_secret_name, window, cx),
            mcp_elicitation_input: new_input(
                "输入参数 JSON 或纯文本响应 / JSON or text response...",
                window,
                cx,
            ),
        });
    }
}

pub struct PolicyHooksInputs {
    pub rule_tool_input: Entity<InputState>,
    pub rule_pattern_input: Entity<InputState>,
    pub hook_name_input: Entity<InputState>,
    pub hook_command_input: Entity<InputState>,
    pub hook_matcher_input: Entity<InputState>,
    pub sandbox_domains_input: Entity<InputState>,
    pub session_budget_input: Entity<InputState>,
    pub rule_sim_input: Entity<InputState>,
    pub rule_add_pattern_input: Entity<InputState>,
    pub budget_daily_input: Entity<InputState>,
    pub budget_session_input: Entity<InputState>,
    pub budget_auto_input: Entity<InputState>,
    pub route_subagent_input: Entity<InputState>,
    pub route_compact_input: Entity<InputState>,
    pub route_summary_input: Entity<InputState>,
    pub route_review_input: Entity<InputState>,
    pub route_fallback_input: Entity<InputState>,
    pub audit_filter_input: Entity<InputState>,
    pub dlp_pattern_input: Entity<InputState>,
    pub dlp_test_input: Entity<InputState>,
}

pub struct PolicyHooksState {
    pub approval_rules: Vec<cnx_runtime::ApprovalRule>,
    pub project_approval_rules: Vec<cnx_runtime::ApprovalRule>,
    pub rule_action: cnx_runtime::ApprovalRuleAction,
    pub rule_scope: cnx_runtime::ApprovalRuleScope,
    pub lifecycle_hooks: Vec<cnx_runtime::HookConfig>,
    pub hook_event: cnx_runtime::HookEvent,
    pub hook_block_on_failure: bool,
    pub codex_approval_rules: Vec<cnx_runtime::ApprovalRule>,
    pub rule_sim_result: String,
    pub rule_add_decision: cnx_runtime::codex_rules::CodexRuleDecision,
    pub dlp_redacted_count: usize,
    pub budget_notice: String,
    pub audit_entries: Vec<cnx_runtime::AuditLogEntry>,
    pub audit_notice: String,
    pub dlp_test_result: String,
    pub inputs: Option<PolicyHooksInputs>,
}

impl StateSlot for PolicyHooksState {
    const DOMAIN_MASK: u8 = DOMAIN_SETTINGS;
}

impl PolicyHooksState {
    pub fn new(
        approval_rules: Vec<cnx_runtime::ApprovalRule>,
        project_approval_rules: Vec<cnx_runtime::ApprovalRule>,
        lifecycle_hooks: Vec<cnx_runtime::HookConfig>,
    ) -> Self {
        Self {
            approval_rules,
            project_approval_rules,
            rule_action: cnx_runtime::ApprovalRuleAction::Allow,
            rule_scope: cnx_runtime::ApprovalRuleScope::Project,
            lifecycle_hooks,
            hook_event: cnx_runtime::HookEvent::Stop,
            hook_block_on_failure: false,
            codex_approval_rules: Vec::new(),
            rule_sim_result: String::new(),
            rule_add_decision: cnx_runtime::codex_rules::CodexRuleDecision::Allow,
            dlp_redacted_count: 0,
            budget_notice: String::new(),
            audit_entries: Vec::new(),
            audit_notice: String::new(),
            dlp_test_result: String::new(),
            inputs: None,
        }
    }

    pub fn ensure_inputs<V: 'static>(
        &mut self,
        t: &'static I18nText,
        preferences: &desktop_state::Preferences,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        if self.inputs.is_some() {
            return;
        }
        let domains_val = (!preferences.sandbox_allowed_domains.is_empty())
            .then(|| preferences.sandbox_allowed_domains.join(", "));
        let session_budget_val = preferences
            .session_budget_usd
            .filter(|v| *v > 0.0)
            .map(|limit| format!("{limit:.2}"));
        let budget_fmt = |limit: f64| (limit > 0.0).then(|| format!("{limit:.2}"));
        let fallback_val = (!preferences.model_routing.fallback_models.is_empty())
            .then(|| preferences.model_routing.fallback_models.join(", "));

        self.inputs = Some(PolicyHooksInputs {
            rule_tool_input: new_input("bash / *", window, cx),
            rule_pattern_input: new_input("cargo test * / re:...", window, cx),
            hook_name_input: new_input(t.ph_hook_name, window, cx),
            hook_command_input: new_input("cargo check --quiet", window, cx),
            hook_matcher_input: new_input("write_file|edit_file / *", window, cx),
            sandbox_domains_input: new_prefilled_input(
                "github.com, *.npmjs.org, crates.io",
                domains_val,
                window,
                cx,
            ),
            session_budget_input: new_prefilled_input(
                "e.g. 0.50 (empty = unlimited)",
                session_budget_val,
                window,
                cx,
            ),
            rule_sim_input: new_input("e.g. git push --force", window, cx),
            rule_add_pattern_input: new_input("e.g. cargo test", window, cx),
            budget_daily_input: new_prefilled_input(
                t.ph_budget_unlimited,
                budget_fmt(preferences.budget.daily_usd_limit),
                window,
                cx,
            ),
            budget_session_input: new_prefilled_input(
                t.ph_budget_unlimited,
                budget_fmt(preferences.budget.session_usd_limit),
                window,
                cx,
            ),
            budget_auto_input: new_prefilled_input(
                t.ph_budget_unlimited,
                budget_fmt(preferences.budget.automation_usd_limit),
                window,
                cx,
            ),
            route_subagent_input: new_prefilled_input(
                t.ph_route_subagent,
                non_empty(&preferences.model_routing.subagent_model),
                window,
                cx,
            ),
            route_compact_input: new_prefilled_input(
                t.ph_route_compact,
                non_empty(&preferences.model_routing.compact_model),
                window,
                cx,
            ),
            route_summary_input: new_prefilled_input(
                t.ph_route_summary,
                non_empty(&preferences.model_routing.summary_model),
                window,
                cx,
            ),
            route_review_input: new_prefilled_input(
                "留空跟随主模型 / Leave blank for active model",
                non_empty(&preferences.model_routing.review_model),
                window,
                cx,
            ),
            route_fallback_input: new_prefilled_input(
                "gpt-5,claude-sonnet-4-5,deepseek-chat",
                fallback_val,
                window,
                cx,
            ),
            audit_filter_input: new_input("搜索工具名 / 命令 / 决策...", window, cx),
            dlp_pattern_input: new_input("Custom secret regex / literal...", window, cx),
            dlp_test_input: new_input("Paste sample text to test DLP...", window, cx),
        });
    }
}

pub struct CodexEcosystemState {
    pub codex_plugins: Option<cnx_runtime::CodexPluginSnapshot>,
    pub codex_plugin_notice: String,
    pub codex_plugin_busy: bool,
    pub codex_ecosystem_refreshing: bool,
    pub has_external_codex_dir: bool,
    pub codex_marketplace_url_input: Entity<InputState>,
    pub codex_shell_env_policy: cnx_runtime::CodexShellEnvPolicy,
    pub codex_shell_env_from_managed: bool,
    pub codex_model_catalog: Vec<cnx_runtime::CodexModelCatalogEntry>,
    pub codex_model_catalog_from_managed: bool,
    pub codex_memory_overview: Option<cnx_runtime::CodexMemoryOverview>,
    pub codex_candidate_homes: Vec<PathBuf>,
    pub codex_profiles: Vec<cnx_runtime::CodexProfileSpec>,
    pub active_codex_profile: Option<String>,
    pub codex_workspace_unimported: usize,
    pub codex_auto_sync_dismissed: bool,
    pub codex_last_fingerprint: u64,
    pub codex_last_sync_at: Option<u64>,
    pub _codex_sync_watcher: Option<Task<()>>,
    pub project_codex_toml_input: Entity<TextareaState>,
    pub project_codex_toml_notice: String,
    pub agents_md_override_mode: bool,
    pub agents_md_editor_input: Entity<TextareaState>,
    pub agents_md_notice: String,
    pub team_config_notice: String,
    pub personality_note_input: Entity<InputState>,
    pub local_llm_providers: Vec<cnx_runtime::DiscoveredLocalProvider>,
    pub local_llm_scanning: bool,
    pub local_llm_notice: String,
    pub cross_import_notice: String,
    pub cross_import_busy: bool,
    pub ide_context: Option<cnx_runtime::IdeContextSnapshot>,
    pub ide_context_attached: bool,
    pub ide_bridge_notice: String,
    pub ide_ext_statuses: Vec<cnx_runtime::IdeExtensionStatus>,
    pub cli_handoff_notice: String,
}

impl StateSlot for CodexEcosystemState {
    const DOMAIN_MASK: u8 = DOMAIN_SETTINGS;
}

impl CodexEcosystemState {
    pub fn new<V: 'static>(
        t: &'static I18nText,
        preferences: &desktop_state::Preferences,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let (codex_shell_env_policy, codex_shell_env_from_managed) = match preferences
            .managed_shell_env_policy
            .as_ref()
        {
            Some(managed_policy) if !managed_policy.is_default() => (managed_policy.clone(), true),
            _ => (cnx_runtime::CodexShellEnvPolicy::default(), false),
        };
        let (codex_model_catalog, codex_model_catalog_from_managed) =
            if !preferences.managed_model_catalog.is_empty() {
                (preferences.managed_model_catalog.clone(), true)
            } else {
                (Vec::new(), false)
            };
        let context_overrides: Vec<(String, usize)> = codex_model_catalog
            .iter()
            .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
            .collect();
        if !context_overrides.is_empty() {
            cnx_runtime::compact::register_model_context_windows(&context_overrides);
        }

        Self {
            codex_plugins: None,
            codex_plugin_notice: String::new(),
            codex_plugin_busy: false,
            codex_ecosystem_refreshing: false,
            has_external_codex_dir: false,
            codex_marketplace_url_input: new_input(t.ph_codex_marketplace_url, window, cx),
            codex_shell_env_policy,
            codex_shell_env_from_managed,
            codex_model_catalog,
            codex_model_catalog_from_managed,
            codex_memory_overview: None,
            codex_candidate_homes: Vec::new(),
            codex_profiles: Vec::new(),
            active_codex_profile: None,
            codex_workspace_unimported: 0,
            codex_auto_sync_dismissed: false,
            codex_last_fingerprint: 0,
            codex_last_sync_at: None,
            _codex_sync_watcher: None,
            project_codex_toml_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(5, 14)
                    .placeholder("model = \"...\"\nreasoning_effort = \"high\"\n")
            }),
            project_codex_toml_notice: String::new(),
            agents_md_override_mode: false,
            agents_md_editor_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(5, 14)
                    .placeholder("# AGENTS.md\n...")
            }),
            agents_md_notice: String::new(),
            team_config_notice: String::new(),
            personality_note_input: new_prefilled_input(
                t.ph_personality_note,
                non_empty(&preferences.custom_personality_note),
                window,
                cx,
            ),
            local_llm_providers: Vec::new(),
            local_llm_scanning: false,
            local_llm_notice: String::new(),
            cross_import_notice: String::new(),
            cross_import_busy: false,
            ide_context: None,
            ide_context_attached: false,
            ide_bridge_notice: String::new(),
            ide_ext_statuses: Vec::new(),
            cli_handoff_notice: String::new(),
        }
    }
}

/// Closes the settings view and restores focus to the active conversation composer via `SettingsHost`.
pub fn dispatch_close_settings(
    show_settings: &mut bool,
    settings_saved: &mut bool,
    host: &mut dyn SettingsHost,
) {
    *show_settings = false;
    *settings_saved = false;
    host.close_settings_and_focus_composer();
    host.bump_epochs(DOMAIN_SETTINGS | DOMAIN_COMPOSER);
}

/// Switches the active settings section, updates persisted preferences, and emits `DOMAIN_SETTINGS`.
pub fn dispatch_select_settings_section(
    active_section: &mut SettingsSection,
    settings_error: &mut String,
    settings_saved: &mut bool,
    preferences: &mut desktop_state::Preferences,
    section: SettingsSection,
    host: &mut dyn SettingsHost,
) {
    *active_section = section;
    preferences.settings_section = Some(section.key().into());
    settings_error.clear();
    *settings_saved = false;
    host.persist_active_session();
    host.bump_epochs(DOMAIN_SETTINGS);
}

/// Switches between Essential and Expert settings visibility modes via `SettingsHost`.
pub fn dispatch_set_expert_mode(
    preferences: &mut desktop_state::Preferences,
    expert_mode: bool,
    host: &mut dyn SettingsHost,
) {
    preferences.settings_expert_mode = expert_mode;
    host.persist_active_session();
    host.bump_epochs(DOMAIN_SETTINGS);
}

/// Navigates to a bilingual search hit destination (section, sub-tab, and expanded card) via `SettingsHost`.
#[allow(clippy::too_many_arguments)]
pub fn dispatch_jump_to_search_entry(
    active_section: &mut SettingsSection,
    extensions_tab: &mut usize,
    usage_tab: &mut usize,
    expanded_cards: &mut HashSet<&'static str>,
    settings_error: &mut String,
    preferences: &mut desktop_state::Preferences,
    entry: &'static SettingsSearchEntry,
    host: &mut dyn SettingsHost,
) {
    *active_section = entry.target_section;
    preferences.settings_section = Some(entry.target_section.key().into());
    if let Some(ext_tab) = entry.extensions_tab {
        *extensions_tab = ext_tab;
    }
    if let Some(u_tab) = entry.usage_tab {
        *usage_tab = u_tab;
    }
    if let Some(card_id) = entry.expand_card_id {
        expanded_cards.insert(card_id);
    }
    settings_error.clear();
    host.persist_active_session();
    host.bump_epochs(DOMAIN_SETTINGS);
}

/// Requests an asynchronous MCP server reconnect (single server or full pool) via `SettingsHost`.
pub fn dispatch_reload_mcp_server(
    mcp_notice: &mut String,
    server_id: Option<String>,
    host: &mut dyn SettingsHost,
) {
    let is_zh = host.shell().chinese;
    match server_id {
        Some(id) => {
            *mcp_notice = if is_zh {
                format!("正在重新连接 MCP 服务器 `{id}`...")
            } else {
                format!("Reconnecting MCP server `{id}`...")
            };
            host.reload_mcp_server(id);
        }
        None => {
            *mcp_notice = if is_zh {
                "正在重新加载全部已启用 MCP 服务器...".into()
            } else {
                "Reloading all enabled MCP servers...".into()
            };
            host.reload_mcp_servers();
        }
    }
    host.bump_epochs(DOMAIN_SETTINGS | DOMAIN_COMPOSER);
}

#[cfg(test)]
mod tests {
    use super::{
        dispatch_close_settings, dispatch_jump_to_search_entry, dispatch_reload_mcp_server,
        dispatch_select_settings_section, dispatch_set_expert_mode, AgentConfigState,
        CodexEcosystemState, CodexImportState, McpUiState, PolicyHooksState, ProviderUiState,
        SettingsUiState, SyncRemoteState,
    };
    use crate::navigation::SettingsSection;
    use crate::search_index::filter_settings_search;
    use cnx_app::desktop_state;
    use cnx_desktop_kernel::{
        DesktopHost, HostEffectSink, KernelEffect, SettingsHost, ShellSnapshot, StateSlot,
        DOMAIN_COMPOSER, DOMAIN_SETTINGS,
    };
    use std::collections::HashSet;

    struct MockSettingsHost {
        shell: ShellSnapshot,
        effects: Vec<KernelEffect>,
    }

    impl HostEffectSink for MockSettingsHost {
        fn emit(&mut self, effect: KernelEffect) {
            self.effects.push(effect);
        }
    }

    impl DesktopHost for MockSettingsHost {
        fn shell(&self) -> &ShellSnapshot {
            &self.shell
        }
    }

    impl SettingsHost for MockSettingsHost {}

    #[test]
    fn all_eight_settings_state_slots_bind_to_domain_settings() {
        assert_eq!(SettingsUiState::DOMAIN_MASK, DOMAIN_SETTINGS);
        assert_eq!(ProviderUiState::DOMAIN_MASK, DOMAIN_SETTINGS);
        assert_eq!(AgentConfigState::DOMAIN_MASK, DOMAIN_SETTINGS);
        assert_eq!(CodexImportState::DOMAIN_MASK, DOMAIN_SETTINGS);
        assert_eq!(SyncRemoteState::DOMAIN_MASK, DOMAIN_SETTINGS);
        assert_eq!(McpUiState::DOMAIN_MASK, DOMAIN_SETTINGS);
        assert_eq!(PolicyHooksState::DOMAIN_MASK, DOMAIN_SETTINGS);
        assert_eq!(CodexEcosystemState::DOMAIN_MASK, DOMAIN_SETTINGS);
    }

    #[test]
    fn settings_host_dispatchers_manage_navigation_search_jumps_close_and_mcp_reload() {
        let mut host = MockSettingsHost {
            shell: ShellSnapshot {
                chinese: false,
                ..ShellSnapshot::default()
            },
            effects: Vec::new(),
        };
        let mut prefs = desktop_state::Preferences::default();
        let mut show_settings = true;
        let mut settings_saved = true;
        let mut active_section = SettingsSection::General;
        let mut extensions_tab = 0usize;
        let mut usage_tab = 0usize;
        let mut expanded_cards: HashSet<&'static str> = HashSet::new();
        let mut settings_error = "stale error".to_string();

        dispatch_select_settings_section(
            &mut active_section,
            &mut settings_error,
            &mut settings_saved,
            &mut prefs,
            SettingsSection::Providers,
            &mut host,
        );
        assert_eq!(active_section, SettingsSection::Providers);
        assert_eq!(prefs.settings_section.as_deref(), Some("providers"));
        assert!(settings_error.is_empty());
        assert!(!settings_saved);
        assert_eq!(
            host.effects,
            vec![
                KernelEffect::PersistActiveSession,
                KernelEffect::BumpEpochs(DOMAIN_SETTINGS),
            ]
        );

        host.effects.clear();
        dispatch_set_expert_mode(&mut prefs, true, &mut host);
        assert!(prefs.settings_expert_mode);
        assert_eq!(
            host.effects,
            vec![
                KernelEffect::PersistActiveSession,
                KernelEffect::BumpEpochs(DOMAIN_SETTINGS),
            ]
        );

        host.effects.clear();
        let hook_entry = filter_settings_search("sha256 hook")[0];
        settings_error = "old".into();
        dispatch_jump_to_search_entry(
            &mut active_section,
            &mut extensions_tab,
            &mut usage_tab,
            &mut expanded_cards,
            &mut settings_error,
            &mut prefs,
            hook_entry,
            &mut host,
        );
        assert_eq!(active_section, SettingsSection::AgentCapabilities);
        assert_eq!(extensions_tab, 1);
        assert!(expanded_cards.contains("hooks-card"));
        assert!(settings_error.is_empty());

        host.effects.clear();
        let mut mcp_ui = McpUiState::new();
        dispatch_reload_mcp_server(&mut mcp_ui.mcp_notice, Some("fs-mcp".into()), &mut host);
        assert!(mcp_ui.mcp_notice.contains("fs-mcp"));
        assert_eq!(
            host.effects,
            vec![
                KernelEffect::ReloadMcpServers {
                    server_id: Some("fs-mcp".into())
                },
                KernelEffect::BumpEpochs(DOMAIN_SETTINGS | DOMAIN_COMPOSER),
            ]
        );

        host.effects.clear();
        settings_saved = true;
        dispatch_close_settings(&mut show_settings, &mut settings_saved, &mut host);
        assert!(!show_settings);
        assert!(!settings_saved);
        assert_eq!(
            host.effects,
            vec![
                KernelEffect::CloseSettingsAndFocusComposer,
                KernelEffect::BumpEpochs(DOMAIN_SETTINGS | DOMAIN_COMPOSER),
            ]
        );
    }
}
