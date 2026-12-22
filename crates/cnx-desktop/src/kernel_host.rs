//! Stage 0–5 bridge between `cnx-desktop` (`PiDesktopApp`) and `cnx-desktop-kernel` / L2 UI sub-crates.
//!
//! Keeps `Entity<ShellKernel>` synchronized with the active shell state, provides a
//! zero-allocation `SplitDesktopHost` adapter for disjoint `&mut StateSlot` + `&mut dyn DesktopHost`
//! borrows, and flushes buffered `KernelEffect` commands atomically on the main UI thread.

use super::*;
use cnx_desktop_kernel::{
    DesktopHost, ExtensionStateSlots, HostEffectSink, KernelEffect, ReviewHost, SettingsHost,
    ShellKernel, ShellSnapshot, StateSlot, TerminalHost, WorkflowsHost, WorkspaceToolsHost,
};

pub(crate) struct KernelBridgeState {
    pub(crate) shell_kernel: Entity<ShellKernel>,
    pub(crate) ext_slots: ExtensionStateSlots,
    pub(crate) pending_effects: Vec<KernelEffect>,
}

impl KernelBridgeState {
    pub(crate) fn new(initial: ShellSnapshot, cx: &mut Context<PiDesktopApp>) -> Self {
        let shell_kernel = cx.new(|_| ShellKernel::new(initial));
        Self {
            shell_kernel,
            ext_slots: ExtensionStateSlots::new(),
            pending_effects: Vec::new(),
        }
    }
}

/// Zero-allocation stack adapter projecting a read-only `ShellSnapshot` and mutable effect outbox
/// as a narrow `DesktopHost` / `TerminalHost` / `SettingsHost` / `WorkspaceToolsHost` so domain
/// slots can mutate concurrently without aliasing `&mut PiDesktopApp`.
pub(crate) struct SplitDesktopHost<'a> {
    snapshot: &'a ShellSnapshot,
    effects: &'a mut Vec<KernelEffect>,
}

impl<'a> SplitDesktopHost<'a> {
    pub(crate) fn new(snapshot: &'a ShellSnapshot, effects: &'a mut Vec<KernelEffect>) -> Self {
        Self { snapshot, effects }
    }
}

impl HostEffectSink for SplitDesktopHost<'_> {
    fn emit(&mut self, effect: KernelEffect) {
        self.effects.push(effect);
    }
}

impl DesktopHost for SplitDesktopHost<'_> {
    fn shell(&self) -> &ShellSnapshot {
        self.snapshot
    }
}

impl TerminalHost for SplitDesktopHost<'_> {}
impl SettingsHost for SplitDesktopHost<'_> {}
impl ReviewHost for SplitDesktopHost<'_> {}
impl WorkspaceToolsHost for SplitDesktopHost<'_> {}
impl WorkflowsHost for SplitDesktopHost<'_> {}

impl PiDesktopApp {
    pub(crate) fn build_shell_snapshot(&self, is_dark: bool) -> ShellSnapshot {
        ShellSnapshot {
            workspace_dir: self.active_workspace_dir(),
            package_scope: self.session.package_scope.clone(),
            active_session_id: self.session.id.clone(),
            chinese: self.language == Language::Chinese,
            theme_preference: self.theme_preference,
            dark_mode: is_dark,
            interface_font_px: self.preferences.ui_font_size_px,
            code_font_px: self.preferences.code_font_size_px,
            terminal_font_px: self.preferences.terminal_font_size_px,
            reduced_motion: self.preferences.reduced_motion,
            is_executing: self.is_executing,
            epochs: self.sub_views.epochs.get(),
        }
    }

    pub(crate) fn sync_shell_kernel(&self, cx: &mut Context<Self>) {
        let is_dark = Theme::global(cx).is_dark();
        let next = self.build_shell_snapshot(is_dark);
        self.kernel_bridge.shell_kernel.update(cx, |kernel, cx| {
            let _ = kernel.sync(next, cx);
        });
    }

    #[allow(dead_code)]
    pub(crate) fn shell_kernel(&self) -> &Entity<ShellKernel> {
        &self.kernel_bridge.shell_kernel
    }

    #[allow(dead_code)]
    pub(crate) fn enqueue_kernel_effect(&mut self, effect: KernelEffect) {
        self.kernel_bridge.pending_effects.push(effect);
    }

