use super::*;

pub(super) struct ComposerShellParams {
    pub(super) mode_label: &'static str,
    pub(super) model_label: String,
    pub(super) reasoning_label: &'static str,
    pub(super) displayed_effort: cnx_runtime::ReasoningEffort,
    pub(super) supported_efforts: Vec<cnx_runtime::ReasoningEffort>,
    pub(super) default_effort: Option<cnx_runtime::ReasoningEffort>,
    pub(super) ctx_usage: cnx_runtime::compact::ContextUsage,
    pub(super) show_context_usage: bool,
    pub(super) draft_meta_label: Option<String>,
    pub(super) plan_active: bool,
    pub(super) toolbar_fit: composer_toolbar::Fit,
}

impl PiDesktopApp {
    pub(super) fn clear_composer_drop_preview(&mut self, cx: &mut Context<Self>) {
        if self.aux_ui.composer_drop_preview.is_some()
            || !self.aux_ui.composer_drop_preview_key.is_empty()
        {
            self.aux_ui.composer_drop_preview = None;
            self.aux_ui.composer_drop_preview_key.clear();
            cx.notify();
        }
    }

    pub(super) fn composer_input_shell(
        &self,
        params: ComposerShellParams,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let ComposerShellParams {
            mode_label,
            model_label,
            reasoning_label,
            displayed_effort,
            supported_efforts,
            default_effort,
            ctx_usage,
            show_context_usage,
            draft_meta_label,
            plan_active,
            toolbar_fit,
        } = params;
        let show_reasoning_picker = !supported_efforts.is_empty();
        let is_zh = self.language == Language::Chinese;
        let attached_images = self.active_draft_images().to_vec();
        let attached_pasted = self.active_draft_pasted_snippets().to_vec();
        let voice_recording = matches!(
            self.native_ui.voice_status,
            voice_input::VoiceStatus::Recording
        );
        let voice_transcribing = matches!(
            self.native_ui.voice_status,
            voice_input::VoiceStatus::Transcribing
        );
        let voice_error = match &self.native_ui.voice_status {
            voice_input::VoiceStatus::Error(message) if !message.trim().is_empty() => {
                Some(message.clone())
            }
            _ => None,
        };
        let voice_icon = if voice_recording {
            Glyph::MicOff
        } else {
            Glyph::Mic
        };
        let voice_label = if voice_recording {
            self.tr("停止语音输入", "Stop voice input").to_string()
        } else if voice_transcribing {
            self.tr("正在转写", "Transcribing").to_string()
        } else {
            self.tr("语音输入", "Voice input").to_string()
        };
        let drag_border = rgb(c.link);
        let drag_bg = rgba(c.card_user_bg);
        let drag_border_unsupported = rgb(c.workflow_error);
        let is_dark = Theme::global(cx).is_dark();
        let reduced_motion = self.preferences.reduced_motion;
        let active_provider_brand = {
            if let Some(m) = self.provider_ui.provider_registry.active_model() {
                match &m.source {
                    cnx_runtime::provider_registry::ModelSource::Channel { channel_id } => self
                        .provider_ui
                        .provider_registry
                        .channels
                        .iter()
                        .find(|ch| &ch.id == channel_id)
                        .map(|ch| crate::brand_icons::infer_provider_brand(&ch.name, &ch.base_url))
                        .unwrap_or_else(|| {
                            crate::brand_icons::infer_provider_brand(&m.model_id, &self.api_base)
                        }),
                    cnx_runtime::provider_registry::ModelSource::Account { account_id } => self
                        .provider_ui
                        .provider_registry
                        .accounts
                        .iter()
                        .find(|a| &a.id == account_id)
                        .map(|a| crate::brand_icons::infer_oauth_brand(a.provider))
                        .unwrap_or(crate::brand_icons::ProviderBrand::OpenAi),
                    cnx_runtime::provider_registry::ModelSource::ProviderPool { provider } => {
                        crate::brand_icons::infer_oauth_brand(*provider)
                    }
                }
            } else {
                crate::brand_icons::infer_provider_brand(&self.model_identifier, &self.api_base)
            }
        };
        let smart_paste_app = cx.entity().downgrade();
        let surface =
                        composer_input_surface(c)
                            .shadow(crate::theme::composer_soft_shadows(is_dark))
                            .id("composer-shell")
                            .track_focus(&self.input_state.read(cx).focus_handle(cx))
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if this.aux_ui.composer_shell_hovered != *hovered {
                                    this.aux_ui.composer_shell_hovered = *hovered;
                                    this.sync_composer_pointer_dismissal();
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    if this.aux_ui.composer_suggestions_dismissed {
                                        this.aux_ui.composer_suggestions_dismissed = false;
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                                if this.aux_ui.composer_suggestions_dismissed {
                                    this.aux_ui.composer_suggestions_dismissed = false;
                                }
                                let modifiers = event.keystroke.modifiers;
                                let key = event.keystroke.key.as_str();
                                if key == "tab"
                                    && !modifiers.shift
                                    && !modifiers.control
                                    && !modifiers.platform
                                    && !modifiers.alt
                                {
                                    if this.try_complete_slash_on_tab(window, cx)
                                        || this.accept_composer_prediction(window, cx)
                                    {
                                        cx.stop_propagation();
                                        return;
                                    }
                                    if this.is_executing
                                        && !this.input_state.read(cx).value().trim().is_empty()
                                    {
                                        this.steer_active_run(window, cx);
                                        cx.stop_propagation();
                                        return;
                                    }
                                }
                                if this.handle_vim_composer_key_down(event, window, cx) {
                                    cx.stop_propagation();
                                    return;
                                }
                                if key == "backspace"
                                    && !modifiers.control
                                    && !modifiers.platform
                                    && !modifiers.alt
                                    && !modifiers.shift
                                {
                                    let (cur_val, sel) = {
                                        let st = this.input_state.read(cx);
                                        (st.value().to_string(), st.selected_range())
                                    };
                                    if sel.start == sel.end
                                        && sel.end > 0
                                        && sel.end <= cur_val.len()
                                        && cur_val.is_char_boundary(sel.end)
                                    {
                                        if let Some(new_prefix) =
                                            specialized_tool_cards::try_atomic_backspace_token(
                                                &cur_val[..sel.end],
                                            )
                                        {
                                            let next_cursor = new_prefix.len();
                                            let next_val =
                                                format!("{new_prefix}{}", &cur_val[sel.end..]);
                                            this.push_composer_undo_snapshot(&cur_val);
                                            this.input_state.update(cx, |inp, cx| {
                                                inp.set_value(next_val.clone(), window, cx);
                                                inp.set_selected_range(
                                                    next_cursor..next_cursor,
                                                    cx,
                                                );
                                            });
                                            if next_val.is_empty() {
                                                this.draft_state.drafts.remove(&this.session.id);
                                            } else {
                                                this.draft_state
                                                    .drafts
                                                    .insert(this.session.id.clone(), next_val);
                                            }
                                            cx.stop_propagation();
                                            return;
                                        }
                                    }
                                }
                                if this.is_executing
                                    && key == "enter"
                                    && (modifiers.platform || modifiers.control || modifiers.alt)
                                    && !modifiers.shift
                                {
                                    this.steer_active_run(window, cx);
                                    cx.stop_propagation();
                                    return;
                                }
                                if modifiers.alt && key == "up" {
                                    if this.recall_prompt_history_prev(window, cx) {
                                        cx.stop_propagation();
                                    }
                                    return;
                                }
                                if modifiers.alt && key == "down" {
                                    if this.recall_prompt_history_next(window, cx) {
                                        cx.stop_propagation();
                                    }
                                    return;
                                }
                                if !modifiers.control && !modifiers.platform && !modifiers.shift {
                                    let current = this.input_state.read(cx).value().to_string();
                                    let is_single_line = !current.contains('\n');
                                    let trimmed = current.trim_start();
                                    let popover_open = (trimmed.starts_with('/') && !trimmed.contains(char::is_whitespace))
                                        || current.rfind('@').is_some_and(|idx| !current[idx + 1..].contains(char::is_whitespace));
                                    if is_single_line && !popover_open {
                                        let handled = if key == "up"
                                            && current.is_empty()
                                            && this.skill_prompt.prompt_history_cursor.is_none()
                                        {
                                            this.recall_last_queued_item_to_composer(window, cx)
                                                || this.recall_prompt_history_prev(window, cx)
                                        } else if key == "up"
                                            && this.skill_prompt.prompt_history_cursor.is_some()
                                        {
                                            this.recall_prompt_history_prev(window, cx)
                                        } else if key == "down"
                                            && this.skill_prompt.prompt_history_cursor.is_some()
                                        {
                                            this.recall_prompt_history_next(window, cx)
                                        } else {
                                            false
                                        };
                                        if handled {
                                            cx.stop_propagation();
                                        }
                                    }
                                    let _ = key;
                                }
                            }))
                            .on_drag_move::<gpui::ExternalPaths>(cx.listener(
                                |this, ev: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                                    let paths = ev.drag(cx).paths().to_vec();
                                    this.update_composer_drop_preview(&paths, cx);
                                },
                            ))
                            .on_drop::<gpui::ExternalPaths>(cx.listener(
                                |this, paths: &gpui::ExternalPaths, _, cx| {
                                    this.clear_composer_drop_preview(cx);
                                    this.attach_external_paths(paths.paths(), cx);
                                },
                            ))
                            .drag_over::<gpui::ExternalPaths>(move |style, paths, _, _| {
                                let any_acceptable = paths.paths().iter().any(|p| {
                                    let ext = p
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .map(|e| e.to_ascii_lowercase())
                                        .unwrap_or_default();
                                    p.is_dir()
                                        || !matches!(
                                            ext.as_str(),
                                            "mp4" | "mov" | "avi" | "mkv" | "webm" | "wmv" | "flv"
                                                | "m4v" | "3gp" | "mpeg" | "mpg" | "ts" | "rmvb"
                                                | "rm" | "mts" | "m2ts" | "vob" | "ogv"
                                        )
                                });
                                let border = if any_acceptable {
                                    drag_border
                                } else {
                                    drag_border_unsupported
                                };
                                style.border_color(border).bg(drag_bg)
                            })
                            .hover(|style| style.border_color(rgba(c.dock_border_active)))
                            .focus(|style| {
                                style
                                    .border_color(rgba(c.dock_border_active))
                                    .bg(rgb(c.dock_bg))
                            })
                            .when(self.skill_prompt.prompt_library_open, |surface| {
                                let templates = &self.skill_prompt.custom_prompts;
                                let selected_idx = self.skill_prompt.prompt_selected_idx;
                                let selected_tmpl = selected_idx.and_then(|i| templates.get(i));
                                surface.child(
                                    div()
                                        .w_full()
                                        .p_2()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .bg(rgb(c.card_bg))
                                        .v_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_semibold()
                                                        .child(self.tr(
                                                            "团队共享提示词库 (.codex/prompts/*.md)",
                                                            "Team Prompt Library (.codex/prompts/*.md)",
                                                        )),
                                                )
                                                .child(
                                                    Button::new("prompt-lib-close")
                                                        .ghost()
                                                        .xsmall()
                                                        .child("×")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.skill_prompt.prompt_library_open = false;
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .when(!self.skill_prompt.prompt_notice.is_empty(), |col| {
                                            col.child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(rgb(c.link))
                                                    .child(self.skill_prompt.prompt_notice.clone()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_wrap()
                                                .gap(px(4.))
                                                .when(templates.is_empty(), |row| {
                                                    row.child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(self.tr(
                                                                "暂无提示词模板；可在下方将当前输入框保存为团队模板。",
                                                                "No templates yet; save the current composer prompt below.",
                                                            )),
                                                    )
                                                })
                                                .children(templates.iter().enumerate().map(
                                                    |(idx, tmpl)| {
                                                        let active = selected_idx == Some(idx);
                                                        let tag = match tmpl.source {
                                                            cnx_runtime::workspace_context::ProfileSource::Project => "Team",
                                                            _ => "User",
                                                        };
                                                        Button::new(format!("prompt-lib-item-{idx}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .selected(active)
                                                            .child(format!("[{tag}] /{}", tmpl.name))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.select_prompt_library_template(
                                                                        idx,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                    },
                                                )),
                                        )
                                        .when_some(selected_tmpl, |col, tmpl| {
                                            col.child(
                                                div()
                                                    .p_2()
                                                    .rounded(px(6.))
                                                    .bg(rgba(c.card_user_bg))
                                                    .v_flex()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(tmpl.description.clone()),
                                                    )
                                                    .children(self.skill_prompt.prompt_var_inputs.iter().map(
                                                        |(var_name, input_ent)| {
                                                            div()
                                                                .h_flex()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .child(
                                                                    div()
                                                                        .w(px(110.))
                                                                        .text_size(px(10.))
                                                                        .child(format!("{{{{{var_name}}}}}")),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .child(Input::new(input_ent).h(px(24.))),
                                                                )
                                                        },
                                                    ))
                                                    .child(
                                                        div().h_flex().justify_end().child(
                                                            Button::new("prompt-lib-insert")
                                                                .primary()
                                                                .xsmall()
                                                                .child(self.tr("插入输入框", "Insert into Composer"))
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.insert_selected_prompt_template(
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                    ),
                                            )
                                        })
                                        .when_some(self.skill_prompt.inputs.as_ref(), |col, sp_inputs| {
                                            col.child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .w(px(120.))
                                                            .child(Input::new(&sp_inputs.prompt_new_name_input).h(px(24.))),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .child(Input::new(&sp_inputs.prompt_new_desc_input).h(px(24.))),
                                                    )
                                                    .child(
                                                        Button::new("prompt-lib-save-team")
                                                            .outline()
                                                            .xsmall()
                                                            .child(self.tr("保存为团队模板", "Save to .codex/prompts"))
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                this.save_composer_as_team_prompt(window, cx);
                                                            })),
                                                    ),
                                            )
                                        }),
                                )
                            })
            ;
        let surface = self.append_composer_attachments(surface, c, cx);
        let speed_supported = self.active_provider_supports_speed_tier();
        let tier_str = if speed_supported {
            self.preferences.service_tier.trim()
        } else {
            ""
        };
        let tier_mode: &'static str = match tier_str {
            "ultrafast" => "ultrafast",
            "priority" => "priority",
            "flex" => "flex",
            _ => "",
        };
        let tier_active = !tier_mode.is_empty();
        let tier_lbl = match tier_mode {
            "ultrafast" => self.tr("Ultrafast", "Ultrafast"),
            "priority" => self.tr("Fast", "Fast"),
            "flex" => self.tr("Flex", "Flex"),
            _ => self.tr("Auto", "Auto"),
        };
        let eff_sandbox = self.effective_sandbox_config();
        let sb_label = if is_zh {
            eff_sandbox.mode.label_zh()
        } else {
            eff_sandbox.mode.label_en()
        };
        let engine_can_switch = settings::engine_switch_available();
        let current_engine = self.session.engine;
        let pi_engine_active =
            engine_can_switch && current_engine == cnx_runtime::EngineKind::PiNative;
        let engine_short_lbl = match current_engine {
            cnx_runtime::EngineKind::CodexCompatible => self.tr("Codex 双擎", "Codex Dual"),
            cnx_runtime::EngineKind::PiNative => self.tr("Pi 原生", "Pi Native"),
        };
        let has_custom_options = plan_active
            || pi_engine_active
            || self.preferences.reasoning_effort != cnx_runtime::ReasoningEffort::Default
            || tier_active
            || eff_sandbox.mode != cnx_runtime::SandboxMode::WorkspaceWrite
            || !eff_sandbox.allow_network
            || self.aux_ui.best_of_n > 1;
        let has_active_strip = plan_active
            || pi_engine_active
            || tier_active
            || self.aux_ui.best_of_n > 1
            || self.aux_ui.audio_transcribing;
        let mut run_options_tip = if is_zh {
            if engine_can_switch {
                format!("运行选项 · 引擎: {engine_short_lbl} · 思考: {reasoning_label} · 通道: {tier_lbl} · 沙箱: {sb_label}")
            } else {
                format!("运行选项 · 思考: {reasoning_label} · 通道: {tier_lbl} · 沙箱: {sb_label}")
            }
        } else if engine_can_switch {
            format!(
                "Run options · Engine: {engine_short_lbl} · Reasoning: {reasoning_label} · Tier: {tier_lbl} · Sandbox: {sb_label}"
            )
        } else {
            format!(
                "Run options · Reasoning: {reasoning_label} · Tier: {tier_lbl} · Sandbox: {sb_label}"
            )
        };
        if self.aux_ui.best_of_n > 1 {
            run_options_tip.push_str(&format!(" · ×{}", self.aux_ui.best_of_n));
        }
        if plan_active {
            run_options_tip.push_str(self.tr(" · 计划模式", " · Plan Mode"));
        }
        let current_draft_val = self.input_state.read(cx).value().to_string();
        let composer_hint = if self.is_terminal_docked_open() {
            Some(if cfg!(target_os = "macos") {
                self.tr(
                    "终端面板已打开：点击输入框即可继续输入，⌘J 可收起终端",
                    "Terminal panel is open: click the input to keep typing, or press ⌘J to close it",
                )
            } else {
                self.tr(
                    "终端面板已打开：点击输入框即可继续输入，Ctrl+J 可收起终端",
                    "Terminal panel is open: click the input to keep typing, or press Ctrl+J to close it",
                )
            })
        } else {
            None
        };
        surface
                            .when_some(
                                self.render_composer_prediction_and_lint_bars(
                                    &current_draft_val,
                                    cx,
                                ),
                                |s, bar| s.child(bar),
                            )
                            .when_some(
                                self.aux_ui
                                    .composer_drop_preview
                                    .clone()
                                    .filter(|_| cx.has_active_drag()),
                                |s, (acceptable, message)| {
                                    s.child(
                                        div()
                                            .id("composer-drop-hint")
                                            .w_full()
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(rgba(if acceptable {
                                                c.link
                                            } else {
                                                c.workflow_error
                                            }))
                                            .bg(rgba(c.card_user_bg))
                                            .whitespace_normal()
                                            .text_size(self.ui_text(11.))
                                            .text_color(rgb(if acceptable {
                                                c.link
                                            } else {
                                                c.workflow_error
                                            }))
                                            .child(message),
                                    )
                                },
                            )
                            .when_some(voice_error.clone(), |s, err_msg| {
                                s.child(
                                    div()
                                        .id("composer-voice-error-banner")
                                        .w_full()
                                        .mb(px(4.))
                                        .px(px(8.))
                                        .py(px(5.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(rgba(c.destructive_border))
                                        .bg(rgba(c.destructive_surface))
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(self.ui_text(11.5))
                                                .text_color(rgb(c.workflow_error))
                                                .child(err_msg),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(
                                                    Button::new("composer-voice-error-retry")
                                                        .secondary()
                                                        .xsmall()
                                                        .child(self.tr("重试", "Retry"))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.start_voice_ptt(window, cx);
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("composer-voice-error-dismiss")
                                                        .ghost()
                                                        .xsmall()
                                                        .child(self.tr("关闭", "Dismiss"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.native_ui.voice_status =
                                                                voice_input::VoiceStatus::Idle;
                                                            this.notify_composer(cx);
                                                            cx.notify();
                                                        })),
                                                ),
                                        ),
                                )
                            })
                            .when_some(composer_hint, |s, hint| {
                                s.child(
                                    div()
                                        .id("composer-input-hint")
                                        .w_full()
                                        .pb(px(4.))
                                        .text_size(self.ui_text(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .cursor_pointer()
                                        .child(hint)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.input_state.update(cx, |input, cx| {
                                                input.focus(window, cx);
                                            });
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Textarea::new(&self.input_state)
                                    .appearance(false)
                                    .p_0()
                                    .min_h(px(28.))
                                    .max_h(px(160.))
                                    .text_size(self.ui_text(14.))
                                    .line_height(px(20.))
                                    .on_paste(move |item, window, cx| {
                                        smart_paste_app
                                            .update(cx, |this, cx| {
                                                this.handle_composer_clipboard_paste(
                                                    item,
                                                    Some(window),
                                                    cx,
                                                )
                                            })
                                            .unwrap_or(false)
                                    }),
                            )
                            .child(
                                composer_toolbar::container()
                                    .when(has_active_strip, |container| {
                                        container.child(
                                            composer_toolbar::options_row()
                                                .when(pi_engine_active, |row| {
                                                    row.child(
                                                        composer_toolbar::option_button("composer-pi-engine-pill")
                                                            .ghost()
                                                            .border_color(rgba(c.dock_border_active))
                                                            .bg(rgba(c.selected))
                                                            .tooltip(self.tr(
                                                                "当前为 Pi 自由模式（点击切回 Codex 双擎主备）",
                                                                "Pi Native runtime active (click to switch back to Codex Dual-Engine)",
                                                            ))
                                                            .disabled(self.is_executing)
                                                            .child(
                                                                div()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .whitespace_nowrap()
                                                                    .text_size(self.ui_text(11.))
                                                                    .font_medium()
                                                                    .text_color(rgb(c.link))
                                                                    .child(self.tr("Pi 原生 ×", "Pi Native ×")),
                                                            )
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                this.set_engine_mode(
                                                                    cnx_runtime::EngineKind::CodexCompatible,
                                                                    window,
                                                                    cx,
                                                                );
                                                            })),
                                                    )
                                                })
                                                .when(plan_active, |row| {
                                                    row.child(
                                                        composer_toolbar::option_button("composer-plan-mode")
                                                            .ghost()
                                                            .border_color(rgb(c.link))
                                                            .bg(rgba(c.card_user_bg))
                                                            .tooltip(format!(
                                                                "{} {}",
                                                                self.tr(
                                                                    "计划模式已开启（点击退出）",
                                                                    "Plan Mode active (click to exit)",
                                                                ),
                                                                crate::ui_primitives::shortcut_label(
                                                                    "⌘⇧P",
                                                                    "Ctrl+Shift+P",
                                                                ),
                                                            ))
                                                            .disabled(self.is_executing)
                                                            .child(
                                                                div()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .whitespace_nowrap()
                                                                    .text_size(self.ui_text(11.))
                                                                    .text_color(rgb(c.link))
                                                                    .child(
                                                                        Icon::new(Glyph::FileText)
                                                                            .size(px(12.))
                                                                            .flex_shrink_0(),
                                                                    )
                                                                    .child(self.tr("计划 ×", "Plan ×")),
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.set_plan_mode(false, cx);
                                                            })),
                                                    )
                                                })
                                                .when(tier_active, |row| {
                                                    let chip_label = match tier_mode {
                                                        "ultrafast" => self.tr("Ultrafast ×", "Ultrafast ×"),
                                                        "priority" => self.tr("Fast ×", "Fast ×"),
                                                        _ => self.tr("Flex ×", "Flex ×"),
                                                    };
                                                    row.child(
                                                        composer_toolbar::option_button("composer-fast-tier")
                                                            .ghost()
                                                            .border_color(rgba(c.dock_border_active))
                                                            .bg(rgba(c.selected))
                                                            .tooltip(self.tr(
                                                                "点击恢复默认推理通道 (Auto)",
                                                                "Click to reset service tier to Auto",
                                                            ))
                                                            .disabled(self.is_executing)
                                                            .child(
                                                                div()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .whitespace_nowrap()
                                                                    .text_size(self.ui_text(11.))
                                                                    .font_medium()
                                                                    .text_color(rgb(c.link))
                                                                    .child(crate::brand_icons::vector_micro_icon(
                                                                        crate::brand_icons::VectorMicroGlyph::Bolt,
                                                                        11.,
                                                                        c.link,
                                                                    ))
                                                                    .child(chip_label),
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.set_service_tier_mode("", cx);
                                                            })),
                                                    )
                                                })
                                                .when(self.aux_ui.best_of_n > 1, |row| {
                                                    row.child(
                                                        composer_toolbar::option_button("composer-best-of-n")
                                                            .ghost()
                                                            .border_color(rgb(c.link))
                                                            .bg(rgba(c.card_user_bg))
                                                            .disabled(self.is_executing)
                                                            .tooltip(self.tr(
                                                                "点击切换 Best-of-N 方案数 (2x/3x/4x/1x)",
                                                                "Cycle Best-of-N count (2x/3x/4x/1x)",
                                                            ))
                                                            .child(
                                                                div()
                                                                    .whitespace_nowrap()
                                                                    .text_size(self.ui_text(11.))
                                                                    .text_color(rgb(c.link))
                                                                    .child(format!("×{}", self.aux_ui.best_of_n)),
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.aux_ui.best_of_n = match this.aux_ui.best_of_n {
                                                                    2 => 3,
                                                                    3 => 4,
                                                                    _ => 1,
                                                                };
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .child(
                                                        div().w(px(160.)).max_w_full().flex_shrink_0().child(
                                                            Input::new(&self.aux_ui.arena_models_input)
                                                                .h(composer_toolbar::OPTION_HEIGHT),
                                                        ),
                                                    )
                                                    .child(
                                                        composer_toolbar::option_button("composer-best-of-n-reset")
                                                            .ghost()
                                                            .px(px(6.))
                                                            .disabled(self.is_executing)
                                                            .tooltip(self.tr("关闭多方案竞技", "Disable Best-of-N"))
                                                            .child(
                                                                div()
                                                                    .text_size(self.ui_text(11.))
                                                                    .text_color(rgba(c.foreground_subtle))
                                                                    .child("×"),
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.aux_ui.best_of_n = 1;
                                                                cx.notify();
                                                            })),
                                                    )
                                                })
                                                .when(self.aux_ui.audio_transcribing, |row| {
                                                    row.child(
                                                        div()
                                                            .h(composer_toolbar::OPTION_HEIGHT)
                                                            .px(px(7.))
                                                            .h_flex()
                                                            .items_center()
                                                            .rounded(px(7.))
                                                            .bg(rgba(c.card_user_bg))
                                                            .text_size(self.ui_text(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(self.tr("音频转写中...", "Transcribing audio...")),
                                                    )
                                                }),
                                        )
                                    })
                                    .child(
                                        composer_toolbar::row()
                                            .child(
                                                composer_toolbar::leading()
                                                    .child(
                                                        composer_toolbar::leading_content()
                                                            .child(
                                                                composer_toolbar::icon_button("composer-actions", Glyph::Plus)
                                                                    .ghost()
                                                                    .tooltip(self.tr("更多操作", "More actions"))
                                                                    .accessibility_label(self.tr("更多操作", "More actions"))
                                                                    .dropdown_menu_with_anchor(Anchor::BottomLeft, {
                                                                        let app = cx.entity().downgrade();
                                                                        let attach_files_label = self.tr(
                                                                            "添加文件、文件夹或图片…",
                                                                            "Attach files, folders, or images…",
                                                                        );
                                                                        let attach_files_only_label = self.tr(
                                                                            "添加文件或图片…",
                                                                            "Attach files or images…",
                                                                        );
                                                                        let attach_folder_label = self.tr(
                                                                            "添加文件夹…",
                                                                            "Attach folder…",
                                                                        );
                                                                        let paste_img_label = if cfg!(target_os = "macos") {
                                                                            self.tr(
                                                                                "粘贴剪贴板图片 (⌘⇧V)",
                                                                                "Paste image from clipboard",
                                                                            )
                                                                        } else {
                                                                            self.tr(
                                                                                "粘贴剪贴板图片 (Ctrl+Shift+V)",
                                                                                "Paste image from clipboard",
                                                                            )
                                                                        };
                                                                        let paste_chip_label = self.tr(
                                                                            "粘贴长文本为附件芯片",
                                                                            "Paste text as snippet chip",
                                                                        );
                                                                        let capture_img_label = self.tr(
                                                                            "框选屏幕截图",
                                                                            "Capture region screenshot",
                                                                        );
                                                                        let appshot_label = self.tr(
                                                                            "抓取应用窗口 (Appshot)",
                                                                            "Capture window (Appshot)",
                                                                        );
                                                                        let audio_label = if self.aux_ui.audio_transcribing {
                                                                            self.tr("音频转写中...", "Transcribing audio...")
                                                                        } else {
                                                                            self.tr("音频文件转写…", "Transcribe audio file…")
                                                                        };
                                                                        let prompt_lib_label = self.tr(
                                                                            "提示词模板库",
                                                                            "Prompt Library",
                                                                        );
                                                                        let skills_label = self.tr("技能", "Skills");
                                                                        let files_label =
                                                                            self.tr("变更文件", "Changed files");
                                                                        let xray_label = self.tr(
                                                                            "上下文透视",
                                                                            "Context X-Ray",
                                                                        );
                                                                        let compact_label = self.tr(
                                                                            "压缩上下文 (/compact)",
                                                                            "Compact context (/compact)",
                                                                        );
                                                                        let fork_label = self.tr(
                                                                            "分叉会话 (/fork)",
                                                                            "Fork session (/fork)",
                                                                        );
                                                                        let worktree_label = self.tr(
                                                                            "新建 Worktree 隔离线程 (/worktree)",
                                                                            "New Worktree thread (/worktree)",
                                                                        );
                                                                        let busy = self.is_executing;
                                                                        let audio_busy = self.aux_ui.audio_transcribing;
                                                                        let prompt_lib_open = self.skill_prompt.prompt_library_open;
                                                                        let xray_open = self.aux_ui.context_xray_open;
                                                                        move |menu, _, cx| {
                                                                            // Windows' native open panel cannot select files and
                                                                            // folders together, so it gets a files dialog plus a
                                                                            // separate folder entry instead of a folder-only dialog.
                                                                            let mixed_supported =
                                                                                cx.can_select_mixed_files_and_dirs();
                                                                            let attach_app = app.clone();
                                                                            let attach_folder_app = app.clone();
                                                                            let paste_app = app.clone();
                                                                            let paste_chip_app = app.clone();
                                                                            let capture_app = app.clone();
                                                                            let appshot_app = app.clone();
                                                                            let audio_app = app.clone();
                                                                            let prompt_lib_app = app.clone();
                                                                            let skills_app = app.clone();
                                                                            let files_app = app.clone();
                                                                            let xray_app = app.clone();
                                                                            let compact_app = app.clone();
                                                                            let fork_app = app.clone();
                                                                            let wt_app = app.clone();
                                                                            let mut menu = menu.item(
                                                                                PopupMenuItem::new(if mixed_supported {
                                                                                    attach_files_label
                                                                                } else {
                                                                                    attach_files_only_label
                                                                                })
                                                                                .disabled(busy)
                                                                                .on_click(move |_, _, cx| {
                                                                                    let _ = attach_app.update(
                                                                                        cx,
                                                                                        |this, cx| {
                                                                                            this.pick_composer_attachments_action(cx);
                                                                                        },
                                                                                    );
                                                                                }),
                                                                            );
                                                                            if !mixed_supported {
                                                                                menu = menu.item(
                                                                                    PopupMenuItem::new(attach_folder_label)
                                                                                        .disabled(busy)
                                                                                        .on_click(
                                                                                            move |_, _, cx| {
                                                                                                let _ = attach_folder_app.update(
                                                                                                    cx,
                                                                                                    |this, cx| {
                                                                                                        this.pick_composer_attachment_folder_action(cx);
                                                                                                    },
                                                                                                );
                                                                                            },
                                                                                        ),
                                                                                );
                                                                            }
                                                                            menu.item(
                                                                                PopupMenuItem::new(paste_img_label)
                                                                                    .disabled(busy)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = paste_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.paste_image_from_clipboard(cx);
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(paste_chip_label)
                                                                                    .disabled(busy)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let _ = paste_chip_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.paste_text_chip_from_clipboard(window, cx);
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(appshot_label)
                                                                                    .disabled(busy)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = appshot_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.capture_window_appshot_to_composer(cx);
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(capture_img_label)
                                                                                    .disabled(busy)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = capture_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.capture_region_screenshot_to_composer(cx);
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(audio_label)
                                                                                    .disabled(audio_busy)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let _ = audio_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.transcribe_audio_file_action(window, cx);
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                            .separator()
                                                                            .item(
                                                                                PopupMenuItem::new(prompt_lib_label)
                                                                                    .checked(prompt_lib_open)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = prompt_lib_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.toggle_prompt_library(cx);
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(skills_label).on_click(
                                                                                    move |_, _, cx| {
                                                                                        let _ = skills_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.sidebar.selected_nav =
                                                                                                    "skills";
                                                                                                cx.notify();
                                                                                            },
                                                                                        );
                                                                                    },
                                                                                ),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(files_label).on_click(
                                                                                    move |_, window, cx| {
                                                                                        let _ = files_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.toggle_review(window, cx)
                                                                                            },
                                                                                        );
                                                                                    },
                                                                                ),
                                                                            )
                                                                            .separator()
                                                                            .item(
                                                                                PopupMenuItem::new(xray_label)
                                                                                    .checked(xray_open)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = xray_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.toggle_context_xray_action(cx);
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(compact_label)
                                                                                    .disabled(busy)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = compact_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.compact_active_session(
                                                                                                    None, cx,
                                                                                                );
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(fork_label)
                                                                                    .disabled(busy)
                                                                                    .on_click(
                                                                                        move |_, window, cx| {
                                                                                            let _ = fork_app.update(
                                                                                                cx,
                                                                                                |this, cx| {
                                                                                                    this.fork_active_conversation(
                                                                                                        window, cx,
                                                                                                    );
                                                                                                },
                                                                                            );
                                                                                        },
                                                                                    ),
                                                                            )
                                                                            .item(
                                                                                PopupMenuItem::new(worktree_label)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let _ = wt_app.update(
                                                                                            cx,
                                                                                            |this, cx| {
                                                                                                this.new_worktree_conversation(window, cx);
                                                                                            },
                                                                                        );
                                                                                    }),
                                                                            )
                                                                        }
                                                                    }),
                                                            )
                                                            .child(if voice_recording {
                                                                let elapsed_secs = self
                                                                    .overlay_ui
                                                                    .voice_recording_started_at
                                                                    .map(|t| t.elapsed().as_secs().min(300))
                                                                    .unwrap_or(0);
                                                                let mm = elapsed_secs / 60;
                                                                let ss = elapsed_secs % 60;
                                                                let timer_text = if self.language == Language::Chinese {
                                                                    format!("录音中 {mm:02}:{ss:02} / 05:00")
                                                                } else {
                                                                    format!("REC {mm:02}:{ss:02} / 05:00")
                                                                };
                                                                let rec_a11y = if self.language == Language::Chinese {
                                                                    format!("正在录音 {mm:02}:{ss:02}（上限 05:00），点击停止并转写")
                                                                } else {
                                                                    format!("Recording {mm:02}:{ss:02} (max 05:00), click to stop and transcribe")
                                                                };
                                                                composer_toolbar::button("composer-voice-recording-pill")
                                                                    .secondary()
                                                                    .flex_shrink_0()
                                                                    .tooltip(rec_a11y.clone())
                                                                    .accessibility_label(rec_a11y)
                                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                                        this.toggle_voice_input(window, cx)
                                                                    }))
                                                                    .child(
                                                                        div()
                                                                            .h_flex()
                                                                            .items_center()
                                                                            .gap(px(6.))
                                                                            .child(
                                                                                div()
                                                                                    .h_flex()
                                                                                    .items_center()
                                                                                    .gap(px(2.))
                                                                                    .children(
                                                                                        [6.0_f32, 12.0, 8.5, 14.0, 7.0]
                                                                                            .into_iter()
                                                                                            .map(|bh| {
                                                                                                div()
                                                                                                    .w(px(2.5))
                                                                                                    .h(px(bh))
                                                                                                    .rounded_full()
                                                                                                    .bg(rgb(c.voice_input_wave))
                                                                                            }),
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                                                                    .text_size(px(10.5))
                                                                                    .font_features(crate::theme::tabular_nums())
                                                                                    .font_medium()
                                                                                    .text_color(rgb(c.voice_input_wave))
                                                                                    .child(timer_text),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .w(px(8.))
                                                                                    .h(px(8.))
                                                                                    .rounded(px(2.))
                                                                                    .bg(rgb(c.voice_input_wave)),
                                                                            ),
                                                                    )
                                                                    .into_any_element()
                                                            } else if voice_transcribing {
                                                                let trans_label = self
                                                                    .tr("正在转写语音…", "Transcribing voice input…")
                                                                    .to_string();
                                                                composer_toolbar::button("composer-voice-transcribing-pill")
                                                                    .ghost()
                                                                    .disabled(true)
                                                                    .flex_shrink_0()
                                                                    .tooltip(trans_label.clone())
                                                                    .accessibility_label(trans_label.clone())
                                                                    .child(
                                                                        div()
                                                                            .h_flex()
                                                                            .items_center()
                                                                            .gap(px(5.))
                                                                            .text_size(px(11.))
                                                                            .text_color(rgba(c.foreground_subtle))
                                                                            .child(trans_label),
                                                                    )
                                                                    .into_any_element()
                                                            } else {
                                                                composer_toolbar::icon_button("voice-input", voice_icon)
                                                                    .ghost()
                                                                    .disabled(self.aux_ui.audio_transcribing)
                                                                    .tooltip(voice_label.clone())
                                                                    .accessibility_label(voice_label.clone())
                                                                    .on_click(cx.listener(
                                                                        |this, _, window, cx| {
                                                                            this.toggle_voice_input(window, cx)
                                                                        },
                                                                    ))
                                                                    .into_any_element()
                                                            })
                                                            .child({
                                                                let yolo_net_restricted = self.preferences.policy_profile
                                                                    == cnx_runtime::PolicyProfile::PiUnrestricted
                                                                    && (!eff_sandbox.allow_network
                                                                        || !eff_sandbox.allowed_domains.is_empty());
                                                                let approval_tip = if yolo_net_restricted {
                                                                    self.tr(
                                                                        "注意：当前虽为 YOLO 免审批策略，但沙箱网络限制仍强制生效 (#66514)",
                                                                        "Note: YOLO/never approval policy is active, while sandbox network restrictions remain enforced (#66514)",
                                                                    )
                                                                } else if self.preferences.policy_profile
                                                                    == cnx_runtime::PolicyProfile::PiUnrestricted
                                                                {
                                                                    self.tr(
                                                                        "YOLO 模式：常规编辑与命令自动放行，仅高危破坏性命令需确认",
                                                                        "YOLO mode: auto-approves normal edits & commands; guards destructive commands",
                                                                    )
                                                                } else {
                                                                    mode_label
                                                                };
                                                                composer_toolbar::button("composer-approval")
                                                                    .ghost()
                                                                    .flex_shrink_0()
                                                                    .when(yolo_net_restricted, |button| {
                                                                        button.border_color(rgb(c.workflow_active))
                                                                    })
                                                                    .when(toolbar_fit.mode_compact, |button| {
                                                                        button.w(px(28.)).p_0()
                                                                    })
                                                                    .child(composer_toolbar::mode_content(
                                                                        mode_label,
                                                                        toolbar_fit.mode_compact,
                                                                        self.ui_text(14.),
                                                                        c,
                                                                    ))
                                                                    .accessibility_label(mode_label)
                                                                    .tooltip(approval_tip)
                                                                    .disabled(self.is_executing)
                                                                    .dropdown_menu_with_anchor(
                                                                        Anchor::BottomLeft,
                                                                        {
                                                                            let app = cx.entity().downgrade();
                                                                            let current =
                                                                                self.preferences.policy_profile;
                                                                            let is_zh =
                                                                                self.language == Language::Chinese;
                                                                            move |mut menu, _, _| {
                                                                                for profile in [
                                                                                    cnx_runtime::PolicyProfile::PiUnrestricted,
                                                                                    cnx_runtime::PolicyProfile::PiBalanced,
                                                                                    cnx_runtime::PolicyProfile::CodexStrict,
                                                                                ] {
                                                                                    let app = app.clone();
                                                                                    let label = policy_mode_label(
                                                                                        profile, is_zh,
                                                                                    );
                                                                                    menu = menu.item(
                                                                                        PopupMenuItem::new(label)
                                                                                            .checked(
                                                                                                current == profile,
                                                                                            )
                                                                                            .on_click(
                                                                                                move |_, _, cx| {
                                                                                                    let _ = app
                                                                                                        .update(
                                                                                                            cx,
                                                                                                            |this,
                                                                                                             cx| {
                                                                                                                this.set_policy_profile(profile, cx);
                                                                                                            },
                                                                                                        );
                                                                                                },
                                                                                            ),
                                                                                    );
                                                                                }
                                                                                menu
                                                                            }
                                                                        },
                                                                    )
                                                            })
                                                            .child(
                                                                composer_toolbar::button("composer-run-options")
                                                                    .ghost()
                                                                    .w(composer_toolbar::ACTION_SIZE)
                                                                    .p_0()
                                                                    .flex_shrink_0()
                                                                    .when(has_custom_options, |b| {
                                                                        b.border_color(rgb(c.link))
                                                                            .bg(rgba(c.card_user_bg))
                                                                    })
                                                                    .tooltip(run_options_tip)
                                                                    .accessibility_label(self.tr("运行选项", "Run options"))
                                                                    .disabled(self.is_executing)
                                                                    .child(
                                                                        Icon::new(Glyph::SlidersHorizontal)
                                                                            .size(px(15.))
                                                                            .flex_shrink_0()
                                                                            .text_color(if has_custom_options {
                                                                                gpui::Hsla::from(rgb(c.link))
                                                                            } else {
                                                                                gpui::Hsla::from(rgba(c.foreground_subtle))
                                                                            }),
                                                                    )
                                                                    .dropdown_menu_with_anchor(
                                                                        Anchor::BottomLeft,
                                                                        {
                                                                            let app = cx.entity().downgrade();
                                                                            let current_effort = displayed_effort;
                                                                            let sub_efforts = supported_efforts.clone();
                                                                            let sub_default_effort = default_effort;
                                                                            let current_rsum = self.preferences.reasoning_summary;
                                                                            let rsum_sub_lbl = format!(
                                                                                "{}: {}",
                                                                                self.tr("思考摘要", "Reasoning summary"),
                                                                                if is_zh {
                                                                                    current_rsum.label_zh()
                                                                                } else {
                                                                                    current_rsum.label_en()
                                                                                }
                                                                            );
                                                                            let current_tier = tier_mode;
                                                                            let current_sandbox = eff_sandbox.mode;
                                                                            let current_thread_sb = match self.session.sandbox_mode_override.as_deref() {
                                                                                Some("read_only") => Some(cnx_runtime::SandboxMode::ReadOnly),
                                                                                Some("workspace_write") => Some(cnx_runtime::SandboxMode::WorkspaceWrite),
                                                                                Some("full_access") => Some(cnx_runtime::SandboxMode::FullAccess),
                                                                                _ => None,
                                                                            };
                                                                            let current_net = eff_sandbox.allow_network;
                                                                            let current_reviewer = self
                                                                                .session
                                                                                .approvals_reviewer_override
                                                                                .as_deref()
                                                                                .and_then(cnx_runtime::ApprovalsReviewerMode::parse_slug)
                                                                                .unwrap_or(self.preferences.approvals_reviewer);
                                                                            let current_best_of_n = self.aux_ui.best_of_n;
                                                                            let xray_open = self.aux_ui.context_xray_open;
                                                                            let plan_lbl = if cfg!(target_os = "macos") {
                                                                                self.tr(
                                                                                    "计划模式（只读分析）⌘⇧P",
                                                                                    "Plan Mode (read-only) ⌘⇧P",
                                                                                )
                                                                            } else {
                                                                                self.tr(
                                                                                    "计划模式（只读分析）Ctrl+Shift+P",
                                                                                    "Plan Mode (read-only) Ctrl+Shift+P",
                                                                                )
                                                                            };
                                                                            let reasoning_sub_lbl = format!(
                                                                                "{}: {}",
                                                                                self.tr("思考深度", "Reasoning"),
                                                                                reasoning_label
                                                                            );
                                                                            let tier_sub_lbl = format!(
                                                                                "{}: {}",
                                                                                self.tr("推理通道", "Service tier"),
                                                                                tier_lbl
                                                                            );
                                                                            let sandbox_sub_lbl = format!(
                                                                                "{}: {}",
                                                                                self.tr("执行沙箱", "Sandbox"),
                                                                                sb_label
                                                                            );
                                                                            let net_lbl = if current_net {
                                                                                self.tr("沙箱联网: 开", "Sandbox Network: On")
                                                                            } else {
                                                                                self.tr("沙箱联网: 关", "Sandbox Network: Off")
                                                                            };
                                                                            let arena_sub_lbl = format!(
                                                                                "{}: ×{}",
                                                                                self.tr("多方案竞技", "Best-of-N"),
                                                                                current_best_of_n
                                                                            );
                                                                            let xray_lbl = self.tr(
                                                                                "上下文透视",
                                                                                "Context X-Ray",
                                                                            );
                                                                            let engine_sub_lbl = format!(
                                                                                "{}: {}",
                                                                                self.tr("运行引擎", "Engine"),
                                                                                engine_short_lbl
                                                                            );
                                                                            let codex_eng_lbl = self.tr(
                                                                                "Codex 双擎主备（优先 App-Server，自动回退内置内核）",
                                                                                "Codex Dual-Engine (Official App-Server + Built-in fallback)",
                                                                            );
                                                                            let pi_eng_lbl = self.tr(
                                                                                "Pi 自由模式（纯内置原生内核）",
                                                                                "Pi Native (100% Built-in Runtime)",
                                                                            );
                                                                            move |menu, window, cx| {
                                                                                let (supports_rsum, supports_fast_tier) = app
                                                                                    .upgrade()
                                                                                    .map(|ent| {
                                                                                        let read = ent.read(cx);
                                                                                        (
                                                                                            read.active_endpoint_supports_persistent_cache(),
                                                                                            read.active_endpoint_supports_fast_tier(),
                                                                                        )
                                                                                    })
                                                                                    .unwrap_or((false, false));
                                                                                let engine_app = app.clone();
                                                                                let plan_app = app.clone();
                                                                                let effort_app = app.clone();
                                                                                let rsum_app = app.clone();
                                                                                let tier_app = app.clone();
                                                                                let sandbox_app = app.clone();
                                                                                let arena_app = app.clone();
                                                                                let xray_app = app.clone();
                                                                                menu.when(engine_can_switch, |menu| {
                                                                                    menu.submenu(
                                                                                        engine_sub_lbl.clone(),
                                                                                        window,
                                                                                        cx,
                                                                                        move |sub, _, _| {
                                                                                            let codex_app = engine_app.clone();
                                                                                            let pi_app = engine_app.clone();
                                                                                            sub.item(
                                                                                                PopupMenuItem::new(codex_eng_lbl)
                                                                                                    .checked(
                                                                                                        current_engine
                                                                                                            == cnx_runtime::EngineKind::CodexCompatible,
                                                                                                    )
                                                                                                    .on_click(move |_, window, cx| {
                                                                                                        let _ = codex_app.update(cx, |this, cx| {
                                                                                                            this.set_engine_mode(
                                                                                                                cnx_runtime::EngineKind::CodexCompatible,
                                                                                                                window,
                                                                                                                cx,
                                                                                                            );
                                                                                                        });
                                                                                                    }),
                                                                                            )
                                                                                            .item(
                                                                                                PopupMenuItem::new(pi_eng_lbl)
                                                                                                    .checked(
                                                                                                        current_engine
                                                                                                            == cnx_runtime::EngineKind::PiNative,
                                                                                                    )
                                                                                                    .on_click(move |_, window, cx| {
                                                                                                        let _ = pi_app.update(cx, |this, cx| {
                                                                                                            this.set_engine_mode(
                                                                                                                cnx_runtime::EngineKind::PiNative,
                                                                                                                window,
                                                                                                                cx,
                                                                                                            );
                                                                                                        });
                                                                                                    }),
                                                                                            )
                                                                                        },
                                                                                    )
                                                                                    .separator()
                                                                                })
                                                                                .item(
                                                                                    PopupMenuItem::new(plan_lbl)
                                                                                        .checked(plan_active)
                                                                                        .on_click(move |_, _, cx| {
                                                                                            let _ = plan_app.update(cx, |this, cx| {
                                                                                                this.toggle_plan_mode(cx);
                                                                                            });
                                                                                        }),
                                                                                )
                                                                                .separator()
                                                                                .when(!sub_efforts.is_empty(), |menu| {
                                                                                    let efforts_for_sub = sub_efforts.clone();
                                                                                    menu.submenu(
                                                                                        reasoning_sub_lbl.clone(),
                                                                                        window,
                                                                                        cx,
                                                                                        move |mut sub, _, _| {
                                                                                            for effort in efforts_for_sub.iter().copied() {
                                                                                                let effort_app = effort_app.clone();
                                                                                                let base_lbl = if is_zh {
                                                                                                    effort.label_zh()
                                                                                                } else {
                                                                                                    effort.label_en()
                                                                                                };
                                                                                                let lbl = if sub_default_effort == Some(effort) {
                                                                                                    if is_zh {
                                                                                                        format!("{base_lbl} (默认)")
                                                                                                    } else {
                                                                                                        format!("{base_lbl} (Default)")
                                                                                                    }
                                                                                                } else {
                                                                                                    base_lbl.to_string()
                                                                                                };
                                                                                                sub = sub.item(
                                                                                                    PopupMenuItem::new(lbl)
                                                                                                        .checked(current_effort == effort)
                                                                                                        .on_click(move |_, _, cx| {
                                                                                                            let _ = effort_app.update(cx, |this, cx| {
                                                                                                                this.set_reasoning_effort(effort, cx);
                                                                                                            });
                                                                                                        }),
                                                                                                );
                                                                                            }
                                                                                            sub
                                                                                        },
                                                                                    )
                                                                                })
                                                                                .when(!sub_efforts.is_empty() && supports_rsum, |menu| {
                                                                                    menu.submenu(
                                                                                        rsum_sub_lbl.clone(),
                                                                                        window,
                                                                                        cx,
                                                                                        move |mut sub, _, _| {
                                                                                            for mode in cnx_runtime::ReasoningSummaryMode::ALL {
                                                                                                let rsum_app = rsum_app.clone();
                                                                                                let lbl = if is_zh {
                                                                                                    mode.label_zh()
                                                                                                } else {
                                                                                                    mode.label_en()
                                                                                                };
                                                                                                sub = sub.item(
                                                                                                    PopupMenuItem::new(lbl)
                                                                                                        .checked(current_rsum == mode)
                                                                                                        .on_click(move |_, _, cx| {
                                                                                                            let _ = rsum_app.update(cx, |this, cx| {
                                                                                                                this.set_reasoning_summary_mode(mode, cx);
                                                                                                            });
                                                                                                        }),
                                                                                                );
                                                                                            }
                                                                                            sub
                                                                                        },
                                                                                    )
                                                                                })
                                                                                .when(supports_fast_tier, |menu| {
                                                                                    menu.submenu(
                                                                                        tier_sub_lbl.clone(),
                                                                                        window,
                                                                                        cx,
                                                                                        move |mut sub, _, _| {
                                                                                            for (val, lbl) in [
                                                                                                ("", "Auto"),
                                                                                                ("ultrafast", "Ultrafast"),
                                                                                                ("priority", "Fast (priority)"),
                                                                                                ("flex", "Flex"),
                                                                                            ] {
                                                                                                let tier_app = tier_app.clone();
                                                                                                sub = sub.item(
                                                                                                    PopupMenuItem::new(lbl)
                                                                                                        .checked(current_tier == val)
                                                                                                        .on_click(move |_, _, cx| {
                                                                                                            let _ = tier_app.update(cx, |this, cx| {
                                                                                                                this.set_service_tier_mode(val, cx);
                                                                                                            });
                                                                                                        }),
                                                                                                );
                                                                                            }
                                                                                            sub
                                                                                        },
                                                                                    )
                                                                                })
                                                                                .submenu(
                                                                                    sandbox_sub_lbl.clone(),
                                                                                    window,
                                                                                    cx,
                                                                                    move |mut sub, _, _| {
                                                                                        for mode in cnx_runtime::SandboxMode::ALL {
                                                                                            let sandbox_app = sandbox_app.clone();
                                                                                            let lbl = if is_zh {
                                                                                                mode.label_zh()
                                                                                            } else {
                                                                                                mode.label_en()
                                                                                            };
                                                                                            sub = sub.item(
                                                                                                PopupMenuItem::new(lbl)
                                                                                                    .checked(current_sandbox == mode)
                                                                                                    .on_click(move |_, _, cx| {
                                                                                                        let _ = sandbox_app.update(cx, |this, cx| {
                                                                                                            this.set_sandbox_mode(mode, cx);
                                                                                                        });
                                                                                                    }),
                                                                                            );
                                                                                        }
                                                                                        let thread_hdr = if is_zh {
                                                                                            "本会话专属沙箱覆盖 (不改动全局)"
                                                                                        } else {
                                                                                            "Thread-Only Sandbox Override"
                                                                                        };
                                                                                        sub = sub.separator().item(PopupMenuItem::label(thread_hdr));
                                                                                        let clear_sb_app = sandbox_app.clone();
                                                                                        let inherit_lbl = if is_zh {
                                                                                            "跟随工作区 / 全局默认"
                                                                                        } else {
                                                                                            "Inherit Workspace / Global"
                                                                                        };
                                                                                        sub = sub.item(
                                                                                            PopupMenuItem::new(inherit_lbl)
                                                                                                .checked(current_thread_sb.is_none())
                                                                                                .on_click(move |_, _, cx| {
                                                                                                    let _ = clear_sb_app.update(cx, |this, cx| {
                                                                                                        this.set_thread_sandbox_mode_override(None, cx);
                                                                                                    });
                                                                                                }),
                                                                                        );
                                                                                        for t_mode in [
                                                                                            cnx_runtime::SandboxMode::ReadOnly,
                                                                                            cnx_runtime::SandboxMode::WorkspaceWrite,
                                                                                            cnx_runtime::SandboxMode::FullAccess,
                                                                                        ] {
                                                                                            let t_app = sandbox_app.clone();
                                                                                            let t_lbl = if is_zh {
                                                                                                format!("仅本会话：{}", t_mode.label_zh())
                                                                                            } else {
                                                                                                format!("Thread only: {}", t_mode.label_en())
                                                                                            };
                                                                                            sub = sub.item(
                                                                                                PopupMenuItem::new(t_lbl)
                                                                                                    .checked(current_thread_sb == Some(t_mode))
                                                                                                    .on_click(move |_, _, cx| {
                                                                                                        let _ = t_app.update(cx, |this, cx| {
                                                                                                            this.set_thread_sandbox_mode_override(Some(t_mode), cx);
                                                                                                        });
                                                                                                    }),
                                                                                            );
                                                                                        }
                                                                                        let sandbox_net_app = sandbox_app.clone();
                                                                                        let reviewer_app = sandbox_app.clone();
                                                                                        let next_net = !current_net;
                                                                                        let auto_rev_active = current_reviewer == cnx_runtime::ApprovalsReviewerMode::AutoReview;
                                                                                        let rev_lbl = if is_zh {
                                                                                            "低风险审批自动复核 (Auto Risk Review)"
                                                                                        } else {
                                                                                            "Auto-Review Low-Risk Approvals"
                                                                                        };
                                                                                        sub.separator()
                                                                                            .item(
                                                                                                PopupMenuItem::new(net_lbl)
                                                                                                    .checked(current_net)
                                                                                                    .on_click(move |_, _, cx| {
                                                                                                        let _ = sandbox_net_app.update(cx, |this, cx| {
                                                                                                            this.set_sandbox_allow_network(next_net, cx);
                                                                                                        });
                                                                                                    }),
                                                                                            )
                                                                                            .item(
                                                                                                PopupMenuItem::new(rev_lbl)
                                                                                                    .checked(auto_rev_active)
                                                                                                    .on_click(move |_, _, cx| {
                                                                                                        let next_rev = if auto_rev_active {
                                                                                                            cnx_runtime::ApprovalsReviewerMode::User
                                                                                                        } else {
                                                                                                            cnx_runtime::ApprovalsReviewerMode::AutoReview
                                                                                                        };
                                                                                                        let _ = reviewer_app.update(cx, |this, cx| {
                                                                                                            this.set_session_approvals_reviewer_action(Some(next_rev), cx);
                                                                                                        });
                                                                                                    }),
                                                                                            )
                                                                                    },
                                                                                )
                                                                                .submenu(
                                                                                    arena_sub_lbl.clone(),
                                                                                    window,
                                                                                    cx,
                                                                                    move |mut sub, _, _| {
                                                                                        for n in 1usize..=4 {
                                                                                            let arena_app = arena_app.clone();
                                                                                            let lbl = if n == 1 {
                                                                                                if is_zh {
                                                                                                    "×1 (关闭)".to_string()
                                                                                                } else {
                                                                                                    "×1 (Off)".to_string()
                                                                                                }
                                                                                            } else {
                                                                                                format!("×{n}")
                                                                                            };
                                                                                            sub = sub.item(
                                                                                                PopupMenuItem::new(lbl)
                                                                                                    .checked(current_best_of_n == n)
                                                                                                    .on_click(move |_, _, cx| {
                                                                                                        let _ = arena_app.update(cx, |this, cx| {
                                                                                                            this.aux_ui.best_of_n = n;
                                                                                                            cx.notify();
                                                                                                        });
                                                                                                    }),
                                                                                            );
                                                                                        }
                                                                                        sub
                                                                                    },
                                                                                )
                                                                                .separator()
                                                                                .item(
                                                                                    PopupMenuItem::new(xray_lbl)
                                                                                        .checked(xray_open)
                                                                                        .on_click(move |_, _, cx| {
                                                                                            let _ = xray_app.update(cx, |this, cx| {
                                                                                                this.toggle_context_xray_action(cx);
                                                                                            });
                                                                                        }),
                                                                                )
                                                                            }
                                                                        },
                                                                    ),
                                                            )
                                                            .when_some(
                                                                self.render_composer_admission_trigger(
                                                                    c, cx,
                                                                ),
                                                                |bar, trigger| bar.child(trigger),
                                                            )
                                                            .when(
                                                                self.session
                                                                    .messages
                                                                    .iter()
                                                                    .any(|m| m.role != cnx_runtime::Role::System),
                                                                |bar| {
                                                                    bar.child(self.composer_execution_target_button(
                                                                        "composer-footer-exec-target",
                                                                        self.is_standalone_active_workspace(),
                                                                        true,
                                                                        c,
                                                                        cx,
                                                                    ))
                                                                },
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                composer_toolbar::trailing()
                                                    .child(
                                                        composer_toolbar::button("model-picker")
                                                            .ghost()
                                                            .pl(px(8.))
                                                            .pr(px(6.))
                                                            .when(toolbar_fit.model_compact, |button| {
                                                                button.px(px(6.)).w(toolbar_fit.model_width)
                                                            })
                                                            .when(!toolbar_fit.model_compact, |button| {
                                                                button.max_w(toolbar_fit.model_width)
                                                            })
                                                            .min_w_0()
                                                            .accessibility_label(
                                                                self.tr("选择模型", "Select model"),
                                                            )
                                                            .tooltip(model_label.clone())
                                                            .child({
                                                                let roll_id = SharedString::from(format!("model-roll-{}", model_label));
                                                                let lbl_el = div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .child(model_label.clone());
                                                                let animated_lbl: AnyElement = if reduced_motion {
                                                                    lbl_el.into_any_element()
                                                                } else {
                                                                    lbl_el
                                                                        .with_animation(
                                                                            roll_id,
                                                                            gpui::Animation::new(std::time::Duration::from_millis(180))
                                                                                .with_easing(gpui_kit::base::animation::cubic_bezier(0.4, 0.0, 0.2, 1.0)),
                                                                            |el, delta| {
                                                                                el.opacity(0.35 + 0.65 * delta)
                                                                                    .mt(px((1.0 - delta) * 3.0))
                                                                            },
                                                                        )
                                                                        .into_any_element()
                                                                };
                                                                div()
                                                                    .h_flex()
                                                                    .min_w_0()
                                                                    .items_center()
                                                                    .gap(px(5.))
                                                                    .text_size(self.ui_text(13.5))
                                                                    .line_height(relative(1.5))
                                                                    .font_medium()
                                                                    .whitespace_nowrap()
                                                                    .text_color(rgb(c.text_primary))
                                                                    .child(crate::brand_icons::provider_brand_badge(
                                                                        active_provider_brand,
                                                                        16.,
                                                                        is_dark,
                                                                    ))
                                                                    .when(!toolbar_fit.model_compact, |content| {
                                                                        content
                                                                            .child(animated_lbl)
                                                                            .child(
                                                                                Icon::new(Glyph::ChevronDown)
                                                                                    .size(px(13.))
                                                                                    .flex_shrink_0()
                                                                                    .text_color(rgba(c.foreground_subtlest)),
                                                                            )
                                                                    })
                                                            })
                                                            .disabled(self.is_executing)
                                                            .dropdown_menu_with_anchor(
                                                                Anchor::BottomCenter,
                                                                {
                                                                    let app = cx.entity().downgrade();
                                                                    move |mut menu, _, cx| {
                                                                        let snapshot = app.upgrade().map(|app| {
                                                                            let read = app.read(cx);
                                                                            let is_zh = read.language == Language::Chinese;
                                                                            let try_in_thread = read.aux_ui.model_picker_try_in_thread;
                                                                            let thread_override = read
                                                                                .session
                                                                                .model
                                                                                .as_deref()
                                                                                .map(str::trim)
                                                                                .filter(|m| !m.is_empty())
                                                                                .map(str::to_string);
                                                                            let active_key = read
                                                                                .provider_ui
                                                                                .provider_registry
                                                                                .active_model()
                                                                                .map(|m| m.key.clone());
                                                                            let enabled_models = read
                                                                                .provider_ui
                                                                                .provider_registry
                                                                                .enabled_models();
                                                                            let existing_ids: std::collections::HashSet<String> = if !enabled_models.is_empty() {
                                                                                enabled_models
                                                                                    .iter()
                                                                                    .map(|m| m.model_id.clone())
                                                                                    .collect()
                                                                            } else {
                                                                                MODELS
                                                                                    .iter()
                                                                                    .map(|(_, id)| (*id).to_string())
                                                                                    .collect()
                                                                            };
                                                                            let items: Vec<(String, String, String, String)> = enabled_models
                                                                                .into_iter()
                                                                                .map(|m| {
                                                                                    let src = read
                                                                                        .provider_ui
                                                                                        .provider_registry
                                                                                        .source_label(&m.source);
                                                                                    let caps = read.model_capabilities_for(&m.model_id, Some(m));
                                                                                    let mut meta_parts: Vec<String> = Vec::new();
                                                                                    if let Some(ctx_win) = caps.context_window {
                                                                                        if ctx_win >= 1_000_000 {
                                                                                            meta_parts.push(format!("{}M", ctx_win / 1_000_000));
                                                                                        } else if ctx_win >= 1_000 {
                                                                                            meta_parts.push(format!("{}K", ctx_win / 1_000));
                                                                                        }
                                                                                    }
                                                                                    if caps.vision.is_supported() {
                                                                                        meta_parts.push(if is_zh { "视觉".into() } else { "Vision".into() });
                                                                                    }
                                                                                    let suffix = if meta_parts.is_empty() {
                                                                                        String::new()
                                                                                    } else {
                                                                                        format!(" · {}", meta_parts.join(" · "))
                                                                                    };
                                                                                    (
                                                                                        m.key.clone(),
                                                                                        m.model_id.clone(),
                                                                                        src,
                                                                                        format!("{}{suffix}", m.display_name),
                                                                                    )
                                                                                })
                                                                                .collect();
                                                                            let show_codex_catalog = items.is_empty()
                                                                                || read
                                                                                    .provider_ui
                                                                                    .provider_registry
                                                                                    .has_codex_catalog_compatible_source();
                                                                            let catalog_models: Vec<(String, String, bool)> = if show_codex_catalog {
                                                                                read.codex_eco
                                                                                    .codex_model_catalog
                                                                                    .iter()
                                                                                    .filter(|m| m.visibility.as_deref() != Some("hide"))
                                                                                    .filter(|m| !existing_ids.contains(&m.slug))
                                                                                    .take(24)
                                                                                    .map(|m| {
                                                                                        let has_vision = read
                                                                                            .model_capabilities_for(&m.slug, None)
                                                                                            .vision
                                                                                            .is_supported();
                                                                                        (m.display_name.clone(), m.slug.clone(), has_vision)
                                                                                    })
                                                                                    .collect()
                                                                            } else {
                                                                                Vec::new()
                                                                            };
                                                                            (
                                                                                is_zh,
                                                                                try_in_thread,
                                                                                thread_override,
                                                                                active_key,
                                                                                read.model_identifier.clone(),
                                                                                items,
                                                                                catalog_models,
                                                                            )
                                                                        });
                                                                        if let Some((
                                                                            is_zh,
                                                                            try_in_thread,
                                                                            thread_override,
                                                                            active_key,
                                                                            fallback_id,
                                                                            items,
                                                                            catalog_models,
                                                                        )) = snapshot
                                                                        {
                                                                            let toggle_app = app.clone();
                                                                            let try_lbl = if is_zh {
                                                                                "仅本会话试用（不影响全局默认）"
                                                                            } else {
                                                                                "Try in this thread (keep saved default)"
                                                                            };
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(try_lbl)
                                                                                    .checked(try_in_thread)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = toggle_app.update(cx, |this, cx| {
                                                                                            this.aux_ui.model_picker_try_in_thread = !this.aux_ui.model_picker_try_in_thread;
                                                                                            cx.notify();
                                                                                        });
                                                                                    }),
                                                                            );
                                                                            if thread_override.is_some() {
                                                                                let reset_app = app.clone();
                                                                                let reset_lbl = if is_zh {
                                                                                    format!("恢复全局默认模型 ({fallback_id})")
                                                                                } else {
                                                                                    format!("Reset to saved default ({fallback_id})")
                                                                                };
                                                                                menu = menu.item(
                                                                                    PopupMenuItem::new(reset_lbl).on_click(
                                                                                        move |_, _, cx| {
                                                                                            let _ = reset_app.update(cx, |this, cx| {
                                                                                                this.clear_thread_only_model_override(cx);
                                                                                            });
                                                                                        },
                                                                                    ),
                                                                                );
                                                                            }
                                                                            menu = menu.item(PopupMenuItem::separator());
                                                                            let effective_id = thread_override
                                                                                .as_deref()
                                                                                .unwrap_or(fallback_id.as_str());
                                                                            if !items.is_empty() {
                                                                                type GroupedModelMenuRow =
                                                                                    (String, String, String);
                                                                                let mut groups: Vec<(
                                                                                    String,
                                                                                    Vec<GroupedModelMenuRow>,
                                                                                )> = Vec::new();
                                                                                for (key, mid, src, label) in items {
                                                                                    if let Some((_, bucket)) = groups.iter_mut().find(|(g, _)| g == &src) {
                                                                                        bucket.push((key, mid, label));
                                                                                    } else {
                                                                                        groups.push((src, vec![(key, mid, label)]));
                                                                                    }
                                                                                }
                                                                                let multi_group = groups.len() > 1;
                                                                                for (g_idx, (group_name, group_items)) in groups.into_iter().enumerate() {
                                                                                    if g_idx > 0 {
                                                                                        menu = menu.item(PopupMenuItem::separator());
                                                                                    }
                                                                                    if multi_group {
                                                                                        menu = menu.item(PopupMenuItem::label(group_name));
                                                                                    }
                                                                                    for (key, mid, label) in group_items {
                                                                                        let app = app.clone();
                                                                                        let checked = if thread_override.is_some() {
                                                                                            effective_id.eq_ignore_ascii_case(&mid) || effective_id == key
                                                                                        } else {
                                                                                            active_key.as_deref() == Some(key.as_str())
                                                                                        };
                                                                                        menu = menu.item(
                                                                                            PopupMenuItem::new(label)
                                                                                                .checked(checked)
                                                                                                .on_click(move |_, window, cx| {
                                                                                                    let key = key.clone();
                                                                                                    let mid = mid.clone();
                                                                                                    let _ = app.update(cx, |this, cx| {
                                                                                                        if this.aux_ui.model_picker_try_in_thread {
                                                                                                            this.set_thread_only_model_override(&mid, Some(key), cx);
                                                                                                        } else {
                                                                                                            this.session.model = None;
                                                                                                            this.select_managed_model(&key, window, cx);
                                                                                                        }
                                                                                                    });
                                                                                                }),
                                                                                        );
                                                                                    }
                                                                                }
                                                                                if !catalog_models.is_empty() {
                                                                                    menu = menu.item(PopupMenuItem::separator());
                                                                                    menu = menu.item(PopupMenuItem::label("Codex"));
                                                                                    for (name, id, has_vision) in catalog_models {
                                                                                        let app = app.clone();
                                                                                        let model = id.clone();
                                                                                        let display = name.clone();
                                                                                        let vision_tag = if has_vision {
                                                                                            if is_zh { " · 视觉" } else { " · Vision" }
                                                                                        } else {
                                                                                            ""
                                                                                        };
                                                                                        menu = menu.item(
                                                                                            PopupMenuItem::new(format!("{name}{vision_tag}"))
                                                                                                .checked(effective_id == id)
                                                                                                .on_click(move |_, window, cx| {
                                                                                                    let _ = app.update(cx, |this, cx| {
                                                                                                        if this.aux_ui.model_picker_try_in_thread {
                                                                                                            this.set_thread_only_model_override(&model, None, cx);
                                                                                                        } else {
                                                                                                            this.session.model = None;
                                                                                                            this.select_codex_catalog_model(
                                                                                                                &model,
                                                                                                                &display,
                                                                                                                window,
                                                                                                                cx,
                                                                                                            );
                                                                                                        }
                                                                                                    });
                                                                                                }),
                                                                                        );
                                                                                    }
                                                                                }
                                                                            } else {
                                                                                let mut last_brand_group: Option<&'static str> = None;
                                                                                for (name, id) in MODELS {
                                                                                    let grp = crate::brand_icons::infer_provider_brand(name, id).display_group_label();
                                                                                    if last_brand_group != Some(grp) {
                                                                                        if last_brand_group.is_some() {
                                                                                            menu = menu.item(PopupMenuItem::separator());
                                                                                        }
                                                                                        menu = menu.item(PopupMenuItem::label(grp));
                                                                                        last_brand_group = Some(grp);
                                                                                    }
                                                                                    let app = app.clone();
                                                                                    let model = id.to_string();
                                                                                    menu = menu.item(
                                                                                        PopupMenuItem::new(*name)
                                                                                            .checked(effective_id == *id)
                                                                                            .on_click(move |_, window, cx| {
                                                                                                let _ = app.update(cx, |this, cx| {
                                                                                                    if this.is_executing { return; }
                                                                                                    if this.aux_ui.model_picker_try_in_thread {
                                                                                                        this.set_thread_only_model_override(&model, None, cx);
                                                                                                        return;
                                                                                                    }
                                                                                                    this.sync_active_session_to_global_model(None);
                                                                                                    this.model_identifier = model.clone();
                                                                                                    this.preferences.model = model.clone();
                                                                                                    this.apply_reasoning_effort_for_model(&model);
                                                                                                    this.persist_active_session();
                                                                                                    this.settings_ui.settings_saved = false;
                                                                                                    this.settings_ui.settings_model_input.update(cx, |input, cx| {
                                                                                                        input.set_value(model.clone(), window, cx);
                                                                                                    });
                                                                                                    cx.notify();
                                                                                                });
                                                                                            }),
                                                                                    );
                                                                                }
                                                                                for (name, id, has_vision) in catalog_models {
                                                                                    let app = app.clone();
                                                                                    let model = id.clone();
                                                                                    let display = name.clone();
                                                                                    let vision_tag = if has_vision {
                                                                                        if is_zh { " · 视觉" } else { " · Vision" }
                                                                                    } else {
                                                                                        ""
                                                                                    };
                                                                                    menu = menu.item(
                                                                                        PopupMenuItem::new(format!("{name}{vision_tag} · Codex"))
                                                                                            .checked(effective_id == id)
                                                                                            .on_click(move |_, window, cx| {
                                                                                                let _ = app.update(cx, |this, cx| {
                                                                                                    if this.aux_ui.model_picker_try_in_thread {
                                                                                                        this.set_thread_only_model_override(&model, None, cx);
                                                                                                    } else {
                                                                                                        this.session.model = None;
                                                                                                        this.select_codex_catalog_model(
                                                                                                            &model,
                                                                                                            &display,
                                                                                                            window,
                                                                                                            cx,
                                                                                                        );
                                                                                                    }
                                                                                                });
                                                                                            }),
                                                                                    );
                                                                                }
                                                                            }
                                                                            let manage_app = app.clone();
                                                                            let manage_lbl = if is_zh {
                                                                                "管理供应商与自动获取模型…"
                                                                            } else {
                                                                                "Manage Providers & Auto-Fetch…"
                                                                            };
                                                                            menu = menu
                                                                                .item(PopupMenuItem::separator())
                                                                                .item(PopupMenuItem::new(manage_lbl).on_click(
                                                                                    move |_, _, cx| {
                                                                                        let _ = manage_app.update(cx, |this, cx| {
                                                                                            this.settings_ui.show_settings = true;
                                                                                            this.settings_ui.settings_section =
                                                                                                SettingsSection::Providers;
                                                                                            cx.notify();
                                                                                        });
                                                                                    },
                                                                                ));
                                                                        }
                                                                        menu
                                                                    }
                                                                },
                                                            ),
                                                    )
                                                    .when(show_reasoning_picker, |row| {
                                                        let pill_efforts = supported_efforts.clone();
                                                        let pill_default = default_effort;
                                                        let pill_current = displayed_effort;
                                                        let app = cx.entity().downgrade();
                                                        row.child(
                                                            composer_toolbar::button("reasoning-effort-picker")
                                                                .ghost()
                                                                .pl(px(8.))
                                                                .pr(px(6.))
                                                                .flex_shrink_0()
                                                                .disabled(self.is_executing)
                                                                .tooltip(self.tr("思考强度", "Reasoning effort"))
                                                                .accessibility_label(self.tr("选择思考强度", "Select reasoning effort"))
                                                                .child({
                                                                    let effort_roll_id = SharedString::from(format!("effort-roll-{}", reasoning_label));
                                                                    let effort_el = div().child(reasoning_label);
                                                                    let animated_effort: AnyElement = if reduced_motion {
                                                                        effort_el.into_any_element()
                                                                    } else {
                                                                        effort_el
                                                                            .with_animation(
                                                                                effort_roll_id,
                                                                                gpui::Animation::new(std::time::Duration::from_millis(180))
                                                                                    .with_easing(gpui_kit::base::animation::cubic_bezier(0.4, 0.0, 0.2, 1.0)),
                                                                                |el, delta| {
                                                                                    el.opacity(0.35 + 0.65 * delta)
                                                                                        .mt(px((1.0 - delta) * 3.0))
                                                                                },
                                                                            )
                                                                            .into_any_element()
                                                                    };
                                                                    div()
                                                                        .h_flex()
                                                                        .items_center()
                                                                        .gap(composer_toolbar::CONTROL_GAP)
                                                                        .text_size(self.ui_text(13.))
                                                                        .line_height(relative(1.5))
                                                                        .whitespace_nowrap()
                                                                        .text_color(rgba(c.foreground_subtle))
                                                                        .child(animated_effort)
                                                                        .child(
                                                                            Icon::new(Glyph::ChevronDown)
                                                                                .size(px(13.))
                                                                                .flex_shrink_0()
                                                                                .text_color(rgba(c.foreground_subtlest)),
                                                                        )
                                                                })
                                                                .dropdown_menu_with_anchor(
                                                                    Anchor::BottomCenter,
                                                                    move |mut menu, _, _| {
                                                                        if pill_default.is_none() {
                                                                            let effort_app = app.clone();
                                                                            let def_lbl = if is_zh {
                                                                                cnx_runtime::ReasoningEffort::Default.label_zh()
                                                                            } else {
                                                                                cnx_runtime::ReasoningEffort::Default.label_en()
                                                                            };
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(def_lbl)
                                                                                    .checked(pill_current == cnx_runtime::ReasoningEffort::Default)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = effort_app.update(cx, |this, cx| {
                                                                                            this.set_reasoning_effort(cnx_runtime::ReasoningEffort::Default, cx);
                                                                                        });
                                                                                    }),
                                                                            );
                                                                        }
                                                                        for effort in pill_efforts.iter().copied() {
                                                                            let effort_app = app.clone();
                                                                            let base_lbl = if is_zh {
                                                                                effort.label_zh()
                                                                            } else {
                                                                                effort.label_en()
                                                                            };
                                                                            let lbl = if pill_default == Some(effort) {
                                                                                if is_zh {
                                                                                    format!("{base_lbl} (默认)")
                                                                                } else {
                                                                                    format!("{base_lbl} (Default)")
                                                                                }
                                                                            } else {
                                                                                base_lbl.to_string()
                                                                            };
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(lbl)
                                                                                    .checked(pill_current == effort)
                                                                                    .on_click(move |_, _, cx| {
                                                                                        let _ = effort_app.update(cx, |this, cx| {
                                                                                            this.set_reasoning_effort(effort, cx);
                                                                                        });
                                                                                    }),
                                                                            );
                                                                        }
                                                                        menu
                                                                    },
                                                                ),
                                                        )
                                                    })
                                                    .child(self.render_composer_extension_status_slot(c, cx))
                                                    .when(show_context_usage, |row| {
                                                        let pct = ctx_usage.usage_pct;
                                                        let warn = pct >= 75;
                                                        let ring_rgb = if pct >= 85 {
                                                            c.workflow_error
                                                        } else if pct >= 70 {
                                                            c.workflow_active
                                                        } else {
                                                            c.link
                                                        };
                                                        let ring_img = crate::brand_icons::context_ring_svg_image(pct, ring_rgb, is_dark);
                                                        let mcp_list = self.mcp_manager.server_summaries();
                                                        let mcp_connected = mcp_list.iter().filter(|s| s.3).count();
                                                        let used_compact = compact_token_count(ctx_usage.estimated_tokens);
                                                        let win_compact = compact_token_count(ctx_usage.context_window);
                                                        let used_num = used_compact.trim_end_matches(" tok");
                                                        let win_num = win_compact.trim_end_matches(" tok");
                                                        let tip = if is_zh {
                                                            format!(
                                                                "上下文 {used_num} / {win_num}（{pct}%） · ~${:.4} · 扩展服务 {mcp_connected}/{}（点击展开上下文透视）",
                                                                ctx_usage.estimated_cost_usd,
                                                                mcp_list.len(),
                                                            )
                                                        } else {
                                                            format!(
                                                                "{used_num} / {win_num} tokens ({pct}%) · ~${:.4} · MCP {mcp_connected}/{} (Click to inspect context)",
                                                                ctx_usage.estimated_cost_usd,
                                                                mcp_list.len(),
                                                            )
                                                        };
                                                        row.child(
                                                            Button::new("composer-context-usage")
                                                                .ghost()
                                                                .small()
                                                                .h(px(28.))
                                                                .px(px(6.))
                                                                .flex_shrink_0()
                                                                .tooltip(tip)
                                                                .child(
                                                                    div()
                                                                        .h_flex()
                                                                        .items_center()
                                                                        .gap(px(5.))
                                                                        .whitespace_nowrap()
                                                                        .child(
                                                                            gpui_kit::img(ring_img)
                                                                                .size(px(16.))
                                                                                .flex_shrink_0(),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(self.ui_text(11.))
                                                                                .font_medium()
                                                                                .font_features(crate::theme::tabular_nums())
                                                                                .text_color(if warn {
                                                                                    gpui::Hsla::from(rgb(c.workflow_error))
                                                                                } else {
                                                                                    gpui::Hsla::from(rgba(c.foreground_subtle))
                                                                                })
                                                                                .child(format!("{pct}%")),
                                                                        ),
                                                                )
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.toggle_context_xray_action(cx);
                                                                })),
                                                        )
                                                    })
                                                    .when_some(draft_meta_label, |row, label| {
                                                        row.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .whitespace_nowrap()
                                                                .px(px(4.))
                                                                .text_size(self.ui_text(10.5))
                                                                .text_color(rgba(c.foreground_subtlest))
                                                                .child(label),
                                                        )
                                                    })
                                                    .when(self.is_executing, |row| {
                                                        let input_empty = self
                                                            .input_state
                                                            .read(cx)
                                                            .value()
                                                            .trim()
                                                            .is_empty();
                                                        let mod_enter = format!(
                                                            "{}{}",
                                                            crate::ui_primitives::primary_modifier_label(),
                                                            crate::ui_primitives::enter_key_label()
                                                        );
                                                        let alt_enter = format!(
                                                            "Alt+{}",
                                                            crate::ui_primitives::enter_key_label()
                                                        );
                                                        let steer_tip = if is_zh {
                                                            format!(
                                                                "中途纠偏 (Tab / {mod_enter} / {alt_enter})：立即注入当前运行循环"
                                                            )
                                                        } else {
                                                            format!(
                                                                "Steer (Tab / {mod_enter} / {alt_enter}): inject into current turn"
                                                            )
                                                        };
                                                        row.child(
                                                            Button::new("steer-run")
                                                                .ghost()
                                                                .small()
                                                                .h(px(28.))
                                                                .px(px(8.))
                                                                .rounded(px(8.))
                                                                .flex_shrink_0()
                                                                .tooltip(steer_tip)
                                                                .child(
                                                                    div()
                                                                        .h_flex()
                                                                        .items_center()
                                                                        .gap(px(4.))
                                                                        .whitespace_nowrap()
                                                                        .text_size(self.ui_text(12.))
                                                                        .child(Icon::new(Glyph::ArrowUp).size(px(13.)).flex_shrink_0())
                                                                        .child(self.tr("纠偏", "Steer")),
                                                                )
                                                                .on_click(cx.listener(|this, _, window, cx| {
                                                                    this.steer_active_run(window, cx);
                                                                })),
                                                        )
                                                        .child(
                                                            composer_toolbar::icon_button(
                                                                "enqueue",
                                                                Glyph::Plus,
                                                            )
                                                            .ghost()
                                                            .accessibility_label(self.tr("加入待执行队列 (↵)", "Queue follow-up (Enter)"))
                                                            .tooltip(self.tr("加入待执行队列 (↵)", "Queue follow-up (Enter)"))
                                                            .disabled(
                                                                input_empty
                                                                    && attached_images.is_empty()
                                                                    && attached_pasted.is_empty()
                                                                    && self.active_draft_quote_chips().is_empty(),
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.enqueue_follow_up_prompt(
                                                                        desktop_state::QueuedPromptMode::AfterTurn,
                                                                        window,
                                                                        cx,
                                                                    )
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .child(if self.is_executing {
                                                        composer_toolbar::icon_button("stop", Glyph::Square)
                                                            .secondary()
                                                            .accessibility_label(self.tr("停止", "Stop"))
                                                            .tooltip(self.tr("停止", "Stop"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.stop_run(cx)
                                                            }))
                                                    } else {
                                                        let dark = Theme::global(cx).is_dark();
                                                        let brand_btn = if dark {
                                                            ButtonCustomVariant::new(cx)
                                                                .color(rgb(0xffffff).into())
                                                                .foreground(rgb(0x000000).into())
                                                                .hover(rgba(0xffffffcc).into())
                                                                .active(rgba(0xffffffe6).into())
                                                        } else {
                                                            ButtonCustomVariant::new(cx)
                                                                .color(rgb(0x000000).into())
                                                                .foreground(rgb(0xffffff).into())
                                                                .hover(rgba(0x000000cc).into())
                                                                .active(rgba(0x000000e6).into())
                                                        };
                                                        composer_toolbar::icon_button("send", Glyph::ArrowUp)
                                                            .custom(brand_btn)
                                                            .accessibility_label(self.t().send_btn)
                                                            .tooltip(self.t().send_btn)
                                                            .disabled(
                                                                self.input_state
                                                                    .read(cx)
                                                                    .value()
                                                                    .trim()
                                                                    .is_empty()
                                                                    && attached_images.is_empty()
                                                                    && attached_pasted.is_empty()
                                                                    && self.active_draft_quote_chips().is_empty(),
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.trigger_send(window, cx)
                                                                },
                                                            ))
                                                    }),
                                            ),
                                    ),
                            )
    }

    pub(super) fn extension_slot_glyph(icon_name: &str) -> Glyph {
        match crate::extension_slots::sanitize_extension_icon(icon_name) {
            "bell" => Glyph::Bell,
            "bot" | "sparkles" => Glyph::Sparkles,
            "clock" | "timer" => Glyph::Clock,
            "eye" => Glyph::Eye,
            "file-text" => Glyph::File,
            "git-branch" | "git-merge" | "git-pull-request" => Glyph::GitBranch,
            "globe" => Glyph::Globe,
            "info" => Glyph::Info,
            "terminal" | "cpu" => Glyph::Terminal,
            _ => Glyph::WandSparkles,
        }
    }

    fn render_composer_extension_status_slot(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slots = self.effective_extension_slots(
            crate::extension_slots::ExtensionSlotSurface::ComposerStatus,
        );
        if slots.is_empty() {
            return div().into_any_element();
        }
        let collapsed = self.aux_ui.composer_ext_status_collapsed;
        if let Some(reconnecting) = slots
            .iter()
            .find(|s| {
                self.aux_ui
                    .reconnecting_extension_ids
                    .contains(&s.extension_id)
            })
            .cloned()
        {
            let lbl = if self.language == Language::Chinese {
                format!("{} 正在重新连接…", reconnecting.title)
            } else {
                format!("{} reconnecting…", reconnecting.title)
            };
            return Button::new("composer-ext-slot-reconnecting")
                .ghost()
                .xsmall()
                .h(px(24.))
                .px(px(7.))
                .rounded_full()
                .disabled(true)
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(self.ui_text(11.))
                        .text_color(rgb(c.workflow_active))
                        .child(Icon::new(Glyph::RotateCcw).size(px(11.)))
                        .child(lbl),
                )
                .into_any_element();
        }
        let stopped_slot = slots.iter().find(|s| s.needs_reload_action()).cloned();
        if let Some(stopped) = stopped_slot {
            let reload_id = stopped.extension_id.clone();
            let lbl = if self.language == Language::Chinese {
                format!("{} 已停止 · 重载", stopped.title)
            } else {
                format!("{} stopped · Reload", stopped.title)
            };
            return Button::new("composer-ext-slot-reload")
                .ghost()
                .xsmall()
                .h(px(24.))
                .px(px(7.))
                .rounded_full()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(self.ui_text(11.))
                        .text_color(rgb(c.workflow_active))
                        .child(Icon::new(Glyph::RotateCcw).size(px(11.)))
                        .child(lbl),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reload_extension_slot(reload_id.clone(), cx);
                }))
                .into_any_element();
        }
        let primary = &slots[0];
        let glyph = Self::extension_slot_glyph(primary.resolved_icon());
        let badge_txt = primary.badge.format_label();
        let pill_label = if collapsed {
            format!("{}", slots.len())
        } else {
            let head = primary
                .status_pill_text
                .as_deref()
                .unwrap_or(primary.title.as_str());
            if slots.len() > 1 {
                format!("{head} +{}", slots.len() - 1)
            } else {
                head.to_string()
            }
        };
        let tip = if self.language == Language::Chinese {
            "扩展状态槽（点击折叠/展开紧凑胶囊）"
        } else {
            "Extension status slot (click to collapse or expand)"
        };
        Button::new("composer-ext-status-pill")
            .ghost()
            .xsmall()
            .h(px(24.))
            .px(px(6.))
            .rounded_full()
            .tooltip(tip)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(self.ui_text(11.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(Icon::new(glyph).size(px(12.)))
                    .child(pill_label)
                    .when_some(badge_txt, |d, b| {
                        d.child(
                            div()
                                .px(px(4.))
                                .rounded_full()
                                .bg(rgba(c.progress_surface))
                                .text_size(px(9.5))
                                .text_color(rgb(c.progress_foreground))
                                .child(b),
                        )
                    }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.aux_ui.composer_ext_status_collapsed =
                    !this.aux_ui.composer_ext_status_collapsed;
                this.notify_composer(cx);
            }))
            .into_any_element()
    }
}
