use super::*;

impl PiDesktopApp {
    pub(super) fn wire_subscriptions(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subscriptions = vec![
            cx.subscribe_in(
                &self.input_state,
                window,
                |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.trigger_send(window, cx);
                        cx.notify();
                    }
                    InputEvent::Change => {
                        let value = this.input_state.read(cx).value().to_string();
                        if !this.ws_index.workspace_files_loaded && value.contains('@') {
                            this.ensure_workspace_files_loaded(cx);
                        }
                        if !this.aux_ui.restoring_composer_undo {
                            let prev = this
                                .draft_state
                                .drafts
                                .get(&this.session.id)
                                .cloned()
                                .unwrap_or_default();
                            if prev != value
                                && this.aux_ui.composer_undo_stack.last() != Some(&prev)
                            {
                                if this.aux_ui.composer_undo_stack.len() >= 64 {
                                    this.aux_ui.composer_undo_stack.remove(0);
                                }
                                this.aux_ui.composer_undo_stack.push(prev);
                            }
                        }
                        if value.trim().is_empty() {
                            this.draft_state.drafts.remove(&this.session.id);
                        } else {
                            this.draft_state
                                .drafts
                                .insert(this.session.id.clone(), value);
                        }
                        this.schedule_save(cx);
                        this.notify_composer(cx);
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &self.aux_ui.thread_notes_input,
                window,
                |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.send_thread_note_action(window, cx);
                    }
                    InputEvent::Change => {
                        this.sync_current_thread_note_from_input(cx);
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &self.overlay_ui.annotation_comment_input,
                window,
                |this, _, event, window, cx| {
                    if let InputEvent::PressEnter { shift: false, .. } = event {
                        this.commit_active_inline_annotation(window, cx);
                    }
                },
            ),
        ];
        subscriptions.push(cx.subscribe_in(
            &self.project_nav.project_menu,
            window,
            |this, list, event, window, cx| {
                use gpui_kit::component::list::ListEvent;
                match event {
                    ListEvent::Confirm(index) => {
                        let selection = list.read(cx).delegate().selection_at(*index);
                        match selection {
                            Some(projects::ProjectMenuSelection::LocalPath(path)) => {
                                this.select_project(Some(path), window, cx);
                            }
                            Some(projects::ProjectMenuSelection::CloneGitHub(url)) => {
                                this.project_nav.project_menu_open = false;
                                this.open_clone_repo_modal(Some(url), window, cx);
                            }
                            None => {}
                        }
                    }
                    ListEvent::Cancel => {
                        this.project_nav.project_menu_open = false;
                        this.project_nav.project_trigger_focus.focus(window, cx);
                        cx.notify();
                    }
                    _ => {}
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.agentconfig.agentconfig_url_input,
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
            &self.agentconfig.agentconfig_model_select,
            |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if matches!(event, SelectEvent::Confirm(_)) {
                    this.agentconfig.agentconfig_resolved_import = None;
                    this.agentconfig.agentconfig_status.clear();
                    if this
                        .agentconfig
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
            &self.agentconfig.agentconfig_password_input,
            |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && this
                        .agentconfig
                        .agentconfig_pending_preview
                        .as_ref()
                        .is_some_and(|preview| preview.requires_password)
                {
                    this.agentconfig.agentconfig_resolved_import = None;
                    this.agentconfig.agentconfig_status.clear();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.agentconfig.agentconfig_password_input,
            window,
            |this, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.preview_agentconfig(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &self.aux_ui.shortcut_search_input,
            |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.notify_settings(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &self.agentconfig.agentconfig_backup_password_input,
            |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.settings_ui.settings_general_language,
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
            &self.settings_ui.settings_footer_language,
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
            &self.settings_ui.settings_engine,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, _, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_engine(value, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.settings_ui.settings_auth_provider,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, _, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_auth_provider(value, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.settings_ui.settings_appearance_theme,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_theme(value, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.settings_ui.settings_footer_theme,
            window,
            |this, _, event: &SelectEvent<settings::SettingsChoices>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.change_theme(value, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.sidebar.search_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    if this.sidebar.search_open {
                        let query = this
                            .sidebar
                            .search_input
                            .read(cx)
                            .value()
                            .trim()
                            .to_lowercase();
                        let target_id = this
                            .conversations
                            .iter()
                            .find(|entry| {
                                if query.is_empty() {
                                    true
                                } else {
                                    workbench::contains_ignore_case(&entry.title, &query)
                                }
                            })
                            .map(|entry| entry.id.clone());
                        if let Some(id) = target_id {
                            this.activate_conversation(&id, window, cx);
                            this.sidebar.search_open = false;
                            this.focus_composer(window, cx);
                            cx.notify();
                        }
                    }
                }
                InputEvent::Change => {
                    if this.sidebar.search_open {
                        cx.notify();
                    } else {
                        this.notify_sidebar(cx);
                    }
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe(
            &self.settings_ui.settings_search_input,
            |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    // The settings chrome (search field text + filtered results) is rendered by
                    // the gated settings sub-view, so the settings domain epoch must advance.
                    this.notify_settings(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.settings_ui.settings_font_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let prev = this.preferences.ui_font_size_px;
                let next = desktop_state::commit_ui_font_size(&input.read(cx).value(), prev);
                this.preferences.ui_font_size_px = next;
                this.settings_ui.settings_saved = true;
                this.persist_active_session();
                input.update(cx, |field, cx| {
                    field.set_value(next.to_string(), window, cx)
                });
                if next != prev {
                    let msg = format!(
                        "{}: {next} px",
                        this.tr("界面字号已更新", "UI font size updated")
                    );
                    this.push_toast(crate::toast_stack::ToastKind::Success, msg, None, cx);
                } else {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.settings_ui.settings_code_font_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let prev = this.preferences.code_font_size_px;
                let next = desktop_state::commit_code_font_size(&input.read(cx).value(), prev);
                this.preferences.code_font_size_px = next;
                this.settings_ui.settings_saved = true;
                this.persist_active_session();
                input.update(cx, |field, cx| {
                    field.set_value(next.to_string(), window, cx)
                });
                this.notify_transcript(cx);
                this.notify_review(cx);
                if next != prev {
                    let msg = format!(
                        "{}: {next} px",
                        this.tr("代码与 Diff 字号已更新", "Code & Diff font size updated")
                    );
                    this.push_toast(crate::toast_stack::ToastKind::Success, msg, None, cx);
                } else {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.settings_ui.settings_terminal_font_input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let prev = this.preferences.terminal_font_size_px;
                let next = desktop_state::commit_terminal_font_size(&input.read(cx).value(), prev);
                this.preferences.terminal_font_size_px = next;
                this.settings_ui.settings_saved = true;
                this.persist_active_session();
                input.update(cx, |field, cx| {
                    field.set_value(next.to_string(), window, cx)
                });
                this.notify_terminal(cx);
                if next != prev {
                    let msg = format!(
                        "{}: {next} px",
                        this.tr("终端字号已更新", "Terminal font size updated")
                    );
                    this.push_toast(crate::toast_stack::ToastKind::Success, msg, None, cx);
                } else {
                    cx.notify();
                }
            },
        ));
        for field in [
            &self.settings_ui.settings_base_input,
            &self.settings_ui.settings_key_input,
            &self.settings_ui.settings_model_input,
            &self.provider_ui.model_search_input,
            &self.provider_ui.discovery_search_input,
        ] {
            subscriptions.push(cx.subscribe(field, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.settings_ui.settings_saved = false;
                    this.notify_settings(cx);
                }
            }));
        }
        for channel_field in [
            &self.provider_ui.channel_name_input,
            &self.provider_ui.channel_base_input,
            &self.provider_ui.channel_key_input,
        ] {
            subscriptions.push(cx.subscribe_in(
                channel_field,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.commit_selected_channel_inline(window, cx);
                    }
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &self.provider_ui.custom_model_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.add_custom_managed_model(window, cx);
                }
            },
        ));
        for meta_field in [
            &self.provider_ui.meta_display_name_input,
            &self.provider_ui.meta_context_window_input,
            &self.provider_ui.meta_max_output_input,
        ] {
            subscriptions.push(cx.subscribe_in(
                meta_field,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.commit_editing_model_metadata(window, cx);
                    }
                },
            ));
        }
        subscriptions.push(cx.on_app_quit(|this, cx| {
            this.draft_state.drafts.insert(
                this.session.id.clone(),
                this.input_state.read(cx).value().to_string(),
            );
            this.persist_active_session_sync();
            async {}
        }));
        subscriptions.push(cx.on_release(|this, cx| {
            this.draft_state.drafts.insert(
                this.session.id.clone(),
                this.input_state.read(cx).value().to_string(),
            );
            this.persist_active_session_sync();
        }));
        subscriptions.push(cx.on_focus_lost(window, |this, window, cx| {
            this.scroll_ui.root_focus.focus(window, cx);
        }));
        subscriptions.push(cx.subscribe_in(
            &self.terminal_ui.terminal_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.run_terminal(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &self.review_ui.review_search,
            |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.notify_review(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.aux_ui.thread_find_input,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    this.aux_ui.thread_find_cursor = 0;
                    this.notify_transcript(cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.thread_find_step(1, cx);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.sidebar.rename_session_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_rename_conversation(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.review_ui.review_comment_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_review_comment(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.overlay_ui.palette_query,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.overlay_ui.palette_selected = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.activate_selected_palette_item(window, cx);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.aux_ui.side_chat_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                    this.send_side_chat_prompt(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &self.ws_ops.clone_repo_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    if this.ws_ops.clone_repo_error {
                        this.ws_ops.clone_repo_error = false;
                        this.ws_ops.clone_repo_notice.clear();
                    }
                    if this
                        .ws_ops
                        .clone_repo_input
                        .read(cx)
                        .value()
                        .trim()
                        .is_empty()
                    {
                        this.ws_ops.clone_repo_prefilled_from_clipboard = false;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. }
                    if this.ws_ops.clone_repo_open && !this.ws_ops.clone_repo_busy =>
                {
                    this.clone_github_repo_from_input(window, cx);
                }
                _ => {}
            },
        ));
        subscriptions
    }
}
