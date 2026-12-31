use super::*;
#[allow(unused_imports)]
use crate::ui_primitives::compact_token_count;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input;
#[allow(unused_imports)]
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::select::Select;
use gpui_kit::prelude::FluentBuilder;

mod activity;
mod agentconfig;
mod capabilities;
mod deployment;
mod general;
mod integrations;
mod providers;
mod remote_card;
mod usage_dashboard;

#[allow(unused_imports)]
pub(crate) use cnx_desktop_settings::{
    api_key_visibility_button, auth_provider_index, auth_provider_labels,
    back_button as settings_back_button, card, chip_button, collapsible_card, engine_index,
    engine_labels, engine_switch_available, filter_settings_search, interface_font_frame,
    interface_font_input, interface_font_unit, labeled_input, local_usage,
    nav_button as settings_nav_button, nav_content as settings_nav_content,
    oauth_only_provider_labels, provider_display_name, provider_field, provider_field_label,
    save_button as settings_save_button, secondary_button as settings_secondary_button,
    section_button as settings_section_button, section_from_key, section_search_match_counts,
    session_tool_calls, setting_control_frame, setting_row, setting_row_frame, settings_caption,
    settings_choices, settings_compact_rail_width, settings_frame, settings_group_label,
    settings_input, settings_nav_groups, settings_save_feedback, settings_save_row,
    settings_section_header, settings_segmented_tabs, settings_select, settings_text_field,
    settings_title, settings_uses_stacked_top_rail, shortcut_key_group, shortcut_keycap,
    shortcut_row_frame, theme_index, theme_labels, usage_strip, CommandKind, LocalUsage,
    ModelStatusFilter, ProviderNavSelection, SettingsChoices, SettingsCommand, SettingsField,
    SettingsSearchEntry, SettingsSection as Section, SettingsSelect, SettingsSwitch, Shortcut,
    ACCOUNT_OAUTH_LABEL, INTERFACE_FONT_FIELD_HEIGHT, INTERFACE_FONT_FIELD_WIDTH,
    SETTINGS_SEARCH_CATALOG,
};

impl PiDesktopApp {
    pub(crate) fn settings_field(
        &self,
        input: &Entity<InputState>,
        c: &ThemeColors,
    ) -> SettingsField {
        settings_text_field(
            input,
            self.ui_text(13.5),
            c,
            self.preferences.reduced_motion,
        )
    }

    pub(crate) fn render_settings_section_content(
        &self,
        section: Section,
        narrow: bool,
        window: &Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let master_narrow =
            narrow || crate::window_geometry::effective_viewport_size(window).width < px(860.);
        match section {
            Section::General => self.general_settings(c, cx),
            Section::Appearance => self.appearance_settings(c, cx),
            Section::Providers => self.provider_settings_v2(master_narrow, c, cx),
            Section::AgentConfig => self.advanced_and_sync_settings(c, cx),
            Section::Shortcuts => self.shortcut_settings(window, c, cx),
            Section::AgentCapabilities => self.agent_capabilities_settings(master_narrow, c, cx),
            Section::Memory => self.memory_and_migration_settings(c, cx),
            Section::Subagents => self.subagents_settings(narrow, c, cx),
            Section::Skills => self.skills_settings(c, cx),
            Section::Activity => self.activity_settings(c, cx),
        }
    }

    pub(crate) fn active_settings_search_hit_count(&self, cx: &App) -> usize {
        self.settings_ui.active_search_hit_count(cx)
    }

    pub(crate) fn visible_settings_nav_section_keys(&self, cx: &App) -> Vec<&'static str> {
        self.settings_ui
            .visible_nav_section_keys(self.preferences.settings_expert_mode, cx)
    }

    fn toggle_settings_card(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.settings_ui.toggle_expanded_card(id);
        self.notify_settings(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::activity::suggest_approval_prefix_from_audit;

    #[test]
    fn suggest_approval_prefix_extracts_safe_prefixes_and_blocks_destructive_cmds() {
        let make = |tool: &str, args: &str| cnx_runtime::AuditLogEntry {
            timestamp: 0,
            session_id: String::new(),
            workspace: String::new(),
            tool_name: tool.into(),
            args_summary: args.into(),
            decision: "allow".into(),
            sandbox_mode: "workspace-write".into(),
            model: "test".into(),
            duration_ms: 12,
            is_error: false,
        };
        assert_eq!(
            suggest_approval_prefix_from_audit(&make(
                "bash",
                r#"{"command":"cargo test -p cnx-app"}"#
            )),
            Some("cargo test".to_string())
        );
        assert_eq!(
            suggest_approval_prefix_from_audit(&make("shell", "git status && echo ok")),
            Some("git status".to_string())
        );
        assert_eq!(
            suggest_approval_prefix_from_audit(&make("bash", r#"{"command":"rm -rf /tmp/foo"}"#)),
            None
        );
        assert_eq!(
            suggest_approval_prefix_from_audit(&make("bash", r#"{"command":"git push --force"}"#)),
            None
        );
        assert_eq!(
            suggest_approval_prefix_from_audit(&make("read", "src/main.rs")),
            None
        );
    }
}
