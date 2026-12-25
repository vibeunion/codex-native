//! Pure-GPUI desktop settings sub-crate: navigation taxonomy, motion controls,
//! bilingual global search index, typed `DOMAIN_SETTINGS` state slots, `SettingsHost`
//! dispatchers, and `DOMAIN_SETTINGS`-gated `SettingsPaneView`.

pub mod buttons;
pub mod command_motion;
pub mod field_motion;
pub mod navigation;
pub mod pane_view;
pub mod search_index;
pub mod select_motion;
pub mod state;

pub use buttons::{
    api_key_visibility_button, back_button, nav_button, nav_content, save_button, secondary_button,
    section_button,
};
pub use command_motion::{
    card, chip_button, collapsible_card, interface_font_frame, interface_font_input,
    interface_font_unit, labeled_input, provider_field, provider_field_label,
    setting_control_frame, setting_row, setting_row_frame, settings_caption, settings_frame,
    settings_group_label, settings_input, settings_save_feedback, settings_save_row,
    settings_section_header, settings_segmented_tabs, settings_select, settings_text_field,
    settings_title, shortcut_key_group, shortcut_keycap, shortcut_row_frame, usage_strip,
    CommandKind, SettingsCommand, SettingsSwitch, INTERFACE_FONT_FIELD_HEIGHT,
    INTERFACE_FONT_FIELD_WIDTH,
};
pub use field_motion::SettingsField;
pub use navigation::{
    auth_provider_index, auth_provider_labels, engine_index, engine_labels,
    engine_switch_available, local_usage, oauth_only_provider_labels, provider_display_name,
    section_from_key, session_tool_calls, settings_compact_rail_width, settings_nav_groups,
    settings_uses_stacked_top_rail, theme_index, theme_labels, LocalUsage, ModelStatusFilter,
    ProviderNavSelection, SettingsSection, Shortcut, ACCOUNT_OAUTH_LABEL,
};
pub use pane_view::{SettingsChromeSnapshot, SettingsPaneHost, SettingsPaneView};
pub use search_index::{
    filter_settings_search, section_search_match_counts, visible_settings_nav_section_keys,
    visible_settings_nav_sections, SettingsSearchEntry, SETTINGS_SEARCH_CATALOG,
};
pub use select_motion::{settings_choices, SettingsChoice, SettingsChoices, SettingsSelect};
pub use state::{
    dispatch_close_settings, dispatch_jump_to_search_entry, dispatch_reload_mcp_server,
    dispatch_select_settings_section, dispatch_set_expert_mode, AgentConfigState,
    CodexEcosystemState, CodexImportState, McpUiInputs, McpUiState, PolicyHooksInputs,
    PolicyHooksState, ProviderUiState, SettingsUiState, SyncRemoteInputs, SyncRemoteState,
};
