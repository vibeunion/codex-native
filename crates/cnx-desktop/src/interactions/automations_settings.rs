use super::*;

impl PiDesktopApp {
    pub(super) fn trigger_automation_job(&mut self, index: usize, cx: &mut Context<Self>) {
        self.trigger_automation_job_with_context(index, None, cx);
    }

    pub(super) fn trigger_automation_job_with_context(
        &mut self,
        index: usize,
        extra_context: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self.auto_state.automations.get(index).cloned() else {
            return;
        };
        if self.active_runs.values().any(|r| {
            r.automation_source
                .as_ref()
                .is_some_and(|(aid, _)| aid == &job.id)
        }) {
            return;
        }
        let now = desktop_state::now();
        self.auto_state.automations[index].next_run = job.next_run_after(now);

        let pr_from_ctx = extra_context.as_deref().and_then(|ctx| {
            let start = ctx.find("[PR_NUMBER:")? + "[PR_NUMBER:".len();
            let end = ctx[start..].find(']')? + start;
            ctx[start..end].trim().parse::<u64>().ok()
        });
        let target_ws = match job
            .workspace_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(dir) => {
                let path = PathBuf::from(dir);
                if !path.is_dir() {
                    let msg = if self.language == Language::Chinese {
                        format!("自动化已阻塞：目标工作目录不存在或不可访问（{dir}）")
                    } else {
                        format!(
                            "Automation blocked: configured workspace directory is missing ({dir})"
                        )
                    };
                    self.auto_state.automations[index].last_status =
                        Some("blocked: workspace missing".into());
                    self.auto_state.automation_error = msg.clone();
                    self.status_message = msg;
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                path
            }
            None => self.workspace_dir.clone(),
        };
        let base_prompt = job.effective_prompt_with_memory();
        let full_prompt = match extra_context {
            Some(ctx) if !ctx.trim().is_empty() => {
                format!("{base_prompt}\n\n[Triggered Event Context]:\n{ctx}")
            }
            _ => base_prompt,
        };

        let existing_reuse_id = if job.reuse_thread {
            job.reuse_thread_id
                .as_ref()
                .filter(|sid| self.session_ref(sid).is_some())
                .cloned()
        } else {
            None
        };

        if let Some(reuse_id) = existing_reuse_id {
            if let Some(s) = self.session_mut(&reuse_id) {
                s.cwd = Some(target_ws.to_string_lossy().into_owned());
                if job.model.is_some() {
                    s.model = job.model.clone();
                }
                if s.messages.len() > 24 {
                    let _ = cnx_runtime::compact::compact_conversation(
                        &mut s.messages,
                        &cnx_runtime::compact::ManualCompactOptions::default(),
                    );
                }
            }
            self.auto_state
                .automation_run_starts
                .insert(reuse_id.clone(), now);
            self.submit_prompt_for_session(
                reuse_id.clone(),
                full_prompt,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                cx,
            );
            if let Some(run) = self.active_runs.get_mut(&reuse_id) {
                run.automation_source = Some((job.id, job.name));
            }
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
            cx.notify();
            return;
        }

        let new_id = desktop_state::new_id();
        let mut session = Session::new(new_id.clone(), format!("[Auto] {}", job.name));
        session.set_engine(self.preferences.engine);
        session.initiator = cnx_protocol::SessionInitiator::Automation;
        session.initiator_label = Some(job.name.clone());
        session.cwd = Some(target_ws.to_string_lossy().into_owned());
        session.model = job.model.clone();
        session.sandbox_mode_override = job
            .sandbox_mode
            .map(crate::execution::format_session_sandbox_mode_override);
        self.session_summaries.insert(
            new_id.clone(),
            desktop_state::SessionSummary::from_session(&session),
        );
        self.session_history.insert(new_id.clone(), session);
        self.conversations.insert(
            0,
            ConversationItem {
                id: new_id.clone(),
                title: format!("[Auto] {}", job.name),
                is_active: false,
            },
        );
        if job.reuse_thread {
            self.auto_state.automations[index].reuse_thread_id = Some(new_id.clone());
        }

        if job.use_worktree {
            let ws = target_ws;
            let trusted = self.is_workspace_trusted(&ws);
            let trigger_filter = job.trigger_filter.clone();
            let sid = new_id.clone();
            let job_id = job.id.clone();
            let job_name = job.name.clone();
            let rt = self.runtime;
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
            cx.notify();
            let job_id_for_block = job.id.clone();
            cx.spawn(async move |this, cx| {
                let wt_result = rt
                    .spawn_blocking(move || -> anyhow::Result<cnx_runtime::worktree::WorktreeInfo> {
                        anyhow::ensure!(
                            cnx_runtime::worktree::is_git_repo(&ws),
                            "Workspace is not a Git repository; cannot create isolated worktree"
                        );
                        let info = if let Some(pr_num) = pr_from_ctx {
                            github::checkout_pr_into_worktree(&ws, pr_num, &trigger_filter)?
                        } else {
                            cnx_runtime::worktree::create_thread_worktree(&ws, &sid)?
                        };
                        if trusted {
                            let _ = cnx_runtime::worktree::run_worktree_setup_script(
                                &ws, &info.path,
                            );
                        }
                        Ok(info)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let blocked_err: Option<String> = match wt_result {
                        Ok(Ok(info)) => {
                            if let Some(s) = this.session_mut(&new_id) {
                                s.worktree_path =
                                    Some(info.path.to_string_lossy().into_owned());
                                s.worktree_branch = Some(info.branch);
                                s.base_branch = Some(info.base_branch);
                            }
                            this.auto_state
                                .automation_run_starts
                                .insert(new_id.clone(), now);
                            this.submit_prompt_for_session(
                                new_id.clone(),
                                full_prompt,
                                Vec::new(),
                                Vec::new(),
                                Vec::new(),
                                cx,
                            );
                            if let Some(run) = this.active_runs.get_mut(&new_id) {
                                run.automation_source = Some((job_id, job_name));
                            }
                            None
                        }
                        Ok(Err(err)) => Some(err.to_string()),
                        Err(err) => Some(format!("worktree task failed: {err}")),
                    };
                    if let Some(err_text) = blocked_err {
                        if let Some(job) = this
                            .auto_state
                            .automations
                            .iter_mut()
                            .find(|a| a.id == job_id_for_block)
                        {
                            job.last_status = Some(format!("blocked: {err_text}"));
                        }
                        if let Some(session) = this.session_mut(&new_id) {
                            session.worktree_path = None;
                            session.worktree_branch = None;
                            session.base_branch = None;
                        }
                        if let Some(state) = this.task_states.get_mut(&new_id) {
                            state.error = Some(err_text.clone());
                        }
                        this.auto_state.automation_error = if this.language == Language::Chinese {
                            format!("自动化已阻塞：Worktree 创建失败，未启动任务（{err_text}）")
                        } else {
                            format!("Automation blocked: worktree creation failed; run was not started ({err_text})")
                        };
                        this.status_message = this.auto_state.automation_error.clone();
                    }
                    this.persist_active_session();
                    cx.emit(projects::ProjectEvent::RefreshTree);
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let target_id = new_id;
        self.auto_state
            .automation_run_starts
            .insert(target_id.clone(), now);
        self.submit_prompt_for_session(
            target_id.clone(),
            full_prompt,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            cx,
        );
        if let Some(run) = self.active_runs.get_mut(&target_id) {
            run.automation_source = Some((job.id, job.name));
        }
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    pub(crate) fn skill_display_name(&self, skill_id: &str) -> String {
        let is_zh = self.language == Language::Chinese;
        match self.skill_registry.get(skill_id) {
            Some(skill) => skill.localized_name(is_zh).to_string(),
            None => skill_id.to_string(),
        }
    }

    pub fn toggle_voice_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.native_ui.voice_input.is_active() {
            self.native_ui.voice_status = voice_input::VoiceStatus::Transcribing;
            self.overlay_ui.voice_recording_started_at = None;
            self.status_message = self.tr("正在转写语音…", "Transcribing voice input…").into();
            self.native_ui.voice_input.stop();
            cx.notify();
            return;
        }

        let chinese = self.language == Language::Chinese;
        let config = self.effective_voice_config();
        self.native_ui.voice_input.update_config(config.clone());
        self.aux_ui.voice_prefix = Some(self.input_state.read(cx).value().to_string());
        if let Some(issue) = voice_input::voice_readiness_issue(&config) {
            let message = voice_input::voice_readiness_message(&issue, chinese);
            self.aux_ui.voice_prefix = None;
            self.native_ui.voice_status = voice_input::VoiceStatus::Error(message.clone());
            self.status_message = message.clone();
            self.push_toast(
                crate::toast_stack::ToastKind::Error,
                self.tr("语音输入不可用", "Voice input unavailable")
                    .to_string(),
                Some(message),
                cx,
            );
            self.focus_composer(window, cx);
            cx.notify();
            return;
        }
        match self.native_ui.voice_input.start() {
            Ok(()) => {
                self.native_ui.voice_status = voice_input::VoiceStatus::Recording;
                self.overlay_ui.voice_recording_started_at = Some(std::time::Instant::now());
                self.overlay_ui.voice_received_transcript = false;
                self.status_message = self
                    .tr(
                        "正在录音（上限 05:00），点击停止并转写",
                        "Recording (max 05:00); click to stop and transcribe",
                    )
                    .into();
                self.poll_voice_events(window, cx);
            }
            Err(error) => {
                let message = voice_input::localize_voice_error(&error.to_string(), chinese);
                self.aux_ui.voice_prefix = None;
                self.overlay_ui.voice_recording_started_at = None;
                self.overlay_ui.voice_received_transcript = false;
                self.native_ui.voice_status = voice_input::VoiceStatus::Error(message.clone());
                self.status_message = message.clone();
                self.push_toast(
                    crate::toast_stack::ToastKind::Error,
                    self.tr("语音输入不可用", "Voice input unavailable")
                        .to_string(),
                    Some(message),
                    cx,
                );
            }
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(super) fn poll_voice_events(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        const MAX_VOICE_RECORDING_SECS: u64 = 300;
        let controller = self.native_ui.voice_input.clone();
        let mut tick_counter: u32 = 0;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            tick_counter = tick_counter.wrapping_add(1);
            let events = controller.drain_events();
            if events.is_empty() {
                if this.upgrade().is_none() {
                    controller.stop();
                    break;
                }
                // Refresh MM:SS recording timer ~4x/sec and enforce the 5-minute auto-stop cap.
                if tick_counter.is_multiple_of(4) && controller.is_active() {
                    let _ = this.update_in(cx, |this, _, cx| {
                        if let Some(started) = this.overlay_ui.voice_recording_started_at {
                            if started.elapsed().as_secs() >= MAX_VOICE_RECORDING_SECS {
                                this.overlay_ui.voice_recording_started_at = None;
                                this.native_ui.voice_status =
                                    voice_input::VoiceStatus::Transcribing;
                                let msg = this
                                    .tr(
                                        "录音已达 5 分钟上限，已自动停止并开始转写",
                                        "Reached 5-minute recording limit; stopping and transcribing",
                                    )
                                    .to_string();
                                this.status_message = msg.clone();
                                this.push_toast(
                                    crate::toast_stack::ToastKind::Info,
                                    this.tr("已自动停止录音", "Recording auto-stopped")
                                        .to_string(),
                                    Some(msg),
                                    cx,
                                );
                                this.native_ui.voice_input.stop();
                            }
                            cx.notify();
                        }
                    });
                }
                continue;
            }
            let finished = events
                .iter()
                .any(|event| matches!(event, voice_input::VoiceEvent::Finished));
            if this
                .update_in(cx, |this, window, cx| {
                    for event in events {
                        this.apply_voice_event(event, window, cx);
                    }
                    this.notify_composer(cx);
                    cx.notify();
                })
                .is_err()
            {
                controller.stop();
                break;
            }
            // Finished is published after the worker has released the active
            // flag. Waiting for the event itself avoids a small race where the
            // poller observes `active == false` before the final event is queued.
            if finished {
                break;
            }
        })
        .detach();
    }

    pub(super) fn apply_voice_event(
        &mut self,
        event: voice_input::VoiceEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            voice_input::VoiceEvent::Transcript { text, kind } => {
                if !text.trim().is_empty() {
                    self.overlay_ui.voice_received_transcript = true;
                }
                let prefix = self.aux_ui.voice_prefix.as_deref().unwrap_or_default();
                let transcript_for_display = match kind {
                    voice_input::TranscriptKind::Provisional => {
                        voice_input::append_transcript_segment(&self.aux_ui.voice_committed, &text)
                    }
                    voice_input::TranscriptKind::Final => {
                        self.aux_ui.voice_committed = voice_input::append_transcript_segment(
                            &self.aux_ui.voice_committed,
                            &text,
                        );
                        self.aux_ui.voice_committed.clone()
                    }
                };
                let composed = voice_input::compose_transcript(prefix, &transcript_for_display);
                self.input_state.update(cx, |input, cx| {
                    input.replace_all(composed.clone(), window, cx);
                    let end = composed.len();
                    input.set_selected_range(end..end, cx);
                });
                self.draft_state
                    .drafts
                    .insert(self.session.id.clone(), composed);
                self.persist_active_session();
                if !self.native_ui.voice_input.is_active() {
                    self.native_ui.voice_status = voice_input::VoiceStatus::Transcribing;
                }
                self.focus_composer(window, cx);
            }
            voice_input::VoiceEvent::Error(error) => {
                self.overlay_ui.voice_recording_started_at = None;
                let message =
                    voice_input::localize_voice_error(&error, self.language == Language::Chinese);
                tracing::error!(
                    raw_error = %error,
                    localized = %message,
                    "Voice input worker reported transcription error"
                );
                self.native_ui.voice_status = voice_input::VoiceStatus::Error(message.clone());
                self.status_message = message.clone();
                self.push_toast(
                    crate::toast_stack::ToastKind::Error,
                    self.tr("语音输入出错", "Voice input error").to_string(),
                    Some(message),
                    cx,
                );
            }
            voice_input::VoiceEvent::Finished => {
                self.overlay_ui.voice_recording_started_at = None;
                if !matches!(
                    self.native_ui.voice_status,
                    voice_input::VoiceStatus::Error(_)
                ) {
                    self.native_ui.voice_status = voice_input::VoiceStatus::Idle;
                    if self.overlay_ui.voice_received_transcript {
                        self.status_message = self
                            .tr(
                                "语音转写完成，已填入输入框",
                                "Voice transcription added to composer",
                            )
                            .into();
                    } else {
                        let empty_msg = self
                            .tr(
                                "未识别到有效语音（静音或录音过短）",
                                "No speech detected (silent or recording too short)",
                            )
                            .to_string();
                        self.status_message = empty_msg.clone();
                        self.push_toast(
                            crate::toast_stack::ToastKind::Info,
                            self.tr("未识别到语音", "No speech detected").to_string(),
                            Some(empty_msg),
                            cx,
                        );
                    }
                }
                self.overlay_ui.voice_received_transcript = false;
                self.aux_ui.voice_prefix = None;
                self.aux_ui.voice_committed.clear();
            }
        }
    }
    pub(super) fn remember_scroll(&mut self) {
        // Renderer-local only: never serialize reading position into chat data.
        const MAX_SCROLL_MEMORY: usize = 32;
        if self.scroll_ui.scroll_memory.len() >= MAX_SCROLL_MEMORY
            && !self.scroll_ui.scroll_memory.contains_key(&self.session.id)
        {
            let evict_key = self
                .session_lru
                .iter()
                .find(|id| {
                    *id != &self.session.id && self.scroll_ui.scroll_memory.contains_key(*id)
                })
                .cloned()
                .or_else(|| {
                    self.scroll_ui
                        .scroll_memory
                        .keys()
                        .find(|id| *id != &self.session.id)
                        .cloned()
                });
            if let Some(key) = evict_key {
                self.scroll_ui.scroll_memory.remove(&key);
            }
        }
        self.scroll_ui.scroll_memory.insert(
            self.session.id.clone(),
            (
                self.scroll_ui.transcript_list.clone(),
                self.scroll_ui.scroll_pinned,
            ),
        );
    }
    pub fn change_language(
        &mut self,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.language = language;
        self.preferences.language = language;
        let theme = self.theme_preference;
        let theme_labels = settings::settings_choices(settings::theme_labels(language));
        for state in [
            &self.settings_ui.settings_appearance_theme,
            &self.settings_ui.settings_footer_theme,
        ] {
            state.update(cx, |state, cx| {
                state.set_items(theme_labels.clone(), window, cx);
                state.set_selected_index(
                    Some(IndexPath::new(settings::theme_index(theme))),
                    window,
                    cx,
                );
            });
        }
        let language_index = if language == Language::Chinese { 0 } else { 1 };
        self.settings_ui.settings_engine.update(cx, |state, cx| {
            state.set_items(
                settings::settings_choices(settings::engine_labels(language)),
                window,
                cx,
            );
            state.set_selected_index(
                Some(IndexPath::new(settings::engine_index(self.session.engine))),
                window,
                cx,
            );
        });
        self.settings_ui
            .settings_auth_provider
            .update(cx, |state, cx| {
                state.set_items(
                    settings::settings_choices(settings::auth_provider_labels(language)),
                    window,
                    cx,
                );
                state.set_selected_index(
                    Some(IndexPath::new(settings::auth_provider_index(
                        self.preferences.auth_provider,
                    ))),
                    window,
                    cx,
                );
            });
        let oauth_add_idx = self
            .provider_ui
            .account_oauth_provider
            .read(cx)
            .selected_index(cx);
        self.provider_ui
            .account_oauth_provider
            .update(cx, |state, cx| {
                state.set_items(
                    settings::settings_choices(settings::oauth_only_provider_labels(language)),
                    window,
                    cx,
                );
                state.set_selected_index(oauth_add_idx.or(Some(IndexPath::new(0))), window, cx);
            });
        for state in [
            &self.settings_ui.settings_general_language,
            &self.settings_ui.settings_footer_language,
        ] {
            state.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::new(language_index)), window, cx);
            });
        }
        self.settings_ui.settings_saved = false;
        self.sync_all_input_placeholders(language, window, cx);
        self.settings_ui.settings_saved = true;
        self.settings_ui.settings_error.clear();
        self.persist_active_session();
        cx.notify();
    }

