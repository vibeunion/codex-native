use super::*;

impl PiDesktopApp {
    pub fn merge_github_pr_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let strategy = self.gh.pr_merge_strategy;
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::merge_pr(&ws, pr_number, strategy, true, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_ui.review_action_notice =
                            format!("Merged PR #{pr_number} ({})", strategy.label());
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn load_pr_annotations_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_pr_check_annotations(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(anns)) => {
                        let count = anns.len();
                        this.gh.gh_pr_annotations.insert(pr_number, anns);
                        this.review_ui.review_action_notice =
                            format!("PR #{pr_number}: {count} CI check annotation(s)");
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn mark_pr_ready_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::mark_pr_ready(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_ui.review_action_notice =
                            format!("Marked PR #{pr_number} ready for review");
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn rerun_failed_workflow_action(&mut self, run_id: u64, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::rerun_failed_workflow(&ws, run_id, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.gh.gh_actions_notice =
                            format!("Requested rerun for failed jobs in run #{run_id}");
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn create_github_issue_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        self.ensure_github_inputs(window, cx);
        let Some(gh_inputs) = self.gh.inputs.as_ref() else {
            return;
        };
        let title = gh_inputs
            .gh_new_issue_title_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if title.is_empty() {
            self.gh.gh_error = self
                .tr("请填写 Issue 标题", "Issue title cannot be empty")
                .into();
            cx.notify();
            return;
        }
        let body = gh_inputs
            .gh_new_issue_body_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let labels: Vec<String> = gh_inputs
            .gh_new_issue_labels_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let (title_in, body_in, labels_in) = (
            gh_inputs.gh_new_issue_title_input.clone(),
            gh_inputs.gh_new_issue_body_input.clone(),
            gh_inputs.gh_new_issue_labels_input.clone(),
        );
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        title_in.update(cx, |i, cx| i.clean(window, cx));
        body_in.update(cx, |i, cx| i.clean(window, cx));
        labels_in.update(cx, |i, cx| i.clean(window, cx));
        let worker = self.runtime.spawn_blocking(move || {
            github::create_github_issue(&ws, &title, &body, &labels, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(url)) => {
                        this.review_ui.review_action_notice =
                            format!("Created issue: {}", url.trim());
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn load_pr_diff_into_review(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            let diff = github::fetch_pr_diff(&ws, pr_number, &proxy);
            let revision = github::fetch_pr_head_sha(&ws, pr_number, &proxy).ok();
            (diff, revision)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok((Ok(diff), revision)) => {
                        let files = crate::review::parse_pr_diff_files(&diff);
                        let first = files.first().map(|(p, _)| p.clone());
                        if let Some((_, first_diff)) = files.first() {
                            this.review.set_diff(first_diff.clone());
                        }
                        if let Some(ref p) = first {
                            this.review.selected = Some(p.clone());
                        }
                        this.gh.active_pr_diff_number = Some(pr_number);
                        this.gh.active_pr_diff_revision =
                            revision.filter(|rev| !rev.trim().is_empty());
                        this.gh.active_pr_diff_files = files;
                        this.gh.active_pr_diff_selected = first;
                        this.record_recent_pr_number_visit(pr_number);
                        this.persist_active_session();
                        this.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                        this.review_ui.review_visible = true;
                    }
                    Ok((Err(err), _)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn select_pr_diff_file(&mut self, file: String, cx: &mut Context<Self>) {
        if let Some((_, diff)) = self
            .gh
            .active_pr_diff_files
            .iter()
            .find(|(p, _)| p == &file)
            .cloned()
        {
            self.gh.active_pr_diff_selected = Some(file.clone());
            self.review.selected = Some(file);
            self.review.set_diff(diff);
            cx.notify();
        }
    }

    pub fn close_active_pr_diff(&mut self, cx: &mut Context<Self>) {
        self.gh.active_pr_diff_number = None;
        self.gh.active_pr_diff_revision = None;
        self.gh.active_pr_diff_files.clear();
        self.gh.active_pr_diff_selected = None;
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn review_pr_with_ai(&mut self, pr: github::GhPrSummary, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let pr_number = pr.number;
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            let diff = github::fetch_pr_diff(&ws, pr_number, &proxy)?;
            anyhow::Ok(github::format_pr_ai_review_prompt(&pr, &diff))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(prompt)) => {
                        if !this.is_executing {
                            this.submit_prompt(prompt, cx);
                        }
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn save_budget_and_routing_settings(&mut self, cx: &mut Context<Self>) {
        let parse_limit = |s: String| -> f64 {
            s.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| *v > 0.0 && v.is_finite())
                .unwrap_or(0.0)
        };
        let Some(ph) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let daily_raw = ph.budget_daily_input.read(cx).value().to_string();
        let session_raw = ph.budget_session_input.read(cx).value().to_string();
        let auto_raw = ph.budget_auto_input.read(cx).value().to_string();
        let fallback_models: Vec<String> = ph
            .route_fallback_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let subagent_model = ph.route_subagent_input.read(cx).value().trim().to_string();
        let compact_model = ph.route_compact_input.read(cx).value().trim().to_string();
        let summary_model = ph.route_summary_input.read(cx).value().trim().to_string();
        let review_model = ph.route_review_input.read(cx).value().trim().to_string();
        self.preferences.budget.daily_usd_limit = parse_limit(daily_raw);
        self.preferences.budget.session_usd_limit = parse_limit(session_raw);
        self.preferences.budget.automation_usd_limit = parse_limit(auto_raw);
        self.preferences.model_routing = desktop_state::ModelRoutingConfig {
            subagent_model,
            compact_model,
            summary_model,
            review_model,
            fallback_models,
        };
        self.persist_active_session();
        self.policy_hooks.budget_notice = self
            .tr(
                "预算护栏与分层模型路由已保存。",
                "Saved budget caps & tiered model routing.",
            )
            .into();
        cx.notify();
    }

    pub fn toggle_mcp_inspector(&mut self, server_id: String, cx: &mut Context<Self>) {
        if self.mcp_ui.mcp_inspector_server_id.as_deref() == Some(server_id.as_str()) {
            self.mcp_ui.mcp_inspector_server_id = None;
        } else {
            self.mcp_ui.mcp_inspector_server_id = Some(server_id);
            self.mcp_ui.mcp_inspector_output.clear();
        }
        cx.notify();
    }

    pub fn restart_mcp_server(&mut self, server_id: &str, cx: &mut Context<Self>) {
        self.with_settings_host(None, cx, |_, _, mcp_ui, host| {
            cnx_desktop_settings::dispatch_reload_mcp_server(
                &mut mcp_ui.mcp_notice,
                Some(server_id.to_string()),
                host,
            );
        });
    }

    pub(crate) fn restart_mcp_server_inner(&mut self, server_id: &str, cx: &mut Context<Self>) {
        let Some(cfg) = self
            .preferences
            .mcp_servers
            .iter()
            .find(|s| s.id == server_id)
            .cloned()
        else {
            return;
        };
        self.mcp_manager.disconnect_server(server_id);
        self.mount_mcp_preset(cfg, cx);
    }

    pub(crate) fn toggle_mcp_server_logs_action(
        &mut self,
        server_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.mcp_ui.mcp_logs_expanded.remove(server_id) {
            self.mcp_ui.mcp_logs_expanded.insert(server_id.to_string());
            let tail = self
                .mcp_manager
                .server_stderr_tail(server_id)
                .unwrap_or_default();
            self.mcp_ui
                .mcp_logs_snapshot
                .insert(server_id.to_string(), tail);
        }
        cx.notify();
    }

    pub(crate) fn refresh_mcp_server_logs_action(
        &mut self,
        server_id: &str,
        cx: &mut Context<Self>,
    ) {
        let tail = self
            .mcp_manager
            .server_stderr_tail(server_id)
            .unwrap_or_default();
        self.mcp_ui
            .mcp_logs_snapshot
            .insert(server_id.to_string(), tail);
        cx.notify();
    }

    pub fn run_mcp_inspector_tool(&mut self, server_id: String, cx: &mut Context<Self>) {
        let Some(mcp_inputs) = self.mcp_ui.inputs.as_ref() else {
            return;
        };
        let tool_name = mcp_inputs
            .mcp_inspector_tool_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let args_raw = mcp_inputs
            .mcp_inspector_args_input
            .read(cx)
            .value()
            .to_string();
        if tool_name.is_empty() {
            self.mcp_ui.mcp_inspector_output = "Tool name is required.".into();
            cx.notify();
            return;
        }
        let args: serde_json::Value = match serde_json::from_str(args_raw.trim()) {
            Ok(v) => v,
            Err(err) => {
                self.mcp_ui.mcp_inspector_output = format!("Invalid JSON arguments: {err}");
                cx.notify();
                return;
            }
        };
        let mgr = self.mcp_manager.clone();
        self.mcp_ui.mcp_inspector_output = "Calling MCP tool...".into();
        let worker = self
            .runtime
            .spawn(async move { mgr.call_server_tool(&server_id, &tool_name, args).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp_ui.mcp_inspector_output = match res {
                    Ok(Ok(out)) => out.text,
                    Ok(Err(err)) => format!("Tool call error: {err:#}"),
                    Err(err) => format!("Task error: {err}"),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn bind_mcp_secret_env(
        &mut self,
        server_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_mcp_ui_inputs(window, cx);
        let Some(mcp_inputs) = self.mcp_ui.inputs.as_ref() else {
            return;
        };
        let env_key = mcp_inputs
            .mcp_secret_env_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let secret_name = mcp_inputs
            .mcp_secret_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if env_key.is_empty() || secret_name.is_empty() {
            return;
        }
        if let Some(srv) = self
            .preferences
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == server_id)
        {
            srv.secret_env_bindings.insert(env_key, secret_name);
            self.persist_active_session();
            if let Some(mcp_inputs) = self.mcp_ui.inputs.as_ref() {
                let (env_in, name_in) = (
                    mcp_inputs.mcp_secret_env_key_input.clone(),
                    mcp_inputs.mcp_secret_name_input.clone(),
                );
                env_in.update(cx, |i, cx| i.clean(window, cx));
                name_in.update(cx, |i, cx| i.clean(window, cx));
            }
            cx.notify();
        }
    }

    pub fn unbind_mcp_secret_env(
        &mut self,
        server_id: &str,
        env_key: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(srv) = self
            .preferences
            .mcp_servers
            .iter_mut()
            .find(|s| s.id == server_id)
        {
            srv.secret_env_bindings.remove(env_key);
            self.persist_active_session();
            cx.notify();
        }
    }

    pub fn export_review_patch_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let raw_path = self
            .review_ui
            .review_patch_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let dest = if raw_path.is_empty() {
            ws.join(".codex-review.patch")
        } else {
            let p = PathBuf::from(&raw_path);
            if p.is_absolute() {
                p
            } else {
                ws.join(p)
            }
        };
        let staged_only = self.review.mode == crate::review::ReviewMode::Staged;
        self.review_ui.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            let bytes = crate::review::export_unified_patch(&ws, staged_only, &dest).await?;
            Ok::<_, anyhow::Error>((dest, bytes))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok((path, bytes))) => {
                        this.review_ui.review_action_notice =
                            format!("Exported .patch ({bytes} B): {}", path.display());
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice =
                            format!("Export .patch failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn apply_review_patch_action(&mut self, check_only: bool, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let raw_path = self
            .review_ui
            .review_patch_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let patch_path = if raw_path.is_empty() {
            ws.join(".codex-review.patch")
        } else {
            let p = PathBuf::from(&raw_path);
            if p.is_absolute() {
                p
            } else {
                ws.join(p)
            }
        };
        self.review_ui.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            crate::review::check_and_apply_patch(&ws, &patch_path, check_only).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(summary)) => {
                        this.review_ui.review_action_notice = summary;
                        if !check_only {
                            this.refresh_review(cx);
                        }
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Patch error: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn create_review_branch_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review_ui.review_action_busy {
            return;
        }
        let branch_name = self
            .review_ui
            .review_new_branch_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if branch_name.is_empty() {
            self.review_ui.review_action_notice = self
                .tr("请输入新分支名称。", "Enter a new branch name.")
                .into();
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let worker = self.runtime.spawn(async move {
            crate::review::create_and_checkout_branch(&ws, &branch_name).await
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(created)) => {
                            this.review_ui
                                .review_new_branch_input
                                .update(cx, |i, cx| i.clean(window, cx));
                            this.review_ui.review_action_notice =
                                if this.language == Language::Chinese {
                                    format!("已创建并切换到分支 {created}")
                                } else {
                                    format!("Created and checked out branch {created}")
                                };
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => {
                            this.review_ui.review_action_notice = format!("Branch error: {err:#}")
                        }
                        Err(err) => {
                            this.review_ui.review_action_notice = format!("Task error: {err}")
                        }
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn prune_merged_branches_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let worker = self
            .runtime
            .spawn(async move { crate::review::prune_merged_local_branches(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(deleted)) => {
                        this.review_ui.review_action_notice = if deleted.is_empty() {
                            this.tr(
                                "没有可安全清理的已合并本地分支。",
                                "No merged local branches to prune.",
                            )
                            .into()
                        } else if this.language == Language::Chinese {
                            format!(
                                "已清理 {} 个已合并分支: {}",
                                deleted.len(),
                                deleted.join(", ")
                            )
                        } else {
                            format!(
                                "Pruned {} merged branch(es): {}",
                                deleted.len(),
                                deleted.join(", ")
                            )
                        };
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Prune error: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn fetch_review_remote_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let worker = self
            .runtime
            .spawn(async move { crate::review::fetch_remote(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Fetch error: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn pull_review_branch_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let worker = self
            .runtime
            .spawn(async move { crate::review::pull_current_branch(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Pull error: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn create_review_tag_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let tag_name = self
            .review_ui
            .review_new_tag_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if tag_name.is_empty() {
            self.review_ui.review_action_notice = self
                .tr("请输入 Tag 名称（如 v0.1.0）。", "Enter a tag name.")
                .into();
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let worker = self
            .runtime
            .spawn(async move { crate::review::create_git_tag(&ws, &tag_name, "").await });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(created)) => {
                            if let Some(inp) = this.review_ui.review_new_tag_input.as_ref() {
                                inp.update(cx, |i, cx| i.clean(window, cx));
                            }
                            this.review_ui.review_action_notice = format!("Created tag {created}");
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => {
                            this.review_ui.review_action_notice = format!("Tag error: {err:#}")
                        }
                        Err(err) => {
                            this.review_ui.review_action_notice = format!("Task error: {err}")
                        }
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn delete_review_tag_action(&mut self, tag_name: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let tag_label = tag_name.clone();
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let worker = self
            .runtime
            .spawn(async move { crate::review::delete_git_tag(&ws, &tag_name).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(())) => {
                        this.review_ui.review_action_notice = format!("Deleted tag {tag_label}");
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Delete tag failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn push_review_tag_action(&mut self, tag_name: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let worker = self
            .runtime
            .spawn(async move { crate::review::push_git_tag(&ws, &tag_name).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => this.review_ui.review_action_notice = msg,
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Push tag failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn append_gitignore_action(&mut self, pattern: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let pat_label = pattern.clone();
        let worker = self
            .runtime
            .spawn(async move { crate::review::append_to_gitignore(&ws, &pattern).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(true)) => {
                        this.ws_ops.file_tree_notice = format!("Added {pat_label} to .gitignore");
                        this.review_ui.review_action_notice = this.ws_ops.file_tree_notice.clone();
                        this.refresh_review(cx);
                    }
                    Ok(Ok(false)) => {
                        this.ws_ops.file_tree_notice = format!("{pat_label} already in .gitignore");
                        this.review_ui.review_action_notice = this.ws_ops.file_tree_notice.clone();
                    }
                    Ok(Err(err)) => {
                        this.ws_ops.file_tree_notice = format!(".gitignore error: {err:#}");
                    }
                    Err(err) => this.ws_ops.file_tree_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub(crate) fn sync_git_submodules_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let worker = self
            .runtime
            .spawn(async move { crate::review::sync_git_submodules(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Submodule error: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn load_agents_md_into_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let is_override = self.codex_eco.agents_md_override_mode;
        let (path, existing) =
            cnx_runtime::workspace_context::read_workspace_instruction_file(&ws, is_override);
        let text = existing.unwrap_or_else(|| {
            cnx_runtime::workspace_context::default_agents_md_template(is_override).to_string()
        });
        self.codex_eco
            .agents_md_editor_input
            .update(cx, |i, cx| i.set_value(text, window, cx));
        self.codex_eco.agents_md_notice = path.display().to_string();
        cx.notify();
    }

    pub(crate) fn scaffold_agents_md_template(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_override = self.codex_eco.agents_md_override_mode;
        let tpl =
            cnx_runtime::workspace_context::default_agents_md_template(is_override).to_string();
        self.codex_eco
            .agents_md_editor_input
            .update(cx, |i, cx| i.set_value(tpl, window, cx));
        self.codex_eco.agents_md_notice = self
            .tr("已载入默认模板（尚未保存）。", "Loaded template (unsaved).")
            .into();
        cx.notify();
    }

    pub(crate) fn save_agents_md_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let is_override = self.codex_eco.agents_md_override_mode;
        let content = self
            .codex_eco
            .agents_md_editor_input
            .read(cx)
            .value()
            .to_string();
        match cnx_runtime::workspace_context::save_workspace_instruction_file(
            &ws,
            is_override,
            &content,
        ) {
            Ok(path) => {
                self.codex_eco.agents_md_notice = format!("Saved {}", path.display());
            }
            Err(err) => {
                self.codex_eco.agents_md_notice = format!("Save failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub(crate) fn set_review_context_lines_action(&mut self, lines: usize, cx: &mut Context<Self>) {
        self.review.context_lines = lines.clamp(1, 50);
        self.refresh_review(cx);
    }

    pub(crate) fn toggle_hide_viewed_files_action(&mut self, cx: &mut Context<Self>) {
        self.review.hide_viewed = !self.review.hide_viewed;
        self.notify_review(cx);
    }

    pub(crate) fn mark_all_review_files_viewed_action(&mut self, cx: &mut Context<Self>) {
        for f in &self.review.files {
            self.review.viewed_files.insert(f.clone());
        }
        self.notify_review(cx);
    }

    pub(crate) fn clear_viewed_review_files_action(&mut self, cx: &mut Context<Self>) {
        self.review.viewed_files.clear();
        self.notify_review(cx);
    }

    pub fn undo_last_commit_soft_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { crate::review::undo_last_commit_soft(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_ui.review_action_notice = this
                            .tr(
                                "已软回退最近一次提交 (git reset --soft HEAD~1)",
                                "Soft reset HEAD~1 complete",
                            )
                            .into();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Undo failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn amend_last_commit_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let msg = self
            .review_ui
            .review_commit_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { crate::review::amend_commit(&ws, &msg).await });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(out)) => {
                            this.review_ui
                                .review_commit_input
                                .update(cx, |i, cx| i.clean(window, cx));
                            this.review_ui.review_action_notice = if out.is_empty() {
                                "Amended last commit".into()
                            } else {
                                out
                            };
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => {
                            this.review_ui.review_action_notice = format!("Amend failed: {err:#}")
                        }
                        Err(err) => {
                            this.review_ui.review_action_notice = format!("Task error: {err}")
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn preview_stash_diff_action(&mut self, reference: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let worker = self
            .runtime
            .spawn(async move { crate::review::stash_show_diff(&ws, &reference).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(diff)) => {
                        this.review_ui.stash_diff_preview = if diff.trim().is_empty() {
                            "(empty stash diff)".into()
                        } else {
                            diff
                        };
                    }
                    Ok(Err(err)) => {
                        this.review_ui.stash_diff_preview = format!("Stash diff error: {err:#}")
                    }
                    Err(err) => this.review_ui.stash_diff_preview = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Best-of-N Arena, CDP Visual Preview, CLI Handoff, Audit Log, Follow-Up Queue, IDE Extensions, PTY Direct Input, Diff Extensions & Team Config ──

    pub fn launch_best_of_n_arena(&mut self, prompt: String, cx: &mut Context<Self>) {
        let count = self.aux_ui.best_of_n.clamp(2, 4);
        let raw_models: Vec<String> = self
            .aux_ui
            .arena_models_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let base_model = self.effective_model_id();
        let arena_id = desktop_state::new_id();
        let started_at = desktop_state::now();
        let ws = self.active_workspace_dir();
        let is_git = cnx_runtime::worktree::is_git_repo(&ws);
        let mut candidates = Vec::new();

        for i in 0..count {
            let short_arena: String = arena_id.chars().take(10).collect();
            let sid = format!("arena-{short_arena}-{i}");
            let label = format!("Agent #{}", i + 1);
            let model_id = raw_models
                .get(i)
                .cloned()
                .unwrap_or_else(|| base_model.clone());
            let mut session = Session::new(
                sid.clone(),
                format!(
                    "[Arena #{}/{}] {}",
                    i + 1,
                    count,
                    prompt.chars().take(28).collect::<String>()
                ),
            );
            session.set_engine(self.preferences.engine);
            session.initiator = cnx_protocol::SessionInitiator::AgentDelegated;
            session.initiator_label = Some(format!("Arena #{}/{}", i + 1, count));
            let mut wt_path = None;
            let mut wt_branch = None;
            let mut base_branch = None;
            if is_git {
                if let Ok(info) = cnx_runtime::worktree::create_thread_worktree(&ws, &sid) {
                    if self.is_workspace_trusted(&ws) {
                        let _ = cnx_runtime::worktree::run_worktree_setup_script(&ws, &info.path);
                    }
                    session.worktree_path = Some(info.path.to_string_lossy().into_owned());
                    session.worktree_branch = Some(info.branch.clone());
                    session.base_branch = Some(info.base_branch.clone());
                    wt_path = Some(info.path);
                    wt_branch = Some(info.branch);
                    base_branch = Some(info.base_branch);
                }
            }
            self.session_summaries.insert(
                sid.clone(),
                desktop_state::SessionSummary::from_session(&session),
            );
            self.session_history.insert(sid.clone(), session);
            self.conversations.insert(
                0,
                ConversationItem {
                    id: sid.clone(),
                    title: format!("[Arena #{}] {}", i + 1, model_id),
                    is_active: false,
                },
            );
            candidates.push(desktop_state::ArenaCandidate {
                session_id: sid.clone(),
                label,
                model_id,
                worktree_path: wt_path,
                worktree_branch: wt_branch,
                base_branch,
                status: "running".into(),
                diff_summary: String::new(),
                tokens: 0,
                elapsed_secs: 0,
                files_changed: 0,
                additions: 0,
                deletions: 0,
                verification_passed: None,
                verification_badge: None,
            });
            self.submit_prompt_for_session(
                sid,
                prompt.clone(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                cx,
            );
        }

        self.aux_ui.active_arena = Some(desktop_state::ArenaRun {
            id: arena_id,
            prompt,
            started_at,
            candidates,
            keep_runner_ups: false,
            conflict_files: Vec::new(),
        });
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    pub fn select_arena_winner_action(
        &mut self,
        winner_sid: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut arena) = self.aux_ui.active_arena.take() else {
            return;
        };
        let ws = self.active_workspace_dir();
        let mut applied_msg = String::new();
        let mut encountered_conflicts: Vec<String> = Vec::new();
        for cand in &arena.candidates {
            if cand.session_id == winner_sid {
                if let (Some(wt), Some(base)) = (&cand.worktree_path, &cand.base_branch) {
                    match cnx_runtime::worktree::apply_worktree_with_conflict_detection(
                        wt, &ws, base,
                    ) {
                        Ok(outcome) if outcome.clean_applied => {
                            applied_msg = format!(
                                "Applied winner {} ({} file(s)) to {base}",
                                cand.label, outcome.applied_files
                            );
                        }
                        Ok(outcome) => {
                            encountered_conflicts = outcome.conflicted_files;
                            applied_msg = outcome.summary;
                        }
                        Err(err) => {
                            applied_msg = format!("Winner selected, apply warning: {err:#}");
                        }
                    }
                }
            } else if !arena.keep_runner_ups {
                if let Some(wt) = &cand.worktree_path {
                    let _ = cnx_runtime::worktree::remove_thread_worktree(
                        &ws,
                        wt,
                        cand.worktree_branch.as_deref(),
                        true,
                    );
                }
            }
        }
        if !encountered_conflicts.is_empty() {
            arena.conflict_files = encountered_conflicts;
            self.aux_ui.active_arena = Some(arena);
            self.review_ui.review_visible = true;
        }
        if !applied_msg.is_empty() {
            self.status_message = applied_msg;
        }
        self.refresh_review(cx);
        self.activate_conversation(&winner_sid, window, cx);
    }

    pub fn dismiss_active_arena(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.active_arena = None;
        cx.notify();
    }

    pub(crate) fn record_browser_url_history(&mut self, url: &str) {
        let trimmed = url.trim();
        if trimmed.is_empty()
            || (!trimmed.starts_with("http://") && !trimmed.starts_with("https://"))
        {
            return;
        }
        self.preferences
            .browser_url_history
            .retain(|u| !u.eq_ignore_ascii_case(trimmed));
        self.preferences
            .browser_url_history
            .insert(0, trimmed.to_string());
        self.preferences.browser_url_history.truncate(10);
        self.persist_active_session();
    }

    pub fn capture_cdp_preview_action(&mut self, cx: &mut Context<Self>) {
        self.capture_cdp_preview_with_guard(false, cx);
    }

    pub fn confirm_browser_dirty_navigation_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.aux_ui.browser_dirty_nav_confirm.take() else {
            return;
        };
        if pending == "__CLOSE__" {
            self.force_close_browser_canvas_action(cx);
        } else {
            if let Some(ref dp) = self.dev_preview.inputs {
                let target = pending.clone();
                dp.preview_url_input
                    .update(cx, |inp, cx| inp.set_value(target, window, cx));
            }
            self.capture_cdp_preview_with_guard(true, cx);
        }
    }

    pub fn capture_cdp_preview_with_guard(&mut self, force_discard: bool, cx: &mut Context<Self>) {
        if self.dev_preview.preview_cdp_busy {
            return;
        }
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
        let active_canvas_url = self.native_ui.browser_canvas.active_url();
        let switching_url = !active_canvas_url.is_empty()
            && !active_canvas_url.eq_ignore_ascii_case(&url)
            && self.dev_preview.preview_snapshot_image.is_some();
        if switching_url && !force_discard {
            let pending_target = url.clone();
            let check_worker = self
                .runtime
                .spawn(async move { cnx_runtime::check_live_cdp_preview_unsaved_changes().await });
            cx.spawn(async move |this, cx| {
                let dirty = check_worker.await.unwrap_or(false);
                let _ = this.update(cx, |this, cx| {
                    if dirty {
                        this.aux_ui.browser_dirty_nav_confirm = Some(pending_target);
                        cx.notify();
                    } else {
                        this.capture_cdp_preview_with_guard(true, cx);
                    }
                });
            })
            .detach();
            return;
        }
        self.aux_ui.browser_dirty_nav_confirm = None;
        self.record_browser_url_history(&url);
        let _ = self.native_ui.browser_canvas.open_or_navigate(
            &url,
            self.overlay_ui.preview_mode != PreviewInteractionMode::Interact,
        );
        let viewport = self.dev_preview.preview_viewport;
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        self.dev_preview.preview_cdp_busy = true;
        self.dev_preview.dev_server_notice =
            format!("Capturing live CDP preview ({})...", viewport.label());
        let worker = self.runtime.spawn(async move {
            let cap_res = cnx_runtime::capture_cdp_preview(&url, viewport, cdp_ep.as_deref()).await;
            let tabs = cnx_runtime::list_live_cdp_tabs(cdp_ep.as_deref())
                .await
                .unwrap_or_default();
            (cap_res, tabs)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_preview.preview_cdp_busy = false;
                match res {
                    Ok((Ok(cap), tabs)) => {
                        this.dev_preview.preview_snapshot_image =
                            Self::decode_preview_image("cdp-preview.png", cap.png_bytes.clone());
                        this.dev_preview.preview_snapshot_bytes = Some(cap.png_bytes);
                        this.dev_preview.preview_console_errors = cap.console_errors;
                        this.dev_preview.preview_failed_requests = cap.failed_requests;
                        if !tabs.is_empty() {
                            this.dev_preview.preview_tabs = tabs;
                        }
                        this.dev_preview.preview_pins.clear();
                        this.dev_preview.preview_pending_pin = None;
                        this.dev_preview.preview_last_dom_hit = None;
                        this.dev_preview.preview_last_style_patch = None;
                        this.dev_preview.dev_server_notice = format!(
                            "CDP captured {} ({}x{}). Click directly on the preview canvas to pin & inspect DOM.",
                            cap.page_title, cap.width, cap.height
                        );
                    }
                    Ok((Err(err), _)) => {
                        this.dev_preview.dev_server_notice = format!("CDP capture failed: {err:#}");
                    }
                    Err(err) => {
                        this.dev_preview.dev_server_notice = format!("CDP task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn handle_preview_canvas_click(
        &mut self,
        x_norm: f32,
        y_norm: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_dev_preview_inputs(window, cx);
        let xn = x_norm.clamp(0.0, 1.0);
        let yn = y_norm.clamp(0.0, 1.0);
        self.dev_preview.preview_pending_pin = Some((xn, yn));
        let Some(dev_inputs) = self.dev_preview.inputs.as_ref() else {
            return;
        };
        let (x_in, y_in, url_in, note_in) = (
            dev_inputs.preview_pin_x_input.clone(),
            dev_inputs.preview_pin_y_input.clone(),
            dev_inputs.preview_url_input.clone(),
            dev_inputs.preview_pin_note_input.clone(),
        );
        x_in.update(cx, |i, cx| {
            i.set_value(format!("{:.0}", xn * 100.0), window, cx);
        });
        y_in.update(cx, |i, cx| {
            i.set_value(format!("{:.0}", yn * 100.0), window, cx);
        });
        let raw_url = url_in.read(cx).value().trim().to_string();
        let url = if !raw_url.is_empty() {
            raw_url
        } else {
            self.dev_preview
                .dev_server
                .snapshot()
                .detected_url
                .unwrap_or_else(|| "http://localhost:3000".into())
        };
        let viewport = self.dev_preview.preview_viewport;
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        let has_note = !note_in.read(cx).value().trim().is_empty();
        if !has_note {
            let focus = note_in.focus_handle(cx);
            window.focus(&focus, cx);
        } else {
            self.add_preview_visual_pin(window, cx);
        }
        let worker = self.runtime.spawn(async move {
            cnx_runtime::inspect_cdp_element_at(&url, xn, yn, viewport, cdp_ep.as_deref()).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Ok(hit)) = res {
                    if !hit.selector.is_empty() {
                        this.dev_preview.dev_server_notice = format!(
                            "DOM @ ({:.0}%, {:.0}%): `{}` {}",
                            xn * 100.0,
                            yn * 100.0,
                            hit.selector,
                            hit.text
                        );
                        if let Some(ref dp) = this.dev_preview.inputs {
                            let txt: String = hit.text.chars().take(120).collect();
                            let fs = hit.font_size.clone();
                            let col = hit.color.clone();
                            let bg = hit.background_color.clone();
                            let pad = hit.padding.clone();
                            dp.style_text_input
                                .update(cx, |i, cx| i.set_value(txt, window, cx));
                            dp.style_font_input
                                .update(cx, |i, cx| i.set_value(fs, window, cx));
                            dp.style_color_input
                                .update(cx, |i, cx| i.set_value(col, window, cx));
                            dp.style_bg_input
                                .update(cx, |i, cx| i.set_value(bg, window, cx));
                            dp.style_padding_input
                                .update(cx, |i, cx| i.set_value(pad, window, cx));
                        }
                        this.dev_preview.preview_last_style_patch = None;
                        this.dev_preview.preview_last_dom_hit = Some(hit);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn handoff_session_to_cli_action(&mut self, cx: &mut Context<Self>) {
        let dir = cnx_runtime::default_shared_sessions_dir();
        if let Err(err) = cnx_runtime::save_shared_session(&dir, &self.session) {
            self.codex_eco.cli_handoff_notice = format!("CLI handoff failed: {err:#}");
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        let cmd = format!(
            "cnx-cli resume {} --cd \"{}\"",
            self.session.id,
            ws.display()
        );
        cx.write_to_clipboard(ClipboardItem::new_string(cmd.clone()));
        self.codex_eco.cli_handoff_notice = if self.language == Language::Chinese {
            format!("已保存并复制终端接力命令：{cmd}")
        } else {
            format!("Saved & copied CLI resume command: {cmd}")
        };
        self.status_message = self.codex_eco.cli_handoff_notice.clone();
        cx.notify();
    }

    pub fn refresh_audit_log_action(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let (entries, events) = cx
                .background_executor()
                .spawn(async move {
                    let entries = cnx_runtime::read_audit_entries(
                        &cnx_runtime::default_audit_log_path(),
                        120,
                    );
                    let events = cnx_runtime::usage_analytics::read_usage_events(
                        &cnx_runtime::usage_analytics::default_usage_log_path(),
                        500,
                    );
                    (entries, events)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.policy_hooks.audit_entries = entries;
                this.aux_ui.usage_analytics_events = events;
                *this.caches.usage_analytics_summary_cache.borrow_mut() = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_usage_analytics(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let events = cx
                .background_executor()
                .spawn(async move {
                    cnx_runtime::usage_analytics::read_usage_events(
                        &cnx_runtime::usage_analytics::default_usage_log_path(),
                        500,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.aux_ui.usage_analytics_events = events;
                *this.caches.usage_analytics_summary_cache.borrow_mut() = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn export_usage_analytics_csv_action(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let (event_count, csv, out_path) = cx
                .background_executor()
                .spawn(async move {
                    let events = cnx_runtime::usage_analytics::read_usage_events(
                        &cnx_runtime::usage_analytics::default_usage_log_path(),
                        2000,
                    );
                    let event_count = events.len();
                    let csv = cnx_runtime::usage_analytics::export_usage_csv(&events);
                    let out_path = cnx_runtime::default_managed_data_dir()
                        .unwrap_or_else(std::env::temp_dir)
                        .join("usage_export.csv");
                    if let Some(parent) = out_path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(&out_path, &csv);
                    (event_count, csv, out_path)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(csv));
                this.aux_ui.usage_analytics_notice = if this.language == Language::Chinese {
                    format!(
                        "已导出 {} 条用量记录到剪贴板及 {}",
                        event_count,
                        out_path.display()
                    )
                } else {
                    format!(
                        "Exported {} usage events to clipboard & {}",
                        event_count,
                        out_path.display()
                    )
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn export_audit_log_csv_action(&mut self, cx: &mut Context<Self>) {
        let out_path = self
            .active_workspace_dir()
            .join(".codex-native")
            .join("audit_export.csv");
        cx.spawn(async move |this, cx| {
            let (entry_count, csv, saved_path) = cx
                .background_executor()
                .spawn(async move {
                    let entries = cnx_runtime::read_audit_entries(
                        &cnx_runtime::default_audit_log_path(),
                        1000,
                    );
                    let count = entries.len();
                    let csv = cnx_runtime::export_audit_csv(&entries);
                    if let Some(parent) = out_path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(&out_path, &csv);
                    (count, csv, out_path)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(csv));
                this.policy_hooks.audit_notice = format!(
                    "Exported {} audit entries to clipboard & {}",
                    entry_count,
                    saved_path.display()
                );
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn pop_next_queued_item(
        &mut self,
        session_id: &str,
    ) -> Option<desktop_state::QueuedPromptItem> {
        if let Some(q) = self.follow_up_queues.get_mut(session_id) {
            if !q.is_empty() {
                let idx = q
                    .iter()
                    .position(|i| i.mode == desktop_state::QueuedPromptMode::AfterTurn)
                    .unwrap_or(0);
                return Some(q.remove(idx));
            }
        }
        self.task_states
            .get_mut(session_id)
            .and_then(|s| s.next_prompt())
            .map(|text| desktop_state::QueuedPromptItem {
                id: desktop_state::new_id(),
                text,
                mode: desktop_state::QueuedPromptMode::AfterTurn,
                skills: Vec::new(),
                files: Vec::new(),
                images: Vec::new(),
                enqueued_after_message_id: None,
            })
    }

    pub(crate) fn drain_next_queued_prompt(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = self.pop_next_queued_item(session_id) else {
            return false;
        };
        self.submit_prompt_for_session(
            session_id.to_string(),
            item.text,
            item.skills,
            item.files,
            item.images,
            cx,
        );
        true
    }

    fn restore_queue_item_to_composer(
        &mut self,
        item: desktop_state::QueuedPromptItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input_state.update(cx, |i, cx| {
            i.set_value(item.text.clone(), window, cx);
            i.focus(window, cx);
        });
        if item.text.trim().is_empty() {
            self.draft_state.drafts.remove(&self.session.id);
        } else {
            self.draft_state
                .drafts
                .insert(self.session.id.clone(), item.text);
        }
        if !item.skills.is_empty() {
            let entry = self
                .draft_state
                .draft_skills
                .entry(self.session.id.clone())
                .or_default();
            for s in item.skills {
                if !entry.contains(&s) {
                    entry.push(s);
                }
            }
        }
        if !item.files.is_empty() {
            let entry = self
                .draft_state
                .draft_files
                .entry(self.session.id.clone())
                .or_default();
            for f in item.files {
                if !entry.contains(&f) {
                    entry.push(f);
                }
            }
        }
        if !item.images.is_empty() {
            self.draft_state
                .draft_images
                .entry(self.session.id.clone())
                .or_default()
                .extend(item.images);
        }
        cx.notify();
    }

    pub fn enqueue_follow_up_prompt(
        &mut self,
        mode: desktop_state::QueuedPromptMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut text = self.input_state.read(cx).value().trim().to_string();
        let sid = self.session.id.clone();
        let has_images = !self.active_draft_images().is_empty();
        let has_pasted = !self.active_draft_pasted_snippets().is_empty();
        if text.is_empty() && !has_images && !has_pasted {
            return;
        }
        self.input_state.update(cx, |i, cx| i.clean(window, cx));
        self.draft_state.drafts.remove(&sid);
        let snippets = self
            .draft_state
            .draft_pasted_snippets
            .remove(&sid)
            .unwrap_or_default();
        self.draft_state.expanded_pasted_snippet_id = None;
        if !snippets.is_empty() {
            let block = crate::ui_primitives::format_pasted_snippets_block(&snippets);
            if text.is_empty() {
                text = block;
            } else {
                text = format!("{text}\n\n{block}");
            }
        }
        let skills = self
            .draft_state
            .draft_skills
            .remove(&sid)
            .unwrap_or_default();
        let files = self
            .draft_state
            .draft_files
            .remove(&sid)
            .unwrap_or_default();
        let images = self
            .draft_state
            .draft_images
            .remove(&sid)
            .unwrap_or_default();
        let has_attachments = !skills.is_empty() || !files.is_empty() || !images.is_empty();

        if mode == desktop_state::QueuedPromptMode::SteerNow {
            if let Some(run) = self.active_runs.get(&sid) {
                if !has_attachments {
                    if let Ok(mut q) = run.steer_queue.lock() {
                        q.push_back(text);
                    }
                    self.status_message = self
                        .tr("已注入 Steer 纠偏指令", "Injected Steer instruction")
                        .into();
                    cx.notify();
                    return;
                }
                self.follow_up_queues.entry(sid).or_default().push(
                    desktop_state::QueuedPromptItem {
                        id: desktop_state::new_id(),
                        text,
                        mode: desktop_state::QueuedPromptMode::AfterTurn,
                        skills,
                        files,
                        images,
                        enqueued_after_message_id: self
                            .session
                            .messages
                            .last()
                            .map(|m| m.id.clone()),
                    },
                );
                self.status_message = self
                    .tr(
                        "含附件消息已加入队列，将在本轮结束后执行",
                        "Prompt with attachments queued for after this turn",
                    )
                    .into();
                cx.notify();
                return;
            }
        }
        self.follow_up_queues
            .entry(sid)
            .or_default()
            .push(desktop_state::QueuedPromptItem {
                id: desktop_state::new_id(),
                text,
                mode,
                skills,
                files,
                images,
                enqueued_after_message_id: self.session.messages.last().map(|m| m.id.clone()),
            });
        self.status_message = self
            .tr("已加入待执行队列", "Added to follow-up queue")
            .into();
        cx.notify();
    }

    pub fn toggle_queue_item_mode(&mut self, item_id: &str, cx: &mut Context<Self>) {
        if let Some(list) = self.follow_up_queues.get_mut(&self.session.id) {
            if let Some(item) = list.iter_mut().find(|i| i.id == item_id) {
                item.mode = match item.mode {
                    desktop_state::QueuedPromptMode::AfterTurn => {
                        desktop_state::QueuedPromptMode::SteerNow
                    }
                    desktop_state::QueuedPromptMode::SteerNow => {
                        desktop_state::QueuedPromptMode::AfterTurn
                    }
                };
                cx.notify();
            }
        }
    }

    pub fn move_queue_item(&mut self, item_id: &str, delta: isize, cx: &mut Context<Self>) {
        if let Some(list) = self.follow_up_queues.get_mut(&self.session.id) {
            if let Some(pos) = list.iter().position(|i| i.id == item_id) {
                let target =
                    (pos as isize + delta).clamp(0, list.len().saturating_sub(1) as isize) as usize;
                if target != pos {
                    let item = list.remove(pos);
                    list.insert(target, item);
                    cx.notify();
                }
            }
        }
    }

    pub fn remove_queue_item(&mut self, item_id: &str, cx: &mut Context<Self>) {
        if let Some(list) = self.follow_up_queues.get_mut(&self.session.id) {
            list.retain(|i| i.id != item_id);
            cx.notify();
        }
    }

    pub(crate) fn edit_queue_item_in_composer(
        &mut self,
        item_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let extracted = self
            .follow_up_queues
            .get_mut(&self.session.id)
            .and_then(|list| {
                list.iter()
                    .position(|i| i.id == item_id)
                    .map(|pos| list.remove(pos))
            });
        if let Some(item) = extracted {
            self.restore_queue_item_to_composer(item, window, cx);
        }
    }

    pub(crate) fn recall_last_queued_item_to_composer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let popped = self
            .follow_up_queues
            .get_mut(&self.session.id)
            .and_then(Vec::pop);
        if let Some(item) = popped {
            self.restore_queue_item_to_composer(item, window, cx);
            true
        } else {
            false
        }
    }

    pub fn merge_follow_up_queue_items(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.follow_up_queues.get_mut(&self.session.id) else {
            return;
        };
        if list.len() < 2 {
            return;
        }
        let items = std::mem::take(list);
        let mut texts = Vec::new();
        let mut skills = Vec::new();
        let mut files = Vec::new();
        let mut images = Vec::new();
        for item in items {
            let trimmed = item.text.trim();
            if !trimmed.is_empty() {
                texts.push(trimmed.to_string());
            }
            for s in item.skills {
                if !skills.contains(&s) {
                    skills.push(s);
                }
            }
            for f in item.files {
                if !files.contains(&f) {
                    files.push(f);
                }
            }
            images.extend(item.images);
        }
        list.push(desktop_state::QueuedPromptItem {
            id: desktop_state::new_id(),
            text: texts.join("\n\n"),
            mode: desktop_state::QueuedPromptMode::AfterTurn,
            skills,
            files,
            images,
            enqueued_after_message_id: self.session.messages.last().map(|m| m.id.clone()),
        });
        self.status_message = self
            .tr("已合并队列中的后续指令", "Merged queued follow-up prompts")
            .into();
        cx.notify();
    }

    pub(crate) fn toggle_prompt_history_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.skill_prompt.prompt_history_search_open =
            !self.skill_prompt.prompt_history_search_open;
        if self.skill_prompt.prompt_history_search_open {
            self.ensure_skill_prompt_inputs(window, cx);
            if let Some(sp) = self.skill_prompt.inputs.as_ref() {
                sp.prompt_history_query_input.update(cx, |i, cx| {
                    i.clean(window, cx);
                    i.focus(window, cx);
                });
            }
        } else {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn apply_prompt_history_entry(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.skill_prompt.prompt_history_search_open = false;
        self.input_state.update(cx, |i, cx| {
            i.set_value(text.clone(), window, cx);
            i.focus(window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), text);
        cx.notify();
    }

    pub fn run_queue_item_now(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        let extracted = self.follow_up_queues.get_mut(&sid).and_then(|list| {
            list.iter()
                .position(|i| i.id == item_id)
                .map(|idx| list.remove(idx))
        });
        let Some(mut item) = extracted else {
            return;
        };
        if let Some(run) = self.active_runs.get(&sid) {
            if !item.has_attachments() {
                if let Ok(mut q) = run.steer_queue.lock() {
                    q.push_back(item.text);
                }
                self.status_message = self
                    .tr(
                        "已作为 Steer 指令立即注入运行中线程",
                        "Injected queued item as Steer",
                    )
                    .into();
            } else {
                item.mode = desktop_state::QueuedPromptMode::AfterTurn;
                self.follow_up_queues
                    .entry(sid.clone())
                    .or_default()
                    .insert(0, item);
                self.task_states.entry(sid).or_default().queue_paused = false;
                self.status_message = self
                    .tr(
                        "含附件队列项已置顶，将在本轮结束后优先执行",
                        "Queued item with attachments moved to front for next turn",
                    )
                    .into();
            }
        } else {
            self.submit_prompt_for_session(
                sid,
                item.text,
                item.skills,
                item.files,
                item.images,
                cx,
            );
        }
        cx.notify();
    }

    pub fn toggle_follow_up_queue_paused(&mut self, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        let paused_now = {
            let st = self.task_states.entry(sid.clone()).or_default();
            st.queue_paused = !st.queue_paused;
            if !st.queue_paused {
                st.error = None;
            }
            st.queue_paused
        };
        if !paused_now {
            self.run_error = None;
            if !self.is_session_executing(&sid) {
                self.drain_next_queued_prompt(&sid, cx);
            }
        }
        cx.notify();
    }

    pub fn refresh_codex_profiles(&mut self) {
        self.codex_eco.codex_profiles = cnx_runtime::list_default_codex_profiles();
        if self.codex_eco.active_codex_profile.is_none() {
            self.codex_eco.active_codex_profile = self
                .codex_eco
                .codex_profiles
                .iter()
                .find(|p| p.is_active)
                .map(|p| p.name.clone());
        }
    }

    pub fn apply_codex_profile(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_codex_profiles();
        let Some(spec) = self
            .codex_eco
            .codex_profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name.trim()))
            .cloned()
        else {
            self.status_message = if self.language == Language::Chinese {
                format!("未找到 Codex Profile：{name}")
            } else {
                format!("Codex profile not found: {name}")
            };
            cx.notify();
            return;
        };

        if let Some(model) = spec.model.as_deref().filter(|s| !s.trim().is_empty()) {
            let matched_key = self
                .provider_ui
                .provider_registry
                .enabled_models()
                .into_iter()
                .find(|m| {
                    m.model_id == model
                        && spec
                            .model_provider
                            .as_deref()
                            .is_none_or(|pid| match &m.source {
                                cnx_runtime::provider_registry::ModelSource::Channel {
                                    channel_id,
                                } => channel_id.eq_ignore_ascii_case(pid),
                                cnx_runtime::provider_registry::ModelSource::Account {
                                    account_id,
                                } => account_id.eq_ignore_ascii_case(pid),
                                cnx_runtime::provider_registry::ModelSource::ProviderPool {
                                    provider,
                                } => provider.as_str().eq_ignore_ascii_case(pid),
                            })
                })
                .map(|m| m.key.clone());
            if let Some(key) = matched_key {
                self.select_managed_model(&key, window, cx);
            } else {
                self.model_identifier = model.to_string();
                self.settings_ui.settings_model_input.update(cx, |i, cx| {
                    i.set_value(model.to_string(), window, cx);
                });
            }
        }

        if let Some(eff) = spec.reasoning_effort.as_deref() {
            let mapped = match eff.to_ascii_lowercase().as_str() {
                "low" => Some(cnx_runtime::ReasoningEffort::Low),
                "medium" | "med" => Some(cnx_runtime::ReasoningEffort::Medium),
                "high" => Some(cnx_runtime::ReasoningEffort::High),
                "xhigh" => Some(cnx_runtime::ReasoningEffort::XHigh),
                _ => None,
            };
            if let Some(effort) = mapped {
                self.preferences.reasoning_effort = effort;
            }
        }

        if let Some(sb) = spec.sandbox_mode.as_deref() {
            let mapped = match sb.to_ascii_lowercase().as_str() {
                "read-only" | "read_only" => Some(cnx_runtime::SandboxMode::ReadOnly),
                "workspace-write" | "workspace_write" => {
                    Some(cnx_runtime::SandboxMode::WorkspaceWrite)
                }
                "danger-full-access" | "full_access" | "full-access" => {
                    Some(cnx_runtime::SandboxMode::FullAccess)
                }
                _ => None,
            };
            if let Some(mode) = mapped {
                self.preferences.sandbox_mode = mode;
            }
        }

        if let Some(ap) = spec.approval_policy.as_deref() {
            let mapped = match ap.to_ascii_lowercase().as_str() {
                "never" | "yolo" => Some(cnx_runtime::PolicyProfile::PiUnrestricted),
                "untrusted" | "strict" | "on-request" => {
                    Some(cnx_runtime::PolicyProfile::CodexStrict)
                }
                "on-failure" | "balanced" => Some(cnx_runtime::PolicyProfile::PiBalanced),
                _ => None,
            };
            if let Some(profile) = mapped {
                self.preferences.policy_profile = profile;
            }
        }

        self.codex_eco.active_codex_profile = Some(spec.name.clone());
        self.status_message = if self.language == Language::Chinese {
            format!("已应用 Codex Profile：{}", spec.name)
        } else {
            format!("Applied Codex profile: {}", spec.name)
        };
        self.persist_active_session();
        cx.notify();
    }

    pub fn sync_active_profile_to_codex_toml(&mut self, cx: &mut Context<Self>) {
        let Some(codex_home) = cnx_runtime::codex_config::default_codex_dir() else {
            self.status_message = self
                .tr(
                    "未找到 CODEX_HOME 目录",
                    "Could not locate CODEX_HOME directory",
                )
                .into();
            cx.notify();
            return;
        };
        let profile_name = self
            .codex_eco
            .active_codex_profile
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "codex-native".to_string());
        let approval_str = match self.preferences.policy_profile {
            cnx_runtime::PolicyProfile::CodexStrict => "on-request",
            cnx_runtime::PolicyProfile::PiBalanced => "on-failure",
            cnx_runtime::PolicyProfile::PiUnrestricted => "never",
        };
        let sandbox_str = match self.preferences.sandbox_mode {
            cnx_runtime::SandboxMode::ReadOnly => "read-only",
            cnx_runtime::SandboxMode::WorkspaceWrite => "workspace-write",
            cnx_runtime::SandboxMode::FullAccess => "danger-full-access",
        };
        let spec = cnx_runtime::CodexProfileSpec {
            name: profile_name.clone(),
            model: Some(self.effective_model_id()),
            model_provider: None,
            reasoning_effort: self
                .preferences
                .reasoning_effort
                .as_api_str()
                .map(str::to_string),
            sandbox_mode: Some(sandbox_str.to_string()),
            approval_policy: Some(approval_str.to_string()),
            is_active: true,
        };
        match cnx_runtime::write_codex_profile(&codex_home, &spec, true) {
            Ok(path) => {
                self.codex_eco.active_codex_profile = Some(profile_name.clone());
                self.refresh_codex_profiles();
                self.status_message = if self.language == Language::Chinese {
                    format!("已写回 Profile [{profile_name}] 至 {}", path.display())
                } else {
                    format!("Synced profile [{profile_name}] to {}", path.display())
                };
            }
            Err(err) => {
                self.status_message = format!("Write profile failed: {err}");
            }
        }
        cx.notify();
    }

    pub(crate) fn set_preferred_terminal_shell_action(
        &mut self,
        shell: String,
        cx: &mut Context<Self>,
    ) {
        self.preferences.preferred_terminal_shell = shell.clone();
        self.pty_manager
            .set_preferred_shell((!shell.trim().is_empty()).then_some(shell.clone()));
        self.persist_active_session();
        self.status_message = if shell.trim().is_empty() {
            if cfg!(windows) {
                self.tr(
                    "终端 Shell 已恢复为系统默认。",
                    "Terminal shell reset to the system default.",
                )
                .into()
            } else {
                self.tr(
                    "终端 Shell 已恢复默认 ($SHELL)。",
                    "Terminal shell reset to $SHELL.",
                )
                .into()
            }
        } else if self.language == Language::Chinese {
            format!("已设置新建终端 Shell: {shell}")
        } else {
            format!("Preferred terminal shell set to {shell}")
        };
        cx.notify();
    }

    pub(crate) fn export_active_terminal_log_action(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.pty_manager.active_tab() else {
            self.status_message = self
                .tr("当前没有活跃终端标签页。", "No active terminal tab.")
                .into();
            cx.notify();
            return;
        };
        let raw = tab.clone_raw_buffer();
        let ws = self.active_workspace_dir();
        let ts = desktop_state::now();
        let dest = ws.join(format!(".codex-terminal-{ts}.log"));
        let worker = cx.background_executor().spawn(async move {
            let content = pty_terminal::format_plain_text_from_raw(&raw, 5000);
            std::fs::write(&dest, content).map(|()| dest)
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(dest) => {
                        this.status_message = if this.language == Language::Chinese {
                            format!("已导出终端日志到 {}", dest.display())
                        } else {
                            format!("Exported terminal log to {}", dest.display())
                        };
                    }
                    Err(err) => {
                        this.status_message = format!("Export terminal log failed: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn duplicate_active_terminal_tab_action(&mut self, cx: &mut Context<Self>) {
        let cwd = self.active_workspace_dir();
        match self.pty_manager.duplicate_active_tab(&cwd) {
            Ok(_) => {
                self.start_pty_poller(cx);
            }
            Err(err) => {
                self.status_message = format!("Clone terminal failed: {err:#}");
            }
        }
        self.notify_terminal(cx);
    }

    pub(crate) fn restart_active_terminal_tab_action(&mut self, cx: &mut Context<Self>) {
        let cwd = self.active_workspace_dir();
        match self.pty_manager.restart_active_tab(&cwd) {
            Ok(()) => {
                self.start_pty_poller(cx);
            }
            Err(err) => {
                self.status_message = format!("Restart terminal failed: {err:#}");
            }
        }
        self.notify_terminal(cx);
    }
}
