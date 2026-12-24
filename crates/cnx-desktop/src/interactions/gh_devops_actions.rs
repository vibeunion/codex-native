use super::*;

const MAX_PASTED_SNIPPETS_PER_SESSION: usize = 24;

fn looks_like_markdown_paste(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.starts_with("```") {
        return true;
    }
    text.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("# ") || line.starts_with("## ") || line.starts_with("### ")
    })
}

fn pasted_text_file_name(markdown: bool, ordinal: usize) -> String {
    let (base, ext) = if markdown {
        ("Pasted markdown", "md")
    } else {
        ("Pasted text", "txt")
    };
    if ordinal <= 1 {
        format!("{base}.{ext}")
    } else {
        format!("{base} ({ordinal}).{ext}")
    }
}

pub(crate) fn renumber_pasted_text_titles(list: &mut [PastedSnippetChip]) {
    let mut plain = 0usize;
    let mut markdown = 0usize;
    for chip in list.iter_mut() {
        if !chip.id.starts_with("paste-") {
            continue;
        }
        if looks_like_markdown_paste(&chip.content) {
            markdown += 1;
            chip.title = pasted_text_file_name(true, markdown);
        } else {
            plain += 1;
            chip.title = pasted_text_file_name(false, plain);
        }
    }
}

impl PiDesktopApp {
    pub fn cancel_gh_workflow_run_action(&mut self, run_id: u64, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::cancel_workflow_run(&ws, run_id, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.status_message = format!("Cancelled workflow run #{run_id}");
                        this.push_activity_event(
                            ActivityEventKind::Info,
                            "Workflow cancelled",
                            this.status_message.clone(),
                            None,
                        );
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Cancel failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn submit_gh_issue_metadata_action(
        &mut self,
        issue_number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_loading {
            return;
        }
        self.ensure_github_inputs(window, cx);
        let Some(gh_inputs) = self.gh.inputs.as_ref() else {
            return;
        };
        let labels: Vec<String> = gh_inputs
            .gh_issue_labels_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let assignees: Vec<String> = gh_inputs
            .gh_issue_assignees_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if labels.is_empty() && assignees.is_empty() {
            self.gh.gh_error = self
                .tr(
                    "请输入至少一个标签或 Assignee。",
                    "Enter at least one label or assignee.",
                )
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        let win = window.window_handle();
        let worker = self.runtime.spawn_blocking(move || {
            github::edit_issue_metadata(&ws, issue_number, &labels, &assignees, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_loading = false;
                    match res {
                        Ok(Ok(_)) => {
                            this.gh.gh_issue_meta_target = None;
                            if let Some(gh_inputs) = this.gh.inputs.as_ref() {
                                gh_inputs
                                    .gh_issue_labels_input
                                    .update(cx, |i, cx| i.set_value("", window, cx));
                                gh_inputs
                                    .gh_issue_assignees_input
                                    .update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.refresh_github_panel(cx);
                        }
                        Ok(Err(err)) => this.gh.gh_error = format!("Issue edit failed: {err:#}"),
                        Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn checkout_gh_pr_locally_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::checkout_pr_locally(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.status_message = format!("Checked out PR #{pr_number} locally");
                        this.push_activity_event(
                            ActivityEventKind::Success,
                            format!("Checked out PR #{pr_number}"),
                            this.status_message.clone(),
                            Some(this.session.id.clone()),
                        );
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("PR checkout failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    // ── Wave 15: Transcript Tools Bulk Controls & Error Filter ───────────

    pub fn expand_all_thread_tools_action(&mut self, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        for msg in &self.session.messages {
            self.transcript_ui
                .expanded_tools
                .insert(crate::workbench::work_group::work_group_key(&sid, &msg.id));
            if let Some(tr) = &msg.tool_result {
                self.transcript_ui
                    .expanded_tools
                    .insert(tr.tool_call_id.clone());
                self.transcript_ui
                    .expanded_tools
                    .insert(format!("cmd-{}", tr.tool_call_id));
            }
            if let Some(calls) = &msg.tool_calls {
                for tc in calls {
                    self.transcript_ui.expanded_tools.insert(tc.id.clone());
                }
            }
        }
        self.notify_transcript(cx);
    }

    pub fn collapse_all_thread_tools_action(&mut self, cx: &mut Context<Self>) {
        let wg_prefix = format!("work-group:{}:{}:", self.session.id.len(), self.session.id);
        self.transcript_ui
            .expanded_tools
            .retain(|k| !k.starts_with(&wg_prefix));
        for msg in &self.session.messages {
            if let Some(tr) = &msg.tool_result {
                self.transcript_ui.expanded_tools.remove(&tr.tool_call_id);
                self.transcript_ui
                    .expanded_tools
                    .remove(&format!("cmd-{}", tr.tool_call_id));
            }
            if let Some(calls) = &msg.tool_calls {
                for tc in calls {
                    self.transcript_ui.expanded_tools.remove(&tc.id);
                }
            }
            self.transcript_ui
                .expanded_tools
                .remove(&format!("reasoning-{}", msg.id));
        }
        self.notify_transcript(cx);
    }

    pub fn toggle_tool_errors_only_action(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.tool_errors_only_filter = !self.aux_ui.tool_errors_only_filter;
        self.notify_transcript(cx);
    }

    // ── Wave 15: Local Containers (Docker / Podman) ──────────────────────

    pub fn refresh_local_containers_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.containers_loading {
            return;
        }
        self.dev_tools.containers_loading = true;
        self.dev_tools.containers_notice.clear();
        let worker = self
            .runtime
            .spawn_blocking(file_browser::list_local_containers);
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.containers_loading = false;
                match res {
                    Ok(Ok((rt, list))) => {
                        this.dev_tools.containers_runtime = rt;
                        if list.is_empty() {
                            this.dev_tools.containers_notice = this
                                .tr("未发现本地容器。", "No local containers found.")
                                .into();
                        }
                        this.dev_tools.local_containers = list;
                    }
                    Ok(Err(err)) => this.dev_tools.containers_notice = format!("{err:#}"),
                    Err(err) => this.dev_tools.containers_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn inspect_container_logs_action(&mut self, id: String, cx: &mut Context<Self>) {
        let rt = self.dev_tools.containers_runtime.clone();
        if rt.is_empty() {
            return;
        }
        let id_copy = id.clone();
        let worker = self
            .runtime
            .spawn_blocking(move || file_browser::fetch_container_logs_tail(&rt, &id_copy, 80));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(logs)) => this.dev_tools.container_logs_preview = Some((id, logs)),
                    Ok(Err(err)) => this.dev_tools.containers_notice = format!("{err:#}"),
                    Err(err) => this.dev_tools.containers_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn control_local_container_action(
        &mut self,
        id: String,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        let rt = self.dev_tools.containers_runtime.clone();
        if rt.is_empty() {
            return;
        }
        let worker = self
            .runtime
            .spawn_blocking(move || file_browser::control_local_container(&rt, &id, action));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(Ok(msg)) => {
                    this.dev_tools.containers_notice = msg.clone();
                    this.push_activity_event(
                        ActivityEventKind::Info,
                        "Container action",
                        msg,
                        None,
                    );
                    this.refresh_local_containers_action(cx);
                }
                Ok(Err(err)) => {
                    this.dev_tools.containers_notice = format!("{err:#}");
                    this.notify_review(cx);
                }
                Err(err) => {
                    this.dev_tools.containers_notice = format!("Task error: {err}");
                    this.notify_review(cx);
                }
            });
        })
        .detach();
    }

    // ── Wave 15: Workspace Stats & Reveal in OS ──────────────────────────

    pub fn refresh_workspace_stats_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.workspace_stats_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        self.dev_tools.workspace_stats_loading = true;
        self.dev_tools.workspace_stats_notice.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || cnx_runtime::analyze_workspace_stats(&ws, 4000));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.workspace_stats_loading = false;
                match res {
                    Ok(Ok(stats)) => this.dev_tools.workspace_stats = Some(stats),
                    Ok(Err(err)) => this.dev_tools.workspace_stats_notice = format!("{err:#}"),
                    Err(err) => {
                        this.dev_tools.workspace_stats_notice = format!("Task error: {err}")
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn reveal_preview_file_in_os_action(&mut self, cx: &mut Context<Self>) {
        let target = self
            .ws_ops
            .selected_preview_file
            .clone()
            .or_else(|| self.review.selected.clone());
        let path = match target {
            Some(rel) => self.active_workspace_dir().join(rel),
            None => self.active_workspace_dir(),
        };
        if let Err(err) = open_external::reveal_path_in_file_manager(&path) {
            self.ws_ops.file_tree_notice = format!("{err:#}");
            cx.notify();
        }
    }

    // ── Wave 15: Secret-Free Settings Bundle Export / Import ─────────────

    pub fn export_settings_bundle_action(&mut self, cx: &mut Context<Self>) {
        let raw_path = self
            .aux_ui
            .settings_bundle_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ws = self.active_workspace_dir();
        let target = if raw_path.is_empty() {
            ws.join(".codex/desktop-settings-bundle.json")
        } else if std::path::Path::new(&raw_path).is_absolute() {
            std::path::PathBuf::from(&raw_path)
        } else {
            ws.join(&raw_path)
        };
        let prefs = self.preferences.clone();
        let autos = self.auto_state.automations.clone();
        let rules = self.policy_hooks.approval_rules.clone();
        let write_target = target.clone();
        let worker = cx.background_executor().spawn(async move {
            let json = desktop_state::export_safe_settings_bundle_json(&prefs, &autos, &rules)
                .map_err(|err| format!("{err:#}"))?;
            if let Some(parent) = write_target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&write_target, json).map_err(|err| format!("Write failed: {err}"))?;
            Ok::<_, String>(())
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        this.aux_ui.settings_bundle_notice =
                            format!("Exported: {}", target.display());
                        this.push_activity_event(
                            ActivityEventKind::Success,
                            "Settings bundle exported",
                            this.aux_ui.settings_bundle_notice.clone(),
                            None,
                        );
                    }
                    Err(err) => this.aux_ui.settings_bundle_notice = err,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn import_settings_bundle_action(&mut self, cx: &mut Context<Self>) {
        let raw_path = self
            .aux_ui
            .settings_bundle_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ws = self.active_workspace_dir();
        let target = if raw_path.is_empty() {
            ws.join(".codex/desktop-settings-bundle.json")
        } else if std::path::Path::new(&raw_path).is_absolute() {
            std::path::PathBuf::from(&raw_path)
        } else {
            ws.join(&raw_path)
        };
        let worker = cx
            .background_executor()
            .spawn(async move { read_text_file_bounded(&target, 4 * 1024 * 1024) });
        cx.spawn(async move |this, cx| {
            let read_res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match read_res {
                    Ok(raw) => match desktop_state::apply_safe_settings_bundle_json(
                        &raw,
                        &mut this.preferences,
                        &mut this.auto_state.automations,
                        &mut this.policy_hooks.approval_rules,
                    ) {
                        Ok(count) => {
                            this.language = this.preferences.language;
                            this.theme_preference = this.preferences.theme;
                            this.persist_active_session();
                            this.aux_ui.settings_bundle_notice =
                                if this.language == Language::Chinese {
                                    format!("已导入安全配置包（新增 {count} 条自动化/规则）")
                                } else {
                                    format!("Imported bundle ({count} automation/rule items added)")
                                };
                            this.push_activity_event(
                                ActivityEventKind::Success,
                                "Settings bundle imported",
                                this.aux_ui.settings_bundle_notice.clone(),
                                None,
                            );
                        }
                        Err(err) => this.aux_ui.settings_bundle_notice = format!("{err:#}"),
                    },
                    Err(err) => this.aux_ui.settings_bundle_notice = err,
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Wave 16 Features ─────────────────────────────────────────────────

    pub(crate) fn active_draft_pasted_snippets(&self) -> &[PastedSnippetChip] {
        self.draft_state
            .draft_pasted_snippets
            .get(&self.session.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn active_draft_quote_chips(
        &self,
    ) -> &[crate::widget_state_model::ComposerQuoteChip] {
        self.aux_ui
            .draft_quote_chips
            .get(&self.session.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn attach_quote_chip(
        &mut self,
        kind: crate::widget_state_model::QuoteSourceKind,
        label: impl Into<String>,
        origin: impl Into<String>,
        line_range: Option<(usize, usize)>,
        body: String,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if body.trim().is_empty() {
            return;
        }
        self.aux_ui.quote_chip_seq = self.aux_ui.quote_chip_seq.saturating_add(1);
        let chip = crate::widget_state_model::ComposerQuoteChip {
            id: format!("quote-{}", self.aux_ui.quote_chip_seq),
            kind,
            label: label.into(),
            origin: origin.into(),
            line_range,
            body,
        };
        let list = self
            .aux_ui
            .draft_quote_chips
            .entry(self.session.id.clone())
            .or_default();
        if list.len() >= 12 {
            list.remove(0);
        }
        list.push(chip);
        self.aux_ui.last_thread_interaction_at = Some(std::time::Instant::now());
        self.notify_composer(cx);
        if let Some(win) = window {
            self.focus_composer(win, cx);
        }
        cx.notify();
    }

    pub(crate) fn remove_quote_chip(&mut self, chip_id: &str, cx: &mut Context<Self>) {
        if let Some(list) = self.aux_ui.draft_quote_chips.get_mut(&self.session.id) {
            list.retain(|c| c.id != chip_id);
            if list.is_empty() {
                self.aux_ui.draft_quote_chips.remove(&self.session.id);
            }
        }
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn append_context_chip(
        &mut self,
        title: impl Into<String>,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if content.trim().is_empty() {
            return;
        }
        let line_count = content.lines().count().max(1);
        let byte_len = content.len();
        self.draft_state.pasted_snippet_seq += 1;
        let id = format!("context-{}", self.draft_state.pasted_snippet_seq);
        let chip = PastedSnippetChip {
            id,
            title: title.into(),
            line_count,
            byte_len,
            content,
        };
        {
            let list = self
                .draft_state
                .draft_pasted_snippets
                .entry(self.session.id.clone())
                .or_default();
            if list.len() >= MAX_PASTED_SNIPPETS_PER_SESSION {
                list.remove(0);
            }
            list.push(chip);
        }
        self.notify_composer(cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub fn attach_pasted_text_chip(&mut self, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        let line_count = text.lines().count().max(1);
        let byte_len = text.len();
        self.draft_state.pasted_snippet_seq += 1;
        let id = format!("paste-{}", self.draft_state.pasted_snippet_seq);
        let chip = PastedSnippetChip {
            id,
            title: String::new(),
            line_count,
            byte_len,
            content: text,
        };
        {
            let list = self
                .draft_state
                .draft_pasted_snippets
                .entry(self.session.id.clone())
                .or_default();
            if list.len() >= MAX_PASTED_SNIPPETS_PER_SESSION {
                list.remove(0);
            }
            list.push(chip);
            renumber_pasted_text_titles(list);
        }
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn attach_external_file_chip(
        &mut self,
        display_name: String,
        content: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if content.trim().is_empty() {
            return false;
        }
        let line_count = content.lines().count().max(1);
        let byte_len = content.len();
        self.draft_state.pasted_snippet_seq += 1;
        let id = format!("file-{}", self.draft_state.pasted_snippet_seq);
        let trimmed_name = display_name.trim();
        let title: String = if trimmed_name.is_empty() {
            "dropped-file".to_string()
        } else {
            trimmed_name.to_string()
        };
        let chip = PastedSnippetChip {
            id,
            title,
            line_count,
            byte_len,
            content,
        };
        {
            let list = self
                .draft_state
                .draft_pasted_snippets
                .entry(self.session.id.clone())
                .or_default();
            if list.len() >= MAX_PASTED_SNIPPETS_PER_SESSION {
                list.remove(0);
            }
            list.push(chip);
        }
        self.notify_composer(cx);
        cx.notify();
        true
    }

    pub fn paste_text_chip_from_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            self.status_message = self
                .tr("剪贴板中没有文本内容。", "No text found in clipboard.")
                .into();
            cx.notify();
            return;
        };
        if should_collapse_pasted_text(&text) {
            self.attach_pasted_text_chip(text, cx);
        } else {
            let current = self.input_state.read(cx).value().to_string();
            let merged = if current.is_empty() {
                text
            } else {
                format!("{current}\n{text}")
            };
            self.input_state
                .update(cx, |inp, cx| inp.set_value(merged, window, cx));
            self.notify_composer(cx);
        }
    }

    pub fn remove_pasted_snippet_chip(&mut self, chip_id: &str, cx: &mut Context<Self>) {
        if let Some(list) = self
            .draft_state
            .draft_pasted_snippets
            .get_mut(&self.session.id)
        {
            list.retain(|c| c.id != chip_id);
            renumber_pasted_text_titles(list);
            if list.is_empty() {
                self.draft_state
                    .draft_pasted_snippets
                    .remove(&self.session.id);
            }
        }
        if self.draft_state.expanded_pasted_snippet_id.as_deref() == Some(chip_id) {
            self.draft_state.expanded_pasted_snippet_id = None;
        }
        self.notify_composer(cx);
        cx.notify();
    }

    pub fn expand_pasted_snippet_into_composer(
        &mut self,
        chip_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(content) = self
            .draft_state
            .draft_pasted_snippets
            .get(&self.session.id)
            .and_then(|list| list.iter().find(|c| c.id == chip_id))
            .map(|c| c.content.clone())
        else {
            return;
        };
        self.remove_pasted_snippet_chip(chip_id, cx);
        let current = self.input_state.read(cx).value().to_string();
        let next = if current.trim().is_empty() {
            content
        } else {
            format!("{}\n{}", current.trim_end(), content)
        };
        self.input_state
            .update(cx, |inp, cx| inp.set_value(next, window, cx));
        self.draft_state.drafts.insert(
            self.session.id.clone(),
            self.input_state.read(cx).value().to_string(),
        );
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn prune_single_tool_output_action(
        &mut self,
        msg_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let Some(msg) = self.session.messages.iter_mut().find(|m| m.id == msg_id) else {
            return;
        };
        let Some(tr) = msg.tool_result.as_mut() else {
            return;
        };
        if tr.output.len() <= 240 {
            return;
        }
        let tool_name = tr.name.clone();
        let orig_chars = tr.output.chars().count();
        let approx_tok = orig_chars / 4;
        let preview: String = tr.output.chars().take(180).collect();
        tr.output = format!(
            "[folded by Context X-Ray; original {orig_chars} chars / ~{approx_tok} tok]\n{preview}..."
        );
        *self.caches.context_usage_cache.borrow_mut() = None;
        *self.caches.context_xray_cache.borrow_mut() = None;
        self.caches.assistant_segment_cache.borrow_mut().clear();
        *self.caches.transcript_window_cache.borrow_mut() = None;
        self.persist_active_session();
        self.push_activity_event(
            ActivityEventKind::Info,
            "Folded single tool output",
            format!("{tool_name} (~{approx_tok} tokens folded)"),
            Some(self.session.id.clone()),
        );
        self.notify_composer(cx);
        self.notify_transcript(cx);
        cx.notify();
    }

    pub fn refresh_git_remotes_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let task = self
            .runtime
            .spawn(async move { review::list_git_remotes(&ws).await });
        cx.spawn(async move |this, cx| {
            if let Ok(remotes) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.git_tools.git_remotes = remotes;
                    this.notify_review(cx);
                });
            }
        })
        .detach();
    }

    pub fn save_git_remote_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let name = self
            .git_tools
            .git_remote_name_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let url = self
            .git_tools
            .git_remote_url_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let win = window.window_handle();
        let task = self
            .runtime
            .spawn(async move { review::add_or_set_git_remote(&ws, &name, &url).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(msg)) => {
                            this.review_ui.review_action_notice = msg;
                            if let Some(inp) = this.git_tools.git_remote_name_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            if let Some(inp) = this.git_tools.git_remote_url_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.refresh_git_remotes_action(cx);
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                        Err(err) => {
                            this.review_ui.review_action_notice = format!("Task error: {err}")
                        }
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn remove_git_remote_action(&mut self, name: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::remove_git_remote(&ws, &name).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_action_notice = msg;
                        this.refresh_git_remotes_action(cx);
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn fetch_prune_git_remote_action(&mut self, name: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::fetch_prune_remote(&ws, &name).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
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
    }

    pub fn squash_recent_commits_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let raw_n = self
            .git_tools
            .git_squash_count_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_else(|| "2".to_string());
        let count = raw_n.parse::<usize>().unwrap_or(0);
        let msg = self
            .git_tools
            .git_squash_msg_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let win = window.window_handle();
        let task = self
            .runtime
            .spawn(async move { review::squash_recent_commits(&ws, count, &msg).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(summary)) => {
                            this.review_ui.review_action_notice = summary.clone();
                            if let Some(inp) = this.git_tools.git_squash_msg_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.push_activity_event(
                                ActivityEventKind::Success,
                                "Squashed commits",
                                summary,
                                None,
                            );
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                        Err(err) => {
                            this.review_ui.review_action_notice = format!("Task error: {err}")
                        }
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn copy_review_comments_markdown_action(&mut self, cx: &mut Context<Self>) {
        let md = review::export_review_comments_markdown(&self.review.comments);
        if md.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(md));
        self.review_ui.review_action_notice = self
            .tr(
                "已复制 Review Markdown 清单到剪贴板",
                "Copied Review Markdown checklist to clipboard",
            )
            .into();
        self.notify_review(cx);
    }

    pub fn clear_active_terminal_action(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.pty_manager.active_tab() {
            tab.clear();
        }
        self.notify_terminal(cx);
    }

    pub fn sync_active_terminal_cwd_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        if self.pty_manager.sync_active_tab_cwd(&ws) {
            self.status_message = if self.language == Language::Chinese {
                format!("已同步终端目录至 {}", ws.display())
            } else {
                format!("Synced terminal CWD to {}", ws.display())
            };
        }
        self.notify_terminal(cx);
        cx.notify();
    }

    pub fn broadcast_terminal_command_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cmd = self
            .terminal_ui
            .terminal_broadcast_input
            .read(cx)
            .value()
            .to_string();
        let count = self.pty_manager.broadcast_command(&cmd);
        if count > 0 {
            self.terminal_ui
                .terminal_broadcast_input
                .update(cx, |i, cx| i.set_value("", window, cx));
            self.status_message = if self.language == Language::Chinese {
                format!("已向 {count} 个终端标签广播命令")
            } else {
                format!("Broadcasted command to {count} terminal tab(s)")
            };
        }
        self.notify_terminal(cx);
        cx.notify();
    }

    pub fn broadcast_terminal_ctrl_c_action(&mut self, cx: &mut Context<Self>) {
        let count = self.pty_manager.broadcast_ctrl_c();
        if count > 0 {
            self.status_message = if self.language == Language::Chinese {
                format!("已向 {count} 个终端标签发送 Ctrl+C")
            } else {
                format!("Sent Ctrl+C to {count} terminal tab(s)")
            };
        }
        self.notify_terminal(cx);
        cx.notify();
    }

    pub fn inspect_gh_workflow_artifacts_action(&mut self, run_id: u64, cx: &mut Context<Self>) {
        if self.gh.gh_wf_artifacts_target == Some(run_id) {
            self.gh.gh_wf_artifacts_target = None;
            self.gh.gh_wf_artifacts.clear();
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_wf_artifacts_target = Some(run_id);
        self.gh.gh_wf_artifacts.clear();
        self.gh.gh_wf_artifacts_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_workflow_run_artifacts(&ws, run_id, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_wf_artifacts_busy = false;
                match res {
                    Ok(Ok(arts)) => this.gh.gh_wf_artifacts = arts,
                    Ok(Err(err)) => this.gh.gh_error = format!("Artifacts fetch failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn download_gh_workflow_artifact_action(
        &mut self,
        run_id: u64,
        artifact_name: String,
        ask_ai: bool,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_wf_artifacts_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_wf_artifacts_busy = true;
        let name_clone = artifact_name.clone();
        let worker = self.runtime.spawn_blocking(move || {
            github::download_workflow_artifact(&ws, run_id, &name_clone, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_wf_artifacts_busy = false;
                match res {
                    Ok(Ok(dest)) => {
                        let msg = format!("Downloaded artifact '{artifact_name}' -> {}", dest.display());
                        this.status_message = msg.clone();
                        this.push_activity_event(
                            ActivityEventKind::Success,
                            "Artifact downloaded",
                            msg,
                            None,
                        );
                        if ask_ai && !this.is_executing {
                            let prompt = format!(
                                "I downloaded GitHub Actions run #{run_id} artifact `{artifact_name}` to `{}`. Please inspect the extracted logs or build files there and summarize any failures or notable findings.",
                                dest.display()
                            );
                            this.submit_prompt(prompt, cx);
                        }
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Download failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_gh_ci_env_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_ci_env_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_ci_env_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            let vars = github::list_repo_variables(&ws, &proxy);
            let secrets = github::list_repo_secret_names(&ws, &proxy);
            let envs = github::list_repo_environments(&ws, &proxy);
            (vars, secrets, envs)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_ci_env_busy = false;
                if let Ok((vars_res, sec_res, env_res)) = res {
                    if let Ok(v) = vars_res {
                        this.gh.gh_repo_variables = v;
                    }
                    if let Ok(s) = sec_res {
                        this.gh.gh_repo_secrets = s;
                    }
                    if let Ok(e) = env_res {
                        this.gh.gh_repo_environments = e;
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn set_gh_repo_variable_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gh.gh_ci_env_busy {
            return;
        }
        let name = self
            .gh
            .gh_var_name_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let val = self
            .gh
            .gh_var_value_input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default();
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_ci_env_busy = true;
        let win = window.window_handle();
        let worker = self
            .runtime
            .spawn_blocking(move || github::set_repo_variable(&ws, &name, &val, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_ci_env_busy = false;
                    match res {
                        Ok(Ok(msg)) => {
                            this.status_message = msg;
                            if let Some(inp) = this.gh.gh_var_name_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            if let Some(inp) = this.gh.gh_var_value_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.refresh_gh_ci_env_action(cx);
                        }
                        Ok(Err(err)) => this.gh.gh_error = format!("Variable set failed: {err:#}"),
                        Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn delete_gh_repo_variable_action(&mut self, name: String, cx: &mut Context<Self>) {
        if self.gh.gh_ci_env_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_ci_env_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::delete_repo_variable(&ws, &name, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_ci_env_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.status_message = msg;
                        this.refresh_gh_ci_env_action(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Delete failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn refresh_gh_issue_templates_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let worker = self
            .runtime
            .spawn_blocking(move || github::discover_issue_templates(&ws));
        cx.spawn(async move |this, cx| {
            if let Ok(tpls) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_issue_templates = tpls;
                    this.notify_review(cx);
                });
            }
        })
        .detach();
    }

    pub fn apply_gh_issue_template_action(
        &mut self,
        tpl: github::GhIssueTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_github_inputs(window, cx);
        if let Some(gh_inputs) = self.gh.inputs.as_ref() {
            if !tpl.default_title.is_empty() {
                gh_inputs
                    .gh_new_issue_title_input
                    .update(cx, |i, cx| i.set_value(tpl.default_title, window, cx));
            }
            if !tpl.labels.is_empty() {
                gh_inputs
                    .gh_new_issue_labels_input
                    .update(cx, |i, cx| i.set_value(tpl.labels.join(", "), window, cx));
            }
            gh_inputs
                .gh_new_issue_body_input
                .update(cx, |i, cx| i.set_value(tpl.body, window, cx));
        }
        self.status_message = format!("Applied issue template: {}", tpl.name);
        self.notify_review(cx);
    }

    pub fn cycle_http_scratchpad_method_action(&mut self, cx: &mut Context<Self>) {
        const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];
        let idx = METHODS
            .iter()
            .position(|m| *m == self.dev_tools.http_scratchpad_method)
            .unwrap_or(0);
        self.dev_tools.http_scratchpad_method = METHODS[(idx + 1) % METHODS.len()].to_string();
        self.notify_review(cx);
    }

    pub fn prefill_http_scratchpad_port_action(
        &mut self,
        port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dev_tools.http_scratchpad_open = true;
        self.dev_tools
            .http_scratchpad_url_input
            .update(cx, |i, cx| {
                i.set_value(format!("http://127.0.0.1:{port}/"), window, cx);
            });
        self.notify_review(cx);
    }

    pub fn send_local_http_request_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.http_scratchpad_busy {
            return;
        }
        let spec = file_browser::LocalHttpRequestSpec {
            method: self.dev_tools.http_scratchpad_method.clone(),
            url: self
                .dev_tools
                .http_scratchpad_url_input
                .read(cx)
                .value()
                .to_string(),
            headers_raw: self
                .dev_tools
                .http_scratchpad_headers_input
                .read(cx)
                .value()
                .to_string(),
            body: self
                .dev_tools
                .http_scratchpad_body_input
                .read(cx)
                .value()
                .to_string(),
        };
        self.dev_tools.http_scratchpad_busy = true;
        self.dev_tools.http_scratchpad_error.clear();
        let task = self
            .runtime
            .spawn(async move { file_browser::execute_local_http_request(spec).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.http_scratchpad_busy = false;
                match res {
                    Ok(Ok(resp)) => this.dev_tools.http_scratchpad_response = Some(resp),
                    Ok(Err(err)) => {
                        this.dev_tools.http_scratchpad_response = None;
                        this.dev_tools.http_scratchpad_error = format!("{err:#}");
                    }
                    Err(err) => this.dev_tools.http_scratchpad_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn ask_ai_about_http_response_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(resp) = self.dev_tools.http_scratchpad_response.clone() else {
            return;
        };
        let method = self.dev_tools.http_scratchpad_method.clone();
        let url = self
            .dev_tools
            .http_scratchpad_url_input
            .read(cx)
            .value()
            .to_string();
        let req_body = self
            .dev_tools
            .http_scratchpad_body_input
            .read(cx)
            .value()
            .to_string();
        let body_clip: String = resp.body.chars().take(4000).collect();
        let prompt = format!(
            "Help debug this local HTTP request:\n- Request: `{method} {url}`\n- Request Body:\n```\n{req_body}\n```\n- Response: HTTP {} {} ({} ms)\n- Response Body:\n```\n{body_clip}\n```\nExplain what is happening or how to fix the endpoint in the workspace.",
            resp.status, resp.status_text, resp.elapsed_ms
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn scan_workspace_todos_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.ws_todos_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.dev_tools.ws_todos_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || cnx_runtime::scan_workspace_todos(&ws, 200));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.ws_todos_busy = false;
                if let Ok(Ok(report)) = res {
                    this.dev_tools.ws_todos_report = Some(report);
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn ask_ai_to_fix_todo_action(
        &mut self,
        item: cnx_runtime::WorkspaceTodoItem,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let prompt = format!(
            "Inspect and resolve `{}` in `{}:{}`:\n```\n{}\n```",
            item.tag, item.rel_path, item.line, item.text
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn inspect_workspace_deps_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.ws_deps_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.dev_tools.ws_deps_busy = true;
        self.dev_tools.ws_deps_notice.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || file_browser::inspect_workspace_dependencies(&ws));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.ws_deps_busy = false;
                if let Ok(report) = res {
                    if report.manifests_found.is_empty() {
                        this.dev_tools.ws_deps_notice = this
                            .tr(
                                "未检测到 Cargo.toml / package.json / pyproject.toml。",
                                "No Cargo.toml / package.json / pyproject.toml found.",
                            )
                            .into();
                    }
                    this.dev_tools.ws_deps_report = Some(report);
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn check_outdated_deps_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.ws_deps_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.dev_tools.ws_deps_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || file_browser::check_outdated_dependencies(&ws));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.ws_deps_busy = false;
                match res {
                    Ok(Ok(outdated)) => {
                        if outdated.is_empty() {
                            this.dev_tools.ws_deps_notice = this
                                .tr(
                                    "未检测到过时依赖（或本机未安装 outdated 子命令）。",
                                    "No outdated dependencies detected (or outdated CLI unavailable).",
                                )
                                .into();
                        } else {
                            if let Some(report) = this.dev_tools.ws_deps_report.as_mut() {
                                for (name, _cur, latest) in &outdated {
                                    for item in report.items.iter_mut() {
                                        if &item.name == name {
                                            item.latest = Some(latest.clone());
                                        }
                                    }
                                }
                            }
                            this.dev_tools.ws_deps_notice = if this.language == Language::Chinese {
                                format!("发现 {} 个可升级依赖包。", outdated.len())
                            } else {
                                format!("Found {} outdated package(s).", outdated.len())
                            };
                        }
                    }
                    Ok(Err(err)) => this.dev_tools.ws_deps_notice = format!("{err:#}"),
                    Err(err) => this.dev_tools.ws_deps_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn ask_ai_about_deps_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(report) = self.dev_tools.ws_deps_report.as_ref() else {
            return;
        };
        let sample: String = report
            .items
            .iter()
            .take(40)
            .map(|d| match &d.latest {
                Some(lat) => format!(
                    "- [{}] {} {} -> latest {}",
                    d.ecosystem, d.name, d.version_req, lat
                ),
                None => format!("- [{}] {} {}", d.ecosystem, d.name, d.version_req),
            })
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "Audit workspace dependencies ({}) for outdated versions, breaking upgrade risks, or security considerations:\n{sample}",
            report.manifests_found.join(", ")
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn scan_workspace_caches_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.ws_caches_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.dev_tools.ws_caches_busy = true;
        self.dev_tools.ws_caches_notice.clear();
        self.dev_tools.ws_cache_confirm_path = None;
        let worker = self
            .runtime
            .spawn_blocking(move || file_browser::scan_workspace_build_caches(&ws));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.ws_caches_busy = false;
                if let Ok(entries) = res {
                    if entries.is_empty() {
                        this.dev_tools.ws_caches_notice = this
                            .tr(
                                "未发现常见构建缓存目录。",
                                "No common build cache directories found.",
                            )
                            .into();
                    }
                    this.dev_tools.ws_caches = entries;
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn clean_workspace_cache_action(&mut self, rel_path: String, cx: &mut Context<Self>) {
        if self.dev_tools.ws_caches_busy {
            return;
        }
        if self.dev_tools.ws_cache_confirm_path.as_deref() != Some(rel_path.as_str()) {
            self.dev_tools.ws_cache_confirm_path = Some(rel_path);
            self.notify_review(cx);
            return;
        }
        self.dev_tools.ws_cache_confirm_path = None;
        let ws = self.active_workspace_dir();
        self.dev_tools.ws_caches_busy = true;
        let target_rel = rel_path.clone();
        let worker = self
            .runtime
            .spawn_blocking(move || file_browser::clean_workspace_build_cache(&ws, &target_rel));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.ws_caches_busy = false;
                match res {
                    Ok(Ok(freed)) => {
                        let human = file_browser::format_bytes_human(freed);
                        this.dev_tools.ws_caches_notice = if this.language == Language::Chinese {
                            format!("已清理 {rel_path}（释放 {human}）")
                        } else {
                            format!("Cleaned {rel_path} (freed {human})")
                        };
                        this.push_activity_event(
                            ActivityEventKind::Success,
                            "Build cache cleaned",
                            this.dev_tools.ws_caches_notice.clone(),
                            None,
                        );
                        this.dev_tools.ws_caches.retain(|e| e.rel_path != rel_path);
                    }
                    Ok(Err(err)) => this.dev_tools.ws_caches_notice = format!("{err:#}"),
                    Err(err) => this.dev_tools.ws_caches_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn export_all_sessions_archive_action(&mut self, cx: &mut Context<Self>) {
        if self.aux_ui.session_archive_busy {
            return;
        }
        let raw_path = self
            .aux_ui
            .session_archive_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ws = self.active_workspace_dir();
        let target = if raw_path.is_empty() {
            ws.join(".codex/all-sessions-backup.json")
        } else if std::path::Path::new(&raw_path).is_absolute() {
            std::path::PathBuf::from(&raw_path)
        } else {
            ws.join(&raw_path)
        };
        let mut collected: HashMap<String, Session> = self.session_history.clone();
        collected.insert(self.session.id.clone(), self.session.clone());
        let missing_ids: Vec<String> = self
            .session_summaries
            .keys()
            .filter(|id| !collected.contains_key(*id))
            .cloned()
            .collect();
        let store_sessions_dir = self.persistence.store_sessions_dir.clone();
        self.aux_ui.session_archive_busy = true;
        let write_target = target.clone();
        let worker = cx.background_executor().spawn(async move {
            github::guard_export_panic("all sessions archive", move || {
                for id in missing_ids {
                    if let Ok(Some(sess)) =
                        desktop_state::Store::load_session_from_dir(&store_sessions_dir, &id)
                    {
                        collected.insert(id, sess);
                    }
                }
                let mut sessions: Vec<Session> = collected.into_values().collect();
                sessions.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
                let count = sessions.len();
                let json = github::export_all_sessions_archive_json(&sessions)
                    .map_err(|err| format!("{err:#}"))?;
                if let Some(parent) = write_target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&write_target, json)
                    .map_err(|err| format!("Write failed: {err}"))?;
                Ok::<usize, String>(count)
            })
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.aux_ui.session_archive_busy = false;
                match res {
                    Ok(count) => {
                        this.aux_ui.session_archive_notice = if this.language == Language::Chinese {
                            format!("已归档导出 {count} 条会话 -> {}", target.display())
                        } else {
                            format!("Exported {count} session(s) -> {}", target.display())
                        };
                        this.push_activity_event(
                            ActivityEventKind::Success,
                            "All sessions archived",
                            this.aux_ui.session_archive_notice.clone(),
                            None,
                        );
                    }
                    Err(err) => {
                        this.aux_ui.session_archive_notice = err.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("归档导出失败", "Session archive export failed")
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
        cx.notify();
    }

    pub fn import_sessions_archive_action(&mut self, cx: &mut Context<Self>) {
        if self.aux_ui.session_archive_busy {
            return;
        }
        let raw_path = self
            .aux_ui
            .session_archive_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ws = self.active_workspace_dir();
        let target = if raw_path.is_empty() {
            ws.join(".codex/all-sessions-backup.json")
        } else if std::path::Path::new(&raw_path).is_absolute() {
            std::path::PathBuf::from(&raw_path)
        } else {
            ws.join(&raw_path)
        };
        self.aux_ui.session_archive_busy = true;
        let worker = cx.background_executor().spawn(async move {
            let raw = read_text_file_bounded(&target, 64 * 1024 * 1024)?;
            github::import_sessions_archive_json(&raw).map_err(|err| format!("{err:#}"))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.aux_ui.session_archive_busy = false;
                match res {
                    Ok(imported) => {
                        let mut added = 0usize;
                        let mut skipped = 0usize;
                        for s in imported {
                            if s.id == this.session.id || this.session_summaries.contains_key(&s.id)
                            {
                                skipped += 1;
                                continue;
                            }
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
                            added += 1;
                        }
                        if added > 0 {
                            this.persist_active_session();
                            this.notify_sidebar(cx);
                        }
                        this.aux_ui.session_archive_notice = if this.language == Language::Chinese {
                            format!("已增量恢复 {added} 条新会话（跳过 {skipped} 条重复）")
                        } else {
                            format!("Imported {added} new session(s) ({skipped} duplicate skipped)")
                        };
                        this.push_activity_event(
                            ActivityEventKind::Success,
                            "Session archive imported",
                            this.aux_ui.session_archive_notice.clone(),
                            None,
                        );
                    }
                    Err(err) => this.aux_ui.session_archive_notice = err,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Wave 17 Features ─────────────────────────────────────────────────

    pub fn toggle_git_log_search_mode_action(&mut self, cx: &mut Context<Self>) {
        self.git_tools.git_log_search_mode = match self.git_tools.git_log_search_mode {
            review::GitLogSearchMode::MessageGrep => review::GitLogSearchMode::CodePickaxe,
            review::GitLogSearchMode::CodePickaxe => review::GitLogSearchMode::MessageGrep,
        };
        self.notify_review(cx);
    }

    pub fn search_git_log_action(&mut self, cx: &mut Context<Self>) {
        if self.git_tools.git_log_search_busy {
            return;
        }
        let query = self
            .git_tools
            .git_log_search_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if query.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let mode = self.git_tools.git_log_search_mode;
        self.git_tools.git_log_search_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::search_git_log(&ws, &query, mode, 25).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.git_log_search_busy = false;
                match res {
                    Ok(Ok(hits)) => this.git_tools.git_log_search_hits = hits,
                    Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn compare_worktree_against_base_action(
        &mut self,
        worktree_path: PathBuf,
        base_ref: String,
        cx: &mut Context<Self>,
    ) {
        if self.git_tools.worktree_compare_busy {
            return;
        }
        self.git_tools.worktree_compare_busy = true;
        let task = self.runtime.spawn(async move {
            review::compare_worktree_against_base(&worktree_path, &base_ref).await
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.worktree_compare_busy = false;
                match res {
                    Ok(Ok(rep)) => this.git_tools.worktree_compare_report = Some(rep),
                    Ok(Err(err)) => {
                        this.ws_ops.worktree_notice = format!("Compare failed: {err:#}")
                    }
                    Err(err) => this.ws_ops.worktree_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn ask_ai_review_worktree_compare_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(rep) = self.git_tools.worktree_compare_report.clone() else {
            return;
        };
        let prompt = format!(
            "Review this Git worktree diff (`{}` against `{}`: +{} ahead, {} behind, {} dirty files) before merging:\n\n```\n{}\n```\n\nDiff excerpt:\n```diff\n{}\n```",
            rep.branch, rep.base_ref, rep.ahead, rep.behind, rep.dirty_count, rep.stat_summary, rep.diff_preview
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn scan_staged_secrets_action(&mut self, cx: &mut Context<Self>) {
        if self.git_tools.staged_secret_scan_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.git_tools.staged_secret_scan_busy = true;
        let task = self
            .runtime
            .spawn(async move { review::scan_staged_diff_secrets(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.staged_secret_scan_busy = false;
                this.git_tools.staged_secret_scan_done = true;
                match res {
                    Ok(Ok(findings)) => {
                        if findings.is_empty() {
                            this.review_ui.review_action_notice = this
                                .tr(
                                    "暂存区安全预检通过：未发现密钥/私钥泄露。",
                                    "Staged secret scan passed: no credentials detected.",
                                )
                                .into();
                        } else {
                            this.review_ui.review_action_notice =
                                if this.language == Language::Chinese {
                                    format!(
                                        "⚠️ 在暂存区发现 {} 处疑似密钥/私钥，请先核查！",
                                        findings.len()
                                    )
                                } else {
                                    format!(
                                        "⚠️ Found {} potential secret(s) in staged diff!",
                                        findings.len()
                                    )
                                };
                        }
                        this.git_tools.staged_secret_findings = findings;
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = format!("{err:#}"),
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn refresh_gh_gists_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_gists_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_gists_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_my_gists(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_gists_busy = false;
                match res {
                    Ok(Ok(list)) => this.gh.gh_gists = list,
                    Ok(Err(err)) => this.gh.gh_error = format!("Gists list failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn view_gh_gist_action(&mut self, gist_id: String, cx: &mut Context<Self>) {
        if self.gh.gh_gists_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let id_clone = gist_id.clone();
        self.gh.gh_gists_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::view_github_gist(&ws, &id_clone, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_gists_busy = false;
                match res {
                    Ok(Ok(raw)) => this.gh.gh_gist_preview = Some((gist_id, raw)),
                    Ok(Err(err)) => this.gh.gh_error = format!("Gist view failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn insert_gist_preview_as_chip_action(&mut self, cx: &mut Context<Self>) {
        let Some((id, body)) = self.gh.gh_gist_preview.clone() else {
            return;
        };
        let snippet = format!("# Gist {id}\n{body}");
        self.attach_pasted_text_chip(snippet, cx);
        self.status_message = format!("Inserted Gist {id} as snippet chip");
        cx.notify();
    }

    pub fn delete_gh_gist_action(&mut self, gist_id: String, cx: &mut Context<Self>) {
        if self.gh.gh_gists_busy {
            return;
        }
        if self.gh.gh_gist_confirm_delete.as_deref() != Some(gist_id.as_str()) {
            self.gh.gh_gist_confirm_delete = Some(gist_id);
            self.notify_review(cx);
            return;
        }
        self.gh.gh_gist_confirm_delete = None;
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let id_clone = gist_id.clone();
        self.gh.gh_gists_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::delete_github_gist(&ws, &id_clone, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_gists_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.status_message = msg;
                        this.gh.gh_gists.retain(|g| g.id != gist_id);
                        if this
                            .gh
                            .gh_gist_preview
                            .as_ref()
                            .is_some_and(|(gid, _)| gid == &gist_id)
                        {
                            this.gh.gh_gist_preview = None;
                        }
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Gist delete failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn inspect_gh_pr_commits_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.gh.gh_pr_commits_target == Some(pr_number) {
            self.gh.gh_pr_commits_target = None;
            self.gh.gh_pr_commits.clear();
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_pr_commits_target = Some(pr_number);
        self.gh.gh_pr_commits.clear();
        self.gh.gh_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_pr_commits(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(commits)) => this.gh.gh_pr_commits = commits,
                    Ok(Err(err)) => this.gh.gh_error = format!("PR commits failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn set_gh_pr_auto_merge_action(
        &mut self,
        pr_number: u64,
        enable: bool,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let strategy = self.gh.pr_merge_strategy;
        self.gh.gh_loading = true;
        let worker = self.runtime.spawn_blocking(move || {
            github::set_pr_auto_merge(&ws, pr_number, strategy, enable, &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.status_message = if enable {
                            format!("Enabled auto-merge on PR #{pr_number}")
                        } else {
                            format!("Disabled auto-merge on PR #{pr_number}")
                        };
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Auto-merge failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn refresh_gh_branch_protection_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let branch = if self.review.active_branch.trim().is_empty() {
            "main".to_string()
        } else {
            self.review.active_branch.clone()
        };
        let b_clone = branch.clone();
        self.gh.gh_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_branch_protection(&ws, &b_clone, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(Some(bp))) => {
                        this.gh.gh_branch_protection_notice.clear();
                        this.gh.gh_branch_protection = Some(bp);
                    }
                    Ok(Ok(None)) => {
                        this.gh.gh_branch_protection = None;
                        this.gh.gh_branch_protection_notice =
                            format!("Branch '{branch}' has no protection rules.");
                    }
                    Ok(Err(err)) => {
                        this.gh.gh_branch_protection_notice =
                            format!("Protection query failed: {err:#}")
                    }
                    Err(err) => this.gh.gh_branch_protection_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn refresh_gh_milestones_action(&mut self, cx: &mut Context<Self>) {
        if self.gh.gh_milestones_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_milestones_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_repo_milestones(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_milestones_busy = false;
                match res {
                    Ok(Ok(ms)) => this.gh.gh_milestones = ms,
                    Ok(Err(err)) => this.gh.gh_error = format!("Milestones failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn create_gh_milestone_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gh.gh_milestones_busy {
            return;
        }
        let title = self
            .gh
            .gh_milestone_title_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let due = self
            .gh
            .gh_milestone_due_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_milestones_busy = true;
        let win = window.window_handle();
        let worker = self
            .runtime
            .spawn_blocking(move || github::create_repo_milestone(&ws, &title, &due, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_milestones_busy = false;
                    match res {
                        Ok(Ok(msg)) => {
                            this.status_message = msg;
                            if let Some(inp) = this.gh.gh_milestone_title_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            if let Some(inp) = this.gh.gh_milestone_due_input.as_ref() {
                                inp.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.refresh_gh_milestones_action(cx);
                        }
                        Ok(Err(err)) => {
                            this.gh.gh_error = format!("Create milestone failed: {err:#}")
                        }
                        Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn close_gh_milestone_action(&mut self, number: u64, cx: &mut Context<Self>) {
        if self.gh.gh_milestones_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_milestones_busy = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::close_repo_milestone(&ws, number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_milestones_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.status_message = msg;
                        this.gh.gh_milestones.retain(|m| m.number != number);
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Close milestone failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn preview_sqlite_table_action(
        &mut self,
        table_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let escaped = table_name.replace('"', "\"\"");
        let sql = format!("SELECT * FROM \"{escaped}\" LIMIT 50");
        self.dev_tools
            .sqlite_sql_input
            .update(cx, |i, cx| i.set_value(sql, window, cx));
        if let Some(prev) = self.dev_tools.file_preview_sqlite.as_mut() {
            prev.active_table = Some(table_name);
        }
        self.run_sqlite_query_action(cx);
    }

    pub fn run_sqlite_query_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.sqlite_busy {
            return;
        }
        let Some(rel_path) = self
            .dev_tools
            .file_preview_sqlite
            .as_ref()
            .map(|p| p.rel_path.clone())
        else {
            return;
        };
        let sql = self.dev_tools.sqlite_sql_input.read(cx).value().to_string();
        let ws = self.active_workspace_dir();
        self.dev_tools.sqlite_busy = true;
        self.dev_tools.sqlite_query_error.clear();
        let worker = self.runtime.spawn_blocking(move || {
            file_browser::run_sqlite_readonly_query(&ws, &rel_path, &sql, 100)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.sqlite_busy = false;
                match res {
                    Ok(Ok((cols, rows, trunc))) => {
                        if let Some(prev) = this.dev_tools.file_preview_sqlite.as_mut() {
                            prev.columns = cols;
                            prev.rows = rows;
                            prev.truncated = trunc;
                        }
                    }
                    Ok(Err(err)) => this.dev_tools.sqlite_query_error = format!("{err:#}"),
                    Err(err) => this.dev_tools.sqlite_query_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn ask_ai_about_sqlite_schema_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(prev) = self.dev_tools.file_preview_sqlite.as_ref() else {
            return;
        };
        let schema_desc: String = prev
            .tables
            .iter()
            .map(|t| {
                format!(
                    "- `{}` ({} rows): {}",
                    t.name,
                    t.row_count,
                    t.columns.join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "Analyze the read-only SQLite database schema for `{}`:\n{schema_desc}\n\nSuggest useful diagnostic SELECT queries or schema improvements.",
            prev.rel_path
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn refresh_quality_tools_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let ws_bg = ws.clone();
        let worker = cx
            .background_executor()
            .spawn(async move { file_browser::detect_workspace_quality_tools(&ws_bg) });
        cx.spawn(async move |this, cx| {
            let tools = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.active_workspace_dir() == ws {
                    this.dev_tools.quality_tools = tools;
                    this.notify_review(cx);
                }
            });
        })
        .detach();
    }

    pub fn run_quality_tool_action(
        &mut self,
        tool: file_browser::WorkspaceQualityTool,
        cx: &mut Context<Self>,
    ) {
        if self.dev_tools.quality_run_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.dev_tools.quality_run_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            let r = file_browser::run_workspace_quality_tool(&ws, &tool)?;
            let refs = file_browser::extract_workspace_file_refs(&ws, &r.output, 6);
            Ok::<_, anyhow::Error>((r, refs))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.quality_run_busy = false;
                match res {
                    Ok(Ok((r, refs))) => {
                        this.push_activity_event(
                            if r.success {
                                ActivityEventKind::Success
                            } else {
                                ActivityEventKind::Warning
                            },
                            &r.tool_label,
                            format!("Exit code {}", r.exit_code),
                            None,
                        );
                        this.dev_tools.quality_last_output = r.output.clone().into();
                        this.dev_tools.quality_last_refs = refs;
                        this.dev_tools.quality_last_result = Some(r);
                    }
                    Ok(Err(err)) => this.ws_ops.problems_notice = format!("Run failed: {err:#}"),
                    Err(err) => this.ws_ops.problems_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn ask_ai_fix_quality_result_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(res) = self.dev_tools.quality_last_result.as_ref() else {
            return;
        };
        let prompt = format!(
            "Fix the issues reported by `{}` (exit code {}):\n```\n{}\n```",
            res.tool_label, res.exit_code, res.output
        );
        self.submit_prompt(prompt, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{looks_like_markdown_paste, renumber_pasted_text_titles};
    use crate::PastedSnippetChip;

    fn chip(id: &str, title: &str, content: &str) -> PastedSnippetChip {
        PastedSnippetChip {
            id: id.to_string(),
            title: title.to_string(),
            line_count: content.lines().count().max(1),
            byte_len: content.len(),
            content: content.to_string(),
        }
    }

    #[test]
    fn pasted_text_titles_follow_codex_style_numbering() {
        assert!(!looks_like_markdown_paste("just plain text"));
        assert!(looks_like_markdown_paste("```rust\nfn main() {}\n```"));
        assert!(looks_like_markdown_paste("## Heading\nbody"));

        let mut list = vec![
            chip("paste-1", "", "just plain text"),
            chip("file-2", "notes.log", "external file"),
            chip("paste-3", "", "# Heading\nbody"),
            chip("paste-4", "", "more\nplain"),
        ];
        renumber_pasted_text_titles(&mut list);
        assert_eq!(list[0].title, "Pasted text.txt");
        assert_eq!(list[1].title, "notes.log");
        assert_eq!(list[2].title, "Pasted markdown.md");
        assert_eq!(list[3].title, "Pasted text (2).txt");

        list.remove(0);
        renumber_pasted_text_titles(&mut list);
        assert_eq!(list[0].title, "notes.log");
        assert_eq!(list[1].title, "Pasted markdown.md");
        assert_eq!(list[2].title, "Pasted text.txt");
    }
}