    /// Leases a typed `StateSlot` from `ext_slots` alongside a narrow `&mut dyn DesktopHost`
    /// and flushes any buffered `KernelEffect` commands once the closure completes.
    #[allow(dead_code)]
    pub(crate) fn lease_extension_slot_with_host<S: StateSlot, R>(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut S, &mut dyn DesktopHost) -> R,
    ) -> Option<R> {
        let snapshot = self.build_shell_snapshot(Theme::global(cx).is_dark());
        let KernelBridgeState {
            ext_slots,
            pending_effects,
            ..
        } = &mut self.kernel_bridge;
        let out = ext_slots.lease::<S, R>(|slot_state, _remaining_slots| {
            let mut host = SplitDesktopHost::new(&snapshot, pending_effects);
            f(slot_state, &mut host)
        });
        if !self.kernel_bridge.pending_effects.is_empty() {
            self.flush_kernel_effects(window, cx);
        }
        out
    }

    /// Projects `TerminalUiState` and `PtyManager` alongside a narrow `&mut dyn TerminalHost`
    /// and flushes any buffered `KernelEffect` commands once the closure completes.
    pub(crate) fn with_terminal_host<R>(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        f: impl FnOnce(
            &mut app_state::TerminalUiState,
            &mut pty_terminal::PtyManager,
            &mut dyn TerminalHost,
        ) -> R,
    ) -> R {
        let snapshot = self.build_shell_snapshot(Theme::global(cx).is_dark());
        let out = {
            let mut host =
                SplitDesktopHost::new(&snapshot, &mut self.kernel_bridge.pending_effects);
            f(&mut self.terminal_ui, &mut self.pty_manager, &mut host)
        };
        if !self.kernel_bridge.pending_effects.is_empty() {
            self.flush_kernel_effects(window, cx);
        }
        out
    }

    /// Projects `SettingsUiState`, `Preferences`, and `McpUiState` alongside a narrow
    /// `&mut dyn SettingsHost` and flushes any buffered `KernelEffect` commands atomically.
    pub(crate) fn with_settings_host<R>(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        f: impl FnOnce(
            &mut ui_state::SettingsUiState,
            &mut desktop_state::Preferences,
            &mut app_state::McpUiState,
            &mut dyn SettingsHost,
        ) -> R,
    ) -> R {
        let snapshot = self.build_shell_snapshot(Theme::global(cx).is_dark());
        let out = {
            let mut host =
                SplitDesktopHost::new(&snapshot, &mut self.kernel_bridge.pending_effects);
            f(
                &mut self.settings_ui,
                &mut self.preferences,
                &mut self.mcp_ui,
                &mut host,
            )
        };
        if !self.kernel_bridge.pending_effects.is_empty() {
            self.flush_kernel_effects(window, cx);
        }
        out
    }

    /// Projects `ReviewState`, `ReviewUiState`, and `GitHubState` alongside a narrow
    /// `&mut dyn ReviewHost` and flushes any buffered `KernelEffect` commands atomically.
    pub(crate) fn with_review_host<R>(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        f: impl FnOnce(
            &mut review::ReviewState,
            &mut app_state::ReviewUiState,
            &mut app_state::GitHubState,
            &mut dyn ReviewHost,
        ) -> R,
    ) -> R {
        let snapshot = self.build_shell_snapshot(Theme::global(cx).is_dark());
        let out = {
            let mut host =
                SplitDesktopHost::new(&snapshot, &mut self.kernel_bridge.pending_effects);
            f(
                &mut self.review,
                &mut self.review_ui,
                &mut self.gh,
                &mut host,
            )
        };
        if !self.kernel_bridge.pending_effects.is_empty() {
            self.flush_kernel_effects(window, cx);
        }
        out
    }

    /// Projects `FileDevToolsState`, `WorkspaceOpsState`, and `DevPreviewState` alongside a
    /// narrow `&mut dyn WorkspaceToolsHost` and flushes any buffered `KernelEffect` commands.
    #[allow(dead_code)]
    pub(crate) fn with_workspace_tools_host<R>(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        f: impl FnOnce(
            &mut app_state::FileDevToolsState,
            &mut app_state::WorkspaceOpsState,
            &mut app_state::DevPreviewState,
            &mut dyn WorkspaceToolsHost,
        ) -> R,
    ) -> R {
        let snapshot = self.build_shell_snapshot(Theme::global(cx).is_dark());
        let out = {
            let mut host =
                SplitDesktopHost::new(&snapshot, &mut self.kernel_bridge.pending_effects);
            f(
                &mut self.dev_tools,
                &mut self.ws_ops,
                &mut self.dev_preview,
                &mut host,
            )
        };
        if !self.kernel_bridge.pending_effects.is_empty() {
            self.flush_kernel_effects(window, cx);
        }
        out
    }

    /// Projects `AutomationState` and `SkillPromptState` alongside a narrow `&mut dyn WorkflowsHost`
    /// and flushes any buffered `KernelEffect` commands atomically.
    #[allow(dead_code)]
    pub(crate) fn with_workflows_host<R>(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        f: impl FnOnce(
            &mut app_state::AutomationState,
            &mut app_state::SkillPromptState,
            &mut dyn WorkflowsHost,
        ) -> R,
    ) -> R {
        let snapshot = self.build_shell_snapshot(Theme::global(cx).is_dark());
        let out = {
            let mut host =
                SplitDesktopHost::new(&snapshot, &mut self.kernel_bridge.pending_effects);
            f(&mut self.auto_state, &mut self.skill_prompt, &mut host)
        };
        if !self.kernel_bridge.pending_effects.is_empty() {
            self.flush_kernel_effects(window, cx);
        }
        out
    }

    pub(crate) fn flush_kernel_effects(
        &mut self,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self.kernel_bridge.pending_effects.is_empty() {
            return;
        }
        let effects = std::mem::take(&mut self.kernel_bridge.pending_effects);
        let mut epoch_mask = 0u8;
        let mut notify_root_layout = false;
        for effect in effects {
            match effect {
                KernelEffect::BumpEpochs(mask) => {
                    epoch_mask |= mask;
                }
                KernelEffect::PushToast {
                    kind,
                    title,
                    detail,
                } => {
                    self.push_toast(kind, title, detail, cx);
                }
                KernelEffect::AttachQuoteChip(chip) => {
                    self.attach_quote_chip(
                        chip.kind,
                        chip.label,
                        chip.origin,
                        chip.line_range,
                        chip.body,
                        window.as_deref_mut(),
                        cx,
                    );
                }
                KernelEffect::AttachFileLocation { rel_path, line } => {
                    let entry = match line {
                        Some(ln) if ln > 0 => format!("{rel_path}:{ln}"),
                        _ => rel_path,
                    };
                    let files = self
                        .draft_state
                        .draft_files
                        .entry(self.session.id.clone())
                        .or_default();
                    if !files.contains(&entry) {
                        files.push(entry);
                    }
                    epoch_mask |= cnx_desktop_kernel::DOMAIN_COMPOSER;
                }
                KernelEffect::StageComposerDraft {
                    text,
                    focus_composer,
                } => {
                    self.draft_state
                        .drafts
                        .insert(self.session.id.clone(), text.clone());
                    if let Some(win) = window.as_deref_mut() {
                        self.input_state.update(cx, |inp, cx| {
                            inp.set_value(text, win, cx);
                        });
                        if focus_composer {
                            self.focus_composer(win, cx);
                        }
                    }
                    epoch_mask |= cnx_desktop_kernel::DOMAIN_COMPOSER;
                }
                KernelEffect::SubmitPrompt {
                    prompt,
                    focus_composer,
                } => {
                    if focus_composer {
                        if let Some(win) = window.as_deref_mut() {
                            self.focus_composer(win, cx);
                        }
                    }
                    self.submit_prompt(prompt, cx);
                }
                KernelEffect::OpenWorkspaceFile { rel_path, line } => {
                    self.open_file_preview_with_line(rel_path, line, cx);
                }
                KernelEffect::FocusComposer => {
                    if let Some(win) = window.as_deref_mut() {
                        self.focus_composer(win, cx);
                    }
                }
                KernelEffect::CloseSettingsAndFocusComposer => {
                    self.settings_ui.show_settings = false;
                    if let Some(win) = window.as_deref_mut() {
                        self.focus_composer(win, cx);
                    }
                    epoch_mask |=
                        cnx_desktop_kernel::DOMAIN_SETTINGS | cnx_desktop_kernel::DOMAIN_COMPOSER;
                    notify_root_layout = true;
                }
                KernelEffect::ReloadMcpServers { server_id } => {
                    match server_id {
                        Some(id) => self.restart_mcp_server_inner(&id, cx),
                        None => {
                            let presets: Vec<_> = self
                                .preferences
                                .mcp_servers
                                .iter()
                                .filter(|s| s.enabled)
                                .cloned()
                                .collect();
                            for cfg in presets {
                                self.mcp_manager.disconnect_server(&cfg.id);
                                self.mount_mcp_preset(cfg, cx);
                            }
                        }
                    }
                    *self.caches.workspace_mcp_scan_cache.borrow_mut() = None;
                    epoch_mask |=
                        cnx_desktop_kernel::DOMAIN_SETTINGS | cnx_desktop_kernel::DOMAIN_COMPOSER;
                }
                KernelEffect::RecordRecentPr {
                    repo_slug,
                    pr_number,
                } => {
                    if let Some(pr) = self
                        .gh
                        .gh_prs
                        .iter()
                        .chain(self.gh.gh_review_requested_prs.iter())
                        .chain(self.gh.gitlab_mrs.iter())
                        .find(|p| p.number == pr_number)
                    {
                        desktop_state::record_recent_reviewed_pr(
                            &mut self.preferences.recent_reviewed_prs,
                            desktop_state::RecentReviewedPr {
                                workspace_key: repo_slug,
                                number: pr.number,
                                title: pr.title.clone(),
                                head_ref: pr.head_ref.clone(),
                                base_ref: pr.base_ref.clone(),
                                url: pr.url.clone(),
                                visited_at: desktop_state::now(),
                            },
                        );
                    }
                }
                KernelEffect::PersistPreferences => {
                    self.schedule_save(cx);
                }
                KernelEffect::PersistActiveSession => {
                    self.persist_active_session();
                }
            }
        }
        if epoch_mask != 0 {
            self.notify_domains(epoch_mask, cx);
        } else {
            self.sync_shell_kernel(cx);
        }
        if notify_root_layout {
            cx.notify();
        }
    }
}

