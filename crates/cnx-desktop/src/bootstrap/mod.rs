use super::*;

mod caches;
pub(crate) mod provider_init;
mod startup_tasks;
mod state_init;
mod subscriptions;
mod workspace_init;
mod workspace_policy;

impl PiDesktopApp {
    pub(crate) fn cached_tool_image(
        &self,
        key: &str,
        attachment: &cnx_runtime::ImageAttachment,
    ) -> Option<Arc<gpui_kit::Image>> {
        if let Some(existing) = self.caches.tool_image_cache.borrow().get(key).cloned() {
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
        let mut cache = self.caches.tool_image_cache.borrow_mut();
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(key.to_string(), image.clone());
        Some(image)
    }

    pub(crate) fn ui_text(&self, base: f32) -> Pixels {
        px(desktop_state::ui_text_px(
            base,
            self.preferences.ui_font_size_px,
        ))
    }

    pub(crate) fn ui_px(&self, base: f32) -> Pixels {
        self.ui_text(base)
    }

    pub(crate) fn code_text_px(&self) -> Pixels {
        px(f32::from(self.preferences.code_font_size_px.clamp(11, 20)))
    }

    pub(crate) fn terminal_text_px(&self) -> Pixels {
        px(f32::from(
            self.preferences.terminal_font_size_px.clamp(11, 20),
        ))
    }

    pub(crate) fn type_scale(&self) -> crate::theme::TypeScale {
        crate::theme::TypeScale::from_base_px(f32::from(self.preferences.ui_font_size_px))
    }

    pub(crate) fn active_theme_colors(&self, cx: &gpui::App) -> ThemeColors {
        if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        }
    }

    pub(crate) fn colors(&self, cx: &gpui::App) -> crate::theme::SemanticColors {
        let is_dark = Theme::global(cx).is_dark();
        let tc = if is_dark {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        tc.semantic(is_dark)
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let workspace_dir = projects::resolve_default_startup_workspace_dir();
        Self::for_workspace(workspace_dir, false, None, window, cx)
    }

    pub fn t(&self) -> &'static I18nText {
        self.language.text()
    }
    pub(crate) fn tr(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.language == Language::Chinese {
            zh
        } else {
            en
        }
    }
    pub fn current_model(&self) -> String {
        if let Some(thread_model) = self
            .session
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .filter(|m| {
                provider_init::registry_has_configured_sensenova_channel(
                    &self.provider_ui.provider_registry,
                ) || !provider_init::is_sensenova_model_ref(m)
            })
        {
            let base = self
                .provider_ui
                .provider_registry
                .enabled_models()
                .into_iter()
                .find(|m| m.key == thread_model || m.model_id.eq_ignore_ascii_case(thread_model))
                .map(|m| m.display_name.clone())
                .or_else(|| {
                    MODELS
                        .iter()
                        .find(|(_, id)| id.eq_ignore_ascii_case(thread_model))
                        .map(|(name, _)| (*name).to_string())
                })
                .or_else(|| {
                    self.codex_eco
                        .codex_model_catalog
                        .iter()
                        .find(|m| m.slug.eq_ignore_ascii_case(thread_model))
                        .map(|m| m.display_name.clone())
                })
                .unwrap_or_else(|| thread_model.to_string());
            let suffix = self.tr(" · 本会话", " · Thread");
            return format!("{base}{suffix}");
        }
        if let Some(active) = self.provider_ui.provider_registry.active_model() {
            return active.display_name.clone();
        }
        MODELS
            .iter()
            .find(|(_, id)| *id == self.model_identifier)
            .map(|(name, _)| name.to_string())
            .unwrap_or_else(|| self.model_identifier.clone())
    }
    pub fn toggle_tool_expansion(&mut self, id: &str) {
        if !self.transcript_ui.expanded_tools.remove(id) {
            self.transcript_ui.expanded_tools.insert(id.to_string());
        }
        self.persist_active_session();
    }

