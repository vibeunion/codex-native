use super::*;

pub(super) struct StartupProbeResult {
    pub(super) codex_import_candidate: Option<cnx_runtime::codex_config::CodexImportedConfig>,
    pub(super) custom_prompts: Vec<cnx_runtime::CustomPromptTemplate>,
    pub(super) ide_context: Option<cnx_runtime::IdeContextSnapshot>,
    pub(super) codex_plugins: Option<cnx_runtime::CodexPluginSnapshot>,
    pub(super) codex_approval_rules: Vec<cnx_runtime::ApprovalRule>,
    pub(super) shell_env_loaded: Option<(cnx_runtime::CodexShellEnvPolicy, bool)>,
    pub(super) catalog_loaded: Option<Vec<cnx_runtime::CodexModelCatalogEntry>>,
    pub(super) codex_memory_overview: Option<cnx_runtime::CodexMemoryOverview>,
    pub(super) discovered_mcp: Option<Vec<cnx_runtime::mcp::McpServerConfig>>,
    pub(super) skill_registry: SkillRegistry,
    pub(super) skill_i18n_cache: skill_i18n::SkillTranslationCache,
    pub(super) detected_devcontainer: Option<cnx_runtime::DevContainerSpec>,
    pub(super) permissions_report: cnx_runtime::tools::desktop::DesktopPermissionsReport,
    pub(super) has_external_codex_dir: bool,
    pub(super) cached_docs: Vec<cnx_runtime::CachedDocEntry>,
    pub(super) marketplace_index: Option<cnx_runtime::marketplace::MarketplaceIndex>,
    pub(super) multi_root_statuses: Vec<cnx_runtime::MultiRootRepoStatus>,
    pub(super) local_memories: Vec<cnx_runtime::MemoryItem>,
    pub(super) git_hook_status: cnx_runtime::git_hooks::LocalGitHookStatus,
    pub(super) project_tasks: Vec<cnx_runtime::ProjectTaskSpec>,
    pub(super) audit_entries: Vec<cnx_runtime::AuditLogEntry>,
    pub(super) usage_analytics_events: Vec<cnx_runtime::usage_analytics::UsageEventRecord>,
    pub(super) ide_ext_statuses: Vec<cnx_runtime::IdeExtensionStatus>,
    pub(super) codex_profiles: Vec<cnx_runtime::CodexProfileSpec>,
    pub(super) active_codex_profile: Option<String>,
    pub(super) whisper_status: voice_input::WhisperBinaryStatus,
    pub(super) dev_server_presets: Vec<cnx_runtime::DevServerPreset>,
    pub(super) wt_template: String,
    pub(super) ssh_hosts: Vec<cnx_runtime::SshHostEntry>,
    #[cfg(feature = "codex-harness")]
    pub(super) codex_engine_status: cnx_runtime::CodexEngineStatus,
}