impl cnx_desktop_terminal::TerminalDrawerHost for PiDesktopApp {
    fn terminal_epoch_gate(&self) -> (bool, cnx_desktop_kernel::DomainRenderEpochs) {
        (
            self.sub_views.domain_gate_active.get(),
            self.sub_views.epochs.get(),
        )
    }

    fn record_terminal_wake_decision(&self, woke: bool) {
        self.caches
            .frame_telemetry
            .borrow_mut()
            .record_wake_decision(crate::frame_telemetry::SubViewKind::TerminalDrawer, woke);
    }

    fn record_terminal_render_sample(&self, elapsed: std::time::Duration, now: std::time::Instant) {
        self.caches
            .frame_telemetry
            .borrow_mut()
            .record_sub_view_render(
                crate::frame_telemetry::SubViewKind::TerminalDrawer,
                elapsed,
                now,
            );
    }

    fn terminal_drawer_layout(&self) -> (bool, u16) {
        (
            self.terminal_ui.terminal_detached,
            self.preferences.terminal_height_px,
        )
    }

    fn render_terminal_drawer_frame(
        &mut self,
        colors: &ThemeColors,
        fixed_height: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_terminal_workspaces(cx);
        if self.dev_preview.agent_proc_expanded_id.is_some() {
            self.ensure_dev_preview_inputs(window, cx);
        }
        self.terminal_drawer_surface(colors, fixed_height, cx)
    }
}