    pub(crate) fn init_sub_views(&mut self, cx: &mut Context<Self>) {
        let app_entity = cx.entity();
        let shell_kernel = self.kernel_bridge.shell_kernel.clone();
        // Capture the initial epochs while the host is already leased by this
        // update. Constructors must not read the host entity here: GPUI panics
        // on a re-entrant read of an entity that is currently being updated.
        let epochs = self.sub_views.epochs.get();
        self.sub_views.composer_view = Some(cx.new(|cx| {
            sub_views::ComposerView::new(
                app_entity.clone(),
                (epochs.root_broadcast, epochs.composer),
                cx,
            )
        }));
        self.sub_views.terminal_view = Some(cx.new(|cx| {
            sub_views::TerminalDrawerView::new(
                app_entity.clone(),
                shell_kernel.clone(),
                (epochs.root_broadcast, epochs.terminal),
                cx,
            )
        }));
        self.sub_views.review_pane_view = Some(cx.new(|cx| {
            sub_views::ReviewPaneView::new(
                app_entity.clone(),
                shell_kernel.clone(),
                (epochs.root_broadcast, epochs.review),
                cx,
            )
        }));
        self.sub_views.sidebar_view = Some(cx.new(|cx| {
            sub_views::SidebarView::new(
                app_entity.clone(),
                (epochs.root_broadcast, epochs.sidebar),
                cx,
            )
        }));
        self.sub_views.transcript_view = Some(cx.new(|cx| {
            sub_views::TranscriptView::new(
                app_entity.clone(),
                (epochs.root_broadcast, epochs.transcript),
                cx,
            )
        }));
        self.sub_views.settings_view = Some(cx.new(|cx| {
            sub_views::SettingsPaneView::new(
                app_entity,
                shell_kernel,
                (epochs.root_broadcast, epochs.settings),
                cx,
            )
        }));
    }

    pub(crate) fn notify_domains(&self, mask: u8, cx: &mut Context<Self>) {
        use crate::frame_telemetry::SubViewKind;
        let mut ep = self.sub_views.epochs.get();
        ep.bump_mask(mask);
        self.sub_views.epochs.set(ep);
        self.sync_shell_kernel(cx);
        let mut routed = false;
        let record_routed = |bit: u8, kind: SubViewKind, present: bool| {
            if present {
                self.caches
                    .frame_telemetry
                    .borrow_mut()
                    .record_wake_decision(kind, (mask & bit) != 0);
            }
        };
        if let Some(view) = &self.sub_views.composer_view {
            record_routed(
                crate::ui_state::DOMAIN_COMPOSER,
                SubViewKind::Composer,
                true,
            );
            if mask & crate::ui_state::DOMAIN_COMPOSER != 0 {
                view.update(cx, |_, cx| cx.notify());
                routed = true;
            }
        }
        if let Some(view) = &self.sub_views.terminal_view {
            record_routed(
                crate::ui_state::DOMAIN_TERMINAL,
                SubViewKind::TerminalDrawer,
                true,
            );
            if mask & crate::ui_state::DOMAIN_TERMINAL != 0 {
                view.update(cx, |_, cx| cx.notify());
                routed = true;
            }
        }
        if let Some(view) = &self.sub_views.review_pane_view {
            record_routed(
                crate::ui_state::DOMAIN_REVIEW,
                SubViewKind::ReviewPane,
                true,
            );
            if mask & crate::ui_state::DOMAIN_REVIEW != 0 {
                view.update(cx, |_, cx| cx.notify());
                routed = true;
            }
        }
        if let Some(view) = &self.sub_views.sidebar_view {
            record_routed(crate::ui_state::DOMAIN_SIDEBAR, SubViewKind::Sidebar, true);
            if mask & crate::ui_state::DOMAIN_SIDEBAR != 0 {
                view.update(cx, |_, cx| cx.notify());
                routed = true;
            }
        }
        if let Some(view) = &self.sub_views.transcript_view {
            record_routed(
                crate::ui_state::DOMAIN_TRANSCRIPT,
                SubViewKind::Transcript,
                true,
            );
            if mask & crate::ui_state::DOMAIN_TRANSCRIPT != 0 {
                view.update(cx, |_, cx| cx.notify());
                routed = true;
            }
        }
        if let Some(view) = &self.sub_views.settings_view {
            record_routed(
                crate::ui_state::DOMAIN_SETTINGS,
                SubViewKind::SettingsPane,
                true,
            );
            if mask & crate::ui_state::DOMAIN_SETTINGS != 0 {
                view.update(cx, |_, cx| cx.notify());
                routed = true;
            }
        }
        if !routed {
            self.sub_views.domain_gate_active.set(true);
            cx.notify();
            self.sub_views.domain_gate_active.set(false);
        }
    }

    pub(crate) fn notify_transcript(&self, cx: &mut Context<Self>) {
        self.notify_domains(crate::ui_state::DOMAIN_TRANSCRIPT, cx);
    }

    pub(crate) fn notify_composer(&self, cx: &mut Context<Self>) {
        self.notify_domains(crate::ui_state::DOMAIN_COMPOSER, cx);
    }