    pub(super) fn sync_all_input_placeholders(
        &self,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = language.text();
        let composer_ph = t.input_placeholder_for(&self.identity);
        for (field, ph) in [
            (&self.input_state, composer_ph.as_str()),
            (&self.aux_ui.subagent_prompt_input, t.ph_subagent_prompt),
            (&self.ws_ops.preview_edit_input, t.ph_preview_edit),
            (&self.aux_ui.split_composer_input, t.ph_split_composer),
        ] {
            field.update(cx, |ta, cx| ta.set_placeholder(ph, window, cx));
        }
        if let Some(sp) = &self.skill_prompt.inputs {
            sp.prompt_body_input.update(cx, |ta, cx| {
                ta.set_placeholder(t.ph_prompt_body, window, cx)
            });
        }
        if let Some(gh) = &self.gh.inputs {
            gh.pr_body_input
                .update(cx, |ta, cx| ta.set_placeholder(t.ph_pr_body, window, cx));
        }

        for (field, ph) in [
            (&self.settings_ui.settings_key_input, t.api_key_placeholder),
            (&self.provider_ui.channel_key_input, t.api_key_placeholder),
            (&self.provider_ui.account_label_input, t.ph_account_label),
            (&self.provider_ui.channel_name_input, t.ph_channel_name),
            (&self.provider_ui.discovery_search_input, t.ph_model_search),
            (&self.provider_ui.model_search_input, t.ph_model_search),
            (&self.provider_ui.custom_model_input, t.ph_custom_model),
            (&self.terminal_ui.terminal_input, t.ph_terminal_cmd),
            (&self.review_ui.review_search, t.ph_review_search),
            (&self.sidebar.search_input, t.ph_search_tasks),
            (&self.aux_ui.shortcut_search_input, t.ph_search_shortcuts),
            (&self.review_ui.review_comment_input, t.ph_review_comment),
            (&self.review_ui.review_commit_input, t.ph_review_commit),
            (&self.review_ui.review_pr_title_input, t.ph_review_pr_title),
            (&self.overlay_ui.palette_query, t.ph_palette_query),
            (&self.overlay_ui.user_question_input, t.ph_user_question),
            (&self.ws_ops.ws_search_query_input, t.ph_ws_search_query),
            (&self.ws_ops.ws_search_path_input, t.ph_ws_search_path),
            (&self.aux_ui.subagent_name_input, t.ph_subagent_name),
            (&self.aux_ui.subagent_desc_input, t.ph_subagent_desc),
            (&self.aux_ui.subagent_tools_input, t.ph_subagent_tools),
            (&self.review_ui.stash_msg_input, t.ph_stash_msg),
            (&self.ws_ops.clone_repo_input, t.ph_clone_repo),
            (&self.aux_ui.shortcut_key_input, t.ph_shortcut_key),
            (&self.aux_ui.side_chat_input, t.ph_side_chat),
            (
                &self.terminal_ui.terminal_action_label_input,
                t.ph_terminal_action_label,
            ),
            (
                &self.terminal_ui.terminal_action_cmd_input,
                t.ph_terminal_action_cmd,
            ),
            (
                &self.codex_eco.codex_marketplace_url_input,
                t.ph_codex_marketplace_url,
            ),
            (
                &self.codex_eco.personality_note_input,
                t.ph_personality_note,
            ),
            (&self.aux_ui.thread_find_input, t.ph_thread_find),
            (&self.git_tools.git_hook_cmd_input, t.ph_git_hook_cmd),
            (&self.sidebar.tag_input, t.ph_tag_name),
        ] {
            field.update(cx, |input, cx| input.set_placeholder(ph, window, cx));
        }

        if let Some(sr) = &self.sync_remote.inputs {
            for (field, ph) in [
                (&sr.gist_id_input, t.ph_gist_id),
                (&sr.gist_passphrase_input, t.ph_gist_passphrase),
                (&sr.gist_token_input, t.ph_gist_token),
                (&sr.remote_repo_input, t.ph_remote_repo),
                (&sr.update_repo_input, t.ph_update_repo),
                (&sr.extra_repo_input, t.ph_extra_repo),
                (&sr.doc_slug_input, t.ph_doc_slug),
                (&sr.direct_remote_target_input, t.ph_direct_remote_target),
                (&sr.direct_remote_key_input, t.ph_direct_remote_key),
                (&sr.mcp_registry_search_input, t.ph_mcp_registry_search),
                (&sr.marketplace_repo_input, t.market_repo_placeholder),
                (&sr.marketplace_search_input, t.market_search_placeholder),
                (&sr.memory_title_input, t.ph_memory_title),
                (&sr.memory_content_input, t.ph_memory_content),
                (
                    &sr.memory_search_input,
                    if language == Language::Chinese {
                        "筛选记忆…"
                    } else {
                        "Filter memories..."
                    },
                ),
            ] {
                field.update(cx, |input, cx| input.set_placeholder(ph, window, cx));
            }
        }
        if let Some(gh) = &self.gh.inputs {
            for (field, ph) in [
                (&gh.gh_review_body_input, t.ph_gh_review_body),
                (&gh.pr_title_input, t.ph_pr_title),
            ] {
                field.update(cx, |input, cx| input.set_placeholder(ph, window, cx));
            }
        }
        if let Some(dp) = &self.dev_preview.inputs {
            dp.preview_pin_note_input.update(cx, |input, cx| {
                input.set_placeholder(t.ph_preview_pin_note, window, cx)
            });
        }
        if let Some(ph_inputs) = &self.policy_hooks.inputs {
            for (field, ph) in [
                (&ph_inputs.budget_daily_input, t.ph_budget_unlimited),
                (&ph_inputs.budget_session_input, t.ph_budget_unlimited),
                (&ph_inputs.budget_auto_input, t.ph_budget_unlimited),
                (&ph_inputs.route_subagent_input, t.ph_route_subagent),
                (&ph_inputs.route_compact_input, t.ph_route_compact),
                (&ph_inputs.route_summary_input, t.ph_route_summary),
                (&ph_inputs.hook_name_input, t.ph_hook_name),
            ] {
                field.update(cx, |input, cx| input.set_placeholder(ph, window, cx));
            }
        }
        if let Some(mcp) = &self.mcp_ui.inputs {
            for (field, ph) in [
                (&mcp.mcp_inspector_tool_input, t.ph_mcp_inspector_tool),
                (&mcp.mcp_secret_env_key_input, t.ph_mcp_secret_env),
                (&mcp.mcp_secret_name_input, t.ph_mcp_secret_name),
                (&mcp.mcp_command_or_url_input, t.ph_mcp_command_or_url),
            ] {
                field.update(cx, |input, cx| input.set_placeholder(ph, window, cx));
            }
        }
        if let Some(sp) = &self.skill_prompt.inputs {
            for (field, ph) in [
                (&sp.prompt_name_input, t.ph_prompt_name),
                (&sp.prompt_desc_input, t.ph_prompt_desc),
                (&sp.skill_search_input, t.skills_search_placeholder),
                (&sp.skill_slug_input, t.skills_editor_slug_placeholder),
                (&sp.skill_name_input, t.skills_editor_name_placeholder),
                (&sp.skill_name_en_input, t.skills_editor_name_en_placeholder),
                (&sp.skill_desc_input, t.skills_editor_desc_placeholder),
                (&sp.skill_desc_en_input, t.skills_editor_desc_en_placeholder),
                (&sp.skill_github_input, t.skills_github_placeholder),
                (
                    &sp.skill_record_name_input,
                    t.skills_record_name_placeholder,
                ),
                (
                    &sp.skill_record_desc_input,
                    t.skills_record_desc_placeholder,
                ),
            ] {
                field.update(cx, |input, cx| input.set_placeholder(ph, window, cx));
            }
        }
    }

