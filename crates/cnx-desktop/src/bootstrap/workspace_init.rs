use super::*;

impl PiDesktopApp {
    pub(crate) fn for_workspace(
        workspace_dir: PathBuf,
        start_task: bool,
        runtime_key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let identity = AppIdentity::from_environment();
        let deployment_store = cnx_app::init_host_deployment_policy(&identity.slug());
        let store = desktop_state::Store::for_workspace(&workspace_dir);
        let store_sessions_dir = store.sessions_dir();
        let (
            mut meta,
            active_session_opt,
            legacy_sessions,
            externalized_session_ids,
            storage_error,
        ) = match store.load_metadata_and_active() {
            Ok((meta, active, legacy, externalized)) => {
                (meta, active, legacy, externalized, String::new())
            }
            Err(error) => (
                desktop_state::SavedDesktopMeta::default(),
                None,
                HashMap::new(),
                HashSet::new(),
                format!("History could not be read: {error}"),
            ),
        };
        let mut initial_sessions: HashMap<String, Session> = if !legacy_sessions.is_empty() {
            legacy_sessions
        } else if let Some(active) = active_session_opt {
            let mut map = HashMap::new();
            map.insert(active.id.clone(), active);
            map
        } else {
            HashMap::new()
        };
        let last_saved_session_sigs: HashMap<String, u64> = initial_sessions
            .iter()
            .map(|(id, s)| (id.clone(), interactions::session_change_sig(s)))
            .collect();
        let last_saved_watermarks: HashMap<String, interactions::SavedSessionWatermark> =
            initial_sessions
                .iter()
                .map(|(id, s)| {
                    (
                        id.clone(),
                        interactions::SavedSessionWatermark::for_session(s),
                    )
                })
                .collect();
        let fts_index = fts_index::FtsIndex::open(&store.state_dir())
            .map(Arc::new)
            .map_err(|err| tracing::warn!("Failed opening FTS5 search index: {err}"))
            .ok();
        let session_store = session_store::SessionStore::open_default()
            .map(Arc::new)
            .map_err(|err| tracing::warn!("Failed opening SQLite session store: {err}"))
            .ok();
        let ws_key_for_store = workspace_dir.to_string_lossy().into_owned();
        if let Some(ref sql_store) = session_store {
            let active_id = if !meta.active_id.trim().is_empty() {
                Some(meta.active_id.as_str())
            } else {
                initial_sessions.keys().next().map(String::as_str)
            };
            if let Some(active_id) = active_id {
                if let Ok(Some(s)) = sql_store.load_session(active_id) {
                    let replace = initial_sessions.get(&s.id).is_none_or(|cur| {
                        s.updated_at > cur.updated_at
                            || (s.updated_at == cur.updated_at
                                && s.messages.len() > cur.messages.len())
                    });
                    if replace {
                        initial_sessions.insert(s.id.clone(), s);
                    }
                }
            }
        }
        let store = Arc::new(std::sync::Mutex::new(store));
        let save_worker = desktop_state::SaveWorker::spawn_with_stores(
            store.clone(),
            fts_index.clone(),
            session_store.clone().map(|s| (s, ws_key_for_store.clone())),
        );
        if let Some(sql_bg) = session_store {
            let initial_migrate: Vec<Session> = initial_sessions.values().cloned().collect();
            let ws_bg = ws_key_for_store;
            cx.background_executor()
                .spawn(async move {
                    let _ = sql_bg.migrate_if_empty(&initial_migrate, &ws_bg);
                })
                .detach();
        }
        workflow_view::migrate_disclosure_keys(&mut meta.expanded_tools, &meta.task_states);
        let now_ts = desktop_state::now();
        for job in &mut meta.automations {
            if job.enabled && job.next_run <= now_ts {
                job.next_run = job.next_run_after(now_ts);
            }
        }
        for state in meta.task_states.values_mut() {
            state.queue_paused = true;
            for workflow in &mut state.workflows {
                workflow.interrupt();
            }
        }
        for session in initial_sessions.values_mut() {
            if !session.engine.is_compiled() {
                session.set_engine(EngineKind::default());
            }
            execution::reconcile_interrupted_tools(&mut session.messages);
        }
        let mut saved = desktop_state::SavedDesktop {
            preferences: meta.preferences,
            sessions: initial_sessions,
            task_states: meta.task_states,
            active_id: meta.active_id,
            drafts: meta.drafts,
            draft_skills: meta.draft_skills,
            draft_files: meta.draft_files,
            draft_images: meta.draft_images,
            plan_mode_sessions: meta.plan_mode_sessions,
            expanded_tools: meta.expanded_tools,
            automations: meta.automations,
            automation_inbox: meta.automation_inbox,
            automation_runs: meta.automation_runs,
            project_overrides: meta.project_overrides,
            approval_rules: meta.approval_rules,
            project_approval_rules: meta.project_approval_rules,
            lifecycle_hooks: meta.lifecycle_hooks,
            disabled_skills: meta.disabled_skills,
            usage_ledger: meta.usage_ledger,
            agentconfig_configurations: meta.agentconfig_configurations,
        };
        let mut session_summaries = meta.session_summaries;
        for (id, s) in &saved.sessions {
            session_summaries.insert(id.clone(), desktop_state::SessionSummary::from_session(s));
        }
        saved.skip_missed_automations(desktop_state::now());
        let mut preferences = saved.preferences.clone();
        if !preferences.workspace_trust_initialized {
            preferences
                .trusted_workspaces
                .insert(workspace_trust::canonical_workspace_key(&workspace_dir));
            if let Ok(registry) = desktop_state::ProjectRegistryStore::default_store().load() {
                for entry in registry.entries {
                    let p = PathBuf::from(&entry.path);
                    preferences
                        .trusted_workspaces
                        .insert(workspace_trust::canonical_workspace_key(&p));
                }
            }
            preferences.workspace_trust_initialized = true;
        }
        if !preferences.engine.is_compiled() {
            preferences.engine = EngineKind::default();
            preferences.policy_profile = PolicyProfile::PiUnrestricted;
        }
        workspace_policy::apply_managed_preferences(&mut preferences, &deployment_store.policy());
        let language = preferences.language;
        let t = language.text();
        let provider_init::BootstrappedProviderState {
            provider_registry_store,
            provider_registry,
            model_identifier,
            api_base,
            api_key,
            legacy_fallback,
            need_codex_import_probe,
        } = provider_init::bootstrap_provider_state(&preferences, runtime_key);
        let agent = Arc::new(PiAgent::new(workspace_dir.clone(), ModelConfig::default()));
        let input_state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .submit_on_enter(true)
                .placeholder(t.input_placeholder_for(&identity))
        });
        let mut voice_cfg = voice_input::VoiceInputConfig::from_environment();
        if !preferences.voice_cli_path.trim().is_empty() {
            voice_cfg.binary_path = PathBuf::from(preferences.voice_cli_path.trim());
        }
        if !preferences.voice_model_path.trim().is_empty() {
            voice_cfg.model_path = Some(PathBuf::from(preferences.voice_model_path.trim()));
        }
        if !preferences.voice_language.trim().is_empty() {
            voice_cfg.language = preferences.voice_language.trim().to_string();
        }
        let probe_voice_bin = voice_cfg.binary_path.clone();
        let whisper_status = voice_input::WhisperBinaryStatus {
            found: false,
            resolved_path: None,
            install_hint: String::new(),
            brew_available: false,
        };
        let voice_input = Arc::new(voice_input::VoiceInputController::new(voice_cfg));
        let skill_eval_target_id = agent
            .skills
            .all()
            .first()
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let initial_extra_roots: Vec<PathBuf> = saved
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        let mut session_history = saved.sessions;
        let has_sensenova_channel = provider_registry
            .channels
            .iter()
            .any(|c| c.base_url.to_ascii_lowercase().contains("sensenova"));
        let active_key_for_heal = provider_registry.active_model().map(|m| m.key.clone());
        for existing_sess in session_history.values_mut() {
            provider_init::sanitize_foreign_sensenova_session_fields(
                existing_sess,
                has_sensenova_channel,
                active_key_for_heal.as_deref(),
            );
        }
        let mut session = projects::project_session(
            &session_history,
            &saved.active_id,
            start_task,
            t.new_conversation,
        );
        if session.messages.is_empty() {
            session.set_engine(preferences.engine);
        }
        if !session.engine.is_compiled() {
            session.set_engine(EngineKind::default());
        }
        if preferences.engine != session.engine {
            preferences.engine = session.engine;
        }
        session_history.insert(session.id.clone(), session.clone());
        session_summaries.insert(
            session.id.clone(),
            desktop_state::SessionSummary::from_session(&session),
        );
        let mut session_lru = std::collections::VecDeque::new();
        session_lru.push_back(session.id.clone());
        let mut restored: Vec<&desktop_state::SessionSummary> =
            session_summaries.values().collect();
        restored.sort_by_key(|summary| std::cmp::Reverse(summary.updated_at));
        let conversations = restored
            .into_iter()
            .map(|entry| ConversationItem {
                is_active: entry.id == session.id,
                id: entry.id.clone(),
                title: entry.title.clone(),
            })
            .collect();
        input_state.update(cx, |input, cx| {
            input.set_value(
                saved.drafts.get(&session.id).cloned().unwrap_or_default(),
                window,
                cx,
            );
            input.focus(window, cx);
        });
        let mut skill_registry = SkillRegistry::new();
        let skill_i18n_cache = skill_i18n::SkillTranslationCache::default();
        skill_i18n_cache.apply_to_registry(&mut skill_registry);
        let (global_abort_hotkey, hotkey_rx) = automation_ui::GlobalAbortHotkey::register_hub(
            preferences.quick_ask_hotkey_enabled,
            preferences.voice_ptt_hotkey_enabled,
        );
        let (hud_stop_tx, hud_stop_rx) = tokio::sync::mpsc::unbounded_channel();
        let mcp_manager = Arc::new(cnx_runtime::mcp::McpManager::new());
        let (elicit_tx, elicit_rx) =
            tokio::sync::mpsc::channel::<cnx_runtime::McpElicitationRequest>(8);
        let (sampling_tx, sampling_rx) =
            tokio::sync::mpsc::channel::<cnx_runtime::McpSamplingRequest>(8);
        let (mcp_change_tx, mcp_change_rx) =
            tokio::sync::mpsc::channel::<cnx_runtime::McpChangeNotification>(16);
        mcp_manager.set_elicitation_sender(elicit_tx);
        mcp_manager.set_sampling_sender(sampling_tx);
        mcp_manager.set_change_sender(mcp_change_tx);
        let overlay_ui =
            state_init::init_overlay_ui_state(t, &preferences, &session.id, window, cx);
        cnx_app::crash_sentinel::update_active_context_in_root(
            &desktop_state::state_root(),
            Some(&workspace_dir),
            Some(&session.id),
            Some(&session.title),
            false,
            desktop_state::now(),
        );
        let runtime = crate::shared_desktop_runtime();
        if !overlay_ui
            .crash_sentinel
            .should_skip_heavy_startup_integrations()
        {
            let enabled_mcp_servers: Vec<_> = preferences
                .mcp_servers
                .iter()
                .filter(|s| s.enabled)
                .cloned()
                .collect();
            for server in enabled_mcp_servers {
                let mgr = mcp_manager.clone();
                let cached = preferences.mcp_cached_tools.get(&server.id).cloned();
                runtime.spawn(async move {
                    let _ = mgr.boot_server_smart(server, cached).await;
                });
            }
        }
        cnx_runtime::set_browser_site_download_policies(
            preferences.browser_site_download_policies.clone(),
        );
        let browser_canvas = cdp_canvas::PureGpuiBrowserController::new(
            preferences
                .browser_download_dir
                .as_deref()
                .map(PathBuf::from),
        );
        let live_skill_recorder = skill_capture::LiveSkillRecorder::new();
        let headless_test = crate::headless_platform::is_headless_requested();
        let native_tray = native_tray::NativeTrayController::new();
        if preferences.native_tray_enabled && !headless_test {
            let _ = native_tray.start();
        }
        open_external::warm_available_targets_cache();
        let pty_manager = {
            let mut m = pty_terminal::PtyManager::default();
            if !preferences.preferred_terminal_shell.trim().is_empty() {
                m.set_preferred_shell(Some(preferences.preferred_terminal_shell.clone()));
            }
            m
        };
        let settings_ui = state_init::init_settings_ui_state(
            &preferences,
            &api_base,
            &model_identifier,
            window,
            cx,
        );
        let provider_ui = state_init::init_provider_ui_state(
            language,
            provider_registry_store,
            provider_registry,
            window,
            cx,
        );
        let sidebar = state_init::init_sidebar_state(t, window, cx);
        let project_nav = state_init::init_project_nav_state(&workspace_dir, window, cx);
        let draft_state = ui_state::DraftState {
            drafts: saved.drafts,
            draft_skills: saved.draft_skills,
            draft_files: saved.draft_files,
            draft_images: saved.draft_images,
            draft_pasted_snippets: HashMap::new(),
            pasted_snippet_seq: 0,
            expanded_pasted_snippet_id: None,
            attachment_notice: None,
            attachment_notice_seq: 0,
            inline_annotations: HashMap::new(),
            active_annotation_target: None,
        };
        let activity = ui_state::ActivityState {
            activity_events: std::collections::VecDeque::new(),
            activity_next_id: 1,
            activity_unread: 0,
            activity_drawer_open: false,
            activity_filter: 0,
            activity_status_filter: 0,
        };
        let gh = state_init::init_github_state(&workspace_dir);
        let git_tools = state_init::init_git_tools_state(t, window, cx);
        let dev_tools = state_init::init_dev_tools_state(&preferences, window, cx);
        let agentconfig =
            state_init::init_agentconfig_state(saved.agentconfig_configurations, window, cx);
        let codex_import = state_init::init_codex_import_state();
        let sync_remote = state_init::init_sync_remote_state();
        let review_ui = state_init::init_review_ui_state(t, window, cx);
        let terminal_ui = state_init::init_terminal_ui_state(t, window, cx);
        let auto_state = state_init::init_automation_state(
            saved.automations,
            saved.automation_inbox,
            saved.automation_runs,
        );
        let mcp_ui = state_init::init_mcp_ui_state();
        let skill_prompt =
            state_init::init_skill_prompt_state(saved.disabled_skills, skill_eval_target_id);
        let policy_hooks = state_init::init_policy_hooks_state(
            saved.approval_rules,
            saved.project_approval_rules,
            saved.lifecycle_hooks,
        );
        let mut restored_follow_up_queues: HashMap<String, Vec<desktop_state::QueuedPromptItem>> =
            HashMap::new();
        for (sid, state) in saved.task_states.iter_mut() {
            if !state.queued_prompts.is_empty() {
                restored_follow_up_queues.insert(sid.clone(), state.queued_prompts.clone());
                state.queue_paused = true;
            }
        }
        let ws_ops = state_init::init_workspace_ops_state(t, &workspace_dir, window, cx);
        let dev_preview = state_init::init_dev_preview_state(cx);
        let codex_eco = state_init::init_codex_ecosystem_state(t, &preferences, window, cx);
        let aux_ui = state_init::init_aux_ui_state(
            t,
            &preferences,
            &session.id,
            saved.usage_ledger,
            window,
            cx,
        );
        let kernel_bridge = kernel_host::KernelBridgeState::new(
            cnx_desktop_kernel::ShellSnapshot {
                workspace_dir: workspace_dir.clone(),
                package_scope: session.package_scope.clone(),
                active_session_id: session.id.clone(),
                chinese: language == Language::Chinese,
                theme_preference: preferences.theme,
                dark_mode: Theme::global(cx).is_dark(),
                interface_font_px: preferences.ui_font_size_px,
                code_font_px: preferences.code_font_size_px,
                terminal_font_px: preferences.terminal_font_size_px,
                reduced_motion: preferences.reduced_motion,
                is_executing: false,
                epochs: cnx_desktop_kernel::DomainRenderEpochs::default(),
            },
            cx,
        );

        let mut app = Self {
            identity,
            workspace_dir,
            project_nav,
            session,
            session_history,
            session_summaries,
            session_lru,
            task_states: saved.task_states,
            review: review::ReviewState::default(),
            workflow_pane: None,
            conversations,
            draft_state,
            plan_mode_sessions: saved.plan_mode_sessions,
            pty_manager,
            project_overrides: saved.project_overrides,
            skill_i18n_cache,
            follow_up_queues: restored_follow_up_queues,
            activity,
            artifact_pane: None,
            artifact_visible: false,
            artifact_view_mode: ArtifactViewMode::Preview,
            agent,
            workflow_controls: Default::default(),
            input_state,
            settings_ui,
            sidebar,
            language,
            theme_preference: preferences.theme,
            preferences,
            api_base,
            api_key,
            legacy_fallback,
            model_identifier,
            provider_ui,
            status_message: String::new(),
            tokens_used: 0,
            is_executing: false,
            run_error: None,
            run_stopped: false,
            run_generation: 0,
            active_runs: HashMap::new(),
            unread_completed_sessions: HashSet::new(),
            session_always_approved_tools: HashMap::new(),
            mcp_manager,
            runtime,
            skill_registry,
            skill_category: None,
            caches: ui_state::RenderCaches::default(),
            sub_views: ui_state::SubViews::default(),
            scroll_ui: ui_state::ScrollUiState {
                root_focus: cx.focus_handle(),
                transcript_scroll_hides_actions: std::cell::Cell::new(false),
                transcript_scroll_idle_wake: std::cell::Cell::new(false),
                transcript_focus: cx.focus_handle().tab_stop(true),
                scroll_pinned: true,
                scroll_memory: HashMap::new(),
                transcript_list: gpui::ListState::new(0, gpui::ListAlignment::Bottom, px(300.)),
                transcript_list_sync: std::cell::Cell::new((0, 0, 0, 0)),
                file_preview_scroll: gpui::UniformListScrollHandle::new(),
                review_diff_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
                review_diff_list_sig: std::cell::Cell::new(0),
                review_all_files_list: gpui::ListState::new(0, gpui::ListAlignment::Top, px(240.)),
                review_all_files_sig: std::cell::Cell::new(0),
                transcript_visible_limit: workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT,
                transcript_window_anchor: None,
                tool_output_scroll: std::cell::RefCell::new(HashMap::new()),
                reasoning_scroll_follow: std::cell::RefCell::new(HashMap::new()),
                workflow_scroll: std::cell::RefCell::new(HashMap::new()),
                workflow_card_focus: std::cell::RefCell::new(HashMap::new()),
                message_action_focus: std::cell::RefCell::new(HashMap::new()),
                reasoning_summary_rolls: std::cell::RefCell::new(HashMap::new()),
                reasoning_roll_wake: std::cell::RefCell::new(None),
                greeting_refresh: std::cell::RefCell::new(None),
                copy_reset: std::cell::RefCell::new(None),
            },
            overlay_ui,
            transcript_ui: ui_state::TranscriptUiState {
                expanded_tools: saved.expanded_tools,
                expanded_compaction_ids: HashSet::new(),
                thread_view_filter: ThreadViewFilter::All,
                copied_message: None,
                message_feedback: HashMap::new(),
            },
            native_ui: ui_state::NativePlatformState {
                voice_input,
                voice_status: voice_input::VoiceStatus::Idle,
                whisper_status,
                browser_canvas,
                live_skill_recorder,
                native_tray,
                native_helper_poller: None,
                show_onboard_banner: true,
                coreutils_status: installer::InstallInfo::new()
                    .ok()
                    .map(|info| {
                        installer::windows_tools::detect_coreutils_status(&info.install_dir)
                    })
                    .unwrap_or(installer::windows_tools::CoreutilsStatus::NotInstalled),
                #[cfg(feature = "codex-harness")]
                codex_engine_status: cnx_runtime::CodexEngineStatus::default(),
                #[cfg(feature = "codex-harness")]
                codex_engine_probed: false,
                #[cfg(feature = "codex-harness")]
                codex_engine_installing: false,
                #[cfg(feature = "codex-harness")]
                codex_engine_notice_error: None,
                floating_hud_window: None,
                floating_hud_opening: false,
                floating_hud_state: None,
                floating_hud_stop_tx: hud_stop_tx,
                _global_abort_hotkey: global_abort_hotkey,
                active_automation_tool: None,
                keep_awake: Arc::new(cnx_runtime::KeepAwakeController::new()),
                remote_gateway: Arc::new(cnx_runtime::RemoteControlGateway::default()),
                remote_cmd_poller: None,
                last_user_activity_at: std::time::Instant::now(),
                dismissed_cu_perm_wizard: false,
                im_bot_poller: None,
                im_bot_bind_code: None,
                im_bot_tg_token_input: None,
                im_bot_feishu_webhook_input: None,
                im_bot_notice: String::new(),
            },
            ws_index: ui_state::WorkspaceIndexState {
                workspace_files: Vec::new(),
                workspace_files_loaded: false,
                workspace_files_loading: false,
                workspace_symbols: Vec::new(),
                last_workspace_fingerprint: 0,
                dismissed_trust_workspaces: HashSet::new(),
            },
            persistence: ui_state::PersistenceState {
                _store: store,
                store_sessions_dir,
                session_switch_generation: 0,
                save_worker,
                fts_index,
                externalized_session_ids,
                last_saved_session_sigs,
                last_saved_watermarks,
                removed_session_ids: HashSet::new(),
                storage_read_failed: !storage_error.is_empty(),
                storage_error_details_open: false,
                pending_failed_save: None,
                storage_error,
                save_task: None,
                delta_save_task: None,
            },
            _subscriptions: Vec::new(),
            #[cfg(feature = "nsh-ui")]
            nsh_surfaces: std::cell::RefCell::new(nsh_runtime::NshSurfaceCache::default()),
            #[cfg(feature = "nsh-ui")]
            _nsh_submission_poll: None,
            gh,
            git_tools,
            dev_tools,
            agentconfig,
            codex_import,
            sync_remote,
            review_ui,
            terminal_ui,
            auto_state,
            mcp_ui,
            skill_prompt,
            policy_hooks,
            ws_ops,
            dev_preview,
            codex_eco,
            aux_ui,
            kernel_bridge,
        };
        app._subscriptions = app.wire_subscriptions(window, cx);
        app.spawn_background_channels(
            hotkey_rx,
            elicit_rx,
            sampling_rx,
            mcp_change_rx,
            hud_stop_rx,
            cx,
        );
        app.scroll_ui.transcript_list = app.new_transcript_list(cx);
        cx.defer_in(window, move |this, _, cx| {
            this.init_sub_views(cx);
            this.restore_active_workspace_workbench_layout(!headless_test, cx);
            cx.notify();
        });
        app.restore_task_state();
        app.start_timer(window, cx);
        #[cfg(feature = "nsh-ui")]
        app.start_nsh_submission_poller(window, cx);
        app.start_gist_sync_poller(cx);
        interactions::apply_custom_keybindings(&app.preferences.keybinding_overrides, cx);
        app.start_codex_auto_discovery(window, cx);
        app.start_codex_live_sync_watcher(window, cx);
        app.refresh_quality_tools_action(cx);
        app.refresh_workspace_tasks_action(cx);
        app.refresh_pty_snippets_action(cx);
        app.spawn_startup_probe(
            window,
            initial_extra_roots,
            need_codex_import_probe,
            probe_voice_bin,
            cx,
        );
        app.spawn_post_init_background_jobs(cx);
        app.sync_keep_awake_state();
        if app.preferences.remote_control.enabled {
            app.sync_remote_control_gateway(cx);
        }
        if app.preferences.im_bots.enabled && !headless_test {
            app.sync_im_bot_gateway_poller(cx);
        }
        if app.preferences.native_tray_enabled && !headless_test {
            app.ensure_native_helper_poller(cx);
        }
        if !headless_test {
            window.activate_window();
            cx.activate(true);
        }
        app
    }
}
