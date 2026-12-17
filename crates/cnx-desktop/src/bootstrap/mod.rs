use super::*;

mod caches;
mod provider_init;
mod startup_tasks;
mod state_init;
mod subscriptions;
mod workspace_init;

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
        let workspace_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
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
        self.sub_views.composer_view =
            Some(cx.new(|cx| sub_views::ComposerView::new(app_entity.clone(), cx)));
        self.sub_views.terminal_view =
            Some(cx.new(|cx| sub_views::TerminalDrawerView::new(app_entity.clone(), cx)));
        self.sub_views.review_pane_view =
            Some(cx.new(|cx| sub_views::ReviewPaneView::new(app_entity.clone(), cx)));
        self.sub_views.sidebar_view =
            Some(cx.new(|cx| sub_views::SidebarView::new(app_entity.clone(), cx)));
        self.sub_views.transcript_view =
            Some(cx.new(|cx| sub_views::TranscriptView::new(app_entity, cx)));
    }

    pub(crate) fn notify_transcript(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.sub_views.transcript_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn notify_composer(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.sub_views.composer_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn notify_terminal(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.sub_views.terminal_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn notify_review(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.sub_views.review_pane_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn notify_sidebar(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.sub_views.sidebar_view {
            view.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }
}
