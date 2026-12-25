use super::*;

pub(crate) fn estimate_draft_tokens(text: &str) -> usize {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let mut ascii_chars = 0usize;
    let mut non_ascii_chars = 0usize;
    for ch in trimmed.chars() {
        if ch.is_ascii() {
            ascii_chars += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    let est = ascii_chars.div_ceil(4) + (non_ascii_chars * 3).div_ceil(2);
    est.max(1)
}

impl PiDesktopApp {
    pub(crate) fn composer(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let empty = !self
            .session
            .messages
            .iter()
            .any(|message| message.role != cnx_runtime::Role::System);
        let target_width = if empty {
            content_width.min(px(672.))
        } else {
            crate::ui_primitives::conversation_composer_width_with_max(
                content_width,
                self.preferences.max_conversation_width_px,
            )
        };
        let mode_label = policy_mode_label(
            self.preferences.policy_profile,
            self.language == Language::Chinese,
        );
        let draft_text = self.input_state.read(cx).value().to_string();
        let active_slash_q = (!self.is_executing)
            .then(|| extract_active_slash_query(&draft_text))
            .flatten();
        let active_mention = (!self.is_executing && active_slash_q.is_none())
            .then(|| mentions::extract_active_mention(&draft_text))
            .flatten();
        // Suggestions only show while the composer is focused and the pointer
        // has not left the composer/popup area (#423).
        let input_focused = self
            .input_state
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let popup_data = (input_focused && !self.aux_ui.composer_suggestions_dismissed)
            .then(|| self.composer_popup_data(&draft_text, active_slash_q, active_mention, cx))
            .flatten();
        let model_label = if self.provider_ui.provider_registry.active_model().is_none()
            && self.api_key.trim().is_empty()
        {
            self.tr("管理模型", "Manage Models").to_string()
        } else {
            self.current_model()
        };
        // Both column modes spend 32px on gutters and 26px on shell padding/border.
        let surface_width = if empty {
            target_width.min((content_width - px(32.)).max(px(0.)))
        } else {
            target_width - px(32.)
        };
        let is_zh = self.language == Language::Chinese;
        let active_caps = self.active_model_capabilities();
        let show_reasoning_picker = active_caps.supports_reasoning();
        let displayed_effort =
            active_caps.effective_display_effort(self.effective_reasoning_effort());
        let reasoning_label = if is_zh {
            displayed_effort.label_zh()
        } else {
            displayed_effort.label_en()
        };
        let reasoning_picker_width = if show_reasoning_picker {
            shaped_text_width(
                window,
                reasoning_label,
                self.ui_text(13.),
                gpui::FontWeight::NORMAL,
            )
            .ceil()
                + px(34.)
                + composer_toolbar::CONTROL_GAP
        } else {
            px(0.)
        };
        let plan_active = self.is_plan_mode_active();
        let show_plan_approve_bar = plan_active
            && !self.is_executing
            && self.task_states.get(&self.session.id).is_some_and(|state| {
                state.plan_candidate.is_some() || state.approved_plan.is_some()
            });
        let show_context_usage = !empty;
        let ctx_usage = self.cached_context_usage(&self.effective_model_id());
        let pct_label = format!("{}%", ctx_usage.usage_pct);
        let draft_tok = estimate_draft_tokens(&draft_text);
        let draft_lines = if draft_text.is_empty() {
            0usize
        } else {
            draft_text.lines().count().max(1)
        };
        // Inserting a side-chat reference must not change the composer toolbar.
        let has_side_chat_reference = draft_text.contains("[Side-Chat Reference]");
        let draft_meta_label = (!has_side_chat_reference && (draft_tok >= 200 || draft_lines >= 4))
            .then(|| format!("~{} · {}L", compact_token_count(draft_tok), draft_lines));
        let context_usage_width = if show_context_usage {
            px(43.)
                + shaped_text_width(
                    window,
                    &pct_label,
                    self.ui_text(11.),
                    gpui::FontWeight::NORMAL,
                )
                .ceil()
                + composer_toolbar::CONTROL_GAP
        } else {
            px(0.)
        };
        let draft_meta_width = draft_meta_label.as_ref().map_or(px(0.), |lbl| {
            shaped_text_width(window, lbl, self.ui_text(10.5), gpui::FontWeight::NORMAL).ceil()
                + px(10.)
                + composer_toolbar::CONTROL_GAP
        });
        let executing_extra_width = if self.is_executing {
            let steer_label = self.tr("纠偏", "Steer");
            px(37.)
                + shaped_text_width(
                    window,
                    steer_label,
                    self.ui_text(12.),
                    gpui::FontWeight::NORMAL,
                )
                .ceil()
                + composer_toolbar::CONTROL_GAP
                + composer_toolbar::ACTION_SIZE
                + composer_toolbar::CONTROL_GAP
        } else {
            px(0.)
        };
        let trailing_extras_width =
            reasoning_picker_width + context_usage_width + executing_extra_width;
        let toolbar_available = (surface_width - px(26.)).max(px(0.));
        let mode_label_width = shaped_text_width(
            window,
            mode_label,
            self.ui_text(14.),
            gpui::FontWeight::NORMAL,
        );
        let model_label_width = shaped_text_width(
            window,
            &model_label,
            self.ui_text(13.5),
            gpui::FontWeight::MEDIUM,
        ) + px(22.);
        let toolbar_fit = composer_toolbar::fit(
            toolbar_available,
            mode_label_width,
            model_label_width,
            trailing_extras_width,
        );
        // The token/line readout is optional chrome: it may use leftover space,
        // but must never collapse the mode or model controls.
        let show_draft_meta = draft_meta_label.is_some()
            && toolbar_fit.remaining_width(
                toolbar_available,
                mode_label_width,
                trailing_extras_width,
            ) >= draft_meta_width;
        let draft_meta_label = draft_meta_label.filter(|_| show_draft_meta);
        let dock = composer_dock(empty)
            .children(self.approval_card(target_width, empty, c, cx))
            .children(self.composer_user_question_card(target_width, c, cx))
            .children(self.run_notice(target_width, empty, c, cx));
        let dock =
            self.append_composer_dock_overlays(dock, target_width, show_plan_approve_bar, c, cx);
        let col = self.append_composer_suggestions_and_header(
            composer_column(target_width, empty),
            empty,
            &draft_text,
            popup_data.as_ref(),
            c,
            cx,
        );
        let shell = self.composer_input_shell(
            composer_footer::ComposerShellParams {
                mode_label,
                model_label,
                reasoning_label,
                displayed_effort,
                supported_efforts: active_caps.supported_reasoning_efforts,
                default_effort: active_caps.default_reasoning_effort,
                ctx_usage,
                show_context_usage,
                draft_meta_label,
                plan_active,
                toolbar_fit,
            },
            c,
            cx,
        );
        let sl_mode = self.preferences.statusline_mode.trim();
        let show_statusline = !sl_mode.is_empty() && !sl_mode.eq_ignore_ascii_case("off");
        let mut col_with_shell = col.child(shell);
        if show_statusline {
            let mcp_list = self.mcp_manager.server_summaries();
            let mcp_connected = mcp_list.iter().filter(|s| s.3).count();
            let mcp_tools: usize = mcp_list.iter().filter(|s| s.3).map(|s| s.2).sum();
            let today_str = desktop_state::today_utc_date();
            let month_prefix = today_str.get(..7).unwrap_or(today_str.as_str());
            let today_usd: f64 = self
                .aux_ui
                .usage_ledger
                .iter()
                .filter(|e| e.date == today_str)
                .map(|e| e.cost_usd)
                .sum();
            let month_usd: f64 = self
                .aux_ui
                .usage_ledger
                .iter()
                .filter(|e| e.date.starts_with(month_prefix))
                .map(|e| e.cost_usd)
                .sum();
            let warn_opt = desktop_state::check_budget_threshold_warning_localized(
                &self.preferences.budget,
                month_usd,
                today_usd,
                ctx_usage.estimated_cost_usd,
                self.preferences.session_budget_usd,
                is_zh,
            );
            let branch = if self.review.active_branch.trim().is_empty() {
                "HEAD"
            } else {
                self.review.active_branch.as_str()
            };
            let armed = self.aux_ui.armed_goal_sessions.contains(&self.session.id);
            let persistent = self
                .aux_ui
                .persistent_goal_sessions
                .contains(&self.session.id);
            let explicit_bar = matches!(sl_mode, "mcp" | "cost" | "full");
            let show_quiet_bar = explicit_bar || armed || persistent || warn_opt.is_some();
            if show_quiet_bar {
                let mut segs: Vec<String> = Vec::new();
                if explicit_bar {
                    segs.push(format!(
                        "MCP {mcp_connected}/{} ({mcp_tools} tools)",
                        mcp_list.len()
                    ));
                    if sl_mode != "mcp" {
                        segs.push(format!("Month ${month_usd:.3}"));
                    }
                    if sl_mode == "full" {
                        segs.push(format!("Git {branch}"));
                        segs.push(format!("Docs {}", self.sync_remote.cached_docs.len()));
                    }
                }
                if let Some(ref w) = warn_opt {
                    segs.push(w.clone());
                }
                let bar_color = if warn_opt.is_some() {
                    gpui::Hsla::from(rgb(c.workflow_active))
                } else {
                    gpui::Hsla::from(rgba(c.foreground_subtlest))
                };
                col_with_shell = col_with_shell.child(
                    div()
                        .id("composer-custom-statusline")
                        .w_full()
                        .px(px(10.))
                        .pt(px(5.))
                        .h_flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(self.ui_text(11.))
                        .font_features(crate::theme::tabular_nums())
                        .text_color(bar_color)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlay_ui.ephemeral_slash_card =
                                if this.overlay_ui.ephemeral_slash_card
                                    == Some(crate::ui_state::EphemeralSlashCard::Status)
                                {
                                    None
                                } else {
                                    Some(crate::ui_state::EphemeralSlashCard::Status)
                                };
                            cx.notify();
                        }))
                        .when(armed, |bar| {
                            bar.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_color(rgb(c.link))
                                    .child(crate::brand_icons::vector_micro_icon(
                                        crate::brand_icons::VectorMicroGlyph::Target,
                                        11.,
                                        c.link,
                                    ))
                                    .child(self.tr("目标预备", "Goal Armed")),
                            )
                        })
                        .when(persistent, |bar| {
                            bar.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_color(rgb(c.accent_green))
                                    .child(
                                        Icon::new(Glyph::RotateCcw)
                                            .size(px(11.))
                                            .text_color(rgb(c.accent_green)),
                                    )
                                    .child("Persistent"),
                            )
                        })
                        .when(!segs.is_empty(), |bar| {
                            bar.child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(segs.join("  ·  ")),
                            )
                        }),
                );
            }
        }
        dock.child(col_with_shell).into_any_element()
    }
}
