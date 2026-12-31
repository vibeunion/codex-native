use super::*;

impl PiDesktopApp {
    pub fn open_html_preview(&self, content: &str, window: &mut Window, cx: &mut Context<Self>) {
        let is_dark = self.theme_preference == ThemePreference::Dark;
        let colors = if is_dark {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let owned_content = content.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { open_html_artifact(&owned_content, is_dark, &colors) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match res {
                Ok(_) => window.remove_notification::<HtmlPreviewNotice>(cx),
                Err(error) => window.push_notification(
                    Notification::error(format!(
                        "{}: {error}",
                        this.tr("产物打开失败", "Could not open artifact")
                    ))
                    .id::<HtmlPreviewNotice>()
                    .autohide(false),
                    cx,
                ),
            });
        })
        .detach();
    }

    pub fn handle_generative_ui_action(
        &mut self,
        action: &crate::generative_ui::UiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(widget_id) = action.id.strip_prefix("widget_tweak_reset:") {
            let controls: Vec<crate::widget_state_model::TweakControlSpec> = action
                .payload
                .as_ref()
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            self.aux_ui.widget_states.reset_widget(
                &self.session.id,
                widget_id,
                widget_id,
                &controls,
            );
            self.session.widget_states = self
                .aux_ui
                .widget_states
                .export_session_json(&self.session.id);
            self.session.updated_at = desktop_state::now() as i64 * 1000;
            self.persist_active_session();
            self.aux_ui.last_thread_interaction_at = Some(std::time::Instant::now());
            self.status_message = self
                .tr(
                    "已重置组件交互参数（将在下一轮发送时同步给模型）",
                    "Reset widget parameters locally (will sync on next message)",
                )
                .into();
            self.notify_transcript(cx);
            cx.notify();
            return;
        }
        if action.id.starts_with("widget_tweak_set:") {
            if let Some(payload) = &action.payload {
                let widget_id = payload
                    .get("widget_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("widget");
                let title = payload
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or(widget_id);
                let param_key = payload
                    .get("param_key")
                    .and_then(|v| v.as_str())
                    .unwrap_or("value");
                let next_val = payload
                    .get("next_value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let controls: Vec<crate::widget_state_model::TweakControlSpec> = payload
                    .get("controls")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                self.aux_ui.widget_states.apply_control_change(
                    &self.session.id,
                    widget_id,
                    title,
                    &controls,
                    param_key,
                    next_val.clone(),
                );
                self.session.widget_states = self
                    .aux_ui
                    .widget_states
                    .export_session_json(&self.session.id);
                self.session.updated_at = desktop_state::now() as i64 * 1000;
                self.persist_active_session();
                self.aux_ui.last_thread_interaction_at = Some(std::time::Instant::now());
                self.status_message = if self.language == Language::Chinese {
                    format!("已更新参数 {param_key} = {next_val}（本地暂存，不自动发送）")
                } else {
                    format!("Updated {param_key} = {next_val} locally (synced on next send)")
                };
                self.notify_transcript(cx);
                cx.notify();
            }
            return;
        }

        // 1. If copy_text is present, copy directly to system clipboard
        if let Some(text) = &action.copy_text {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
            self.status_message = format!("已复制【{}】到剪贴板", action.label);
            cx.notify();
            return;
        }

        // 2. If url is present, open in default browser
        if let Some(url) = &action.url {
            if let Err(error) = crate::open_external::open_external_url(url) {
                self.run_error = Some(error.to_string());
                self.status_message = self.tr("链接打开失败", "Could not open link").into();
                cx.notify();
            }
            return;
        }

        // 3. Artifact sidebar or web window actions
        if let Some(payload) = &action.payload {
            if let Some(act) = payload.get("action").and_then(|v| v.as_str()) {
                if act == "open_sidebar" {
                    let id = payload
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&action.id);
                    let title = payload
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&action.label);
                    let kind = payload
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("code");
                    let content = payload
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    self.artifact_pane = Some(crate::ArtifactPaneState {
                        id: id.to_string(),
                        title: title.to_string(),
                        kind: kind.to_string(),
                        content: content.to_string(),
                    });
                    self.artifact_visible = true;
                    self.review_ui.review_visible = true;
                    self.overlay_ui.right_panel_tab = RightPanelTab::Summary;
                    self.overlay_ui.summary_section_filter = 3;
                    self.status_message = format!("已在侧边栏打开产物【{}】", title);
                    cx.notify();
                    return;
                } else if act == "open_web_window" {
                    let content = payload
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    self.open_html_preview(content, window, cx);
                    return;
                } else if act == "mermaid_export_svg" {
                    let raw_id = payload
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("diagram");
                    let svg = payload
                        .get("svg")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if !svg.is_empty() {
                        let safe_id: String = raw_id
                            .chars()
                            .map(|c| {
                                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                                    c
                                } else {
                                    '_'
                                }
                            })
                            .collect();
                        let dir = self.active_workspace_dir().join(".codex").join("diagrams");
                        let target = dir.join(format!("{safe_id}.svg"));
                        cx.spawn(async move |this, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move {
                                    std::fs::create_dir_all(&dir)
                                        .and_then(|_| std::fs::write(&target, &svg))
                                        .map(|()| target)
                                })
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                match res {
                                    Ok(target) => {
                                        this.status_message =
                                            format!("Exported SVG: {}", target.display());
                                    }
                                    Err(err) => {
                                        this.run_error = Some(format!("SVG export failed: {err}"));
                                    }
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                    return;
                }
            }
        }

        // 3. Prompt dispatch to Agent
        let prompt = if let Some(p) = &action.prompt {
            p.clone()
        } else if let Some(payload) = &action.payload {
            format!("已执行操作【{}】(参数: {})", action.label, payload)
        } else {
            format!("已执行操作【{}】(ID: {})", action.label, action.id)
        };

        self.input_state.update(cx, |input, cx| {
            input.set_value(prompt, window, cx);
        });
        self.trigger_send(window, cx);
    }

    #[cfg(feature = "nsh-ui")]
    pub fn start_nsh_submission_poller(&mut self, window: &Window, cx: &mut Context<Self>) {
        self._nsh_submission_poll = Some(cx.spawn_in(window, async move |this, cx| {
            let mut last_seq = cnx_runtime::tools::nsh_ui::submission_seq();
            let mut idle_ticks: u32 = 0;
            loop {
                let wait_ms = if idle_ticks >= 25 { 1000 } else { 120 };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(wait_ms))
                    .await;
                let cur_seq = cnx_runtime::tools::nsh_ui::submission_seq();
                if cur_seq == last_seq {
                    idle_ticks = idle_ticks.saturating_add(1);
                    continue;
                }
                idle_ticks = 0;
                last_seq = cur_seq;
                let submissions = cnx_runtime::tools::nsh_ui::drain_submissions();
                if submissions.is_empty() {
                    continue;
                }
                if this
                    .update_in(cx, |this, _window, cx| {
                        for sub in submissions {
                            this.handle_nsh_ui_submission(sub, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    #[cfg(feature = "nsh-ui")]
    pub fn handle_nsh_ui_submission(
        &mut self,
        submission: cnx_runtime::tools::nsh_ui::NshAgentSubmission,
        cx: &mut Context<Self>,
    ) {
        let prompt = format!(
            "[NSH UI 操作回调] action={} payload={}",
            submission.action_id, submission.payload_json
        );
        if self.is_session_executing(&self.session.id) {
            self.follow_up_queues
                .entry(self.session.id.clone())
                .or_default()
                .push(desktop_state::QueuedPromptItem {
                    id: desktop_state::new_id(),
                    text: prompt,
                    mode: desktop_state::QueuedPromptMode::AfterTurn,
                    skills: Vec::new(),
                    files: Vec::new(),
                    images: Vec::new(),
                    enqueued_after_message_id: self.session.messages.last().map(|m| m.id.clone()),
                });
            self.status_message = format!("已排队 NSH UI 回调【{}】", submission.action_id);
            self.persist_active_session();
            cx.notify();
            return;
        }
        self.status_message = format!("已派发 NSH UI 回调【{}】", submission.action_id);
        self.submit_prompt(prompt, cx);
    }

    pub fn compact_active_session(&mut self, instructions: Option<String>, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        #[cfg(feature = "codex-harness")]
        if let (Some(tid), Some(bin)) = (
            self.session
                .codex_thread_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            self.native_ui
                .codex_engine_status
                .official_app_server_binary()
                .map(|p| p.to_path_buf()),
        ) {
            let ws = self.active_workspace_dir();
            self.runtime.spawn(async move {
                let _ = cnx_runtime::compact_codex_thread_via_app_server(&bin, &ws, &tid).await;
            });
        }
        let routed = self
            .preferences
            .model_routing
            .compact_model
            .trim()
            .to_string();
        let target = if !routed.is_empty() {
            self.resolve_routed_model_target(&routed)
                .or_else(|| self.resolve_basic_model_config())
        } else {
            self.resolve_basic_model_config()
        };
        let options = cnx_runtime::compact::ManualCompactOptions {
            instructions,
            ..Default::default()
        };

        if let Some((cfg, headers)) = target {
            let mut msgs_snapshot = self.session.messages.clone();
            let target_session_id = self.session.id.clone();
            let client = cnx_runtime::LlmClient::new()
                .with_extra_headers(headers)
                .with_reasoning_effort(self.effective_reasoning_effort());
            self.status_message = self
                .tr(
                    "正在使用模型生成语义上下文压缩摘要...",
                    "Compacting context semantically via LLM...",
                )
                .into();
            let routed_label = if routed.is_empty() {
                cfg.model.clone()
            } else {
                routed
            };
            let task = self.runtime.spawn(async move {
                let report = cnx_runtime::compact::compact_conversation_with_llm(
                    &client,
                    &cfg,
                    &mut msgs_snapshot,
                    &options,
                )
                .await;
                (msgs_snapshot, report)
            });
            cx.spawn(async move |this, cx| {
                if let Ok((compacted_msgs, report)) = task.await {
                    let _ = this.update(cx, |this, cx| {
                        if this.session.id == target_session_id && !this.is_executing {
                            this.session.messages = compacted_msgs;
                            this.tokens_used = report.post_tokens;
                            let mut status = if report.compacted_turns == 0
                                && report.cleared_tool_results == 0
                            {
                                this.tr(
                                    "上下文已足够精简，无需压缩。",
                                    "Context is already compact; no changes made.",
                                )
                                .to_string()
                            } else if this.language == Language::Chinese {
                                format!(
                                    "已压缩上下文：{} → {} tokens（折叠 {} 轮）",
                                    report.pre_tokens, report.post_tokens, report.compacted_turns
                                )
                            } else {
                                format!(
                                    "Compacted context: {} → {} tokens ({} turns folded)",
                                    report.pre_tokens, report.post_tokens, report.compacted_turns
                                )
                            };
                            if !routed_label.is_empty() {
                                status.push_str(&format!(" · model: {routed_label}"));
                            }
                            this.status_message = status;
                            this.capture_task_state();
                            this.persist_active_session();
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
            cx.notify();
            return;
        }

        let report =
            cnx_runtime::compact::compact_conversation(&mut self.session.messages, &options);
        self.tokens_used = report.post_tokens;
        let status = if report.compacted_turns == 0 && report.cleared_tool_results == 0 {
            self.tr(
                "上下文已足够精简，无需压缩。",
                "Context is already compact; no changes made.",
            )
            .to_string()
        } else if self.language == Language::Chinese {
            format!(
                "已压缩上下文：{} → {} tokens（折叠 {} 轮，清理 {} 条工具输出）",
                report.pre_tokens,
                report.post_tokens,
                report.compacted_turns,
                report.cleared_tool_results
            )
        } else {
            format!(
                "Compacted context: {} → {} tokens ({} turns folded, {} tool outputs cleared)",
                report.pre_tokens,
                report.post_tokens,
                report.compacted_turns,
                report.cleared_tool_results
            )
        };
        self.status_message = status;
        self.capture_task_state();
        self.persist_active_session();
        cx.notify();
    }

    pub fn trigger_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut prompt = self.input_state.read(cx).value().to_string();
        if self.try_handle_ephemeral_slash_command(prompt.trim(), window, cx) {
            return;
        }
        self.overlay_ui.composer_prediction = None;
        if prompt.trim().is_empty()
            && self.active_draft_images().is_empty()
            && self.active_draft_pasted_snippets().is_empty()
            && self.active_draft_quote_chips().is_empty()
        {
            return;
        }
        self.aux_ui.last_thread_interaction_at = Some(std::time::Instant::now());
        self.input_state
            .update(cx, |input, cx| input.clean(window, cx));
        self.draft_state.drafts.remove(&self.session.id);

        let quote_chips = self
            .aux_ui
            .draft_quote_chips
            .remove(&self.session.id)
            .unwrap_or_default();
        if let Some(quote_block) =
            crate::widget_state_model::format_quote_chips_for_prompt(&quote_chips)
        {
            if prompt.trim().is_empty() {
                prompt = quote_block;
            } else {
                prompt = format!("{quote_block}\n\n{}", prompt.trim_start());
            }
        }
        if !prompt.trim_start().starts_with('/') {
            if let Some(widget_ctx) = self
                .aux_ui
                .widget_states
                .format_session_model_context(&self.session.id)
            {
                prompt = format!("{widget_ctx}\n\n{}", prompt.trim_start());
            }
        }

        let snippets = self
            .draft_state
            .draft_pasted_snippets
            .remove(&self.session.id)
            .unwrap_or_default();
        self.draft_state.expanded_pasted_snippet_id = None;
        if !snippets.is_empty() {
            let block = crate::ui_primitives::format_pasted_snippets_block(&snippets);
            if prompt.trim().is_empty() {
                prompt = block;
            } else {
                prompt = format!("{}\n\n{}", prompt.trim_end(), block);
            }
        }

        let trimmed_prompt = prompt.trim();
        if !trimmed_prompt.is_empty()
            && self
                .preferences
                .prompt_history
                .last()
                .is_none_or(|last| last != trimmed_prompt)
        {
            self.preferences
                .prompt_history
                .push(trimmed_prompt.to_string());
            if self.preferences.prompt_history.len() > 100 {
                let excess = self.preferences.prompt_history.len() - 100;
                self.preferences.prompt_history.drain(..excess);
            }
        }
        self.skill_prompt.prompt_history_cursor = None;
        self.skill_prompt.prompt_history_stashed_draft.clear();

        if trimmed_prompt == "/side" || trimmed_prompt.starts_with("/side ") {
            let question = trimmed_prompt
                .strip_prefix("/side")
                .unwrap_or("")
                .trim()
                .to_string();
            self.aux_ui.side_chat_open = true;
            if !question.is_empty() {
                self.aux_ui
                    .side_chat_input
                    .update(cx, |i, cx| i.set_value(question, window, cx));
            }
            cx.notify();
            return;
        }
        if trimmed_prompt == "/personality" || trimmed_prompt.starts_with("/personality ") {
            let arg = trimmed_prompt
                .strip_prefix("/personality")
                .unwrap_or("")
                .trim();
            if arg.is_empty() || arg.eq_ignore_ascii_case("list") {
                let is_zh = self.language == Language::Chinese;
                let opts = cnx_runtime::AgentPersonality::ALL
                    .into_iter()
                    .map(|p| {
                        let mark = if p == self.preferences.personality {
                            "✓ "
                        } else {
                            ""
                        };
                        let label = if is_zh { p.label_zh() } else { p.label_en() };
                        format!("- {mark}`{}` ({label})", p.label_en().to_lowercase())
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let cur = if is_zh {
                    self.preferences.personality.label_zh()
                } else {
                    self.preferences.personality.label_en()
                };
                self.session.messages.push(Message::assistant(format!(
                    "**Personality**: {cur}\n\n{opts}\n\nUse `/personality <pragmatic|friendly|concise|detailed|none>`."
                )));
                self.persist_active_session();
            } else if let Some(next) = cnx_runtime::AgentPersonality::from_str_loose(arg) {
                self.set_personality(next, cx);
                let label = if self.language == Language::Chinese {
                    next.label_zh()
                } else {
                    next.label_en()
                };
                self.status_message = format!("Personality: {label}");
            } else {
                self.run_error = Some(format!(
                    "Unknown personality `{arg}` (choose pragmatic, friendly, concise, detailed, none)"
                ));
            }
            cx.notify();
            return;
        }

        if let Some(rest) = trimmed_prompt.strip_prefix("/mcp:") {
            let (cmd_part, args_part) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            if let Some((srv_id, prompt_name)) = cmd_part.split_once(':') {
                let server_id = srv_id.trim().to_string();
                let prompt_name = prompt_name.trim().to_string();
                let extra_args = args_part.trim().to_string();
                let mgr = self.mcp_manager.clone();
                let worker = self.runtime.spawn(async move {
                    let mut arg_map = std::collections::HashMap::new();
                    if !extra_args.is_empty() {
                        arg_map.insert("input".to_string(), extra_args);
                    }
                    mgr.get_prompt(&server_id, &prompt_name, arg_map).await
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        match res {
                            Ok(Ok((_desc, msgs))) => {
                                let expanded = msgs
                                    .into_iter()
                                    .map(|m| format!("[{}] {}", m.role, m.text))
                                    .collect::<Vec<_>>()
                                    .join("\n\n");
                                if !expanded.trim().is_empty() {
                                    this.submit_prompt(expanded, cx);
                                }
                            }
                            Ok(Err(err)) => this.run_error = Some(err.to_string()),
                            Err(err) => this.run_error = Some(err.to_string()),
                        }
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
        }

        let mut auto_attach_cua_skill = false;
        if let Some(cmd) = crate::workbench::parse_slash_command(&prompt) {
            match cmd {
                crate::workbench::SlashCommand::Compact => {
                    self.compact_active_session(None, cx);
                    return;
                }
                crate::workbench::SlashCommand::CompactWithInstructions { instructions } => {
                    self.compact_active_session(Some(instructions), cx);
                    return;
                }
                crate::workbench::SlashCommand::Help { topic } => {
                    let help_text = crate::workbench::format_slash_help(
                        topic.as_deref(),
                        self.language == Language::Chinese,
                    );
                    self.session.messages.push(Message::assistant(help_text));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::NewSession => {
                    self.new_conversation(window, cx);
                    return;
                }
                crate::workbench::SlashCommand::ForkSession => {
                    self.fork_active_conversation(window, cx);
                    return;
                }
                crate::workbench::SlashCommand::ForkWorktreeSession => {
                    let sid = self.session.id.clone();
                    self.fork_conversation_into_worktree(&sid, window, cx);
                    return;
                }
                crate::workbench::SlashCommand::SwitchMode { mode } => {
                    match mode.as_deref().map(|s| s.to_ascii_lowercase()).as_deref() {
                        None => {
                            let label = crate::workbench::policy_mode_label(
                                self.preferences.policy_profile,
                                self.language == Language::Chinese,
                            );
                            self.status_message = if self.language == Language::Chinese {
                                format!("当前策略：{label}（可选 strict / balanced / yolo）")
                            } else {
                                format!(
                                    "Current policy: {label} (options: strict / balanced / yolo)"
                                )
                            };
                        }
                        Some("strict" | "codex" | "confirm") => {
                            self.set_policy_profile(cnx_runtime::PolicyProfile::CodexStrict, cx);
                        }
                        Some("balanced" | "edit" | "auto") => {
                            self.set_policy_profile(cnx_runtime::PolicyProfile::PiBalanced, cx);
                        }
                        Some("yolo" | "unrestricted") => {
                            self.set_policy_profile(cnx_runtime::PolicyProfile::PiUnrestricted, cx);
                        }
                        Some(other) => {
                            self.run_error = Some(if self.language == Language::Chinese {
                                format!("未知策略 `{other}`，可选 strict / balanced / yolo")
                            } else {
                                format!("Unknown mode `{other}`; choose strict, balanced, or yolo")
                            });
                        }
                    }
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::SwitchModel { model } => {
                    match model.as_deref().map(str::trim) {
                        None | Some("") | Some("list") => {
                            let enabled = self.provider_ui.provider_registry.enabled_models();
                            let list = if enabled.is_empty() {
                                MODELS
                                    .iter()
                                    .map(|(name, id)| format!("- `{id}` ({name})"))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            } else {
                                enabled
                                    .iter()
                                    .map(|m| {
                                        let src = self
                                            .provider_ui
                                            .provider_registry
                                            .source_label(&m.source);
                                        format!("- `{}` ({} · {src})", m.model_id, m.display_name)
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            };
                            let eff = self.effective_model_id();
                            let thread_note = self
                                .session
                                .model
                                .as_deref()
                                .filter(|m| !m.trim().is_empty())
                                .map(|m| {
                                    if self.language == Language::Chinese {
                                        format!(
                                            "（仅本会话试用：`{m}`，全局默认：`{}`）",
                                            self.model_identifier
                                        )
                                    } else {
                                        format!(
                                            " (thread override: `{m}`, saved default: `{}`)",
                                            self.model_identifier
                                        )
                                    }
                                })
                                .unwrap_or_default();
                            let msg = if self.language == Language::Chinese {
                                format!(
                                    "当前生效模型：`{eff}`{thread_note}\n\n已开启模型：\n{list}\n\n提示：使用 `/model try <id>` 仅在当前会话试用，`/model reset` 恢复全局默认。"
                                )
                            } else {
                                format!(
                                    "Effective model: `{eff}`{thread_note}\n\nEnabled models:\n{list}\n\nTip: Run `/model try <id>` to switch in this thread only, or `/model reset` to restore your saved default."
                                )
                            };
                            self.session.messages.push(Message::assistant(msg));
                            self.persist_active_session();
                        }
                        Some(cmd_arg)
                            if cmd_arg.eq_ignore_ascii_case("reset")
                                || cmd_arg.eq_ignore_ascii_case("default")
                                || cmd_arg.eq_ignore_ascii_case("clear") =>
                        {
                            self.clear_thread_only_model_override(cx);
                        }
                        Some(raw_query) => {
                            let (is_thread_only, query) = if let Some(rest) = raw_query
                                .strip_prefix("try ")
                                .or_else(|| raw_query.strip_prefix("TRY "))
                            {
                                (true, rest.trim())
                            } else if let Some(rest) = raw_query
                                .strip_prefix("thread ")
                                .or_else(|| raw_query.strip_prefix("THREAD "))
                            {
                                (true, rest.trim())
                            } else {
                                (false, raw_query)
                            };
                            let q_lower = query.to_ascii_lowercase();
                            let matched_entry = self
                                .provider_ui
                                .provider_registry
                                .enabled_models()
                                .into_iter()
                                .find(|m| {
                                    m.key == query
                                        || m.model_id.eq_ignore_ascii_case(query)
                                        || m.display_name.eq_ignore_ascii_case(query)
                                })
                                .or_else(|| {
                                    self.provider_ui
                                        .provider_registry
                                        .enabled_models()
                                        .into_iter()
                                        .find(|m| {
                                            m.model_id.to_ascii_lowercase().contains(&q_lower)
                                                || m.display_name
                                                    .to_ascii_lowercase()
                                                    .contains(&q_lower)
                                        })
                                })
                                .map(|m| (m.key.clone(), m.model_id.clone()));

                            if is_thread_only {
                                if let Some((key, mid)) = matched_entry {
                                    self.set_thread_only_model_override(&mid, Some(key), cx);
                                } else {
                                    let matched_id = MODELS
                                        .iter()
                                        .find(|(_, id)| id.eq_ignore_ascii_case(query))
                                        .or_else(|| {
                                            MODELS.iter().find(|(name, id)| {
                                                name.to_ascii_lowercase().contains(&q_lower)
                                                    || id.to_ascii_lowercase().contains(&q_lower)
                                            })
                                        })
                                        .map(|(_, id)| (*id).to_string())
                                        .unwrap_or_else(|| query.to_string());
                                    self.set_thread_only_model_override(&matched_id, None, cx);
                                }
                            } else if let Some((key, _)) = matched_entry {
                                self.session.model = None;
                                self.select_managed_model(&key, window, cx);
                                self.status_message = if self.language == Language::Chinese {
                                    format!("已切换默认模型：{}", self.model_identifier)
                                } else {
                                    format!("Switched default model: {}", self.model_identifier)
                                };
                            } else {
                                let matched_id = MODELS
                                    .iter()
                                    .find(|(_, id)| id.eq_ignore_ascii_case(query))
                                    .or_else(|| {
                                        MODELS.iter().find(|(name, id)| {
                                            name.to_ascii_lowercase().contains(&q_lower)
                                                || id.to_ascii_lowercase().contains(&q_lower)
                                        })
                                    })
                                    .map(|(_, id)| (*id).to_string())
                                    .unwrap_or_else(|| query.to_string());
                                self.sync_active_session_to_global_model(None);
                                self.model_identifier = matched_id.clone();
                                self.preferences.model = matched_id.clone();
                                self.apply_reasoning_effort_for_model(&matched_id);
                                self.settings_ui.settings_saved = false;
                                self.settings_ui
                                    .settings_model_input
                                    .update(cx, |input, cx| {
                                        input.set_value(matched_id.clone(), window, cx);
                                    });
                                self.persist_active_session();
                                self.status_message = if self.language == Language::Chinese {
                                    format!("已切换默认模型：{matched_id}")
                                } else {
                                    format!("Switched default model: {matched_id}")
                                };
                            }
                        }
                    }
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ToggleReview => {
                    self.toggle_review(window, cx);
                    return;
                }
                crate::workbench::SlashCommand::RunAiReview => {
                    self.run_structured_ai_review(cx);
                    return;
                }
                crate::workbench::SlashCommand::RunSecurityReview => {
                    self.review_ui.review_visible = true;
                    self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                    let pairs = if let Some(ref sel) = self.review.selected {
                        if !self.review.diff.trim().is_empty() {
                            vec![(sel.clone(), self.review.diff.clone())]
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    };
                    let findings = crate::review::audit_diff_security_impact(&pairs);
                    let report = if findings.is_empty() {
                        self.tr(
                            "**Diff 安全影响审查**：当前打开的变更未检测到硬编码凭证、TLS 校验绕过、高危动态执行或敏感钩子变更。",
                            "**Diff Security Audit**: No hardcoded secrets, TLS bypasses, dynamic exec sinks, or hook surface edits detected in the active diff.",
                        )
                        .to_string()
                    } else {
                        let bullets: Vec<String> = findings
                            .iter()
                            .map(|f| {
                                format!(
                                    "- **[{} · {}]** `{}`:L{} — {}\n  `{}`",
                                    f.severity.label_en(),
                                    f.rule_id,
                                    f.file,
                                    f.line,
                                    if self.language == Language::Chinese {
                                        f.title_zh
                                    } else {
                                        f.title_en
                                    },
                                    f.snippet
                                )
                            })
                            .collect();
                        format!(
                            "**Diff Security Impact Findings ({})**\n{}",
                            findings.len(),
                            bullets.join("\n")
                        )
                    };
                    self.session.messages.push(Message::assistant(report));
                    self.persist_active_session();
                    self.notify_review(cx);
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ImportExternal { source } => {
                    self.import_external_ecosystem_action(source, cx);
                    return;
                }
                crate::workbench::SlashCommand::TogglePlanMode { enabled } => {
                    let next = enabled.unwrap_or_else(|| !self.is_plan_mode_active());
                    self.set_plan_mode(next, cx);
                    self.status_message = if next {
                        self.tr(
                            "已进入只读计划模式 (/plan)",
                            "Plan Mode enabled (read-only)",
                        )
                    } else {
                        self.tr("已退出计划模式", "Plan Mode disabled")
                    }
                    .into();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::Worktree { action } => {
                    match action
                        .as_deref()
                        .map(|s| s.trim().to_lowercase())
                        .as_deref()
                    {
                        Some("apply") => self.apply_active_worktree(cx),
                        Some("clean") | Some("remove") => self.cleanup_active_worktree(cx),
                        Some("handoff") | Some("move") => {
                            self.handoff_active_session_to_worktree(true, cx)
                        }
                        Some("handoff --keep") | Some("handoff keep") => {
                            self.handoff_active_session_to_worktree(false, cx)
                        }
                        _ => self.new_worktree_conversation(window, cx),
                    }
                    return;
                }
                crate::workbench::SlashCommand::Bisect { args } => {
                    let mut parts = args.trim().splitn(2, char::is_whitespace);
                    let good_ref = parts.next().unwrap_or("");
                    let test_cmd = parts.next().unwrap_or("");
                    let prompt = crate::review::build_ai_bisect_prompt(good_ref, test_cmd);
                    self.submit_prompt(prompt, cx);
                    return;
                }
                crate::workbench::SlashCommand::OpenSettings { section } => {
                    self.overlay_ui.side_pane_full_view = false;
                    self.settings_ui.show_settings = true;
                    if let Some(key) = section {
                        self.settings_ui.settings_section =
                            crate::ui_primitives::section_from_key(Some(&key));
                    }
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::InitWorkspace { notes } => {
                    let init_prompt = match notes {
                        Some(extra) => format!(
                            "Inspect this workspace repository and create or update the root AGENTS.md file (edit existing AGENTS.md carefully rather than blindly overwriting). Additional guidance: {extra}"
                        ),
                        None => "Inspect this workspace repository and create or update the root AGENTS.md file (edit existing AGENTS.md carefully rather than blindly overwriting) documenting key commands, architecture, and verification rules.".into(),
                    };
                    self.submit_prompt(init_prompt, cx);
                    return;
                }
                crate::workbench::SlashCommand::RewindLatest => {
                    let turn_id = self.task_states.get(&self.session.id).and_then(|state| {
                        self.session
                            .messages
                            .iter()
                            .rev()
                            .filter(|m| m.role == cnx_runtime::Role::User)
                            .find(|m| state.can_rewind_turn(&m.id))
                            .map(|m| m.id.clone())
                    });
                    if let Some(id) = turn_id {
                        self.rewind_turn_files(&id, cx);
                    } else {
                        self.run_error = Some(
                            self.tr(
                                "当前会话没有可撤销的文件变更快照。",
                                "No rewindable file snapshot found in this conversation.",
                            )
                            .into(),
                        );
                        cx.notify();
                    }
                    return;
                }
                crate::workbench::SlashCommand::SendGoal { objective } => {
                    let ws_for_goal = self.active_workspace_dir();
                    self.task_states
                        .entry(self.session.id.clone())
                        .or_default()
                        .set_goal_for_workspace(objective.clone(), Some(&ws_for_goal));
                    let skills = self
                        .draft_state
                        .draft_skills
                        .remove(&self.session.id)
                        .unwrap_or_default();
                    let files = self
                        .draft_state
                        .draft_files
                        .remove(&self.session.id)
                        .unwrap_or_default();
                    let images = self
                        .draft_state
                        .draft_images
                        .remove(&self.session.id)
                        .unwrap_or_default();
                    self.submit_prompt_with_attachments(objective, skills, files, images, cx);
                    return;
                }
                crate::workbench::SlashCommand::ResumeGoal => {
                    let objective = self.task_states.get_mut(&self.session.id).and_then(|s| {
                        if s.resume_goal() {
                            s.goal.as_ref().map(|g| g.objective.clone())
                        } else {
                            None
                        }
                    });
                    if let Some(obj) = objective {
                        self.submit_prompt(obj, cx);
                    } else {
                        self.run_error = Some(
                            self.tr(
                                "当前没有可恢复的目标，请先使用 /goal 设定目标。",
                                "No goal to resume. Set a goal first using /goal.",
                            )
                            .into(),
                        );
                        cx.notify();
                    }
                    return;
                }
                crate::workbench::SlashCommand::ClearGoal => {
                    self.aux_ui.armed_goal_sessions.remove(&self.session.id);
                    self.aux_ui
                        .persistent_goal_sessions
                        .remove(&self.session.id);
                    self.task_states
                        .entry(self.session.id.clone())
                        .or_default()
                        .clear_goal();
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::EmptyGoal => {
                    self.run_error = None;
                    self.aux_ui
                        .armed_goal_sessions
                        .insert(self.session.id.clone());
                    let msg = self
                        .tr(
                            "目标预备态已开启：请直接发送下一条任务消息，将自动设为本会话持续目标（可配合 `/persistent` 开启多轮自动推进）。",
                            "Goal mode armed: send your task next to bind it as the active session goal (pair with `/persistent` for autonomous follow-through).",
                        )
                        .to_string();
                    self.status_message = msg.clone();
                    self.session.messages.push(Message::assistant(msg));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ShowStatus => {
                    let is_zh = self.language == Language::Chinese;
                    let ws = self.active_workspace_dir();
                    let ws_trusted = self.is_workspace_trusted(&ws);
                    let sb_cfg = self.effective_sandbox_config();
                    let sb_summary = cnx_runtime::sandbox_status_summary(sb_cfg.clone(), is_zh);
                    let xray = self.compute_context_xray_breakdown(cx);
                    let model_id = self.effective_model_id();
                    let ctx_usage = self.cached_context_usage(&model_id);
                    let mcp_list = self.mcp_manager.server_summaries();
                    let mcp_connected = mcp_list.iter().filter(|s| s.3).count();
                    let branch = if self.review.active_branch.trim().is_empty() {
                        "HEAD".to_string()
                    } else {
                        self.review.active_branch.clone()
                    };
                    let domains_str = if sb_cfg.allowed_domains.is_empty() {
                        "*".to_string()
                    } else {
                        sb_cfg.allowed_domains.join(", ")
                    };
                    let tier_str = if self.preferences.service_tier.trim().is_empty() {
                        "auto"
                    } else {
                        self.preferences.service_tier.trim()
                    };
                    let oauth_pool_cnt = self
                        .provider_ui
                        .provider_registry
                        .accounts
                        .iter()
                        .filter(|a| a.enabled)
                        .count();
                    let fallback_models =
                        if self.preferences.model_routing.fallback_models.is_empty() {
                            "none".to_string()
                        } else {
                            self.preferences.model_routing.fallback_models.join(", ")
                        };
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
                    let session_usd: f64 = ctx_usage.estimated_cost_usd;
                    let budget_cap = self
                        .preferences
                        .session_budget_usd
                        .filter(|v| *v > 0.0)
                        .or_else(|| {
                            (self.preferences.budget.session_usd_limit > 0.0)
                                .then_some(self.preferences.budget.session_usd_limit)
                        })
                        .map(|v| format!("${v:.2}"))
                        .unwrap_or_else(|| "unlimited".into());
                    let month_cap = if self.preferences.budget.monthly_usd_limit > 0.0 {
                        format!("${:.2}", self.preferences.budget.monthly_usd_limit)
                    } else {
                        "unlimited".to_string()
                    };
                    let spend_warn_suffix =
                        desktop_state::check_budget_threshold_warning_localized(
                            &self.preferences.budget,
                            month_usd,
                            today_usd,
                            session_usd,
                            self.preferences.session_budget_usd,
                            is_zh,
                        )
                        .map(|w| format!("\n- **Spending Alert**: {w}"))
                        .unwrap_or_default();
                    let rate_limit_str = self
                        .aux_ui
                        .last_provider_telemetry
                        .as_ref()
                        .map(|rl| {
                            format!(
                                "req_rem={:?}, tok_rem={:?}",
                                rl.requests_remaining, rl.tokens_remaining
                            )
                        })
                        .unwrap_or_else(|| "n/a".into());
                    let session_preapproved = self
                        .session_always_approved_tools
                        .get(&self.session.id)
                        .map_or(0, HashSet::len);
                    let policy_lbl =
                        crate::workbench::policy_mode_label(self.preferences.policy_profile, is_zh);
                    let active_rules_tok: usize = xray
                        .instruction_items
                        .iter()
                        .filter(|i| i.enabled)
                        .map(|i| i.tokens)
                        .sum();
                    let summary = format!(
                        "### `/status` — {title}\n\n\
                         #### 1. {sec1}\n\
                         - **Context Window**: `~{tot_tok} / {win_tok} tok` (`{pct}%`)\n\
                         - **Context Breakdown**: System `{sys_tok}` · Rules `{rules_tok}` · Skills `{sk_tok}` · Memories `{mem_tok}` · Docs/Wiki `{kb_tok}` · Tools `{tool_tok}` · MCP `{mcp_tok}` · IDE `{ide_tok}` · History `{hist_tok}`\n\
                         - **Spend & Budget**: Session `${sess_usd:.4}` (cap `{budget_cap}`) · Today `${today_usd:.4}` · Month (`{month_prefix}`) `${month_usd:.4}` (cap `{month_cap}`){spend_warn_suffix}\n\
                         - **Rate-Limit Telemetry**: `{rate_limit_str}`\n\n\
                         #### 2. {sec2}\n\
                         - **Active Model**: `{model_id}` · Reasoning `{eff:?}` · Service Tier `{tier_str}`\n\
                         - **Auth & Failover Pool**: Auth `{auth:?}` · Enabled OAuth Accounts `{oauth_pool_cnt}` · Fallback Models `{fallback_models}`\n\n\
                         #### 3. {sec3}\n\
                         - **Workspace & Trust**: `{ws_disp}` (Branch `{branch}`, Trust `{trust_str}`)\n\
                         - **Policy & Approvals**: `{policy_lbl}` · Session Pre-approved `{session_preapproved}` · Rules `{rules_cnt}` global / `{proj_rules_cnt}` project\n\
                         - **Sandbox & MCP**: `{sb_summary}` (Mode `{sb_mode}`, Net `{sb_net}`, Domains `{domains_str}`) · MCP `{mcp_connected}/{mcp_tot}` · Indexed Docs `{docs_cnt}`",
                        title = if is_zh { "会话实时状态报告" } else { "Live Session Report" },
                        sec1 = if is_zh { "用量、上下文构成与预算 (Usage, Context Breakdown & Limits)" } else { "Usage, Context Breakdown & Limits" },
                        sec2 = if is_zh { "模型、账号池与容灾路由 (Model & Failover)" } else { "Model, Auth & Failover" },
                        sec3 = if is_zh { "已确认权限、信任与沙箱 (Permissions & Sandbox)" } else { "Confirmed Permissions, Trust & Sandbox" },
                        tot_tok = xray.total_tokens,
                        win_tok = ctx_usage.context_window,
                        pct = ctx_usage.usage_pct,
                        sys_tok = xray.system_tokens,
                        rules_tok = active_rules_tok,
                        sk_tok = xray.skills_tokens,
                        mem_tok = xray.memories_tokens,
                        kb_tok = xray.knowledge_tokens,
                        tool_tok = xray.tools_tokens,
                        mcp_tok = xray.mcp_tokens,
                        ide_tok = xray.ide_tokens,
                        hist_tok = xray.history_tokens,
                        sess_usd = session_usd,
                        today_usd = today_usd,
                        eff = self.effective_reasoning_effort(),
                        auth = self.preferences.auth_provider,
                        ws_disp = ws.display(),
                        trust_str = if ws_trusted { "trusted" } else { "restricted" },
                        rules_cnt = self.policy_hooks.approval_rules.len(),
                        proj_rules_cnt = self.policy_hooks.project_approval_rules.len(),
                        sb_mode = sb_cfg.mode.as_str(),
                        sb_net = sb_cfg.allow_network,
                        mcp_tot = mcp_list.len(),
                        docs_cnt = self.sync_remote.cached_docs.len(),
                    );
                    self.session.messages.push(Message::assistant(summary));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ExportSession { format } => {
                    let fmt = format
                        .as_deref()
                        .map(|f| f.trim().to_ascii_lowercase())
                        .unwrap_or_default();
                    if fmt == "json" {
                        self.export_active_session_json(cx);
                    } else if fmt == "html" || fmt == "htm" {
                        self.export_active_session_html(cx);
                    } else {
                        self.export_active_session_markdown(cx);
                    }
                    self.status_message =
                        self.tr("正在导出会话…", "Exporting session…").to_string();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::McpStatus => {
                    let servers = self.mcp_manager.server_summaries();
                    let deferred = self.mcp_manager.deferred_stats_preview(
                        self.preferences
                            .mcp_deferred_loading
                            .then_some(cnx_runtime::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD),
                    );
                    let mut lines = Vec::new();
                    if servers.is_empty() {
                        lines.push("- No MCP servers configured/connected.".to_string());
                    } else {
                        for (id, name, tool_cnt, connected) in servers {
                            lines.push(format!(
                                "- **{}** (`{}`): {} · {} tool(s)",
                                name,
                                id,
                                if connected {
                                    "connected"
                                } else {
                                    "disconnected"
                                },
                                tool_cnt
                            ));
                        }
                    }
                    if deferred.deferred_tools > 0 {
                        lines.push(format!(
                            "\nDeferred discovery active (`mcp_search_tools`): {} tool(s) deferred (~{} tokens saved).",
                            deferred.deferred_tools, deferred.estimated_tokens_saved
                        ));
                    }
                    self.session.messages.push(Message::assistant(format!(
                        "**MCP Servers Status**\n{}",
                        lines.join("\n")
                    )));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::McpReload => {
                    let enabled: Vec<_> = self
                        .preferences
                        .mcp_servers
                        .iter()
                        .filter(|s| s.enabled)
                        .cloned()
                        .collect();
                    let count = enabled.len();
                    for server in enabled {
                        let mgr = self.mcp_manager.clone();
                        let srv_id = server.id.clone();
                        let worker = self
                            .runtime
                            .spawn(async move { mgr.connect_server(server).await });
                        cx.spawn(async move |this, cx| {
                            if let Ok(Ok(fresh)) = worker.await {
                                let _ = this.update(cx, |this, cx| {
                                    this.preferences.mcp_cached_tools.insert(srv_id, fresh);
                                    this.persist_active_session();
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    }
                    self.status_message = if self.language == Language::Chinese {
                        format!("正在重新连接 {count} 个已启用的 MCP 服务并刷新缓存…")
                    } else {
                        format!(
                            "Reloading {count} enabled MCP server(s) and refreshing schema cache…"
                        )
                    };
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::McpLogin { server } => {
                    self.settings_ui.show_settings = true;
                    self.settings_ui.settings_section =
                        crate::ui_primitives::SettingsSection::AgentCapabilities;
                    self.status_message = match server {
                        Some(srv) => {
                            if self.language == Language::Chinese {
                                format!("已打开 MCP 认证与配置面板（目标服务：{srv}）")
                            } else {
                                format!("Opened MCP OAuth & capabilities panel for `{srv}`")
                            }
                        }
                        None => self
                            .tr(
                                "已打开 MCP 认证与能力面板",
                                "Opened MCP OAuth & capabilities panel",
                            )
                            .into(),
                    };
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::CleanWorktrees => {
                    self.prune_stale_worktrees_action(cx);
                    self.session.messages.push(Message::assistant(
                        self.tr(
                            "正在后台清理已合并或超过 7 天未更新的 Git Worktree...",
                            "Pruning merged and stale (7d+) Git worktrees in the background...",
                        )
                        .to_string(),
                    ));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::SwitchProfile { name } => {
                    self.refresh_codex_profiles();
                    if let Some(target_name) = name {
                        self.apply_codex_profile(&target_name, window, cx);
                    } else if self.codex_eco.codex_profiles.is_empty() {
                        self.session.messages.push(Message::assistant(
                            self.tr(
                                "当前 `~/.codex/config.toml` 中未定义 `[profiles.<name>]`。",
                                "No `[profiles.<name>]` entries found in `~/.codex/config.toml`.",
                            )
                            .to_string(),
                        ));
                    } else {
                        let lines: Vec<String> = self
                            .codex_eco
                            .codex_profiles
                            .iter()
                            .map(|p| {
                                let mark = if self.codex_eco.active_codex_profile.as_deref()
                                    == Some(p.name.as_str())
                                {
                                    "*(active)* "
                                } else {
                                    ""
                                };
                                format!(
                                    "- {mark}`/profile {}` — model: `{}`, reasoning: `{}`",
                                    p.name,
                                    p.model.as_deref().unwrap_or("default"),
                                    p.reasoning_effort.as_deref().unwrap_or("default")
                                )
                            })
                            .collect();
                        self.session.messages.push(Message::assistant(format!(
                            "**Codex Named Profiles**\n{}",
                            lines.join("\n")
                        )));
                    }
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::SwitchFast { mode } => {
                    if let Some(target_mode) = mode {
                        self.set_service_tier_mode(&target_mode, cx);
                    } else {
                        self.cycle_service_tier(cx);
                    }
                    let tier_name = if self.preferences.service_tier.is_empty() {
                        "auto"
                    } else {
                        self.preferences.service_tier.as_str()
                    };
                    self.session.messages.push(Message::assistant(format!(
                        "{} `{tier_name}`",
                        self.tr("当前推理通道 (`service_tier`)：", "Active service tier:")
                    )));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::RunDoctor => {
                    self.run_doctor_command(true, cx);
                    return;
                }
                crate::workbench::SlashCommand::Automate { spec } => {
                    let is_zh = self.language == Language::Chinese;
                    match spec.as_deref().map(str::trim) {
                        None | Some("") => {
                            self.settings_ui.show_settings = true;
                            self.settings_ui.settings_section =
                                crate::ui_primitives::section_from_key(Some("automations"));
                            self.edit_automation(None, window, cx);
                        }
                        Some("list") => {
                            let body = if self.auto_state.automations.is_empty() {
                                self.tr(
                                    "当前尚未配置自动化任务。使用 `/automate daily | <任务指令>` 可直接创建定时任务。",
                                    "No automations configured yet. Run `/automate daily | <task prompt>` to create one.",
                                )
                                .to_string()
                            } else {
                                let lines: Vec<String> = self
                                    .auto_state
                                    .automations
                                    .iter()
                                    .map(|j| {
                                        let state = if j.enabled { "ON" } else { "OFF" };
                                        let sched = if is_zh {
                                            j.schedule_kind.label_zh()
                                        } else {
                                            j.schedule_kind.label_en()
                                        };
                                        let ws_lbl = j
                                            .workspace_dir
                                            .as_deref()
                                            .unwrap_or("(active workspace)");
                                        format!(
                                            "- **[{}]** `{}` — {} · worktree={} · cwd=`{}`",
                                            state, j.name, sched, j.use_worktree, ws_lbl
                                        )
                                    })
                                    .collect();
                                format!(
                                    "**{} ({})**\n{}",
                                    self.tr("自动化任务", "Scheduled Automations"),
                                    lines.len(),
                                    lines.join("\n")
                                )
                            };
                            self.session.messages.push(Message::assistant(body));
                            self.persist_active_session();
                        }
                        Some(raw_spec) => {
                            match desktop_state::Automation::parse_quick_automate_spec(
                                raw_spec, is_zh,
                            ) {
                                Ok((kind, minutes, cron_expr, title, auto_prompt)) => {
                                    let now = desktop_state::now();
                                    let ws_str =
                                        self.active_workspace_dir().to_string_lossy().into_owned();
                                    let mut job = desktop_state::Automation {
                                        id: desktop_state::new_id(),
                                        name: title.clone(),
                                        prompt: auto_prompt,
                                        minutes,
                                        enabled: true,
                                        next_run: 0,
                                        schedule_kind: kind,
                                        cron_expr: cron_expr.clone(),
                                        use_worktree: true,
                                        workspace_dir: Some(ws_str.clone()),
                                        model: Some(self.effective_model_id()),
                                        ..Default::default()
                                    };
                                    job.next_run = job.next_run_after(now);
                                    let sched_desc = match kind {
                                        desktop_state::AutomationScheduleKind::Interval => {
                                            format!("{minutes}m")
                                        }
                                        desktop_state::AutomationScheduleKind::Daily => {
                                            "daily".to_string()
                                        }
                                        desktop_state::AutomationScheduleKind::Weekly => {
                                            "weekly".to_string()
                                        }
                                        desktop_state::AutomationScheduleKind::Cron => {
                                            format!("cron `{cron_expr}`")
                                        }
                                    };
                                    self.auto_state.automations.push(job);
                                    self.persist_active_session();
                                    let reply = if is_zh {
                                        format!(
                                            "已创建并启用定时自动化 **{}**（周期：`{sched_desc}`，Worktree 隔离：`true`，工作区：`{ws_str}`）。可在「设置 → 自动化」中随时试跑或调整。",
                                            title
                                        )
                                    } else {
                                        format!(
                                            "Created and enabled automation **{}** (schedule: `{sched_desc}`, worktree isolation: `true`, workspace: `{ws_str}`). Manage or dry-run it anytime in Settings → Automations.",
                                            title
                                        )
                                    };
                                    self.session.messages.push(Message::assistant(reply));
                                    self.status_message = if is_zh {
                                        format!("已启用自动化：{title}")
                                    } else {
                                        format!("Enabled automation: {title}")
                                    };
                                    self.persist_active_session();
                                }
                                Err(err_msg) => {
                                    self.run_error = Some(err_msg.to_string());
                                }
                            }
                        }
                    }
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::OpenDiff { scope } => {
                    self.review_ui.review_visible = true;
                    self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                    if scope
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case("last") || s == "本轮")
                    {
                        self.review.mode = crate::review::ReviewMode::LastTurn;
                    }
                    self.refresh_review(cx);
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::OpenSkills => {
                    self.sidebar.selected_nav = "skills";
                    self.skill_prompt.skills_tab = 0;
                    self.settings_ui.show_settings = false;
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::OpenPlugins => {
                    self.sidebar.selected_nav = "skills";
                    self.skill_prompt.skills_tab = 2;
                    self.settings_ui.show_settings = false;
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::OpenSideChat { quote } => {
                    self.overlay_ui.active_side_chat =
                        Some(cnx_app::companion_routing::build_ephemeral_side_chat(
                            &self.session,
                            quote.as_deref(),
                            20,
                        ));
                    crate::popout_window::open_quick_ask_window(
                        cx.entity().downgrade(),
                        self.language,
                        cx,
                    );
                    return;
                }
                crate::workbench::SlashCommand::ShowBackgroundPs => {
                    let mut rows = Vec::new();
                    for (sid, run) in &self.active_runs {
                        let title = self
                            .session_summaries
                            .get(sid)
                            .map(|s| s.title.as_str())
                            .unwrap_or(sid.as_str());
                        rows.push(format!(
                            "- **Run** `{title}` — {} ({}s)",
                            run.status_message,
                            run.started_at.elapsed().as_secs()
                        ));
                    }
                    if self.terminal_ui.terminal_visible {
                        rows.push("- **Integrated Terminal** active in bottom drawer".to_string());
                    }
                    if rows.is_empty() {
                        rows.push(
                            self.tr(
                                "- 当前没有运行中的后台任务或本地开发服务。",
                                "- No active background runs or local dev servers.",
                            )
                            .to_string(),
                        );
                    }
                    self.session.messages.push(Message::assistant(format!(
                        "**{}**\n{}",
                        self.tr("后台进程与运行状态 (/ps)", "Background Processes (/ps)"),
                        rows.join("\n")
                    )));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::StopActiveRun => {
                    if self.is_executing {
                        self.stop_run(cx);
                    } else {
                        self.status_message = self
                            .tr("当前没有正在执行的任务", "No active run to stop")
                            .into();
                        cx.notify();
                    }
                    return;
                }
                crate::workbench::SlashCommand::ToggleVim { enabled } => {
                    let next = enabled.unwrap_or(!self.preferences.vim_composer_mode);
                    self.preferences.vim_composer_mode = next;
                    self.persist_active_session();
                    self.status_message = if self.language == Language::Chinese {
                        format!(
                            "输入框 Vim 模式：{}",
                            if next { "已开启" } else { "已关闭" }
                        )
                    } else {
                        format!("Composer Vim mode: {}", if next { "ON" } else { "OFF" })
                    };
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::OpenHooks { trust_all } => {
                    if trust_all {
                        self.trust_all_pending_hooks_action(cx);
                    }
                    self.aux_ui.hooks_inspector_open = true;
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::OpenPresets { slot } => {
                    if let Some(s) = slot {
                        self.apply_prompt_preset_slot_action(s, window, cx);
                    } else {
                        self.aux_ui.presets_popover_open = !self.aux_ui.presets_popover_open;
                        cx.notify();
                    }
                    return;
                }
                crate::workbench::SlashCommand::OpenSubagents => {
                    self.aux_ui.subagent_inspector_open = !self.aux_ui.subagent_inspector_open;
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::RunDesignCheck { auto_fix } => {
                    self.run_workspace_design_audit_action(auto_fix, Some(window), cx);
                    return;
                }
                crate::workbench::SlashCommand::ReloadWorkspace => {
                    let ws = self.active_workspace_dir();
                    let mem_path = cnx_runtime::local_memory::default_memory_store_path();
                    self.sync_remote.local_memories =
                        cnx_runtime::local_memory::load_memories(&mem_path);
                    self.skill_registry = cnx_runtime::SkillRegistry::with_workspace_skills(&ws);
                    let mcp_cnt = self.preferences.mcp_servers.len();
                    let summary = cnx_app::config_inspector::reload_workspace_context_snapshot(
                        &ws, &mem_path, mcp_cnt,
                    );
                    self.status_message = summary.format_notice(self.language == Language::Chinese);
                    self.notify_composer(cx);
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::DebugConfig => {
                    let ws = self.active_workspace_dir();
                    let dep_policy = cnx_app::global_deployment_store().policy();
                    let managed_active = dep_policy.managed;
                    let disallow_full =
                        dep_policy.managed && dep_policy.security.require_approval_for_high_risk;
                    let report = cnx_app::config_inspector::inspect_effective_config_layers(
                        &ws,
                        &self.session,
                        &self.preferences,
                        managed_active,
                        disallow_full,
                    );
                    let md = report.format_markdown(self.language == Language::Chinese);
                    self.session
                        .messages
                        .push(cnx_runtime::Message::assistant(md));
                    self.persist_active_session();
                    self.notify_transcript(cx);
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::SetWorkbenchMode { mode } => {
                    let next = mode
                        .as_deref()
                        .and_then(cnx_runtime::WorkbenchMode::parse_slug)
                        .unwrap_or(match self.preferences.workbench_mode {
                            cnx_runtime::WorkbenchMode::Coding => {
                                cnx_runtime::WorkbenchMode::OfficeResearch
                            }
                            cnx_runtime::WorkbenchMode::OfficeResearch => {
                                cnx_runtime::WorkbenchMode::Coding
                            }
                        });
                    self.set_workbench_mode_action(next, cx);
                    return;
                }
                crate::workbench::SlashCommand::SetReplyLanguage { lang } => {
                    let next = lang
                        .as_deref()
                        .and_then(cnx_runtime::ReplyLanguage::parse_slug)
                        .unwrap_or(cnx_runtime::ReplyLanguage::FollowUi);
                    self.set_reply_language_action(next, cx);
                    return;
                }
                crate::workbench::SlashCommand::SetApprovalsReviewer { mode } => {
                    let parsed = mode
                        .as_deref()
                        .and_then(cnx_runtime::ApprovalsReviewerMode::parse_slug);
                    self.set_session_approvals_reviewer_action(parsed, cx);
                    return;
                }
                crate::workbench::SlashCommand::OpenTrajectory => {
                    self.open_trajectory_inspector_action(cx);
                    return;
                }
                crate::workbench::SlashCommand::DetachWindow { target } => {
                    self.handle_detach_slash_command(target.as_deref(), cx);
                    return;
                }
                crate::workbench::SlashCommand::SaveSessionSkill { arg } => {
                    let raw = arg.unwrap_or_default();
                    let trimmed = raw.trim();
                    let (scope, custom_name) = if let Some(rest) = trimmed.strip_prefix("global") {
                        (
                            cnx_runtime::skill_crystallizer::SkillSaveScope::PersonalGlobal,
                            (!rest.trim().is_empty()).then(|| rest.trim().to_string()),
                        )
                    } else if let Some(rest) = trimmed.strip_prefix("workspace") {
                        (
                            cnx_runtime::skill_crystallizer::SkillSaveScope::WorkspaceShared,
                            (!rest.trim().is_empty()).then(|| rest.trim().to_string()),
                        )
                    } else {
                        (
                            cnx_runtime::skill_crystallizer::SkillSaveScope::WorkspaceShared,
                            (!trimmed.is_empty()).then(|| trimmed.to_string()),
                        )
                    };
                    self.crystallize_active_session_to_skill_action(scope, custom_name, cx);
                    return;
                }
                crate::workbench::SlashCommand::OpenKeymap => {
                    self.toggle_shortcuts_modal(window, cx);
                    return;
                }
                crate::workbench::SlashCommand::OpenDocsSettings => {
                    self.ensure_sync_remote_inputs(window, cx);
                    self.settings_ui.show_settings = true;
                    self.settings_ui.settings_section =
                        crate::ui_primitives::SettingsSection::AgentCapabilities;
                    self.refresh_cached_docs_async(cx);
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ManageWiki { arg } => {
                    let is_zh = self.language == Language::Chinese;
                    match arg.as_deref().map(str::trim) {
                        None | Some("") | Some("list") => {
                            let docs = &self.sync_remote.cached_docs;
                            let reply = if docs.is_empty() {
                                if is_zh {
                                    "当前尚未索引任何 Repo Wiki 或参考资料。\n\n- 运行 `/wiki refresh` 立即生成并索引 `.codex/wiki/` 仓库架构知识卡片 (`@doc:repo-wiki`)\n- 运行 `/wiki <模块主题>` 让智能体深度梳理指定模块并写入 `.codex/wiki/<topic>.md`\n- 运行 `/docs` 打开参考资料库导入网页 (`llms.txt`)、PDF 或 Office 规范文档".to_string()
                                } else {
                                    "No Repo Wiki or Reference Docs indexed yet.\n\n- Run `/wiki refresh` to synthesize `.codex/wiki/` baseline cards (`@doc:repo-wiki`)\n- Run `/wiki <topic>` to have the agent write a deep architecture card under `.codex/wiki/<topic>.md`\n- Run `/docs` to import `llms.txt` web docs, PDFs, or Office specs".to_string()
                                }
                            } else {
                                let rows: Vec<String> = docs
                                    .iter()
                                    .map(|d| {
                                        format!(
                                            "- `@doc:{}` **[{} · {}]** — {} ({} docs · {} chunks)",
                                            d.slug,
                                            d.kind_badge(),
                                            d.scope,
                                            d.title,
                                            d.doc_count,
                                            d.chunk_count
                                        )
                                    })
                                    .collect();
                                if is_zh {
                                    format!(
                                        "### 📚 已索引参考资料与 Repo Wiki ({})\n{}\n\n提示：输入 `/wiki refresh` 同步 `.codex/wiki/` 基线，输入 `/wiki <主题>` 生成深度架构卡片，或在对话中使用 `@docs` / `@doc:<slug>`。",
                                        rows.len(),
                                        rows.join("\n")
                                    )
                                } else {
                                    format!(
                                        "### 📚 Indexed Reference Docs & Repo Wiki ({})\n{}\n\nTip: Run `/wiki refresh` to sync `.codex/wiki/`, `/wiki <topic>` to generate a deep module card, or mention `@docs` / `@doc:<slug>`.",
                                        rows.len(),
                                        rows.join("\n")
                                    )
                                }
                            };
                            self.session.messages.push(Message::assistant(reply));
                            self.persist_active_session();
                            self.refresh_cached_docs_async(cx);
                            cx.notify();
                        }
                        Some(act)
                            if act.eq_ignore_ascii_case("refresh")
                                || act.eq_ignore_ascii_case("sync")
                                || act.eq_ignore_ascii_case("init") =>
                        {
                            self.refresh_workspace_wiki_action(true, cx);
                        }
                        Some(topic) => {
                            let topic_slug = cnx_protocol::util::slugify(topic);
                            let slug = if topic_slug.is_empty() {
                                "topic".to_string()
                            } else {
                                topic_slug
                            };
                            let wiki_prompt = format!(
                                "Synthesize or update a concise, high-signal Repo Wiki architecture card for topic `{topic}` at `.codex/wiki/{slug}.md`.\n\
                                 1. Inspect the relevant source files, entrypoints, types, and invariants in this workspace using read-only search/read tools.\n\
                                 2. Write `.codex/wiki/{slug}.md` with clear Markdown `#` / `##` headings covering: Module Purpose, Core Data Structures & Entrypoints (with exact relative file paths), Execution / Data Flow, Key Invariants & Guardrails, and Verification Commands.\n\
                                 3. Keep every claim strictly grounded in actual workspace files."
                            );
                            self.submit_prompt(wiki_prompt, cx);
                            self.refresh_cached_docs_async(cx);
                        }
                    }
                    return;
                }
                crate::workbench::SlashCommand::ManageMemory { action } => {
                    let is_zh = self.language == Language::Chinese;
                    match action
                        .as_deref()
                        .map(|s| s.trim().to_ascii_lowercase())
                        .as_deref()
                    {
                        Some("consolidate" | "merge" | "llm") => {
                            let sid = self.session.id.clone();
                            self.consolidate_session_memories_llm_action(&sid, false, cx);
                        }
                        Some("read-only" | "readonly") => {
                            self.session.memory_read_enabled = Some(true);
                            self.session.memory_write_enabled = Some(false);
                            self.persist_active_session();
                            self.status_message = self
                                .tr(
                                    "本会话已切换为只读记忆模式（读取已有记忆，不写入新记忆）",
                                    "Session memory set to read-only (uses existing memories, contributes none)",
                                )
                                .into();
                            cx.notify();
                        }
                        Some("off" | "disable") => {
                            self.session.memory_read_enabled = Some(false);
                            self.session.memory_write_enabled = Some(false);
                            self.persist_active_session();
                            self.status_message = self
                                .tr(
                                    "已在本会话停用跨会话记忆读写",
                                    "Disabled memory read & write for this session",
                                )
                                .into();
                            cx.notify();
                        }
                        Some("on" | "enable" | "inherit") => {
                            self.session.memory_read_enabled = Some(true);
                            self.session.memory_write_enabled = Some(true);
                            self.persist_active_session();
                            self.status_message = self
                                .tr(
                                    "已在本会话启用跨会话记忆读写",
                                    "Enabled memory read & write for this session",
                                )
                                .into();
                            cx.notify();
                        }
                        Some("export") => {
                            self.export_workspace_memory_md_action(cx);
                            self.session
                                .messages
                                .push(Message::assistant(self.sync_remote.memory_notice.clone()));
                            self.persist_active_session();
                            cx.notify();
                        }
                        Some("list" | "status") => {
                            let total = self.sync_remote.local_memories.len();
                            let pinned = self
                                .sync_remote
                                .local_memories
                                .iter()
                                .filter(|m| m.pinned)
                                .count();
                            let preview: Vec<String> = self
                                .sync_remote
                                .local_memories
                                .iter()
                                .take(10)
                                .map(|m| {
                                    let pin = if m.pinned { "[Pinned] " } else { "" };
                                    format!("- {pin}**{}**: {}", m.title, m.content)
                                })
                                .collect();
                            let body = if total == 0 {
                                self.tr(
                                    "当前暂无本地记忆。使用 `/memory distill` 快速提炼，或使用 `/memory consolidate` 运行双阶段 LLM 语义归并。",
                                    "No local memories yet. Run `/memory distill` or `/memory consolidate` (2-phase LLM consolidation).",
                                )
                                .to_string()
                            } else if is_zh {
                                format!(
                                    "### 🧠 跨会话本地记忆（共 {total} 条，置顶 {pinned} 条）\n{}\n\n可用命令：`/memory distill` · `/memory consolidate`（双阶段 LLM 归并写入 `MEMORY.md`）· `/memory export`",
                                    preview.join("\n")
                                )
                            } else {
                                format!(
                                    "### 🧠 Local Memories ({total} total, {pinned} pinned)\n{}\n\nCommands: `/memory distill` · `/memory consolidate` (2-phase LLM consolidation to `MEMORY.md`) · `/memory export`",
                                    preview.join("\n")
                                )
                            };
                            self.session.messages.push(Message::assistant(body));
                            self.persist_active_session();
                            cx.notify();
                        }
                        _ => {
                            self.distill_active_session_memories(cx);
                            self.status_message = self.sync_remote.memory_notice.clone();
                            cx.notify();
                        }
                    }
                    return;
                }
                crate::workbench::SlashCommand::TogglePersistent { enabled } => {
                    let sid = self.session.id.clone();
                    let currently_on = self.aux_ui.persistent_goal_sessions.contains(&sid);
                    let next = enabled.unwrap_or(!currently_on);
                    if next {
                        self.aux_ui.persistent_goal_sessions.insert(sid);
                    } else {
                        self.aux_ui.persistent_goal_sessions.remove(&sid);
                    }
                    let msg = if self.language == Language::Chinese {
                        if next {
                            format!(
                                "已开启 Persistent 持续推进模式：当会话存在活动 `/goal` 时，每轮结束后将自动检查进度并驱动下一轮（运行中随时按 `{}`/`Alt+{}` 纠偏，或输入 `/persistent off` 关闭）。",
                                crate::ui_primitives::shortcut_label("⌘↵", "Ctrl+Enter"),
                                crate::ui_primitives::enter_key_label()
                            )
                        } else {
                            "已关闭本会话的 Persistent 持续推进模式。".to_string()
                        }
                    } else if next {
                        "Persistent mode ON: active `/goal` objectives will automatically continue across turns until completed (steer anytime mid-turn, or run `/persistent off` to stop).".to_string()
                    } else {
                        "Persistent mode OFF for this thread.".to_string()
                    };
                    self.status_message = msg.clone();
                    self.session.messages.push(Message::assistant(msg));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ConfigureStatusline { mode } => {
                    let next = match mode
                        .as_deref()
                        .map(|s| s.trim().to_ascii_lowercase())
                        .as_deref()
                    {
                        None | Some("") => match self.preferences.statusline_mode.as_str() {
                            "off" => "default",
                            "default" => "mcp",
                            "mcp" => "full",
                            "full" => "compact",
                            _ => "off",
                        },
                        Some("default" | "on" | "1" | "true") => "default",
                        Some("mcp") => "mcp",
                        Some("compact" | "min") => "compact",
                        Some("full" | "all") => "full",
                        Some("off" | "0" | "false" | "hide" | "none") => "off",
                        Some(other) => {
                            self.run_error = Some(if self.language == Language::Chinese {
                                format!("未知状态栏模式 `{other}`，可选：default / mcp / compact / full / off")
                            } else {
                                format!("Unknown `/statusline` mode `{other}`; choose default, mcp, compact, full, or off")
                            });
                            cx.notify();
                            return;
                        }
                    };
                    self.preferences.statusline_mode = next.to_string();
                    self.persist_active_session();
                    self.status_message = if self.language == Language::Chinese {
                        format!("已切换底部状态栏模式 (/statusline)：{next}")
                    } else {
                        format!("Updated footer `/statusline` mode: {next}")
                    };
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::CuaFlow { arg } => {
                    let is_zh = self.language == Language::Chinese;
                    let raw = arg.as_deref().map(str::trim).unwrap_or("");
                    if raw.is_empty()
                        || raw.eq_ignore_ascii_case("list")
                        || raw.eq_ignore_ascii_case("help")
                    {
                        let md = cnx_runtime::format_cua_templates_catalog_markdown(is_zh);
                        self.session.messages.push(Message::assistant(md));
                        self.persist_active_session();
                        self.notify_transcript(cx);
                        cx.notify();
                        return;
                    }
                    if matches!(
                        raw.to_ascii_lowercase().as_str(),
                        "install" | "export" | "init"
                    ) {
                        let ws = self.active_workspace_dir();
                        match cnx_runtime::install_builtin_cua_prompts(&ws) {
                            Ok(written) => {
                                self.refresh_custom_prompts();
                                let msg = if written.is_empty() {
                                    if is_zh {
                                        "当前工作区 `.codex/prompts/cua-*.md` 已存在，未覆盖现有自定义模板。".to_string()
                                    } else {
                                        "`.codex/prompts/cua-*.md` already exists in this workspace; preserved existing templates.".to_string()
                                    }
                                } else {
                                    let names = written
                                        .iter()
                                        .filter_map(|p| p.file_name().and_then(|s| s.to_str()))
                                        .map(|f| format!("`.codex/prompts/{f}`"))
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                    if is_zh {
                                        format!(
                                            "已导出 {} 个 Cua 2.0 跨应用斜杠模板至工作区：{names}",
                                            written.len()
                                        )
                                    } else {
                                        format!("Exported {} Cua 2.0 cross-app slash templates to workspace: {names}", written.len())
                                    }
                                };
                                self.session.messages.push(Message::assistant(msg));
                                self.persist_active_session();
                                self.notify_transcript(cx);
                            }
                            Err(err) => {
                                self.run_error = Some(err.to_string());
                            }
                        }
                        cx.notify();
                        return;
                    }
                    let (sub_tok, sub_args) =
                        raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
                    if let Some(slug) = cnx_runtime::resolve_cua_subcommand_slug(sub_tok) {
                        if self
                            .skill_prompt
                            .custom_prompts
                            .iter()
                            .all(|p| !p.name.eq_ignore_ascii_case(slug))
                        {
                            self.refresh_custom_prompts();
                        }
                        if let Some((idx, tmpl)) = self
                            .skill_prompt
                            .custom_prompts
                            .iter()
                            .enumerate()
                            .find(|(_, p)| p.name.eq_ignore_ascii_case(slug))
                            .map(|(i, p)| (i, p.clone()))
                        {
                            if sub_args.trim().is_empty()
                                && !cnx_runtime::extract_template_variables(&tmpl.body).is_empty()
                            {
                                self.skill_prompt.prompt_library_open = true;
                                self.select_prompt_library_template(idx, window, cx);
                                return;
                            }
                            auto_attach_cua_skill = true;
                            prompt = cnx_runtime::custom_prompts::expand_prompt_template(
                                &tmpl.body, sub_args,
                            );
                        }
                    } else {
                        let md = cnx_runtime::format_cua_templates_catalog_markdown(is_zh);
                        self.session.messages.push(Message::assistant(md));
                        self.persist_active_session();
                        self.notify_transcript(cx);
                        cx.notify();
                        return;
                    }
                }
            }
        } else if let Some(rest_cmd) = prompt.trim_start().strip_prefix('/') {
            let (name_tok, args) = rest_cmd
                .split_once(char::is_whitespace)
                .unwrap_or((rest_cmd, ""));
            if let Some((idx, tmpl)) = self
                .skill_prompt
                .custom_prompts
                .iter()
                .enumerate()
                .find(|(_, p)| p.name.eq_ignore_ascii_case(name_tok.trim()))
                .map(|(i, p)| (i, p.clone()))
            {
                if args.trim().is_empty()
                    && !cnx_runtime::extract_template_variables(&tmpl.body).is_empty()
                {
                    self.skill_prompt.prompt_library_open = true;
                    self.select_prompt_library_template(idx, window, cx);
                    return;
                }
                if tmpl.requires_cua_skill() {
                    auto_attach_cua_skill = true;
                }
                prompt = cnx_runtime::custom_prompts::expand_prompt_template(&tmpl.body, args);
            }
        }

        let mut skills = self
            .draft_state
            .draft_skills
            .remove(&self.session.id)
            .unwrap_or_default();
        if auto_attach_cua_skill
            && !skills
                .iter()
                .any(|s| s == cnx_runtime::CUA_COMPUTER_USE_SKILL_ID)
        {
            skills.push(cnx_runtime::CUA_COMPUTER_USE_SKILL_ID.to_string());
        }
        if prompt.contains("@plugin/") || prompt.contains("@plugin:") {
            for raw_tok in prompt.split_whitespace() {
                let tok = raw_tok.trim_matches(|c: char| ",.;:!?()[]{}".contains(c));
                if let Some(pid) = tok
                    .strip_prefix("@plugin/")
                    .or_else(|| tok.strip_prefix("@plugin:"))
                {
                    if !pid.is_empty() {
                        for sk in self.skill_registry.all() {
                            if sk.plugin_id.as_deref().is_some_and(|p| {
                                p.eq_ignore_ascii_case(pid) || p.starts_with(&format!("{pid}@"))
                            }) && !skills.contains(&sk.id)
                            {
                                skills.push(sk.id.clone());
                            }
                        }
                    }
                }
            }
        }
        let files = self
            .draft_state
            .draft_files
            .remove(&self.session.id)
            .unwrap_or_default();
        let images = self
            .draft_state
            .draft_images
            .remove(&self.session.id)
            .unwrap_or_default();

        if self.is_session_executing(&self.session.id) {
            self.follow_up_queues
                .entry(self.session.id.clone())
                .or_default()
                .push(desktop_state::QueuedPromptItem {
                    id: desktop_state::new_id(),
                    text: prompt,
                    mode: desktop_state::QueuedPromptMode::AfterTurn,
                    skills,
                    files,
                    images,
                    enqueued_after_message_id: self.session.messages.last().map(|m| m.id.clone()),
                });
            self.status_message = self
                .tr("已加入待执行队列", "Added to follow-up queue")
                .into();
            self.persist_active_session();
            cx.notify();
            return;
        }

        if crate::workbench::mentions::prompt_requests_browser_focus(&prompt)
            && !self.native_ui.browser_canvas.is_open()
        {
            let candidate_url = self
                .dev_preview
                .inputs
                .as_ref()
                .map(|i| i.preview_url_input.read(cx).value().trim().to_string())
                .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                .or_else(|| self.dev_preview.dev_server.snapshot().detected_url);
            if let Some(url) = candidate_url {
                let _ = self.native_ui.browser_canvas.open_or_navigate(&url, false);
            }
        }

        if prompt.trim_start().starts_with("/mcp:") {
            let all_prompts = self.mcp_manager.all_prompts();
            let raw_cmd = prompt
                .trim_start()
                .strip_prefix("/mcp:")
                .and_then(|s| s.split_whitespace().next())
                .unwrap_or("");
            let declared_args = raw_cmd
                .split_once(':')
                .and_then(|(srv, pname)| {
                    all_prompts
                        .iter()
                        .find(|(sid, sname, desc)| {
                            (sid == srv || sname == srv) && desc.name == pname
                        })
                        .map(|(_, _, desc)| desc.arguments.clone())
                })
                .unwrap_or_default();
            if let Some(inv) = cnx_runtime::mcp::parse_mcp_slash_invocation(&prompt, &declared_args)
            {
                let target_session = self.session.id.clone();
                let mgr = self.mcp_manager.clone();
                let worker = self.runtime.spawn(async move {
                    let (desc, msgs) = mgr
                        .get_prompt(&inv.server, &inv.prompt_name, inv.arguments)
                        .await?;
                    let mut parts = Vec::new();
                    if let Some(d) = desc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        parts.push(format!("[MCP Prompt Description: {d}]"));
                    }
                    for m in msgs {
                        if !m.text.trim().is_empty() {
                            parts.push(m.text);
                        }
                    }
                    if !inv.trailing_text.is_empty() {
                        parts.push(inv.trailing_text);
                    }
                    let expanded = parts.join("\n\n");
                    Ok::<String, anyhow::Error>(expand_mcp_resource_refs(&mgr, expanded).await)
                });
                cx.spawn(async move |this, cx| {
                    let outcome = worker.await;
                    let _ = this.update(cx, |this, cx| match outcome {
                        Ok(Ok(enriched)) => {
                            this.submit_prompt_for_session(
                                target_session.clone(),
                                enriched,
                                skills,
                                files,
                                images,
                                cx,
                            );
                        }
                        Ok(Err(err)) => {
                            if this.session.id == target_session {
                                this.run_error = Some(format!(
                                    "{}: {err:#}",
                                    this.tr("MCP Prompt 调用失败", "MCP Prompt failed")
                                ));
                            }
                            cx.notify();
                        }
                        Err(err) => {
                            if this.session.id == target_session {
                                this.run_error = Some(format!("MCP Prompt task error: {err}"));
                            }
                            cx.notify();
                        }
                    });
                })
                .detach();
                return;
            }
        }

        if prompt.contains("@mcp:") {
            let mgr = self.mcp_manager.clone();
            let base_prompt = prompt;
            let target_session = self.session.id.clone();
            let worker = self
                .runtime
                .spawn(async move { expand_mcp_resource_refs(&mgr, base_prompt).await });
            cx.spawn(async move |this, cx| {
                if let Ok(enriched) = worker.await {
                    let _ = this.update(cx, |this, cx| {
                        this.submit_prompt_for_session(
                            target_session.clone(),
                            enriched,
                            skills,
                            files,
                            images,
                            cx,
                        );
                    });
                }
            })
            .detach();
            return;
        }
        if self.aux_ui.best_of_n > 1 && self.overlay_ui.editing_message_id.is_none() {
            self.launch_best_of_n_arena(prompt, cx);
            return;
        }
        self.submit_prompt_with_attachments(prompt, skills, files, images, cx);
    }

    pub(crate) fn toggle_active_goal_milestone(&mut self, index: usize, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        if let Some(goal) = self
            .task_states
            .get_mut(&sid)
            .and_then(|st| st.goal.as_mut())
        {
            if goal.toggle_milestone(index) {
                self.persist_active_session();
                cx.notify();
            }
        }
    }

    pub(crate) fn run_active_goal_verification_gate(&mut self, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        let Some(cmd_str) = self
            .task_states
            .get_mut(&sid)
            .and_then(|st| st.goal.as_mut())
            .and_then(|goal| {
                let cmd = goal.verification_command.clone()?;
                goal.verification_status = cnx_app::task_state::GoalVerificationStatus::Running;
                Some(cmd)
            })
        else {
            return;
        };
        let ws = self.session_workspace_dir(&sid);
        cx.notify();
        let rt = self.runtime;
        cx.spawn(async move |this, cx| {
            let outcome = rt
                .spawn_blocking(move || {
                    let mut cmd = if cfg!(windows) {
                        let mut c = std::process::Command::new("cmd");
                        c.args(["/C", &cmd_str]);
                        c
                    } else {
                        let mut c = std::process::Command::new("sh");
                        c.args(["-c", &cmd_str]);
                        c
                    };
                    cnx_protocol::hide_std_console_window(&mut cmd);
                    cmd.current_dir(&ws);
                    match crate::file_browser::run_std_command_bounded(
                        &mut cmd,
                        "goal verification gate",
                        std::time::Duration::from_secs(60),
                        64 * 1024,
                    ) {
                        Ok(out) => {
                            let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
                            let err_s = String::from_utf8_lossy(&out.stderr);
                            if !err_s.trim().is_empty() {
                                if !combined.is_empty() {
                                    combined.push('\n');
                                }
                                combined.push_str(&err_s);
                            }
                            (out.status.success(), combined)
                        }
                        Err(err) => (false, err.to_string()),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let (passed, output) = match outcome {
                    Ok(pair) => pair,
                    Err(err) => (false, err.to_string()),
                };
                if let Some(goal) = this
                    .task_states
                    .get_mut(&sid)
                    .and_then(|st| st.goal.as_mut())
                {
                    goal.record_verification_result(passed, output);
                }
                this.status_message = if passed {
                    this.tr("目标验收门禁已通过", "Goal verification gate passed")
                        .into()
                } else {
                    this.tr(
                        "目标验收门禁未通过，可点击「一键回喂修复」交给智能体闭环",
                        "Goal verification gate failed — click Auto-Repair to feed back",
                    )
                    .into()
                };
                this.persist_active_session();
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn trigger_goal_auto_repair(&mut self, cx: &mut Context<Self>) {
        let prompt_opt = self
            .task_states
            .get(&self.session.id)
            .and_then(|st| st.goal.as_ref())
            .and_then(|g| g.build_auto_repair_prompt());
        if let Some(repair_prompt) = prompt_opt {
            self.submit_prompt(repair_prompt, cx);
        }
    }

    pub(crate) fn crystallize_active_session_to_skill_action(
        &mut self,
        scope: cnx_runtime::skill_crystallizer::SkillSaveScope,
        custom_name: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        let dlp = cnx_runtime::DlpConfig {
            enabled: true,
            custom_patterns: self.preferences.dlp_custom_patterns.clone(),
        };
        let is_zh = self.language == Language::Chinese;
        let artifact = match cnx_runtime::skill_crystallizer::crystallize_session_to_skill(
            &self.session,
            custom_name.as_deref(),
            &dlp,
        ) {
            Ok(art) => art,
            Err(_err) => {
                let msg = if is_zh {
                    "提炼技能失败：当前会话还没有可提炼的内容，请先完成至少一轮对话后重试。"
                } else {
                    "Could not crystallize this session yet: finish at least one exchange first, then retry."
                }
                .to_string();
                self.status_message = msg.clone();
                self.push_toast(crate::toast_stack::ToastKind::Warning, msg, None, cx);
                return None;
            }
        };
        let ws = self.active_workspace_dir();
        let global_skills_dir = desktop_state::state_root().join("skills");
        match cnx_runtime::skill_crystallizer::save_crystallized_skill(
            &artifact,
            scope,
            &ws,
            &global_skills_dir,
        ) {
            Ok(saved_path) => {
                self.skill_registry = cnx_runtime::SkillRegistry::with_workspace_skills(&ws);
                let msg = if self.language == Language::Chinese {
                    format!(
                        "已将当前会话提炼为可复用技能 `{}`（已自动 DLP 脱敏）：`{}`",
                        artifact.slug,
                        saved_path.display()
                    )
                } else {
                    format!(
                        "Crystallized session into DLP-redacted skill `{}` at `{}`",
                        artifact.slug,
                        saved_path.display()
                    )
                };
                self.status_message = msg.clone();
                self.session.messages.push(Message::assistant(msg));
                self.persist_active_session();
                cx.notify();
                Some(saved_path)
            }
            Err(err) => {
                // Report locally (toast + status) with a localized reason instead of dumping a raw
                // English path error into the conversation stream.
                let msg = Self::skill_save_error_notice(&err, is_zh);
                self.status_message = msg.clone();
                self.push_toast(crate::toast_stack::ToastKind::Error, msg, None, cx);
                None
            }
        }
    }

    fn skill_save_error_notice(error: &anyhow::Error, is_zh: bool) -> String {
        let io_kind = error
            .chain()
            .find_map(|cause| cause.downcast_ref::<std::io::Error>().map(|io| io.kind()));
        match (io_kind, is_zh) {
            (Some(std::io::ErrorKind::PermissionDenied), true) => {
                "提炼技能失败：技能目录不可写（权限被拒绝）。请检查目标文件夹权限后重试。".to_string()
            }
            (Some(std::io::ErrorKind::PermissionDenied), false) => {
                "Could not save the skill: permission denied writing the skill folder. Check folder permissions and retry.".to_string()
            }
            (_, true) => {
                "提炼技能失败：无法写入技能目录，请检查目录权限或磁盘空间后重试。".to_string()
            }
            (_, false) => {
                "Could not save the skill: failed to write the skill folder. Check permissions and disk space, then retry.".to_string()
            }
        }
    }
}
