use super::*;

impl PiDesktopApp {
    pub(crate) fn resolve_scoped_review_roots(&self) -> (PathBuf, Vec<PathBuf>) {
        let primary = self.active_workspace_dir();
        let extras: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        if let Some(ref filter_raw) = self.aux_ui.review_repo_scope_filter {
            let trimmed = filter_raw.trim();
            if !trimmed.is_empty() {
                let candidate = PathBuf::from(trimmed);
                let primary_str = primary.display().to_string();
                let matches_known = trimmed == primary_str
                    || self
                        .project_overrides
                        .additional_workspaces
                        .iter()
                        .any(|w| w.trim() == trimmed);
                if matches_known && candidate.is_dir() {
                    return (candidate, Vec::new());
                }
            }
        }
        (primary, extras)
    }

    pub(crate) fn active_scoped_review_repo_dir(&self) -> PathBuf {
        self.resolve_scoped_review_roots().0
    }

    pub fn open_review_turn_file(
        &mut self,
        turn_id: String,
        file: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workflow_pane.is_some() {
            self.close_workflow_pane(window, cx);
        }
        self.review.mode = review::ReviewMode::LastTurn;
        self.review_ui.review_turn_id = Some(turn_id);
        self.review_ui.review_visible = true;
        self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
        if let Some(file) = file {
            self.open_review_file(file, window, cx);
        } else {
            self.refresh_review(cx);
            self.scroll_ui.root_focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn generate_ai_commit_and_pr(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review_ui.ai_commit_busy {
            return;
        }
        let Some((cfg, headers)) = self.resolve_basic_model_config() else {
            self.review_ui.review_action_notice = self
                .tr(
                    "请先在设置中配置模型与凭据。",
                    "Configure a model credential in Settings first.",
                )
                .into();
            self.notify_review(cx);
            return;
        };
        self.review_ui.ai_commit_busy = true;
        self.review_ui.review_action_notice = self
            .tr(
                "AI 正在分析变更并生成 Commit/PR...",
                "Generating commit & PR title...",
            )
            .into();
        let workspace = self.active_scoped_review_repo_dir();
        let worker = self.runtime.spawn(async move {
            let diff = review::diff_for_ai_summary(&workspace).await?;
            if diff.trim().is_empty() {
                anyhow::bail!("No staged or unstaged changes to summarize");
            }
            let prompt = review::build_commit_message_prompt(&diff);
            let client = cnx_runtime::LlmClient::new().with_extra_headers(headers);
            let (tx, _rx) = tokio::sync::mpsc::channel(16);
            let reply = client
                .stream_chat(&cfg, &[Message::user(prompt)], None, tx)
                .await?;
            Ok::<String, anyhow::Error>(reply.content)
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.ai_commit_busy = false;
                    match res {
                        Ok(Ok(raw)) => {
                            let cleaned = raw
                                .trim()
                                .trim_start_matches("```json")
                                .trim_start_matches("```")
                                .trim_end_matches("```")
                                .trim();
                            if let Ok(json) = serde_json::from_str::<serde_json::Value>(cleaned) {
                                if let Some(cm) = json.get("commit").and_then(|v| v.as_str()) {
                                    this.review_ui
                                        .review_commit_input
                                        .update(cx, |i, cx| i.set_value(cm.trim(), window, cx));
                                }
                                if let Some(pt) = json.get("pr_title").and_then(|v| v.as_str()) {
                                    this.review_ui
                                        .review_pr_title_input
                                        .update(cx, |i, cx| i.set_value(pt.trim(), window, cx));
                                }
                            } else if let Some(first_line) = cleaned.lines().next() {
                                this.review_ui
                                    .review_commit_input
                                    .update(cx, |i, cx| i.set_value(first_line.trim(), window, cx));
                            }
                            this.review_ui.review_action_notice = this
                                .tr(
                                    "已由 AI 生成 Commit 与 PR 标题",
                                    "Generated commit & PR title",
                                )
                                .into();
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                        Err(err) => this.review_ui.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn switch_review_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let workspace = self.active_scoped_review_repo_dir();
        let branch_label = branch.clone();
        let worker = self
            .runtime
            .spawn(async move { review::switch_branch(&workspace, branch).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(())) => {
                        this.review_ui.review_comment_target = None;
                        this.review_ui.review_action_notice = if this.language == Language::Chinese
                        {
                            format!("已切换到分支 {branch_label}")
                        } else {
                            format!("Switched to branch {branch_label}")
                        };
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn commit_review_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self
            .review_ui
            .review_commit_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if message.is_empty() || self.review_ui.review_action_busy {
            return;
        }
        if self.remote_sandbox_plugin_enabled() {
            if let Some(sid) = self.session.remote_sandbox_id.clone() {
                if let Ok(client) = self.current_remote_sandbox_client(cx) {
                    self.review_ui.review_action_busy = true;
                    self.review_ui.review_action_notice.clear();
                    let worker = self
                        .runtime
                        .spawn(async move { client.git_commit(&sid, &message, true).await });
                    let win_handle = window.window_handle();
                    cx.spawn(async move |this, cx| {
                        let res = worker.await;
                        let _ = cx.update_window(win_handle, |_, window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.review_ui.review_action_busy = false;
                                match res {
                                    Ok(Ok(out)) => {
                                        this.review_ui
                                            .review_commit_input
                                            .update(cx, |input, cx| input.clean(window, cx));
                                        this.review_ui.review_action_notice =
                                            format!("Remote commit: {out}");
                                        this.refresh_review(cx);
                                    }
                                    Ok(Err(err)) => {
                                        this.review_ui.review_action_notice = err.to_string()
                                    }
                                    Err(err) => {
                                        this.review_ui.review_action_notice = err.to_string()
                                    }
                                }
                                cx.notify();
                            });
                        });
                    })
                    .detach();
                    cx.notify();
                    return;
                }
            }
        }
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let workspace = self.active_scoped_review_repo_dir();
        let worker = self
            .runtime
            .spawn(async move { review::commit_staged(&workspace, &message).await });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(_)) => {
                            this.review_ui
                                .review_commit_input
                                .update(cx, |input, cx| input.clean(window, cx));
                            this.review_ui.review_action_notice = this
                                .tr("已提交已暂存更改", "Committed staged changes")
                                .into();
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                        Err(err) => this.review_ui.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn push_review_changes(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let workspace = self.active_scoped_review_repo_dir();
        let worker = self
            .runtime
            .spawn(async move { review::push_current_branch(&workspace).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(_)) => {
                        this.review_ui.review_action_notice = this
                            .tr("已推送到远程分支", "Pushed branch to remote")
                            .into();
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