impl cnx_desktop_settings::SettingsPaneHost for PiDesktopApp {
    fn settings_epoch_gate(&self) -> (bool, cnx_desktop_kernel::DomainRenderEpochs) {
        (
            self.sub_views.domain_gate_active.get(),
            self.sub_views.epochs.get(),
        )
    }

    fn record_settings_wake_decision(&self, woke: bool) {
        self.caches
            .frame_telemetry
            .borrow_mut()
            .record_wake_decision(crate::frame_telemetry::SubViewKind::SettingsPane, woke);
    }

    fn record_settings_render_sample(&self, elapsed: std::time::Duration, now: std::time::Instant) {
        self.caches
            .frame_telemetry
            .borrow_mut()
            .record_sub_view_render(
                crate::frame_telemetry::SubViewKind::SettingsPane,
                elapsed,
                now,
            );
    }

    fn prepare_settings_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_sync_remote_inputs(window, cx);
        self.ensure_policy_hooks_inputs(window, cx);
        self.ensure_mcp_ui_inputs(window, cx);
        self.ensure_skill_prompt_inputs(window, cx);
    }

    fn settings_chrome_snapshot(&self, cx: &App) -> cnx_desktop_settings::SettingsChromeSnapshot {
        cnx_desktop_settings::SettingsChromeSnapshot {
            active_section: self.settings_ui.settings_section,
            search_query: self
                .settings_ui
                .settings_search_input
                .read(cx)
                .value()
                .to_string(),
            search_input: self.settings_ui.settings_search_input.clone(),
            expert_mode: self.preferences.settings_expert_mode,
            reduced_motion: self.preferences.reduced_motion,
            settings_error: self.settings_ui.settings_error.clone(),
            save_failed: !self.persistence.storage_error.is_empty()
                || self.persistence.storage_read_failed,
            app_version: env!("CARGO_PKG_VERSION"),
        }
    }

    fn close_settings_via_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_settings_host(Some(window), cx, |settings_ui, _, _, host| {
            cnx_desktop_settings::dispatch_close_settings(
                &mut settings_ui.show_settings,
                &mut settings_ui.settings_saved,
                host,
            );
        });
    }

    fn set_expert_mode_via_host(&mut self, expert_mode: bool, cx: &mut Context<Self>) {
        self.with_settings_host(None, cx, |_, prefs, _, host| {
            cnx_desktop_settings::dispatch_set_expert_mode(prefs, expert_mode, host);
        });
    }

    fn select_settings_section_via_host(
        &mut self,
        section: cnx_desktop_settings::SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .settings_ui
            .settings_search_input
            .read(cx)
            .value()
            .is_empty()
        {
            let inp = self.settings_ui.settings_search_input.clone();
            inp.update(cx, |i, cx| i.clean(window, cx));
        }
        self.with_settings_host(Some(window), cx, |settings_ui, prefs, _, host| {
            cnx_desktop_settings::dispatch_select_settings_section(
                &mut settings_ui.settings_section,
                &mut settings_ui.settings_error,
                &mut settings_ui.settings_saved,
                prefs,
                section,
                host,
            );
        });
    }

    fn clear_settings_search_via_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inp = self.settings_ui.settings_search_input.clone();
        inp.update(cx, |i, cx| i.clean(window, cx));
        self.notify_settings(cx);
    }

    fn jump_to_search_entry_via_host(
        &mut self,
        entry: &'static cnx_desktop_settings::SettingsSearchEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inp = self.settings_ui.settings_search_input.clone();
        inp.update(cx, |i, cx| i.clean(window, cx));
        self.with_settings_host(Some(window), cx, |settings_ui, prefs, _, host| {
            cnx_desktop_settings::dispatch_jump_to_search_entry(
                &mut settings_ui.settings_section,
                &mut settings_ui.extensions_tab,
                &mut settings_ui.usage_tab,
                &mut settings_ui.settings_expanded_cards,
                &mut settings_ui.settings_error,
                prefs,
                entry,
                host,
            );
        });
    }

    fn render_window_caption_controls(&self, window: &Window, colors: &ThemeColors) -> AnyElement {
        self.window_caption_controls(window, colors)
    }

    fn render_settings_section_body(
        &mut self,
        section: cnx_desktop_settings::SettingsSection,
        narrow: bool,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_settings_section_content(section, narrow, window, colors, cx)
    }
}