    pub fn set_engine_mode(
        &mut self,
        engine: cnx_runtime::EngineKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !settings::engine_switch_available() {
            return;
        }
        let token = match engine {
            cnx_runtime::EngineKind::PiNative => SharedString::from("Pi native"),
            cnx_runtime::EngineKind::CodexCompatible => SharedString::from("Codex"),
        };
        self.change_engine(&token, cx);
        let idx = settings::engine_index(self.session.engine);
        self.settings_ui.settings_engine.update(cx, |state, cx| {
            state.set_selected_index(Some(IndexPath::new(idx)), window, cx);
        });
        if self.settings_ui.settings_error.is_empty() {
            self.status_message = match self.session.engine {
                cnx_runtime::EngineKind::PiNative => self
                    .tr(
                        "运行引擎已切换为：Pi 自由模式（纯内置原生内核）",
                        "Switched runtime engine: Pi Native (built-in runtime)",
                    )
                    .into(),
                cnx_runtime::EngineKind::CodexCompatible => self
                    .tr(
                        "运行引擎已切换为：Codex 双擎主备（优先 App-Server，自动回退内置内核）",
                        "Switched runtime engine: Codex Dual-Engine",
                    )
                    .into(),
            };
        }
        cx.notify();
    }

    pub fn change_engine(&mut self, value: &SharedString, cx: &mut Context<Self>) {
        if !settings::engine_switch_available() {
            return;
        }
        if self.is_executing {
            self.settings_ui.settings_error = self
                .tr(
                    "当前会话正在运行，完成或停止后再切换引擎。",
                    "Finish or stop the active turn before switching engines.",
                )
                .into();
            cx.notify();
            return;
        }
        let engine = if value.as_ref().starts_with("Pi") {
            cnx_runtime::EngineKind::PiNative
        } else {
            cnx_runtime::EngineKind::CodexCompatible
        };
        if self.session.engine == engine {
            return;
        }
        if self.session.messages.is_empty() {
            self.session.set_engine(engine);
            if let Some(hist) = self.session_history.get_mut(&self.session.id) {
                hist.set_engine(engine);
            }
            self.preferences.engine = engine;
            self.preferences.policy_profile =
                cnx_runtime::PolicyProfile::default_for_engine(engine);
            self.settings_ui.settings_saved = false;
            self.settings_ui.settings_error.clear();
            self.persist_active_session();
            cx.notify();
            return;
        }
        self.persist_active_session();
        self.remember_scroll();
        let fork = self.session.fork(
            format!("{}-{}", self.session.id, desktop_state::new_id()),
            engine,
        );
        self.session_summaries.insert(
            fork.id.clone(),
            desktop_state::SessionSummary::from_session(&fork),
        );
        self.session_history.insert(fork.id.clone(), fork.clone());
        self.session = fork;
        for entry in &mut self.conversations {
            entry.is_active = false;
        }
        self.conversations.insert(
            0,
            ConversationItem {
                id: self.session.id.clone(),
                title: self.session.title.clone(),
                is_active: true,
            },
        );
        self.scroll_ui.transcript_list = self.new_transcript_list(cx);
        self.scroll_ui.scroll_pinned = true;
        self.restore_task_state();
        self.preferences.engine = engine;
        self.preferences.policy_profile = cnx_runtime::PolicyProfile::default_for_engine(engine);
        self.settings_ui.settings_saved = false;
        self.settings_ui.settings_error.clear();
        self.persist_active_session();
        cx.notify();
    }

    pub fn change_auth_provider(&mut self, value: &SharedString, cx: &mut Context<Self>) {
        let provider = match value.as_ref() {
            "ChatGPT OAuth" => Some(cnx_runtime::auth::AuthProvider::ChatGpt),
            "DeepSeek OAuth" => Some(cnx_runtime::auth::AuthProvider::DeepSeek),
            settings::ACCOUNT_OAUTH_LABEL => Some(cnx_runtime::auth::AuthProvider::Provider),
            "Native OAuth" => Some(cnx_runtime::auth::AuthProvider::Pi),
            "自定义 OAuth" | "Custom OAuth" => Some(cnx_runtime::auth::AuthProvider::Custom),
            _ => None,
        };
        self.preferences.auth_provider = provider;
        self.settings_ui.settings_saved = false;
        self.settings_ui.settings_error.clear();
        cx.notify();
    }

