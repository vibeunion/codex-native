use super::*;

impl PiDesktopApp {
    pub(crate) fn cached_subagent_profiles(
        &self,
        cx: &mut Context<Self>,
    ) -> (u64, ui_state::SubagentProfilesData) {
        use std::hash::{Hash, Hasher};
        let extra_agent_dirs = self.active_plugin_agent_dirs();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.workspace_dir.hash(&mut h);
        extra_agent_dirs.hash(&mut h);
        let dirs_sig = h.finish();
        let now = std::time::Instant::now();
        let ttl = std::time::Duration::from_secs(8);

        let (needs_spawn, version, result) = {
            let mut cache = self.caches.subagent_profiles_cache.borrow_mut();
            if let Some(entry) = cache
                .as_mut()
                .filter(|c| c.workspace == self.workspace_dir && c.dirs_sig == dirs_sig)
            {
                if now.duration_since(entry.fetched_at) < ttl || entry.refreshing {
                    (false, entry.version, Arc::clone(&entry.data))
                } else {
                    entry.refreshing = true;
                    (true, entry.version, Arc::clone(&entry.data))
                }
            } else {
                let next_ver = cache.as_ref().map_or(1, |c| c.version.wrapping_add(1));
                let empty = Arc::new((Vec::new(), Vec::new()));
                *cache = Some(CachedSubagentProfiles {
                    workspace: self.workspace_dir.clone(),
                    dirs_sig,
                    fetched_at: now,
                    refreshing: true,
                    version: next_ver,
                    data: Arc::clone(&empty),
                });
                (true, next_ver, empty)
            }
        };

        if needs_spawn {
            let ws_bg = self.workspace_dir.clone();
            let ws_done = ws_bg.clone();
            let extra_bg = extra_agent_dirs;
            cx.spawn(async move |this, cx| {
                let loaded = cx
                    .background_executor()
                    .spawn(async move {
                        let home = cnx_runtime::workspace_context::user_home_dir();
                        cnx_runtime::workspace_context::discover_subagent_profiles_with_extra_dirs(
                            &ws_bg,
                            home.as_deref(),
                            &extra_bg,
                        )
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let mut cache = this.caches.subagent_profiles_cache.borrow_mut();
                    let next_ver = cache.as_ref().map_or(1, |c| c.version.wrapping_add(1));
                    let matches = cache
                        .as_ref()
                        .is_some_and(|c| c.workspace == ws_done && c.dirs_sig == dirs_sig);
                    if matches {
                        *cache = Some(CachedSubagentProfiles {
                            workspace: ws_done,
                            dirs_sig,
                            fetched_at: std::time::Instant::now(),
                            refreshing: false,
                            version: next_ver,
                            data: Arc::new(loaded),
                        });
                        cx.notify();
                    }
                });
            })
            .detach();
        }

        (version, result)
    }

    pub(crate) fn invalidate_subagent_profiles_cache(&self) {
        *self.caches.subagent_profiles_cache.borrow_mut() = None;
        *self.caches.composer_popup_cache.borrow_mut() = None;
    }

    pub(crate) fn cached_general_context_summary(
        &self,
        cx: &mut Context<Self>,
    ) -> (Vec<String>, bool) {
        let now = std::time::Instant::now();
        let ttl = std::time::Duration::from_secs(8);
        let (needs_spawn, labels, has_ignore) = {
            let mut cache = self.caches.general_context_cache.borrow_mut();
            if let Some(entry) = cache.as_mut().filter(|c| c.workspace == self.workspace_dir) {
                if now.duration_since(entry.fetched_at) < ttl || entry.refreshing {
                    (false, entry.labels.clone(), entry.has_ignore)
                } else {
                    entry.refreshing = true;
                    (true, entry.labels.clone(), entry.has_ignore)
                }
            } else {
                *cache = Some(CachedGeneralContext {
                    workspace: self.workspace_dir.clone(),
                    fetched_at: now,
                    refreshing: true,
                    labels: Vec::new(),
                    has_ignore: false,
                });
                (true, Vec::new(), false)
            }
        };

        if needs_spawn {
            let ws_bg = self.workspace_dir.clone();
            let ws_done = ws_bg.clone();
            cx.spawn(async move |this, cx| {
                let (loaded_labels, loaded_ignore) = cx
                    .background_executor()
                    .spawn(async move {
                        let instructions =
                            cnx_runtime::workspace_context::discover_instructions(&ws_bg);
                        let ignore_rules =
                            cnx_runtime::workspace_context::load_ignore_rules(&ws_bg);
                        let labels: Vec<String> =
                            instructions.into_iter().map(|i| i.label).collect();
                        (labels, !ignore_rules.is_empty())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let mut cache = this.caches.general_context_cache.borrow_mut();
                    if cache.as_ref().is_some_and(|c| c.workspace == ws_done) {
                        *cache = Some(CachedGeneralContext {
                            workspace: ws_done,
                            fetched_at: std::time::Instant::now(),
                            refreshing: false,
                            labels: loaded_labels,
                            has_ignore: loaded_ignore,
                        });
                        cx.notify();
                    }
                });
            })
            .detach();
        }

        (labels, has_ignore)
    }