impl cnx_desktop_review::ReviewPaneHost for PiDesktopApp {
    fn review_epoch_gate(&self) -> (bool, cnx_desktop_kernel::DomainRenderEpochs) {
        (
            self.sub_views.domain_gate_active.get(),
            self.sub_views.epochs.get(),
        )
    }

    fn record_review_wake_decision(&self, woke: bool) {
        self.caches
            .frame_telemetry
            .borrow_mut()
            .record_wake_decision(crate::frame_telemetry::SubViewKind::ReviewPane, woke);
    }

    fn record_review_render_sample(&self, elapsed: std::time::Duration, now: std::time::Instant) {
        self.caches
            .frame_telemetry
            .borrow_mut()
            .record_sub_view_render(
                crate::frame_telemetry::SubViewKind::ReviewPane,
                elapsed,
                now,
            );
    }

    fn prepare_review_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.overlay_ui.right_panel_tab {
            RightPanelTab::GitHub => self.ensure_github_inputs(window, cx),
            RightPanelTab::Preview => self.ensure_dev_preview_inputs(window, cx),
            _ => {}
        }
    }

    fn render_review_pane_frame(
        &mut self,
        colors: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.review_view_with_window(Some(window), colors, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::SplitDesktopHost;
    use cnx_desktop_kernel::{
        DesktopHost, ExtensionStateSlots, HostEffectSink, KernelEffect, ShellSnapshot, StateSlot,
        WorkspaceToolsHost, DOMAIN_COMPOSER, DOMAIN_REVIEW, DOMAIN_SETTINGS, DOMAIN_TERMINAL,
    };
    use std::path::PathBuf;

    struct SamplePluginSlot {
        counter: usize,
    }

    impl StateSlot for SamplePluginSlot {
        const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
    }

    #[test]
    fn split_desktop_host_allows_concurrent_slot_mutation_and_effect_buffering() {
        let snap = ShellSnapshot {
            workspace_dir: PathBuf::from("/tmp/codex-native-kernel"),
            active_session_id: "sess-1".into(),
            chinese: true,
            ..ShellSnapshot::default()
        };
        let mut slots = ExtensionStateSlots::new();
        slots.insert(SamplePluginSlot { counter: 1 });
        let mut effects = Vec::new();

        let next_val = slots
            .lease::<SamplePluginSlot, _>(|slot, _| {
                slot.counter += 4;
                let mut host = SplitDesktopHost::new(&snap, &mut effects);
                assert_eq!(
                    host.active_workspace(),
                    std::path::Path::new("/tmp/codex-native-kernel")
                );
                host.bump_epochs(SamplePluginSlot::DOMAIN_MASK | DOMAIN_COMPOSER);
                host.attach_dom_source_location("crates/cnx-desktop/src/main.rs".into(), Some(88));
                slot.counter
            })
            .expect("leased sample slot");

        assert_eq!(next_val, 5);
        assert_eq!(slots.get::<SamplePluginSlot>().unwrap().counter, 5);
        assert_eq!(
            effects,
            vec![
                KernelEffect::BumpEpochs(DOMAIN_REVIEW | DOMAIN_COMPOSER),
                KernelEffect::AttachFileLocation {
                    rel_path: "crates/cnx-desktop/src/main.rs".into(),
                    line: Some(88),
                },
            ]
        );
    }

    #[test]
    fn split_desktop_host_routes_terminal_triage_and_compiler_jumps() {
        let snap = ShellSnapshot {
            workspace_dir: PathBuf::from("/tmp/codex-native-term"),
            active_session_id: "sess-term".into(),
            chinese: false,
            ..ShellSnapshot::default()
        };
        let mut mgr = cnx_desktop_terminal::PtyManager::default();
        let tab = cnx_desktop_terminal::PtyTab::new_virtual(
            "pty-t1".into(),
            "term-1".into(),
            PathBuf::from("/tmp/codex-native-term"),
        );
        tab.push_virtual_output(
            "OPENAI_API_KEY=sk-1234567890abcdefghijklmnop\nerror[E0425]: src/lib.rs:21:5\n",
        );
        tab.record_command_exit(101, Some("cargo check"));
        mgr.tabs.push(tab);
        mgr.active_tab_id = Some("pty-t1".into());

        let mut effects = Vec::new();
        {
            let mut host = SplitDesktopHost::new(&snap, &mut effects);
            assert!(cnx_desktop_terminal::dispatch_nonzero_exit_triage(
                &mgr, "pty-t1", 80, &mut host
            ));
            cnx_desktop_terminal::dispatch_compiler_file_jump("src/lib.rs".into(), 21, &mut host);
        }

        assert_eq!(effects.len(), 4);
        match &effects[0] {
            KernelEffect::StageComposerDraft {
                text,
                focus_composer,
            } => {
                assert!(*focus_composer);
                assert!(!text.contains("sk-1234567890"));
                assert!(text.contains("error[E0425]"));
            }
            other => panic!("unexpected effect[0]: {other:?}"),
        }
        assert_eq!(
            effects[1],
            KernelEffect::BumpEpochs(DOMAIN_TERMINAL | DOMAIN_COMPOSER)
        );
        assert_eq!(
            effects[2],
            KernelEffect::OpenWorkspaceFile {
                rel_path: "src/lib.rs".into(),
                line: Some(21),
            }
        );
        assert_eq!(effects[3], KernelEffect::BumpEpochs(DOMAIN_REVIEW));
    }

    #[test]
    fn split_desktop_host_routes_settings_navigation_close_and_mcp_reload() {
        let snap = ShellSnapshot {
            workspace_dir: PathBuf::from("/tmp/codex-native-settings"),
            active_session_id: "sess-settings".into(),
            chinese: true,
            ..ShellSnapshot::default()
        };
        let mut prefs = cnx_app::desktop_state::Preferences::default();
        let mut show_settings = true;
        let mut settings_saved = true;
        let mut active_section = cnx_desktop_settings::SettingsSection::General;
        let mut settings_error = "old error".to_string();
        let mut mcp_notice = String::new();
        let mut effects = Vec::new();

        {
            let mut host = SplitDesktopHost::new(&snap, &mut effects);
            cnx_desktop_settings::dispatch_select_settings_section(
                &mut active_section,
                &mut settings_error,
                &mut settings_saved,
                &mut prefs,
                cnx_desktop_settings::SettingsSection::Providers,
                &mut host,
            );
            cnx_desktop_settings::dispatch_reload_mcp_server(
                &mut mcp_notice,
                Some("github-mcp".into()),
                &mut host,
            );
            cnx_desktop_settings::dispatch_close_settings(
                &mut show_settings,
                &mut settings_saved,
                &mut host,
            );
        }

        assert_eq!(
            active_section,
            cnx_desktop_settings::SettingsSection::Providers
        );
        assert_eq!(prefs.settings_section.as_deref(), Some("providers"));
        assert!(settings_error.is_empty());
        assert!(!show_settings);
        assert!(!settings_saved);
        assert!(mcp_notice.contains("github-mcp"));
        assert_eq!(
            effects,
            vec![
                KernelEffect::PersistActiveSession,
                KernelEffect::BumpEpochs(DOMAIN_SETTINGS),
                KernelEffect::ReloadMcpServers {
                    server_id: Some("github-mcp".into()),
                },
                KernelEffect::BumpEpochs(DOMAIN_SETTINGS | DOMAIN_COMPOSER),
                KernelEffect::CloseSettingsAndFocusComposer,
                KernelEffect::BumpEpochs(DOMAIN_SETTINGS | DOMAIN_COMPOSER),
            ]
        );
    }

    #[test]
    fn split_desktop_host_routes_review_host_switch_comments_and_recent_pr() {
        let snap = ShellSnapshot {
            workspace_dir: PathBuf::from("/tmp/codex-native-review"),
            active_session_id: "sess-review".into(),
            chinese: false,
            ..ShellSnapshot::default()
        };
        let mut cur_host = cnx_app::github::CodeReviewHost::GitHub;
        let mut selected_pr = Some(10u64);
        let mut section = cnx_app::github::PrInboxSection::Assigned;
        let mut comments = vec![cnx_app::review::ReviewComment {
            id: "rc-1".into(),
            file_path: "src/app.rs".into(),
            line_number: 42,
            line_content: "unwrap()".into(),
            body: "propagate error".into(),
        }];
        let mut effects = Vec::new();
        {
            let mut host = SplitDesktopHost::new(&snap, &mut effects);
            assert!(cnx_desktop_review::dispatch_switch_code_review_host(
                &mut cur_host,
                &mut selected_pr,
                cnx_app::github::CodeReviewHost::GitLab,
                &mut host,
            ));
            assert!(
                cnx_desktop_review::dispatch_select_code_review_inbox_section(
                    &mut section,
                    cnx_app::github::PrInboxSection::Authored,
                    &mut host,
                )
            );
            cnx_desktop_review::dispatch_record_recent_pr(
                &mut selected_pr,
                "/tmp/codex-native-review",
                77,
                &mut host,
            );
            assert!(cnx_desktop_review::dispatch_send_review_comments_to_agent(
                &mut comments,
                &mut host,
            ));
        }
        assert_eq!(cur_host, cnx_app::github::CodeReviewHost::GitLab);
        assert_eq!(selected_pr, Some(77));
        assert!(comments.is_empty());
        assert_eq!(effects.len(), 7);
        assert_eq!(effects[0], KernelEffect::BumpEpochs(DOMAIN_REVIEW));
        assert_eq!(effects[1], KernelEffect::BumpEpochs(DOMAIN_REVIEW));
        assert_eq!(
            effects[2],
            KernelEffect::RecordRecentPr {
                repo_slug: "/tmp/codex-native-review".into(),
                pr_number: 77,
            }
        );
        assert_eq!(effects[3], KernelEffect::PersistActiveSession);
        assert_eq!(effects[4], KernelEffect::BumpEpochs(DOMAIN_REVIEW));
        assert!(matches!(
            &effects[5],
            KernelEffect::SubmitPrompt { prompt, focus_composer: true } if prompt.contains("propagate error")
        ));
        assert_eq!(
            effects[6],
            KernelEffect::BumpEpochs(DOMAIN_REVIEW | DOMAIN_COMPOSER)
        );
    }

    #[test]
    fn split_desktop_host_routes_workspace_tools_tabs_dom_and_pin() {
        let snap = ShellSnapshot {
            workspace_dir: PathBuf::from("/tmp/codex-native-ws-tools"),
            active_session_id: "sess-ws".into(),
            chinese: false,
            ..ShellSnapshot::default()
        };
        let mut tabs = Vec::new();
        let mut effects = Vec::new();
        {
            let mut host = SplitDesktopHost::new(&snap, &mut effects);
            assert!(
                cnx_desktop_workspace_tools::dispatch_open_or_focus_file_tab(
                    &mut tabs,
                    "src/App.tsx",
                    Some(24),
                    &mut host,
                )
            );
            cnx_desktop_workspace_tools::dispatch_attach_dom_source(
                "src/App.tsx".into(),
                Some(24),
                &mut host,
            );
            cnx_desktop_workspace_tools::dispatch_record_preview_pin_location(
                "src/App.tsx".into(),
                Some(24),
                "Check margin",
                &mut host,
            );
            assert!(cnx_desktop_workspace_tools::dispatch_close_file_tab(
                &mut tabs,
                "src/App.tsx",
                &mut host,
            ));
        }
        assert!(tabs.is_empty());
        assert!(effects.iter().any(|e| matches!(
            e,
            KernelEffect::OpenWorkspaceFile { rel_path, line: Some(24) } if rel_path == "src/App.tsx"
        )));
        assert!(effects.iter().any(|e| matches!(
            e,
            KernelEffect::StageComposerDraft { text, focus_composer: true }
                if text == "[Preview pin @ src/App.tsx:24] Check margin"
        )));
        assert!(effects.contains(&KernelEffect::PersistActiveSession));
    }

    #[test]
    fn split_desktop_host_routes_workflows_tabs_skills_and_prompt_staging() {
        let snap = ShellSnapshot {
            workspace_dir: PathBuf::from("/tmp/codex-native-workflows"),
            active_session_id: "sess-wf".into(),
            chinese: true,
            ..ShellSnapshot::default()
        };
        let mut auto_tab = 0usize;
        let mut skills_tab = 0u8;
        let mut disabled = std::collections::HashSet::new();
        let mut lib_open = true;
        let mut effects = Vec::new();
        {
            let mut host = SplitDesktopHost::new(&snap, &mut effects);
            assert!(cnx_desktop_workflows::dispatch_select_automations_tab(
                &mut auto_tab,
                1,
                &mut host,
            ));
            assert!(cnx_desktop_workflows::dispatch_set_skills_tab(
                &mut skills_tab,
                2,
                &mut host,
            ));
            assert!(!cnx_desktop_workflows::dispatch_toggle_skill_disabled(
                &mut disabled,
                "review-guard",
                &mut host,
            ));
            assert!(cnx_desktop_workflows::dispatch_stage_prompt_template(
                &mut lib_open,
                "Audit PR #42".into(),
                &mut host,
            ));
        }
        assert_eq!(auto_tab, 1);
        assert_eq!(skills_tab, 2);
        assert!(disabled.contains("review-guard"));
        assert!(!lib_open);
        assert!(effects.contains(&KernelEffect::PersistActiveSession));
        assert!(effects.iter().any(|e| matches!(
            e,
            KernelEffect::StageComposerDraft { text, focus_composer: true } if text == "Audit PR #42"
        )));
    }
}
