use super::*;

impl PiDesktopApp {
    pub(crate) fn session_has_unsent_draft_payload(&self, session_id: &str) -> bool {
        let d = &self.draft_state;
        d.drafts
            .get(session_id)
            .is_some_and(|v| !v.trim().is_empty())
            || d.draft_files.get(session_id).is_some_and(|v| !v.is_empty())
            || d.draft_images
                .get(session_id)
                .is_some_and(|v| !v.is_empty())
            || d.draft_pasted_snippets
                .get(session_id)
                .is_some_and(|v| !v.is_empty())
            || d.draft_skills
                .get(session_id)
                .is_some_and(|v| !v.is_empty())
    }

    pub(crate) fn ephemeral_blank_ids(&self) -> HashSet<String> {
        std::iter::once(&self.session)
            .chain(self.session_history.values())
            .filter(|s| {
                s.is_ephemeral_blank_skeleton()
                    && !self.session_has_unsent_draft_payload(&s.id)
                    && !self.is_session_executing(&s.id)
            })
            .map(|s| s.id.clone())
            .collect()
    }

    pub(crate) fn discard_session_from_sidebar(&mut self, id: &str) {
        self.session_history.remove(id);
        self.session_summaries.remove(id);
        self.conversations.retain(|entry| entry.id != id);
        if self.persistence.externalized_session_ids.contains(id) {
            self.persistence.removed_session_ids.insert(id.to_string());
        }
    }

    pub(crate) fn prune_inactive_blank_skeletons(&mut self) -> bool {
        let active_id = self.session.id.clone();
        for (id, sum) in &mut self.session_summaries {
            if sum.message_count == 0 {
                sum.has_draft = self
                    .draft_state
                    .drafts
                    .get(id)
                    .is_some_and(|v| !v.trim().is_empty())
                    || self
                        .draft_state
                        .draft_files
                        .get(id)
                        .is_some_and(|v| !v.is_empty())
                    || self
                        .draft_state
                        .draft_images
                        .get(id)
                        .is_some_and(|v| !v.is_empty())
                    || self
                        .draft_state
                        .draft_pasted_snippets
                        .get(id)
                        .is_some_and(|v| !v.is_empty())
                    || self
                        .draft_state
                        .draft_skills
                        .get(id)
                        .is_some_and(|v| !v.is_empty());
            }
        }
        let mut stale_ids: Vec<String> = self
            .ephemeral_blank_ids()
            .into_iter()
            .filter(|id| id != &active_id)
            .collect();
        for (id, sum) in &self.session_summaries {
            if id != &active_id
                && sum.message_count == 0
                && !sum.pinned
                && !sum.has_worktree
                && sum.worktree_branch.is_none()
                && !sum.has_draft
                && !self.session_has_unsent_draft_payload(id)
                && !self.is_session_executing(id)
                && cnx_protocol::is_default_new_task_title(&sum.title)
                && !stale_ids.contains(id)
            {
                stale_ids.push(id.clone());
            }
        }
        if stale_ids.is_empty() {
            return false;
        }
        for id in stale_ids {
            self.discard_session_from_sidebar(&id);
        }
        true
    }

    pub fn cycle_thread_view_filter_action(&mut self, cx: &mut Context<Self>) {
        self.transcript_ui.thread_view_filter = match self.transcript_ui.thread_view_filter {
            ThreadViewFilter::All => ThreadViewFilter::PinnedOnly,
            ThreadViewFilter::PinnedOnly => ThreadViewFilter::CodeOnly,
            ThreadViewFilter::CodeOnly => ThreadViewFilter::All,
        };
        *self.caches.transcript_window_cache.borrow_mut() = None;
        self.notify_transcript(cx);
        cx.notify();
    }

    pub fn auto_title_active_session_action(&mut self, cx: &mut Context<Self>) {
        let Some(new_title) = workbench::generate_local_session_title(&self.session) else {
            return;
        };
        self.session.title = new_title.clone();
        let active_id = self.session.id.clone();
        for c in &mut self.conversations {
            if c.id == active_id {
                c.title = new_title.clone();
            }
        }
        self.session_summaries.insert(
            active_id.clone(),
            desktop_state::SessionSummary::from_session(&self.session),
        );
        self.persist_active_session();
        self.status_message = format!("Updated title: {new_title}");
        self.notify_sidebar(cx);
        cx.notify();
    }

