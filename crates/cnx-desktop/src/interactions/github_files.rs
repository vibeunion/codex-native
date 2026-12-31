use super::*;

impl PiDesktopApp {
    pub fn refresh_github_panel(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            let prs = github::list_open_prs(&ws, &proxy);
            let issues = github::list_open_issues(&ws, &proxy);
            let runs = github::list_workflow_runs(&ws, &proxy).unwrap_or_default();
            let releases = github::list_github_releases(&ws, &proxy).unwrap_or_default();
            let local_wfs = github::discover_local_github_workflows(&ws);
            (prs, issues, runs, releases, local_wfs)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok((Ok(prs), Ok(issues), runs, releases, local_wfs)) => {
                        this.gh.gh_prs = prs;
                        this.gh.gh_issues = issues;
                        this.gh.gh_workflow_runs = runs;
                        this.gh.gh_releases = releases;
                        this.gh.gh_local_workflows = local_wfs;
                    }
                    Ok((Err(err), _, runs, releases, local_wfs))
                    | Ok((_, Err(err), runs, releases, local_wfs)) => {
                        this.gh.gh_error = err.to_string();
                        if !runs.is_empty() {
                            this.gh.gh_workflow_runs = runs;
                        }
                        if !releases.is_empty() {
                            this.gh.gh_releases = releases;
                        }
                        this.gh.gh_local_workflows = local_wfs;
                    }
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn record_recent_pr_visit(&mut self, pr: &github::GhPrSummary) {
        let ws_key = crate::workspace_trust::canonical_workspace_key(&self.active_workspace_dir());
        desktop_state::record_recent_reviewed_pr(
            &mut self.preferences.recent_reviewed_prs,
            desktop_state::RecentReviewedPr {
                workspace_key: ws_key,
                number: pr.number,
                title: pr.title.clone(),
                head_ref: pr.head_ref.clone(),
                base_ref: pr.base_ref.clone(),
                url: pr.url.clone(),
                visited_at: desktop_state::now(),
            },
        );
    }

    pub(crate) fn record_recent_pr_number_visit(&mut self, pr_number: u64) {
        if let Some(found) = self
            .gh
            .gh_prs
            .iter()
            .find(|p| p.number == pr_number)
            .cloned()
        {
            self.record_recent_pr_visit(&found);
        } else {
            let ws_key =
                crate::workspace_trust::canonical_workspace_key(&self.active_workspace_dir());
            desktop_state::record_recent_reviewed_pr(
                &mut self.preferences.recent_reviewed_prs,
                desktop_state::RecentReviewedPr {
                    workspace_key: ws_key,
                    number: pr_number,
                    title: format!("PR #{pr_number}"),
                    head_ref: String::new(),
                    base_ref: String::new(),
                    url: String::new(),
                    visited_at: desktop_state::now(),
                },
            );
        }
    }

    pub fn checkout_pr_to_worktree(
        &mut self,
        pr: github::GhPrSummary,
        review_immediately: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.record_recent_pr_visit(&pr);
        self.persist_active_session();
        let ws = self.workspace_dir.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let pr_num = pr.number;
        let worker = self
            .runtime
            .spawn_blocking(move || cnx_runtime::worktree::create_worktree_for_pr(&ws, pr_num));
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_loading = false;
                    match res {
                        Ok(Ok(wt)) => {
                            let new_id = desktop_state::new_id();
                            let mut s = Session::new(
                                new_id.clone(),
                                format!("PR #{}: {}", pr.number, pr.title),
                            );
                            s.set_engine(this.preferences.engine);
                            s.worktree_path = Some(wt.path.display().to_string());
                            s.worktree_branch = Some(wt.branch);
                            this.session_summaries.insert(
                                new_id.clone(),
                                desktop_state::SessionSummary::from_session(&s),
                            );
                            this.session_history.insert(new_id.clone(), s);
                            this.conversations.insert(
                                0,
                                ConversationItem {
                                    id: new_id.clone(),
                                    title: format!("PR #{}", pr.number),
                                    is_active: false,
                                },
                            );
                            this.switch_to_session(&new_id, window, cx);
                            if review_immediately {
                                let prompt = format!(
                                    "Please review GitHub PR #{} ({})\nBranch: {} -> {}\nURL: {}\nInspect the diff vs `{}` and list any bugs, edge cases, or missing tests.",
                                    pr.number, pr.title, pr.head_ref, pr.base_ref, pr.url, pr.base_ref
                                );
                                this.submit_prompt(prompt, cx);
                            }
                            this.refresh_worktrees_panel(cx);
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

    pub fn start_thread_from_issue(
        &mut self,
        issue: github::GhIssueSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_conversation(window, cx);
        let prompt = format!(
            "Implement / resolve GitHub Issue #{}: {}\nAuthor: {}\nURL: {}\n\nIssue Description:\n{}",
            issue.number, issue.title, issue.author, issue.url, issue.body
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn load_pr_comments_panel(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        self.record_recent_pr_number_visit(pr_number);
        self.persist_active_session();
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_pr_review_comments(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(comments)) => {
                        this.gh
                            .gh_selected_pr_comments
                            .retain(|(n, _)| *n != pr_number);
                        this.gh.gh_selected_pr_comments.push((pr_number, comments));
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn begin_reply_pr_comment(
        &mut self,
        pr_number: u64,
        comment_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_github_inputs(window, cx);
        self.gh.pr_reply_target = Some((pr_number, comment_id));
        if let Some(g) = self.gh.inputs.as_ref() {
            g.pr_reply_input.update(cx, |i, cx| {
                i.set_value("", window, cx);
                i.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub fn submit_pr_comment_reply(&mut self, cx: &mut Context<Self>) {
        let Some((pr_number, comment_id)) = self.gh.pr_reply_target else {
            return;
        };
        let Some(g) = self.gh.inputs.as_ref() else {
            return;
        };
        let body = g.pr_reply_input.read(cx).value().trim().to_string();
        if body.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        let worker = self.runtime.spawn_blocking(move || {
            github::reply_to_pr_review_comment(&ws, pr_number, comment_id, &body, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.gh.pr_reply_target = None;
                        this.status_message = this
                            .tr("已回复 PR 审阅评论", "Replied to PR review comment")
                            .into();
                        this.load_pr_comments_panel(pr_number, cx);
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

    pub fn toggle_pr_thread_resolved(
        &mut self,
        pr_number: u64,
        thread_id: String,
        resolved: bool,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        let worker = self.runtime.spawn_blocking(move || {
            github::set_pr_review_thread_resolved(&ws, &thread_id, resolved, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(())) => {
                        this.load_pr_comments_panel(pr_number, cx);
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

    pub fn fix_pr_comment_with_agent(
        &mut self,
        pr_number: u64,
        comment: github::GhPrReviewComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = format!(
            "Address GitHub PR #{} review feedback at `{}:{}` (by @{}):\n\n{}\n\nInspect the code, implement a clean fix, run local tests, and summarize what changed.",
            pr_number,
            comment.path,
            comment.line.unwrap_or(1),
            comment.author,
            comment.body
        );
        self.new_conversation(window, cx);
        self.submit_prompt(prompt, cx);
    }

    pub fn apply_pr_comment_suggestion_action(
        &mut self,
        path: String,
        line: usize,
        suggestion: String,
        cx: &mut Context<Self>,
    ) {
        let Some(pr_num) = self.gh.active_pr_diff_number else {
            self.gh.gh_error = self
                .tr(
                    "请先在 PR / MR 工作台加载并核对差异后再应用建议。",
                    "Load and review the PR / MR diff before applying a suggestion.",
                )
                .to_string();
            cx.notify();
            return;
        };
        let Some(revision) = self.gh.active_pr_diff_revision.clone() else {
            self.gh.gh_error = self
                .tr(
                    "缺少远程版本标识，已阻止应用建议；请刷新 PR / MR 后重试。",
                    "Missing remote revision; refresh the PR / MR before applying the suggestion.",
                )
                .to_string();
            cx.notify();
            return;
        };
        let expected = self.extract_pr_diff_original_lines(&path, line, line);
        if expected.is_empty() {
            self.gh.gh_error = self
                .tr(
                    "无法从当前远程 Diff 校验原始代码行，已阻止应用建议。",
                    "Could not verify the original diff line; suggestion apply was blocked.",
                )
                .to_string();
            cx.notify();
            return;
        }
        let host = self.gh.code_review_host;
        self.apply_pr_comment_suggestion_verified_action(
            host, pr_num, revision, path, line, expected, suggestion, cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_pr_comment_suggestion_verified_action(
        &mut self,
        host: github::CodeReviewHost,
        pr_number: u64,
        expected_revision: String,
        path: String,
        start_line: usize,
        expected_original: Vec<String>,
        suggestion: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let path_for_notice = path.clone();
        let end_line = start_line.saturating_add(expected_original.len().saturating_sub(1));
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || -> anyhow::Result<()> {
            let current_revision = match host {
                github::CodeReviewHost::GitHub => {
                    github::fetch_pr_head_sha(&ws, pr_number, &proxy)?
                }
                github::CodeReviewHost::GitLab => {
                    github::fetch_gitlab_mr_head_sha(&ws, pr_number, &proxy)?
                }
            };
            anyhow::ensure!(
                !expected_revision.trim().is_empty(),
                "Missing loaded PR/MR revision; reload the diff before applying suggestions"
            );
            if !current_revision.eq_ignore_ascii_case(expected_revision.trim()) {
                anyhow::bail!(
                    "Remote PR/MR changed (current {}, loaded {}); reload the diff before applying this suggestion",
                    current_revision,
                    expected_revision.trim()
                );
            }
            github::apply_pr_suggestion_to_file_verified(
                &ws,
                &path,
                start_line,
                end_line,
                &suggestion,
                &expected_original,
            )
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(())) => {
                        this.review_ui.review_action_notice = format!(
                            "Applied verified suggestion at {path_for_notice}:{start_line}"
                        );
                        this.status_message = if this.language == Language::Chinese {
                            format!("已校验远程版本并应用建议：{path_for_notice}:{start_line}")
                        } else {
                            format!(
                                "Applied revision-checked suggestion at {path_for_notice}:{start_line}"
                            )
                        };
                        this.refresh_review(cx);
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

    pub(crate) fn update_gh_pr_branch_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::update_pr_branch(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.gh.gh_actions_notice = format!("Updated PR #{pr_number} branch");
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

    pub(crate) fn toggle_gh_issue_comments_action(
        &mut self,
        issue_number: u64,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_issue_comments_open == Some(issue_number) {
            self.gh.gh_issue_comments_open = None;
            cx.notify();
            return;
        }
        self.gh.gh_issue_comments_open = Some(issue_number);
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_issue_comments(&ws, issue_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(comments)) => {
                        this.gh.gh_issue_comments.insert(issue_number, comments);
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

    pub(crate) fn post_gh_issue_comment_action(
        &mut self,
        issue_number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_github_inputs(window, cx);
        let body = self
            .gh
            .inputs
            .as_ref()
            .map(|g| g.gh_issue_reply_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if body.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            github::comment_on_issue(&ws, issue_number, &body, &proxy)?;
            github::fetch_issue_comments(&ws, issue_number, &proxy)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_loading = false;
                    match res {
                        Ok(Ok(comments)) => {
                            if let Some(g) = this.gh.inputs.as_ref() {
                                g.gh_issue_reply_input
                                    .update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.gh.gh_issue_comments.insert(issue_number, comments);
                            this.gh.gh_actions_notice =
                                format!("Posted comment on issue #{issue_number}");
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

    pub(crate) fn close_gh_issue_action(&mut self, issue_number: u64, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::set_issue_state(&ws, issue_number, true, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.gh.gh_actions_notice = format!("Closed issue #{issue_number}");
                        if this.gh.gh_issue_comments_open == Some(issue_number) {
                            this.gh.gh_issue_comments_open = None;
                        }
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

    pub(crate) fn create_gh_release_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_github_inputs(window, cx);
        let Some(g) = self.gh.inputs.as_ref() else {
            return;
        };
        let tag = g.gh_release_tag_input.read(cx).value().trim().to_string();
        if tag.is_empty() {
            self.gh.gh_error = self
                .tr(
                    "请输入 Release 标签名（如 v0.1.0）。",
                    "Enter a release tag name.",
                )
                .into();
            cx.notify();
            return;
        }
        let title = g.gh_release_title_input.read(cx).value().trim().to_string();
        let notes = g.gh_release_notes_input.read(cx).value().to_string();
        let draft = self.gh.gh_release_draft;
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let tag_label = tag.clone();
        let worker = self.runtime.spawn_blocking(move || {
            github::create_github_release(&ws, &tag, &title, &notes, draft, &proxy)?;
            github::list_github_releases(&ws, &proxy)
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_loading = false;
                    match res {
                        Ok(Ok(releases)) => {
                            if let Some(g) = this.gh.inputs.as_ref() {
                                let (t_in, title_in, n_in) = (
                                    g.gh_release_tag_input.clone(),
                                    g.gh_release_title_input.clone(),
                                    g.gh_release_notes_input.clone(),
                                );
                                t_in.update(cx, |i, cx| i.set_value("", window, cx));
                                title_in.update(cx, |i, cx| i.set_value("", window, cx));
                                n_in.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.gh.gh_releases = releases;
                            this.gh.gh_actions_notice = format!("Created release {tag_label}");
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

    pub fn watch_github_pr(&mut self, pr: github::GhPrSummary, cx: &mut Context<Self>) {
        let now = desktop_state::now();
        let specs = [
            (
                format!("watch-pr-{}-ci", pr.number),
                format!("PR #{} CI Auto-Fix", pr.number),
                desktop_state::AutomationTriggerKind::GitHubCiFailed,
                format!(
                    "CI failed on PR #{} (`{}` -> `{}`). Inspect logs, fix the root cause in this PR worktree, run local verification tests, and summarize the changes.",
                    pr.number, pr.head_ref, pr.base_ref
                ),
            ),
            (
                format!("watch-pr-{}-comments", pr.number),
                format!("PR #{} Review Comments", pr.number),
                desktop_state::AutomationTriggerKind::GitHubPrComments,
                format!(
                    "New review comment posted on PR #{} (`{}`). Inspect the inline feedback, address the comment cleanly in this PR worktree, and verify with tests.",
                    pr.number, pr.head_ref
                ),
            ),
        ];
        for (id, name, trigger_kind, prompt) in specs {
            if let Some(existing) = self.auto_state.automations.iter_mut().find(|j| j.id == id) {
                existing.enabled = true;
                existing.use_worktree = true;
                existing.trigger_filter = pr.head_ref.clone();
                existing.next_run = now;
            } else {
                self.auto_state.automations.push(desktop_state::Automation {
                    id,
                    name,
                    prompt,
                    minutes: 5,
                    enabled: true,
                    next_run: now,
                    schedule_kind: desktop_state::AutomationScheduleKind::Interval,
                    cron_expr: "*/5 * * * *".into(),
                    use_worktree: true,
                    last_run_at: None,
                    last_status: None,
                    reuse_thread: false,
                    reuse_thread_id: None,
                    trigger_kind,
                    trigger_filter: pr.head_ref.clone(),
                    last_event_cursor: String::new(),
                    workspace_dir: Some(self.workspace_dir.to_string_lossy().into_owned()),
                    ..Default::default()
                });
            }
        }
        self.persist_active_session();
        self.ws_ops.worktree_notice = if self.language == Language::Chinese {
            format!("已开启 PR #{} CI 失败与评论自动修复守护", pr.number)
        } else {
            format!(
                "Watching PR #{} for CI failures & review comments (5m loop)",
                pr.number
            )
        };
        cx.notify();
    }

    pub fn push_pr_automation_fix(&mut self, session_id: String, cx: &mut Context<Self>) {
        let Some(sess) = self.session_ref(&session_id).cloned() else {
            self.ws_ops.worktree_notice = "Session not found for push".into();
            cx.notify();
            return;
        };
        let Some(wt_raw) = sess.worktree_path.as_deref() else {
            self.ws_ops.worktree_notice =
                "This automation run has no isolated worktree to push".into();
            cx.notify();
            return;
        };
        let wt_path = PathBuf::from(wt_raw);
        let branch = sess.worktree_branch.clone();
        let proxy = self.preferences.proxy.clone();
        self.ws_ops.worktree_notice = if self.language == Language::Chinese {
            "正在推送修复分支到 origin...".into()
        } else {
            "Pushing fix branch to origin...".into()
        };
        let worker = self.runtime.spawn_blocking(move || {
            github::push_worktree_branch(&wt_path, branch.as_deref(), &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(msg)) => this.ws_ops.worktree_notice = msg,
                    Ok(Err(err)) => this.ws_ops.worktree_notice = format!("Push failed: {err:#}"),
                    Err(err) => this.ws_ops.worktree_notice = format!("Push task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn fix_pr_with_comments_and_ci(&mut self, pr: github::GhPrSummary, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        let pr_num = pr.number;
        let branch = pr.head_ref.clone();
        let worker = self.runtime.spawn_blocking(move || {
            let comments =
                github::fetch_pr_review_comments(&ws, pr_num, &proxy).unwrap_or_default();
            let ci_logs = github::fetch_failed_ci_logs(&ws, &branch, &proxy).unwrap_or_default();
            (comments, ci_logs)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                if let Ok((comments, ci_logs)) = res {
                    let mut prompt = format!(
                        "Fix PR #{} ({}) on branch `{}`.\nChecks: {}\nURL: {}\n",
                        pr.number, pr.title, pr.head_ref, pr.checks_summary, pr.url
                    );
                    if !comments.is_empty() {
                        prompt.push_str("\n### Inline Review Comments:\n");
                        for c in comments.iter().take(20) {
                            let loc = match c.line {
                                Some(ln) => format!("{}:L{ln}", c.path),
                                None => c.path.clone(),
                            };
                            prompt.push_str(&format!("- `{loc}` (@{}): {}\n", c.author, c.body));
                        }
                    }
                    if !ci_logs.trim().is_empty() {
                        prompt.push_str("\n### Failed CI Logs:\n```text\n");
                        prompt.push_str(ci_logs.trim());
                        prompt.push_str("\n```\n");
                    }
                    prompt.push_str(
                        "\nAddress all review feedback and CI failures, then run tests to verify.",
                    );
                    this.submit_prompt(prompt, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Fetches failing CI check logs + open review feedback for `pr` and stages a structured
    /// repair draft in the Composer WITHOUT auto-sending (`Fix in Checks`).
    pub fn prepare_pr_fix_in_checks_draft(
        &mut self,
        pr: github::GhPrSummary,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        let pr_num = pr.number;
        let branch = pr.head_ref.clone();
        let worker = self.runtime.spawn_blocking(move || {
            let ci_logs = github::fetch_failed_ci_logs(&ws, &branch, &proxy).unwrap_or_default();
            let comments =
                github::fetch_pr_review_comments(&ws, pr_num, &proxy).unwrap_or_default();
            (ci_logs, comments)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.gh.gh_loading = false;
                if let Ok((ci_logs, comments)) = res {
                    let mut draft = format!(
                        "Diagnose and fix failing CI checks on PR #{} ({}) [branch `{}` · {}]:\n",
                        pr.number, pr.title, pr.head_ref, pr.checks_summary
                    );
                    if !ci_logs.trim().is_empty() {
                        this.attach_quote_chip(
                            crate::widget_state_model::QuoteSourceKind::CodeBlock,
                            format!("PR #{} CI Logs", pr.number),
                            pr.url.clone(),
                            None,
                            ci_logs,
                            None,
                            cx,
                        );
                    }
                    if !comments.is_empty() {
                        let summary = comments
                            .iter()
                            .take(12)
                            .map(|c| {
                                let loc = match c.line {
                                    Some(ln) => format!("{}:L{ln}", c.path),
                                    None => c.path.clone(),
                                };
                                format!("- `{loc}` (@{}): {}", c.author, c.body)
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        draft.push_str("\nReview notes:\n");
                        draft.push_str(&summary);
                        draft.push('\n');
                    }
                    this.draft_state
                        .drafts
                        .insert(this.session.id.clone(), draft.clone());
                    this.input_state.update(cx, |inp, cx| {
                        inp.set_value(draft, window, cx);
                        inp.focus(window, cx);
                    });
                    this.aux_ui.last_thread_interaction_at = Some(std::time::Instant::now());
                    this.status_message = if this.language == Language::Chinese {
                        format!(
                            "已将 PR #{} 的 CI 失败日志填入草稿（确认后按回车发送）",
                            pr.number
                        )
                    } else {
                        format!(
                            "Prepared PR #{} CI failure draft in composer (review before sending)",
                            pr.number
                        )
                    };
                    this.notify_composer(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn publish_review_comments_to_pr(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.review.comments.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let body = crate::review::format_review_comments_prompt(&self.review.comments);
        self.gh.gh_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::post_pr_review_comment(&ws, pr_number, &body, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(url)) => {
                        this.review.comments.clear();
                        this.review_ui.review_action_notice =
                            format!("Posted review to PR #{pr_number}: {url}");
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

    pub fn refresh_worktrees_panel(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_dir.clone();
        let base_branch = if self.review.active_branch.trim().is_empty() {
            "main".to_string()
        } else {
            self.review.active_branch.clone()
        };
        self.ws_ops.detected_devcontainer = cnx_runtime::discover_devcontainer(&ws);
        self.ws_ops.worktree_loading = true;
        self.ws_ops.worktree_notice.clear();
        let worker = self.runtime.spawn_blocking(move || {
            let entries = cnx_runtime::worktree::list_worktree_entries(&ws)?;
            let health = cnx_runtime::worktree::inspect_worktree_health(&ws, &base_branch)
                .unwrap_or_default();
            Ok::<_, anyhow::Error>((entries, health))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.worktree_loading = false;
                match res {
                    Ok(Ok((list, health))) => {
                        this.ws_ops.worktree_entries = list;
                        this.ws_ops.worktree_health = health;
                    }
                    Ok(Err(err)) => this.ws_ops.worktree_notice = err.to_string(),
                    Err(err) => this.ws_ops.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn sync_worktree_from_base_action(
        &mut self,
        wt_path: PathBuf,
        base_branch: String,
        rebase: bool,
        cx: &mut Context<Self>,
    ) {
        if self.ws_ops.worktree_loading {
            return;
        }
        self.ws_ops.worktree_loading = true;
        let base = if base_branch.trim().is_empty() {
            "main".to_string()
        } else {
            base_branch
        };
        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::worktree::sync_worktree_from_base(&wt_path, &base, rebase)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.worktree_loading = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.ws_ops.worktree_notice = msg;
                        this.refresh_worktrees_panel(cx);
                    }
                    Ok(Err(err)) => this.ws_ops.worktree_notice = err.to_string(),
                    Err(err) => this.ws_ops.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn prune_stale_worktrees_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_dir.clone();
        let base = if self.review.active_branch.trim().is_empty() {
            "main".to_string()
        } else {
            self.review.active_branch.clone()
        };
        self.ws_ops.worktree_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || cnx_runtime::worktree::prune_stale_worktrees(&ws, &base, 7));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.worktree_loading = false;
                match res {
                    Ok(Ok(removed)) => {
                        this.ws_ops.worktree_notice = if this.language == Language::Chinese {
                            format!(
                                "已清理 {} 个已合并或超过 7 天未动的干净 Worktree",
                                removed.len()
                            )
                        } else {
                            format!(
                                "Pruned {} merged or clean stale (7d+) worktree(s)",
                                removed.len()
                            )
                        };
                        this.refresh_worktrees_panel(cx);
                    }
                    Ok(Err(err)) => this.ws_ops.worktree_notice = err.to_string(),
                    Err(err) => this.ws_ops.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn prune_merged_worktrees_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_dir.clone();
        self.ws_ops.worktree_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || cnx_runtime::worktree::prune_merged_worktrees(&ws));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.worktree_loading = false;
                match res {
                    Ok(Ok(removed)) => {
                        this.ws_ops.worktree_notice = if this.language == Language::Chinese {
                            format!("已清理 {} 个已合并或失效 Worktree", removed.len())
                        } else {
                            format!("Pruned {} merged/stale worktree(s)", removed.len())
                        };
                        this.refresh_worktrees_panel(cx);
                    }
                    Ok(Err(err)) => this.ws_ops.worktree_notice = err.to_string(),
                    Err(err) => this.ws_ops.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn remove_worktree_panel_entry(
        &mut self,
        path: PathBuf,
        branch: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace_dir.clone();
        self.ws_ops.worktree_loading = true;
        let worker = self.runtime.spawn_blocking(move || {
            let b = (!branch.trim().is_empty()).then_some(branch);
            cnx_runtime::worktree::remove_thread_worktree(&ws, &path, b.as_deref(), true)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.worktree_loading = false;
                match res {
                    Ok(Ok(())) => this.refresh_worktrees_panel(cx),
                    Ok(Err(err)) => this.ws_ops.worktree_notice = err.to_string(),
                    Err(err) => this.ws_ops.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_file_tree_dir(&mut self, rel_dir: String, cx: &mut Context<Self>) {
        if !self.ws_ops.file_tree_expanded.remove(&rel_dir) {
            self.ws_ops.file_tree_expanded.insert(rel_dir);
        }
        self.notify_review(cx);
    }

    pub(crate) fn toggle_file_tree_dotfiles(&mut self, cx: &mut Context<Self>) {
        self.ws_ops.file_tree_show_dotfiles = !self.ws_ops.file_tree_show_dotfiles;
        *self.caches.file_tree_cache.borrow_mut() = None;
        self.notify_review(cx);
    }

    pub(crate) fn mention_file_in_composer(
        &mut self,
        rel_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self.input_state.read(cx).value().to_string();
        let next = if cur.trim().is_empty() {
            format!("@{rel_path} ")
        } else {
            format!("{} @{rel_path} ", cur.trim_end())
        };
        self.input_state.update(cx, |i, cx| {
            i.set_value(next.clone(), window, cx);
            i.focus(window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), next);
        cx.notify();
    }

    pub(crate) fn create_file_tree_entry_action(
        &mut self,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rel = self
            .ws_ops
            .file_tree_new_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if rel.is_empty() {
            self.ws_ops.file_tree_notice = self
                .tr("请输入新路径。", "Enter a relative path first.")
                .into();
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        let rel_clone = rel.clone();
        match crate::file_browser::create_workspace_entry(&ws, &rel, is_dir) {
            Ok(_) => {
                self.ws_ops
                    .file_tree_new_path_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                *self.caches.file_tree_cache.borrow_mut() = None;
                self.ws_ops.file_tree_notice = if self.language == Language::Chinese {
                    format!("已创建 {rel_clone}")
                } else {
                    format!("Created {rel_clone}")
                };
                if !is_dir {
                    self.open_file_preview(rel_clone, cx);
                } else {
                    self.ws_ops.file_tree_expanded.insert(rel_clone);
                    self.notify_review(cx);
                }
            }
            Err(err) => {
                self.ws_ops.file_tree_notice = format!("{err:#}");
                self.notify_review(cx);
            }
        }
    }

    pub(crate) fn rename_preview_file_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(old_rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        let new_rel = self
            .ws_ops
            .file_tree_rename_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if new_rel.is_empty() {
            self.ws_ops.preview_rename_notice = self
                .tr("请输入新文件名。", "Enter new relative path.")
                .into();
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        let new_clone = new_rel.clone();
        match crate::file_browser::rename_workspace_entry(&ws, &old_rel, &new_rel) {
            Ok(_) => {
                self.ws_ops.preview_rename_notice.clear();
                self.ws_ops
                    .file_tree_rename_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                *self.caches.file_tree_cache.borrow_mut() = None;
                for tab in &mut self.ws_ops.open_file_tabs {
                    if tab.rel_path == old_rel {
                        tab.rel_path = new_clone.clone();
                    }
                }
                self.ws_ops.selected_preview_file = Some(new_clone.clone());
                self.ws_ops.file_tree_notice = if self.language == Language::Chinese {
                    format!("已重命名为 {new_clone}")
                } else {
                    format!("Renamed to {new_clone}")
                };
                self.open_file_preview(new_clone, cx);
            }
            Err(err) => {
                self.ws_ops.preview_rename_notice = format!("{err:#}");
                self.notify_review(cx);
            }
        }
    }

    pub(crate) fn delete_preview_file_action(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        let confirm_key = format!("delete:{rel}");
        match self.verify_or_arm_checkout_guarded_confirm(&confirm_key) {
            crate::interactions::parity_v12_actions::CheckoutConfirmGuardOutcome::ArmedFirstClick => {
                self.ws_ops.file_tree_notice = if self.language == Language::Chinese {
                    format!("再次点击删除以确认永久移除 {rel}")
                } else {
                    format!("Click Delete again to confirm removing {rel}")
                };
                self.notify_review(cx);
                return;
            }
            crate::interactions::parity_v12_actions::CheckoutConfirmGuardOutcome::AbortedCheckoutChanged => {
                self.ws_ops.file_tree_notice = self
                    .tr(
                        "确认期间工作区检出（分支/Worktree）已切换，已取消删除，请在新检出中重新确认。",
                        "Checkout changed while confirming Delete; cancelled—please retry in the new checkout.",
                    )
                    .into();
                self.notify_review(cx);
                return;
            }
            crate::interactions::parity_v12_actions::CheckoutConfirmGuardOutcome::ConfirmedSameCheckout => {}
        }
        let ws = self.active_workspace_dir();
        match crate::file_browser::delete_workspace_entry(&ws, &rel) {
            Ok(()) => {
                *self.caches.file_tree_cache.borrow_mut() = None;
                self.ws_ops.open_file_tabs.retain(|t| t.rel_path != rel);
                let next_tab = self
                    .ws_ops
                    .open_file_tabs
                    .last()
                    .map(|t| t.rel_path.clone());
                self.ws_ops.selected_preview_file = None;
                self.ws_ops.preview_file_content.clear();
                self.ws_ops.file_tree_notice = if self.language == Language::Chinese {
                    format!("已删除 {rel}")
                } else {
                    format!("Deleted {rel}")
                };
                if let Some(next_rel) = next_tab {
                    self.open_file_preview(next_rel, cx);
                    return;
                }
            }
            Err(err) => {
                self.ws_ops.file_tree_notice = format!("{err:#}");
            }
        }
        self.notify_review(cx);
    }

    pub fn select_xlsx_preview_sheet(&mut self, sheet_name: String, cx: &mut Context<Self>) {
        let Some(rel_path) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        if !rel_path.to_ascii_lowercase().ends_with(".xlsx") {
            return;
        }
        let ws = self.active_workspace_dir();
        self.ws_ops.file_preview_generation = self.ws_ops.file_preview_generation.wrapping_add(1);
        let generation = self.ws_ops.file_preview_generation;
        let rel_for_worker = rel_path.clone();
        let sheet_query = sheet_name;
        let worker = self.runtime.spawn_blocking(move || {
            let root = cnx_protocol::paths::canonicalize_clean(&ws)?;
            let joined = cnx_protocol::paths::join_relative_components(
                &root,
                std::path::Path::new(&rel_for_worker),
            );
            let target = cnx_protocol::paths::canonicalize_clean(&joined)?;
            anyhow::ensure!(target.starts_with(&root), "XLSX path escapes workspace");
            cnx_runtime::XlsxReader::extract_preview_from_file(&target, Some(&sheet_query), 200)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.ws_ops.file_preview_generation != generation {
                    return;
                }
                match res {
                    Ok(Ok(xlsx)) => {
                        let fmt_label = if xlsx.sheet_names.len() > 1 {
                            format!(
                                "XLSX · {} ({} sheets)",
                                xlsx.active_sheet,
                                xlsx.sheet_names.len()
                            )
                        } else {
                            format!("XLSX · {}", xlsx.active_sheet)
                        };
                        let md_summary = xlsx.to_markdown_summary();
                        *this.caches.tabular_filter_cache.borrow_mut() = None;
                        this.dev_tools.file_preview_tabular =
                            Some(file_browser::TabularFilePreview {
                                format: fmt_label,
                                headers: xlsx.headers,
                                rows: xlsx.rows,
                                total_rows: xlsx.total_rows,
                                truncated: xlsx.truncated,
                                sheets: xlsx.sheet_names,
                                active_sheet: Some(xlsx.active_sheet),
                            });
                        this.ws_ops.preview_file_content = md_summary;
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn stash_current_open_file_tab_state(&mut self, cx: &Context<Self>) {
        let Some(cur_rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        let dirty_buf = if self.ws_ops.preview_edit_mode {
            let edited = self.ws_ops.preview_edit_input.read(cx).value().to_string();
            (edited != self.ws_ops.preview_file_content).then_some(edited)
        } else {
            None
        };
        let cur_line = self.ws_ops.preview_line_start;
        if let Some(tab) = self
            .ws_ops
            .open_file_tabs
            .iter_mut()
            .find(|t| t.rel_path == cur_rel)
        {
            if dirty_buf.is_some() {
                tab.unsaved_buffer = dirty_buf;
            }
            if cur_line.is_some() {
                tab.cursor_line = cur_line;
            }
        }
    }

    pub(crate) fn ensure_open_file_tab(&mut self, rel_path: &str, target_line: Option<usize>) {
        if let Some(tab) = self
            .ws_ops
            .open_file_tabs
            .iter_mut()
            .find(|t| t.rel_path == rel_path)
        {
            if target_line.is_some() {
                tab.cursor_line = target_line;
            }
            return;
        }
        if self.ws_ops.open_file_tabs.len() >= 16 {
            if let Some(evict_idx) = self
                .ws_ops
                .open_file_tabs
                .iter()
                .position(|t| !t.pinned && t.unsaved_buffer.is_none())
            {
                self.ws_ops.open_file_tabs.remove(evict_idx);
            }
        }
        self.ws_ops
            .open_file_tabs
            .push(crate::app_state::OpenFileTab {
                rel_path: rel_path.to_string(),
                pinned: false,
                unsaved_buffer: None,
                cursor_line: target_line,
            });
    }

    pub(crate) fn close_open_file_tab_action(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let Some(pos) = self
            .ws_ops
            .open_file_tabs
            .iter()
            .position(|t| t.rel_path == rel_path)
        else {
            return;
        };
        if self.ws_ops.open_file_tabs[pos].unsaved_buffer.is_some() {
            if self.ws_ops.pending_dirty_close_tab.as_deref() != Some(rel_path.as_str()) {
                self.ws_ops.pending_dirty_close_tab = Some(rel_path.clone());
                self.ws_ops.preview_save_notice = self
                    .tr(
                        "此文件有未保存修改：请先保存；再次点击关闭将放弃更改并关闭。",
                        "This tab has unsaved changes: save first, or click close again to discard and close.",
                    )
                    .into();
                self.notify_review(cx);
                cx.notify();
                return;
            }
            self.ws_ops.pending_dirty_close_tab = None;
            if self.ws_ops.selected_preview_file.as_deref() == Some(rel_path.as_str()) {
                self.ws_ops.preview_edit_baseline = None;
                self.ws_ops.preview_edit_mode = false;
            }
        }
        self.ws_ops.open_file_tabs.remove(pos);
        if self.ws_ops.selected_preview_file.as_deref() == Some(rel_path.as_str()) {
            if let Some(next_tab) = self
                .ws_ops
                .open_file_tabs
                .get(pos.min(self.ws_ops.open_file_tabs.len().saturating_sub(1)))
                .cloned()
            {
                self.ws_ops.selected_preview_file = None;
                self.open_file_preview_with_line(next_tab.rel_path, next_tab.cursor_line, cx);
            } else {
                self.ws_ops.selected_preview_file = None;
                self.ws_ops.preview_file_content.clear();
                self.ws_ops.preview_edit_mode = false;
                self.notify_review(cx);
                cx.notify();
            }
        } else {
            self.notify_review(cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_pin_open_file_tab_action(
        &mut self,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self
            .ws_ops
            .open_file_tabs
            .iter_mut()
            .find(|t| t.rel_path == rel_path)
        {
            tab.pinned = !tab.pinned;
        }
        self.ws_ops.open_file_tabs.sort_by_key(|t| !t.pinned);
        self.notify_review(cx);
        cx.notify();
    }

    pub fn open_file_preview(&mut self, rel_path: String, cx: &mut Context<Self>) {
        self.open_file_preview_with_line(rel_path, None, cx);
    }

    pub(crate) fn open_file_preview_with_line(
        &mut self,
        rel_path: String,
        target_line: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.ws_ops.selected_preview_file.as_deref() != Some(rel_path.as_str()) {
            self.stash_current_open_file_tab_state(cx);
        }
        self.ensure_open_file_tab(&rel_path, target_line);
        let ws = self.active_workspace_dir();
        self.ws_ops.preview_rename_notice.clear();
        self.ws_ops.file_preview_generation = self.ws_ops.file_preview_generation.wrapping_add(1);
        let generation = self.ws_ops.file_preview_generation;
        self.ws_ops.file_preview_pdf = None;
        self.dev_tools.file_preview_sqlite = None;
        self.dev_tools.sqlite_query_error.clear();
        self.dev_tools.file_preview_tabular = None;
        *self.caches.tabular_filter_cache.borrow_mut() = None;
        self.dev_tools.file_tabular_raw_mode = self.preferences.preferred_tabular_raw_mode;
        self.dev_tools.file_preview_image = None;
        self.dev_tools.file_preview_image_meta = None;
        self.dev_tools.file_preview_image_bytes = None;
        self.dev_tools.file_annotation_tool = None;
        self.dev_tools.file_annotation_drag_start = None;
        self.git_tools.git_ignore_explanation = None;
        self.git_tools.git_ignore_source_jump = None;
        self.dev_tools.file_test_last_result = None;
        self.dev_tools.file_preview_markdown = None;
        self.dev_tools.file_markdown_raw_mode = self.preferences.preferred_markdown_raw_mode;
        self.dev_tools.file_preview_json = None;
        self.dev_tools.file_local_diff = None;
        self.dev_tools.file_binary_inspect = None;
        self.dev_tools.file_hex_mode = false;
        self.dev_tools.file_config_inspect = None;
        self.git_tools.confirm_restore_file_ref = None;
        self.reset_rich_file_preview_state();
        self.spawn_rich_file_preview_loader(ws.clone(), rel_path.clone(), generation, cx);
        let lower_rel = rel_path.to_ascii_lowercase();
        if lower_rel.ends_with(".pdf") {
            self.ws_ops.selected_preview_file = Some(rel_path.clone());
            self.ws_ops.preview_file_content.clear();
            self.ws_ops.file_preview_pdf = None;
            self.ws_ops.preview_line_start = target_line;
            self.ws_ops.preview_line_end = target_line;
            self.ws_ops.preview_edit_mode = false;
            self.ws_ops.preview_save_notice = self
                .tr("正在解析 PDF 文本预览…", "Extracting PDF preview…")
                .into();
            self.overlay_ui.right_panel_tab = RightPanelTab::Files;
            self.review_ui.review_visible = true;
            let worker = self.runtime.spawn_blocking(move || {
                let root = cnx_protocol::paths::canonicalize_clean(&ws)?;
                let joined = cnx_protocol::paths::join_relative_components(
                    &root,
                    std::path::Path::new(&rel_path),
                );
                let target = cnx_protocol::paths::canonicalize_clean(&joined)?;
                anyhow::ensure!(target.starts_with(&root), "PDF path escapes workspace");
                cnx_runtime::extract_pdf_preview(&target, 48_000)
            });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != generation {
                        return;
                    }
                    this.ws_ops.preview_save_notice.clear();
                    match res {
                        Ok(Ok(pdf)) => this.ws_ops.file_preview_pdf = Some(pdf),
                        Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                        Err(err) => this.review_ui.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                    cx.notify();
                });
            })
            .detach();
            self.notify_review(cx);
            cx.notify();
            return;
        }
        if lower_rel.ends_with(".xlsx") {
            self.ws_ops.selected_preview_file = Some(rel_path.clone());
            self.ws_ops.preview_file_content.clear();
            self.ws_ops.preview_line_start = None;
            self.ws_ops.preview_line_end = None;
            self.ws_ops.preview_edit_mode = false;
            self.ws_ops.preview_save_notice = self
                .tr(
                    "正在解析 XLSX 表格预览…",
                    "Extracting XLSX spreadsheet preview…",
                )
                .into();
            self.overlay_ui.right_panel_tab = RightPanelTab::Files;
            self.review_ui.review_visible = true;
            let rel_for_worker = rel_path.clone();
            let worker = self.runtime.spawn_blocking(move || {
                let root = cnx_protocol::paths::canonicalize_clean(&ws)?;
                let joined = cnx_protocol::paths::join_relative_components(
                    &root,
                    std::path::Path::new(&rel_for_worker),
                );
                let target = cnx_protocol::paths::canonicalize_clean(&joined)?;
                anyhow::ensure!(target.starts_with(&root), "XLSX path escapes workspace");
                cnx_runtime::XlsxReader::extract_preview_from_file(&target, None, 200)
            });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != generation {
                        return;
                    }
                    this.ws_ops.preview_save_notice.clear();
                    match res {
                        Ok(Ok(xlsx)) => {
                            let fmt_label = if xlsx.sheet_names.len() > 1 {
                                format!(
                                    "XLSX · {} ({} sheets)",
                                    xlsx.active_sheet,
                                    xlsx.sheet_names.len()
                                )
                            } else {
                                format!("XLSX · {}", xlsx.active_sheet)
                            };
                            let md_summary = xlsx.to_markdown_summary();
                            *this.caches.tabular_filter_cache.borrow_mut() = None;
                            this.dev_tools.file_preview_tabular =
                                Some(file_browser::TabularFilePreview {
                                    format: fmt_label,
                                    headers: xlsx.headers,
                                    rows: xlsx.rows,
                                    total_rows: xlsx.total_rows,
                                    truncated: xlsx.truncated,
                                    sheets: xlsx.sheet_names,
                                    active_sheet: Some(xlsx.active_sheet),
                                });
                            this.ws_ops.selected_preview_file = Some(rel_path);
                            this.ws_ops.preview_file_content = md_summary;
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                        Err(err) => this.review_ui.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                    cx.notify();
                });
            })
            .detach();
            self.notify_review(cx);
            cx.notify();
            return;
        }
        if lower_rel.ends_with(".docx") {
            self.ws_ops.selected_preview_file = Some(rel_path.clone());
            self.ws_ops.preview_file_content.clear();
            self.ws_ops.preview_line_start = None;
            self.ws_ops.preview_line_end = None;
            self.ws_ops.preview_edit_mode = false;
            self.ws_ops.preview_save_notice = self
                .tr(
                    "正在解析 DOCX 文档预览…",
                    "Extracting DOCX document preview…",
                )
                .into();
            self.overlay_ui.right_panel_tab = RightPanelTab::Files;
            self.review_ui.review_visible = true;
            let rel_for_worker = rel_path.clone();
            let worker = self.runtime.spawn_blocking(move || {
                let root = cnx_protocol::paths::canonicalize_clean(&ws)?;
                let joined = cnx_protocol::paths::join_relative_components(
                    &root,
                    std::path::Path::new(&rel_for_worker),
                );
                let target = cnx_protocol::paths::canonicalize_clean(&joined)?;
                anyhow::ensure!(target.starts_with(&root), "DOCX path escapes workspace");
                let text = cnx_runtime::DocxReader::extract_text_from_file(&target)?;
                let blocks = file_browser::parse_markdown_preview(&text);
                anyhow::Ok((text, blocks))
            });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != generation {
                        return;
                    }
                    this.ws_ops.preview_save_notice.clear();
                    match res {
                        Ok(Ok((text, blocks))) => {
                            this.dev_tools.file_preview_markdown = Some(blocks);
                            this.ws_ops.selected_preview_file = Some(rel_path);
                            this.ws_ops.preview_file_content = text;
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                        Err(err) => this.review_ui.review_action_notice = err.to_string(),
                    }
                    this.notify_review(cx);
                    cx.notify();
                });
            })
            .detach();
            self.notify_review(cx);
            cx.notify();
            return;
        }
        self.ws_ops.file_preview_pdf = None;
        if file_browser::is_sqlite_path(&rel_path) {
            self.ws_ops.selected_preview_file = Some(rel_path.clone());
            self.ws_ops.preview_file_content.clear();
            self.ws_ops.preview_line_start = None;
            self.ws_ops.preview_line_end = None;
            self.ws_ops.preview_edit_mode = false;
            self.dev_tools.sqlite_busy = true;
            self.overlay_ui.right_panel_tab = RightPanelTab::Files;
            self.review_ui.review_visible = true;
            let rel_clone = rel_path.clone();
            let worker = self.runtime.spawn_blocking(move || {
                file_browser::inspect_sqlite_schema_readonly(&ws, &rel_clone, 50)
            });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != generation {
                        return;
                    }
                    this.dev_tools.sqlite_busy = false;
                    match res {
                        Ok(Ok(prev)) => this.dev_tools.file_preview_sqlite = Some(prev),
                        Ok(Err(err)) => this.dev_tools.sqlite_query_error = format!("{err:#}"),
                        Err(err) => {
                            this.dev_tools.sqlite_query_error = format!("Task error: {err}")
                        }
                    }
                    this.notify_review(cx);
                    cx.notify();
                });
            })
            .detach();
            self.notify_review(cx);
            cx.notify();
            return;
        }
        if review::is_previewable_image_path(&rel_path) {
            self.ws_ops.selected_preview_file = Some(rel_path.clone());
            self.ws_ops.preview_file_content.clear();
            self.ws_ops.preview_line_start = None;
            self.ws_ops.preview_line_end = None;
            self.ws_ops.preview_edit_mode = false;
            self.ws_ops.preview_save_notice = self
                .tr("正在加载图片预览…", "Loading image preview…")
                .into();
            self.overlay_ui.right_panel_tab = RightPanelTab::Files;
            self.review_ui.review_visible = true;
            let rel_clone = rel_path.clone();
            let worker = self
                .runtime
                .spawn(async move { review::load_preview_image_bytes(&ws, &rel_clone).await });
            cx.spawn(async move |this, cx| {
                let res = worker.await;
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != generation {
                        return;
                    }
                    this.ws_ops.preview_save_notice.clear();
                    if let Ok(Some(bytes)) = res {
                        let probed = file_browser::probe_image_dimensions(&bytes);
                        let fmt_str = probed.map(|(f, _, _)| f.to_string()).unwrap_or_else(|| {
                            std::path::Path::new(&rel_path)
                                .extension()
                                .and_then(|e| e.to_str())
                                .unwrap_or("IMG")
                                .to_ascii_uppercase()
                        });
                        let meta = file_browser::ImageFileMeta {
                            rel_path: rel_path.clone(),
                            format: fmt_str,
                            byte_size: bytes.len(),
                            width: probed.map(|(_, w, _)| w),
                            height: probed.map(|(_, _, h)| h),
                        };
                        this.dev_tools.file_preview_image =
                            Self::decode_preview_image(&rel_path, bytes.clone());
                        this.dev_tools.file_preview_image_meta = Some(meta);
                        this.dev_tools.file_preview_image_bytes = Some(bytes);
                    } else {
                        this.review_ui.review_action_notice = this
                            .tr(
                                "图片读取失败或超过 20MB 限制",
                                "Failed to load image (or > 20MB limit)",
                            )
                            .into();
                    }
                    this.notify_review(cx);
                    cx.notify();
                });
            })
            .detach();
            self.notify_review(cx);
            cx.notify();
            return;
        }
        let same_file = self.ws_ops.selected_preview_file.as_deref() == Some(rel_path.as_str());
        if !same_file {
            self.ws_ops.selected_preview_file = Some(rel_path.clone());
            self.ws_ops.preview_file_content.clear();
        }
        self.ws_ops.preview_line_start = target_line;
        self.ws_ops.preview_line_end = target_line;
        self.ws_ops.preview_edit_mode = false;
        self.ws_ops.preview_save_notice =
            self.tr("正在加载文件预览…", "Loading file preview…").into();
        self.overlay_ui.right_panel_tab = RightPanelTab::Files;
        self.review_ui.review_visible = true;
        if same_file && !self.ws_ops.preview_file_content.is_empty() {
            if let Some(line) = target_line {
                self.scroll_ui
                    .file_preview_scroll
                    .scroll_to_item(line.saturating_sub(1), gpui::ScrollStrategy::Center);
            }
        }
        let rel_for_worker = rel_path.clone();
        let worker = self.runtime.spawn_blocking(move || {
            let text = file_browser::read_preview_file(&ws, &rel_for_worker, 128 * 1024)?;
            let tabular = if file_browser::is_tabular_data_path(&rel_for_worker) {
                Some(file_browser::parse_tabular_preview(
                    &rel_for_worker,
                    &text,
                    200,
                ))
            } else {
                None
            };
            let markdown = if file_browser::is_markdown_path(&rel_for_worker) {
                Some(file_browser::parse_markdown_preview(&text))
            } else {
                None
            };
            let json = if file_browser::is_json_path(&rel_for_worker) {
                Some(file_browser::inspect_json_document(&text))
            } else {
                None
            };
            let cfg_inspect = if file_browser::is_toml_or_yaml_path(&rel_for_worker) {
                Some(file_browser::inspect_toml_or_yaml(&rel_for_worker, &text))
            } else {
                None
            };
            Ok::<_, anyhow::Error>((text, tabular, markdown, json, cfg_inspect))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.ws_ops.file_preview_generation != generation {
                    return;
                }
                this.ws_ops.preview_save_notice.clear();
                match res {
                    Ok(Ok((text, tabular, markdown, json, cfg_inspect))) => {
                        *this.caches.tabular_filter_cache.borrow_mut() = None;
                        this.dev_tools.file_preview_tabular = tabular;
                        this.dev_tools.file_preview_markdown = markdown;
                        this.dev_tools.file_preview_json = json;
                        this.dev_tools.file_config_inspect = cfg_inspect;
                        this.ws_ops.selected_preview_file = Some(rel_path);
                        this.ws_ops.preview_file_content = text;
                        this.ws_ops.preview_line_start = target_line;
                        this.ws_ops.preview_line_end = target_line;
                        this.ws_ops.preview_edit_mode = false;
                        this.overlay_ui.right_panel_tab = RightPanelTab::Files;
                        this.review_ui.review_visible = true;
                        if let Some(line) = target_line {
                            this.scroll_ui.file_preview_scroll.scroll_to_item(
                                line.saturating_sub(1),
                                gpui::ScrollStrategy::Center,
                            );
                        }
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = err.to_string();
                    }
                    Err(err) => {
                        this.review_ui.review_action_notice = err.to_string();
                    }
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
        cx.notify();
    }

    pub(crate) fn new_transcript_list(&self, cx: &Context<Self>) -> gpui::ListState {
        let list = gpui::ListState::new(0, gpui::ListAlignment::Bottom, px(300.));
        list.set_follow_mode(gpui::FollowMode::Tail);
        let weak = cx.weak_entity();
        list.set_scroll_handler(move |event, _window, cx| {
            let following = event.is_following_tail;
            let scrolled = event.is_scrolled;
            let _ = weak.update(cx, |this, cx| {
                if scrolled {
                    if !following && this.scroll_ui.scroll_pinned {
                        this.scroll_ui.scroll_pinned = false;
                        if this.overlay_ui.paused_follow_anchor_count.is_none() {
                            this.overlay_ui.paused_follow_anchor_count =
                                Some(this.session.messages.len());
                        }
                        this.scroll_ui
                            .transcript_list
                            .set_follow_mode(gpui::FollowMode::Normal);
                        this.notify_transcript(cx);
                    } else if following && !this.scroll_ui.scroll_pinned {
                        this.scroll_ui.scroll_pinned = true;
                        this.overlay_ui.paused_follow_anchor_count = None;
                        this.scroll_ui
                            .transcript_list
                            .set_follow_mode(gpui::FollowMode::Tail);
                        this.notify_transcript(cx);
                    }
                    this.note_transcript_user_scroll(cx);
                }
            });
        });
        list
    }

    pub fn open_file_preview_at_line(
        &mut self,
        rel_path: String,
        line: usize,
        cx: &mut Context<Self>,
    ) {
        self.open_file_preview_with_line(rel_path, Some(line), cx);
    }

    pub fn select_preview_line(&mut self, line: usize, cx: &mut Context<Self>) {
        match (self.ws_ops.preview_line_start, self.ws_ops.preview_line_end) {
            (Some(s), Some(e)) if s == e && line != s => {
                self.ws_ops.preview_line_start = Some(s.min(line));
                self.ws_ops.preview_line_end = Some(s.max(line));
            }
            _ => {
                self.ws_ops.preview_line_start = Some(line);
                self.ws_ops.preview_line_end = Some(line);
            }
        }
        self.notify_review(cx);
    }

    pub fn send_preview_snippet_to_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rel_path) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        let lo = self.ws_ops.preview_line_start.unwrap_or(1);
        let hi = self.ws_ops.preview_line_end.unwrap_or(lo).max(lo);
        let snippet = file_browser::format_line_range_snippet(
            &rel_path,
            &self.ws_ops.preview_file_content,
            lo,
            hi,
        );
        let short_name = rel_path
            .rsplit('/')
            .next()
            .unwrap_or(rel_path.as_str())
            .to_string();
        self.attach_quote_chip(
            crate::widget_state_model::QuoteSourceKind::FileLines,
            short_name,
            rel_path,
            Some((lo, hi)),
            snippet,
            Some(window),
            cx,
        );
    }

    pub fn preview_checkpoint_file(
        &mut self,
        turn_id: String,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.session_workspace_dir(&self.session.id);
        let preview = self
            .task_states
            .get(&self.session.id)
            .and_then(|st| st.rewind_records.get(&turn_id))
            .and_then(|rec| rec.files.iter().find(|f| f.path == rel_path))
            .map(|baseline| cnx_runtime::rewind::preview_file_checkpoint_diff(&ws, baseline))
            .unwrap_or_default();
        self.ws_ops.selected_checkpoint_turn = Some(turn_id);
        self.ws_ops.selected_checkpoint_file = Some(rel_path);
        self.ws_ops.checkpoint_diff_preview = preview;
        cx.notify();
    }

    pub fn rewind_checkpoint_single_file_action(
        &mut self,
        turn_id: String,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.session_workspace_dir(&self.session.id);
        let Some(rec) = self
            .task_states
            .get(&self.session.id)
            .and_then(|st| st.rewind_records.get(&turn_id))
            .cloned()
        else {
            return;
        };
        match cnx_runtime::rewind::rewind_single_file(&ws, &rec, &rel_path, true) {
            Ok(cnx_runtime::rewind::RewindOutcome::Restored { .. }) => {
                self.ws_ops.checkpoint_diff_preview =
                    format!("Restored `{rel_path}` from turn {turn_id}");
                self.refresh_review(cx);
            }
            Ok(other) => {
                self.ws_ops.checkpoint_diff_preview =
                    format!("Single-file rewind status: {other:?}");
            }
            Err(err) => {
                self.ws_ops.checkpoint_diff_preview = format!("Rewind error: {err}");
            }
        }
        cx.notify();
    }

    pub fn export_active_session_markdown(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let export_dir = desktop_state::state_root().join("exports");
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    github::guard_export_panic("export markdown", move || {
                        let dest =
                            export_dir.join(github::build_session_export_filename(&session, "md"));
                        std::fs::create_dir_all(&export_dir).map_err(|err| err.to_string())?;
                        let (md, redacted_count) =
                            github::export_session_markdown_with_count(&session);
                        std::fs::write(&dest, md).map_err(|err| err.to_string())?;
                        Ok((dest, redacted_count))
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok((dest, redacted_count)) => {
                        let suffix = if redacted_count > 0 {
                            if this.language == Language::Chinese {
                                format!("（已自动脱敏 {redacted_count} 处敏感密钥）")
                            } else {
                                format!(" (auto-redacted {redacted_count} secret(s))")
                            }
                        } else {
                            String::new()
                        };
                        let notice = if this.language == Language::Chinese {
                            format!("已导出 Markdown：{dir}{suffix}", dir = dest.display())
                        } else {
                            format!("Exported Markdown: {}{suffix}", dest.display())
                        };
                        this.aux_ui.export_notice = notice.clone();
                        this.status_message = notice.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Success,
                            this.tr("已导出 Markdown", "Markdown exported").to_string(),
                            Some(notice),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.aux_ui.export_notice = err.clone();
                        this.status_message = err.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("导出 Markdown 失败", "Markdown export failed")
                                .to_string(),
                            Some(err),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn export_active_session_json(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let export_dir = desktop_state::state_root().join("exports");
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    github::guard_export_panic("export json", move || {
                        let dest = export_dir.join(github::build_session_export_filename(
                            &session,
                            "session.json",
                        ));
                        std::fs::create_dir_all(&export_dir).map_err(|err| err.to_string())?;
                        let json = github::export_session_json(&session)
                            .map_err(|err| format!("{err:#}"))?;
                        std::fs::write(&dest, json).map_err(|err| err.to_string())?;
                        Ok(dest)
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(dest) => {
                        this.aux_ui.export_notice = format!("Exported JSON: {}", dest.display());
                        this.status_message = this.aux_ui.export_notice.clone();
                    }
                    Err(err) => {
                        this.aux_ui.export_notice = err.clone();
                        this.status_message = err.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("导出 JSON 失败", "JSON export failed").to_string(),
                            Some(err),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn export_active_session_html(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let export_dir = desktop_state::state_root().join("exports");
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    github::guard_export_panic("export html", move || {
                        let dest = export_dir
                            .join(github::build_session_export_filename(&session, "html"));
                        std::fs::create_dir_all(&export_dir).map_err(|err| err.to_string())?;
                        let (html, redacted_count) =
                            github::export_session_html_with_count(&session);
                        std::fs::write(&dest, html).map_err(|err| err.to_string())?;
                        Ok((dest, redacted_count))
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok((dest, redacted_count)) => {
                        let _ = crate::open_external::launch_in_default_browser(dest.as_os_str());
                        let suffix = if redacted_count > 0 {
                            if this.language == Language::Chinese {
                                format!("（已自动脱敏 {redacted_count} 处敏感密钥）")
                            } else {
                                format!(" (auto-redacted {redacted_count} secret(s))")
                            }
                        } else {
                            String::new()
                        };
                        this.aux_ui.export_notice =
                            format!("Exported HTML: {}{suffix}", dest.display());
                        this.status_message = this.aux_ui.export_notice.clone();
                    }
                    Err(err) => {
                        this.aux_ui.export_notice = err.clone();
                        this.status_message = err.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("导出独立 HTML 失败", "HTML export failed")
                                .to_string(),
                            Some(err),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn share_active_session_gist(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.aux_ui.export_notice = self
            .tr(
                "正在脱敏并上传至 GitHub Gist...",
                "Redacting secrets & creating GitHub Gist...",
            )
            .into();
        let worker = self.runtime.spawn_blocking(move || {
            github::guard_export_panic("gist share", move || {
                let (md, redacted_count) = github::export_session_markdown_with_count(&session);
                let filename = format!("codex-session-{}.md", session.id);
                let desc = format!("Codex Native session: {}", session.title);
                let url = github::create_github_gist(&ws, &filename, &md, false, &desc, &proxy)
                    .map_err(|err| format!("{err:#}"))?;
                Ok((url, redacted_count))
            })
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok((url, redacted_count))) => {
                        let suffix = if redacted_count > 0 {
                            if this.language == Language::Chinese {
                                format!("（已自动脱敏 {redacted_count} 处敏感密钥）")
                            } else {
                                format!(" (auto-redacted {redacted_count} secret(s))")
                            }
                        } else {
                            String::new()
                        };
                        this.aux_ui.export_notice = format!("Gist created: {url}{suffix}");
                        this.status_message = this.aux_ui.export_notice.clone();
                    }
                    Ok(Err(err)) => {
                        this.aux_ui.export_notice = format!("Gist error: {err}");
                        this.status_message = this.aux_ui.export_notice.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("分享 Gist 失败", "Gist share failed").to_string(),
                            Some(err),
                            cx,
                        );
                    }
                    Err(err) => {
                        let msg = format!("Gist error: {err}");
                        this.aux_ui.export_notice = msg.clone();
                        this.status_message = msg.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("分享 Gist 失败", "Gist share failed").to_string(),
                            Some(msg),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn handle_dropped_external_paths(
        &mut self,
        paths: &[std::path::PathBuf],
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.attach_external_paths(paths, cx);
    }

    // ── Network & GitHub Proxy ──────────────────────────────────────────────

    pub fn save_proxy_settings(&mut self, cx: &mut Context<Self>) {
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let http_proxy = sr.proxy_http_input.read(cx).value().trim().to_string();
        let https_proxy = sr.proxy_https_input.read(cx).value().trim().to_string();
        let all_proxy = sr.proxy_all_input.read(cx).value().trim().to_string();
        let gh_clone_proxy = sr.proxy_gh_clone_input.read(cx).value().trim().to_string();
        let github_api_proxy = sr.proxy_gh_api_input.read(cx).value().trim().to_string();
        self.preferences.proxy.http_proxy = http_proxy;
        self.preferences.proxy.https_proxy = https_proxy;
        self.preferences.proxy.all_proxy = all_proxy;
        self.preferences.proxy.gh_clone_proxy = gh_clone_proxy;
        self.preferences.proxy.github_api_proxy = github_api_proxy;
        cnx_runtime::clear_mirror_health_cache();
        self.schedule_save(cx);
        self.sync_remote.proxy_notice = self
            .tr(
                "代理配置已保存（将作用于 GitHub CLI、克隆与同步）",
                "Proxy settings saved (applies to gh CLI, git clone & sync)",
            )
            .into();
        cx.notify();
    }

    pub fn clear_proxy_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.proxy = cnx_runtime::ProxyConfig::default();
        cnx_runtime::clear_mirror_health_cache();
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            let inputs = [
                sr.proxy_http_input.clone(),
                sr.proxy_https_input.clone(),
                sr.proxy_all_input.clone(),
                sr.proxy_gh_clone_input.clone(),
                sr.proxy_gh_api_input.clone(),
            ];
            for input in inputs {
                input.update(cx, |i, cx| i.set_value("", window, cx));
            }
        }
        self.schedule_save(cx);
        self.sync_remote.proxy_notice = self.tr("已清空代理设置", "Cleared proxy settings").into();
        cx.notify();
    }

    pub fn toggle_builtin_gh_mirrors(&mut self, cx: &mut Context<Self>) {
        self.preferences.proxy.enable_builtin_gh_mirrors =
            !self.preferences.proxy.enable_builtin_gh_mirrors;
        cnx_runtime::clear_mirror_health_cache();
        self.schedule_save(cx);
        self.sync_remote.proxy_notice = if self.preferences.proxy.enable_builtin_gh_mirrors {
            self.tr(
                "已启用内置 gh-proxy 与 HuggingFace 镜像自动回退",
                "Enabled built-in gh-proxy and HuggingFace mirror fallback",
            )
            .into()
        } else {
            self.tr(
                "已关闭内置 gh-proxy 镜像自动回退",
                "Disabled built-in gh-proxy mirror fallback",
            )
            .into()
        };
        cx.notify();
    }

    pub fn probe_and_select_fastest_github_mirror(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sync_remote.proxy_probing {
            return;
        }
        let mut proxy = self.preferences.proxy.clone();
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            proxy.http_proxy = sr.proxy_http_input.read(cx).value().trim().to_string();
            proxy.https_proxy = sr.proxy_https_input.read(cx).value().trim().to_string();
            proxy.all_proxy = sr.proxy_all_input.read(cx).value().trim().to_string();
            proxy.gh_clone_proxy = sr.proxy_gh_clone_input.read(cx).value().trim().to_string();
            proxy.github_api_proxy = sr.proxy_gh_api_input.read(cx).value().trim().to_string();
        }
        self.sync_remote.proxy_probing = true;
        self.sync_remote.proxy_notice = self
            .tr(
                "正在并发测试 GitHub 直连与 gh-proxy 镜像节点...",
                "Probing direct GitHub and gh-proxy mirrors...",
            )
            .into();
        cx.notify();

        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::probe_github_mirrors(&proxy).await });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.sync_remote.proxy_probing = false;
                    match res {
                        Ok(results) => {
                            let is_zh = this.language == Language::Chinese;
                            let summary = results
                                .iter()
                                .map(|r| {
                                    if let Some(ms) = r.latency_ms {
                                        format!("{}: {ms}ms", r.label)
                                    } else {
                                        format!("{}: {}", r.label, if is_zh { "不可用" } else { "failed" })
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(" | ");
                            let direct_ok = results
                                .iter()
                                .any(|r| r.mirror_prefix.is_none() && r.reachable);
                            let best_mirror = results
                                .iter()
                                .find(|r| r.reachable && r.mirror_prefix.is_some())
                                .and_then(|r| r.mirror_prefix.clone());
                            if !direct_ok {
                                if let Some(prefix) = best_mirror {
                                    this.preferences.proxy.enable_builtin_gh_mirrors = true;
                                    this.preferences.proxy.gh_clone_proxy = prefix.clone();
                                    if let Some(sr) = this.sync_remote.inputs.as_ref() {
                                        sr.proxy_gh_clone_input
                                            .update(cx, |i, cx| i.set_value(prefix.clone(), window, cx));
                                    }
                                    this.schedule_save(cx);
                                    this.sync_remote.proxy_notice = if is_zh {
                                        format!("直连不可用，已自动启用镜像回退并选用 {prefix}（{summary}）")
                                    } else {
                                        format!("Direct unreachable; auto-enabled mirrors and selected {prefix} ({summary})")
                                    };
                                } else {
                                    this.sync_remote.proxy_notice = if is_zh {
                                        format!("所有节点均不可用，请检查 HTTP/SOCKS 代理或网络（{summary}）")
                                    } else {
                                        format!("All endpoints unreachable; check HTTP/SOCKS proxy ({summary})")
                                    };
                                }
                            } else {
                                this.sync_remote.proxy_notice = if is_zh {
                                    format!("GitHub 直连正常（{summary}）")
                                } else {
                                    format!("Direct GitHub reachable ({summary})")
                                };
                            }
                        }
                        Err(err) => {
                            this.sync_remote.proxy_notice = format!("Mirror probe failed: {err}");
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(crate) fn gh_proxy_recovery_hint(&self) -> &'static str {
        if !self.preferences.proxy.enable_builtin_gh_mirrors
            && self.preferences.proxy.gh_clone_proxy.trim().is_empty()
        {
            self.tr(
                "（提示：若直连 GitHub 受限，可在「设置 → 网络与 GitHub 代理」开启内置 gh-proxy 镜像回退或点击测速）",
                " (Tip: Enable built-in gh-proxy mirror fallback in Settings -> Network & GitHub Proxy if GitHub is blocked.)",
            )
        } else {
            ""
        }
    }

    // ── Private GitHub Gist E2E Session Sync ────────────────────────────────

    pub fn save_gist_sync_settings(&mut self, cx: &mut Context<Self>) {
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let gist_id = sr.gist_id_input.read(cx).value().trim().to_string();
        let pass = sr.gist_passphrase_input.read(cx).value().trim().to_string();
        let tok = sr.gist_token_input.read(cx).value().trim().to_string();
        self.preferences.gist_sync.gist_id = gist_id;
        let store = CredentialStore::new(CredentialStore::default_path());
        if !pass.is_empty() {
            if let Err(err) = store.save_named_secret("gist_sync_passphrase", &pass) {
                self.sync_remote.gist_sync_status = format!("Failed to save passphrase: {err}");
                cx.notify();
                return;
            }
        }
        if !tok.is_empty() {
            if let Err(err) = store.save_named_secret("gist_sync_token", &tok) {
                self.sync_remote.gist_sync_status = format!("Failed to save GitHub token: {err}");
                cx.notify();
                return;
            }
        }
        self.schedule_save(cx);
        self.sync_remote.gist_sync_status = self
            .tr(
                "Gist 同步配置已保存（密钥与口令仅存入本地凭证库）",
                "Gist sync settings saved (secrets kept in CredentialStore only)",
            )
            .into();
        cx.notify();
    }

    pub fn toggle_gist_sync_enabled(&mut self, cx: &mut Context<Self>) {
        self.preferences.gist_sync.enabled = !self.preferences.gist_sync.enabled;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_gist_auto_sync(&mut self, cx: &mut Context<Self>) {
        self.preferences.gist_sync.auto_sync = !self.preferences.gist_sync.auto_sync;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn gist_sync_push_now(&mut self, cx: &mut Context<Self>) {
        if self.sync_remote.gist_sync_busy {
            return;
        }
        let (typed_id, typed_pass, typed_tok) = if let Some(sr) = self.sync_remote.inputs.as_ref() {
            (
                sr.gist_id_input.read(cx).value().trim().to_string(),
                sr.gist_passphrase_input.read(cx).value().trim().to_string(),
                sr.gist_token_input.read(cx).value().trim().to_string(),
            )
        } else {
            (String::new(), String::new(), String::new())
        };
        if !typed_id.is_empty() {
            self.preferences.gist_sync.gist_id = typed_id;
        }
        let store = CredentialStore::new(CredentialStore::default_path());
        if !typed_pass.is_empty() {
            let _ = store.save_named_secret("gist_sync_passphrase", &typed_pass);
        }
        if !typed_tok.is_empty() {
            let _ = store.save_named_secret("gist_sync_token", &typed_tok);
        }
        let passphrase = if !typed_pass.is_empty() {
            typed_pass
        } else {
            store
                .get_named_secret("gist_sync_passphrase")
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        if passphrase.trim().is_empty() {
            self.sync_remote.gist_sync_status = self
                .tr(
                    "请先设置端到端加密口令 (Passphrase)",
                    "Enter an E2E encryption passphrase first",
                )
                .into();
            cx.notify();
            return;
        }
        let explicit_tok = if !typed_tok.is_empty() {
            Some(typed_tok)
        } else {
            store.get_named_secret("gist_sync_token").ok().flatten()
        };
        let proxy = self.preferences.proxy.clone();
        let cfg = self.preferences.gist_sync.clone();
        let project_key = self.workspace_dir.to_string_lossy().into_owned();

        let mut sessions: Vec<cnx_runtime::Session> =
            self.session_history.values().cloned().collect();
        if !self.session.messages.is_empty() {
            sessions.retain(|s| s.id != self.session.id);
            sessions.push(self.session.clone());
        }
        sessions.sort_by_key(|a| std::cmp::Reverse(a.updated_at));

        self.sync_remote.gist_sync_busy = true;
        self.sync_remote.gist_sync_status = self
            .tr(
                "正在加密上传会话至私有 Gist...",
                "Encrypting & pushing sessions to private Gist...",
            )
            .into();
        let worker = self.runtime.spawn(async move {
            let tok =
                cnx_runtime::gist_sync::resolve_github_token(explicit_tok.as_deref(), &proxy)?;
            cnx_runtime::gist_sync::push_sessions_to_gist(
                &cfg,
                &tok,
                &passphrase,
                &project_key,
                &sessions,
                &proxy,
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.gist_sync_busy = false;
                match res {
                    Ok(Ok(result)) => {
                        this.preferences.gist_sync.gist_id = result.gist_id.clone();
                        this.preferences.gist_sync.last_etag = result.etag.clone();
                        this.preferences.gist_sync.last_synced_at = Some(result.synced_at);
                        this.schedule_save(cx);
                        this.sync_remote.gist_sync_status = if this.language == Language::Chinese {
                            format!(
                                "已推送 {} 个加密会话到 Gist ({})",
                                result.pushed_sessions, result.gist_id
                            )
                        } else {
                            format!(
                                "Pushed {} encrypted session(s) to Gist ({})",
                                result.pushed_sessions, result.gist_id
                            )
                        };
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.gist_sync_status = format!("Push failed: {err}")
                    }
                    Err(err) => {
                        this.sync_remote.gist_sync_status = format!("Push task error: {err}")
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn gist_sync_pull_now(&mut self, cx: &mut Context<Self>) {
        if self.sync_remote.gist_sync_busy {
            return;
        }
        let (typed_id, typed_pass, typed_tok) = if let Some(sr) = self.sync_remote.inputs.as_ref() {
            (
                sr.gist_id_input.read(cx).value().trim().to_string(),
                sr.gist_passphrase_input.read(cx).value().trim().to_string(),
                sr.gist_token_input.read(cx).value().trim().to_string(),
            )
        } else {
            (String::new(), String::new(), String::new())
        };
        if !typed_id.is_empty() {
            self.preferences.gist_sync.gist_id = typed_id;
        }
        if self.preferences.gist_sync.gist_id.trim().is_empty() {
            self.sync_remote.gist_sync_status = self
                .tr(
                    "请先填写 Gist ID 或先执行一次 Push 创建",
                    "Enter a Gist ID or Push first to create one",
                )
                .into();
            cx.notify();
            return;
        }
        let store = CredentialStore::new(CredentialStore::default_path());
        if !typed_pass.is_empty() {
            let _ = store.save_named_secret("gist_sync_passphrase", &typed_pass);
        }
        if !typed_tok.is_empty() {
            let _ = store.save_named_secret("gist_sync_token", &typed_tok);
        }
        let passphrase = if !typed_pass.is_empty() {
            typed_pass
        } else {
            store
                .get_named_secret("gist_sync_passphrase")
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        if passphrase.trim().is_empty() {
            self.sync_remote.gist_sync_status = self
                .tr("缺少解密口令 (Passphrase)", "Missing decryption passphrase")
                .into();
            cx.notify();
            return;
        }
        let explicit_tok = if !typed_tok.is_empty() {
            Some(typed_tok)
        } else {
            store.get_named_secret("gist_sync_token").ok().flatten()
        };
        let proxy = self.preferences.proxy.clone();
        let cfg = self.preferences.gist_sync.clone();

        self.sync_remote.gist_sync_busy = true;
        self.sync_remote.gist_sync_status = self
            .tr(
                "正在从私有 Gist 拉取会话...",
                "Pulling encrypted sessions from private Gist...",
            )
            .into();
        let worker = self.runtime.spawn(async move {
            let tok =
                cnx_runtime::gist_sync::resolve_github_token(explicit_tok.as_deref(), &proxy)?;
            cnx_runtime::gist_sync::pull_sessions_from_gist(&cfg, &tok, &passphrase, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.gist_sync_busy = false;
                match res {
                    Ok(Ok(cnx_runtime::GistPullOutcome::NotModified { etag })) => {
                        this.preferences.gist_sync.last_etag = etag;
                        this.preferences.gist_sync.last_synced_at = Some(desktop_state::now());
                        this.schedule_save(cx);
                        this.sync_remote.gist_sync_status = this
                            .tr(
                                "远端 Gist 无变更 (304 Not Modified)",
                                "Remote Gist up to date (304)",
                            )
                            .into();
                    }
                    Ok(Ok(cnx_runtime::GistPullOutcome::Updated {
                        sessions,
                        etag,
                        synced_at,
                        ..
                    })) => {
                        let mut local_map = this.session_history.clone();
                        local_map.insert(this.session.id.clone(), this.session.clone());
                        let (merged, count) =
                            cnx_runtime::gist_sync::merge_synced_sessions(&local_map, sessions);
                        for sess in merged {
                            if sess.id == this.session.id && !this.is_executing {
                                this.session = sess.clone();
                            }
                            if let Some(entry) =
                                this.conversations.iter_mut().find(|c| c.id == sess.id)
                            {
                                entry.title = sess.title.clone();
                            } else {
                                this.conversations.push(ConversationItem {
                                    id: sess.id.clone(),
                                    title: sess.title.clone(),
                                    is_active: sess.id == this.session.id,
                                });
                            }
                            this.session_summaries.insert(
                                sess.id.clone(),
                                desktop_state::SessionSummary::from_session(&sess),
                            );
                            this.session_history.insert(sess.id.clone(), sess);
                        }
                        this.preferences.gist_sync.last_etag = etag;
                        this.preferences.gist_sync.last_synced_at = Some(synced_at);
                        this.persist_active_session();
                        cx.emit(projects::ProjectEvent::RefreshTree);
                        this.sync_remote.gist_sync_status = if this.language == Language::Chinese {
                            format!("同步完成：合并更新 {count} 个会话")
                        } else {
                            format!("Pulled & merged {count} updated session(s)")
                        };
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.gist_sync_status = format!("Pull failed: {err}")
                    }
                    Err(err) => {
                        this.sync_remote.gist_sync_status = format!("Pull task error: {err}")
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn start_gist_sync_poller(&mut self, cx: &mut Context<Self>) {
        self.sync_remote.gist_poll_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(60))
                .await;
            let keep_going = this
                .update(cx, |this, cx| {
                    if !this.preferences.gist_sync.enabled
                        || !this.preferences.gist_sync.auto_sync
                        || this.preferences.gist_sync.gist_id.trim().is_empty()
                        || this.sync_remote.gist_sync_busy
                    {
                        return;
                    }
                    let interval = this.preferences.gist_sync.poll_interval_secs.max(60);
                    let last = this.preferences.gist_sync.last_synced_at.unwrap_or(0);
                    if desktop_state::now().saturating_sub(last) >= interval {
                        this.gist_sync_pull_now(cx);
                    }
                })
                .is_ok();
            if !keep_going {
                break;
            }
        }));
    }

    // ── Offline Automations -> GitHub Actions Workflow Export ───────────────

    pub fn export_automation_to_github_actions(
        &mut self,
        automation_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(job) = self
            .auto_state
            .automations
            .iter()
            .find(|j| j.id == automation_id)
            .cloned()
        else {
            return;
        };
        let schedule = match job.schedule_kind {
            desktop_state::AutomationScheduleKind::Interval => {
                cnx_runtime::WorkflowSchedule::IntervalMinutes(job.minutes.max(5))
            }
            desktop_state::AutomationScheduleKind::Daily => {
                cnx_runtime::WorkflowSchedule::DailyUtc { hour: 2, minute: 0 }
            }
            desktop_state::AutomationScheduleKind::Weekly => {
                cnx_runtime::WorkflowSchedule::WeeklyUtc {
                    weekday: 1,
                    hour: 2,
                    minute: 0,
                }
            }
            desktop_state::AutomationScheduleKind::Cron => {
                cnx_runtime::WorkflowSchedule::Cron(job.cron_expr.clone())
            }
        };
        let slug = if job.name.trim().is_empty() {
            job.id.clone()
        } else {
            job.name.clone()
        };
        let spec = cnx_runtime::WorkflowExportSpec {
            name: job.name.clone(),
            slug,
            prompt: job.prompt.clone(),
            schedule,
            base_branch: "main".into(),
            model: self.model_identifier.clone(),
            create_pr: job.use_worktree,
        };
        let ws = self.active_workspace_dir();
        match cnx_runtime::github_actions::write_workflow_file(&ws, &spec) {
            Ok(path) => {
                let rel = path
                    .strip_prefix(&ws)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| path.display().to_string());
                self.auto_state.automation_gh_notice = if self.language == Language::Chinese {
                    format!(
                        "已导出离线 GitHub Actions 工作流：{rel}（提交并推送到 GitHub 后将在关机时按计划运行；请确保仓库 Secret 已设置 CODEX_API_KEY）"
                    )
                } else {
                    format!(
                        "Exported offline GitHub Actions workflow: {rel} (push to GitHub to run while offline; ensure CODEX_API_KEY secret is set)"
                    )
                };
            }
            Err(err) => {
                self.auto_state.automation_gh_notice = format!("Export failed: {err}");
            }
        }
        cx.notify();
    }

    pub fn push_active_api_secret_to_github(&mut self, cx: &mut Context<Self>) {
        let key = self.api_key.trim().to_string();
        if key.is_empty() {
            self.auto_state.automation_gh_notice = self
                .tr(
                    "当前没有可用的 API Key，无法同步到仓库 Secret",
                    "No active API key configured to sync to GitHub Secrets",
                )
                .into();
            cx.notify();
            return;
        }
        let base = self.api_base.trim().to_string();
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.auto_state.automation_gh_notice = self
            .tr(
                "正在通过 gh secret set 上传 CODEX_API_KEY / CODEX_API_BASE...",
                "Uploading CODEX_API_KEY / CODEX_API_BASE via gh secret set...",
            )
            .into();
        let worker = self.runtime.spawn_blocking(move || -> anyhow::Result<()> {
            cnx_runtime::github_actions::set_github_repo_secret(
                &ws,
                &proxy,
                "CODEX_API_KEY",
                &key,
            )?;
            if !base.is_empty() {
                cnx_runtime::github_actions::set_github_repo_secret(
                    &ws,
                    &proxy,
                    "CODEX_API_BASE",
                    &base,
                )?;
            }
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.auto_state.automation_gh_notice = this
                            .tr(
                                "已成功写入仓库 Secret：CODEX_API_KEY 与 CODEX_API_BASE",
                                "Successfully updated repo secrets: CODEX_API_KEY & CODEX_API_BASE",
                            )
                            .into();
                    }
                    Ok(Err(err)) => {
                        this.auto_state.automation_gh_notice =
                            format!("Secret upload failed: {err}")
                    }
                    Err(err) => {
                        this.auto_state.automation_gh_notice = format!("Secret task error: {err}")
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Optional Plugin System & Self-Hosted Remote Sandbox ─────────────────

    pub fn remote_sandbox_plugin_enabled(&self) -> bool {
        self.preferences
            .installed_plugins
            .iter()
            .any(|p| p.id == cnx_runtime::REMOTE_SANDBOX_PLUGIN_ID && p.enabled)
    }

    pub fn install_optional_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let Some(item) = cnx_runtime::builtin_plugin_catalog()
            .into_iter()
            .find(|p| p.id == plugin_id)
        else {
            return;
        };
        let proxy = self.preferences.proxy.clone();
        let root = cnx_runtime::remote_sandbox::default_plugins_root();
        self.sync_remote.remote_busy = true;
        self.sync_remote.remote_notice = self
            .tr("正在下载并安装插件...", "Installing plugin package...")
            .into();
        let worker = self.runtime.spawn(async move {
            cnx_runtime::remote_sandbox::install_plugin_package(&item, &root, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.remote_busy = false;
                match res {
                    Ok(Ok(installed)) => {
                        this.preferences
                            .installed_plugins
                            .retain(|p| p.id != installed.id);
                        this.preferences.installed_plugins.push(installed);
                        this.schedule_save(cx);
                        this.sync_remote.remote_notice = this
                            .tr(
                                "插件已安装并启用！请启动 cnx-sandboxd 服务端并测试连接。",
                                "Plugin installed & enabled! Start cnx-sandboxd server and test connection.",
                            )
                            .into();
                    }
                    Ok(Err(err)) => this.sync_remote.remote_notice = format!("Plugin install failed: {err}"),
                    Err(err) => this.sync_remote.remote_notice = format!("Plugin install error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_optional_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self
            .preferences
            .installed_plugins
            .iter_mut()
            .find(|p| p.id == plugin_id)
        {
            entry.enabled = !entry.enabled;
            self.schedule_save(cx);
        }
        cx.notify();
    }

    pub fn uninstall_optional_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let _ = cnx_runtime::remote_sandbox::uninstall_plugin_package(
            plugin_id,
            &cnx_runtime::remote_sandbox::default_plugins_root(),
        );
        self.preferences
            .installed_plugins
            .retain(|p| p.id != plugin_id);
        self.sync_remote.remote_sandboxes.clear();
        self.schedule_save(cx);
        self.sync_remote.remote_notice = self.tr("插件已卸载", "Plugin uninstalled").into();
        cx.notify();
    }

    pub fn save_remote_sandbox_settings(&mut self, cx: &mut Context<Self>) {
        let Some(sr) = self.sync_remote.inputs.as_ref() else {
            return;
        };
        let ep = sr.remote_endpoint_input.read(cx).value().trim().to_string();
        let img = sr.remote_image_input.read(cx).value().trim().to_string();
        let tok = sr.remote_token_input.read(cx).value().trim().to_string();
        if !ep.is_empty() {
            self.preferences.remote_sandbox.endpoint_url = ep;
        }
        if !img.is_empty() {
            self.preferences.remote_sandbox.default_image = img;
        }
        if !tok.is_empty() {
            let store = CredentialStore::new(CredentialStore::default_path());
            if let Err(err) = store.save_named_secret("remote_sandbox_token", &tok) {
                self.sync_remote.remote_notice = format!("Failed to save token: {err}");
                cx.notify();
                return;
            }
        }
        self.schedule_save(cx);
        self.sync_remote.remote_notice = self
            .tr("远程沙箱配置已保存", "Remote sandbox configuration saved")
            .into();
        cx.notify();
    }

    pub fn toggle_remote_sandbox_network(&mut self, cx: &mut Context<Self>) {
        self.preferences.remote_sandbox.allow_network =
            !self.preferences.remote_sandbox.allow_network;
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn current_remote_sandbox_client(
        &self,
        cx: &App,
    ) -> anyhow::Result<cnx_runtime::RemoteSandboxClient> {
        let (typed_ep, typed_tok) = if let Some(sr) = self.sync_remote.inputs.as_ref() {
            (
                sr.remote_endpoint_input.read(cx).value().trim().to_string(),
                sr.remote_token_input.read(cx).value().trim().to_string(),
            )
        } else {
            (String::new(), String::new())
        };
        let endpoint = if typed_ep.is_empty() {
            self.preferences.remote_sandbox.endpoint_url.clone()
        } else {
            typed_ep
        };
        let token = if !typed_tok.is_empty() {
            typed_tok
        } else {
            CredentialStore::new(CredentialStore::default_path())
                .get_named_secret("remote_sandbox_token")
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        cnx_runtime::RemoteSandboxClient::new(endpoint, token, &self.preferences.proxy)
    }

    pub fn test_remote_sandbox_connection(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.sync_remote.remote_notice = err.to_string();
                cx.notify();
                return;
            }
        };
        self.sync_remote.remote_busy = true;
        self.sync_remote.remote_notice = self
            .tr("正在连接远程沙箱服务端...", "Connecting to cnx-sandboxd...")
            .into();
        let worker = self.runtime.spawn(async move {
            let health = client.health().await?;
            let sandboxes = client.list_sandboxes().await.unwrap_or_default();
            Ok::<_, anyhow::Error>((health, sandboxes))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.remote_busy = false;
                match res {
                    Ok(Ok((health, sandboxes))) => {
                        this.sync_remote.remote_sandboxes = sandboxes;
                        let rt = health
                            .get("runtime")
                            .and_then(|v| v.as_str())
                            .unwrap_or("ok");
                        this.sync_remote.remote_notice = if this.language == Language::Chinese {
                            format!(
                                "连接成功（后端 runtime: {rt}，活跃容器 {} 个）",
                                this.sync_remote.remote_sandboxes.len()
                            )
                        } else {
                            format!(
                                "Connected (runtime: {rt}, {} active sandbox(es))",
                                this.sync_remote.remote_sandboxes.len()
                            )
                        };
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.remote_notice = format!("Connection failed: {err}")
                    }
                    Err(err) => this.sync_remote.remote_notice = format!("Connection error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn refresh_remote_sandboxes(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.sync_remote.remote_notice = err.to_string();
                cx.notify();
                return;
            }
        };
        self.sync_remote.remote_busy = true;
        let worker = self
            .runtime
            .spawn(async move { client.list_sandboxes().await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.remote_busy = false;
                match res {
                    Ok(Ok(list)) => this.sync_remote.remote_sandboxes = list,
                    Ok(Err(err)) => this.sync_remote.remote_notice = err.to_string(),
                    Err(err) => this.sync_remote.remote_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn new_remote_sandbox_conversation(
        &mut self,
        repo_override: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.remote_sandbox_plugin_enabled() {
            self.sync_remote.remote_notice = self
                .tr(
                    "请先在设置中安装并启用远程沙箱插件",
                    "Install and enable the Remote Sandbox plugin in Settings first",
                )
                .into();
            cx.notify();
            return;
        }
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
                return;
            }
        };
        let typed_repo = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|sr| sr.remote_repo_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let ws = self.active_workspace_dir();
        let explicit_repo = repo_override
            .filter(|s| !s.trim().is_empty())
            .or_else(|| (!typed_repo.is_empty()).then_some(typed_repo));
        let branch = "main".to_string();
        let image = self.preferences.remote_sandbox.default_image.clone();
        let allow_network = self.preferences.remote_sandbox.allow_network;
        let memory_limit_mb = self.preferences.remote_sandbox.memory_limit_mb;
        let cpu_limit = self.preferences.remote_sandbox.cpu_limit.clone();
        let endpoint = self.preferences.remote_sandbox.endpoint_url.clone();
        self.sync_remote.remote_busy = true;
        self.status_message = self
            .tr(
                "正在远端创建容器沙箱...",
                "Creating remote sandbox container...",
            )
            .into();
        let worker = self.runtime.spawn(async move {
            let repo_url = match explicit_repo {
                Some(r) => r,
                None => tokio::task::spawn_blocking(move || {
                    let mut cmd = std::process::Command::new("git");
                    cnx_protocol::hide_std_console_window(&mut cmd);
                    cmd.args(["remote", "get-url", "origin"]).current_dir(&ws);
                    crate::file_browser::run_std_command_bounded(
                        &mut cmd,
                        "git remote get-url",
                        Duration::from_secs(5),
                        16 * 1024,
                    )
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_default()
                })
                .await
                .unwrap_or_default(),
            };
            let req = cnx_runtime::CreateRemoteSandboxRequest {
                repo_url,
                branch,
                image,
                allow_network,
                memory_limit_mb,
                cpu_limit,
            };
            client.create_sandbox(req).await
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.sync_remote.remote_busy = false;
                    match res {
                        Ok(Ok(info)) => {
                            this.new_conversation(window, cx);
                            this.session.remote_sandbox_id = Some(info.id.clone());
                            this.session.remote_sandbox_endpoint = Some(endpoint);
                            this.session.title = if this.language == Language::Chinese {
                                format!(
                                    "远程容器 ({})",
                                    info.id.chars().take(8).collect::<String>()
                                )
                            } else {
                                format!("Remote ({})", info.id.chars().take(8).collect::<String>())
                            };
                            this.persist_active_session();
                            this.refresh_remote_sandboxes(cx);
                            this.status_message = if this.language == Language::Chinese {
                                format!("已连接远程沙箱容器：{}", info.id)
                            } else {
                                format!("Attached remote sandbox: {}", info.id)
                            };
                        }
                        Ok(Err(err)) => {
                            this.sync_remote.remote_notice =
                                format!("Create sandbox failed: {err}");
                            this.run_error = Some(this.sync_remote.remote_notice.clone());
                        }
                        Err(err) => {
                            this.sync_remote.remote_notice = format!("Create sandbox error: {err}");
                            this.run_error = Some(this.sync_remote.remote_notice.clone());
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn destroy_remote_sandbox_entry(&mut self, sandbox_id: String, cx: &mut Context<Self>) {
        let client = match self.current_remote_sandbox_client(cx) {
            Ok(c) => c,
            Err(err) => {
                self.sync_remote.remote_notice = err.to_string();
                cx.notify();
                return;
            }
        };
        let sid = sandbox_id.clone();
        self.sync_remote.remote_busy = true;
        let worker = self
            .runtime
            .spawn(async move { client.destroy_sandbox(&sid).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.remote_busy = false;
                match res {
                    Ok(Ok(())) => {
                        if this.session.remote_sandbox_id.as_deref() == Some(sandbox_id.as_str()) {
                            this.session.remote_sandbox_id = None;
                            this.session.remote_sandbox_endpoint = None;
                            this.persist_active_session();
                        }
                        this.refresh_remote_sandboxes(cx);
                    }
                    Ok(Err(err)) => this.sync_remote.remote_notice = err.to_string(),
                    Err(err) => this.sync_remote.remote_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Live Pop-out Parallel Threads ───────────────────────────────────────

    pub(crate) fn live_thread_signature(&self, session_id: &str) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let sess = if self.session.id == session_id {
            &self.session
        } else {
            self.session_history.get(session_id)?
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        sess.title.hash(&mut h);
        sess.messages.len().hash(&mut h);
        if let Some(last) = sess.messages.last() {
            last.id.hash(&mut h);
            last.content.len().hash(&mut h);
        }
        self.is_session_executing(session_id).hash(&mut h);
        Some(h.finish())
    }
}
