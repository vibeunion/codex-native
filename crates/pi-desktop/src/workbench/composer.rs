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
            .any(|message| message.role != pi_agent_core::Role::System);
        // native desktop: draft composer is max-w-2xl; an existing conversation uses the
        // same responsive content column as the timeline (896px wide, then 1152px
        // once the 1280px status-panel breakpoint applies).
        let target_width = if empty {
            content_width.min(px(672.))
        } else {
            conversation_composer_width(content_width)
        };
        let compact = content_width < px(680.);
        let token_label = if compact {
            compact_token_count(self.tokens_used)
        } else {
            format!("{} tokens", self.tokens_used)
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
        let model_label = if empty && self.model_identifier.is_empty() {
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
        let reasoning_label = if is_zh {
            self.preferences.reasoning_effort.label_zh()
        } else {
            self.preferences.reasoning_effort.label_en()
        };
        let plan_active = self.is_plan_mode_active();
        let show_plan_approve_bar = plan_active
            && !self.is_executing
            && self
                .session
                .messages
                .iter()
                .any(|m| m.role == pi_agent_core::Role::Assistant);
        let plan_pill_width = if toolbar_mode_extra_fits(surface_width) {
            px(148.)
        } else {
            px(64.)
        };
        let toolbar_fit = composer_toolbar::fit(
            (surface_width - px(26.) - plan_pill_width).max(px(0.)),
            shaped_text_width(
                window,
                mode_label,
                self.ui_text(14.),
                gpui::FontWeight::NORMAL,
            ),
            shaped_text_width(
                window,
                &model_label,
                self.ui_text(14.),
                gpui::FontWeight::NORMAL,
            ),
            (self.tokens_used > 0).then(|| {
                shaped_text_width(
                    window,
                    &token_label,
                    self.ui_text(12.),
                    gpui::FontWeight::NORMAL,
                )
            }),
            self.is_executing,
        );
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
                surface_width,
                mode_label,
                model_label,
                reasoning_label,
                token_label,
                plan_active,
                toolbar_fit,
            },
            c,
            cx,
        );
        dock.child(col.child(shell)).into_any_element()
    }
}
