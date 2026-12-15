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
            conversation_composer_width(content_width)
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
                            let q_low = query.trim().to_lowercase();
                            let mut dyn_hits: Vec<(String, String)> = Vec::new();
                            if let Some((_, ref subagents_arc)) = subagents_opt {
                                for sa in &subagents_arc.0 {
                                    let sa_desc = sa.localized_description(is_zh);
                                    let matches = q_low.is_empty()
                                        || contains_ignore_case(&sa.name, &q_low)
                                        || contains_ignore_case(sa_desc, &q_low)
                                        || ((q_low.starts_with("@agent")
                                            || q_low.starts_with("agent"))
                                            && contains_ignore_case(
                                                &format!("@agent:{}", sa.name),
                                                &q_low,
                                            ));
                                    if matches {
                                        dyn_hits.push((
                                            format!("@agent:{}", sa.name),
                                            sa_desc.to_string(),
                                        ));
                                    }
                                }
                            }
                            for doc in &self.sync_remote.cached_docs {
                                let matches = q_low.is_empty()
                                    || contains_ignore_case(&doc.slug, &q_low)
                                    || contains_ignore_case(&doc.title, &q_low)
                                    || ((q_low.starts_with("@doc") || q_low.starts_with("doc"))
                                        && contains_ignore_case(
                                            &format!("@doc:{}", doc.slug),
                                            &q_low,
                                        ));
                                if matches {
                                    dyn_hits
                                        .push((format!("@doc:{}", doc.slug), doc.title.clone()));
                                }
                            }
                            for (server_id, _server_name, res) in self.mcp_manager.all_resources() {
                                let desc = if res.name.is_empty() {
                                    &res.description
                                } else {
                                    &res.name
                                };
                                let matches = q_low.is_empty()
                                    || contains_ignore_case(server_id.as_str(), &q_low)
                                    || contains_ignore_case(&res.uri, &q_low)
                                    || contains_ignore_case(desc, &q_low)
                                    || ((q_low.starts_with("@mcp") || q_low.starts_with("mcp"))
                                        && contains_ignore_case(
                                            &format!("@mcp:{}:{}", server_id, res.uri),
                                            &q_low,
                                        ));
                                if matches {
                                    dyn_hits.push((
                                        format!("@mcp:{}:{}", server_id, res.uri),
                                        desc.clone(),
                                    ));
                                }
                            }
                            for sym in mentions::filter_workspace_symbols(
                                &self.ws_index.workspace_symbols,
                                query,
                            ) {
                                let tok =
                                    format!("@sym:{}:{}:{}", sym.file_path, sym.line, sym.name);
                                let desc = format!(
                                    "{} {} ({}:{})",
                                    sym.kind, sym.name, sym.file_path, sym.line
                                );
                                dyn_hits.push((tok, desc));
                            }
                            if q_low.starts_with("app")
                                || q_low.starts_with("@app")
                                || q_low == "notes"
                                || q_low == "safari"
                                || q_low == "simulator"
                                || q_low == "xcode"
                                || q_low == "chrome"
                            {
                                let app_candidates: &[(&str, &str, &str)] = &[
                                    (
                                        "@app:Simulator",
                                        "iOS / watchOS Simulator (后台操控)",
                                        "iOS Simulator (background control)",
                                    ),
                                    (
                                        "@app:Safari",
                                        "Safari 浏览器窗口 (后台操控)",
                                        "Safari window (background control)",
                                    ),
                                    (
                                        "@app:Google_Chrome",
                                        "Google Chrome 窗口 (后台操控)",
                                        "Google Chrome (background control)",
                                    ),
                                    (
                                        "@app:Notes",
                                        "macOS 备忘录 Notes (后台操控)",
                                        "macOS Notes (background control)",
                                    ),
                                    (
                                        "@app:Xcode",
                                        "Xcode 窗口 (后台操控)",
                                        "Xcode window (background control)",
                                    ),
                                ];
                                for (tok, dzh, den) in app_candidates {
                                    if q_low.is_empty()
                                        || contains_ignore_case(tok, &q_low)
                                        || q_low == "app"
                                        || q_low == "app:"
                                    {
                                        let desc = if is_zh { *dzh } else { *den };
                                        dyn_hits.push(((*tok).to_string(), desc.to_string()));
                                    }
                                }
                            }
                            if let Some(ref snap) = self.codex_eco.codex_plugins {
                                for plug in &snap.plugins {
                                    let tok = format!("@plugin/{}", plug.name);
                                    let desc = if !plug.manifest.description.trim().is_empty() {
                                        plug.manifest.description.clone()
                                    } else if is_zh {
                                        format!("Codex 插件 · {} 项技能", plug.skills.len())
                                    } else {
                                        format!("Codex Plugin · {} skill(s)", plug.skills.len())
                                    };
                                    if q_low.is_empty()
                                        || contains_ignore_case(&tok, &q_low)
                                        || contains_ignore_case(&plug.id, &q_low)
                                        || contains_ignore_case(&desc, &q_low)
                                        || q_low.starts_with("plug")
                                    {
                                        dyn_hits.push((tok, desc));
                                    }
                                }
                            }
                            dyn_hits.truncate(8);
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
        dock.child(col.child(shell)).into_any_element()
    }
}