    pub(crate) fn notify_terminal(&self, cx: &mut Context<Self>) {
        self.notify_domains(crate::ui_state::DOMAIN_TERMINAL, cx);
    }

    pub(crate) fn notify_review(&self, cx: &mut Context<Self>) {
        self.notify_domains(crate::ui_state::DOMAIN_REVIEW, cx);
    }

    pub(crate) fn notify_sidebar(&self, cx: &mut Context<Self>) {
        self.notify_domains(crate::ui_state::DOMAIN_SIDEBAR, cx);
    }

    #[allow(dead_code)]
    pub(crate) fn notify_settings(&self, cx: &mut Context<Self>) {
        self.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
    }

    pub(crate) fn invalidate_viewport_dependent_caches(&self) {
        self.caches.user_msg_height_cache.borrow_mut().clear();
        self.scroll_ui.transcript_list.remeasure();
        self.aux_ui.split_thread_list.remeasure();
        self.scroll_ui.review_diff_list.remeasure();
        self.scroll_ui.review_all_files_list.remeasure();
    }

    pub(crate) fn sync_render_viewport(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Size<Pixels> {
        let _ = crate::window_geometry::reconcile_native_window_geometry(window);
        let viewport = crate::window_geometry::effective_viewport_size(window);
        let vp_key = crate::window_geometry::viewport_geometry_key(
            viewport,
            window.scale_factor(),
            window.is_maximized(),
        );
        if self.caches.last_viewport_geometry_key.replace(Some(vp_key)) != Some(vp_key) {
            self.invalidate_viewport_dependent_caches();
            self.notify_domains(cnx_desktop_kernel::epochs::DOMAIN_ALL, cx);
        }
        viewport
    }

    pub(crate) fn on_host_window_geometry_changed(
        &mut self,
        force_relayout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reconciled = crate::window_geometry::reconcile_native_window_geometry(window);
        let viewport = crate::window_geometry::effective_viewport_size(window);
        let vp_key = crate::window_geometry::viewport_geometry_key(
            viewport,
            window.scale_factor(),
            window.is_maximized(),
        );
        let prev_key = self.caches.last_viewport_geometry_key.replace(Some(vp_key));
        if force_relayout || reconciled || prev_key != Some(vp_key) {
            self.invalidate_viewport_dependent_caches();
            self.notify_domains(cnx_desktop_kernel::epochs::DOMAIN_ALL, cx);
            window.refresh();
            cx.notify();
        }
    }

    pub(crate) fn now_unix_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    pub(crate) fn push_toast(
        &mut self,
        kind: crate::toast_stack::ToastKind,
        title: impl Into<String>,
        detail: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let now_ms = Self::now_unix_ms();
        self.overlay_ui
            .toast_stack
            .push(kind, title, detail, now_ms);
        self.prune_toast_expanded_ids();
        self.schedule_toast_expiry_timer(cx);
        cx.notify();
    }

    pub(crate) fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.overlay_ui.toast_stack.dismiss(id) {
            self.overlay_ui.toast_expanded_ids.remove(&id);
            self.schedule_toast_expiry_timer(cx);
            cx.notify();
        }
    }

    fn prune_toast_expanded_ids(&mut self) {
        self.overlay_ui.toast_expanded_ids.retain(|id| {
            self.overlay_ui
                .toast_stack
                .entries()
                .iter()
                .any(|entry| entry.id == *id)
        });
    }