    pub fn start_oauth_login(&mut self, cx: &mut Context<Self>) {
        let provider = self
            .selected_oauth_provider_for_add(cx)
            .or(self.preferences.auth_provider);
        let Some(provider) = provider else {
            self.settings_ui.settings_error = self
                .tr("请先选择 OAuth 提供方。", "Select an OAuth provider first.")
                .into();
            cx.notify();
            return;
        };
        let label_hint = self
            .provider_ui
            .account_label_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if provider == cnx_runtime::auth::AuthProvider::Provider {
            self.start_provider_oauth_login(label_hint, cx);
            return;
        }
        let listener = match cnx_runtime::auth::OAuthCallbackListener::bind_sync() {
            Ok(listener) => listener,
            Err(error) => {
                self.settings_ui.settings_error = format!("OAuth callback unavailable: {error:#}");
                cx.notify();
                return;
            }
        };
        let config = match cnx_runtime::auth::OAuthProviderConfig::from_environment(provider) {
            Ok(config) => config,
            Err(error) => {
                self.settings_ui.settings_error = format!(
                    "{}: {error:#}",
                    self.tr(
                        "OAuth 提供方未配置官方端点",
                        "Official OAuth endpoints are not configured",
                    )
                );
                cx.notify();
                return;
            }
        };
        let flow = match cnx_runtime::auth::begin_pkce(&config, listener.redirect_uri()) {
            Ok(flow) => flow,
            Err(error) => {
                self.settings_ui.settings_error = format!("OAuth flow unavailable: {error:#}");
                cx.notify();
                return;
            }
        };
        if let Err(error) = crate::open_external::open_external_url(flow.authorization_url.as_str())
        {
            self.settings_ui.settings_error = format!(
                "{}: {error:#}",
                self.tr("无法打开登录页", "Could not open login page")
            );
            cx.notify();
            return;
        }
        self.settings_ui.settings_error = self
            .tr(
                "已打开浏览器，等待 OAuth 回调……",
                "Browser opened; waiting for the OAuth callback…",
            )
            .into();
        let store = cnx_runtime::auth::CredentialStore::new(
            cnx_runtime::auth::CredentialStore::default_path(),
        );
        let proxy = self.preferences.proxy.clone();
        let worker = self.runtime.spawn(async move {
            let code = listener.wait(&flow.state).await?;
            let client = proxy
                .build_reqwest_client(30)
                .unwrap_or_else(|_| cnx_runtime::auth::shared_auth_http_client());
            let token = cnx_runtime::auth::exchange_code(&client, &config, &flow, &code).await?;
            let account_id = format!(
                "acct-{}-{}",
                provider.as_str(),
                cnx_runtime::auth::random_id_for_tests()
            );
            let cred = cnx_runtime::auth::AccountCredential::from_oauth_token(
                account_id.clone(),
                token.clone(),
            );
            let id_info = cred
                .id_token
                .as_deref()
                .map(cnx_runtime::auth::extract_jwt_profile)
                .unwrap_or_else(|| cnx_runtime::auth::extract_jwt_profile(&cred.access_token));
            store.save(token.clone().into())?;
            store.save_account_token(cred.clone())?;
            Ok::<_, anyhow::Error>((provider, account_id, cred, id_info))
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok((provider, account_id, cred, id_info))) => {
                        let (base_url, wire_api) =
                            cnx_runtime::provider_registry::default_endpoint_for_provider(provider);
                        let label = if !label_hint.is_empty() {
                            label_hint
                        } else if let Some(ref email) = id_info.email {
                            email.clone()
                        } else {
                            let n = this
                                .provider_ui
                                .provider_registry
                                .accounts
                                .iter()
                                .filter(|a| a.provider == provider)
                                .count()
                                + 1;
                            format!("{} #{n}", settings::provider_display_name(provider))
                        };
                        this.provider_ui.provider_registry.add_account(
                            cnx_runtime::provider_registry::AccountProfile {
                                id: account_id,
                                provider,
                                label,
                                email: id_info.email,
                                plan: id_info.plan,
                                account_id: cred.account_id,
                                base_url: base_url.to_string(),
                                wire_api,
                                enabled: true,
                                is_default: this
                                    .provider_ui
                                    .provider_registry
                                    .accounts
                                    .iter()
                                    .all(|a| a.provider != provider),
                                created_at: desktop_state::now(),
                            },
                        );
                        let _ = this
                            .provider_ui
                            .provider_registry_store
                            .save(&this.provider_ui.provider_registry);
                        this.preferences.auth_provider = Some(provider);
                        this.api_key = cred.access_token;
                        this.native_ui.show_onboard_banner = false;
                        this.settings_ui.settings_error.clear();
                        this.settings_ui.settings_saved = true;
                        this.status_message =
                            this.tr("OAuth 账户已添加", "OAuth account added").into();
                        this.persist_active_session();
                    }
                    Ok(Err(error)) => {
                        this.settings_ui.settings_error = format!("OAuth login failed: {error:#}");
                    }
                    Err(error) => {
                        this.settings_ui.settings_error =
                            format!("OAuth login task failed: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn start_provider_oauth_login(
        &mut self,
        label_hint: String,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.settings_error = self
            .tr("正在初始化提供方登录……", "Starting the provider login…")
            .into();
        let proxy = self.preferences.proxy.clone();
        let worker = self.runtime.spawn(async move {
            let client = proxy
                .build_reqwest_client(30)
                .unwrap_or_else(|_| cnx_runtime::auth::shared_auth_http_client());
            let flow = cnx_runtime::auth::ProviderOAuthFlow::begin(&client, "provider").await?;
            crate::open_external::open_external_url(flow.authorization_url.as_str())?;
            let token = flow.wait_ready(&client, "provider").await?;
            let store = cnx_runtime::auth::CredentialStore::new(
                cnx_runtime::auth::CredentialStore::default_path(),
            );
            let account_id = format!("acct-provider-{}", cnx_runtime::auth::random_id_for_tests());
            let cred = cnx_runtime::auth::AccountCredential::from_oauth_token(
                account_id.clone(),
                token.clone(),
            );
            store.save(token.into())?;
            store.save_account_token(cred)?;
            Ok::<_, anyhow::Error>(account_id)
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(account_id)) => {
                        let (base_url, wire_api) =
                            cnx_runtime::provider_registry::default_endpoint_for_provider(
                                cnx_runtime::auth::AuthProvider::Provider,
                            );
                        let label = if !label_hint.is_empty() {
                            label_hint
                        } else {
                            let n = this
                                .provider_ui.provider_registry
                                .accounts
                                .iter()
                                .filter(|a| a.provider == cnx_runtime::auth::AuthProvider::Provider)
                                .count()
                                + 1;
                            format!("Provider #{n}")
                        };
                        this.provider_ui.provider_registry.add_account(
                            cnx_runtime::provider_registry::AccountProfile {
                                id: account_id,
                                provider: cnx_runtime::auth::AuthProvider::Provider,
                                label,
                                email: None,
                                plan: None,
                                account_id: None,
                                base_url: base_url.to_string(),
                                wire_api,
                                enabled: true,
                                is_default: false,
                                created_at: desktop_state::now(),
                            },
                        );
                        let _ = this.provider_ui.provider_registry_store.save(&this.provider_ui.provider_registry);
                        this.settings_ui.settings_error.clear();
                        this.status_message = this.tr(
                            "账户授权成功。模型调用仍需 GLM Coding Plan API Key。",
                            "Account authorized. Model requests still need a GLM Coding Plan API key.",
                        ).into();
                    }
                    Ok(Err(error)) => {
                        this.settings_ui.settings_error = format!("OAuth login failed: {error:#}");
                    }
                    Err(error) => {
                        this.settings_ui.settings_error = format!("OAuth login task failed: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn change_theme(
        &mut self,
        value: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let labels = settings::theme_labels(self.language);
        let Some(index) = labels.iter().position(|label| label == value) else {
            return;
        };
        self.theme_preference = [
            ThemePreference::Light,
            ThemePreference::Dark,
            ThemePreference::Auto,
        ][index];
        self.preferences.theme = self.theme_preference;
        for state in [
            &self.settings_ui.settings_appearance_theme,
            &self.settings_ui.settings_footer_theme,
        ] {
            state.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::new(index)), window, cx);
            });
        }
        self.settings_ui.settings_saved = true;
        self.persist_active_session();
        cx.notify();
    }
    pub fn edit_automation(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_automation_inputs(window, cx);
        let job = id
            .as_ref()
            .and_then(|id| self.auto_state.automations.iter().find(|job| &job.id == id))
            .cloned();
        if let Some(auto_inputs) = self.auto_state.inputs.as_ref() {
            auto_inputs.automation_name.update(cx, |input, cx| {
                input.set_value(
                    job.as_ref().map(|j| j.name.clone()).unwrap_or_default(),
                    window,
                    cx,
                )
            });
            auto_inputs.automation_prompt.update(cx, |input, cx| {
                input.set_value(
                    job.as_ref().map(|j| j.prompt.clone()).unwrap_or_default(),
                    window,
                    cx,
                )
            });
            auto_inputs.automation_minutes.update(cx, |input, cx| {
                input.set_value(
                    job.as_ref().map(|j| j.minutes).unwrap_or(60).to_string(),
                    window,
                    cx,
                )
            });
            auto_inputs
                .automation_trigger_filter_input
                .update(cx, |input, cx| {
                    input.set_value(
                        job.as_ref()
                            .map(|j| j.trigger_filter.clone())
                            .unwrap_or_default(),
                        window,
                        cx,
                    )
                });
            auto_inputs.automation_cron_input.update(cx, |input, cx| {
                input.set_value(
                    job.as_ref()
                        .map(|j| j.cron_expr.clone())
                        .unwrap_or_else(|| "0 9 * * *".into()),
                    window,
                    cx,
                )
            });
        }
        self.auto_state.automation_schedule_kind = job
            .as_ref()
            .map(|j| j.schedule_kind)
            .unwrap_or(desktop_state::AutomationScheduleKind::Interval);
        self.auto_state.automation_use_worktree =
            job.as_ref().map(|j| j.use_worktree).unwrap_or(true);
        self.auto_state.automation_reuse_thread =
            job.as_ref().map(|j| j.reuse_thread).unwrap_or(false);
        self.auto_state.automation_trigger_kind = job
            .as_ref()
            .map(|j| j.trigger_kind)
            .unwrap_or(desktop_state::AutomationTriggerKind::Schedule);
        self.auto_state.automation_form_workspace = job
            .as_ref()
            .and_then(|j| j.workspace_dir.clone())
            .or_else(|| Some(self.active_workspace_dir().to_string_lossy().into_owned()));
        self.auto_state.automation_form_model = job.as_ref().and_then(|j| j.model.clone());
        self.auto_state.automation_form_effort =
            job.as_ref().and_then(|j| j.reasoning_effort.clone());
        self.overlay_ui.automation_form_sandbox_mode = job.as_ref().and_then(|j| j.sandbox_mode);
        self.overlay_ui.automation_form_allow_network = job.as_ref().and_then(|j| j.allow_network);
        self.auto_state.automation_editing = id;
        self.auto_state.automation_form = true;
        self.auto_state.automation_error.clear();
        cx.notify();
    }
    pub fn save_automation(&mut self, cx: &mut Context<Self>) {
        let Some(auto_inputs) = self.auto_state.inputs.as_ref() else {
            return;
        };
        let name = auto_inputs.automation_name.read(cx).value().to_string();
        let prompt = auto_inputs.automation_prompt.read(cx).value().to_string();
        let cron_expr = auto_inputs
            .automation_cron_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let minutes = match Automation::validate_schedule_localized(
            &name,
            &prompt,
            self.auto_state.automation_schedule_kind,
            &auto_inputs.automation_minutes.read(cx).value(),
            &cron_expr,
            self.language == Language::Chinese,
        ) {
            Ok(minutes) => minutes,
            Err(error) => {
                self.auto_state.automation_error = error.into();
                cx.notify();
                return;
            }
        };
        let trigger_filter = auto_inputs
            .automation_trigger_filter_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let id = self
            .auto_state
            .automation_editing
            .clone()
            .unwrap_or_else(desktop_state::new_id);
        let selected_workspace = self
            .auto_state
            .automation_form_workspace
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.active_workspace_dir().to_string_lossy().into_owned());
        let mut job = Automation {
            id: id.clone(),
            name,
            prompt,
            minutes,
            enabled: false,
            next_run: 0,
            schedule_kind: self.auto_state.automation_schedule_kind,
            cron_expr: if cron_expr.is_empty() {
                "0 9 * * *".into()
            } else {
                cron_expr
            },
            use_worktree: self.auto_state.automation_use_worktree,
            last_run_at: None,
            last_status: None,
            reuse_thread: self.auto_state.automation_reuse_thread,
            reuse_thread_id: None,
            trigger_kind: self.auto_state.automation_trigger_kind,
            trigger_filter,
            last_event_cursor: String::new(),
            workspace_dir: Some(selected_workspace),
            model: self.auto_state.automation_form_model.clone(),
            reasoning_effort: self.auto_state.automation_form_effort.clone(),
            sandbox_mode: self.overlay_ui.automation_form_sandbox_mode,
            allow_network: self.overlay_ui.automation_form_allow_network,
            ..Default::default()
        };
        job.next_run = job.next_run_after(desktop_state::now());
        if let Some(index) = self.auto_state.automations.iter().position(|j| j.id == id) {
            let prev = &self.auto_state.automations[index];
            job.enabled = prev.enabled;
            job.last_run_at = prev.last_run_at;
            job.last_status = prev.last_status.clone();
            job.reuse_thread_id = prev.reuse_thread_id.clone();
            job.last_event_cursor = prev.last_event_cursor.clone();
            job.memory_note = prev.memory_note.clone();
            job.codex_memory_path = prev.codex_memory_path.clone();
            self.auto_state.automations[index] = job;
        } else {
            self.auto_state.automations.push(job);
        }
        self.persist_active_session();
        if self.persistence.storage_read_failed || !self.persistence.storage_error.is_empty() {
            self.auto_state.automation_error = self.persistence.storage_error.clone();
        } else {
            self.auto_state.automation_form = false;
        }
        cx.notify();
    }
    pub fn add_approval_rule_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_policy_hooks_inputs(window, cx);
        let Some(ph_inputs) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let tool = ph_inputs
            .rule_tool_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let pattern = ph_inputs
            .rule_pattern_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if pattern.is_empty() {
            return;
        }
        let rule = cnx_runtime::ApprovalRule {
            id: desktop_state::new_id(),
            tool: if tool.is_empty() { "*".into() } else { tool },
            pattern,
            action: self.policy_hooks.rule_action,
            scope: self.policy_hooks.rule_scope,
            enabled: true,
            source: cnx_runtime::ApprovalRuleSource::Local,
        };
        match self.policy_hooks.rule_scope {
            cnx_runtime::ApprovalRuleScope::Global => self.policy_hooks.approval_rules.push(rule),
            cnx_runtime::ApprovalRuleScope::Project => {
                self.policy_hooks.project_approval_rules.push(rule)
            }
        }
        ph_inputs
            .rule_pattern_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.persist_active_session();
        cx.notify();
    }

