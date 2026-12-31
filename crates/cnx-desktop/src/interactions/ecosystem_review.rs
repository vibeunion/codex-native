use super::*;

impl PiDesktopApp {
    pub fn undo_composer_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(prev) = self.aux_ui.composer_undo_stack.pop() {
            self.aux_ui.restoring_composer_undo = true;
            if prev.trim().is_empty() {
                self.draft_state.drafts.remove(&self.session.id);
            } else {
                self.draft_state
                    .drafts
                    .insert(self.session.id.clone(), prev.clone());
            }
            self.input_state
                .update(cx, |i, cx| i.set_value(prev, window, cx));
            self.aux_ui.restoring_composer_undo = false;
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn refresh_codex_ecosystem(&mut self, cx: &mut Context<Self>) {
        if self.codex_eco.codex_ecosystem_refreshing {
            return;
        }
        self.codex_eco.codex_ecosystem_refreshing = true;
        let ws = self.active_workspace_dir();
        let auto_sync = self.preferences.codex_auto_sync_enabled;
        let rules_enabled = self.preferences.codex_rules_enabled;
        let memories_enabled = self.preferences.codex_memories_enabled;
        let managed_shell_env = self.preferences.managed_shell_env_policy.clone();
        let managed_catalog = self.preferences.managed_model_catalog.clone();
        let plugin_overrides = self.preferences.codex_plugin_overrides.clone();
        let skill_i18n_cache = self.skill_i18n_cache.clone();

        let worker = cx.background_executor().spawn(async move {
            let managed_plugins_dir = cnx_runtime::default_managed_plugins_dir();
            let codex_home = cnx_runtime::codex_config::default_codex_dir();
            let managed_memories_dir = cnx_runtime::default_managed_codex_memories_dir();
            let has_external_codex_dir = codex_home.as_deref().is_some_and(|p| p.is_dir());
            let codex_plugins = Some(cnx_runtime::discover_managed_and_external_codex_plugins(
                managed_plugins_dir.as_deref(),
                codex_home.as_deref(),
                auto_sync,
            ));
            let codex_approval_rules = if rules_enabled && auto_sync {
                cnx_runtime::load_default_codex_approval_rules()
            } else {
                Vec::new()
            };
            let home = cnx_runtime::workspace_context::user_home_dir();
            let custom_prompts = cnx_runtime::custom_prompts::discover_custom_prompts_with_builtins(
                &ws,
                home.as_deref(),
            );
            let (codex_shell_env_policy, codex_shell_env_from_managed) =
                if let Some(ref managed_policy) = managed_shell_env {
                    if !managed_policy.is_default() {
                        (managed_policy.clone(), true)
                    } else if auto_sync {
                        (cnx_runtime::load_default_shell_environment_policy(), false)
                    } else {
                        (cnx_runtime::CodexShellEnvPolicy::default(), false)
                    }
                } else if auto_sync {
                    (cnx_runtime::load_default_shell_environment_policy(), false)
                } else {
                    (cnx_runtime::CodexShellEnvPolicy::default(), false)
                };
            let (codex_model_catalog, codex_model_catalog_from_managed) =
                if !managed_catalog.is_empty() {
                    (managed_catalog, true)
                } else if auto_sync {
                    (cnx_runtime::load_default_model_catalog(), false)
                } else {
                    (Vec::new(), false)
                };
            let codex_memory_overview = if memories_enabled {
                cnx_runtime::inspect_effective_codex_memories(
                    managed_memories_dir.as_deref(),
                    codex_home.as_deref(),
                    auto_sync,
                )
            } else {
                None
            };
            let active_plugin_skills = codex_plugins
                .as_ref()
                .map(|s| s.active_skills(&plugin_overrides))
                .unwrap_or_default();
            let mut skill_registry =
                SkillRegistry::with_workspace_and_plugin_skills(&ws, active_plugin_skills);
            skill_i18n_cache.apply_to_registry(&mut skill_registry);
            let discovered_mcp = if auto_sync {
                Some(cnx_runtime::mcp::discover_all_mcp_servers(&ws, codex_home.as_deref()).servers)
            } else {
                None
            };
            (
                has_external_codex_dir,
                codex_plugins,
                codex_approval_rules,
                custom_prompts,
                codex_shell_env_policy,
                codex_shell_env_from_managed,
                codex_model_catalog,
                codex_model_catalog_from_managed,
                codex_memory_overview,
                skill_registry,
                discovered_mcp,
            )
        });
        cx.spawn(async move |this, cx| {
            let (
                has_external_codex_dir,
                codex_plugins,
                codex_approval_rules,
                custom_prompts,
                codex_shell_env_policy,
                codex_shell_env_from_managed,
                codex_model_catalog,
                codex_model_catalog_from_managed,
                codex_memory_overview,
                skill_registry,
                discovered_mcp,
            ) = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.codex_eco.codex_ecosystem_refreshing = false;
                this.codex_eco.has_external_codex_dir = has_external_codex_dir;
                this.codex_eco.codex_plugins = codex_plugins;
                this.rebuild_manifest_extension_slots();
                this.policy_hooks.codex_approval_rules = codex_approval_rules;
                this.skill_prompt.custom_prompts = custom_prompts;
                this.codex_eco.codex_shell_env_policy = codex_shell_env_policy;
                this.codex_eco.codex_shell_env_from_managed = codex_shell_env_from_managed;
                let context_overrides: Vec<(String, usize)> = codex_model_catalog
                    .iter()
                    .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
                    .collect();
                if !context_overrides.is_empty() {
                    cnx_runtime::compact::register_model_context_windows(&context_overrides);
                }
                this.codex_eco.codex_model_catalog = codex_model_catalog;
                this.codex_eco.codex_model_catalog_from_managed = codex_model_catalog_from_managed;
                this.codex_eco.codex_memory_overview = codex_memory_overview;
                this.skill_registry = skill_registry;

                let mut synced_mcp = 0usize;
                if let Some(servers) = discovered_mcp {
                    for srv in servers {
                        if !this
                            .preferences
                            .mcp_servers
                            .iter()
                            .any(|e| e.id == srv.id || e.name == srv.name)
                        {
                            if srv.enabled {
                                let mgr = this.mcp_manager.clone();
                                let srv_conn = srv.clone();
                                this.runtime.spawn(async move {
                                    let _ = mgr.connect_server(srv_conn).await;
                                });
                            }
                            this.preferences.mcp_servers.push(srv);
                            synced_mcp += 1;
                        }
                    }
                }
                if let Some(ref snap) = this.codex_eco.codex_plugins {
                    for srv in snap.active_mcp_servers_with_user_configs(&this.preferences.codex_plugin_overrides, &this.preferences.plugin_user_configs) {
                        let is_managed_plugin_srv = srv
                            .source
                            .as_deref()
                            .and_then(|s| s.strip_prefix("codex_plugin:"))
                            .is_some_and(|pid| {
                                snap.plugins.iter().any(|p| {
                                    p.id == pid
                                        && p.source
                                            == cnx_runtime::CodexPluginSource::ManagedLocal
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
                        } else if is_managed_plugin_srv || this.preferences.codex_auto_sync_enabled
                        {
                            if srv.enabled {
                                let mgr = this.mcp_manager.clone();
                                let srv_conn = srv.clone();
                                this.runtime.spawn(async move {
                                    let _ = mgr.connect_server(srv_conn).await;
                                });
                            }
                            this.preferences.mcp_servers.push(srv);
                            synced_mcp += 1;
                        }
                    }
                }
                let plugin_count = this.codex_eco.codex_plugins.as_ref().map(|s| s.plugins.len()).unwrap_or(0);
                let rules_count = this.policy_hooks.codex_approval_rules.len();
                this.codex_eco.codex_plugin_notice = if this.language == Language::Chinese {
                    format!("已刷新 Codex 生态：{plugin_count} 个插件，{rules_count} 条外部规则，新增 {synced_mcp} 个 MCP")
                } else {
                    format!("Refreshed Codex ecosystem: {plugin_count} plugin(s), {rules_count} external rule(s), {synced_mcp} new MCP")
                };
                this.persist_active_session();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_codex_auto_sync(&mut self, cx: &mut Context<Self>) {
        self.preferences.codex_auto_sync_enabled = !self.preferences.codex_auto_sync_enabled;
        self.refresh_codex_ecosystem(cx);
    }

    pub fn toggle_codex_rules(&mut self, cx: &mut Context<Self>) {
        self.preferences.codex_rules_enabled = !self.preferences.codex_rules_enabled;
        self.policy_hooks.codex_approval_rules =
            if self.preferences.codex_rules_enabled && self.preferences.codex_auto_sync_enabled {
                cnx_runtime::load_default_codex_approval_rules()
            } else {
                Vec::new()
            };
        self.persist_active_session();
        cx.notify();
    }

    pub fn simulate_codex_rule_action(&mut self, cx: &mut Context<Self>) {
        let Some(ph) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let cmd = ph.rule_sim_input.read(cx).value().trim().to_string();
        if cmd.is_empty() {
            self.policy_hooks.rule_sim_result = self
                .tr("请输入要测试的命令前缀", "Enter a command to simulate")
                .into();
            cx.notify();
            return;
        }
        let mut all_rules = Vec::new();
        if let Some(home) = cnx_runtime::codex_config::default_codex_dir() {
            all_rules.extend(cnx_runtime::codex_rules::load_codex_prefix_rules(&home));
        }
        all_rules.extend(cnx_runtime::codex_rules::load_codex_prefix_rules(
            &self.active_workspace_dir().join(".codex"),
        ));
        match cnx_runtime::codex_rules::evaluate_command_against_rules(&cmd, &all_rules) {
            Some(hit) => {
                let dec = match hit.decision {
                    cnx_runtime::codex_rules::CodexRuleDecision::Allow => "ALLOW",
                    cnx_runtime::codex_rules::CodexRuleDecision::Prompt => "PROMPT",
                    cnx_runtime::codex_rules::CodexRuleDecision::Forbidden => "FORBIDDEN",
                };
                let pat = hit.matched_pattern.join(" ");
                let src = hit.source_file.as_deref().unwrap_or("rules");
                let note = hit
                    .justification
                    .map(|j| format!(" — {j}"))
                    .unwrap_or_default();
                self.policy_hooks.rule_sim_result =
                    format!("[{dec}] matched `{pat}` ({src}){note}");
            }
            None => {
                self.policy_hooks.rule_sim_result = self
                    .tr(
                        "[未命中 .rules] 将由默认沙箱与审批策略决定",
                        "[No .rules match] Falls back to active sandbox/approval policy",
                    )
                    .into();
            }
        }
        cx.notify();
    }

    pub fn cycle_rule_add_decision(&mut self, cx: &mut Context<Self>) {
        use cnx_runtime::codex_rules::CodexRuleDecision;
        self.policy_hooks.rule_add_decision = match self.policy_hooks.rule_add_decision {
            CodexRuleDecision::Allow => CodexRuleDecision::Prompt,
            CodexRuleDecision::Prompt => CodexRuleDecision::Forbidden,
            CodexRuleDecision::Forbidden => CodexRuleDecision::Allow,
        };
        cx.notify();
    }

    pub fn add_managed_codex_rule_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_policy_hooks_inputs(window, cx);
        let Some(ph) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let raw = ph
            .rule_add_pattern_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let tokens: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
        if tokens.is_empty() {
            self.policy_hooks.rule_sim_result = self
                .tr(
                    "请输入命令前缀（如 `cargo test`）",
                    "Enter command prefix tokens (e.g. `cargo test`)",
                )
                .into();
            cx.notify();
            return;
        }
        let rules_dir = cnx_runtime::codex_config::default_codex_dir()
            .unwrap_or_else(|| self.active_workspace_dir().join(".codex"))
            .join("rules");
        match cnx_runtime::codex_rules::append_managed_prefix_rule(
            &rules_dir,
            &tokens,
            self.policy_hooks.rule_add_decision,
            None,
        ) {
            Ok(path) => {
                if let Some(ph) = self.policy_hooks.inputs.as_ref() {
                    ph.rule_add_pattern_input
                        .update(cx, |i, cx| i.clean(window, cx));
                }
                if self.preferences.codex_rules_enabled && self.preferences.codex_auto_sync_enabled
                {
                    self.policy_hooks.codex_approval_rules =
                        cnx_runtime::load_default_codex_approval_rules();
                }
                self.policy_hooks.rule_sim_result = format!("Saved rule to {}", path.display());
            }
            Err(err) => {
                self.policy_hooks.rule_sim_result = format!("Rule save error: {err}");
            }
        }
        cx.notify();
    }

    pub fn toggle_codex_memories(&mut self, cx: &mut Context<Self>) {
        self.preferences.codex_memories_enabled = !self.preferences.codex_memories_enabled;
        if !self.preferences.codex_memories_enabled {
            self.codex_eco.codex_memory_overview = None;
            self.persist_active_session();
            cx.notify();
            return;
        }
        let auto_sync = self.preferences.codex_auto_sync_enabled;
        self.persist_active_session();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let overview = cx
                .background_executor()
                .spawn(async move {
                    let managed_memories_dir = cnx_runtime::default_managed_codex_memories_dir();
                    let codex_home = cnx_runtime::codex_config::default_codex_dir();
                    cnx_runtime::inspect_effective_codex_memories(
                        managed_memories_dir.as_deref(),
                        codex_home.as_deref(),
                        auto_sync,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.preferences.codex_memories_enabled {
                    this.codex_eco.codex_memory_overview = overview;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn import_codex_automations_from(&mut self, codex_home: &std::path::Path) -> usize {
        let discovered = cnx_runtime::discover_codex_automations(codex_home);
        let now = desktop_state::now();
        let mut added = 0usize;
        for job in discovered {
            let import_id = format!("codex-auto-{}", job.id);
            if self
                .auto_state
                .automations
                .iter()
                .any(|existing| existing.id == import_id || existing.name == job.name)
            {
                continue;
            }
            let schedule_kind = match job.schedule_kind.as_str() {
                "daily" => desktop_state::AutomationScheduleKind::Daily,
                "weekly" => desktop_state::AutomationScheduleKind::Weekly,
                "cron" => desktop_state::AutomationScheduleKind::Cron,
                _ => desktop_state::AutomationScheduleKind::Interval,
            };
            let mut full_prompt = job.prompt.clone();
            if job.cwds.len() > 1 {
                full_prompt = format!(
                    "[Additional target workspaces: {}]\n\n{}",
                    job.cwds[1..].join(", "),
                    full_prompt
                );
            }
            let codex_memory_path = job
                .source_path
                .parent()
                .map(|dir| dir.join("memory.md").to_string_lossy().into_owned());
            let mut imported = desktop_state::Automation {
                id: import_id,
                name: job.name,
                prompt: full_prompt,
                minutes: job.interval_minutes.max(1),
                enabled: job.enabled,
                next_run: 0,
                schedule_kind,
                cron_expr: job.cron_expr,
                use_worktree: true,
                last_run_at: None,
                last_status: Some(format!("Imported from Codex ({})", job.status)),
                workspace_dir: job.cwds.first().cloned(),
                model: job.model,
                reasoning_effort: job.reasoning_effort,
                memory_note: job.memory_markdown.unwrap_or_default(),
                codex_memory_path,
                ..Default::default()
            };
            imported.next_run = imported.next_run_after(now);
            self.auto_state.automations.push(imported);
            added += 1;
        }
        added
    }

    pub fn import_codex_automations(&mut self, cx: &mut Context<Self>) {
        let Some(codex_home) = cnx_runtime::codex_config::default_codex_dir() else {
            let msg = self
                .tr(
                    "~/.codex/automations 中未发现可导入的自动化任务",
                    "No automations found in ~/.codex/automations",
                )
                .to_string();
            self.auto_state.automation_gh_notice = msg.clone();
            self.codex_eco.codex_plugin_notice = msg;
            cx.notify();
            return;
        };
        let discovered = cnx_runtime::discover_codex_automations(&codex_home);
        if discovered.is_empty() {
            let msg = self
                .tr(
                    "~/.codex/automations 中未发现可导入的自动化任务",
                    "No automations found in ~/.codex/automations",
                )
                .to_string();
            self.auto_state.automation_gh_notice = msg.clone();
            self.codex_eco.codex_plugin_notice = msg;
            cx.notify();
            return;
        }
        let added = self.import_codex_automations_from(&codex_home);
        let notice = if self.language == Language::Chinese {
            format!("已从 ~/.codex/automations 导入 {added} 个自动化任务")
        } else {
            format!("Imported {added} automation(s) from ~/.codex/automations")
        };
        self.auto_state.automation_gh_notice = notice.clone();
        self.codex_eco.codex_plugin_notice = notice;
        self.persist_active_session();
        cx.notify();
    }

    pub fn migrate_codex_ecosystem_from(
        &mut self,
        codex_home: PathBuf,
        cx: &mut Context<Self>,
    ) -> String {
        if !codex_home.is_dir() {
            return String::new();
        }
        let mut plugins_migrated = 0usize;
        if let Some(managed_plugins_dir) = cnx_runtime::default_managed_plugins_dir() {
            if let Ok(rep) = cnx_runtime::migrate_codex_plugins_to_managed(
                &codex_home,
                &managed_plugins_dir,
                None,
            ) {
                plugins_migrated = rep.migrated_plugins;
            }
        }

        let imported_rules = cnx_runtime::import_codex_approval_rules(&codex_home);
        let rules_added = cnx_runtime::merge_codex_approval_rules(
            &mut self.policy_hooks.approval_rules,
            imported_rules,
        );

        let mut mem_copied = false;
        if let Some(managed_memories_dir) = cnx_runtime::default_managed_codex_memories_dir() {
            if let Ok(rep) =
                cnx_runtime::snapshot_codex_memories_to_managed(&codex_home, &managed_memories_dir)
            {
                if rep.copied_markdown_files > 0 || rep.copied_sqlite_dbs > 0 {
                    mem_copied = true;
                }
                if let Some(summary_text) = rep.summary_excerpt {
                    let item = cnx_runtime::MemoryItem {
                        id: "codex-imported-summary".into(),
                        scope: cnx_runtime::MemoryScope::Global,
                        workspace_key: None,
                        title: "Imported Codex Memory Summary".into(),
                        content: summary_text,
                        pinned: false,
                        updated_at: desktop_state::now(),
                    };
                    if let Some(existing) = self
                        .sync_remote
                        .local_memories
                        .iter_mut()
                        .find(|m| m.id == "codex-imported-summary")
                    {
                        *existing = item;
                    } else {
                        self.sync_remote.local_memories.push(item);
                    }
                    let _ = cnx_runtime::save_memories(
                        &cnx_runtime::default_memory_store_path(),
                        &self.sync_remote.local_memories,
                    );
                }
            }
        }

        let home = cnx_runtime::workspace_context::user_home_dir();
        let skills_copied = cnx_runtime::skills::default_managed_user_skills_dir(home.as_deref())
            .and_then(|dst| {
                cnx_runtime::skills::migrate_codex_skills_to_managed(&codex_home, &dst).ok()
            })
            .unwrap_or(0);
        let prompts_copied = cnx_runtime::custom_prompts::default_user_prompts_dir(home.as_deref())
            .and_then(|dst| {
                cnx_runtime::custom_prompts::migrate_codex_prompts_to_managed(&codex_home, &dst)
                    .ok()
            })
            .unwrap_or(0);

        let shell_env = cnx_runtime::load_shell_environment_policy(&codex_home);
        if !shell_env.is_default() {
            self.preferences.managed_shell_env_policy = Some(shell_env);
        }
        let catalog = cnx_runtime::load_model_catalog(&codex_home);
        if !catalog.is_empty() {
            self.preferences.managed_model_catalog = catalog;
        }
        let autos_added = self.import_codex_automations_from(&codex_home);

        self.refresh_codex_ecosystem(cx);
        let msg = if self.language == Language::Chinese {
            format!(
                "已托管到本地：{plugins_migrated} 个插件 · {rules_added} 条 Rules · {skills_copied} 个 Skills · {prompts_copied} 个 Prompts · {autos_added} 个自动化{}（可安全卸载 Codex Desktop）",
                if mem_copied { " · 记忆快照" } else { "" }
            )
        } else {
            format!(
                "Migrated locally: {plugins_migrated} plugin(s), {rules_added} rule(s), {skills_copied} skill(s), {prompts_copied} prompt(s), {autos_added} automation(s){} (safe to uninstall Codex Desktop)",
                if mem_copied { ", memory snapshot" } else { "" }
            )
        };
        self.codex_eco.codex_plugin_notice = msg.clone();
        self.persist_active_session();
        cx.notify();
        msg
    }

    pub fn migrate_all_codex_ecosystem_to_local(&mut self, cx: &mut Context<Self>) {
        let Some(codex_home) =
            cnx_runtime::codex_config::default_codex_dir().filter(|p| p.is_dir())
        else {
            self.codex_eco.codex_plugin_notice = self
                .tr(
                    "未检测到本机 ~/.codex 目录，当前已全部使用本地托管存储",
                    "No local ~/.codex directory found; already running fully self-managed",
                )
                .into();
            cx.notify();
            return;
        };
        self.migrate_codex_ecosystem_from(codex_home, cx);
    }

    pub fn migrate_single_codex_plugin_to_local(
        &mut self,
        plugin_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(codex_home) = cnx_runtime::codex_config::default_codex_dir() else {
            self.codex_eco.codex_plugin_notice =
                self.tr("未找到 ~/.codex 目录", "~/.codex not found").into();
            cx.notify();
            return;
        };
        let Some(managed_plugins_dir) = cnx_runtime::default_managed_plugins_dir() else {
            return;
        };
        let ids = [plugin_id.to_string()];
        match cnx_runtime::migrate_codex_plugins_to_managed(
            &codex_home,
            &managed_plugins_dir,
            Some(&ids),
        ) {
            Ok(rep) => {
                self.refresh_codex_ecosystem(cx);
                self.codex_eco.codex_plugin_notice = if self.language == Language::Chinese {
                    format!(
                        "已将插件 {} 复制到本地托管目录（{} 个插件）",
                        plugin_id, rep.migrated_plugins
                    )
                } else {
                    format!(
                        "Copied plugin {} to local managed storage ({} plugin)",
                        plugin_id, rep.migrated_plugins
                    )
                };
            }
            Err(err) => {
                self.codex_eco.codex_plugin_notice = format!("Migration failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub fn toggle_codex_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let Some(snap) = self.codex_eco.codex_plugins.clone() else {
            return;
        };
        let Some(plugin) = snap.plugins.iter().find(|p| p.id == plugin_id).cloned() else {
            return;
        };
        if matches!(
            plugin.compatibility,
            cnx_runtime::CodexPluginCompatibility::HostPrivateReplaced { .. }
        ) {
            self.codex_eco.codex_plugin_notice = self
                .tr(
                    "该插件依赖 ChatGPT 私有宿主，已由原生能力自动替代",
                    "This plugin relies on private ChatGPT host pipes and is replaced by native capabilities",
                )
                .into();
            cx.notify();
            return;
        }
        let currently_enabled =
            snap.is_plugin_effectively_enabled(&plugin, &self.preferences.codex_plugin_overrides);
        let next_enabled = !currently_enabled;
        self.preferences
            .codex_plugin_overrides
            .insert(plugin_id.to_string(), next_enabled);
        self.invalidate_subagent_profiles_cache();
        if plugin.source == cnx_runtime::CodexPluginSource::ManagedLocal {
            if let Some(managed_dir) = cnx_runtime::default_managed_plugins_dir() {
                let _ =
                    cnx_runtime::set_managed_plugin_enabled(&managed_dir, plugin_id, next_enabled);
            }
        }

        if next_enabled {
            for srv in &plugin.mcp_servers {
                if let Some(existing) = self
                    .preferences
                    .mcp_servers
                    .iter_mut()
                    .find(|e| e.id == srv.id || e.name == srv.name)
                {
                    existing.enabled = srv.enabled;
                } else {
                    self.preferences.mcp_servers.push(srv.clone());
                }
                if srv.enabled {
                    let mgr = self.mcp_manager.clone();
                    let cfg = srv.clone();
                    self.runtime.spawn(async move {
                        let _ = mgr.connect_server(cfg).await;
                    });
                }
            }
        } else {
            for srv in &plugin.mcp_servers {
                self.mcp_manager.disconnect_server(&srv.id);
                if let Some(existing) = self
                    .preferences
                    .mcp_servers
                    .iter_mut()
                    .find(|e| e.id == srv.id)
                {
                    existing.enabled = false;
                }
            }
        }

        self.rebuild_skill_registry();
        self.persist_active_session();
        cx.notify();
    }

    pub fn sync_codex_marketplace(&mut self, mp_name: &str, cx: &mut Context<Self>) {
        let Some(snap) = &self.codex_eco.codex_plugins else {
            return;
        };
        let Some(mp) = snap
            .marketplaces
            .iter()
            .find(|m| m.name == mp_name)
            .cloned()
        else {
            return;
        };
        let Some(managed_plugins_dir) = cnx_runtime::default_managed_plugins_dir() else {
            return;
        };
        let proxy = self.preferences.proxy.clone();
        self.codex_eco.codex_plugin_busy = true;
        self.codex_eco.codex_plugin_notice = if self.language == Language::Chinese {
            format!("正在同步插件源 {}...", mp.name)
        } else {
            format!("Syncing marketplace {}...", mp.name)
        };
        cx.notify();

        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::sync_git_marketplace_to_managed(&managed_plugins_dir, &mp, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.codex_eco.codex_plugin_busy = false;
                match res {
                    Ok(Ok(outcome)) => {
                        this.refresh_codex_ecosystem(cx);
                        this.codex_eco.codex_plugin_notice = if this.language == Language::Chinese {
                            format!(
                                "已同步插件源 {}：更新 {} 个插件",
                                outcome.marketplace_name,
                                outcome.installed_plugins.len()
                            )
                        } else {
                            format!(
                                "Synced marketplace {}: {} plugin(s)",
                                outcome.marketplace_name,
                                outcome.installed_plugins.len()
                            )
                        };
                    }
                    Ok(Err(err)) => {
                        this.codex_eco.codex_plugin_notice = format!("Sync failed: {err:#}");
                    }
                    Err(err) => {
                        this.codex_eco.codex_plugin_notice = format!("Sync task failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn install_codex_marketplace_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = self
            .codex_eco
            .codex_marketplace_url_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if url.is_empty() {
            return;
        }
        let Some(managed_plugins_dir) = cnx_runtime::default_managed_plugins_dir() else {
            self.codex_eco.codex_plugin_notice = self
                .tr(
                    "无法定位本地托管插件目录",
                    "Could not locate managed plugins directory",
                )
                .into();
            cx.notify();
            return;
        };
        let proxy = self.preferences.proxy.clone();
        self.codex_eco.codex_plugin_busy = true;
        self.codex_eco.codex_plugin_notice = self
            .tr(
                "正在克隆安装插件源到本地托管目录...",
                "Cloning marketplace to local managed storage...",
            )
            .into();
        cx.notify();

        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::install_marketplace_from_url_to_managed(
                &managed_plugins_dir,
                None,
                &url,
                None,
                &proxy,
            )
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.codex_eco.codex_plugin_busy = false;
                    match res {
                        Ok(Ok(outcome)) => {
                            this.codex_eco
                                .codex_marketplace_url_input
                                .update(cx, |i, cx| i.clean(window, cx));
                            this.refresh_codex_ecosystem(cx);
                            this.codex_eco.codex_plugin_notice =
                                if this.language == Language::Chinese {
                                    format!(
                                        "已安装插件源 {}（{} 个插件）",
                                        outcome.marketplace_name,
                                        outcome.installed_plugins.len()
                                    )
                                } else {
                                    format!(
                                        "Installed marketplace {} ({} plugin(s))",
                                        outcome.marketplace_name,
                                        outcome.installed_plugins.len()
                                    )
                                };
                        }
                        Ok(Err(err)) => {
                            this.codex_eco.codex_plugin_notice =
                                format!("Install failed: {err:#}{}", this.gh_proxy_recovery_hint());
                        }
                        Err(err) => {
                            this.codex_eco.codex_plugin_notice =
                                format!("Install task failed: {err}");
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn install_codex_local_plugins_from_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(managed_plugins_dir) = cnx_runtime::default_managed_plugins_dir() else {
            self.codex_eco.codex_plugin_notice = self
                .tr(
                    "无法定位本地托管插件目录",
                    "Could not locate managed plugins directory",
                )
                .into();
            cx.notify();
            return;
        };
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                self.tr(
                    "选择本地 Codex 插件目录",
                    "Select local Codex plugin folder",
                )
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let picked = receiver.await;
            let dir = match picked {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let Some(dir) = dir else {
                return;
            };
            let _ = this.update_in(cx, |this, _, cx| {
                this.codex_eco.codex_plugin_busy = true;
                this.codex_eco.codex_plugin_notice = this
                    .tr(
                        "正在从本地目录离线导入插件...",
                        "Importing plugins from local folder...",
                    )
                    .into();
                cx.notify();
            });
            let res = cx
                .background_executor()
                .spawn(async move {
                    cnx_runtime::install_local_plugins_to_managed(&managed_plugins_dir, None, &dir)
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.codex_eco.codex_plugin_busy = false;
                match res {
                    Ok(outcome) => {
                        this.refresh_codex_ecosystem(cx);
                        this.codex_eco.codex_plugin_notice = if this.language == Language::Chinese {
                            format!(
                                "已离线导入插件源 {}（{} 个插件）",
                                outcome.marketplace_name,
                                outcome.installed_plugins.len()
                            )
                        } else {
                            format!(
                                "Imported local marketplace {} ({} plugin(s))",
                                outcome.marketplace_name,
                                outcome.installed_plugins.len()
                            )
                        };
                    }
                    Err(err) => {
                        this.codex_eco.codex_plugin_notice =
                            format!("Local import failed: {err:#}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn start_mcp_oauth_login(&mut self, server_id: &str, cx: &mut Context<Self>) {
        let Some(cfg) = self
            .preferences
            .mcp_servers
            .iter()
            .find(|s| s.id == server_id)
            .cloned()
        else {
            return;
        };
        let oauth_cfg = cfg.oauth.clone().unwrap_or_default();
        let sid = cfg.id.clone();
        let url = cfg.url.clone();
        self.mcp_ui.mcp_notice = if self.language == Language::Chinese {
            format!("正在为 {} 启动 OAuth 登录...", cfg.name)
        } else {
            format!("Starting OAuth login for {}...", cfg.name)
        };
        cx.notify();

        let worker = self.runtime.spawn(async move {
            let (auth_url, flow) =
                cnx_runtime::mcp::oauth::begin_mcp_oauth(&sid, &url, &oauth_cfg).await?;
            let _ = crate::open_external::open_external_url(auth_url.as_str());
            let token = cnx_runtime::mcp::oauth::wait_for_callback_and_exchange(flow).await?;
            cnx_runtime::mcp::oauth::save_mcp_oauth_token(&sid, &token)?;
            Ok::<_, anyhow::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.mcp_ui.mcp_notice = if this.language == Language::Chinese {
                            format!("{} OAuth 登录成功，正在重连...", cfg.name)
                        } else {
                            format!("{} OAuth login succeeded, reconnecting...", cfg.name)
                        };
                        this.mount_mcp_preset(cfg.clone(), cx);
                    }
                    Ok(Err(err)) => {
                        this.mcp_ui.mcp_notice = format!("OAuth failed: {err:#}");
                    }
                    Err(err) => {
                        this.mcp_ui.mcp_notice = format!("OAuth task failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_use_local_memories(&mut self, cx: &mut Context<Self>) {
        self.preferences.use_local_memories = !self.preferences.use_local_memories;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn toggle_generate_local_memories(&mut self, cx: &mut Context<Self>) {
        self.preferences.generate_local_memories = !self.preferences.generate_local_memories;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn toggle_memory_scope_workspace(&mut self, cx: &mut Context<Self>) {
        self.sync_remote.memory_scope_workspace = !self.sync_remote.memory_scope_workspace;
        cx.notify();
    }

    pub(crate) fn add_local_memory_from_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_sync_remote_inputs(window, cx);
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let title = sr.memory_title_input.read(cx).value().trim().to_string();
        let content = sr.memory_content_input.read(cx).value().trim().to_string();
        if title.is_empty() || content.is_empty() {
            self.sync_remote.memory_notice = self
                .tr("请填写标题和记忆内容", "Enter both title and content")
                .into();
            cx.notify();
            return;
        }
        let now = desktop_state::now();
        let (scope, workspace_key) = if self.sync_remote.memory_scope_workspace {
            (
                cnx_runtime::MemoryScope::Workspace,
                Some(self.active_workspace_dir().to_string_lossy().to_string()),
            )
        } else {
            (cnx_runtime::MemoryScope::Global, None)
        };
        let item = cnx_runtime::MemoryItem {
            id: format!("mem-{now}"),
            scope,
            workspace_key,
            title,
            content,
            pinned: false,
            updated_at: now,
        };
        cnx_runtime::merge_memories(&mut self.sync_remote.local_memories, vec![item]);
        let _ = cnx_runtime::save_memories(
            &cnx_runtime::default_memory_store_path(),
            &self.sync_remote.local_memories,
        );
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            let (t_in, c_in) = (
                sr.memory_title_input.clone(),
                sr.memory_content_input.clone(),
            );
            t_in.update(cx, |i, cx| i.clean(window, cx));
            c_in.update(cx, |i, cx| i.clean(window, cx));
        }
        self.sync_remote.memory_notice = self.tr("已保存本地记忆", "Local memory saved").into();
        cx.notify();
    }

    pub(crate) fn delete_local_memory(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.sync_remote.local_memories.len();
        self.sync_remote.local_memories.retain(|m| m.id != id);
        if self.sync_remote.memory_editing_id.as_deref() == Some(id) {
            self.sync_remote.memory_editing_id = None;
        }
        if self.sync_remote.local_memories.len() != before {
            let _ = cnx_runtime::save_memories(
                &cnx_runtime::default_memory_store_path(),
                &self.sync_remote.local_memories,
            );
            self.sync_remote.memory_notice = self.tr("已删除记忆", "Memory deleted").into();
            cx.notify();
        }
    }

    pub(crate) fn toggle_local_memory_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(pinned) =
            cnx_runtime::local_memory::toggle_memory_pin(&mut self.sync_remote.local_memories, id)
        {
            let _ = cnx_runtime::save_memories(
                &cnx_runtime::default_memory_store_path(),
                &self.sync_remote.local_memories,
            );
            self.sync_remote.memory_notice = if pinned {
                self.tr(
                    "已置顶记忆（优先注入提示词）",
                    "Memory pinned (priority injection)",
                )
                .into()
            } else {
                self.tr("已取消置顶", "Unpinned memory").into()
            };
            cx.notify();
        }
    }

    pub(crate) fn toggle_local_memory_scope(&mut self, id: &str, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir().to_string_lossy().to_string();
        if let Some(scope) = cnx_runtime::local_memory::toggle_memory_scope(
            &mut self.sync_remote.local_memories,
            id,
            &ws,
        ) {
            let _ = cnx_runtime::save_memories(
                &cnx_runtime::default_memory_store_path(),
                &self.sync_remote.local_memories,
            );
            self.sync_remote.memory_notice = match scope {
                cnx_runtime::MemoryScope::Global => self
                    .tr("已切换为全局记忆", "Moved memory to Global scope")
                    .into(),
                cnx_runtime::MemoryScope::Workspace => self
                    .tr("已切换为工作区记忆", "Moved memory to Workspace scope")
                    .into(),
            };
            cx.notify();
        }
    }

    pub(crate) fn start_edit_local_memory(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self
            .sync_remote
            .local_memories
            .iter()
            .find(|m| m.id == id)
            .cloned()
        else {
            return;
        };
        self.ensure_sync_remote_inputs(window, cx);
        self.sync_remote.memory_editing_id = Some(item.id);
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            let (t_in, c_in) = (
                sr.memory_edit_title_input.clone(),
                sr.memory_edit_content_input.clone(),
            );
            t_in.update(cx, |i, cx| i.set_value(item.title, window, cx));
            c_in.update(cx, |i, cx| i.set_value(item.content, window, cx));
        }
        cx.notify();
    }

    pub(crate) fn save_edit_local_memory(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.sync_remote.memory_editing_id.clone() else {
            return;
        };
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let title = sr.memory_edit_title_input.read(cx).value().to_string();
        let content = sr.memory_edit_content_input.read(cx).value().to_string();
        if cnx_runtime::local_memory::update_memory_item(
            &mut self.sync_remote.local_memories,
            &id,
            &title,
            &content,
        ) {
            let _ = cnx_runtime::save_memories(
                &cnx_runtime::default_memory_store_path(),
                &self.sync_remote.local_memories,
            );
            self.sync_remote.memory_editing_id = None;
            self.sync_remote.memory_notice =
                self.tr("已更新记忆内容", "Updated memory item").into();
        }
        cx.notify();
    }

    pub(crate) fn cancel_edit_local_memory(&mut self, cx: &mut Context<Self>) {
        self.sync_remote.memory_editing_id = None;
        cx.notify();
    }

    pub(crate) fn distill_active_session_memories(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir().to_string_lossy().to_string();
        let incoming = cnx_runtime::distill_session_memories(&self.session, &ws);
        let added = cnx_runtime::merge_memories(&mut self.sync_remote.local_memories, incoming);
        if added > 0 {
            let _ = cnx_runtime::save_memories(
                &cnx_runtime::default_memory_store_path(),
                &self.sync_remote.local_memories,
            );
        }
        self.sync_remote.memory_notice = if self.language == Language::Chinese {
            format!("已从当前会话提炼 {added} 条记忆")
        } else {
            format!("Distilled {added} memory item(s) from active session")
        };
        cx.notify();
    }

    pub(crate) fn consolidate_session_memories_llm_action(
        &mut self,
        session_id: &str,
        silent_background: bool,
        cx: &mut Context<Self>,
    ) {
        if self.sync_remote.memory_consolidating {
            return;
        }
        let Some(target_session) = self.session_ref(session_id).cloned() else {
            return;
        };
        let ws_key = self.session_workspace_dir(session_id).display().to_string();
        let target_cfg = self
            .resolve_routed_model_target(&self.preferences.model_routing.summary_model)
            .or_else(|| self.resolve_basic_model_config())
            .filter(|(cfg, _)| {
                !cfg.api_key
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
            });
        let Some((cfg, headers)) = target_cfg else {
            if !silent_background {
                self.distill_active_session_memories(cx);
            }
            return;
        };
        self.sync_remote.memory_consolidating = true;
        if !silent_background {
            let msg = self
                .tr(
                    "正在运行双阶段 LLM 语义记忆归并（Phase 1 提炼 + Phase 2 冲突合并）...",
                    "Running 2-phase LLM semantic memory consolidation...",
                )
                .to_string();
            self.sync_remote.memory_notice = msg.clone();
            self.status_message = msg;
            cx.notify();
        }
        let memories_root = cnx_runtime::default_consolidated_memories_root();
        let store_path = cnx_runtime::default_memory_store_path();
        let worker = self.runtime.spawn(async move {
            let client = cnx_runtime::LlmClient::new().with_extra_headers(headers);
            cnx_runtime::consolidate_session_memories_with_llm(
                &client,
                &cfg,
                &target_session,
                &ws_key,
                &store_path,
                &memories_root,
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.memory_consolidating = false;
                match res {
                    Ok(Ok((updated_memories, rep))) => {
                        this.sync_remote.local_memories = updated_memories;
                        let summary = if this.language == Language::Chinese {
                            format!(
                                "已完成双阶段记忆归并：新增/更新 {} 条，淘汰冲突旧记忆 {} 条（已写入 MEMORY.md 与 rollout_summaries/）",
                                rep.added_or_updated, rep.superseded_removed
                            )
                        } else {
                            format!(
                                "2-phase memory consolidation complete: {} upserted, {} superseded (wrote MEMORY.md & rollout_summaries/)",
                                rep.added_or_updated, rep.superseded_removed
                            )
                        };
                        this.sync_remote.memory_notice = summary.clone();
                        if !silent_background {
                            this.status_message = summary;
                        }
                    }
                    Ok(Err(err)) if !silent_background => {
                        this.sync_remote.memory_notice = format!("LLM consolidate failed: {err:#}");
                    }
                    Err(err) if !silent_background => {
                        this.sync_remote.memory_notice = format!("Consolidate task error: {err}");
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn set_thread_only_model_override(
        &mut self,
        model_id: &str,
        provider_key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let clean = model_id.trim();
        if clean.is_empty() {
            return;
        }
        self.session.model = Some(clean.to_string());
        if let Some(pk) = provider_key.filter(|k| !k.trim().is_empty()) {
            self.session.model_provider = Some(pk);
        }
        self.persist_active_session();
        self.status_message = if self.language == Language::Chinese {
            format!("已设置仅本会话试用模型：{clean}（全局默认模型保持不变）")
        } else {
            format!("Trying `{clean}` in this thread only (saved default unchanged)")
        };
        cx.notify();
    }

    pub(crate) fn clear_thread_only_model_override(&mut self, cx: &mut Context<Self>) {
        let active_key = self
            .provider_ui
            .provider_registry
            .active_model()
            .map(|m| m.key.clone());
        self.sync_active_session_to_global_model(active_key);
        self.persist_active_session();
        self.status_message = if self.language == Language::Chinese {
            format!(
                "已清除本会话临时模型覆盖，恢复默认 `{}`",
                self.model_identifier
            )
        } else {
            format!(
                "Cleared thread model override; restored default `{}`",
                self.model_identifier
            )
        };
        cx.notify();
    }

    pub(crate) fn export_workspace_memory_md_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let count = self.sync_remote.local_memories.len();
        let is_zh = self.language == Language::Chinese;
        match cnx_runtime::export_workspace_memory_md(&ws, &self.sync_remote.local_memories) {
            Ok(path) => {
                self.sync_remote.memory_notice = if count == 0 {
                    if is_zh {
                        format!("当前没有可导出的记忆 → {}", path.display())
                    } else {
                        format!("No memories to export → {}", path.display())
                    }
                } else if is_zh {
                    format!("已导出 {count} 条记忆 → {}", path.display())
                } else {
                    format!("Exported {count} memories → {}", path.display())
                };
            }
            Err(err) => {
                self.sync_remote.memory_notice = if is_zh {
                    format!("导出失败：{err:#}")
                } else {
                    format!("Export failed: {err:#}")
                };
            }
        }
        cx.notify();
    }

    pub(crate) fn set_personality(
        &mut self,
        personality: cnx_runtime::AgentPersonality,
        cx: &mut Context<Self>,
    ) {
        self.preferences.personality = personality;
        if self.preferences.codex_auto_sync_enabled {
            if let Some(codex_home) = cnx_runtime::codex_config::default_codex_dir() {
                let wire = match personality {
                    cnx_runtime::AgentPersonality::Pragmatic
                    | cnx_runtime::AgentPersonality::Concise => "pragmatic",
                    cnx_runtime::AgentPersonality::Friendly
                    | cnx_runtime::AgentPersonality::Detailed => "friendly",
                    cnx_runtime::AgentPersonality::None => "none",
                };
                let _ = cnx_runtime::codex_config::write_codex_personality(&codex_home, wire);
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn save_personality_note(&mut self, cx: &mut Context<Self>) {
        self.preferences.custom_personality_note = self
            .codex_eco
            .personality_note_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.persist_active_session();
        self.sync_remote.memory_notice = self
            .tr("已保存个性补充指令", "Saved custom personality note")
            .into();
        cx.notify();
    }

    pub(crate) fn scan_local_llm_providers(&mut self, cx: &mut Context<Self>) {
        if self.codex_eco.local_llm_scanning {
            return;
        }
        self.codex_eco.local_llm_scanning = true;
        self.codex_eco.local_llm_notice = self
            .tr(
                "正在扫描本地 LLM 服务...",
                "Scanning local LLM endpoints...",
            )
            .into();
        cx.notify();
        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::discover_local_llm_providers().await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.codex_eco.local_llm_scanning = false;
                match res {
                    Ok(providers) => {
                        let model_count: usize = providers.iter().map(|p| p.models.len()).sum();
                        this.codex_eco.local_llm_notice = if this.language == Language::Chinese {
                            format!(
                                "发现 {} 个本地服务，{} 个模型",
                                providers.len(),
                                model_count
                            )
                        } else {
                            format!(
                                "Discovered {} local endpoint(s) with {} model(s)",
                                providers.len(),
                                model_count
                            )
                        };
                        this.codex_eco.local_llm_providers = providers;
                    }
                    Err(err) => {
                        this.codex_eco.local_llm_notice = format!("Scan failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn activate_local_llm_model(
        &mut self,
        provider: &cnx_runtime::DiscoveredLocalProvider,
        model: &cnx_runtime::DiscoveredLocalModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model_identifier = model.id.clone();
        self.api_base = provider.base_url.clone();
        self.api_key.clear();
        let (ch_id, _) = self.provider_ui.provider_registry.upsert_channel(
            cnx_runtime::provider_registry::ChannelProfile {
                id: String::new(),
                name: format!("{} (Local)", provider.name),
                base_url: provider.base_url.clone(),
                wire_api: cnx_runtime::provider_registry::WireApi::ChatCompletions,
                enabled: true,
                source: cnx_runtime::provider_registry::ChannelSource::Preset,
                created_at: desktop_state::now(),
            },
            &[(model.id.as_str(), model.id.as_str())],
        );
        let key = cnx_runtime::provider_registry::model_key_for(
            &cnx_runtime::provider_registry::ModelSource::Channel { channel_id: ch_id },
            &model.id,
        );
        self.provider_ui
            .provider_registry
            .set_active_model_by_key(&key);
        self.save_provider_registry();
        self.settings_ui.settings_base_input.update(cx, |i, cx| {
            i.set_value(provider.base_url.clone(), window, cx);
        });
        self.settings_ui.settings_model_input.update(cx, |i, cx| {
            i.set_value(model.id.clone(), window, cx);
        });
        self.preferences.api_base = Some(provider.base_url.clone());
        self.preferences.model = model.id.clone();
        self.persist_active_session();
        self.codex_eco.local_llm_notice = if self.language == Language::Chinese {
            format!("已切换到本地模型 {}", model.id)
        } else {
            format!("Switched to local model {}", model.id)
        };
        cx.notify();
    }

    pub(crate) fn toggle_thread_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.aux_ui.thread_find_open = !self.aux_ui.thread_find_open;
        if self.aux_ui.thread_find_open {
            // Unpin tail auto-scroll so active streaming responses never yank viewport away (Codex 26.1123).
            self.scroll_ui.scroll_pinned = false;
            self.scroll_ui
                .transcript_list
                .set_follow_mode(gpui::FollowMode::Normal);
            self.aux_ui.thread_find_cursor = 0;
            let focus = self.aux_ui.thread_find_input.focus_handle(cx);
            window.focus(&focus, cx);
            let matches = self.thread_find_matching_ids_for_active(cx);
            if let Some(first_id) = matches.first().cloned() {
                self.scroll_to_message_id(&first_id, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn handle_numbered_nav_shortcut(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = event.keystroke.modifiers;
        if !(mods.platform || mods.control) || mods.alt || mods.shift {
            return false;
        }
        let digit: usize = match event.keystroke.key.as_str() {
            "1" => 1,
            "2" => 2,
            "3" => 3,
            "4" => 4,
            "5" => 5,
            "6" => 6,
            "7" => 7,
            "8" => 8,
            "9" => 9,
            _ => return false,
        };
        match self.preferences.nav_number_shortcut_target {
            desktop_state::NavNumberShortcutTarget::Disabled => false,
            desktop_state::NavNumberShortcutTarget::Threads => {
                let mut candidates: Vec<(String, i64)> = self
                    .session_history
                    .values()
                    .filter(|s| !s.archived)
                    .map(|s| (s.id.clone(), s.updated_at))
                    .collect();
                if !candidates.iter().any(|(id, _)| id == &self.session.id)
                    && !self.session.archived
                {
                    candidates.push((self.session.id.clone(), self.session.updated_at));
                }
                candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let Some((target_sid, _)) = candidates.get(digit - 1).cloned() else {
                    return false;
                };
                self.settings_ui.show_settings = false;
                self.sidebar.selected_nav = "chat";
                if target_sid != self.session.id {
                    self.activate_conversation(&target_sid, window, cx);
                } else {
                    cx.notify();
                }
                true
            }
            desktop_state::NavNumberShortcutTarget::RightPanelTabs => {
                let tab = match digit {
                    1 => RightPanelTab::Summary,
                    2 => RightPanelTab::Diff,
                    3 => RightPanelTab::Files,
                    4 => RightPanelTab::Search,
                    5 => RightPanelTab::Preview,
                    6 => RightPanelTab::GitHub,
                    7 => RightPanelTab::Worktrees,
                    8 => RightPanelTab::Checkpoints,
                    9 => RightPanelTab::Problems,
                    _ => return false,
                };
                self.review_ui.review_visible = true;
                self.overlay_ui.right_panel_tab = tab;
                self.notify_review(cx);
                cx.notify();
                true
            }
        }
    }

    pub(crate) fn close_thread_find(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.thread_find_open = false;
        cx.notify();
    }

    pub(crate) fn thread_find_matching_ids_for_active(&self, cx: &App) -> Vec<String> {
        let query = self.aux_ui.thread_find_input.read(cx).value().to_string();
        thread_find_matching_ids(&self.session.messages, &query)
    }

    pub(crate) fn thread_find_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let matches = self.thread_find_matching_ids_for_active(cx);
        if matches.is_empty() {
            self.aux_ui.thread_find_cursor = 0;
            cx.notify();
            return;
        }
        let len = matches.len() as isize;
        let next = (self.aux_ui.thread_find_cursor as isize + delta).rem_euclid(len) as usize;
        self.aux_ui.thread_find_cursor = next;
        let target_id = matches[next].clone();
        self.scroll_to_message_id(&target_id, cx);
    }

    pub(crate) fn scroll_to_message_id(&mut self, target_id: &str, cx: &mut Context<Self>) {
        let total = self
            .session
            .messages
            .iter()
            .filter(|m| m.role != cnx_runtime::Role::System)
            .count();
        if let Some(row_idx) = self
            .session
            .messages
            .iter()
            .filter(|m| m.role != cnx_runtime::Role::System)
            .position(|m| m.id == target_id)
        {
            let tail_start = total.saturating_sub(self.scroll_ui.transcript_visible_limit);
            if row_idx < tail_start {
                self.scroll_ui.transcript_window_anchor = Some(row_idx);
            } else {
                self.scroll_ui.transcript_window_anchor = None;
            }
            let (window_start, _) = workbench::compute_transcript_window(
                total,
                self.scroll_ui.transcript_visible_limit,
                self.scroll_ui.transcript_window_anchor,
            );
            let banner_offset = usize::from(
                window_start > 0
                    || self.scroll_ui.transcript_visible_limit
                        > workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT
                    || self.scroll_ui.transcript_window_anchor.is_some(),
            );
            self.scroll_ui.scroll_pinned = false;
            self.scroll_ui
                .transcript_list
                .scroll_to_reveal_item(row_idx.saturating_sub(window_start) + banner_offset);
        }
        cx.notify();
    }

    pub(super) fn decode_preview_image(path: &str, bytes: Vec<u8>) -> Option<Arc<gpui_kit::Image>> {
        let ext = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let format = match ext.as_str() {
            "png" => gpui_kit::ImageFormat::Png,
            "jpg" | "jpeg" => gpui_kit::ImageFormat::Jpeg,
            "webp" => gpui_kit::ImageFormat::Webp,
            "gif" => gpui_kit::ImageFormat::Gif,
            _ => return None,
        };
        Some(Arc::new(gpui_kit::Image::from_bytes(format, bytes)))
    }

    pub(crate) fn refresh_review_image_diff_if_needed(&mut self, cx: &mut Context<Self>) {
        let selected = self.review.selected.clone();
        if selected == self.review_ui.review_image_path {
            return;
        }
        self.review_ui.review_image_path = selected.clone();
        self.review_ui.review_image_before = None;
        self.review_ui.review_image_after = None;
        let Some(rel) = selected else {
            return;
        };
        if !crate::review::is_previewable_image_path(&rel) {
            return;
        }
        let root = self.active_workspace_dir();
        let rel_task = rel.clone();
        let worker = self.runtime.spawn(async move {
            let before = crate::review::load_git_head_image_bytes(&root, &rel_task).await;
            let after = crate::review::load_working_image_bytes(&root, &rel_task).await;
            (before, after)
        });
        cx.spawn(async move |this, cx| {
            if let Ok((before, after)) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    if this.review_ui.review_image_path.as_deref() == Some(rel.as_str()) {
                        this.review_ui.review_image_before =
                            before.and_then(|b| Self::decode_preview_image(&rel, b));
                        this.review_ui.review_image_after =
                            after.and_then(|b| Self::decode_preview_image(&rel, b));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn toggle_wt_setup_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ws_ops.wt_setup_editor_open = !self.ws_ops.wt_setup_editor_open;
        if self.ws_ops.wt_setup_editor_open {
            let root = self.active_workspace_dir();
            let (_path, content) = cnx_runtime::worktree::read_worktree_setup_script(&root);
            self.ws_ops
                .wt_setup_script_input
                .update(cx, |i, cx| i.set_value(content, window, cx));
            let (_hpath, hjson) = cnx_runtime::worktree::read_worktree_hydrate_json(&root);
            self.ws_ops
                .wt_hydrate_json_input
                .update(cx, |i, cx| i.set_value(hjson, window, cx));
        }
        cx.notify();
    }

    pub(crate) fn save_wt_hydrate_json_action(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        let raw = self
            .ws_ops
            .wt_hydrate_json_input
            .read(cx)
            .value()
            .to_string();
        match cnx_runtime::worktree::save_worktree_hydrate_json(&root, &raw) {
            Ok(path) => {
                self.ws_ops.wt_hydrate_json_notice = format!("Saved {}", path.display());
            }
            Err(err) => {
                self.ws_ops.wt_hydrate_json_notice = format!("Invalid JSON: {err:#}");
            }
        }
        self.notify_review(cx);
    }

    pub(crate) fn load_project_codex_toml_into_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let text =
            cnx_runtime::codex_config::read_project_codex_config_raw(&ws).unwrap_or_else(|| {
                cnx_runtime::codex_config::default_project_codex_config_template().to_string()
            });
        self.codex_eco
            .project_codex_toml_input
            .update(cx, |i, cx| i.set_value(text, window, cx));
        self.codex_eco.project_codex_toml_notice =
            ws.join(".codex/config.toml").display().to_string();
        cx.notify();
    }

    pub(crate) fn scaffold_project_codex_toml_template(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tpl = cnx_runtime::codex_config::default_project_codex_config_template().to_string();
        self.codex_eco
            .project_codex_toml_input
            .update(cx, |i, cx| i.set_value(tpl, window, cx));
        self.codex_eco.project_codex_toml_notice = self
            .tr("已载入默认模板（尚未保存）。", "Loaded template (unsaved).")
            .into();
        cx.notify();
    }

    pub(crate) fn save_project_codex_toml_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let raw = self
            .codex_eco
            .project_codex_toml_input
            .read(cx)
            .value()
            .to_string();
        match cnx_runtime::codex_config::save_project_codex_config_toml(&ws, &raw) {
            Ok(path) => {
                self.codex_eco.project_codex_toml_notice = format!("Saved {}", path.display());
            }
            Err(err) => {
                self.codex_eco.project_codex_toml_notice = format!("Save failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub(crate) fn save_wt_setup_script(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        let content = self
            .ws_ops
            .wt_setup_script_input
            .read(cx)
            .value()
            .to_string();
        match cnx_runtime::worktree::write_worktree_setup_script(&root, &content) {
            Ok(path) => {
                self.ws_ops.wt_setup_notice = format!("Saved {}", path.display());
            }
            Err(err) => {
                self.ws_ops.wt_setup_notice = format!("Save failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub(crate) fn test_run_wt_setup_script(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        if !self.is_workspace_trusted(&root) {
            self.ws_ops.wt_setup_notice = self
                .tr(
                    "当前工作区尚未受信任，已阻止执行 worktree-setup.sh",
                    "Workspace is not trusted; refusing to execute worktree-setup.sh",
                )
                .into();
            cx.notify();
            return;
        }
        self.save_wt_setup_script(cx);
        let Some(script_path) = cnx_runtime::worktree::find_worktree_setup_script(&root) else {
            self.ws_ops.wt_setup_notice = self
                .tr("未找到 worktree-setup.sh", "worktree-setup.sh not found")
                .into();
            cx.notify();
            return;
        };
        let worker = self.runtime.spawn(async move {
            let mut cmd = tokio::process::Command::new("sh");
            cnx_protocol::hide_tokio_console_window(&mut cmd);
            cmd.arg(&script_path).current_dir(&root);
            let (status, stdout_b, stderr_b) = run_tokio_command_bounded(
                &mut cmd,
                "worktree-setup.sh",
                Duration::from_secs(60),
                256 * 1024,
            )
            .await?;
            let stdout = cnx_runtime::decode_process_output(&stdout_b);
            let stderr = cnx_runtime::decode_process_output(&stderr_b);
            Ok::<_, anyhow::Error>((status.success(), stdout, stderr))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok((ok, out, err))) => {
                        let snippet = if err.trim().is_empty() { out } else { err };
                        let first_line = snippet.lines().next().unwrap_or("").trim();
                        this.ws_ops.wt_setup_notice = if ok {
                            format!("Test run OK: {first_line}")
                        } else {
                            format!("Test run failed: {first_line}")
                        };
                    }
                    Ok(Err(err)) => {
                        this.ws_ops.wt_setup_notice = format!("Test run error: {err:#}");
                    }
                    Err(err) => {
                        this.ws_ops.wt_setup_notice = format!("Task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn capture_region_screenshot_to_composer(&mut self, cx: &mut Context<Self>) {
        self.status_message = self
            .tr(
                "请在屏幕上框选截图区域...",
                "Select a screen region to capture...",
            )
            .into();
        cx.notify();
        let worker = self
            .runtime
            .spawn_blocking(crate::screenshot_capture::capture_region_screenshot);
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(Some(attachment))) => {
                        let list = this
                            .draft_state
                            .draft_images
                            .entry(this.session.id.clone())
                            .or_default();
                        if list.len() >= 6 {
                            this.run_error = Some(
                                this.tr(
                                    "单条消息最多附加 6 张图片。",
                                    "A maximum of 6 images can be attached per message.",
                                )
                                .into(),
                            );
                        } else {
                            list.push(attachment);
                            this.persist_active_session();
                            this.status_message = this
                                .tr(
                                    "已附加框选截图到消息",
                                    "Attached region screenshot to composer",
                                )
                                .into();
                        }
                    }
                    Ok(Ok(None)) => {
                        this.status_message = this.tr("已取消截图", "Screenshot cancelled").into();
                    }
                    Ok(Err(err)) => {
                        this.status_message = format!("Screenshot failed: {err:#}");
                    }
                    Err(err) => {
                        this.status_message = format!("Screenshot task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn spawn_fresh_thread_headless(
        &mut self,
        custom_title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.save_active_session_draft(cx);
        self.sync_current_thread_note_from_input(cx);
        self.persistence.session_switch_generation =
            self.persistence.session_switch_generation.wrapping_add(1);
        self.capture_task_state();
        self.remember_scroll();
        let title = custom_title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| self.t().new_conversation.to_string());
        let mut fresh = Session::new(desktop_state::new_id(), title);
        fresh.set_engine(self.preferences.engine);
        fresh.cwd = Some(self.active_workspace_dir().display().to_string());
        let prev = std::mem::replace(&mut self.session, fresh);
        let discard_prev = prev.is_ephemeral_blank_skeleton()
            && !self.session_has_unsent_draft_payload(&prev.id)
            && !self.is_session_executing(&prev.id);
        if discard_prev {
            self.discard_session_from_sidebar(&prev.id);
        } else {
            self.session_summaries.insert(
                prev.id.clone(),
                desktop_state::SessionSummary::from_session(&prev),
            );
            self.session_history.insert(prev.id.clone(), prev);
        }
        self.session_summaries.insert(
            self.session.id.clone(),
            desktop_state::SessionSummary::from_session(&self.session),
        );
        self.touch_session_lru(&self.session.id.clone());
        self.evict_cold_sessions();
        self.scroll_ui.transcript_list = self.new_transcript_list(cx);
        self.scroll_ui.scroll_pinned = true;
        self.clear_session_ephemeral_ui_caches();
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
        self.restore_task_state();
    }

    pub(crate) fn capture_window_appshot_to_composer(&mut self, cx: &mut Context<Self>) {
        self.status_message = self
            .tr(
                "请点击要抓取的目标应用窗口 (Appshot)...",
                "Click the application window to capture (Appshot)...",
            )
            .into();
        cx.notify();
        let worker = self
            .runtime
            .spawn_blocking(crate::screenshot_capture::capture_window_appshot);
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(Some(shot))) => {
                        // The capture was explicitly triggered from the open conversation's
                        // composer, so it attaches to that thread. Only an explicit
                        // "Always New Thread" preference may switch threads; the default
                        // "Automatic" routing no longer hijacks the user into a new chat.
                        let should_open_new = !this.session.messages.is_empty()
                            && !this.is_executing
                            && matches!(
                                this.preferences.window_capture_destination,
                                desktop_state::WindowCaptureDestination::NewThread
                            );
                        if should_open_new {
                            let win_title = shot
                                .window_title
                                .clone()
                                .or_else(|| shot.app_name.clone())
                                .map(|s| format!("Window: {s}"));
                            this.spawn_fresh_thread_headless(win_title, cx);
                        }
                        let badge = shot.context_badge();
                        let ax_label = shot
                            .window_title
                            .clone()
                            .or_else(|| shot.app_name.clone())
                            .unwrap_or_else(|| "Window".into());
                        let ax_origin = badge.clone().unwrap_or_else(|| ax_label.clone());
                        let accessible_text = shot.accessible_text.clone();
                        let list = this
                            .draft_state
                            .draft_images
                            .entry(this.session.id.clone())
                            .or_default();
                        if list.len() >= 6 {
                            this.run_error = Some(
                                this.tr(
                                    "单条消息最多附加 6 张图片。",
                                    "A maximum of 6 images can be attached per message.",
                                )
                                .into(),
                            );
                        } else {
                            list.push(shot.image);
                            if let Some(ax_body) = accessible_text {
                                this.attach_quote_chip(
                                    crate::widget_state_model::QuoteSourceKind::WindowAccessibility,
                                    ax_label,
                                    ax_origin,
                                    None,
                                    ax_body,
                                    None,
                                    cx,
                                );
                            }
                            this.aux_ui.last_thread_interaction_at =
                                Some(std::time::Instant::now());
                            this.persist_active_session();
                            this.notify_composer(cx);
                            this.status_message = match badge {
                                Some(b) => {
                                    if this.language == Language::Chinese {
                                        format!("已附加窗口截图与无障碍上下文 {b}")
                                    } else {
                                        format!("Attached window capture {b}")
                                    }
                                }
                                None => this
                                    .tr(
                                        "已附加应用窗口截图 (Appshot)",
                                        "Attached window Appshot to composer",
                                    )
                                    .into(),
                            };
                        }
                    }
                    Ok(Ok(None)) => {
                        this.status_message = this.tr("已取消窗口抓图", "Appshot cancelled").into();
                    }
                    Ok(Err(err)) => {
                        this.status_message = format!("Appshot failed: {err:#}");
                    }
                    Err(err) => {
                        this.status_message = format!("Appshot task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn set_sidebar_tag_filter(&mut self, tag: Option<String>, cx: &mut Context<Self>) {
        if self.sidebar.sidebar_tag_filter == tag {
            self.sidebar.sidebar_tag_filter = None;
        } else {
            self.sidebar.sidebar_tag_filter = tag;
        }
        cx.notify();
    }

    pub(crate) fn open_tag_editor_for_session(
        &mut self,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar.tag_editor_session_id.as_deref() == Some(session_id.as_str()) {
            self.sidebar.tag_editor_session_id = None;
        } else {
            self.sidebar.tag_editor_session_id = Some(session_id);
            let focus = self.sidebar.tag_input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(super) fn sync_session_tags(&mut self, session_id: &str, tags: Vec<String>) {
        if self.session.id == session_id {
            self.session.tags = tags.clone();
        }
        if let Some(hist) = self.session_history.get_mut(session_id) {
            hist.tags = tags.clone();
        }
        if let Some(sum) = self.session_summaries.get_mut(session_id) {
            sum.tags = tags;
        }
    }

    pub(crate) fn add_tag_from_input(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.sidebar.tag_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let updated_tags = {
            let tags = self
                .preferences
                .session_tags
                .entry(session_id.to_string())
                .or_default();
            if !tags.iter().any(|t| t.eq_ignore_ascii_case(&raw)) {
                tags.push(raw);
                Some(tags.clone())
            } else {
                None
            }
        };
        if let Some(tags) = updated_tags {
            self.sync_session_tags(session_id, tags);
            self.persist_active_session();
        }
        self.sidebar
            .tag_input
            .update(cx, |i, cx| i.clean(window, cx));
        cx.notify();
    }

    pub(crate) fn remove_session_tag(
        &mut self,
        session_id: &str,
        tag: &str,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        let next_pref_tags = if let Some(tags) = self.preferences.session_tags.get_mut(session_id) {
            let before = tags.len();
            tags.retain(|t| t != tag);
            changed |= tags.len() != before;
            let cloned = tags.clone();
            if tags.is_empty() {
                self.preferences.session_tags.remove(session_id);
            }
            Some(cloned)
        } else {
            None
        };
        if let Some(tags) = next_pref_tags {
            self.sync_session_tags(session_id, tags);
        } else {
            if self.session.id == session_id {
                let before = self.session.tags.len();
                self.session.tags.retain(|t| t != tag);
                changed |= self.session.tags.len() != before;
            }
            if let Some(hist) = self.session_history.get_mut(session_id) {
                let before = hist.tags.len();
                hist.tags.retain(|t| t != tag);
                changed |= hist.tags.len() != before;
            }
            if let Some(sum) = self.session_summaries.get_mut(session_id) {
                let before = sum.tags.len();
                sum.tags.retain(|t| t != tag);
                changed |= sum.tags.len() != before;
            }
        }
        if changed {
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn toggle_sidebar_batch_mode(&mut self, cx: &mut Context<Self>) {
        self.sidebar.sidebar_batch_mode = !self.sidebar.sidebar_batch_mode;
        if !self.sidebar.sidebar_batch_mode {
            self.sidebar.sidebar_selected_ids.clear();
        }
        cx.notify();
    }

    pub(crate) fn toggle_sidebar_selected(&mut self, session_id: String, cx: &mut Context<Self>) {
        if !self.sidebar.sidebar_selected_ids.remove(&session_id) {
            self.sidebar.sidebar_selected_ids.insert(session_id);
        }
        cx.notify();
    }

    pub(crate) fn archive_selected_sessions(&mut self, cx: &mut Context<Self>) {
        if self.sidebar.sidebar_selected_ids.is_empty() {
            return;
        }
        let ids: Vec<String> = self.sidebar.sidebar_selected_ids.iter().cloned().collect();
        let mut changed = 0usize;
        for id in ids {
            if let Some(session) = self.session_mut(&id) {
                if !session.archived {
                    session.archived = true;
                    changed += 1;
                }
            }
        }
        self.sidebar.sidebar_selected_ids.clear();
        self.sidebar.sidebar_batch_mode = false;
        if changed > 0 {
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
        }
        self.status_message = if self.language == Language::Chinese {
            format!("已批量归档 {changed} 个会话")
        } else {
            format!("Archived {changed} selected thread(s)")
        };
        cx.notify();
    }

    pub(crate) fn refresh_git_hook_status(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        self.git_tools.git_hook_status = cnx_runtime::git_hooks::inspect_git_hooks(&root);
        cx.notify();
    }

    pub(crate) fn toggle_git_hook_secrets(&mut self, cx: &mut Context<Self>) {
        self.git_tools.git_hook_secrets = !self.git_tools.git_hook_secrets;
        cx.notify();
    }

    pub(crate) fn install_managed_pre_commit_hook(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        let cmd = self
            .git_tools
            .git_hook_cmd_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        match cnx_runtime::git_hooks::install_pre_commit_hook(
            &root,
            self.git_tools.git_hook_secrets,
            &cmd,
        ) {
            Ok(path) => {
                self.git_tools.git_hook_status = cnx_runtime::git_hooks::inspect_git_hooks(&root);
                self.git_tools.git_hook_notice = format!("Installed {}", path.display());
            }
            Err(err) => {
                self.git_tools.git_hook_notice = format!("Install failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub(crate) fn uninstall_managed_pre_commit_hook(&mut self, cx: &mut Context<Self>) {
        let root = self.active_workspace_dir();
        match cnx_runtime::git_hooks::uninstall_pre_commit_hook(&root) {
            Ok(true) => {
                self.git_tools.git_hook_status = cnx_runtime::git_hooks::inspect_git_hooks(&root);
                self.git_tools.git_hook_notice = self
                    .tr(
                        "已移除托管的 pre-commit 钩子",
                        "Uninstalled managed pre-commit hook",
                    )
                    .into();
            }
            Ok(false) => {
                self.git_tools.git_hook_notice = self
                    .tr(
                        "未检测到 Codex Native 托管的钩子",
                        "No Codex Native managed hook to remove",
                    )
                    .into();
            }
            Err(err) => {
                self.git_tools.git_hook_notice = format!("Uninstall failed: {err:#}");
            }
        }
        cx.notify();
    }

    // ── Phase 3: AI Review, Branching, Visual Comments, Split-Pane, IDE Bridge, Cross-Import, PR Lifecycle, Budget/Routing, MCP Inspector & Git/Automation Controls ──

    pub fn run_structured_ai_review(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let primary_ws = self.active_workspace_dir();
        let mut candidate_repos: Vec<PathBuf> = Vec::new();
        if let Some(ref single_repo) = self.aux_ui.review_repo_scope_filter {
            candidate_repos.push(PathBuf::from(single_repo));
        } else {
            candidate_repos.push(primary_ws.clone());
            for extra in &self.project_overrides.additional_workspaces {
                let p = PathBuf::from(extra);
                if p.exists() && !candidate_repos.contains(&p) {
                    candidate_repos.push(p);
                }
            }
        }
        let mut combined_diffs: Vec<String> = Vec::new();
        let mut last_err: Option<anyhow::Error> = None;
        for repo_path in &candidate_repos {
            match crate::review::collect_git_diff_for_review(repo_path, None, false) {
                Ok(d) if !d.trim().is_empty() => {
                    if candidate_repos.len() > 1 {
                        let name = repo_path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("repo");
                        combined_diffs.push(format!("# Repository: {name}\n{d}"));
                    } else {
                        combined_diffs.push(d);
                    }
                }
                Ok(_) => {}
                Err(err) => last_err = Some(err),
            }
        }
        if combined_diffs.is_empty() {
            self.review_ui.ai_review_notice = match last_err {
                Some(err) => format!("AI review diff error: {err:#}"),
                None => self
                    .tr(
                        "当前工作区与暂存区没有检测到代码变更。",
                        "No unstaged or staged diff found in workspace.",
                    )
                    .into(),
            };
            self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
            self.review_ui.review_visible = true;
            cx.notify();
            return;
        }
        let diff = combined_diffs.join("\n\n");
        let spawned_detached =
            self.preferences.review_delivery_detached && !self.session.messages.is_empty();
        if spawned_detached {
            let ws_label = primary_ws
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("workspace");
            let rev_title = if self.language == Language::Chinese {
                format!("[审查] {ws_label}")
            } else {
                format!("[Review] {ws_label}")
            };
            self.spawn_fresh_thread_headless(Some(rev_title), cx);
            self.session.initiator = cnx_protocol::SessionInitiator::AgentDelegated;
            self.session.initiator_label = Some("AI Review".into());
            self.session_summaries.insert(
                self.session.id.clone(),
                desktop_state::SessionSummary::from_session(&self.session),
            );
        }
        let review_model = self
            .preferences
            .model_routing
            .review_model
            .trim()
            .to_string();
        let prev_session_model = self.session.model.clone();
        let detached = self.preferences.review_delivery_detached;
        if !review_model.is_empty() {
            self.session.model = Some(review_model);
        }
        self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
        self.review_ui.review_visible = true;
        self.review_ui.ai_review_findings.clear();
        self.review_ui.ai_review_session_id = Some(self.session.id.clone());
        self.review_ui.ai_review_notice = self
            .tr(
                "正在运行结构化 AI 代码审查...",
                "Running structured AI code review...",
            )
            .into();
        let prompt = crate::review::build_structured_review_prompt(&diff);
        self.submit_prompt(prompt, cx);
        if !detached && prev_session_model != self.session.model {
            self.session.model = prev_session_model;
        }
    }

    pub fn jump_to_ai_review_finding(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(finding) = self.review_ui.ai_review_findings.get(index).cloned() else {
            return;
        };
        self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
        self.review_ui.review_visible = true;
        self.review.selected = Some(finding.file.clone());
        self.review_ui.review_highlight_line = Some((finding.file, finding.line.max(1)));
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn fix_ai_review_finding(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(f) = self.review_ui.ai_review_findings.get(index).cloned() else {
            return;
        };
        if self.is_executing {
            return;
        }
        let suggestion_block = if f.suggestion.trim().is_empty() {
            String::new()
        } else {
            format!("\nSuggested fix:\n{}", f.suggestion.trim())
        };
        let prompt = format!(
            "Fix this AI review finding in `{}` around line {}:\n[{}] {}\n{}{}",
            f.file,
            f.line,
            f.severity.label(),
            f.title,
            f.body,
            suggestion_block
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn post_ai_review_finding_to_pr(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(f) = self.review_ui.ai_review_findings.get(index).cloned() else {
            return;
        };
        let pr_number = self
            .gh
            .active_pr_diff_number
            .or_else(|| self.gh.gh_prs.first().map(|p| p.number));
        let body = if f.suggestion.trim().is_empty() {
            format!("[{}] {}\n\n{}", f.severity.label(), f.title, f.body)
        } else {
            format!(
                "[{}] {}\n\n{}\n\nSuggestion:\n{}",
                f.severity.label(),
                f.title,
                f.body,
                f.suggestion
            )
        };
        let Some(pr_num) = pr_number else {
            self.review.comments.push(crate::review::ReviewComment {
                id: desktop_state::new_id(),
                file_path: f.file,
                line_number: f.line.max(1),
                line_content: format!("[{}] {}", f.severity.label(), f.title),
                body,
            });
            self.review_ui.ai_review_notice = self
                .tr(
                    "未检测到 Open PR，已添加到本地 Review 批注。",
                    "No open PR loaded; queued as local review comment.",
                )
                .into();
            cx.notify();
            return;
        };
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let comment = github::DraftPrReviewComment {
            path: f.file,
            line: f.line.max(1),
            body,
        };
        self.gh.gh_loading = true;
        let worker = self.runtime.spawn_blocking(move || {
            github::submit_pr_review(
                &ws,
                pr_num,
                github::PrReviewEvent::Comment,
                "",
                &[comment],
                &proxy,
            )
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_ui.ai_review_notice = format!("Posted finding to PR #{pr_num}");
                    }
                    Ok(Err(err)) => {
                        this.review_ui.ai_review_notice = format!("PR post failed: {err:#}")
                    }
                    Err(err) => this.review_ui.ai_review_notice = format!("PR task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn dismiss_ai_review_finding(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.review_ui.ai_review_findings.len() {
            self.review_ui.ai_review_findings[index].dismissed = true;
            cx.notify();
        }
    }

    pub fn switch_message_branch(
        &mut self,
        anchor_index: usize,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        if let Some((cur, total)) = self.session.switch_branch_at(anchor_index, delta) {
            self.persist_active_session();
            self.status_message = if self.language == Language::Chinese {
                format!("已切换分支 {cur}/{total}")
            } else {
                format!("Switched message branch {cur}/{total}")
            };
            cx.notify();
        }
    }

    pub fn regenerate_assistant_message(&mut self, message_id: &str, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(pos) = self
            .session
            .messages
            .iter()
            .position(|m| m.id == message_id && m.role == cnx_runtime::Role::Assistant)
        else {
            return;
        };
        if self.aux_ui.editing_rewind_files {
            self.rewind_turn_files(message_id, cx);
        }
        self.session.fork_branch_at(pos, Vec::new());
        let sid = self.session.id.clone();
        self.restart_active_turn_for_regenerate(sid, cx);
    }

    pub fn capture_preview_snapshot_for_pins(&mut self, cx: &mut Context<Self>) {
        self.dev_preview.dev_server_notice = self
            .tr(
                "请在屏幕框选本地预览截图...",
                "Select a preview region to annotate...",
            )
            .into();
        cx.notify();
        let worker = self
            .runtime
            .spawn_blocking(crate::screenshot_capture::capture_region_screenshot);
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                use base64::Engine as _;
                match res {
                    Ok(Ok(Some(att))) => {
                        if let Ok(raw) =
                            base64::engine::general_purpose::STANDARD.decode(&att.data_base64)
                        {
                            this.dev_preview.preview_snapshot_image =
                                Self::decode_preview_image("preview.png", raw.clone());
                            this.dev_preview.preview_snapshot_bytes = Some(raw);
                            this.dev_preview.preview_pins.clear();
                            this.dev_preview.dev_server_notice = this
                                .tr(
                                    "已捕获预览截图，可添加坐标批注。",
                                    "Captured snapshot; add pins below.",
                                )
                                .into();
                        }
                    }
                    Ok(Ok(None)) => {
                        this.dev_preview.dev_server_notice =
                            this.tr("已取消截图", "Capture cancelled").into();
                    }
                    Ok(Err(err)) => {
                        this.dev_preview.dev_server_notice = format!("Capture error: {err:#}");
                    }
                    Err(err) => {
                        this.dev_preview.dev_server_notice = format!("Capture task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn add_preview_visual_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dev_preview.preview_snapshot_bytes.is_none() {
            return;
        }
        self.ensure_dev_preview_inputs(window, cx);
        let Some(dev) = self.dev_preview.inputs.as_ref() else {
            return;
        };
        let mut note = dev
            .preview_pin_note_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let style_summary = self
            .dev_preview
            .preview_last_style_patch
            .as_ref()
            .map(cnx_runtime::CdpStyleAdjustPatch::to_annotation_summary)
            .filter(|s| !s.is_empty());
        if let Some(ref sum) = style_summary {
            if note.is_empty() {
                note = sum.clone();
            } else if !note.contains("[style-adjust:") {
                note = format!("{note} {sum}");
            }
        }
        if note.is_empty() {
            return;
        }
        if style_summary.is_some() {
            self.dev_preview.preview_last_style_patch = None;
        }
        let (x_norm, y_norm) =
            if let Some((px_norm, py_norm)) = self.dev_preview.preview_pending_pin {
                (px_norm.clamp(0.0, 1.0), py_norm.clamp(0.0, 1.0))
            } else {
                let x_pct = dev
                    .preview_pin_x_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<f32>()
                    .unwrap_or(50.0)
                    .clamp(0.0, 100.0);
                let y_pct = dev
                    .preview_pin_y_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<f32>()
                    .unwrap_or(50.0)
                    .clamp(0.0, 100.0);
                (x_pct / 100.0, y_pct / 100.0)
            };
        let clear_pin = dev.preview_pin_note_input.clone();
        let selector = self
            .dev_preview
            .preview_last_dom_hit
            .as_ref()
            .map(|h| h.selector.clone())
            .filter(|s| !s.is_empty());
        let element_text = self
            .dev_preview
            .preview_last_dom_hit
            .as_ref()
            .map(|h| h.text.clone())
            .filter(|s| !s.is_empty());
        self.dev_preview.preview_pins.push(cnx_runtime::VisualPin {
            x_norm,
            y_norm,
            note,
            selector,
            element_text,
        });
        self.dev_preview.preview_pending_pin = None;
        clear_pin.update(cx, |i, cx| i.clean(window, cx));
        cx.notify();
    }

    pub fn remove_preview_visual_pin(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.dev_preview.preview_pins.len() {
            self.dev_preview.preview_pins.remove(index);
            cx.notify();
        }
    }

    pub fn clear_preview_visual_pins(&mut self, cx: &mut Context<Self>) {
        self.dev_preview.preview_pins.clear();
        self.dev_preview.preview_pending_pin = None;
        if let Some(raw) = self.dev_preview.preview_snapshot_bytes.clone() {
            self.dev_preview.preview_snapshot_image =
                Self::decode_preview_image("preview.png", raw);
        }
        cx.notify();
    }

    pub fn send_preview_visual_comments_to_composer(&mut self, cx: &mut Context<Self>) {
        let Some(raw) = self.dev_preview.preview_snapshot_bytes.as_ref() else {
            return;
        };
        let annotated = match cnx_runtime::render_visual_pins_overlay(
            raw,
            &self.dev_preview.preview_pins,
            "png",
        ) {
            Ok(img) => img,
            Err(err) => {
                self.dev_preview.dev_server_notice = format!("Overlay error: {err:#}");
                cx.notify();
                return;
            }
        };
        use base64::Engine as _;
        let att = cnx_runtime::ImageAttachment {
            mime_type: annotated.mime_type,
            data_base64: base64::engine::general_purpose::STANDARD.encode(&annotated.bytes),
            width: Some(annotated.width),
            height: Some(annotated.height),
        };
        self.draft_state
            .draft_images
            .entry(self.session.id.clone())
            .or_default()
            .push(att);
        let raw_url = self
            .dev_preview
            .inputs
            .as_ref()
            .map(|d| d.preview_url_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let url = if !raw_url.is_empty() {
            raw_url
        } else {
            self.dev_preview
                .dev_server
                .snapshot()
                .detected_url
                .unwrap_or_else(|| "http://localhost:3000".into())
        };
        let mut notes: Vec<String> = self
            .dev_preview
            .preview_pins
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let dom_hint = match &p.selector {
                    Some(sel) if !sel.is_empty() => format!(" [selector: `{sel}`]"),
                    _ => String::new(),
                };
                format!(
                    "#{} ({:.0}%, {:.0}%){}: {}",
                    i + 1,
                    p.x_norm * 100.0,
                    p.y_norm * 100.0,
                    dom_hint,
                    p.note
                )
            })
            .collect();
        if let Some(patch) = self.dev_preview.preview_last_style_patch.take() {
            let sum = patch.to_annotation_summary();
            if !sum.is_empty() {
                notes.push(format!("- [selector: `{}`] {sum}", patch.selector));
            }
        }
        let mut diag_tail = String::new();
        if !self.dev_preview.preview_console_errors.is_empty() {
            diag_tail.push_str(&format!(
                "\n\nConsole errors:\n- {}",
                self.dev_preview.preview_console_errors.join("\n- ")
            ));
        }
        if !self.dev_preview.preview_failed_requests.is_empty() {
            diag_tail.push_str(&format!(
                "\n\nFailed HTTP requests:\n- {}",
                self.dev_preview.preview_failed_requests.join("\n- ")
            ));
        }
        let prompt = format!(
            "Fix the visual UI issues marked on the attached preview screenshot (`{url}`):\n{}{}\n\nInspect the matching components/styles in this workspace and apply clean fixes.",
            if notes.is_empty() {
                "- Inspect annotated preview".to_string()
            } else {
                notes.join("\n")
            },
            diag_tail
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn toggle_split_pane_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        if self.aux_ui.split_session_id.as_deref() == Some(session_id.as_str()) {
            self.aux_ui.split_session_id = None;
        } else if session_id == self.session.id {
            if let Some(other) = self
                .conversations
                .iter()
                .find(|c| c.id != self.session.id)
                .map(|c| c.id.clone())
            {
                self.aux_ui.split_session_id = Some(other);
            } else {
                self.status_message = self
                    .tr(
                        "请先创建或选择另一个会话再开启分屏。",
                        "Create or choose another thread to open split pane.",
                    )
                    .into();
            }
        } else {
            self.aux_ui.split_session_id = Some(session_id);
        }
        cx.notify();
    }

    pub fn submit_split_pane_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(split_id) = self.aux_ui.split_session_id.clone() else {
            return;
        };
        let text = self
            .aux_ui
            .split_composer_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if text.is_empty() {
            return;
        }
        self.aux_ui
            .split_composer_input
            .update(cx, |i, cx| i.clean(window, cx));
        self.submit_prompt_for_session(split_id, text, Vec::new(), Vec::new(), Vec::new(), cx);
    }

    pub fn toggle_ide_context_attached(&mut self, cx: &mut Context<Self>) {
        self.codex_eco.ide_context_attached = !self.codex_eco.ide_context_attached;
        cx.notify();
    }

    pub fn clear_ide_context(&mut self, cx: &mut Context<Self>) {
        self.codex_eco.ide_context = None;
        self.codex_eco.ide_context_attached = false;
        self.notify_composer(cx);
    }

    pub fn copy_ide_bridge_snippet(&mut self, cx: &mut Context<Self>) {
        let ctx_path = cnx_runtime::default_ide_context_path();
        let harness_bin = match self.session.engine {
            cnx_runtime::EngineKind::PiNative => "cnx-harness",
            cnx_runtime::EngineKind::CodexCompatible => "codex-harness",
        };
        let snippet = format!(
            "# Write active editor selection/diagnostics to {}\n# Or send JSON-RPC `ide/context` to {}.\ncat <<'JSON' > \"{}\"\n{{\n  \"editor\": \"vscode\",\n  \"workspace\": \"{}\",\n  \"active_file\": \"src/main.rs\",\n  \"cursor_line\": 1,\n  \"selection_text\": \"\",\n  \"diagnostics\": []\n}}\nJSON\n",
            ctx_path.display(),
            harness_bin,
            ctx_path.display(),
            self.active_workspace_dir().display()
        );
        cx.write_to_clipboard(ClipboardItem::new_string(snippet));
        self.codex_eco.ide_bridge_notice = self
            .tr(
                "已复制 IDE 桥接命令模板到剪贴板。",
                "Copied local IDE bridge command snippet to clipboard.",
            )
            .into();
        cx.notify();
    }

    pub fn import_claude_code_and_cursor_action(&mut self, cx: &mut Context<Self>) {
        self.import_external_ecosystem_action(None, cx);
    }

    pub fn import_external_ecosystem_action(
        &mut self,
        source_arg: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.codex_eco.cross_import_busy {
            return;
        }
        let Some(scope) = cnx_runtime::CrossImportScope::from_arg(source_arg.as_deref()) else {
            let bad = source_arg.unwrap_or_default();
            self.run_error = Some(if self.language == Language::Chinese {
                format!("未知导入源 `{bad}`，可选：`/import [all|codex|claude|cursor]`")
            } else {
                format!(
                    "Unknown import source `{bad}`; expected `/import [all|codex|claude|cursor]`"
                )
            });
            cx.notify();
            return;
        };

        let mut codex_autos_added = 0usize;
        if scope.includes_codex() {
            if let Some(codex_dir) = cnx_runtime::codex_config::default_codex_dir() {
                codex_autos_added = self.import_codex_automations_from(&codex_dir);
            }
            if scope == cnx_runtime::CrossImportScope::Codex {
                let msg = if self.language == Language::Chinese {
                    format!(
                        "已完成 `~/.codex` 扫描：新增 {codex_autos_added} 条自动化任务（如需批量迁移历史会话与渠道密钥，可在「设置 → 供应商 → Codex 同步」一键导入）。"
                    )
                } else {
                    format!(
                        "Scanned `~/.codex`: imported {codex_autos_added} automation(s) (use Settings → Providers → Codex Sync for full account/session wizard)."
                    )
                };
                self.codex_eco.cross_import_notice = msg.clone();
                self.status_message = msg.clone();
                self.session.messages.push(Message::assistant(msg));
                self.persist_active_session();
                cx.notify();
                return;
            }
        }

        let ws = self.active_workspace_dir();
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| ws.clone());
        self.codex_eco.cross_import_busy = true;
        self.codex_eco.cross_import_notice = self
            .tr(
                "正在扫描 Claude Code 与 Cursor/Codex 生态配置...",
                "Scanning Claude Code, Cursor & Codex configs...",
            )
            .into();
        let managed_skills_root = cnx_runtime::default_managed_data_dir()
            .unwrap_or_else(|| home.join(".codex-native"))
            .join("skills");
        let worker = self.runtime.spawn_blocking(move || {
            let summary = cnx_runtime::discover_cross_tool_imports_scoped(&home, &ws, scope);
            let mut installed_skills = 0usize;
            for sk in &summary.skill_files {
                let dest_dir = managed_skills_root.join(&sk.slug);
                let dest_file = dest_dir.join("SKILL.md");
                if !dest_file.exists()
                    && std::fs::create_dir_all(&dest_dir).is_ok()
                    && std::fs::write(&dest_file, &sk.content).is_ok()
                {
                    installed_skills += 1;
                }
            }
            (summary, installed_skills)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.codex_eco.cross_import_busy = false;
                if let Ok((summary, installed_skills)) = res {
                    let mut imported_sessions = 0usize;
                    let mut imported_mcp = 0usize;
                    let mut imported_cmds = 0usize;
                    for mut s in summary.claude_sessions {
                        if !this.session_history.contains_key(&s.id) && s.id != this.session.id {
                            s.initiator = cnx_protocol::SessionInitiator::Imported;
                            s.initiator_label = None;
                            let id = s.id.clone();
                            let title = s.title.clone();
                            this.session_summaries.insert(
                                id.clone(),
                                desktop_state::SessionSummary::from_session(&s),
                            );
                            this.session_history.insert(id.clone(), s);
                            this.conversations.push(ConversationItem {
                                id,
                                title,
                                is_active: false,
                            });
                            imported_sessions += 1;
                        }
                    }
                    for srv in summary.mcp_servers {
                        if !this
                            .preferences
                            .mcp_servers
                            .iter()
                            .any(|existing| existing.id == srv.id)
                        {
                            this.preferences.mcp_servers.push(srv);
                            imported_mcp += 1;
                        }
                    }
                    for cmd in summary.prompt_commands {
                        if !this
                            .skill_prompt
                            .custom_prompts
                            .iter()
                            .any(|p| p.name.eq_ignore_ascii_case(&cmd.name))
                        {
                            let ws_cur = this.active_workspace_dir();
                            let saved_path = cnx_runtime::save_workspace_prompt_template(
                                &ws_cur,
                                &cmd.name,
                                &cmd.description,
                                &cmd.body,
                            )
                            .unwrap_or_default();
                            this.skill_prompt.custom_prompts.push(
                                cnx_runtime::CustomPromptTemplate {
                                    name: cmd.name,
                                    description: cmd.description.clone(),
                                    description_zh: cmd.description.clone(),
                                    description_en: cmd.description,
                                    body: cmd.body,
                                    source: cnx_runtime::workspace_context::ProfileSource::Project,
                                    path: saved_path,
                                },
                            );
                            imported_cmds += 1;
                        }
                    }
                    if installed_skills > 0 {
                        let ws_cur = this.active_workspace_dir();
                        this.skill_registry =
                            cnx_runtime::SkillRegistry::with_workspace_skills(&ws_cur);
                        *this.caches.disk_skills_cache.borrow_mut() = None;
                    }
                    let rules_note = if summary.instruction_files.is_empty() {
                        String::new()
                    } else if this.language == Language::Chinese {
                        format!("；已识别规则文件：{}", summary.instruction_files.join("、"))
                    } else {
                        format!(
                            "; active instruction files: {}",
                            summary.instruction_files.join(", ")
                        )
                    };
                    let codex_note = if codex_autos_added > 0 {
                        if this.language == Language::Chinese {
                            format!("，{codex_autos_added} 条 Codex 自动化")
                        } else {
                            format!(", {codex_autos_added} Codex automation(s)")
                        }
                    } else {
                        String::new()
                    };
                    let msg = if this.language == Language::Chinese {
                        format!(
                            "已导入 {imported_sessions} 个 Claude 会话、{imported_cmds} 条自定义斜杠命令、{installed_skills} 个 Agent 技能、{imported_mcp} 个 MCP 服务{codex_note}{rules_note}"
                        )
                    } else {
                        format!(
                            "Imported {imported_sessions} Claude session(s), {imported_cmds} custom command(s), {installed_skills} skill(s), {imported_mcp} MCP server(s){codex_note}{rules_note}"
                        )
                    };
                    this.codex_eco.cross_import_notice = msg.clone();
                    this.status_message = msg.clone();
                    this.session.messages.push(Message::assistant(msg));
                    this.persist_active_session();
                    cx.emit(projects::ProjectEvent::RefreshTree);
                } else {
                    this.codex_eco.cross_import_notice = "Cross-tool import scan failed".into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn draft_pr_with_ai_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_github_inputs(window, cx);
        let ws = self.active_workspace_dir();
        let base = self
            .gh
            .inputs
            .as_ref()
            .map(|g| g.pr_base_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let base_ref = if base.is_empty() || !review::is_safe_git_ref(&base) {
            "main".to_string()
        } else {
            base
        };
        let include_template = self.gh.pr_include_template;
        let verification = self
            .task_states
            .get(&self.session.id)
            .map(|s| {
                let status = s.verification_status.clone();
                let summary = s.verification_summary.clone().unwrap_or_default();
                if summary.trim().is_empty() {
                    status
                } else {
                    format!("{status}: {summary}")
                }
            })
            .unwrap_or_default();
        let worker = self.runtime.spawn_blocking(move || {
            let run_git = |args: &[&str]| -> String {
                let mut cmd = std::process::Command::new("git");
                cnx_protocol::hide_std_console_window(&mut cmd);
                cmd.args(args).current_dir(&ws);
                crate::file_browser::run_std_command_bounded(
                    &mut cmd,
                    "git",
                    Duration::from_secs(5),
                    128 * 1024,
                )
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default()
            };
            let branch = run_git(&["rev-parse", "--abbrev-ref", "HEAD"]);
            let log_range = format!("{base_ref}..HEAD");
            let log = run_git(&["log", "-n", "12", "--oneline", &log_range]);
            let stat_range = format!("{base_ref}...HEAD");
            let stat = run_git(&["diff", "--stat", &stat_range]);
            let tpl = include_template
                .then(|| github::discover_pr_template(&ws))
                .flatten();
            (branch, log, stat, tpl, verification)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Ok((branch, log, stat, tpl, verification)) = res {
                        let first_commit = log
                            .lines()
                            .next()
                            .and_then(|l| l.split_once(' ').map(|(_, msg)| msg.trim()))
                            .unwrap_or(branch.as_str());
                        let title = if first_commit.is_empty() {
                            format!("Changes from {branch}")
                        } else {
                            first_commit.to_string()
                        };
                        let mut body = String::new();
                        if let Some(t) = tpl {
                            body.push_str(&t);
                            body.push_str("\n\n---\n\n");
                        }
                        body.push_str(&format!(
                            "## Summary\n\nCommits:\n```text\n{}\n```\n\nDiffstat:\n```text\n{}\n```\n",
                            if log.is_empty() { "(local changes)".into() } else { log },
                            if stat.is_empty() { "(clean)".into() } else { stat }
                        ));
                        if !verification.trim().is_empty() {
                            body.push_str(&format!(
                                "\n## Verification\n\n{}\n",
                                verification.trim()
                            ));
                        }
                        if let Some(g) = this.gh.inputs.as_ref() {
                            let (t_in, b_in) = (g.pr_title_input.clone(), g.pr_body_input.clone());
                            t_in.update(cx, |i, cx| {
                                i.set_value(title, window, cx);
                            });
                            b_in.update(cx, |i, cx| {
                                i.set_value(body, window, cx);
                            });
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn create_github_pr_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        self.ensure_github_inputs(window, cx);
        let Some(g) = self.gh.inputs.as_ref() else {
            return;
        };
        let title = g.pr_title_input.read(cx).value().trim().to_string();
        let body = g.pr_body_input.read(cx).value().trim().to_string();
        let base = g.pr_base_input.read(cx).value().trim().to_string();
        let draft = self.gh.pr_draft_mode;
        if title.is_empty() {
            self.gh.gh_error = self.tr("请填写 PR 标题", "Please enter a PR title").into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            github::push_and_create_pr(&ws, &base, &title, &body, draft, &proxy)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_loading = false;
                    match res {
                        Ok(Ok(url)) => {
                            this.gh.pr_create_open = false;
                            if let Some(g) = this.gh.inputs.as_ref() {
                                let (t_in, b_in) =
                                    (g.pr_title_input.clone(), g.pr_body_input.clone());
                                t_in.update(cx, |i, cx| i.clean(window, cx));
                                b_in.update(cx, |i, cx| i.clean(window, cx));
                            }
                            this.review_ui.review_action_notice = format!("Created PR: {url}");
                            this.refresh_github_panel(cx);
                        }
                        Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                        Err(err) => this.gh.gh_error = err.to_string(),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn prepare_forked_session(
        &mut self,
        source: &Session,
        new_id: &str,
        cx: &mut Context<Self>,
    ) -> Session {
        let _ = cx;
        let mut forked = source.fork(new_id.to_string(), self.session.engine);
        let existing_titles: Vec<&str> = self
            .conversations
            .iter()
            .map(|c| c.title.as_str())
            .chain(std::iter::once(self.session.title.as_str()))
            .collect();
        forked.title = cnx_runtime::next_numbered_fork_title(
            &source.title,
            &existing_titles,
            self.language == Language::Chinese,
        );
        #[cfg(feature = "codex-harness")]
        if let (Some(src_tid), Some(bin)) = (
            source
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
            let ws = source
                .worktree_path
                .as_ref()
                .map(PathBuf::from)
                .or_else(|| source.cwd.as_ref().map(PathBuf::from))
                .unwrap_or_else(|| self.active_workspace_dir());
            let target_sid = new_id.to_string();
            let task = self.runtime.spawn(async move {
                cnx_runtime::fork_codex_thread_via_app_server(&bin, &ws, &src_tid).await
            });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(forked_tid)) = task.await {
                    let _ = this.update(cx, |this, cx| {
                        if this.session.id == target_sid {
                            this.session.codex_thread_id = Some(forked_tid.clone());
                            this.persist_active_session();
                        }
                        if let Some(hist) = this.session_history.get_mut(&target_sid) {
                            hist.codex_thread_id = Some(forked_tid);
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        forked
    }

    pub(crate) fn toggle_activity_view_action(&mut self, cx: &mut Context<Self>) {
        self.sidebar.selected_nav = if self.sidebar.selected_nav == "activity" {
            "chat"
        } else {
            "activity"
        };
        self.settings_ui.show_settings = false;
        cx.notify();
    }

    pub(crate) fn open_project_picker_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_project(None, window, cx);
    }

    pub(crate) fn cycle_model_quick_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let enabled: Vec<_> = self
            .provider_ui
            .provider_registry
            .enabled_models()
            .into_iter()
            .map(|m| m.key.clone())
            .collect();
        if enabled.len() >= 2 {
            let active_key = self
                .provider_ui
                .provider_registry
                .active_model()
                .map(|m| m.key.clone());
            let cur_pos = active_key
                .as_deref()
                .and_then(|ak| enabled.iter().position(|k| k == ak))
                .or_else(|| {
                    enabled.iter().position(|k| {
                        k == &self.model_identifier
                            || k.ends_with(&format!(":{}", self.model_identifier))
                    })
                })
                .unwrap_or(0);
            let next_key = enabled[(cur_pos + 1) % enabled.len()].clone();
            self.select_managed_model(&next_key, window, cx);
        } else {
            let cur_pos = crate::MODELS
                .iter()
                .position(|(_, id)| *id == self.model_identifier)
                .unwrap_or(0);
            let (_, next_id) = crate::MODELS[(cur_pos + 1) % crate::MODELS.len()];
            self.sync_active_session_to_global_model(None);
            self.model_identifier = next_id.to_string();
            self.preferences.model = next_id.to_string();
            self.apply_reasoning_effort_for_model(next_id);
            self.persist_active_session();
        }
        self.status_message = if self.language == Language::Chinese {
            format!("已切换模型：{}", self.model_identifier)
        } else {
            format!("Model: {}", self.model_identifier)
        };
        cx.notify();
    }

    pub(crate) fn edit_prompt_external_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_draft = self.input_state.read(cx).value().to_string();
        let sid = self.session.id.clone();
        let sid_worker = sid.clone();
        let preferred = self.preferences.preferred_open_target.clone();
        self.status_message = self
            .tr(
                "已在外部编辑器打开提示词（保存关闭后自动回填）...",
                "Editing prompt in external editor (save & close to apply)...",
            )
            .into();
        cx.notify();

        let worker = self
            .runtime
            .spawn_blocking(move || -> anyhow::Result<String> {
                let tmp_path = std::env::temp_dir().join(format!("codex-prompt-{sid_worker}.md"));
                std::fs::write(&tmp_path, &current_draft)?;
                let editor_raw = std::env::var("VISUAL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        std::env::var("EDITOR")
                            .ok()
                            .filter(|s| !s.trim().is_empty())
                    })
                    .unwrap_or_else(|| match preferred.as_deref() {
                        Some("vscode") => "code --wait".into(),
                        Some("cursor") => "cursor --wait".into(),
                        Some("windsurf") => "windsurf --wait".into(),
                        Some("zed") => "zed --wait".into(),
                        _ if cfg!(target_os = "macos") => "open -W -t".into(),
                        _ => "vi".into(),
                    });
                let parts: Vec<&str> = editor_raw.split_whitespace().collect();
                if let Some((program, args)) = parts.split_first() {
                    let mut cmd = std::process::Command::new(program);
                    cnx_protocol::process::hide_std_console_window(&mut cmd);
                    cmd.args(args).arg(&tmp_path);
                    let _ = cmd.status();
                }
                let updated = std::fs::read_to_string(&tmp_path).unwrap_or(current_draft);
                let _ = std::fs::remove_file(&tmp_path);
                Ok(updated)
            });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(updated)) = worker.await {
                let _ = cx.update_window(win, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.input_state.update(cx, |input, cx| {
                            input.set_value(updated.clone(), window, cx);
                        });
                        this.draft_state.drafts.insert(sid, updated);
                        this.focus_composer(window, cx);
                        this.status_message = this
                            .tr(
                                "已从外部编辑器同步提示词",
                                "Updated prompt from external editor",
                            )
                            .into();
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    pub(crate) fn set_workbench_mode_action(
        &mut self,
        mode: cnx_runtime::WorkbenchMode,
        cx: &mut Context<Self>,
    ) {
        self.preferences.workbench_mode = mode;
        if mode == cnx_runtime::WorkbenchMode::OfficeResearch {
            self.overlay_ui.right_panel_tab = RightPanelTab::Files;
            self.review_ui.review_action_notice.clear();
        }
        self.persist_active_session();
        let lbl = if self.language == Language::Chinese {
            mode.label_zh()
        } else {
            mode.label_en()
        };
        self.status_message = if self.language == Language::Chinese {
            format!("已切换工作台模式：{lbl}")
        } else {
            format!("Switched workbench mode: {lbl}")
        };
        cx.notify();
    }

    pub(crate) fn set_reply_language_action(
        &mut self,
        lang: cnx_runtime::ReplyLanguage,
        cx: &mut Context<Self>,
    ) {
        self.preferences.reply_language = lang;
        self.persist_active_session();
        let lbl = if self.language == Language::Chinese {
            lang.label_zh()
        } else {
            lang.label_en()
        };
        self.status_message = if self.language == Language::Chinese {
            format!("已设置代理回复语言：{lbl}")
        } else {
            format!("Set assistant reply language: {lbl}")
        };
        cx.notify();
    }

    pub(crate) fn set_session_approvals_reviewer_action(
        &mut self,
        mode: Option<cnx_runtime::ApprovalsReviewerMode>,
        cx: &mut Context<Self>,
    ) {
        self.session.approvals_reviewer_override = mode.map(|m| m.as_slug().to_string());
        if let Some(m) = mode {
            self.preferences.approvals_reviewer = m;
        }
        self.persist_active_session();
        let eff = mode.unwrap_or(self.preferences.approvals_reviewer);
        let lbl = if self.language == Language::Chinese {
            eff.label_zh()
        } else {
            eff.label_en()
        };
        self.status_message = if self.language == Language::Chinese {
            format!("审批复核策略已更新：{lbl}")
        } else {
            format!("Approvals reviewer updated: {lbl}")
        };
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn toggle_quota_auto_resume_action(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let mut next_val = self.preferences.auto_resume_on_quota_reset;
        if let Some(qp) = self
            .task_states
            .get_mut(session_id)
            .and_then(|st| st.quota_pause.as_mut())
        {
            if qp.auto_resumable {
                qp.auto_resume_enabled = !qp.auto_resume_enabled;
                next_val = qp.auto_resume_enabled;
            }
        }
        self.preferences.auto_resume_on_quota_reset = next_val;
        self.persist_active_session();
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn dismiss_quota_pause_card_action(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(st) = self.task_states.get_mut(session_id) {
            st.quota_pause = None;
        }
        self.persist_active_session();
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn resume_quota_paused_session_now_action(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let now_ms = desktop_state::now().saturating_mul(1000);
        let cleared = self
            .task_states
            .get_mut(session_id)
            .is_some_and(|st| st.clear_quota_pause_and_resume(now_ms));
        if !cleared {
            return;
        }
        if self.session.id == session_id {
            self.run_error = None;
        }
        if !self.is_session_executing(session_id) {
            let has_queued = self
                .follow_up_queues
                .get(session_id)
                .is_some_and(|q| !q.is_empty());
            if has_queued {
                self.drain_next_queued_prompt(session_id, cx);
            } else if self.session.id == session_id {
                let objective = self
                    .task_states
                    .get(session_id)
                    .and_then(|st| st.goal.as_ref())
                    .map(|g| g.objective.clone());
                if let Some(obj) = objective.filter(|s| !s.trim().is_empty()) {
                    self.submit_prompt(
                        format!("Quota window reset; resume active objective from the latest checkpoint: {obj}"),
                        cx,
                    );
                }
            }
        }
        self.persist_active_session();
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn check_due_quota_auto_resumes(&mut self, cx: &mut Context<Self>) {
        let now_ms = desktop_state::now().saturating_mul(1000);
        let due_ids: Vec<String> = self
            .task_states
            .iter()
            .filter(|(_, st)| st.should_auto_resume_quota_pause(now_ms))
            .map(|(sid, _)| sid.clone())
            .collect();
        for sid in due_ids {
            self.resume_quota_paused_session_now_action(&sid, cx);
        }
    }

    pub(crate) fn run_workspace_design_audit_action(
        &mut self,
        auto_fix: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let mut target_files = self.review.files.clone();
        if target_files.is_empty() {
            if let Some(sel) = self.review.selected.clone() {
                target_files.push(sel);
            }
        }
        let report =
            cnx_runtime::design_audit::audit_workspace_design_system(&ws, &target_files, &[]);
        let count = report.findings.len();
        let fix_prompt = cnx_runtime::design_audit::build_design_fix_prompt(&report);
        self.overlay_ui.last_design_audit = Some(report);
        if auto_fix && count > 0 {
            if let Some(win) = window {
                self.input_state.update(cx, |inp, cx| {
                    inp.set_value(fix_prompt.clone(), win, cx);
                    inp.focus(win, cx);
                });
            }
            self.draft_state
                .drafts
                .insert(self.session.id.clone(), fix_prompt);
        }
        self.status_message = if self.language == Language::Chinese {
            format!("设计规范与无障碍巡检完成：发现 {count} 项问题")
        } else {
            format!("Design-system & a11y audit finished: {count} finding(s)")
        };
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn attach_external_file_to_active_session(
        &mut self,
        raw_path: &str,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        let p = PathBuf::from(raw_path.trim());
        if !p.is_file() {
            return Err(format!("File does not exist: {}", p.display()));
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif");
        let sid = self.session.id.clone();
        if is_image {
            let bytes = std::fs::read(&p).map_err(|e| format!("Failed reading image: {e}"))?;
            if bytes.len() > 20 * 1024 * 1024 {
                return Err("Image attachment exceeds 20 MiB limit".into());
            }
            let mime = match ext.as_str() {
                "png" => "image/png",
                "webp" => "image/webp",
                "gif" => "image/gif",
                _ => "image/jpeg",
            }
            .to_string();
            let (w, h) = cnx_runtime::tools::desktop::parse_png_dimensions(&bytes);
            self.draft_state.draft_images.entry(sid).or_default().push(
                cnx_runtime::ImageAttachment {
                    mime_type: mime,
                    data_base64: BASE64.encode(&bytes),
                    width: w,
                    height: h,
                },
            );
            self.persist_active_session();
            self.status_message = if self.language == Language::Chinese {
                format!("已将图片附加到当前会话：{}", p.display())
            } else {
                format!("Attached image to active session: {}", p.display())
            };
            self.notify_composer(cx);
            cx.notify();
            return Ok("image".into());
        }

        let ws = self.active_workspace_dir();
        let display_ref = if let Ok(rel) = p.strip_prefix(&ws) {
            rel.to_string_lossy().replace('\\', "/")
        } else {
            p.to_string_lossy().to_string()
        };
        let list = self.draft_state.draft_files.entry(sid).or_default();
        if !list.contains(&display_ref) {
            list.push(display_ref.clone());
        }
        self.persist_active_session();
        self.status_message = if self.language == Language::Chinese {
            format!("已通过系统打开方式附加文件：{display_ref}")
        } else {
            format!("Attached file to active session: {display_ref}")
        };
        self.notify_composer(cx);
        cx.notify();
        Ok("file".into())
    }

    pub(crate) fn enter_crash_safe_mode_action(&mut self, cx: &mut Context<Self>) {
        self.overlay_ui.crash_sentinel =
            cnx_app::crash_sentinel::enter_safe_mode_in_root(&desktop_state::state_root());
        for (server_id, _, _, connected) in self.mcp_manager.server_summaries() {
            if connected {
                self.mcp_manager.disconnect_server(&server_id);
            }
        }
        self.status_message = self
            .tr(
                "已进入安全恢复模式（仅本次运行暂停重型外部 MCP 服务与非信任工作区钩子，现有对话与文件不受影响）",
                "Safe Mode active (external MCP servers and untrusted hooks paused for this run; chats and files unaffected)",
            )
            .into();
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn exit_crash_safe_mode_action(&mut self, cx: &mut Context<Self>) {
        self.overlay_ui.crash_details_expanded = false;
        self.overlay_ui.crash_sentinel =
            cnx_app::crash_sentinel::acknowledge_safe_mode_recovery_in_root(
                &desktop_state::state_root(),
            );
        let saved: Vec<_> = self
            .preferences
            .mcp_servers
            .iter()
            .filter(|s| s.enabled)
            .cloned()
            .collect();
        for preset in saved {
            self.mount_mcp_preset(preset, cx);
        }
        let msg = self
            .tr(
                "已退出安全恢复模式，已恢复外部扩展服务与工作区钩子。",
                "Exited Safe Mode; external MCP servers and workspace hooks restored.",
            )
            .to_string();
        self.status_message = msg.clone();
        self.push_toast(
            crate::toast_stack::ToastKind::Success,
            self.tr("已退出安全模式", "Safe Mode Exited").to_string(),
            Some(msg),
            cx,
        );
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn dismiss_crash_safe_mode_banner_action(&mut self, cx: &mut Context<Self>) {
        self.overlay_ui.crash_details_expanded = false;
        self.overlay_ui.crash_sentinel =
            cnx_app::crash_sentinel::acknowledge_safe_mode_recovery_in_root(
                &desktop_state::state_root(),
            );
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn bulk_cleanup_projects_action(
        &mut self,
        paths: Vec<PathBuf>,
        opts: desktop_state::BulkProjectCleanupOptions,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<desktop_state::BulkProjectCleanupReport> {
        let report = desktop_state::cleanup_projects_data_in_root(
            &desktop_state::state_root(),
            &paths,
            opts,
        )?;
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
        Ok(report)
    }
}