    pub fn copy_local_diagnostic_report_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let branch = self.review.active_branch.clone();
        let last_err = self.run_error.clone();
        let mut runtime = crate::diagnostics::RuntimeDebugSnapshot::capture(window, cx);
        runtime.frame_telemetry = Some(self.caches.frame_telemetry.borrow().snapshot());
        let hud =
            crate::diagnostics::performance_hud_visible(self.preferences.performance_hud_enabled);
        let worker = self.runtime.spawn_blocking(move || {
            crate::diagnostics::collect_debug_info(
                Some(&ws),
                &branch,
                last_err.as_deref(),
                Some(&runtime),
                hud,
            )
        });
        cx.spawn(async move |this, cx| {
            if let Ok(md) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(md));
                    this.status_message = this
                        .tr(
                            "已复制脱敏环境诊断报告到剪贴板",
                            "Copied redacted diagnostic report to clipboard",
                        )
                        .into();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn fill_issue_with_diagnostic_report_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let branch = self.review.active_branch.clone();
        let last_err = self.run_error.clone();
        let mut runtime = crate::diagnostics::RuntimeDebugSnapshot::capture(window, cx);
        runtime.frame_telemetry = Some(self.caches.frame_telemetry.borrow().snapshot());
        let hud =
            crate::diagnostics::performance_hud_visible(self.preferences.performance_hud_enabled);
        let win = window.window_handle();
        let worker = self.runtime.spawn_blocking(move || {
            crate::diagnostics::collect_debug_info(
                Some(&ws),
                &branch,
                last_err.as_deref(),
                Some(&runtime),
                hud,
            )
        });
        cx.spawn(async move |this, cx| {
            if let Ok(md) = worker.await {
                let _ = cx.update_window(win, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.ensure_github_inputs(window, cx);
                        if let Some(g) = this.gh.inputs.as_ref() {
                            g.gh_new_issue_body_input
                                .update(cx, |i, cx| i.set_value(md, window, cx));
                        }
                        this.status_message = this
                            .tr(
                                "已填入脱敏诊断报告到 Issue 内容框",
                                "Filled Issue body with redacted diagnostic report",
                            )
                            .into();
                        this.notify_review(cx);
                    });
                });
            }
        })
        .detach();
    }

    pub fn run_single_file_test_action(&mut self, command: String, cx: &mut Context<Self>) {
        if self.dev_tools.file_test_busy || command.trim().is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let cmd_str = command.trim().to_string();
        let cmd_ret = cmd_str.clone();
        self.dev_tools.file_test_busy = true;
        self.dev_tools.file_test_last_result = None;
        let worker = self
            .runtime
            .spawn(async move { file_browser::run_command_repeatedly(ws, cmd_str, 1).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.file_test_busy = false;
                match res {
                    Ok(Ok(rep)) => {
                        let it = rep.iterations.first();
                        let code = it.map(|i| i.exit_code).unwrap_or(1);
                        let out = it.map(|i| i.output_tail.clone()).unwrap_or_default();
                        this.push_activity_event(
                            if code == 0 {
                                ActivityEventKind::Success
                            } else {
                                ActivityEventKind::Warning
                            },
                            &cmd_ret,
                            format!("Exit code {code}"),
                            None,
                        );
                        this.dev_tools.file_test_last_result = Some((cmd_ret, code, out));
                    }
                    Ok(Err(err)) => {
                        this.dev_tools.file_test_last_result =
                            Some((cmd_ret, -1, format!("{err:#}")));
                    }
                    Err(err) => {
                        this.dev_tools.file_test_last_result =
                            Some((cmd_ret, -1, format!("Task error: {err}")));
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn ask_ai_fix_single_file_test_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some((cmd, code, out)) = self.dev_tools.file_test_last_result.as_ref() else {
            return;
        };
        let prompt =
            format!("Fix the failing test command `{cmd}` (exit code {code}):\n```\n{out}\n```");
        self.submit_prompt(prompt, cx);
    }

    pub fn prefill_flaky_runner_and_open(
        &mut self,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay_ui.right_panel_tab = RightPanelTab::Problems;
        self.review_ui.review_visible = true;
        self.ws_ops.problems_more_tools_open = true;
        self.ensure_problems_tools_inputs(window, cx);
        self.dev_tools.flaky_runner_open = true;
        if let Some(inp) = self.dev_tools.flaky_cmd_input.as_ref() {
            inp.update(cx, |i, cx| i.set_value(command, window, cx));
        }
        self.notify_review(cx);
    }

    pub fn run_flaky_repeat_action(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.dev_tools.flaky_busy {
            return;
        }
        let cmd = self
            .dev_tools
            .flaky_cmd_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if cmd.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        self.dev_tools.flaky_busy = true;
        let worker = self.runtime.spawn(async move {
            let rep = file_browser::run_command_repeatedly(ws.clone(), cmd, count).await?;
            let refs = if rep.first_failure_output.is_empty() {
                Vec::new()
            } else {
                let fail_out = rep.first_failure_output.clone();
                tokio::task::spawn_blocking(move || {
                    file_browser::extract_workspace_file_refs(&ws, &fail_out, 6)
                })
                .await
                .unwrap_or_default()
            };
            Ok::<_, anyhow::Error>((rep, refs))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.flaky_busy = false;
                match res {
                    Ok(Ok((rep, refs))) => {
                        this.push_activity_event(
                            if rep.failed == 0 {
                                ActivityEventKind::Success
                            } else {
                                ActivityEventKind::Warning
                            },
                            "Repeat Run",
                            format!(
                                "{}/{} passed · avg {}ms",
                                rep.passed, rep.total_runs, rep.avg_ms
                            ),
                            None,
                        );
                        this.dev_tools.flaky_failure_output =
                            rep.first_failure_output.clone().into();
                        this.dev_tools.flaky_failure_refs = refs;
                        this.dev_tools.flaky_report = Some(rep);
                    }
                    Ok(Err(err)) => {
                        this.ws_ops.problems_notice = format!("Repeat run failed: {err:#}")
                    }
                    Err(err) => this.ws_ops.problems_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn ask_ai_fix_flaky_report_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(rep) = self.dev_tools.flaky_report.as_ref() else {
            return;
        };
        let prompt = format!(
            "Investigate and fix flaky failures for `{}` ({}/{} passed, {}/{} failed; latency min={}ms avg={}ms max={}ms). First failure tail:\n```\n{}\n```",
            rep.command,
            rep.passed,
            rep.total_runs,
            rep.failed,
            rep.total_runs,
            rep.min_ms,
            rep.avg_ms,
            rep.max_ms,
            rep.first_failure_output
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn compare_git_refs_action(&mut self, cx: &mut Context<Self>) {
        if self.git_tools.git_compare_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let raw_base = self
            .git_tools
            .git_compare_base_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let raw_head = self
            .git_tools
            .git_compare_head_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        self.git_tools.git_compare_busy = true;
        let worker = self.runtime.spawn(async move {
            let base = if raw_base.is_empty() {
                review::latest_git_tag(&ws)
                    .await
                    .unwrap_or_else(|| "HEAD~5".to_string())
            } else {
                raw_base
            };
            let head = if raw_head.is_empty() {
                "HEAD".to_string()
            } else {
                raw_head
            };
            review::compare_git_refs(&ws, &base, &head).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.git_compare_busy = false;
                match res {
                    Ok(Ok(rep)) => {
                        this.git_tools.git_compare_report = Some(rep);
                        this.review_ui.review_action_notice.clear();
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Ref compare error: {err:#}");
                    }
                    Err(err) => {
                        this.review_ui.review_action_notice = format!("Task error: {err}");
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn fill_gh_release_notes_from_compare_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rep) = self.git_tools.git_compare_report.as_ref() else {
            return;
        };
        let md = rep.changelog_md.clone();
        self.ensure_github_inputs(window, cx);
        if let Some(g) = self.gh.inputs.as_ref() {
            g.gh_release_notes_input
                .update(cx, |i, cx| i.set_value(md, window, cx));
        }
        self.overlay_ui.right_panel_tab = RightPanelTab::GitHub;
        self.review_ui.review_visible = true;
        self.gh.gh_more_tools_open = true;
        self.ensure_gh_more_tools_inputs(window, cx);
        self.status_message = self
            .tr(
                "已将 Changelog 填入 GitHub Release 说明",
                "Filled Release notes from Git comparison",
            )
            .into();
        self.notify_review(cx);
    }

    pub fn generate_gh_release_notes_from_git_tags_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let win = window.window_handle();
        let worker = self.runtime.spawn(async move {
            let base = review::latest_git_tag(&ws)
                .await
                .unwrap_or_else(|| "HEAD~10".to_string());
            review::compare_git_refs(&ws, &base, "HEAD").await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Ok(rep)) => {
                            let md = rep.changelog_md.clone();
                            this.ensure_github_inputs(window, cx);
                            if let Some(g) = this.gh.inputs.as_ref() {
                                g.gh_release_notes_input
                                    .update(cx, |i, cx| i.set_value(md, window, cx));
                            }
                            this.git_tools.git_compare_report = Some(rep);
                            this.status_message = this
                                .tr(
                                    "已从最近 Git Tag 自动生成 Release 日志",
                                    "Generated Release notes from latest Git tag",
                                )
                                .into();
                        }
                        Ok(Err(err)) => {
                            this.status_message = format!("Changelog failed: {err:#}");
                        }
                        Err(err) => {
                            this.status_message = format!("Task error: {err}");
                        }
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn ask_ai_review_ref_compare_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(rep) = self.git_tools.git_compare_report.as_ref() else {
            return;
        };
        let prompt = format!(
            "Review changes between `{}` and `{}` ({} commits, {}). Diff stat:\n```\n{}\n```\nDraft Changelog:\n{}",
            rep.base_ref, rep.head_ref, rep.commit_count, rep.shortstat, rep.diff_stat, rep.changelog_md
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn ask_ai_explain_blame_history_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing || self.git_tools.blame_lines.is_empty() {
            return;
        }
        let rel = self
            .ws_ops
            .selected_preview_file
            .as_deref()
            .unwrap_or("(file)");
        let owners = self
            .git_tools
            .blame_ownership
            .iter()
            .map(|o| {
                format!(
                    "- {} ({} lines, {:.1}%)",
                    o.author, o.line_count, o.share_pct
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let excerpt = self
            .git_tools
            .blame_lines
            .iter()
            .take(60)
            .map(|b| {
                format!(
                    "L{} {} ({}) {}",
                    b.line_no, b.commit_short, b.author, b.text
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "Explain ownership and code evolution for `{rel}` based on git blame.\nTop contributors:\n{owners}\n\nBlame excerpt:\n```text\n{excerpt}\n```"
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn explain_preview_file_gitignore_action(
        &mut self,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let rel_clone = rel_path.clone();
        let worker = self
            .runtime
            .spawn(async move { review::explain_git_ignore(&ws, &rel_clone).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(Some(m))) => {
                        this.git_tools.git_ignore_explanation = Some(format!(
                            "Ignored by {}:L{} -> rule `{}`",
                            m.source_file, m.line_no, m.pattern
                        ));
                        this.git_tools.git_ignore_source_jump = Some((m.source_file, m.line_no));
                    }
                    Ok(Ok(None)) => {
                        this.git_tools.git_ignore_explanation = Some(
                            this.tr(
                                "该文件未被 .gitignore 忽略（Tracked 或可追踪）。",
                                "File is NOT ignored by .gitignore.",
                            )
                            .into(),
                        );
                        this.git_tools.git_ignore_source_jump = None;
                    }
                    Ok(Err(err)) => {
                        this.git_tools.git_ignore_explanation =
                            Some(format!("check-ignore error: {err:#}"));
                        this.git_tools.git_ignore_source_jump = None;
                    }
                    Err(err) => {
                        this.git_tools.git_ignore_explanation = Some(format!("Task error: {err}"));
                        this.git_tools.git_ignore_source_jump = None;
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn refresh_git_identity_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_review_advanced_inputs(window, cx);
        let ws = self.active_workspace_dir();
        let win = window.window_handle();
        self.git_tools.git_identity_busy = true;
        let worker = self
            .runtime
            .spawn(async move { review::read_git_identity_config(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.git_tools.git_identity_busy = false;
                    if let Ok(cfg) = res {
                        let name = cfg.effective_name.clone();
                        let email = cfg.effective_email.clone();
                        this.git_tools.git_identity_gpgsign = cfg.gpg_sign;
                        if let Some(inp) = this.git_tools.git_identity_name_input.as_ref() {
                            inp.update(cx, |i, cx| i.set_value(name, window, cx));
                        }
                        if let Some(inp) = this.git_tools.git_identity_email_input.as_ref() {
                            inp.update(cx, |i, cx| i.set_value(email, window, cx));
                        }
                        this.git_tools.git_identity_config = Some(cfg);
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn save_local_git_identity_action(&mut self, cx: &mut Context<Self>) {
        if self.git_tools.git_identity_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let name = self
            .git_tools
            .git_identity_name_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let email = self
            .git_tools
            .git_identity_email_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let sign = self.git_tools.git_identity_gpgsign;
        self.git_tools.git_identity_busy = true;
        let worker = self.runtime.spawn(async move {
            review::set_local_git_identity(&ws, &name, &email, Some(sign)).await?;
            Ok::<_, anyhow::Error>(review::read_git_identity_config(&ws).await)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.git_identity_busy = false;
                match res {
                    Ok(Ok(cfg)) => {
                        this.git_tools.git_identity_gpgsign = cfg.gpg_sign;
                        this.git_tools.git_identity_config = Some(cfg);
                        this.review_ui.review_action_notice = this
                            .tr(
                                "已保存仓库级 (--local) Git 身份与签名设置",
                                "Saved repo-local Git identity & signing settings",
                            )
                            .into();
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice =
                            format!("Identity save failed: {err:#}");
                    }
                    Err(err) => {
                        this.review_ui.review_action_notice = format!("Task error: {err}");
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn attach_preview_image_to_prompt_action(&mut self, cx: &mut Context<Self>) {
        let Some(bytes) = self.dev_tools.file_preview_image_bytes.clone() else {
            return;
        };
        let ext = self
            .ws_ops
            .selected_preview_file
            .as_deref()
            .and_then(|p| std::path::Path::new(p).extension().and_then(|e| e.to_str()))
            .unwrap_or("png")
            .to_ascii_lowercase();
        if self.attach_image_bytes(&bytes, &ext, cx) {
            self.status_message = self
                .tr(
                    "已将预览图片附加到当前提问",
                    "Attached preview image to prompt",
                )
                .into();
            cx.notify();
        }
    }

    pub fn ask_ai_analyze_tabular_file_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(tab) = self.dev_tools.file_preview_tabular.as_ref() else {
            return;
        };
        let rel = self
            .ws_ops
            .selected_preview_file
            .as_deref()
            .unwrap_or("(table)");
        let mut lines = vec![tab.headers.join(" | ")];
        for row in tab.rows.iter().take(25) {
            lines.push(row.join(" | "));
        }
        let prompt = format!(
            "Analyze the {} file `{}` ({} total rows shown first {}):\n```text\n{}\n```",
            tab.format,
            rel,
            tab.total_rows,
            lines.len().saturating_sub(1),
            lines.join("\n")
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn audit_local_workflows_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        self.gh.gh_workflow_audit_open = true;
        let ws_bg = ws.clone();
        let worker = cx
            .background_executor()
            .spawn(async move { github::audit_local_workflows(&ws_bg) });
        cx.spawn(async move |this, cx| {
            let findings = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.active_workspace_dir() == ws {
                    this.gh.gh_workflow_audit_findings = findings;
                    this.notify_review(cx);
                }
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn ask_ai_harden_workflow_action(&mut self, rel_file: String, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let relevant: Vec<String> = self
            .gh
            .gh_workflow_audit_findings
            .iter()
            .filter(|f| f.file == rel_file)
            .map(|f| {
                format!(
                    "- [{} {}] L{}: {}",
                    f.severity, f.rule_id, f.line, f.message
                )
            })
            .collect();
        let prompt = format!(
            "Harden GitHub Actions workflow `{rel_file}` by resolving these security & reliability audit findings (keep triggers and build steps intact):\n{}",
            if relevant.is_empty() {
                "- General security & least-privilege permissions hardening".into()
            } else {
                relevant.join("\n")
            }
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn refresh_gh_labels_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_labels_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_labels_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_repo_labels(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_labels_busy = false;
                match res {
                    Ok(Ok(labels)) => this.gh.gh_labels = labels,
                    Ok(Err(err)) => this.status_message = format!("Labels error: {err:#}"),
                    Err(err) => this.status_message = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn create_gh_label_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gh.gh_labels_busy {
            return;
        }
        let name = self
            .gh
            .gh_label_name_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if name.is_empty() {
            return;
        }
        let color = self
            .gh
            .gh_label_color_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_else(|| "0e8a16".to_string());
        let desc = self
            .gh
            .gh_label_desc_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let win = window.window_handle();
        self.gh.gh_labels_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            let msg = github::create_repo_label(&ws, &name, &color, &desc, &proxy)?;
            let updated = github::list_repo_labels(&ws, &proxy).unwrap_or_default();
            Ok::<_, anyhow::Error>((msg, updated))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_labels_busy = false;
                    match res {
                        Ok(Ok((msg, labels))) => {
                            this.gh.gh_labels = labels;
                            this.status_message = msg;
                            if let Some(inp) = this.gh.gh_label_name_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            if let Some(inp) = this.gh.gh_label_desc_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                        }
                        Ok(Err(err)) => {
                            this.status_message = format!("Create label failed: {err:#}")
                        }
                        Err(err) => this.status_message = format!("Task error: {err}"),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn delete_gh_label_action(&mut self, name: String, cx: &mut Context<Self>) {
        if self.gh.gh_label_confirm_delete.as_deref() != Some(name.as_str()) {
            self.gh.gh_label_confirm_delete = Some(name);
            self.notify_review(cx);
            return;
        }
        self.gh.gh_label_confirm_delete = None;
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_labels_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            let msg = github::delete_repo_label(&ws, &name, &proxy)?;
            let updated = github::list_repo_labels(&ws, &proxy).unwrap_or_default();
            Ok::<_, anyhow::Error>((msg, updated))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_labels_busy = false;
                match res {
                    Ok(Ok((msg, labels))) => {
                        this.gh.gh_labels = labels;
                        this.status_message = msg;
                    }
                    Ok(Err(err)) => this.status_message = format!("Delete label failed: {err:#}"),
                    Err(err) => this.status_message = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn append_label_to_new_issue_action(
        &mut self,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_github_inputs(window, cx);
        let Some(g) = self.gh.inputs.as_ref() else {
            return;
        };
        let cur = g
            .gh_new_issue_labels_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let mut items: Vec<String> = cur
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if !items.iter().any(|existing| existing == &label) {
            items.push(label);
        }
        let next = items.join(", ");
        g.gh_new_issue_labels_input
            .update(cx, |i, cx| i.set_value(next, window, cx));
        self.notify_review(cx);
    }

    pub fn refresh_gh_discussions_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_discussions_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_discussions_busy = true;
        self.gh.gh_discussions_notice.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_repo_discussions(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_discussions_busy = false;
                match res {
                    Ok(Ok(list)) => {
                        if list.is_empty() {
                            this.gh.gh_discussions_notice = this
                                .tr(
                                    "当前仓库暂无 Discussions（或未启用 Discussions 功能）。",
                                    "No repository discussions found (or Discussions disabled).",
                                )
                                .into();
                        }
                        if this.gh.gh_discussion_selected.is_none() {
                            this.gh.gh_discussion_selected = list.first().map(|d| d.number);
                        }
                        this.gh.gh_discussions = list;
                    }
                    Ok(Err(err)) => {
                        this.gh.gh_discussions_notice = format!("Discussions unavailable: {err:#}");
                    }
                    Err(err) => {
                        this.gh.gh_discussions_notice = format!("Task error: {err}");
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn reply_gh_discussion_action(
        &mut self,
        discussion_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_discussions_busy {
            return;
        }
        let body = self
            .gh
            .gh_discussion_reply_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if body.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let win = window.window_handle();
        self.gh.gh_discussions_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            let msg = github::add_discussion_comment(&ws, &discussion_id, &body, &proxy)?;
            let updated = github::list_repo_discussions(&ws, &proxy).unwrap_or_default();
            Ok::<_, anyhow::Error>((msg, updated))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_discussions_busy = false;
                    match res {
                        Ok(Ok((msg, updated))) => {
                            this.gh.gh_discussions_notice = msg;
                            if !updated.is_empty() {
                                this.gh.gh_discussions = updated;
                            }
                            if let Some(inp) = this.gh.gh_discussion_reply_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                        }
                        Ok(Err(err)) => {
                            this.gh.gh_discussions_notice = format!("Reply failed: {err:#}")
                        }
                        Err(err) => this.gh.gh_discussions_notice = format!("Task error: {err}"),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn ask_ai_about_discussion_action(&mut self, number: u64, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(d) = self.gh.gh_discussions.iter().find(|d| d.number == number) else {
            return;
        };
        let comments_txt = d
            .comments
            .iter()
            .map(|c| format!("- **@{}**: {}", c.author, c.body))
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "Help answer or summarize GitHub Discussion #{} [{}] `{}` by @{}:\n\n{}\n\nComments:\n{}",
            d.number, d.category, d.title, d.author, d.body, comments_txt
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn promote_audit_approval_prefix_action(&mut self, prefix: String, cx: &mut Context<Self>) {
        let clean = prefix.trim().to_string();
        if clean.is_empty() {
            return;
        }
        let id = format!(
            "audit-{}",
            clean
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>()
        );
        if !self
            .policy_hooks
            .project_approval_rules
            .iter()
            .any(|r| r.tool == "bash" && r.pattern == clean)
        {
            self.policy_hooks
                .project_approval_rules
                .push(cnx_runtime::ApprovalRule {
                    id,
                    tool: "bash".into(),
                    pattern: clean.clone(),
                    action: cnx_runtime::ApprovalRuleAction::Allow,
                    scope: cnx_runtime::ApprovalRuleScope::Project,
                    enabled: true,
                    source: cnx_runtime::ApprovalRuleSource::Local,
                });
            self.persist_active_session();
        }
        self.policy_hooks.audit_notice = if self.language == Language::Chinese {
            format!("已添加到项目白名单前缀：{clean}")
        } else {
            format!("Added project Allow prefix: {clean}")
        };
        cx.notify();
    }

    pub fn refresh_workspace_tasks_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let ws_bg = ws.clone();
        let worker = cx
            .background_executor()
            .spawn(async move { file_browser::discover_workspace_tasks(&ws_bg) });
        cx.spawn(async move |this, cx| {
            let tasks = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.active_workspace_dir() == ws {
                    this.dev_tools.workspace_tasks = tasks;
                    this.notify_review(cx);
                }
            });
        })
        .detach();
    }

    pub fn run_workspace_task_action(&mut self, cmd: String, cx: &mut Context<Self>) {
        if self.dev_tools.workspace_task_busy || cmd.trim().is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let clean = cmd.trim().to_string();
        let ret_cmd = clean.clone();
        self.dev_tools.workspace_task_busy = true;
        let worker = self.runtime.spawn(async move {
            let rep = file_browser::run_command_repeatedly(ws.clone(), clean, 1).await?;
            let it = rep.iterations.first();
            let code = it.map(|i| i.exit_code).unwrap_or(1);
            let out = it.map(|i| i.output_tail.clone()).unwrap_or_default();
            let refs = if out.is_empty() {
                Vec::new()
            } else {
                let out_ref = out.clone();
                tokio::task::spawn_blocking(move || {
                    file_browser::extract_workspace_file_refs(&ws, &out_ref, 6)
                })
                .await
                .unwrap_or_default()
            };
            Ok::<_, anyhow::Error>((code, out, refs))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.workspace_task_busy = false;
                match res {
                    Ok(Ok((code, out, refs))) => {
                        this.push_activity_event(
                            if code == 0 {
                                ActivityEventKind::Success
                            } else {
                                ActivityEventKind::Warning
                            },
                            &ret_cmd,
                            format!("Task exit {code}"),
                            None,
                        );
                        this.dev_tools.workspace_task_last_refs = refs;
                        this.dev_tools.workspace_task_last_output = out.clone().into();
                        this.dev_tools.workspace_task_last_result = Some((ret_cmd, code, out));
                    }
                    Ok(Err(err)) => {
                        let msg = format!("{err:#}");
                        this.dev_tools.workspace_task_last_refs.clear();
                        this.dev_tools.workspace_task_last_output = msg.clone().into();
                        this.dev_tools.workspace_task_last_result = Some((ret_cmd, -1, msg));
                    }
                    Err(err) => {
                        let msg = format!("Task error: {err}");
                        this.dev_tools.workspace_task_last_refs.clear();
                        this.dev_tools.workspace_task_last_output = msg.clone().into();
                        this.dev_tools.workspace_task_last_result = Some((ret_cmd, -1, msg));
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn send_workspace_task_to_pty_action(&mut self, cmd: String, cx: &mut Context<Self>) {
        self.send_pty_snippet_action(cmd, cx);
        self.terminal_ui.terminal_visible = true;
        self.notify_terminal(cx);
        cx.notify();
    }

    pub fn ask_ai_fix_workspace_task_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some((cmd, code, out)) = self.dev_tools.workspace_task_last_result.as_ref() else {
            return;
        };
        let prompt = format!(
            "Diagnose and fix workspace task `{cmd}` failure (exit code {code}):\n```\n{out}\n```"
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn refresh_codeowners_for_review_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        if let Some((src, rules)) = github::discover_and_parse_codeowners(&ws) {
            let owners = github::match_codeowners_for_files(&rules, &self.review.files);
            self.git_tools.codeowners_source = Some(src);
            self.git_tools.codeowners_suggested = owners;
        } else {
            self.git_tools.codeowners_source = None;
            self.git_tools.codeowners_suggested.clear();
        }
        self.notify_review(cx);
    }

    pub fn apply_codeowners_to_pr_reviewers_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git_tools.codeowners_suggested.is_empty() {
            self.refresh_codeowners_for_review_action(cx);
        }
        let handles: Vec<String> = self
            .git_tools
            .codeowners_suggested
            .iter()
            .map(|o| o.trim().trim_start_matches('@').to_string())
            .filter(|o| !o.is_empty())
            .collect();
        if handles.is_empty() {
            self.gh.gh_error = self
                .tr(
                    "未检测到匹配的 .github/CODEOWNERS 评审人。",
                    "No matching .github/CODEOWNERS reviewers found.",
                )
                .into();
            self.notify_review(cx);
            return;
        }
        self.ensure_github_inputs(window, cx);
        let Some(g) = self.gh.inputs.as_ref() else {
            return;
        };
        let cur = g.gh_pr_reviewers_input.read(cx).value().trim().to_string();
        let mut merged: Vec<String> = cur
            .split(',')
            .map(|s| s.trim().trim_start_matches('@').to_string())
            .filter(|s| !s.is_empty())
            .collect();
        for h in handles {
            if !merged.iter().any(|existing| existing == &h) {
                merged.push(h);
            }
        }
        let next = merged.join(", ");
        g.gh_pr_reviewers_input
            .update(cx, |i, cx| i.set_value(next, window, cx));
        self.overlay_ui.right_panel_tab = RightPanelTab::GitHub;
        self.review_ui.review_visible = true;
        self.status_message = self
            .tr(
                "已根据 CODEOWNERS 填入建议 PR Reviewer",
                "Filled PR Reviewers from CODEOWNERS",
            )
            .into();
        self.notify_review(cx);
    }

    pub fn force_lease_push_action(&mut self, cx: &mut Context<Self>) {
        if !self.git_tools.confirm_force_lease_push {
            self.git_tools.confirm_force_lease_push = true;
            self.review_ui.review_action_notice = self
                .tr(
                    "再次点击 Force-Lease 确认强推当前非主干分支（--force-with-lease）",
                    "Click Force-Lease again to push with --force-with-lease",
                )
                .into();
            self.notify_review(cx);
            return;
        }
        self.git_tools.confirm_force_lease_push = false;
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { review::push_force_with_lease(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn stash_single_file_action(&mut self, rel_path: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy || rel_path.trim().is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { review::stash_push_single_file(&ws, &rel_path, "").await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn stash_apply_action(&mut self, reference: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { review::stash_apply(&ws, &reference).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_action_notice = if msg.is_empty() {
                            "Applied stash entry".into()
                        } else {
                            msg
                        };
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn refresh_projects_git_status_action(&mut self, cx: &mut Context<Self>) {
        if self.git_tools.projects_status_busy {
            return;
        }
        let mut paths: Vec<PathBuf> = self
            .project_nav
            .project_tree_groups
            .iter()
            .map(|g| g.root.clone())
            .collect();
        let active = self.active_workspace_dir();
        if !paths.iter().any(|p| p == &active) {
            paths.insert(0, active);
        }
        self.git_tools.projects_status_busy = true;
        let worker = self
            .runtime
            .spawn(async move { review::collect_projects_git_status(paths).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.projects_status_busy = false;
                if let Ok(rows) = res {
                    this.git_tools.projects_status_rows = rows;
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn format_preview_json_action(&mut self, pretty: bool, cx: &mut Context<Self>) {
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        let Some(info) = self.dev_tools.file_preview_json.as_ref() else {
            return;
        };
        if !info.valid {
            return;
        }
        let next_text = if pretty {
            format!("{}\n", info.pretty)
        } else {
            info.minified.clone()
        };
        let ws = self.active_workspace_dir();
        let Some(safe_rel) = review::workspace_relative_path(&ws, &rel) else {
            return;
        };
        let ws_bg = ws.clone();
        let text_bg = next_text.clone();
        let worker = cx.background_executor().spawn(async move {
            std::fs::write(ws_bg.join(&safe_rel), &text_bg)?;
            let inspected = file_browser::inspect_json_document(&text_bg);
            Ok::<_, std::io::Error>((text_bg, inspected))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.active_workspace_dir() != ws
                    || this.ws_ops.selected_preview_file.as_deref() != Some(rel.as_str())
                {
                    return;
                }
                match res {
                    Ok((saved_text, inspected)) => {
                        this.ws_ops.preview_file_content = saved_text;
                        this.dev_tools.file_preview_json = Some(inspected);
                        this.ws_ops.preview_save_notice = if pretty {
                            this.tr("已格式化并保存 JSON", "Formatted & saved JSON")
                                .into()
                        } else {
                            this.tr("已压缩并保存 JSON", "Minified & saved JSON").into()
                        };
                    }
                    Err(err) => {
                        this.review_ui.review_action_notice = format!("JSON save failed: {err}");
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn run_gh_search_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_search_busy {
            return;
        }
        let query = self
            .gh
            .gh_search_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if query.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let kind = self.gh.gh_search_kind;
        let repo_only = self.gh.gh_search_repo_only;
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_search_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::run_gh_search(&ws, kind, &query, repo_only, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_search_busy = false;
                match res {
                    Ok(Ok(hits)) => {
                        this.gh.gh_search_hits = hits;
                        this.gh.gh_error.clear();
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Search failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn ask_ai_about_gh_search_hit_action(
        &mut self,
        hit: github::GhSearchHit,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let prompt = format!(
            "Review or explain this GitHub search result:\n- Title/Path: `{}`\n- Repo: `{}`\n- Info: `{}`\n- URL: {}",
            hit.title, hit.repo, hit.subtitle, hit.url
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn refresh_gh_caches_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_caches_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_caches_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_actions_caches(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_caches_busy = false;
                match res {
                    Ok(Ok(items)) => this.gh.gh_caches = items,
                    Ok(Err(err)) => this.gh.gh_actions_notice = format!("Caches error: {err:#}"),
                    Err(err) => this.gh.gh_actions_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn delete_gh_cache_action(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.gh.gh_cache_confirm_delete != Some(id) {
            self.gh.gh_cache_confirm_delete = Some(id);
            self.notify_review(cx);
            return;
        }
        self.gh.gh_cache_confirm_delete = None;
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_caches_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            let msg = github::delete_actions_cache(&ws, id, &proxy)?;
            let updated = github::list_actions_caches(&ws, &proxy).unwrap_or_default();
            Ok::<_, anyhow::Error>((msg, updated))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_caches_busy = false;
                match res {
                    Ok(Ok((msg, list))) => {
                        this.gh.gh_caches = list;
                        this.gh.gh_actions_notice = msg;
                    }
                    Ok(Err(err)) => {
                        this.gh.gh_actions_notice = format!("Delete cache failed: {err:#}")
                    }
                    Err(err) => this.gh.gh_actions_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn inspect_gh_release_assets_action(&mut self, tag: String, cx: &mut Context<Self>) {
        if self.gh.gh_release_assets_tag.as_deref() == Some(tag.as_str()) {
            self.gh.gh_release_assets_tag = None;
            self.gh.gh_release_assets.clear();
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let tag_clone = tag.clone();
        self.gh.gh_release_assets_tag = Some(tag);
        self.gh.gh_release_assets_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_release_assets(&ws, &tag_clone, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_release_assets_busy = false;
                match res {
                    Ok(Ok(assets)) => {
                        this.gh.gh_release_assets = assets;
                        this.gh.gh_error.clear();
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Assets error: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn download_gh_release_asset_action(
        &mut self,
        tag: String,
        asset_name: String,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_release_assets_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_release_assets_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::download_release_asset(&ws, &tag, &asset_name, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_release_assets_busy = false;
                match res {
                    Ok(Ok(path)) => {
                        this.status_message = format!("Downloaded asset -> {}", path.display());
                        this.gh.gh_error.clear();
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Download failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn upload_gh_release_asset_action(
        &mut self,
        tag: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_release_assets_busy {
            return;
        }
        let rel = self
            .gh
            .gh_release_upload_path_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if rel.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let win = window.window_handle();
        self.gh.gh_release_assets_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            let msg = github::upload_release_asset(&ws, &tag, &rel, &proxy)?;
            let updated = github::list_release_assets(&ws, &tag, &proxy).unwrap_or_default();
            Ok::<_, anyhow::Error>((msg, updated))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_release_assets_busy = false;
                    match res {
                        Ok(Ok((msg, assets))) => {
                            this.status_message = msg;
                            this.gh.gh_error.clear();
                            this.gh.gh_release_assets = assets;
                            if let Some(inp) = this.gh.gh_release_upload_path_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                        }
                        Ok(Err(err)) => this.gh.gh_error = format!("Upload failed: {err:#}"),
                        Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn refresh_pty_snippets_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let ws_bg = ws.clone();
        let worker = cx
            .background_executor()
            .spawn(async move { file_browser::load_terminal_snippets(&ws_bg) });
        cx.spawn(async move |this, cx| {
            let store = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.active_workspace_dir() == ws {
                    this.terminal_ui.pty_snippet_store = store;
                    this.notify_review(cx);
                }
            });
        })
        .detach();
    }

    pub fn send_pty_snippet_action(&mut self, cmd: String, cx: &mut Context<Self>) {
        let clean = cmd.trim().to_string();
        if clean.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        self.pty_manager.show_agent_logs = false;
        if let Ok(tab) = self.pty_manager.ensure_tab(&ws) {
            let _ = tab.write_line(&clean);
        }
        file_browser::record_terminal_command(&mut self.terminal_ui.pty_snippet_store, &clean);
        let store_snapshot = self.terminal_ui.pty_snippet_store.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = file_browser::save_terminal_snippets(&ws, &store_snapshot);
            })
            .detach();
        self.notify_review(cx);
    }

    pub fn pin_pty_snippet_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clean = self
            .terminal_ui
            .pty_snippet_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if clean.is_empty() {
            return;
        }
        if !self
            .terminal_ui
            .pty_snippet_store
            .pinned
            .iter()
            .any(|x| x == &clean)
        {
            self.terminal_ui.pty_snippet_store.pinned.insert(0, clean);
            self.terminal_ui.pty_snippet_store.pinned.truncate(30);
            let ws = self.active_workspace_dir();
            let store_snapshot = self.terminal_ui.pty_snippet_store.clone();
            cx.background_executor()
                .spawn(async move {
                    let _ = file_browser::save_terminal_snippets(&ws, &store_snapshot);
                })
                .detach();
        }
        if let Some(inp) = self.terminal_ui.pty_snippet_input.as_ref() {
            inp.update(cx, |i, cx| i.set_value("", window, cx));
        }
        self.notify_review(cx);
    }

    pub fn unpin_pty_snippet_action(&mut self, cmd: String, cx: &mut Context<Self>) {
        self.terminal_ui
            .pty_snippet_store
            .pinned
            .retain(|x| x != &cmd);
        let ws = self.active_workspace_dir();
        let store_snapshot = self.terminal_ui.pty_snippet_store.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = file_browser::save_terminal_snippets(&ws, &store_snapshot);
            })
            .detach();
        self.notify_review(cx);
    }

    // -----------------------------------------------------------------------
    // Wave 20 Actions
    // -----------------------------------------------------------------------

    pub fn refresh_git_bisect_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let task = self
            .runtime
            .spawn(async move { review::inspect_git_bisect_state(&ws).await });
        cx.spawn(async move |this, cx| {
            if let Ok(state) = task.await {
                let _ = this.update(cx, |this, cx| {
                    let prev_culprit = this.git_tools.git_bisect_state.culprit_commit.clone();
                    this.git_tools.git_bisect_state = state;
                    if this.git_tools.git_bisect_state.culprit_commit.is_none() {
                        this.git_tools.git_bisect_state.culprit_commit = prev_culprit;
                    }
                    this.notify_review(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn start_git_bisect_action(&mut self, cx: &mut Context<Self>) {
        if self.git_tools.git_bisect_busy {
            return;
        }
        let bad = self
            .git_tools
            .git_bisect_bad_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let bad = if bad.is_empty() {
            "HEAD".to_string()
        } else {
            bad
        };
        let good = self
            .git_tools
            .git_bisect_good_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if good.is_empty() {
            self.review_ui.review_action_notice = self
                .tr("请输入已知正常的 Good Ref", "Enter a known good commit/tag")
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        self.git_tools.git_bisect_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::start_git_bisect(&ws, &bad, &good).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.git_bisect_busy = false;
                match res {
                    Ok(Ok(st)) => {
                        this.git_tools.git_bisect_state = st;
                        this.review_ui.review_action_notice =
                            this.tr("Git Bisect 已启动", "Git bisect started").into();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Bisect error: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn step_git_bisect_action(
        &mut self,
        action: review::GitBisectAction,
        cx: &mut Context<Self>,
    ) {
        if self.git_tools.git_bisect_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.git_tools.git_bisect_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::step_git_bisect(&ws, action).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.git_bisect_busy = false;
                match res {
                    Ok(Ok(st)) => {
                        this.git_tools.git_bisect_state = st;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Bisect step error: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn run_git_bisect_cmd_action(&mut self, cx: &mut Context<Self>) {
        if self.git_tools.git_bisect_busy {
            return;
        }
        let bad = self
            .git_tools
            .git_bisect_bad_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let bad = if bad.is_empty() {
            "HEAD".to_string()
        } else {
            bad
        };
        let good = self
            .git_tools
            .git_bisect_good_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let cmd = self
            .git_tools
            .git_bisect_cmd_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if good.is_empty() || cmd.is_empty() {
            self.review_ui.review_action_notice = self
                .tr(
                    "请填写 Good Ref 与测试命令",
                    "Provide both Good Ref and test command",
                )
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        self.git_tools.git_bisect_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::run_git_bisect_command(&ws, &bad, &good, &cmd).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.git_bisect_busy = false;
                match res {
                    Ok(Ok(st)) => {
                        this.review_ui.review_action_notice = st
                            .culprit_commit
                            .clone()
                            .unwrap_or_else(|| "Bisect run completed".to_string());
                        this.git_tools.git_bisect_state = st;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Bisect run error: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn send_bisect_culprit_to_ai(&mut self, culprit: String, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let prompt = format!(
            "Git bisect identified the first bad commit:\n`{culprit}`\n\nPlease inspect that commit's changes in the repository, diagnose the regression root cause, and propose a minimal fix."
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn commit_fixup_staged_action(&mut self, target_hash: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::commit_fixup_staged(&ws, &target_hash).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.status_message = msg.clone();
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Fixup failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn rebase_autosquash_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let base = self
            .git_tools
            .git_autosquash_base_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if base.is_empty() {
            self.review_ui.review_action_notice = self
                .tr(
                    "请输入 Autosquash 基准提交/分支",
                    "Enter a base branch/commit for autosquash",
                )
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::rebase_autosquash(&ws, &base).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.status_message = msg.clone();
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn restore_file_from_ref_action(
        &mut self,
        git_ref: String,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        let key = (git_ref.clone(), rel_path.clone());
        if self.git_tools.confirm_restore_file_ref.as_ref() != Some(&key) {
            self.git_tools.confirm_restore_file_ref = Some(key);
            self.notify_review(cx);
            return;
        }
        self.git_tools.confirm_restore_file_ref = None;
        let ws = self.active_workspace_dir();
        let rel_check = rel_path.clone();
        self.review_ui.review_action_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::restore_file_from_ref(&ws, &git_ref, &rel_path).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.status_message = msg.clone();
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
                        if this.ws_ops.selected_preview_file.as_deref() == Some(rel_check.as_str())
                        {
                            this.open_file_preview_with_line(rel_check, None, cx);
                        }
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Restore failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn scan_git_bloat_action(&mut self, cx: &mut Context<Self>) {
        if self.git_tools.git_bloat_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.git_tools.git_bloat_busy = true;
        let task = self.runtime.spawn(async move {
            let blobs = review::scan_git_largest_blobs(&ws, 20).await?;
            let staged = review::scan_staged_large_files(&ws, 500 * 1024)
                .await
                .unwrap_or_default();
            Ok::<_, anyhow::Error>((blobs, staged))
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.git_bloat_busy = false;
                match res {
                    Ok(Ok((blobs, staged))) => {
                        this.git_tools.git_large_blobs = blobs;
                        this.git_tools.git_staged_large_files = staged;
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Bloat scan failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn unstage_large_file_action(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let task = self
            .runtime
            .spawn(async move { review::unstage_file(&ws, &rel_path).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.scan_git_bloat_action(cx);
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Unstage failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn set_file_diff_base_action(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        self.dev_tools.file_diff_base =
            Some((rel.clone(), self.ws_ops.preview_file_content.clone()));
        self.ws_ops.file_tree_notice = format!("Diff base set: {rel}");
        self.notify_review(cx);
    }

    pub fn diff_file_vs_base_action(&mut self, cx: &mut Context<Self>) {
        let Some((base_label, base_text)) = self.dev_tools.file_diff_base.clone() else {
            self.ws_ops.file_tree_notice = self
                .tr(
                    "请先在一个文件点击“设为基准”",
                    "Click 'Set Base' on a file first",
                )
                .into();
            self.notify_review(cx);
            return;
        };
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        self.dev_tools.file_local_diff = Some(file_browser::compute_local_line_diff(
            &base_label,
            &base_text,
            &rel,
            &self.ws_ops.preview_file_content,
        ));
        self.notify_review(cx);
    }

    pub fn diff_file_vs_clipboard_action(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        let Some(item) = cx.read_from_clipboard() else {
            self.ws_ops.file_tree_notice = self.tr("剪贴板为空", "Clipboard is empty").into();
            self.notify_review(cx);
            return;
        };
        let Some(clip_text) = item.text() else {
            self.ws_ops.file_tree_notice = self
                .tr("剪贴板不含文本内容", "Clipboard contains no text")
                .into();
            self.notify_review(cx);
            return;
        };
        self.dev_tools.file_local_diff = Some(file_browser::compute_local_line_diff(
            "Clipboard",
            &clip_text,
            &rel,
            &self.ws_ops.preview_file_content,
        ));
        self.notify_review(cx);
    }

    pub fn explain_local_diff_with_ai(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(diff) = self.dev_tools.file_local_diff.as_ref() else {
            return;
        };
        let mut snippet = String::new();
        for dl in diff.lines.iter().take(120) {
            let prefix = match dl.kind {
                file_browser::LocalDiffKind::Context => " ",
                file_browser::LocalDiffKind::Added => "+",
                file_browser::LocalDiffKind::Removed => "-",
            };
            snippet.push_str(prefix);
            snippet.push_str(&dl.text);
            snippet.push('\n');
        }
        let prompt = format!(
            "Please compare `{}` vs `{}` (+{} -{}) and summarize the key behavioral differences or potential risks:\n\n```diff\n{}\n```",
            diff.left_label, diff.right_label, diff.added, diff.removed, snippet
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn toggle_file_hex_mode_action(&mut self, cx: &mut Context<Self>) {
        self.dev_tools.file_hex_mode = !self.dev_tools.file_hex_mode;
        if !self.dev_tools.file_hex_mode {
            self.notify_review(cx);
            return;
        }
        let Some(rel) = self.ws_ops.selected_preview_file.clone() else {
            return;
        };
        if self
            .dev_tools
            .file_binary_inspect
            .as_ref()
            .is_some_and(|b| b.rel_path == rel)
        {
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        let generation = self.ws_ops.file_preview_generation;
        let worker = self
            .runtime
            .spawn_blocking(move || file_browser::inspect_binary_file_head(&ws, &rel, 1024));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.ws_ops.file_preview_generation != generation {
                    return;
                }
                match res {
                    Ok(Ok(info)) => this.dev_tools.file_binary_inspect = Some(info),
                    Ok(Err(err)) => {
                        this.ws_ops.file_tree_notice = format!("Hex inspect error: {err:#}")
                    }
                    Err(err) => this.ws_ops.file_tree_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn copy_file_sha256_action(&mut self, cx: &mut Context<Self>) {
        if let Some(info) = self.dev_tools.file_binary_inspect.as_ref() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(info.sha256_hex.clone()));
            self.ws_ops.file_tree_notice = self.tr("已复制 SHA-256", "Copied SHA-256").into();
            self.notify_review(cx);
        }
    }

    pub fn cascade_update_stacked_prs_action(
        &mut self,
        pr_numbers: Vec<u64>,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_stack_busy || pr_numbers.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_stack_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::cascade_update_stacked_prs(&ws, &pr_numbers, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_stack_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.status_message = msg;
                        this.gh.gh_error.clear();
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Stack update failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn refresh_gh_deployments_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_deployments_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_deployments_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_repo_deployments(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_deployments_busy = false;
                match res {
                    Ok(Ok(items)) => {
                        this.gh.gh_deployments = items;
                        this.gh.gh_error.clear();
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Deployments error: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn refresh_gh_rulesets_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_rulesets_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_rulesets_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_repo_rulesets(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_rulesets_busy = false;
                match res {
                    Ok(Ok(items)) => {
                        this.gh.gh_rulesets = items;
                        this.gh.gh_error.clear();
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Rulesets error: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn refresh_gh_insights_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_insights_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_insights_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_repo_insights(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_insights_busy = false;
                match res {
                    Ok(Ok(report)) => {
                        this.gh.gh_repo_insights = Some(report);
                        this.gh.gh_error.clear();
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Insights error: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub fn scaffold_missing_repo_docs_ai(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(report) = self.gh.gh_repo_insights.as_ref() else {
            return;
        };
        let missing: Vec<&str> = report
            .checks
            .iter()
            .filter_map(|(k, ok)| (!ok).then_some(k.as_str()))
            .collect();
        if missing.is_empty() {
            return;
        }
        let prompt = format!(
            "Our repository health scorecard detected these missing standard community/governance files: {}.\nPlease inspect this repository's stack and conventions, and generate clean, concise templates for the missing items.",
            missing.join(", ")
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn fetch_gh_timeline_action(&mut self, number: u64, cx: &mut Context<Self>) {
        if self.gh.gh_timeline_target == Some(number) {
            self.gh.gh_timeline_target = None;
            self.gh.gh_timeline_events.clear();
            self.notify_review(cx);
            return;
        }
        if self.gh.gh_timeline_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_timeline_target = Some(number);
        self.gh.gh_timeline_busy = true;
        self.gh.gh_timeline_events.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_issue_timeline(&ws, number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_timeline_busy = false;
                match res {
                    Ok(Ok(events)) => {
                        this.gh.gh_timeline_events = events;
                        this.gh.gh_error.clear();
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Timeline error: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
        self.notify_review(cx);
    }

    pub(crate) fn ensure_review_advanced_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review_ui.review_new_tag_input.is_none() {
            self.review_ui.review_new_tag_input =
                Some(cx.new(|cx| InputState::new(window, cx).placeholder("v0.1.0")));
        }
        if self.git_tools.git_remote_name_input.is_none() {
            self.git_tools.git_remote_name_input =
                Some(cx.new(|cx| InputState::new(window, cx).placeholder("upstream")));
        }
        if self.git_tools.git_remote_url_input.is_none() {
            self.git_tools.git_remote_url_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://github.com/org/repo.git")
            }));
        }
        if self.git_tools.git_squash_count_input.is_none() {
            self.git_tools.git_squash_count_input = Some(cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder("N (2..50)");
                s.set_value("2", window, cx);
                s
            }));
        }
        if self.git_tools.git_squash_msg_input.is_none() {
            self.git_tools.git_squash_msg_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("feat: squash recent WIP commits")
            }));
        }
        if self.git_tools.git_log_search_input.is_none() {
            self.git_tools.git_log_search_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("按代码标识符或提交信息搜索 Git 历史...")
            }));
        }
        if self.git_tools.git_compare_base_input.is_none() {
            self.git_tools.git_compare_base_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("Base ref (e.g. v0.1.0 or main)")
            }));
        }
        if self.git_tools.git_compare_head_input.is_none() {
            self.git_tools.git_compare_head_input = Some(cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder("Head ref (default HEAD)");
                s.set_value("HEAD", window, cx);
                s
            }));
        }
        if self.git_tools.git_identity_name_input.is_none() {
            self.git_tools.git_identity_name_input = Some(
                cx.new(|cx| InputState::new(window, cx).placeholder("git user.name (--local)")),
            );
        }
        if self.git_tools.git_identity_email_input.is_none() {
            self.git_tools.git_identity_email_input = Some(
                cx.new(|cx| InputState::new(window, cx).placeholder("git user.email (--local)")),
            );
        }
        if self.git_tools.git_bisect_bad_input.is_none() {
            self.git_tools.git_bisect_bad_input =
                Some(cx.new(|cx| InputState::new(window, cx).placeholder("Bad ref (e.g. HEAD)")));
        }
        if self.git_tools.git_bisect_good_input.is_none() {
            self.git_tools.git_bisect_good_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("Good ref (e.g. v1.0 / HEAD~10)")
            }));
        }
        if self.git_tools.git_bisect_cmd_input.is_none() {
            self.git_tools.git_bisect_cmd_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("Auto test cmd (e.g. cargo test)")
            }));
        }
        if self.git_tools.git_autosquash_base_input.is_none() {
            self.git_tools.git_autosquash_base_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("Base ref (e.g. main / HEAD~5)")
            }));
        }
    }

    pub(crate) fn ensure_gh_more_tools_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_var_name_input.is_none() {
            self.gh.gh_var_name_input =
                Some(cx.new(|cx| InputState::new(window, cx).placeholder("VAR_NAME")));
        }
        if self.gh.gh_var_value_input.is_none() {
            self.gh.gh_var_value_input =
                Some(cx.new(|cx| InputState::new(window, cx).placeholder("value")));
        }
        if self.gh.gh_milestone_title_input.is_none() {
            self.gh.gh_milestone_title_input = Some(
                cx.new(|cx| InputState::new(window, cx).placeholder("Milestone 标题 (如 v2.0)")),
            );
        }
        if self.gh.gh_milestone_due_input.is_none() {
            self.gh.gh_milestone_due_input = Some(
                cx.new(|cx| InputState::new(window, cx).placeholder("可选截止日期 YYYY-MM-DD")),
            );
        }
        if self.gh.gh_label_name_input.is_none() {
            self.gh.gh_label_name_input =
                Some(cx.new(|cx| InputState::new(window, cx).placeholder("Label name")));
        }
        if self.gh.gh_label_color_input.is_none() {
            self.gh.gh_label_color_input = Some(cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder("Hex color (e.g. 0e8a16)");
                s.set_value("0e8a16", window, cx);
                s
            }));
        }
        if self.gh.gh_label_desc_input.is_none() {
            self.gh.gh_label_desc_input = Some(
                cx.new(|cx| InputState::new(window, cx).placeholder("Description (optional)")),
            );
        }
        if self.gh.gh_discussion_reply_input.is_none() {
            self.gh.gh_discussion_reply_input =
                Some(cx.new(|cx| {
                    InputState::new(window, cx).placeholder("Write a discussion reply...")
                }));
        }
        if self.gh.gh_search_input.is_none() {
            self.gh.gh_search_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("Search GitHub code/issues/PRs...")
            }));
        }
        if self.gh.gh_release_upload_path_input.is_none() {
            self.gh.gh_release_upload_path_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("Relative file path (e.g. dist/app.dmg)")
            }));
        }
    }

    pub(crate) fn ensure_problems_tools_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dev_tools.flaky_cmd_input.is_none() {
            self.dev_tools.flaky_cmd_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("cargo test my_flaky_test -- --nocapture")
            }));
        }
        if self.dev_tools.workspace_task_filter_input.is_none() {
            self.dev_tools.workspace_task_filter_input =
                Some(cx.new(|cx| {
                    InputState::new(window, cx).placeholder("Filter tasks / 搜索任务...")
                }));
        }
    }

    pub(crate) fn ensure_pty_snippet_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminal_ui.pty_snippet_input.is_none() {
            self.terminal_ui.pty_snippet_input = Some(cx.new(|cx| {
                InputState::new(window, cx).placeholder("Pin new command (e.g. cargo test)")
            }));
        }
        if self.terminal_ui.pty_snippet_filter_input.is_none() {
            self.terminal_ui.pty_snippet_filter_input =
                Some(cx.new(|cx| {
                    InputState::new(window, cx).placeholder("Filter snippets & history...")
                }));
        }
    }

    pub fn toggle_review_advanced_git_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_ui.review_advanced_git_open = !self.review_ui.review_advanced_git_open;
        if self.review_ui.review_advanced_git_open {
            self.ensure_review_advanced_inputs(window, cx);
        }
        self.notify_review(cx);
    }

    pub fn toggle_gh_more_tools_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gh.gh_more_tools_open = !self.gh.gh_more_tools_open;
        if self.gh.gh_more_tools_open {
            self.ensure_gh_more_tools_inputs(window, cx);
        }
        self.notify_review(cx);
    }

    pub fn toggle_problems_more_tools_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ws_ops.problems_more_tools_open = !self.ws_ops.problems_more_tools_open;
        if self.ws_ops.problems_more_tools_open {
            self.ensure_problems_tools_inputs(window, cx);
            if self.dev_tools.workspace_tasks.is_empty() {
                self.refresh_workspace_tasks_action(cx);
            }
        }
        self.notify_review(cx);
    }

    pub fn toggle_pty_snippets_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_ui.pty_snippets_open = !self.terminal_ui.pty_snippets_open;
        if self.terminal_ui.pty_snippets_open {
            self.ensure_pty_snippet_inputs(window, cx);
            if self.terminal_ui.pty_snippet_store.history.is_empty()
                && self.terminal_ui.pty_snippet_store.pinned.is_empty()
            {
                self.refresh_pty_snippets_action(cx);
            }
        }
        self.notify_terminal(cx);
    }
}
