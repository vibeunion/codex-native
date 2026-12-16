use super::*;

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
        let is_zh = self.language == Language::Chinese;
        let popup_data: Option<Arc<ComposerPopupData>> = if active_slash_q.is_none()
            && active_mention.is_none()
        {
            None
        } else {
            let subagents_opt =
                if matches!(active_mention, Some(mentions::ActiveMention::File { .. })) {
                    Some(self.cached_subagent_profiles(cx))
                } else {
                    None
                };
            let subagents_ver = subagents_opt.as_ref().map_or(0, |(v, _)| *v);
            let custom_prompts_len = self.skill_prompt.custom_prompts.len();
            let skills_len = self.skill_registry.all().len();
            let cached_docs_len = self.sync_remote.cached_docs.len();
            let workspace_files_len = self.ws_index.workspace_files.len();
            let workspace_symbols_len = self.ws_index.workspace_symbols.len();
            let now = std::time::Instant::now();
            let cached = {
                let guard = self.caches.composer_popup_cache.borrow();
                guard
                    .as_ref()
                    .filter(|c| {
                        c.draft_text == draft_text
                            && c.custom_prompts_len == custom_prompts_len
                            && c.skills_len == skills_len
                            && c.cached_docs_len == cached_docs_len
                            && c.workspace_files_len == workspace_files_len
                            && c.workspace_symbols_len == workspace_symbols_len
                            && c.subagents_ver == subagents_ver
                            && c.is_zh == is_zh
                            && now.duration_since(c.built_at) < std::time::Duration::from_secs(2)
                    })
                    .map(|c| Arc::clone(&c.data))
            };
            if let Some(hit) = cached {
                Some(hit)
            } else {
                let mut data = ComposerPopupData::default();
                if let Some(query) = active_slash_q {
                    data.slash_suggestions =
                        filter_slash_commands(query).into_iter().take(6).collect();
                    let q = query.trim().to_lowercase();
                    data.custom_slash_suggestions = self
                        .skill_prompt
                        .custom_prompts
                        .iter()
                        .filter(|p| {
                            q.is_empty()
                                || contains_ignore_case(&p.name, &q)
                                || contains_ignore_case(&p.description, &q)
                        })
                        .take(5)
                        .cloned()
                        .collect();
                    let check_mcp_prefix = q.starts_with("mcp") || q.contains(':');
                    data.mcp_slash_suggestions = self
                        .mcp_manager
                        .all_prompts()
                        .into_iter()
                        .filter(|(server_id, server_name, p)| {
                            if q.is_empty() {
                                return true;
                            }
                            contains_ignore_case(server_name, &q)
                                || contains_ignore_case(&p.name, &q)
                                || contains_ignore_case(&p.description, &q)
                                || (check_mcp_prefix
                                    && contains_ignore_case(
                                        &format!("mcp:{}:{}", server_id, p.name),
                                        &q,
                                    ))
                        })
                        .take(6)
                        .collect();
                }
                if data.slash_suggestions.is_empty()
                    && data.custom_slash_suggestions.is_empty()
                    && data.mcp_slash_suggestions.is_empty()
                {
                    match active_mention {
                        Some(mentions::ActiveMention::Skill { token_start, query }) => {
                            data.skill_mention_token = Some(token_start);
                            data.skill_suggestions =
                                mentions::filter_skills(self.skill_registry.all(), query)
                                    .into_iter()
                                    .cloned()
                                    .collect();
                        }
                        Some(mentions::ActiveMention::File { token_start, query }) => {
                            let dyn_hits = mentions::build_dynamic_at_suggestions(
                                mentions::DynamicAtSuggestionInputs {
                                    query,
                                    is_zh,
                                    subagents: subagents_opt
                                        .as_ref()
                                        .map(|(_, arc)| arc.0.as_slice()),
                                    cached_docs: &self.sync_remote.cached_docs,
                                    mcp_resources: self.mcp_manager.all_resources(),
                                    workspace_symbols: &self.ws_index.workspace_symbols,
                                    codex_plugins: self.codex_eco.codex_plugins.as_ref(),
                                },
                            );
                            data.file_mention_token = Some(token_start);
                            data.virtual_mention_suggestions =
                                mentions::filter_virtual_mentions(query);
                            data.dynamic_at_suggestions = dyn_hits;
                            data.file_suggestions = mentions::filter_workspace_files(
                                &self.ws_index.workspace_files,
                                query,
                            )
                            .into_iter()
                            .map(str::to_string)
                            .collect();
                        }
                        None => {}
                    }
                }
                let arc = Arc::new(data);
                *self.caches.composer_popup_cache.borrow_mut() = Some(CachedComposerPopup {
                    draft_text: draft_text.clone(),
                    custom_prompts_len,
                    skills_len,
                    cached_docs_len,
                    workspace_files_len,
                    workspace_symbols_len,
                    subagents_ver,
                    is_zh,
                    built_at: now,
                    data: Arc::clone(&arc),
                });
                Some(arc)
            }
        };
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
            && self
                .session
                .messages
                .iter()
                .any(|m| m.role == cnx_runtime::Role::Assistant);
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
            self.ui_text(14.),
            gpui::FontWeight::NORMAL,
        );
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
            let mut segs: Vec<String> = Vec::new();
            segs.push(format!(
                "MCP {mcp_connected}/{} ({mcp_tools} tools)",
                mcp_list.len()
            ));
            if sl_mode != "mcp" {
                segs.push(format!("Month ${month_usd:.3}"));
            }
            if sl_mode == "full" || sl_mode == "default" {
                segs.push(format!("Git {branch}"));
            }
            if sl_mode == "full" {
                segs.push(format!("Docs {}", self.sync_remote.cached_docs.len()));
            }
            if armed {
                segs.push(self.tr("🎯 目标预备", "🎯 Goal Armed").to_string());
            }
            if persistent {
                segs.push("🔄 Persistent".to_string());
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
                    .pt(px(4.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .text_size(self.ui_text(11.))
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
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(segs.join("  ·  ")),
                    ),
            );
        }
        dock.child(col_with_shell).into_any_element()
    }
}