    pub fn toggle_approval_rule(
        &mut self,
        scope: cnx_runtime::ApprovalRuleScope,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let list = match scope {
            cnx_runtime::ApprovalRuleScope::Global => &mut self.policy_hooks.approval_rules,
            cnx_runtime::ApprovalRuleScope::Project => {
                &mut self.policy_hooks.project_approval_rules
            }
        };
        if let Some(rule) = list.iter_mut().find(|r| r.id == id) {
            rule.enabled = !rule.enabled;
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn remove_approval_rule(
        &mut self,
        scope: cnx_runtime::ApprovalRuleScope,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let list = match scope {
            cnx_runtime::ApprovalRuleScope::Global => &mut self.policy_hooks.approval_rules,
            cnx_runtime::ApprovalRuleScope::Project => {
                &mut self.policy_hooks.project_approval_rules
            }
        };
        list.retain(|r| r.id != id);
        self.persist_active_session();
        cx.notify();
    }

    pub fn add_lifecycle_hook_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_policy_hooks_inputs(window, cx);
        let Some(ph_inputs) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let command = ph_inputs
            .hook_command_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if command.is_empty() {
            return;
        }
        let name = ph_inputs
            .hook_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let matcher = ph_inputs
            .hook_matcher_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.policy_hooks
            .lifecycle_hooks
            .push(cnx_runtime::HookConfig {
                id: desktop_state::new_id(),
                name: if name.is_empty() {
                    format!("{} Hook", self.policy_hooks.hook_event.label_en())
                } else {
                    name
                },
                event: self.policy_hooks.hook_event,
                tool_matcher: (!matcher.is_empty()).then_some(matcher),
                command,
                timeout_secs: 30,
                block_on_failure: self.policy_hooks.hook_block_on_failure,
                enabled: true,
                ..Default::default()
            });
        ph_inputs
            .hook_name_input
            .update(cx, |input, cx| input.clean(window, cx));
        ph_inputs
            .hook_command_input
            .update(cx, |input, cx| input.clean(window, cx));
        ph_inputs
            .hook_matcher_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.persist_active_session();
        cx.notify();
    }

    pub fn toggle_lifecycle_hook(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(h) = self
            .policy_hooks
            .lifecycle_hooks
            .iter_mut()
            .find(|h| h.id == id)
        {
            h.enabled = !h.enabled;
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn remove_lifecycle_hook(&mut self, id: &str, cx: &mut Context<Self>) {
        self.policy_hooks.lifecycle_hooks.retain(|h| h.id != id);
        self.persist_active_session();
        cx.notify();
    }

    pub fn save_hooks_to_workspace_file(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        match cnx_runtime::hooks::save_workspace_hooks(&ws, &self.policy_hooks.lifecycle_hooks) {
            Ok(path) => {
                self.invalidate_workspace_hooks_cache();
                self.status_message = if self.language == Language::Chinese {
                    format!("Hooks 已保存：{}", path.display())
                } else {
                    format!("Hooks saved: {}", path.display())
                };
            }
            Err(err) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("保存 Hooks 失败：{err}")
                } else {
                    format!("Save hooks failed: {err}")
                };
            }
        }
        cx.notify();
    }

    pub fn rebuild_skill_registry(&mut self) {
        self.invalidate_disk_skills_cache();
        let active_plugin_skills = self
            .codex_eco
            .codex_plugins
            .as_ref()
            .map(|s| s.active_skills(&self.preferences.codex_plugin_overrides))
            .unwrap_or_default();
        self.skill_registry = SkillRegistry::with_workspace_and_plugin_skills(
            &self.active_workspace_dir(),
            active_plugin_skills,
        );
        self.skill_i18n_cache
            .apply_to_registry(&mut self.skill_registry);
    }

    pub(crate) fn active_plugin_agent_dirs(&self) -> Vec<PathBuf> {
        self.codex_eco
            .codex_plugins
            .as_ref()
            .map(|s| s.active_agent_dirs(&self.preferences.codex_plugin_overrides))
            .unwrap_or_default()
    }

    pub fn import_codex_mcp_servers(&mut self, cx: &mut Context<Self>) {
        let codex_home = cnx_runtime::codex_config::default_codex_dir();
        let gemini_home =
            cnx_runtime::workspace_context::user_home_dir().map(|h| h.join(".gemini"));
        let ws = self.active_workspace_dir();
        let mut discovered = cnx_runtime::mcp::discover_all_mcp_servers(&ws, codex_home.as_deref());
        if let Some(ref gh) = gemini_home {
            let agy_discovered = cnx_runtime::mcp::discover_antigravity_mcp_servers(gh);
            for srv in agy_discovered.servers {
                if !discovered
                    .servers
                    .iter()
                    .any(|e| e.id == srv.id || e.name == srv.name)
                {
                    discovered.servers.push(srv);
                }
            }
            for skipped in agy_discovered.skipped_private {
                if !discovered.skipped_private.contains(&skipped) {
                    discovered.skipped_private.push(skipped);
                }
            }
        }
        if let Some(ref snap) = self.codex_eco.codex_plugins {
            for srv in snap.active_mcp_servers_with_user_configs(
                &self.preferences.codex_plugin_overrides,
                &self.preferences.plugin_user_configs,
            ) {
                if !discovered
                    .servers
                    .iter()
                    .any(|e| e.id == srv.id || e.name == srv.name)
                {
                    discovered.servers.push(srv);
                }
            }
        }
        if discovered.servers.is_empty() && discovered.skipped_private.is_empty() {
            self.mcp_ui.mcp_notice = self
                .tr(
                    "~/.codex、~/.gemini 或工作区 .mcp.json 中未发现 MCP 配置",
                    "No MCP entries found in ~/.codex, ~/.gemini, or workspace .mcp.json",
                )
                .into();
            cx.notify();
            return;
        }
        let mut added = 0usize;
        for srv in discovered.servers {
            if !self
                .preferences
                .mcp_servers
                .iter()
                .any(|existing| existing.id == srv.id || existing.name == srv.name)
            {
                self.preferences.mcp_servers.push(srv);
                added += 1;
            }
        }
        let skipped = discovered.skipped_private.len();
        self.mcp_ui.mcp_notice = if self.language == Language::Chinese {
            if skipped > 0 {
                format!(
                    "已同步导入 {added} 个 MCP 服务（含 ~/.codex 与 Antigravity ~/.gemini，已跳过 {skipped} 个私有宿主项）"
                )
            } else {
                format!("已同步导入 {added} 个 MCP 服务（含 ~/.codex 与 Antigravity ~/.gemini）")
            }
        } else if skipped > 0 {
            format!("Imported {added} MCP server(s) from ~/.codex & ~/.gemini ({skipped} private host item(s) skipped)")
        } else {
            format!("Imported {added} MCP server(s) from ~/.codex, ~/.gemini & workspace config")
        };
        self.persist_active_session();
        cx.notify();
    }

    pub fn add_custom_mcp_server_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_mcp_ui_inputs(window, cx);
        let Some(mcp_inputs) = self.mcp_ui.inputs.as_ref() else {
            return;
        };
        let name = mcp_inputs
            .mcp_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let target = mcp_inputs
            .mcp_command_or_url_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() || target.is_empty() {
            self.mcp_ui.mcp_notice = self
                .tr(
                    "请填写名称和命令/URL",
                    "Provide server name and command or URL",
                )
                .into();
            cx.notify();
            return;
        }
        let args_raw = mcp_inputs
            .mcp_args_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let args: Vec<String> = args_raw.split_whitespace().map(str::to_string).collect();
        let hdr_raw = mcp_inputs
            .mcp_header_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let mut headers = std::collections::HashMap::new();
        for pair in hdr_raw.split(',') {
            if let Some((k, v)) = pair.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                if !k.is_empty() {
                    headers.insert(k.to_string(), v.to_string());
                }
            }
        }
        let id = format!(
            "custom-{}",
            name.to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
        );
        let cfg = match self.mcp_ui.mcp_transport {
            cnx_runtime::mcp::McpTransport::Stdio => cnx_runtime::mcp::McpServerConfig {
                id,
                name,
                command: target,
                args,
                enabled: false,
                transport: cnx_runtime::mcp::McpTransport::Stdio,
                ..Default::default()
            },
            cnx_runtime::mcp::McpTransport::StreamableHttp => cnx_runtime::mcp::McpServerConfig {
                id,
                name,
                url: target,
                headers,
                enabled: false,
                transport: cnx_runtime::mcp::McpTransport::StreamableHttp,
                ..Default::default()
            },
            cnx_runtime::mcp::McpTransport::Sse => cnx_runtime::mcp::McpServerConfig {
                id,
                name,
                url: target,
                headers,
                enabled: false,
                transport: cnx_runtime::mcp::McpTransport::Sse,
                ..Default::default()
            },
        };
        if let Some(mcp_inputs) = self.mcp_ui.inputs.as_ref() {
            mcp_inputs
                .mcp_name_input
                .update(cx, |i, cx| i.clean(window, cx));
            mcp_inputs
                .mcp_command_or_url_input
                .update(cx, |i, cx| i.clean(window, cx));
            mcp_inputs
                .mcp_args_input
                .update(cx, |i, cx| i.clean(window, cx));
            mcp_inputs
                .mcp_header_input
                .update(cx, |i, cx| i.clean(window, cx));
        }
        self.mount_mcp_preset(cfg, cx);
        self.mcp_ui.mcp_form_open = false;
        cx.notify();
    }

    pub fn toggle_mcp_disabled_tool(
        &mut self,
        server_id: &str,
        tool_name: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(srv) = self
            .preferences
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == server_id)
        {
            if let Some(pos) = srv.disabled_tools.iter().position(|t| t == tool_name) {
                srv.disabled_tools.remove(pos);
            } else {
                srv.disabled_tools.push(tool_name.to_string());
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn open_new_skill_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_skill_prompt_inputs(window, cx);
        self.skill_prompt.skill_editor_open = true;
        self.skill_prompt.skill_editing_path = None;
        let default_body = self.t().skills_editor_body_default;
        if let Some(sp_inputs) = self.skill_prompt.inputs.as_ref() {
            sp_inputs
                .skill_slug_input
                .update(cx, |i, cx| i.clean(window, cx));
            sp_inputs
                .skill_name_input
                .update(cx, |i, cx| i.clean(window, cx));
            sp_inputs
                .skill_name_en_input
                .update(cx, |i, cx| i.clean(window, cx));
            sp_inputs
                .skill_desc_input
                .update(cx, |i, cx| i.clean(window, cx));
            sp_inputs
                .skill_desc_en_input
                .update(cx, |i, cx| i.clean(window, cx));
            sp_inputs
                .skill_body_input
                .update(cx, |i, cx| i.set_value(default_body, window, cx));
        }
        cx.notify();
    }

    pub fn open_edit_disk_skill(
        &mut self,
        entry: cnx_runtime::skills::DiskSkillEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_skill_prompt_inputs(window, cx);
        self.skill_prompt.skill_editor_open = true;
        self.skill_prompt.skill_editing_path = Some(entry.file_path);
        let slug = entry
            .id
            .strip_prefix("workspace-")
            .unwrap_or(&entry.id)
            .to_string();
        let body = if let Some(rest) = entry
            .raw_markdown
            .replace("\r\n", "\n")
            .strip_prefix("---\n")
        {
            if let Some(end) = rest.find("\n---") {
                rest[end + 4..].trim().to_string()
            } else {
                entry.raw_markdown.clone()
            }
        } else {
            entry.raw_markdown.clone()
        };
        let name_en = if entry.name_en != entry.name {
            entry.name_en
        } else {
            String::new()
        };
        let desc_en = if entry.description_en != entry.description {
            entry.description_en
        } else {
            String::new()
        };
        if let Some(sp_inputs) = self.skill_prompt.inputs.as_ref() {
            sp_inputs
                .skill_slug_input
                .update(cx, |i, cx| i.set_value(slug, window, cx));
            sp_inputs
                .skill_name_input
                .update(cx, |i, cx| i.set_value(entry.name, window, cx));
            sp_inputs
                .skill_name_en_input
                .update(cx, |i, cx| i.set_value(name_en, window, cx));
            sp_inputs
                .skill_desc_input
                .update(cx, |i, cx| i.set_value(entry.description, window, cx));
            sp_inputs
                .skill_desc_en_input
                .update(cx, |i, cx| i.set_value(desc_en, window, cx));
            sp_inputs
                .skill_body_input
                .update(cx, |i, cx| i.set_value(body, window, cx));
        }
        cx.notify();
    }

    pub fn save_skill_from_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_skill_prompt_inputs(window, cx);
        let Some(sp_inputs) = self.skill_prompt.inputs.as_ref() else {
            return;
        };
        let name = sp_inputs
            .skill_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let name_en = sp_inputs
            .skill_name_en_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let slug = sp_inputs
            .skill_slug_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let desc = sp_inputs
            .skill_desc_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let desc_en = sp_inputs
            .skill_desc_en_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let body = sp_inputs
            .skill_body_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() || body.is_empty() {
            self.skill_prompt.skill_status_notice = self.t().skills_notice_required.into();
            cx.notify();
            return;
        }
        let target_dir = if let Some(existing) = &self.skill_prompt.skill_editing_path {
            if let Some(parent) = existing.parent() {
                let content = cnx_runtime::skills::format_skill_markdown(
                    &name, &name_en, &desc, &desc_en, &body,
                );
                if let Err(err) = std::fs::write(existing, content) {
                    self.skill_prompt.skill_status_notice = err.to_string();
                    cx.notify();
                    return;
                }
                let _ = parent;
                existing.clone()
            } else {
                return;
            }
        } else {
            let root = self.active_workspace_dir().join(".codex-native/skills");
            match cnx_runtime::skills::save_bilingual_skill_markdown(
                &root, &slug, &name, &name_en, &desc, &desc_en, &body,
            ) {
                Ok(p) => p,
                Err(err) => {
                    self.skill_prompt.skill_status_notice = err.to_string();
                    cx.notify();
                    return;
                }
            }
        };
        self.rebuild_skill_registry();
        self.skill_prompt.skill_editor_open = false;
        self.skill_prompt.skill_editing_path = None;
        self.skill_prompt.skill_status_notice = format!(
            "{}{}",
            self.t().skills_notice_saved_prefix,
            target_dir.display()
        );
        let _ = window;
        cx.notify();
    }

    pub fn delete_disk_skill_entry(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Err(err) = cnx_runtime::skills::delete_custom_skill(&path) {
            self.skill_prompt.skill_status_notice = err.to_string();
        } else {
            self.rebuild_skill_registry();
            self.skill_prompt.skill_status_notice = self.t().skills_notice_deleted.into();
        }
        cx.notify();
    }

    pub fn toggle_skill_enabled(&mut self, skill_id: &str, cx: &mut Context<Self>) {
        if !self.skill_prompt.disabled_skills.remove(skill_id) {
            self.skill_prompt
                .disabled_skills
                .insert(skill_id.to_string());
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn translate_skills(&mut self, only_skill_id: Option<String>, cx: &mut Context<Self>) {
        let targets = if let Some(ref id) = only_skill_id {
            self.skill_registry
                .get(id)
                .and_then(crate::skill_i18n::collect_single_target)
                .into_iter()
                .collect()
        } else {
            crate::skill_i18n::collect_untranslated_targets(
                self.skill_registry.all(),
                &self.skill_i18n_cache,
            )
        };
        if targets.is_empty() {
            self.skill_prompt.skill_status_notice =
                self.t().skills_notice_nothing_to_translate.into();
            cx.notify();
            return;
        }
        self.run_translation_targets(targets, true, "外部技能", "external skill(s)", cx);
    }

    pub fn translate_codex_plugins(&mut self, cx: &mut Context<Self>) {
        let Some(ref snap) = self.codex_eco.codex_plugins else {
            return;
        };
        let targets = self.skill_i18n_cache.collect_plugin_targets(&snap.plugins);
        if targets.is_empty() {
            self.codex_eco.codex_plugin_notice = self
                .tr(
                    "所有插件均已有双语说明",
                    "All plugins already have localized descriptions",
                )
                .into();
            cx.notify();
            return;
        }
        self.run_translation_targets(targets, false, "插件说明", "plugin description(s)", cx);
    }

    pub fn translate_mcp_registry_results(&mut self, cx: &mut Context<Self>) {
        let targets = self
            .skill_i18n_cache
            .collect_mcp_targets(&self.sync_remote.mcp_registry_results);
        if targets.is_empty() {
            self.sync_remote.mcp_registry_notice = self
                .tr("搜索结果均已翻译", "All MCP results already localized")
                .into();
            cx.notify();
            return;
        }
        self.run_translation_targets(targets, false, "MCP 说明", "MCP description(s)", cx);
    }

    pub(super) fn run_translation_targets(
        &mut self,
        targets: Vec<crate::skill_i18n::SkillTranslationInput>,
        rebuild_skills: bool,
        unit_zh: &'static str,
        unit_en: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.skill_prompt.skill_translate_busy || targets.is_empty() {
            return;
        }
        let summary_model = self.preferences.model_routing.summary_model.trim();
        let override_model = (!summary_model.is_empty()).then_some(summary_model);
        let (model, extra_headers) = self.resolve_oneshot_model_config(override_model, 0.1);
        self.skill_prompt.skill_translate_busy = true;
        self.skill_prompt.skill_status_notice = self.t().skills_translating_btn.into();

        let worker = self.runtime.spawn(async move {
            let client = cnx_runtime::LlmClient::new().with_extra_headers(extra_headers);
            let mut results: Vec<(String, crate::skill_i18n::SkillTranslationEntry)> = Vec::new();
            let mut last_err: Option<String> = None;
            let now_ts = crate::desktop_state::now();

            for batch in targets.chunks(12) {
                let messages = crate::skill_i18n::build_translation_messages(batch);
                let (tx, mut rx) = tokio::sync::mpsc::channel(64);
                let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
                let reply = match client.stream_chat(&model, &messages, None, tx).await {
                    Ok(reply) => {
                        let _ = drain.await;
                        reply
                    }
                    Err(err) => {
                        let _ = drain.await;
                        last_err = Some(err.to_string());
                        continue;
                    }
                };
                match crate::skill_i18n::parse_translation_response(&reply.content) {
                    Ok(items) => {
                        for item in items {
                            if let Some(input) = batch.iter().find(|t| t.id == item.id) {
                                results.push((
                                    item.id,
                                    crate::skill_i18n::SkillTranslationEntry {
                                        fingerprint: input.fingerprint,
                                        name_zh: item.name_zh,
                                        name_en: item.name_en,
                                        description_zh: item.description_zh,
                                        description_en: item.description_en,
                                        updated_at: now_ts,
                                    },
                                ));
                            }
                        }
                    }
                    Err(err) => {
                        last_err = Some(err.to_string());
                    }
                }
            }

            if results.is_empty() {
                Err(last_err.unwrap_or_else(|| "No items were translated".into()))
            } else {
                Ok((results, last_err))
            }
        });

        self.skill_prompt.skill_translate_task = Some(cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.skill_prompt.skill_translate_busy = false;
                this.skill_prompt.skill_translate_task = None;
                match res {
                    Ok(Ok((translated, partial_err))) => {
                        let count = translated.len();
                        for (id, entry) in translated {
                            this.skill_i18n_cache.entries.insert(id, entry);
                        }
                        let _ = this.skill_i18n_cache.save();
                        if rebuild_skills {
                            this.rebuild_skill_registry();
                        }
                        let base = if this.language == Language::Chinese {
                            format!("已翻译并缓存 {count} 项{unit_zh}")
                        } else {
                            format!("Translated and cached {count} {unit_en}")
                        };
                        let msg = if let Some(err) = partial_err {
                            if this.language == Language::Chinese {
                                format!("{base}（部分批次失败：{err}）")
                            } else {
                                format!("{base} (some batches failed: {err})")
                            }
                        } else {
                            base
                        };
                        if rebuild_skills {
                            this.skill_prompt.skill_status_notice = msg;
                        } else {
                            this.codex_eco.codex_plugin_notice = msg.clone();
                            this.sync_remote.mcp_registry_notice = msg;
                        }
                    }
                    Ok(Err(err)) => {
                        let msg = if this.language == Language::Chinese {
                            format!("翻译失败：{err}")
                        } else {
                            format!("Translation failed: {err}")
                        };
                        this.skill_prompt.skill_status_notice = msg.clone();
                        this.codex_eco.codex_plugin_notice = msg.clone();
                        this.sync_remote.mcp_registry_notice = msg;
                    }
                    Err(err) => {
                        let msg = if this.language == Language::Chinese {
                            format!("翻译失败：{err}")
                        } else {
                            format!("Translation failed: {err}")
                        };
                        this.skill_prompt.skill_status_notice = msg.clone();
                        this.codex_eco.codex_plugin_notice = msg.clone();
                        this.sync_remote.mcp_registry_notice = msg;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn refresh_remote_marketplace(&mut self, cx: &mut Context<Self>) {
        if self.sync_remote.marketplace_loading {
            return;
        }
        let repo = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|i| i.marketplace_repo_input.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.preferences.marketplace_repo.trim().to_string());
        self.preferences.marketplace_repo = repo.clone();
        self.persist_active_session();
        let effective_repo = if repo.is_empty() {
            cnx_runtime::AppIdentity::marketplace_repo()
        } else {
            repo
        };
        let proxy = self.preferences.proxy.clone();
        let cache_path = crate::desktop_state::state_root().join("marketplace_cache.json");
        self.sync_remote.marketplace_loading = true;
        self.sync_remote.marketplace_notice = self.t().market_refreshing_btn.into();

        let worker = self.runtime.spawn(async move {
            let index =
                cnx_runtime::marketplace::fetch_marketplace_index(&effective_repo, &proxy).await?;
            let _ = cnx_runtime::marketplace::save_cached_index(&cache_path, &index);
            Ok::<_, anyhow::Error>(index)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.marketplace_loading = false;
                match res {
                    Ok(Ok(index)) => {
                        let count = index.items.len();
                        this.sync_remote.marketplace_index = Some(index);
                        this.sync_remote.marketplace_notice = if this.language == Language::Chinese
                        {
                            format!("已同步远程市场索引，共 {count} 个可用扩展")
                        } else {
                            format!("Synced remote marketplace ({count} items)")
                        };
                    }
                    Ok(Err(err)) => {
                        let hint = this.gh_proxy_recovery_hint();
                        this.sync_remote.marketplace_notice = if this.language == Language::Chinese
                        {
                            format!("拉取远程市场失败：{err}{hint}")
                        } else {
                            format!("Failed to sync marketplace: {err}{hint}")
                        };
                    }
                    Err(err) => {
                        this.sync_remote.marketplace_notice = err.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(feature = "codex-harness")]
    pub fn redetect_codex_engine_action(&mut self, cx: &mut Context<Self>) {
        if self.native_ui.codex_engine_probing || self.native_ui.codex_engine_installing {
            return;
        }
        self.native_ui.codex_engine_probing = true;
        self.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
        cx.notify();
        let probe = cx
            .background_executor()
            .spawn(async move { cnx_runtime::detect_codex_engine() });
        cx.spawn(async move |this, cx| {
            let status = probe.await;
            let _ = this.update(cx, |this, cx| {
                this.native_ui.codex_engine_probing = false;
                let is_zh = this.language == Language::Chinese;
                let summary = status.summary_label(is_zh);
                let path_detail = status
                    .binary_path
                    .as_ref()
                    .map(|p| format!(" ({})", p.display()))
                    .unwrap_or_default();
                let installed = status.installed;
                this.native_ui.codex_engine_status = status;
                this.native_ui.codex_engine_probed = true;
                this.native_ui.codex_engine_notice_error = None;
                *this.caches.marketplace_view_cache.borrow_mut() = None;
                let msg = if installed {
                    if is_zh {
                        format!("探测完成：{summary}{path_detail}")
                    } else {
                        format!("Probe complete: {summary}{path_detail}")
                    }
                } else if is_zh {
                    "未探测到本地 Codex 内核二进制；可点击「一键安装内核」或切换至内置内核继续使用。".to_string()
                } else {
                    "No local Codex engine binary found; click Install Kernel or use the built-in runtime.".to_string()
                };
                this.status_message = msg.clone();
                this.push_toast(
                    if installed {
                        crate::toast_stack::ToastKind::Success
                    } else {
                        crate::toast_stack::ToastKind::Warning
                    },
                    this.tr("Codex 内核探测结果", "Codex Engine Probe")
                        .to_string(),
                    Some(msg),
                    cx,
                );
                this.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Automatically installs the official desktop app-server on first launch when
    /// the active engine is `CodexCompatible` and no local binary was found.
    /// When the installer ships the bundled `codex-harness` payload, detection
    /// already reports it as installed, so no network download is attempted.
    /// Compiled out entirely in `cnx-only` builds.
    #[cfg(feature = "codex-harness")]
    pub(crate) fn maybe_auto_install_codex_engine(&mut self, cx: &mut Context<Self>) {
        if self.native_ui.codex_engine_installing
            || self.native_ui.codex_engine_status.installed
            || self.preferences.codex_engine_prompt_dismissed
            || self.session.engine != cnx_runtime::EngineKind::CodexCompatible
        {
            return;
        }
        self.install_codex_engine_action(cx);
    }

    #[cfg(feature = "codex-harness")]
    pub fn install_codex_engine_action(&mut self, cx: &mut Context<Self>) {
        if self.native_ui.codex_engine_installing {
            return;
        }
        if self.native_ui.codex_engine_status.source
            == Some(cnx_runtime::CodexBinarySource::BundledHarness)
        {
            // Bundled installs are self-contained: never reach out to GitHub or
            // the marketplace mirror for an official engine download.
            self.status_message = self
                .tr(
                    "当前已使用随包内置 codex-harness，无需下载官方 Codex 内核",
                    "Using bundled codex-harness; no official Codex engine download needed",
                )
                .into();
            cx.notify();
            return;
        }
        let is_zh = self.language == Language::Chinese;
        let repo_raw = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|i| i.marketplace_repo_input.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.preferences.marketplace_repo.trim().to_string());
        let repo = if repo_raw.is_empty() {
            cnx_runtime::AppIdentity::marketplace_repo()
        } else {
            repo_raw
        };
        let proxy = self.preferences.proxy.clone();
        self.native_ui.codex_engine_installing = true;
        self.native_ui.codex_engine_notice_error = None;
        self.sync_remote.marketplace_installing_id =
            Some(cnx_runtime::CODEX_ENGINE_MARKETPLACE_ID.to_string());
        let progress_msg = if is_zh {
            "正在经由插件商店 + gh-proxy 镜像加速下载安装官方 Codex 内核…".to_string()
        } else {
            "Downloading & verifying official Codex engine via Marketplace + gh-proxy…".to_string()
        };
        self.sync_remote.marketplace_notice = progress_msg.clone();
        self.status_message = progress_msg;

        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::install_managed_codex_engine(&repo, &proxy).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.native_ui.codex_engine_installing = false;
                if this.sync_remote.marketplace_installing_id.as_deref()
                    == Some(cnx_runtime::CODEX_ENGINE_MARKETPLACE_ID)
                {
                    this.sync_remote.marketplace_installing_id = None;
                }
                *this.caches.marketplace_view_cache.borrow_mut() = None;
                let is_zh = this.language == Language::Chinese;
                match res {
                    Ok(Ok(status)) => {
                        let summary = status.summary_label(is_zh);
                        this.native_ui.codex_engine_status = status;
                        this.native_ui.codex_engine_probed = true;
                        this.native_ui.codex_engine_notice_error = None;
                        let done_msg = if is_zh {
                            format!("官方 Codex 内核安装完成：{summary}")
                        } else {
                            format!("Official Codex engine installed: {summary}")
                        };
                        this.sync_remote.marketplace_notice = done_msg.clone();
                        this.status_message = done_msg;
                    }
                    Ok(Err(err)) => {
                        let err_str = format!("{err:#}");
                        let hint = this.gh_proxy_recovery_hint();
                        this.native_ui.codex_engine_notice_error = Some(err_str.clone());
                        let fail_msg = if is_zh {
                            format!("安装官方 Codex 内核失败：{err_str}{hint}")
                        } else {
                            format!("Failed installing official Codex engine: {err_str}{hint}")
                        };
                        this.sync_remote.marketplace_notice = fail_msg.clone();
                        this.status_message = fail_msg;
                    }
                    Err(err) => {
                        let err_str = err.to_string();
                        this.native_ui.codex_engine_notice_error = Some(err_str.clone());
                        this.sync_remote.marketplace_notice = err_str.clone();
                        this.status_message = err_str;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(feature = "codex-harness")]
    pub fn uninstall_codex_engine_action(&mut self, cx: &mut Context<Self>) {
        match cnx_runtime::uninstall_managed_codex_engine() {
            Ok(_) => {
                let status = cnx_runtime::detect_codex_engine();
                let is_zh = self.language == Language::Chinese;
                let summary = status.summary_label(is_zh);
                self.native_ui.codex_engine_status = status;
                self.native_ui.codex_engine_probed = true;
                self.native_ui.codex_engine_notice_error = None;
                *self.caches.marketplace_view_cache.borrow_mut() = None;
                self.status_message = if is_zh {
                    format!("已移除托管 Codex 二进制（当前状态：{summary}）")
                } else {
                    format!("Removed managed Codex binary (current: {summary})")
                };
            }
            Err(err) => {
                self.status_message = err.to_string();
            }
        }
        cx.notify();
    }

    #[cfg(feature = "codex-harness")]
    pub fn switch_to_pi_native_engine_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !cfg!(feature = "cnx-native") {
            return;
        }
        self.native_ui.codex_engine_notice_error = None;
        self.change_engine(&SharedString::from("Pi native"), cx);
        let idx = settings::engine_index(self.session.engine);
        self.settings_ui.settings_engine.update(cx, |state, cx| {
            state.set_selected_index(Some(IndexPath::new(idx)), window, cx);
        });
        self.status_message = self
            .tr(
                "已切换为内置 Pi 原生内核运行",
                "Switched to built-in Pi Native runtime",
            )
            .into();
        self.focus_composer(window, cx);
        cx.notify();
    }

    #[cfg(feature = "codex-harness")]
    pub fn dismiss_codex_engine_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.codex_engine_prompt_dismissed = true;
        self.native_ui.codex_engine_notice_error = None;
        self.persist_active_session();
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub fn install_marketplace_item(
        &mut self,
        item: cnx_runtime::marketplace::MarketplaceItem,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "codex-harness")]
        if item.id == cnx_runtime::CODEX_ENGINE_MARKETPLACE_ID {
            self.install_codex_engine_action(cx);
            return;
        }
        if self.sync_remote.marketplace_installing_id.is_some() {
            return;
        }
        let is_zh = self.language == Language::Chinese;
        let display_name = item.localized_name(is_zh).to_string();
        let repo_raw = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|i| i.marketplace_repo_input.read(cx).value().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.preferences.marketplace_repo.trim().to_string());
        let repo = if repo_raw.is_empty() {
            cnx_runtime::AppIdentity::marketplace_repo()
        } else {
            repo_raw
        };
        let proxy = self.preferences.proxy.clone();

        match item.kind {
            cnx_runtime::marketplace::MarketplaceItemKind::Mcp => {
                match cnx_runtime::marketplace::build_marketplace_mcp_config(&item) {
                    Ok(cfg) => {
                        if let Some(existing) = self
                            .preferences
                            .mcp_servers
                            .iter_mut()
                            .find(|s| s.id == cfg.id || s.name == cfg.name)
                        {
                            *existing = cfg;
                        } else {
                            self.preferences.mcp_servers.push(cfg);
                        }
                        self.persist_active_session();
                        self.sync_remote.marketplace_notice = if is_zh {
                            format!("已添加 MCP：{display_name}（可在「设置 → 自动化与扩展」启用或配置环境变量）")
                        } else {
                            format!("Added MCP: {display_name} (enable and configure env vars in Settings)")
                        };
                    }
                    Err(err) => {
                        self.sync_remote.marketplace_notice = err.to_string();
                    }
                }
                cx.notify();
            }
            cnx_runtime::marketplace::MarketplaceItemKind::Skill => {
                self.sync_remote.marketplace_installing_id = Some(item.id.clone());
                self.sync_remote.marketplace_notice = if is_zh {
                    format!("正在安装技能：{display_name}...")
                } else {
                    format!("Installing skill: {display_name}...")
                };
                let skills_root = cnx_runtime::workspace_context::user_home_dir()
                    .unwrap_or_else(|| self.active_workspace_dir())
                    .join(".codex-native/skills");
                let worker = self.runtime.spawn(async move {
                    cnx_runtime::marketplace::install_marketplace_skill(
                        &repo,
                        &item,
                        &skills_root,
                        &proxy,
                    )
                    .await
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        this.sync_remote.marketplace_installing_id = None;
                        match res {
                            Ok(Ok(path)) => {
                                this.rebuild_skill_registry();
                                this.sync_remote.marketplace_notice =
                                    if this.language == Language::Chinese {
                                        format!("已安装技能「{display_name}」到 {}", path.display())
                                    } else {
                                        format!(
                                            "Installed skill '{display_name}' to {}",
                                            path.display()
                                        )
                                    };
                            }
                            Ok(Err(err)) => this.sync_remote.marketplace_notice = err.to_string(),
                            Err(err) => this.sync_remote.marketplace_notice = err.to_string(),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
            cnx_runtime::marketplace::MarketplaceItemKind::Agent => {
                self.sync_remote.marketplace_installing_id = Some(item.id.clone());
                self.sync_remote.marketplace_notice = if is_zh {
                    format!("正在安装子代理：{display_name}...")
                } else {
                    format!("Installing subagent: {display_name}...")
                };
                let agents_dir = cnx_runtime::workspace_context::user_home_dir()
                    .map(|h| h.join(".codex-native/agents"))
                    .unwrap_or_else(|| self.active_workspace_dir().join(".agents/agents"));
                let worker = self.runtime.spawn(async move {
                    cnx_runtime::marketplace::install_marketplace_agent(
                        &repo,
                        &item,
                        &agents_dir,
                        &proxy,
                    )
                    .await
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        this.sync_remote.marketplace_installing_id = None;
                        match res {
                            Ok(Ok(path)) => {
                                this.sync_remote.marketplace_notice = if this.language
                                    == Language::Chinese
                                {
                                    format!("已安装子代理「{display_name}」到 {}", path.display())
                                } else {
                                    format!(
                                        "Installed subagent '{display_name}' to {}",
                                        path.display()
                                    )
                                };
                            }
                            Ok(Err(err)) => this.sync_remote.marketplace_notice = err.to_string(),
                            Err(err) => this.sync_remote.marketplace_notice = err.to_string(),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
            cnx_runtime::marketplace::MarketplaceItemKind::Prompt => {
                self.sync_remote.marketplace_installing_id = Some(item.id.clone());
                self.sync_remote.marketplace_notice = if is_zh {
                    format!("正在安装命令模板：{display_name}...")
                } else {
                    format!("Installing prompt template: {display_name}...")
                };
                let home = cnx_runtime::workspace_context::user_home_dir();
                let prompts_dir =
                    cnx_runtime::custom_prompts::default_user_prompts_dir(home.as_deref())
                        .unwrap_or_else(|| {
                            cnx_runtime::custom_prompts::project_prompts_dir(
                                &self.active_workspace_dir(),
                            )
                        });
                let worker = self.runtime.spawn(async move {
                    cnx_runtime::marketplace::install_marketplace_prompt(
                        &repo,
                        &item,
                        &prompts_dir,
                        &proxy,
                    )
                    .await
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        this.sync_remote.marketplace_installing_id = None;
                        match res {
                            Ok(Ok(path)) => {
                                this.refresh_custom_prompts();
                                this.sync_remote.marketplace_notice =
                                    if this.language == Language::Chinese {
                                        format!(
                                            "已安装斜杠命令模板「{display_name}」到 {}",
                                            path.display()
                                        )
                                    } else {
                                        format!(
                                            "Installed prompt template '{display_name}' to {}",
                                            path.display()
                                        )
                                    };
                            }
                            Ok(Err(err)) => this.sync_remote.marketplace_notice = err.to_string(),
                            Err(err) => this.sync_remote.marketplace_notice = err.to_string(),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
            cnx_runtime::marketplace::MarketplaceItemKind::Plugin => {
                let Some(managed_root) = cnx_runtime::default_managed_plugins_dir() else {
                    self.sync_remote.marketplace_notice = self
                        .tr(
                            "无法定位托管插件目录",
                            "Cannot resolve managed plugins directory",
                        )
                        .into();
                    cx.notify();
                    return;
                };
                self.sync_remote.marketplace_installing_id = Some(item.id.clone());
                self.sync_remote.marketplace_notice = if is_zh {
                    format!("正在同步插件：{display_name}...")
                } else {
                    format!("Syncing plugin: {display_name}...")
                };
                let plugin_repo = item
                    .repository
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        cnx_runtime::marketplace::parse_marketplace_repo(&repo)
                            .ok()
                            .and_then(|s| s.git_clone_url())
                            .unwrap_or_else(|| repo.clone())
                    });
                let plugin_subpath =
                    cnx_runtime::marketplace::plugin_subpath_from_manifest_path(&item.path);
                let ext_codex_home = cnx_runtime::codex_config::default_codex_dir();
                let auto_sync = self.preferences.codex_auto_sync_enabled;
                let worker = self.runtime.spawn_blocking(move || {
                    let outcome = cnx_runtime::install_marketplace_plugin_subpath_to_managed(
                        &managed_root,
                        None,
                        &plugin_repo,
                        None,
                        plugin_subpath.as_deref(),
                        &proxy,
                    )?;
                    let snap = cnx_runtime::discover_managed_and_external_codex_plugins(
                        Some(&managed_root),
                        ext_codex_home.as_deref(),
                        auto_sync,
                    );
                    Ok::<_, anyhow::Error>((outcome, snap))
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        this.sync_remote.marketplace_installing_id = None;
                        match res {
                            Ok(Ok((outcome, snap))) => {
                                let mut to_connect = Vec::new();
                                for srv in snap
                                    .active_mcp_servers(&this.preferences.codex_plugin_overrides)
                                {
                                    let from_installed = srv
                                        .source
                                        .as_deref()
                                        .and_then(|s| s.strip_prefix("codex_plugin:"))
                                        .is_some_and(|pid| {
                                            outcome.installed_plugins.iter().any(|p| p == pid)
                                        });
                                    if !from_installed {
                                        continue;
                                    }
                                    if let Some(existing) = this
                                        .preferences
                                        .mcp_servers
                                        .iter_mut()
                                        .find(|e| e.id == srv.id || e.name == srv.name)
                                    {
                                        existing.command = srv.command.clone();
                                        existing.args = srv.args.clone();
                                        existing.cwd = srv.cwd.clone();
                                        existing.env = srv.env.clone();
                                        existing.enabled = srv.enabled;
                                    } else {
                                        this.preferences.mcp_servers.push(srv.clone());
                                    }
                                    if srv.enabled {
                                        to_connect.push(srv);
                                    }
                                }
                                for srv in to_connect {
                                    let mgr = this.mcp_manager.clone();
                                    this.runtime.spawn(async move {
                                        let _ = mgr.connect_server(srv).await;
                                    });
                                }
                                this.codex_eco.codex_plugins = Some(snap);
                                this.rebuild_manifest_extension_slots();
                                this.rebuild_skill_registry();
                                this.persist_active_session();
                                this.sync_remote.marketplace_notice =
                                    if this.language == Language::Chinese {
                                        format!(
                                            "已安装可选插件「{display_name}」（{} 个插件已启用）",
                                            outcome.installed_plugins.len()
                                        )
                                    } else {
                                        format!(
                                        "Installed plugin '{display_name}' ({} plugin(s) ready)",
                                        outcome.installed_plugins.len()
                                    )
                                    };
                            }
                            Ok(Err(err)) => this.sync_remote.marketplace_notice = err.to_string(),
                            Err(err) => this.sync_remote.marketplace_notice = err.to_string(),
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            }
        }
    }

    pub fn install_skill_from_github_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_skill_prompt_inputs(window, cx);
        let repo = self
            .skill_prompt
            .inputs
            .as_ref()
            .map(|i| i.skill_github_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if repo.is_empty() {
            return;
        }
        let dest = cnx_runtime::workspace_context::user_home_dir()
            .unwrap_or_else(|| self.active_workspace_dir())
            .join(".codex-native/skills");
        let proxy = self.preferences.proxy.clone();
        self.skill_prompt.skill_status_notice = self.t().skills_notice_installing_gh.into();
        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::skills::install_skills_from_github_with_proxy(&repo, &dest, &proxy)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Ok(paths)) => {
                            if let Some(sp_inputs) = this.skill_prompt.inputs.as_ref() {
                                sp_inputs
                                    .skill_github_input
                                    .update(cx, |i, cx| i.clean(window, cx));
                            }
                            this.rebuild_skill_registry();
                            this.skill_prompt.skill_status_notice =
                                if this.language == Language::Chinese {
                                    format!("成功安装 {} 个技能", paths.len())
                                } else {
                                    format!("Installed {} skill(s)", paths.len())
                                };
                        }
                        Ok(Err(err)) => {
                            this.skill_prompt.skill_status_notice =
                                format!("{err}{}", this.gh_proxy_recovery_hint())
                        }
                        Err(err) => this.skill_prompt.skill_status_notice = err.to_string(),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn import_local_skills_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dest = cnx_runtime::workspace_context::user_home_dir()
            .unwrap_or_else(|| self.active_workspace_dir())
            .join(".codex-native/skills");
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(
                self.tr(
                    "选择本地 SKILL.md 或技能文件夹",
                    "Select SKILL.md or skills folder",
                )
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let picked = receiver.await;
            let path = match picked {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let Some(path) = path else {
                return;
            };
            let res = cx
                .background_executor()
                .spawn(async move { cnx_runtime::import_skills_from_local_dir(&path, &dest) })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                match res {
                    Ok(paths) => {
                        this.rebuild_skill_registry();
                        this.skill_prompt.skill_status_notice =
                            if this.language == Language::Chinese {
                                format!("已从本地离线导入 {} 个技能", paths.len())
                            } else {
                                format!("Imported {} skill(s) from local path", paths.len())
                            };
                    }
                    Err(err) => {
                        this.skill_prompt.skill_status_notice = format!("Import failed: {err:#}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