    fn schedule_toast_expiry_timer(&mut self, cx: &mut Context<Self>) {
        let now_ms = Self::now_unix_ms();
        let Some(delay_ms) = self.overlay_ui.toast_stack.next_expiry_delay_ms(now_ms) else {
            self.overlay_ui.toast_expiry_task = None;
            return;
        };
        self.overlay_ui.toast_expiry_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(
                    delay_ms.saturating_add(25),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                let now = Self::now_unix_ms();
                this.overlay_ui.toast_stack.prune_expired(now);
                this.prune_toast_expanded_ids();
                this.schedule_toast_expiry_timer(cx);
                cx.notify();
            });
        }));
    }

    pub(crate) fn workspace_mcp_trust_key(
        workspace: &std::path::Path,
        decl: &file_browser::WorkspaceMcpDeclaration,
    ) -> String {
        format!(
            "{}::{}::{}",
            workspace_trust::canonical_workspace_key(workspace),
            decl.source_rel_path,
            decl.server_id
        )
    }

    pub(crate) fn invalidate_workspace_mcp_scan(&self) {
        self.caches.workspace_mcp_scan_cache.borrow_mut().take();
    }

    pub(crate) fn cached_workspace_mcp_scan(
        &self,
        cx: &mut Context<Self>,
    ) -> Arc<file_browser::WorkspaceMcpScanReport> {
        let ws = self.active_workspace_dir();
        let ttl = std::time::Duration::from_secs(6);
        let (needs_refresh, current) = {
            let mut guard = self.caches.workspace_mcp_scan_cache.borrow_mut();
            match guard.as_mut() {
                Some(entry) if entry.workspace == ws => {
                    let stale = !entry.refreshing && entry.fetched_at.elapsed() >= ttl;
                    if stale {
                        entry.refreshing = true;
                    }
                    (stale, entry.report.clone())
                }
                _ => {
                    let empty = Arc::new(file_browser::WorkspaceMcpScanReport::default());
                    *guard = Some(ui_state::CachedWorkspaceMcpScan {
                        workspace: ws.clone(),
                        fetched_at: std::time::Instant::now(),
                        refreshing: true,
                        report: empty.clone(),
                    });
                    (true, empty)
                }
            }
        };
        if needs_refresh {
            let ws_bg = ws.clone();
            cx.spawn(async move |this, cx| {
                let scanned = cx
                    .background_executor()
                    .spawn(async move {
                        Arc::new(file_browser::scan_workspace_mcp_declarations(&ws_bg))
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let changed = this
                        .caches
                        .workspace_mcp_scan_cache
                        .borrow()
                        .as_ref()
                        .is_none_or(|c| c.report != scanned);
                    *this.caches.workspace_mcp_scan_cache.borrow_mut() =
                        Some(ui_state::CachedWorkspaceMcpScan {
                            workspace: ws,
                            fetched_at: std::time::Instant::now(),
                            refreshing: false,
                            report: scanned,
                        });
                    if changed {
                        this.notify_composer(cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        current
    }

    #[allow(dead_code)]
    pub(crate) fn invalidate_workspace_git_tree_cache(&self) {
        self.caches.workspace_git_tree_cache.borrow_mut().take();
    }

    #[allow(dead_code)]
    pub(crate) fn cached_workspace_git_tree_map(
        &self,
        cx: &mut Context<Self>,
    ) -> (u64, Arc<HashMap<String, file_browser::FileGitStatus>>) {
        let ws = self.active_workspace_dir();
        let ttl = std::time::Duration::from_secs(4);
        let (needs_refresh, version, current) = {
            let mut guard = self.caches.workspace_git_tree_cache.borrow_mut();
            match guard.as_mut() {
                Some(entry) if entry.workspace == ws => {
                    let stale = !entry.refreshing && entry.fetched_at.elapsed() >= ttl;
                    if stale {
                        entry.refreshing = true;
                    }
                    (stale, entry.version, entry.map.clone())
                }
                _ => {
                    let empty = Arc::new(HashMap::new());
                    *guard = Some(ui_state::CachedWorkspaceGitTree {
                        workspace: ws.clone(),
                        fetched_at: std::time::Instant::now(),
                        refreshing: true,
                        version: 0,
                        map: empty.clone(),
                    });
                    (true, 0, empty)
                }
            }
        };
        if needs_refresh {
            let ws_bg = ws.clone();
            cx.spawn(async move |this, cx| {
                let git_map = cx
                    .background_executor()
                    .spawn(async move {
                        Arc::new(file_browser::collect_workspace_git_status_map(&ws_bg))
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let (changed, next_ver) = {
                        let prev = this.caches.workspace_git_tree_cache.borrow();
                        match prev.as_ref() {
                            Some(c) if c.workspace == ws => {
                                let diff = *c.map != *git_map;
                                (
                                    diff,
                                    if diff {
                                        c.version.wrapping_add(1)
                                    } else {
                                        c.version
                                    },
                                )
                            }
                            _ => (true, 1),
                        }
                    };
                    *this.caches.workspace_git_tree_cache.borrow_mut() =
                        Some(ui_state::CachedWorkspaceGitTree {
                            workspace: ws,
                            fetched_at: std::time::Instant::now(),
                            refreshing: false,
                            version: next_ver,
                            map: git_map,
                        });
                    if changed {
                        this.caches.file_tree_cache.borrow_mut().take();
                        this.notify_review(cx);
                    }
                });
            })
            .detach();
        }
        (version, current)
    }
}