    pub(crate) fn invalidate_general_context_cache(&self) {
        *self.caches.general_context_cache.borrow_mut() = None;
    }

    pub(crate) fn cached_workspace_trust_report(
        &self,
        ws: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Arc<workspace_trust::WorkspaceTrustReport> {
        let now = std::time::Instant::now();
        let ttl = std::time::Duration::from_secs(8);
        let (needs_spawn, report) = {
            let mut cache = self.caches.workspace_trust_cache.borrow_mut();
            if let Some(entry) = cache.as_mut().filter(|c| c.workspace == ws) {
                if now.duration_since(entry.fetched_at) < ttl || entry.refreshing {
                    (false, Arc::clone(&entry.report))
                } else {
                    entry.refreshing = true;
                    (true, Arc::clone(&entry.report))
                }
            } else {
                let empty = Arc::new(workspace_trust::WorkspaceTrustReport::default());
                *cache = Some(CachedWorkspaceTrust {
                    workspace: ws.to_path_buf(),
                    fetched_at: now,
                    refreshing: true,
                    report: Arc::clone(&empty),
                });
                (true, empty)
            }
        };

        if needs_spawn {
            let ws_bg = ws.to_path_buf();
            let ws_done = ws_bg.clone();
            cx.spawn(async move |this, cx| {
                let loaded = cx
                    .background_executor()
                    .spawn(async move { workspace_trust::inspect_workspace_risks(&ws_bg) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let mut cache = this.caches.workspace_trust_cache.borrow_mut();
                    if let Some(entry) = cache.as_mut().filter(|c| c.workspace == ws_done) {
                        let changed = entry.report.as_ref() != &loaded;
                        entry.report = Arc::new(loaded);
                        entry.fetched_at = std::time::Instant::now();
                        entry.refreshing = false;
                        if changed {
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }

        report
    }

    pub(crate) fn invalidate_workspace_trust_cache(&self) {
        *self.caches.workspace_trust_cache.borrow_mut() = None;
    }

    pub(crate) fn cached_disk_skills(
        &self,
        cx: &mut Context<Self>,
    ) -> Arc<Vec<cnx_runtime::skills::DiskSkillEntry>> {
        let ws = self.active_workspace_dir();
        let now = std::time::Instant::now();
        let ttl = std::time::Duration::from_secs(8);
        let (needs_spawn, entries) = {
            let mut cache = self.caches.disk_skills_cache.borrow_mut();
            if let Some(entry) = cache.as_mut().filter(|c| c.workspace == ws) {
                if now.duration_since(entry.fetched_at) < ttl || entry.refreshing {
                    (false, Arc::clone(&entry.entries))
                } else {
                    entry.refreshing = true;
                    (true, Arc::clone(&entry.entries))
                }
            } else {
                let empty = Arc::new(Vec::new());
                *cache = Some(CachedDiskSkills {
                    workspace: ws.clone(),
                    fetched_at: now,
                    refreshing: true,
                    entries: Arc::clone(&empty),
                });
                (true, empty)
            }
        };

        if needs_spawn {
            let ws_bg = ws.clone();
            let ws_done = ws;
            cx.spawn(async move |this, cx| {
                let mut loaded = cx
                    .background_executor()
                    .spawn(async move {
                        let home = cnx_runtime::workspace_context::user_home_dir();
                        cnx_runtime::skills::discover_disk_skill_entries(&ws_bg, home.as_deref())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.skill_i18n_cache.apply_to_disk_entries(&mut loaded);
                    let mut cache = this.caches.disk_skills_cache.borrow_mut();
                    if let Some(entry) = cache.as_mut().filter(|c| c.workspace == ws_done) {
                        let changed = entry.entries.len() != loaded.len()
                            || entry.entries.iter().zip(loaded.iter()).any(|(a, b)| {
                                a.file_path != b.file_path
                                    || a.name != b.name
                                    || a.name_en != b.name_en
                                    || a.description != b.description
                                    || a.description_en != b.description_en
                            });
                        entry.entries = Arc::new(loaded);
                        entry.fetched_at = std::time::Instant::now();
                        entry.refreshing = false;
                        if changed {
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }

        entries
    }

    pub(crate) fn invalidate_disk_skills_cache(&self) {
        *self.caches.disk_skills_cache.borrow_mut() = None;
    }

    pub(crate) fn cached_workspace_hooks(
        &self,
        cx: &mut Context<Self>,
    ) -> Arc<Vec<cnx_runtime::HookConfig>> {
        let ws = self.active_workspace_dir();
        let now = std::time::Instant::now();
        let ttl = std::time::Duration::from_secs(8);
        let (needs_spawn, hooks) = {
            let mut cache = self.caches.workspace_hooks_cache.borrow_mut();
            if let Some(entry) = cache.as_mut().filter(|c| c.workspace == ws) {
                if now.duration_since(entry.fetched_at) < ttl || entry.refreshing {
                    (false, Arc::clone(&entry.hooks))
                } else {
                    entry.refreshing = true;
                    (true, Arc::clone(&entry.hooks))
                }
            } else {
                let empty = Arc::new(Vec::new());
                *cache = Some(CachedWorkspaceHooks {
                    workspace: ws.clone(),
                    fetched_at: now,
                    refreshing: true,
                    hooks: Arc::clone(&empty),
                });
                (true, empty)
            }
        };

        if needs_spawn {
            let ws_bg = ws.clone();
            let ws_done = ws;
            cx.spawn(async move |this, cx| {
                let loaded = cx
                    .background_executor()
                    .spawn(async move { cnx_runtime::hooks::load_workspace_hooks(&ws_bg) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let mut cache = this.caches.workspace_hooks_cache.borrow_mut();
                    if let Some(entry) = cache.as_mut().filter(|c| c.workspace == ws_done) {
                        let changed = entry.hooks.len() != loaded.len()
                            || entry.hooks.iter().zip(loaded.iter()).any(|(a, b)| {
                                a.id != b.id
                                    || a.name != b.name
                                    || a.command != b.command
                                    || a.enabled != b.enabled
                                    || a.block_on_failure != b.block_on_failure
                            });
                        entry.hooks = Arc::new(loaded);
                        entry.fetched_at = std::time::Instant::now();
                        entry.refreshing = false;
                        if changed {
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }

        hooks
    }

    pub(crate) fn invalidate_workspace_hooks_cache(&self) {
        *self.caches.workspace_hooks_cache.borrow_mut() = None;
        *self.caches.hook_trust_cache.borrow_mut() = None;
    }

    pub(crate) fn cached_hook_trust_entries(
        &self,
        cx: &mut Context<Self>,
    ) -> Arc<Vec<ui_state::HookTrustAuditEntry>> {
        use std::hash::{Hash, Hasher};
        let ws = self.active_workspace_dir();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.preferences.enforce_hook_hash_trust.hash(&mut h);
        self.preferences.trusted_hook_hashes.len().hash(&mut h);
        let mut hash_acc = 0u64;
        for (k, v) in &self.preferences.trusted_hook_hashes {
            let mut kh = std::collections::hash_map::DefaultHasher::new();
            k.hash(&mut kh);
            v.hash(&mut kh);
            hash_acc = hash_acc.wrapping_add(kh.finish());
        }
        hash_acc.hash(&mut h);
        self.policy_hooks.lifecycle_hooks.len().hash(&mut h);
        for hk in &self.policy_hooks.lifecycle_hooks {
            hk.id.hash(&mut h);
            hk.command.hash(&mut h);
            hk.enabled.hash(&mut h);
        }
        let plugin_hooks: Vec<cnx_runtime::HookConfig> = self
            .codex_eco
            .codex_plugins
            .as_ref()
            .map(|snap| snap.active_hooks(&self.preferences.codex_plugin_overrides))
            .unwrap_or_default();
        plugin_hooks.len().hash(&mut h);
        for hk in &plugin_hooks {
            hk.id.hash(&mut h);
            hk.command.hash(&mut h);
        }
        let config_sig = h.finish();

        let now = std::time::Instant::now();
        let ttl = std::time::Duration::from_secs(8);
        let (needs_spawn, entries) = {
            let mut cache = self.caches.hook_trust_cache.borrow_mut();
            if let Some(entry) = cache
                .as_mut()
                .filter(|c| c.workspace == ws && c.config_sig == config_sig)
            {
                if now.duration_since(entry.fetched_at) < ttl || entry.refreshing {
                    (false, Arc::clone(&entry.entries))
                } else {
                    entry.refreshing = true;
                    (true, Arc::clone(&entry.entries))
                }
            } else {
                let prev = cache
                    .as_ref()
                    .filter(|c| c.workspace == ws)
                    .map(|c| Arc::clone(&c.entries))
                    .unwrap_or_else(|| Arc::new(Vec::new()));
                *cache = Some(ui_state::CachedHookTrustEntries {
                    workspace: ws.clone(),
                    config_sig,
                    fetched_at: now,
                    refreshing: true,
                    entries: Arc::clone(&prev),
                });
                (true, prev)
            }
        };

        if needs_spawn {
            let ws_bg = ws.clone();
            let ws_done = ws;
            let policy = self.current_hook_execution_policy(&self.session.id);
            let lifecycle_hooks = self.policy_hooks.lifecycle_hooks.clone();
            cx.spawn(async move |this, cx| {
                let loaded = cx
                    .background_executor()
                    .spawn(async move {
                        interactions::parity_v12_actions::evaluate_hook_trust_entries_blocking(
                            &ws_bg,
                            &policy,
                            &lifecycle_hooks,
                            &plugin_hooks,
                        )
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let mut cache = this.caches.hook_trust_cache.borrow_mut();
                    if let Some(entry) = cache
                        .as_mut()
                        .filter(|c| c.workspace == ws_done && c.config_sig == config_sig)
                    {
                        let changed = entry.entries.as_ref() != &loaded;
                        entry.entries = Arc::new(loaded);
                        entry.fetched_at = std::time::Instant::now();
                        entry.refreshing = false;
                        if changed {
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }

        entries
    }

    pub(crate) fn invalidate_hook_trust_cache(&self) {
        *self.caches.hook_trust_cache.borrow_mut() = None;
    }

    pub(crate) fn cached_persisted_subagent_runs(
        &self,
        cx: &mut Context<Self>,
    ) -> Arc<Vec<cnx_runtime::PersistedSubagentRun>> {
        let now = std::time::Instant::now();
        let ttl = std::time::Duration::from_secs(2);
        let (needs_spawn, runs) = {
            let mut cache = self.caches.subagent_runs_cache.borrow_mut();
            if let Some(entry) = cache.as_mut() {
                if now.duration_since(entry.fetched_at) < ttl || entry.refreshing {
                    (false, Arc::clone(&entry.runs))
                } else {
                    entry.refreshing = true;
                    (true, Arc::clone(&entry.runs))
                }
            } else {
                let empty = Arc::new(Vec::new());
                *cache = Some(ui_state::CachedPersistedSubagentRuns {
                    fetched_at: now,
                    refreshing: true,
                    runs: Arc::clone(&empty),
                });
                (true, empty)
            }
        };

        if needs_spawn {
            cx.spawn(async move |this, cx| {
                let loaded = cx
                    .background_executor()
                    .spawn(async move { cnx_runtime::list_persisted_subagent_runs(16) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let mut cache = this.caches.subagent_runs_cache.borrow_mut();
                    if let Some(entry) = cache.as_mut() {
                        let changed = entry.runs.len() != loaded.len()
                            || entry.runs.iter().zip(loaded.iter()).any(|(a, b)| {
                                a.worker_id != b.worker_id
                                    || a.updated_at != b.updated_at
                                    || a.status != b.status
                                    || a.messages.len() != b.messages.len()
                            });
                        entry.runs = Arc::new(loaded);
                        entry.fetched_at = std::time::Instant::now();
                        entry.refreshing = false;
                        if changed {
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }

        runs
    }

    pub(crate) fn invalidate_workspace_file_cache(&mut self) {
        self.ws_index.workspace_files_loaded = false;
        *self.caches.file_tree_cache.borrow_mut() = None;
        *self.caches.file_preview_cache.borrow_mut() = None;
        *self.caches.workspace_git_tree_cache.borrow_mut() = None;
        *self.caches.workspace_mcp_scan_cache.borrow_mut() = None;
        *self.caches.composer_popup_cache.borrow_mut() = None;
        self.caches.assistant_segment_cache.borrow_mut().clear();
    }
}