impl PiDesktopApp {
    pub(super) fn spawn_background_channels(
        &self,
        mut hotkey_rx: tokio::sync::mpsc::UnboundedReceiver<automation_ui::GlobalHotkeyEventKind>,
        mut elicit_rx: tokio::sync::mpsc::Receiver<cnx_runtime::McpElicitationRequest>,
        mut sampling_rx: tokio::sync::mpsc::Receiver<cnx_runtime::McpSamplingRequest>,
        mut mcp_change_rx: tokio::sync::mpsc::Receiver<cnx_runtime::McpChangeNotification>,
        mut hud_stop_rx: tokio::sync::mpsc::UnboundedReceiver<()>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Some(kind) = hotkey_rx.recv().await {
                let ok = this.update_in(cx, |this, window, cx| match kind {
                    automation_ui::GlobalHotkeyEventKind::Abort => {
                        this.stop_all_executing_runs(cx);
                    }
                    automation_ui::GlobalHotkeyEventKind::QuickAsk => {
                        let app_weak = cx.entity().downgrade();
                        let lang = this.language;
                        crate::popout_window::open_quick_ask_window(app_weak, lang, cx);
                    }
                    automation_ui::GlobalHotkeyEventKind::VoicePttStart => {
                        this.start_voice_ptt(window, cx);
                    }
                    automation_ui::GlobalHotkeyEventKind::VoicePttStop => {
                        this.stop_voice_ptt(cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Some(req) = elicit_rx.recv().await {
                let mut responder_opt = Some(req.responder);
                let schema_preview = serde_json::to_string_pretty(&req.requested_schema)
                    .unwrap_or_default()
                    .chars()
                    .take(600)
                    .collect::<String>();
                let srv = req.server_id;
                let msg = req.message;
                let accepted = this
                    .update_in(cx, |this, window, cx| {
                        this.overlay_ui.pending_mcp_elicitation = Some(PendingMcpElicitation {
                            server_id: srv.clone(),
                            message: msg.clone(),
                            schema_preview,
                            responder: responder_opt.take(),
                        });
                        this.ensure_mcp_ui_inputs(window, cx);
                        if let Some(m) = this.mcp_ui.inputs.as_ref() {
                            m.mcp_elicitation_input
                                .update(cx, |inp, cx| inp.clean(window, cx));
                        }
                        if this.preferences.sound_chime_enabled {
                            crate::notifications::play_notification_chime(
                                crate::notifications::NotificationSoundKind::NeedsApproval,
                            );
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !accepted {
                    if let Some(tx) = responder_opt.take() {
                        let _ = tx.send(cnx_runtime::McpElicitationResponse::decline());
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Some(req) = sampling_rx.recv().await {
                let mut responder_opt = Some(req.responder);
                let prompt_preview = req
                    .messages
                    .iter()
                    .map(|m| format!("[{}] {}", m.role, m.content))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .chars()
                    .take(800)
                    .collect::<String>();
                let srv = req.server_id;
                let sys = req.system_prompt;
                let max_tok = req.max_tokens;
                let msgs = req.messages;
                let accepted = this
                    .update_in(cx, |this, _, cx| {
                        this.overlay_ui.pending_mcp_sampling = Some(PendingMcpSampling {
                            server_id: srv,
                            prompt_preview,
                            system_prompt: sys,
                            max_tokens: max_tok,
                            messages: msgs,
                            responder: responder_opt.take(),
                        });
                        if this.preferences.sound_chime_enabled {
                            crate::notifications::play_notification_chime(
                                crate::notifications::NotificationSoundKind::NeedsApproval,
                            );
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !accepted {
                    if let Some(tx) = responder_opt.take() {
                        let _ = tx.send(cnx_runtime::McpSamplingResponse {
                            approved: false,
                            model: String::new(),
                            content: String::new(),
                            stop_reason: None,
                        });
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Some(notif) = mcp_change_rx.recv().await {
                let srv_id = notif.server_id;
                let kind = notif.kind;
                let ok = this
                    .update(cx, |this, cx| {
                        let mgr = this.mcp_manager.clone();
                        let srv_task = srv_id.clone();
                        let task = this
                            .runtime
                            .spawn(async move { mgr.refresh_server_catalog(&srv_task).await });
                        cx.spawn(async move |this, cx| {
                            if let Ok(Ok(cnt)) = task.await {
                                let _ = this.update(cx, |this, cx| {
                                    this.mcp_ui.mcp_notice = if this.language == Language::Chinese {
                                        format!(
                                            "MCP 服务 {srv_id} 已热更新目录 ({kind:?}, {cnt} 工具)"
                                        )
                                    } else {
                                        format!(
                                            "MCP server {srv_id} reloaded ({kind:?}, {cnt} tools)"
                                        )
                                    };
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while hud_stop_rx.recv().await.is_some() {
                let ok = this.update(cx, |this, cx| {
                    this.stop_all_executing_runs(cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn spawn_startup_probe(
        &self,
        window: &mut Window,
        initial_extra_roots: Vec<PathBuf>,
        need_codex_import_probe: bool,
        probe_voice_bin: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let probe_ws = self.workspace_dir.clone();
        let probe_auto_sync = self.preferences.codex_auto_sync_enabled;
        let probe_rules_enabled = self.preferences.codex_rules_enabled;
        let probe_memories_enabled = self.preferences.codex_memories_enabled;
        let probe_need_shell_env = !self.codex_eco.codex_shell_env_from_managed && probe_auto_sync;
        let probe_need_catalog =
            !self.codex_eco.codex_model_catalog_from_managed && probe_auto_sync;
        let probe_plugin_overrides = self.preferences.codex_plugin_overrides.clone();
        let probe_extra_roots = initial_extra_roots;
        let probe_win = window.window_handle();
        let startup_probe = cx.background_executor().spawn(async move {
            let codex_import_candidate = if need_codex_import_probe {
                cnx_runtime::codex_config::discover_default()
                    .ok()
                    .flatten()
                    .filter(|config| config.has_importable_data())
            } else {
                None
            };
            let custom_prompts = cnx_runtime::custom_prompts::discover_custom_prompts_with_builtins(
                &probe_ws,
                cnx_runtime::workspace_context::user_home_dir().as_deref(),
            );
            let ide_context =
                cnx_runtime::read_ide_context_snapshot(&cnx_runtime::default_ide_context_path());
            let managed_plugins_dir = cnx_runtime::default_managed_plugins_dir();
            let ext_codex_home = cnx_runtime::codex_config::default_codex_dir();
            let codex_plugins = Some(cnx_runtime::discover_managed_and_external_codex_plugins(
                managed_plugins_dir.as_deref(),
                ext_codex_home.as_deref(),
                probe_auto_sync,
            ));
            let codex_approval_rules = if probe_rules_enabled && probe_auto_sync {
                cnx_runtime::load_default_codex_approval_rules()
            } else {
                Vec::new()
            };
            let shell_env_loaded = if probe_need_shell_env {
                Some((cnx_runtime::load_default_shell_environment_policy(), false))
            } else {
                None
            };
            let catalog_loaded = if probe_need_catalog {
                Some(cnx_runtime::load_default_model_catalog())
            } else {
                None
            };
            let managed_memories_dir = cnx_runtime::default_managed_codex_memories_dir();
            let codex_memory_overview = if probe_memories_enabled {
                cnx_runtime::inspect_effective_codex_memories(
                    managed_memories_dir.as_deref(),
                    ext_codex_home.as_deref(),
                    probe_auto_sync,
                )
            } else {
                None
            };
            let discovered_mcp = if probe_auto_sync {
                Some(
                    cnx_runtime::mcp::discover_all_mcp_servers(
                        &probe_ws,
                        ext_codex_home.as_deref(),
                    )
                    .servers,
                )
            } else {
                None
            };
            let active_plugin_skills = codex_plugins
                .as_ref()
                .map(|s| s.active_skills(&probe_plugin_overrides))
                .unwrap_or_default();
            let mut skill_registry =
                SkillRegistry::with_workspace_and_plugin_skills(&probe_ws, active_plugin_skills);
            let skill_i18n_cache = skill_i18n::SkillTranslationCache::load();
            skill_i18n_cache.apply_to_registry(&mut skill_registry);
            let detected_devcontainer = cnx_runtime::discover_devcontainer(&probe_ws);
            let permissions_report = cnx_runtime::tools::desktop::check_permissions();
            let has_external_codex_dir = ext_codex_home.as_deref().is_some_and(|p| p.is_dir());
            let docs_cache_dir = cnx_runtime::default_docs_cache_dir();
            let _ = cnx_runtime::sync_workspace_wiki_and_docs_manifest(&probe_ws, &docs_cache_dir);
            let cached_docs =
                cnx_runtime::list_cached_docs_for_workspace(&docs_cache_dir, Some(&probe_ws));
            let (marketplace_index, _) = cnx_runtime::marketplace::load_cached_or_builtin_index(
                &desktop_state::state_root().join("marketplace_cache.json"),
            );
            let marketplace_index = Some(marketplace_index);
            let multi_root_statuses =
                cnx_runtime::multi_root::inspect_additional_repos(&probe_extra_roots);
            let local_memories =
                cnx_runtime::load_memories(&cnx_runtime::default_memory_store_path());
            let git_hook_status = cnx_runtime::git_hooks::inspect_git_hooks(&probe_ws);
            let project_tasks = cnx_runtime::discover_project_tasks(&probe_ws);
            let audit_entries =
                cnx_runtime::read_audit_entries(&cnx_runtime::default_audit_log_path(), 120);
            let usage_analytics_events = cnx_runtime::usage_analytics::read_usage_events(
                &cnx_runtime::usage_analytics::default_usage_log_path(),
                500,
            );
            let ide_ext_statuses = cnx_runtime::inspect_ide_bridge_extensions();
            let codex_profiles = cnx_runtime::list_default_codex_profiles();
            let active_codex_profile = codex_profiles
                .iter()
                .find(|p| p.is_active)
                .map(|p| p.name.clone());
            let whisper_status = voice_input::detect_whisper_cli(&probe_voice_bin);
            let dev_server_presets = cnx_runtime::dev_server::detect_dev_server_presets(&probe_ws);
            let (_, wt_template) = cnx_runtime::worktree::read_worktree_setup_script(&probe_ws);
            let ssh_hosts = cnx_runtime::discover_default_ssh_config_hosts();
            #[cfg(feature = "codex-harness")]
            let bundled_harness_result = cnx_runtime::ensure_bundled_codex_harness_installed();
            #[cfg(feature = "codex-harness")]
            if let Err(err) = bundled_harness_result {
                tracing::warn!("Failed to install bundled codex-harness: {err:#}");
            }
            #[cfg(feature = "codex-harness")]
            let codex_engine_status = cnx_runtime::detect_codex_engine();
            StartupProbeResult {
                codex_import_candidate,
                custom_prompts,
                ide_context,
                codex_plugins,
                codex_approval_rules,
                shell_env_loaded,
                catalog_loaded,
                codex_memory_overview,
                discovered_mcp,
                skill_registry,
                skill_i18n_cache,
                detected_devcontainer,
                permissions_report,
                has_external_codex_dir,
                cached_docs,
                marketplace_index,
                multi_root_statuses,
                local_memories,
                git_hook_status,
                project_tasks,
                audit_entries,
                usage_analytics_events,
                ide_ext_statuses,
                codex_profiles,
                active_codex_profile,
                whisper_status,
                dev_server_presets,
                wt_template,
                ssh_hosts,
                #[cfg(feature = "codex-harness")]
                codex_engine_status,
            }
        });
        cx.spawn(async move |this, cx| {
            let probe = startup_probe.await;
            let StartupProbeResult {
                codex_import_candidate,
                custom_prompts,
                ide_context,
                codex_plugins,
                codex_approval_rules,
                shell_env_loaded,
                catalog_loaded,
                codex_memory_overview,
                discovered_mcp,
                skill_registry,
                skill_i18n_cache,
                detected_devcontainer,
                permissions_report,
                has_external_codex_dir,
                cached_docs,
                marketplace_index,
                multi_root_statuses,
                local_memories,
                git_hook_status,
                project_tasks,
                audit_entries,
                usage_analytics_events,
                ide_ext_statuses,
                codex_profiles,
                active_codex_profile,
                whisper_status,
                dev_server_presets,
                wt_template,
                ssh_hosts,
                #[cfg(feature = "codex-harness")]
                codex_engine_status,
            } = probe;
            let probe_apply = this.update(cx, |this, cx| {
                if !this.preferences.codex_import_prompt_dismissed
                    && this.codex_import.codex_import_candidate.is_none()
                {
                    this.codex_import.codex_import_candidate = codex_import_candidate;
                }
                if this.skill_prompt.custom_prompts.is_empty() {
                    this.skill_prompt.custom_prompts = custom_prompts;
                }
                if this.codex_eco.ide_context.is_none() {
                    this.codex_eco.ide_context_attached = ide_context.is_some();
                    this.codex_eco.ide_context = ide_context;
                }
                this.codex_eco.codex_plugins = codex_plugins;
                this.rebuild_manifest_extension_slots();
                if !this.session.widget_states.is_empty() {
                    this.aux_ui
                        .widget_states
                        .import_session_json(&this.session.id, &this.session.widget_states);
                }
                if this.preferences.codex_rules_enabled && this.preferences.codex_auto_sync_enabled
                {
                    this.policy_hooks.codex_approval_rules = codex_approval_rules;
                }
                if let Some((pol, from_managed)) = shell_env_loaded {
                    if !this.codex_eco.codex_shell_env_from_managed {
                        this.codex_eco.codex_shell_env_policy = pol;
                        this.codex_eco.codex_shell_env_from_managed = from_managed;
                    }
                }
                if let Some(cat) = catalog_loaded {
                    if !this.codex_eco.codex_model_catalog_from_managed {
                        let context_overrides: Vec<(String, usize)> = cat
                            .iter()
                            .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
                            .collect();
                        if !context_overrides.is_empty() {
                            cnx_runtime::compact::register_model_context_windows(
                                &context_overrides,
                            );
                        }
                        this.codex_eco.codex_model_catalog = cat;
                        this.codex_eco.codex_model_catalog_from_managed = false;
                    }
                }
                if this.preferences.codex_memories_enabled {
                    this.codex_eco.codex_memory_overview = codex_memory_overview;
                }
                let mut newly_added_enabled = Vec::new();
                if let Some(servers) = discovered_mcp {
                    for srv in servers {
                        if !this
                            .preferences
                            .mcp_servers
                            .iter()
                            .any(|e| e.id == srv.id || e.name == srv.name)
                        {
                            if srv.enabled {
                                newly_added_enabled.push(srv.clone());
                            }
                            this.preferences.mcp_servers.push(srv);
                        }
                    }
                }
                if let Some(ref snap) = this.codex_eco.codex_plugins {
                    for srv in snap.active_mcp_servers(&this.preferences.codex_plugin_overrides) {
                        let is_managed_plugin_srv = srv
                            .source
                            .as_deref()
                            .and_then(|s| s.strip_prefix("codex_plugin:"))
                            .is_some_and(|pid| {
                                snap.plugins.iter().any(|p| {
                                    p.id == pid
                                        && p.source == cnx_runtime::CodexPluginSource::ManagedLocal
                                })
                            });
                        if let Some(existing) = this
                            .preferences
                            .mcp_servers
                            .iter_mut()
                            .find(|e| e.id == srv.id || e.name == srv.name)
                        {
                            if is_managed_plugin_srv && existing.source == srv.source {
                                existing.command = srv.command;
                                existing.args = srv.args;
                                existing.cwd = srv.cwd;
                                existing.env = srv.env;
                            }
                        } else {
                            if srv.enabled {
                                newly_added_enabled.push(srv.clone());
                            }
                            this.preferences.mcp_servers.push(srv);
                        }
                    }
                }
                let skip_heavy = this
                    .overlay_ui
                    .crash_sentinel
                    .should_skip_heavy_startup_integrations();
                for server in if skip_heavy {
                    Vec::new()
                } else {
                    newly_added_enabled
                } {
                    let mgr = this.mcp_manager.clone();
                    let srv_id = server.id.clone();
                    let cached = this.preferences.mcp_cached_tools.get(&srv_id).cloned();
                    let worker = this
                        .runtime
                        .spawn(async move { mgr.boot_server_smart(server, cached).await });
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(fresh_tools))) = worker.await {
                            let _ = this.update(cx, |this, _| {
                                this.preferences
                                    .mcp_cached_tools
                                    .insert(srv_id, fresh_tools);
                                this.persist_active_session();
                            });
                        }
                    })
                    .detach();
                }
                if this.skill_registry.skills().is_empty() {
                    this.skill_registry = skill_registry;
                } else {
                    skill_i18n_cache.apply_to_registry(&mut this.skill_registry);
                }
                this.skill_i18n_cache = skill_i18n_cache;
                if this.ws_ops.detected_devcontainer.is_none() {
                    this.ws_ops.detected_devcontainer = detected_devcontainer;
                }
                this.aux_ui.permissions_report = permissions_report;
                this.codex_eco.has_external_codex_dir = has_external_codex_dir;
                if this.sync_remote.cached_docs.is_empty() {
                    this.sync_remote.cached_docs = cached_docs;
                }
                if this.sync_remote.marketplace_index.is_none() {
                    this.sync_remote.marketplace_index = marketplace_index;
                }
                if this.sync_remote.multi_root_statuses.is_empty() {
                    this.sync_remote.multi_root_statuses = multi_root_statuses;
                }
                if this.sync_remote.local_memories.is_empty() {
                    this.sync_remote.local_memories = local_memories;
                }
                this.git_tools.git_hook_status = git_hook_status;
                if this.dev_preview.project_tasks.is_empty() {
                    this.dev_preview.project_tasks = project_tasks;
                }
                if this.policy_hooks.audit_entries.is_empty() {
                    this.policy_hooks.audit_entries = audit_entries;
                }
                if this.aux_ui.usage_analytics_events.is_empty() {
                    this.aux_ui.usage_analytics_events = usage_analytics_events;
                }
                if this.codex_eco.ide_ext_statuses.is_empty() {
                    this.codex_eco.ide_ext_statuses = ide_ext_statuses;
                }
                if this.codex_eco.codex_profiles.is_empty() {
                    this.codex_eco.codex_profiles = codex_profiles;
                }
                if this.codex_eco.active_codex_profile.is_none() {
                    this.codex_eco.active_codex_profile = active_codex_profile;
                }
                if this.native_ui.whisper_status.resolved_path.is_none()
                    && this.native_ui.whisper_status.install_hint.is_empty()
                {
                    this.native_ui.whisper_status = whisper_status;
                }
                let first_preset_cmd = if this.dev_preview.dev_server_presets.is_empty() {
                    this.dev_preview.dev_server_presets = dev_server_presets;
                    this.dev_preview
                        .dev_server_presets
                        .first()
                        .map(|p| p.command.clone())
                } else {
                    None
                };
                if this.sync_remote.ssh_discovered_hosts.is_empty() {
                    this.sync_remote.ssh_discovered_hosts = ssh_hosts;
                }
                #[cfg(feature = "codex-harness")]
                if !this.native_ui.codex_engine_installing {
                    this.native_ui.codex_engine_status = codex_engine_status;
                    this.native_ui.codex_engine_probed = true;
                    this.maybe_auto_install_codex_engine(cx);
                }
                cx.notify();
                (first_preset_cmd, wt_template)
            });
            let (first_preset_cmd, wt_template) = probe_apply.unwrap_or((None, String::new()));
            if first_preset_cmd.is_some() || !wt_template.is_empty() {
                let _ = cx.update_window(probe_win, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(cmd) = first_preset_cmd {
                            if let Some(dev) = this.dev_preview.inputs.as_ref() {
                                if dev.dev_server_cmd_input.read(cx).value().trim().is_empty() {
                                    dev.dev_server_cmd_input
                                        .update(cx, |i, cx| i.set_value(cmd, window, cx));
                                }
                            }
                        }
                        if !wt_template.is_empty()
                            && this
                                .ws_ops
                                .wt_setup_script_input
                                .read(cx)
                                .value()
                                .trim()
                                .is_empty()
                        {
                            this.ws_ops
                                .wt_setup_script_input
                                .update(cx, |i, cx| i.set_value(wt_template, window, cx));
                        }
                    });
                });
            }
        })
        .detach();
    }

    pub(super) fn spawn_post_init_background_jobs(&self, cx: &mut Context<Self>) {
        drop(crate::shared_desktop_runtime().spawn(async {
            let _ = cnx_runtime::ensure_bridge_runtime().await;
        }));
        let native_probe = cx
            .background_executor()
            .spawn(async move { cnx_runtime::detect_browser_native_debug_support() });
        cx.spawn(async move |this, cx| {
            let info = native_probe.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.browser_native_debug = Some(info);
                cx.notify();
            });
        })
        .detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let alive = this
                .update(cx, |this, cx| {
                    let status = cnx_runtime::browser_bridge_status();
                    let changed = this.sync_remote.browser_bridge_status.as_ref() != Some(&status);
                    this.sync_remote.browser_bridge_status = Some(status);
                    if changed {
                        cx.notify();
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();
        let has_default_update_repo = !self.preferences.update_repo.trim().is_empty()
            || !cnx_runtime::AppIdentity::github_repo().trim().is_empty();
        if self.preferences.auto_check_updates && has_default_update_repo {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(5))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.check_for_updates_now(cx);
                });
            })
            .detach();
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(60))
                .await;
            let alive = this
                .update(cx, |this, cx| {
                    this.maybe_trigger_idle_app_update(cx);
                })
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();
        let audit_outbox_store = cnx_app::global_deployment_store();
        drop(crate::shared_desktop_runtime().spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                if !audit_outbox_store.is_managed() {
                    continue;
                }
                if audit_outbox_store.current_audit_outbox().pending_count() == 0 {
                    continue;
                }
                match audit_outbox_store.flush_audit().await {
                    Ok(uploaded) if uploaded > 0 => {
                        tracing::info!("Uploaded {uploaded} signed audit outbox events");
                    }
                    Ok(_) => {}
                    Err(kind) => {
                        tracing::warn!("Audit outbox upload deferred: {kind:?}");
                    }
                }
            }
        }));
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3))
                .await;
            let alive = this
                .update(cx, |this, cx| {
                    this.poll_open_file_preview_disk_changes(cx);
                    this.check_due_quota_auto_resumes(cx);
                })
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();
        #[cfg(feature = "codex-harness")]
        {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1400))
                    .await;
                let prewarm_args = this
                    .read_with(cx, |this, _| {
                        if this.preferences.engine != cnx_runtime::EngineKind::CodexCompatible {
                            return None;
                        }
                        let bin = this.native_ui.codex_engine_status.binary_path.clone()?;
                        let ws = this.active_workspace_dir();
                        let (cfg, _) = this.resolve_basic_model_config()?;
                        let personality = Some(this.preferences.personality);
                        Some((bin, ws, cfg, personality))
                    })
                    .ok()
                    .flatten();
                if let Some((bin, ws, cfg, personality)) = prewarm_args {
                    let _ = crate::shared_desktop_runtime()
                        .spawn(async move {
                            let _ = cnx_runtime::prewarm_codex_app_server_daemon(
                                &bin,
                                &ws,
                                &cfg,
                                personality,
                            )
                            .await;
                        })
                        .await;
                }
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(120))
                        .await;
                    if this.read_with(cx, |_, _| ()).is_err() {
                        break;
                    }
                    let _ = crate::shared_desktop_runtime()
                        .spawn(async {
                            cnx_runtime::evict_unhealthy_warm_codex_daemons().await;
                        })
                        .await;
                }
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            let recovered = cx
                .background_executor()
                .spawn(async { cnx_runtime::reconcile_crashed_workflow_journals() })
                .await;
            if recovered.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let mut attached = 0usize;
                for snap in recovered {
                    let matching_sid = if this
                        .session
                        .messages
                        .iter()
                        .any(|m| m.id == snap.parent_message_id)
                    {
                        Some(this.session.id.clone())
                    } else {
                        this.session_history
                            .iter()
                            .find(|(_, s)| {
                                s.messages.iter().any(|m| m.id == snap.parent_message_id)
                            })
                            .map(|(sid, _)| sid.clone())
                    };
                    if let Some(sid) = matching_sid {
                        this.task_states
                            .entry(sid)
                            .or_default()
                            .update_workflow(snap);
                        attached += 1;
                    }
                }
                if attached > 0 {
                    this.persist_active_session();
                    this.notify_transcript(cx);
                }
            });
        })
        .detach();
        let backfill_store = self.persistence._store.clone();
        let backfill_targets: Vec<(String, i64)> = self
            .session_summaries
            .values()
            .filter(|s| s.message_count > 0)
            .map(|s| (s.id.clone(), s.updated_at))
            .collect();
        if let Some(fts_bg) = self.persistence.fts_index.clone() {
            cx.background_executor()
                .spawn(async move {
                    for (sid, updated_at) in backfill_targets {
                        if fts_bg.is_session_current(&sid, updated_at) {
                            continue;
                        }
                        let loaded = backfill_store
                            .lock()
                            .ok()
                            .and_then(|s| s.load_session(&sid).ok().flatten());
                        if let Some(session) = loaded {
                            let _ = fts_bg.upsert_session(&session);
                            std::thread::sleep(std::time::Duration::from_millis(3));
                        }
                    }
                })
                .detach();
        }
    }
}
