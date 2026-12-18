use super::*;

impl PiDesktopApp {
    #[allow(dead_code)]
    pub(crate) fn rename_active_terminal_tab_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active_id) = self.pty_manager.active_tab_id.clone() else {
            return;
        };
        let next = self
            .terminal_ui
            .pty_rename_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if self.pty_manager.rename_tab(&active_id, &next) {
            self.terminal_ui
                .pty_rename_input
                .update(cx, |i, cx| i.set_value("", window, cx));
        }
        self.notify_terminal(cx);
    }

    pub fn clear_follow_up_queue(&mut self, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        if let Some(q) = self.follow_up_queues.get_mut(&sid) {
            q.clear();
        }
        if let Some(st) = self.task_states.get_mut(&sid) {
            st.queue.clear();
        }
        cx.notify();
    }

    pub fn install_ide_extension_action(
        &mut self,
        target: cnx_runtime::IdeExtensionTarget,
        cx: &mut Context<Self>,
    ) {
        match cnx_runtime::install_ide_bridge_extension(target) {
            Ok(dir) => {
                self.codex_eco.ide_ext_statuses = cnx_runtime::inspect_ide_bridge_extensions();
                self.codex_eco.ide_bridge_notice =
                    format!("Installed {} bridge -> {}", target.label(), dir.display());
            }
            Err(err) => {
                self.codex_eco.ide_bridge_notice = format!("Install failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub fn uninstall_ide_extension_action(
        &mut self,
        target: cnx_runtime::IdeExtensionTarget,
        cx: &mut Context<Self>,
    ) {
        match cnx_runtime::uninstall_ide_bridge_extension(target) {
            Ok(removed) => {
                self.codex_eco.ide_ext_statuses = cnx_runtime::inspect_ide_bridge_extensions();
                self.codex_eco.ide_bridge_notice = if removed {
                    format!("Uninstalled {} bridge", target.label())
                } else {
                    format!("{} bridge not installed", target.label())
                };
            }
            Err(err) => {
                self.codex_eco.ide_bridge_notice = format!("Uninstall failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub fn copy_jetbrains_bridge_action(&mut self, cx: &mut Context<Self>) {
        let script = cnx_runtime::jetbrains_bridge_script();
        cx.write_to_clipboard(ClipboardItem::new_string(script));
        self.codex_eco.ide_bridge_notice = self
            .tr(
                "已复制 JetBrains External Tool 桥接脚本。",
                "Copied JetBrains External Tool bridge script.",
            )
            .into();
        cx.notify();
    }

    pub fn ask_ai_to_fix_terminal_output(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let tail = if let Some(tab) = self.pty_manager.active_tab() {
            tab.tail_plain_text(120)
        } else {
            self.session
                .messages
                .iter()
                .rev()
                .filter_map(|m| m.tool_result.as_ref())
                .filter(|t| t.name == "bash")
                .map(|t| t.output.clone())
                .next()
                .unwrap_or_default()
        };
        if tail.trim().is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        let file_excerpt = tail
            .lines()
            .filter_map(crate::pty_terminal::extract_file_line_ref)
            .find_map(|(rel, ln)| {
                let safe = crate::review::workspace_relative_path(&ws, &rel)?;
                let content = crate::file_browser::read_preview_file(&ws, &safe, 64 * 1024).ok()?;
                let lo = ln.saturating_sub(6).max(1);
                let hi = ln + 6;
                let snippet =
                    crate::file_browser::format_line_range_snippet(&safe, &content, lo, hi);
                Some(format!(
                    "\n\nRelevant source around `{safe}:{ln}`:\n```text\n{snippet}\n```"
                ))
            })
            .unwrap_or_default();
        let prompt = format!(
            "Analyze and fix the errors in this terminal output:\n```text\n{}\n```{file_excerpt}",
            tail.chars().take(8000).collect::<String>()
        );
        self.submit_prompt(prompt, cx);
    }

    pub fn refresh_project_tasks(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let pkg_scope = self.session.package_scope.clone();
        cx.spawn(async move |this, cx| {
            let tasks = cx
                .background_executor()
                .spawn(async move {
                    cnx_runtime::project_tasks::discover_project_tasks_scoped(
                        &ws,
                        pkg_scope.as_deref(),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.dev_preview.project_tasks = tasks;
                cx.notify();
            });
        })
        .detach();
    }

    /// Synchronizes `terminal_ui.terminal_workspaces` with live `pty_manager.tabs`:
    /// - Prunes closed PTY tabs from split trees (collapsing empty splits / removing empty workspaces)
    /// - Adopts any newly opened `PtyTab` into its own top-level `TerminalWorkspaceTab`
    /// - Repairs `active_workspace_group_id`, `focused_pane_id`, and `pty_manager.active_tab_id`
    pub(crate) fn sync_terminal_workspaces(&mut self, cx: &mut Context<Self>) {
        use std::collections::HashSet;
        let alive_ids: Vec<String> = self.pty_manager.tabs.iter().map(|t| t.id.clone()).collect();
        let alive_ref: HashSet<&str> = alive_ids.iter().map(String::as_str).collect();

        let prev_workspaces = std::mem::take(&mut self.terminal_ui.terminal_workspaces);
        let mut kept = Vec::with_capacity(prev_workspaces.len());
        for mut ws in prev_workspaces {
            if let Some(pruned_root) = ws.root.prune_missing_tabs(&alive_ref) {
                ws.root = pruned_root;
                ws.ensure_valid_focus();
                kept.push(ws);
            }
        }

        let mut covered: HashSet<String> = HashSet::new();
        for ws in &kept {
            let mut ids = Vec::new();
            ws.root.collect_pty_tab_ids(&mut ids);
            for id in ids {
                covered.insert(id);
            }
        }

        for tab_id in &alive_ids {
            if !covered.contains(tab_id) {
                let seq = self.terminal_ui.next_terminal_seq;
                self.terminal_ui.next_terminal_seq = seq.saturating_add(1);
                let group_id = format!("term-ws-{seq}");
                let pane_id = format!("term-pane-{seq}");
                let pane = crate::terminal_split::TerminalPaneRuntime::new(
                    pane_id,
                    tab_id.clone(),
                    cx.focus_handle(),
                );
                kept.push(crate::terminal_split::TerminalWorkspaceTab::new_single(
                    group_id, pane,
                ));
            }
        }

        self.terminal_ui.terminal_workspaces = kept;

        if self.terminal_ui.terminal_workspaces.is_empty() {
            self.terminal_ui.active_workspace_group_id = None;
            return;
        }

        let valid_active = self
            .terminal_ui
            .active_workspace_group_id
            .as_deref()
            .is_some_and(|gid| {
                self.terminal_ui
                    .terminal_workspaces
                    .iter()
                    .any(|w| w.group_id == gid)
            });

        if !valid_active {
            let preferred = self
                .pty_manager
                .active_tab_id
                .as_deref()
                .and_then(|tid| {
                    self.terminal_ui
                        .terminal_workspaces
                        .iter()
                        .find(|w| w.root.contains_pty_tab(tid))
                        .map(|w| w.group_id.clone())
                })
                .unwrap_or_else(|| self.terminal_ui.terminal_workspaces[0].group_id.clone());
            self.terminal_ui.active_workspace_group_id = Some(preferred);
        }

        if let Some(active_gid) = self.terminal_ui.active_workspace_group_id.as_deref() {
            if let Some(ws) = self
                .terminal_ui
                .terminal_workspaces
                .iter()
                .find(|w| w.group_id == active_gid)
            {
                let focused_tab = ws.focused_pane().pty_tab_id.clone();
                if self.pty_manager.active_tab_id.as_deref() != Some(focused_tab.as_str()) {
                    self.pty_manager.active_tab_id = Some(focused_tab);
                }
            }
        }
    }

    pub fn open_new_terminal_workspace_tab(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.sync_terminal_workspaces(cx);
        let base_cwd = self.active_workspace_dir();
        let cwd = self
            .session
            .package_scope
            .as_deref()
            .map(|rel| base_cwd.join(rel))
            .filter(|p| p.is_dir())
            .unwrap_or(base_cwd);
        if let Ok(opened) = self.pty_manager.open_tab(&cwd) {
            let new_tab_id = opened.id.clone();
            let seq = self.terminal_ui.next_terminal_seq;
            self.terminal_ui.next_terminal_seq = seq.saturating_add(1);
            let group_id = format!("term-ws-{seq}");
            let pane_id = format!("term-pane-{seq}");
            let focus = cx.focus_handle();
            let pane = crate::terminal_split::TerminalPaneRuntime::new(
                pane_id,
                new_tab_id.clone(),
                focus.clone(),
            );
            self.terminal_ui.terminal_workspaces.push(
                crate::terminal_split::TerminalWorkspaceTab::new_single(group_id.clone(), pane),
            );
            self.terminal_ui.active_workspace_group_id = Some(group_id);
            self.pty_manager.active_tab_id = Some(new_tab_id);
            if let Some(win) = window {
                focus.focus(win, cx);
            }
            self.start_pty_poller(cx);
        }
        self.schedule_save(cx);
        self.notify_terminal(cx);
    }

    pub fn select_terminal_workspace_tab(
        &mut self,
        group_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.sync_terminal_workspaces(cx);
        let Some(ws) = self
            .terminal_ui
            .terminal_workspaces
            .iter()
            .find(|w| w.group_id == group_id)
        else {
            return;
        };
        let focused = ws.focused_pane().clone();
        self.terminal_ui.active_workspace_group_id = Some(group_id.to_string());
        self.pty_manager.active_tab_id = Some(focused.pty_tab_id);
        if let (Some(win), Some(fh)) = (window, focused.focus.as_ref()) {
            fh.focus(win, cx);
        }
        self.schedule_save(cx);
        self.notify_terminal(cx);
    }

    pub fn close_terminal_workspace_tab(&mut self, group_id: &str, cx: &mut Context<Self>) {
        self.sync_terminal_workspaces(cx);
        let Some(idx) = self
            .terminal_ui
            .terminal_workspaces
            .iter()
            .position(|w| w.group_id == group_id)
        else {
            return;
        };
        if self.terminal_ui.terminal_workspaces.len() <= 1 {
            let mut tab_ids = Vec::new();
            self.terminal_ui.terminal_workspaces[idx]
                .root
                .collect_pty_tab_ids(&mut tab_ids);
            self.terminal_ui.terminal_workspaces.remove(idx);
            self.terminal_ui.active_workspace_group_id = None;
            for tid in tab_ids {
                self.pty_manager.close_tab(&tid);
            }
            if !self.terminal_ui.terminal_detached {
                self.terminal_ui.terminal_visible = false;
                self.terminal_ui.pty_poll_task = None;
            } else {
                let cwd = self.active_workspace_dir();
                let _ = self.pty_manager.ensure_tab(&cwd);
                self.sync_terminal_workspaces(cx);
            }
            self.schedule_save(cx);
            cx.notify();
            return;
        }
        let removed = self.terminal_ui.terminal_workspaces.remove(idx);
        let mut tab_ids = Vec::new();
        removed.root.collect_pty_tab_ids(&mut tab_ids);
        for tid in tab_ids {
            self.pty_manager.close_tab(&tid);
        }
        let next_idx = idx.min(self.terminal_ui.terminal_workspaces.len().saturating_sub(1));
        if let Some(next_ws) = self.terminal_ui.terminal_workspaces.get(next_idx) {
            self.terminal_ui.active_workspace_group_id = Some(next_ws.group_id.clone());
            self.pty_manager.active_tab_id = Some(next_ws.focused_pane().pty_tab_id.clone());
        }
        self.sync_terminal_workspaces(cx);
        self.schedule_save(cx);
        self.notify_terminal(cx);
    }

    pub(crate) fn split_focused_terminal_pane(
        &mut self,
        axis: crate::terminal_split::SplitAxis,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.sync_terminal_workspaces(cx);
        if self.terminal_ui.terminal_workspaces.is_empty() {
            let cwd = self.active_workspace_dir();
            if self.pty_manager.ensure_tab(&cwd).is_err() {
                return;
            }
            self.sync_terminal_workspaces(cx);
        }
        let Some(active_gid) = self.terminal_ui.active_workspace_group_id.clone() else {
            return;
        };
        let Some(ws_idx) = self
            .terminal_ui
            .terminal_workspaces
            .iter()
            .position(|w| w.group_id == active_gid)
        else {
            return;
        };
        let target_pane = self.terminal_ui.terminal_workspaces[ws_idx]
            .focused_pane()
            .clone();
        let cwd = self
            .pty_manager
            .tabs
            .iter()
            .find(|t| t.id == target_pane.pty_tab_id)
            .map(|t| t.display_cwd())
            .unwrap_or_else(|| self.active_workspace_dir());
        let Ok(opened) = self.pty_manager.open_tab(&cwd) else {
            return;
        };
        let new_tab_id = opened.id.clone();
        let seq = self.terminal_ui.next_terminal_seq;
        self.terminal_ui.next_terminal_seq = seq.saturating_add(1);
        let split_id = format!("term-split-{seq}");
        let new_pane_id = format!("term-pane-{seq}");
        let new_focus = cx.focus_handle();
        let new_pane = crate::terminal_split::TerminalPaneRuntime::new(
            new_pane_id.clone(),
            new_tab_id.clone(),
            new_focus.clone(),
        );
        if self.terminal_ui.terminal_workspaces[ws_idx]
            .root
            .split_pane(&target_pane.pane_id, split_id, axis, new_pane)
        {
            self.terminal_ui.terminal_workspaces[ws_idx].focused_pane_id = new_pane_id;
            self.pty_manager.active_tab_id = Some(new_tab_id);
            if let Some(win) = window {
                new_focus.focus(win, cx);
            }
            self.start_pty_poller(cx);
            self.schedule_save(cx);
            self.notify_terminal(cx);
        }
    }

    pub fn focus_terminal_pane_action(
        &mut self,
        group_id: &str,
        pane_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.sync_terminal_workspaces(cx);
        let Some(ws) = self
            .terminal_ui
            .terminal_workspaces
            .iter_mut()
            .find(|w| w.group_id == group_id)
        else {
            return;
        };
        let Some(pane) = ws.root.find_pane(pane_id).cloned() else {
            return;
        };
        ws.focused_pane_id = pane_id.to_string();
        self.terminal_ui.active_workspace_group_id = Some(group_id.to_string());
        self.pty_manager.active_tab_id = Some(pane.pty_tab_id);
        self.overlay_ui.focused_island_index = 1;
        if let (Some(win), Some(fh)) = (window, pane.focus.as_ref()) {
            fh.focus(win, cx);
        }
        self.schedule_save(cx);
        self.notify_terminal(cx);
    }

    pub fn close_terminal_pane_action(
        &mut self,
        group_id: &str,
        pane_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.sync_terminal_workspaces(cx);
        let Some(ws_idx) = self
            .terminal_ui
            .terminal_workspaces
            .iter()
            .position(|w| w.group_id == group_id)
        else {
            return;
        };
        let Some(pane) = self.terminal_ui.terminal_workspaces[ws_idx]
            .root
            .find_pane(pane_id)
            .cloned()
        else {
            return;
        };
        let old_root = self.terminal_ui.terminal_workspaces[ws_idx].root.clone();
        if let Some(next_root) = old_root.close_pane(pane_id) {
            self.terminal_ui.terminal_workspaces[ws_idx].root = next_root;
            self.terminal_ui.terminal_workspaces[ws_idx].ensure_valid_focus();
            self.pty_manager.close_tab(&pane.pty_tab_id);
            let next_tab_id = self.terminal_ui.terminal_workspaces[ws_idx]
                .focused_pane()
                .pty_tab_id
                .clone();
            self.pty_manager.active_tab_id = Some(next_tab_id);
            self.schedule_save(cx);
            self.notify_terminal(cx);
        } else {
            self.close_terminal_workspace_tab(group_id, cx);
        }
    }

    pub fn cycle_focused_terminal_pane(
        &mut self,
        delta: isize,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.sync_terminal_workspaces(cx);
        let Some(active_gid) = self.terminal_ui.active_workspace_group_id.clone() else {
            return;
        };
        let Some(ws) = self
            .terminal_ui
            .terminal_workspaces
            .iter()
            .find(|w| w.group_id == active_gid)
        else {
            return;
        };
        let next_pane_id = ws.root.cycle_pane_id(&ws.focused_pane_id, delta);
        self.focus_terminal_pane_action(&active_gid, &next_pane_id, window, cx);
    }

    pub(crate) fn handle_terminal_pane_key_down(
        &mut self,
        group_id: &str,
        pane_id: &str,
        pty_tab_id: &str,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminal_ui.active_workspace_group_id.as_deref() != Some(group_id)
            || self.pty_manager.active_tab_id.as_deref() != Some(pty_tab_id)
        {
            self.focus_terminal_pane_action(group_id, pane_id, None, cx);
        }
        let ks = &event.keystroke;

        // Platform / cross-platform split & tab shortcuts inside terminal panes
        if ks.modifiers.platform && !ks.modifiers.control && !ks.modifiers.alt {
            if ks.key.eq_ignore_ascii_case("d") {
                let axis = if ks.modifiers.shift {
                    crate::terminal_split::SplitAxis::Vertical
                } else {
                    crate::terminal_split::SplitAxis::Horizontal
                };
                self.split_focused_terminal_pane(axis, Some(window), cx);
                return;
            }
            if !ks.modifiers.shift && ks.key == "]" {
                self.cycle_focused_terminal_pane(1, Some(window), cx);
                return;
            }
            if !ks.modifiers.shift && ks.key == "[" {
                self.cycle_focused_terminal_pane(-1, Some(window), cx);
                return;
            }
            if !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("t") {
                self.open_new_terminal_workspace_tab(Some(window), cx);
                return;
            }
            if !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("w") {
                self.close_terminal_pane_action(group_id, pane_id, cx);
                return;
            }
            return;
        }
        if ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("d") {
            self.split_focused_terminal_pane(
                crate::terminal_split::SplitAxis::Horizontal,
                Some(window),
                cx,
            );
            return;
        }
        if ks.modifiers.control && ks.modifiers.alt && ks.key.eq_ignore_ascii_case("d") {
            self.split_focused_terminal_pane(
                crate::terminal_split::SplitAxis::Vertical,
                Some(window),
                cx,
            );
            return;
        }

        self.send_keystroke_to_pty_tab(pty_tab_id, event, cx);
    }

    fn send_keystroke_to_pty_tab(
        &mut self,
        pty_tab_id: &str,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.pty_manager.tabs.iter().find(|t| t.id == pty_tab_id) else {
            return;
        };
        let ks = &event.keystroke;
        if ks.modifiers.control {
            match ks.key.as_str() {
                "c" => {
                    let _ = tab.send_ctrl_c();
                }
                "d" => {
                    let _ = tab.send_ctrl_d();
                }
                "l" => {
                    let _ = tab.send_ctrl_l();
                }
                _ => return,
            }
            self.notify_terminal(cx);
            return;
        }
        if ks.modifiers.platform || ks.modifiers.alt {
            return;
        }
        match ks.key.as_str() {
            "enter" => {
                let _ = tab.write_bytes(b"\r");
            }
            "backspace" => {
                let _ = tab.write_bytes(b"\x7f");
            }
            "tab" => {
                let _ = tab.send_tab();
            }
            "up" => {
                let _ = tab.send_up_arrow();
            }
            "down" => {
                let _ = tab.send_down_arrow();
            }
            "left" => {
                let _ = tab.write_bytes(b"\x1b[D");
            }
            "right" => {
                let _ = tab.write_bytes(b"\x1b[C");
            }
            _ => {
                if let Some(ref ch) = ks.key_char {
                    let _ = tab.write_bytes(ch.as_bytes());
                } else if ks.key.len() == 1 {
                    let _ = tab.write_bytes(ks.key.as_bytes());
                } else {
                    return;
                }
            }
        }
        self.notify_terminal(cx);
    }

    pub fn set_review_custom_base(&mut self, base: Option<String>, cx: &mut Context<Self>) {
        self.review_ui.review_custom_base_ref = base;
        self.review.mode = crate::review::ReviewMode::Branch;
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn toggle_review_inline_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_ui.review_inline_edit_open {
            self.review_ui.review_inline_edit_open = false;
            cx.notify();
            return;
        }
        let Some(rel) = self.review.selected.clone() else {
            return;
        };
        let ws = self.active_workspace_dir();
        let Some(safe_rel) = crate::review::workspace_relative_path(&ws, &rel) else {
            self.review_ui.review_action_notice = self
                .tr(
                    "文件路径无效或超出工作区范围",
                    "File path escapes workspace",
                )
                .into();
            cx.notify();
            return;
        };
        let full = ws.join(&safe_rel);
        let Ok(canon_ws) = fs::canonicalize(&ws) else {
            return;
        };
        if fs::symlink_metadata(&full)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            self.review_ui.review_action_notice = self
                .tr(
                    "安全策略禁止行内编辑符号链接文件",
                    "Refusing inline edit on symlink file",
                )
                .into();
            cx.notify();
            return;
        }
        let Ok(canon_full) = fs::canonicalize(&full) else {
            return;
        };
        if !canon_full.starts_with(&canon_ws) {
            self.review_ui.review_action_notice = self
                .tr("文件路径超出工作区范围", "File path escapes workspace")
                .into();
            cx.notify();
            return;
        }
        const MAX_INLINE_BYTES: usize = 512 * 1024;
        const MAX_INLINE_CHARS: usize = 120_000;
        let Ok(content) = crate::execution::read_file_utf8_bounded(&canon_full, MAX_INLINE_BYTES)
        else {
            self.review_ui.review_action_notice = self
                .tr(
                    "文件超过 512 KiB 或非 UTF-8 文本，请使用外部编辑器打开",
                    "File exceeds 512 KiB or is not valid UTF-8; open in external editor instead",
                )
                .into();
            cx.notify();
            return;
        };
        if content.chars().count() > MAX_INLINE_CHARS {
            self.review_ui.review_action_notice = self
                .tr(
                    "文件超过 120,000 字符，为防止保存时截断已禁止行内编辑，请使用外部编辑器",
                    "File exceeds 120,000 characters; inline edit disabled to prevent truncation on save",
                )
                .into();
            cx.notify();
            return;
        }
        self.review_ui
            .review_inline_editor_input
            .update(cx, |i, cx| i.set_value(content, window, cx));
        self.review_ui.review_inline_edit_open = true;
        cx.notify();
    }

    pub fn save_review_inline_edit(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.review.selected.clone() else {
            return;
        };
        let content = self
            .review_ui
            .review_inline_editor_input
            .read(cx)
            .value()
            .to_string();
        let ws = self.active_workspace_dir();
        let worker = self.runtime.spawn(async move {
            crate::review::save_review_file_content(&ws, &rel, &content).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.review_ui.review_inline_edit_open = false;
                        this.review_ui.review_action_notice = this
                            .tr("已保存行内文件编辑", "Saved inline review edit")
                            .into();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.review_ui.review_action_notice = format!("Save failed: {err:#}")
                    }
                    Err(err) => this.review_ui.review_action_notice = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_team_config_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let Some(cfg) = cnx_runtime::load_team_config(&ws) else {
            self.codex_eco.team_config_notice = self
                .tr(
                    "未找到 .codex-native/team.toml",
                    "No .codex-native/team.toml found in workspace",
                )
                .into();
            cx.notify();
            return;
        };
        if !cfg.recommended_model.trim().is_empty() {
            self.project_overrides.model = Some(cfg.recommended_model.clone());
        }
        if let Some(sb) = cfg.sandbox_mode {
            self.project_overrides.sandbox_mode = Some(sb);
        }
        if !cfg.worktree_setup_script.trim().is_empty() {
            let _ =
                cnx_runtime::worktree::write_worktree_setup_script(&ws, &cfg.worktree_setup_script);
        }
        for prefix in cfg.approval_allow_prefixes {
            let rule = cnx_runtime::ApprovalRule {
                id: format!("team-{}", prefix.replace(' ', "_")),
                tool: "bash".into(),
                pattern: prefix,
                action: cnx_runtime::ApprovalRuleAction::Allow,
                scope: cnx_runtime::ApprovalRuleScope::Project,
                enabled: true,
                source: cnx_runtime::ApprovalRuleSource::Local,
            };
            if !self
                .policy_hooks
                .project_approval_rules
                .iter()
                .any(|r| r.pattern == rule.pattern && r.tool == rule.tool)
            {
                self.policy_hooks.project_approval_rules.push(rule);
            }
        }
        let mut added_mcp = 0usize;
        for srv in cfg.mcp_servers {
            if !self.preferences.mcp_servers.iter().any(|m| m.id == srv.id) {
                self.preferences.mcp_servers.push(srv);
                added_mcp += 1;
            }
        }
        self.persist_active_session();
        self.codex_eco.team_config_notice =
            format!("Applied .codex-native/team.toml ({added_mcp} new MCP server(s))");
        cx.notify();
    }

    pub fn export_team_config_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let (_, setup_script) = cnx_runtime::worktree::read_worktree_setup_script(&ws);
        let cfg = cnx_runtime::TeamWorkspaceConfig {
            recommended_model: self.effective_model_id(),
            sandbox_mode: Some(
                self.project_overrides
                    .sandbox_mode
                    .unwrap_or(self.preferences.sandbox_mode),
            ),
            worktree_setup_script: setup_script,
            approval_allow_prefixes: self
                .policy_hooks
                .project_approval_rules
                .iter()
                .filter(|r| r.action == cnx_runtime::ApprovalRuleAction::Allow)
                .map(|r| r.pattern.clone())
                .collect(),
            mcp_servers: self.preferences.mcp_servers.clone(),
            skill_repos: self
                .skill_prompt
                .inputs
                .as_ref()
                .map(|sp| {
                    vec![sp
                        .github_skill_repo_input
                        .read(cx)
                        .value()
                        .trim()
                        .to_string()]
                })
                .unwrap_or_default(),
        };
        match cnx_runtime::save_team_config(&ws, &cfg) {
            Ok(path) => {
                self.codex_eco.team_config_notice =
                    format!("Exported sanitized team config -> {}", path.display());
            }
            Err(err) => {
                self.codex_eco.team_config_notice = format!("Export failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub fn search_github_skills_action(&mut self, cx: &mut Context<Self>) {
        if self.skill_prompt.github_skill_busy {
            return;
        }
        let Some(sp) = self.skill_prompt.inputs.as_ref() else {
            return;
        };
        let repo = sp
            .github_skill_repo_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if repo.is_empty() {
            return;
        }
        let proxy = self.preferences.proxy.clone();
        self.skill_prompt.github_skill_busy = true;
        self.skill_prompt.github_skill_notice = format!("Scanning {repo} for SKILL.md...");
        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::discover_github_repo_skills(&repo, &proxy).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.skill_prompt.github_skill_busy = false;
                match res {
                    Ok(Ok(list)) => {
                        this.skill_prompt.github_skill_notice =
                            format!("Found {} SKILL.md file(s)", list.len());
                        this.skill_prompt.github_skill_results = list;
                    }
                    Ok(Err(err)) => {
                        this.skill_prompt.github_skill_notice = format!(
                            "GitHub scan failed: {err:#}{}",
                            this.gh_proxy_recovery_hint()
                        );
                    }
                    Err(err) => {
                        this.skill_prompt.github_skill_notice = format!("Scan task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn install_github_skill_action(
        &mut self,
        entry: cnx_runtime::GitHubSkillEntry,
        cx: &mut Context<Self>,
    ) {
        let skills_root = self.active_workspace_dir().join(".codex").join("skills");
        let proxy = self.preferences.proxy.clone();
        self.skill_prompt.github_skill_busy = true;
        let name = entry.name.clone();
        let worker = self.runtime.spawn(async move {
            cnx_runtime::install_github_skill(&entry, &skills_root, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.skill_prompt.github_skill_busy = false;
                match res {
                    Ok(Ok(path)) => {
                        this.skill_prompt.github_skill_notice =
                            format!("Installed skill `{name}` -> {}", path.display());
                        this.rebuild_skill_registry();
                    }
                    Ok(Err(err)) => {
                        this.skill_prompt.github_skill_notice = format!("Install failed: {err:#}");
                    }
                    Err(err) => {
                        this.skill_prompt.github_skill_notice =
                            format!("Install task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn preview_cdp_interact_action(
        &mut self,
        action: cnx_runtime::CdpInteractionKind,
        cx: &mut Context<Self>,
    ) {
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
        let viewport = self.dev_preview.preview_viewport;
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        self.dev_preview.preview_cdp_busy = true;
        let worker = self.runtime.spawn(async move {
            cnx_runtime::interact_cdp_preview(&url, viewport, action, cdp_ep.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_preview.preview_cdp_busy = false;
                match res {
                    Ok(Ok(cap)) => {
                        this.dev_preview.preview_snapshot_image =
                            Self::decode_preview_image("cdp-live.png", cap.png_bytes.clone());
                        this.dev_preview.preview_snapshot_bytes = Some(cap.png_bytes);
                        this.dev_preview.preview_console_errors = cap.console_errors;
                        this.dev_preview.preview_failed_requests = cap.failed_requests;
                        this.dev_preview.dev_server_notice =
                            format!("Live: {} ({})", cap.page_title, cap.page_url);
                    }
                    Ok(Err(err)) => {
                        this.dev_preview.dev_server_notice =
                            format!("Live preview action failed: {err:#}");
                    }
                    Err(err) => {
                        this.dev_preview.dev_server_notice =
                            format!("Live preview task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn preview_send_typed_text(
        &mut self,
        submit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_dev_preview_inputs(window, cx);
        let Some(dev) = self.dev_preview.inputs.as_ref() else {
            return;
        };
        let text = dev.preview_type_input.read(cx).value().to_string();
        if text.is_empty() && !submit {
            return;
        }
        dev.preview_type_input
            .update(cx, |inp, cx| inp.clean(window, cx));
        self.preview_cdp_interact_action(
            cnx_runtime::CdpInteractionKind::TypeText { text, submit },
            cx,
        );
    }

    pub fn toggle_preview_live_auto_refresh(&mut self, cx: &mut Context<Self>) {
        self.dev_preview.preview_live_auto_refresh = !self.dev_preview.preview_live_auto_refresh;
        cx.notify();
    }

    pub fn create_worktree_with_local_changes_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let new_id = desktop_state::new_id();
        match cnx_runtime::worktree::create_worktree_with_local_changes(
            &self.workspace_dir,
            &new_id,
        ) {
            Ok(info) => {
                if self.is_workspace_trusted(&self.workspace_dir) {
                    let _ = cnx_runtime::worktree::run_worktree_setup_script(
                        &self.workspace_dir,
                        &info.path,
                    );
                }
                self.new_conversation(window, cx);
                self.session.worktree_path = Some(info.path.to_string_lossy().into_owned());
                self.session.worktree_branch = Some(info.branch.clone());
                self.session.base_branch = Some(info.base_branch);
                self.persist_active_session();
                self.refresh_worktrees_panel(cx);
                self.status_message = if self.language == Language::Chinese {
                    format!("已携带本地改动新建 Worktree：{}", info.branch)
                } else {
                    format!("Created worktree with local changes: {}", info.branch)
                };
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub fn handoff_active_session_to_worktree(
        &mut self,
        clean_local: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        if self.session.worktree_path.is_some() {
            self.status_message = self
                .tr(
                    "当前会话已绑定在独立 Worktree 中。",
                    "Active session is already running inside a worktree.",
                )
                .to_string();
            cx.notify();
            return;
        }
        let ws = self.workspace_dir.clone();
        let sid = self.session.id.clone();
        let trusted = self.is_workspace_trusted(&ws);
        self.ws_ops.worktree_loading = true;
        cx.notify();

        let worker = self.runtime.spawn_blocking(move || {
            let res =
                cnx_runtime::worktree::handoff_local_changes_to_worktree(&ws, &sid, clean_local)?;
            let setup_ran = if trusted {
                cnx_runtime::worktree::run_worktree_setup_script(&ws, &res.worktree.path)
                    .ok()
                    .flatten()
                    .is_some()
            } else {
                false
            };
            Ok::<_, anyhow::Error>((res, setup_ran))
        });

        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.worktree_loading = false;
                match result {
                    Ok(Ok((handoff, setup_ran))) => {
                        this.session.worktree_path =
                            Some(handoff.worktree.path.to_string_lossy().into_owned());
                        this.session.worktree_branch = Some(handoff.worktree.branch.clone());
                        this.session.base_branch = Some(handoff.worktree.base_branch.clone());
                        this.persist_active_session();
                        this.refresh_review(cx);
                        this.refresh_worktrees_panel(cx);
                        let stash_note = handoff
                            .backup_stash_ref
                            .as_deref()
                            .map(|r| format!(" (stash backup {r})"))
                            .unwrap_or_default();
                        let setup_note = if setup_ran {
                            this.tr(" [setup 完成]", " [setup ran]")
                        } else {
                            ""
                        };
                        this.status_message = if this.language == Language::Chinese {
                            format!(
                                "已将当前本地改动移交至 Worktree：{}{stash_note}{setup_note}",
                                handoff.worktree.branch
                            )
                        } else {
                            format!(
                                "Handed off local changes to worktree: {}{stash_note}{setup_note}",
                                handoff.worktree.branch
                            )
                        };
                    }
                    Ok(Err(err)) => {
                        this.run_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.run_error = Some(format!("Worktree handoff task aborted: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn rebase_worktree_panel_entry(
        &mut self,
        wt_path: PathBuf,
        base_branch: String,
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
            cnx_runtime::worktree::rebase_worktree_onto_base(&wt_path, &base)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.worktree_loading = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.ws_ops.wt_setup_notice = msg.clone();
                        this.status_message = msg;
                        this.refresh_worktrees_panel(cx);
                    }
                    Ok(Err(err)) => {
                        this.ws_ops.wt_setup_notice = err.to_string();
                    }
                    Err(err) => {
                        this.ws_ops.wt_setup_notice = err.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn merge_worktree_panel_entry(
        &mut self,
        wt_path: PathBuf,
        wt_branch: String,
        base_branch: String,
        strategy: cnx_runtime::worktree::WorktreeMergeStrategy,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace_dir.clone();
        match cnx_runtime::worktree::merge_worktree_to_base(
            &wt_path,
            &ws,
            &wt_branch,
            &base_branch,
            strategy,
            Some(&format!("merge: {wt_branch} -> {base_branch}")),
        ) {
            Ok(res) => {
                self.ws_ops.wt_setup_notice = res.summary.clone();
                self.status_message = res.summary;
                self.refresh_worktrees_panel(cx);
                self.refresh_review(cx);
            }
            Err(err) => {
                self.ws_ops.wt_setup_notice = err.to_string();
            }
        }
        cx.notify();
    }

    pub fn resolve_conflict_hunk_action(
        &mut self,
        rel_path: String,
        hunk_index: usize,
        choice: review::ConflictResolutionChoice,
        cx: &mut Context<Self>,
    ) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            crate::review::resolve_file_conflict_hunk(&ws, &rel_path, hunk_index, choice).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(remaining)) => {
                        this.review_ui.review_action_notice = if remaining == 0 {
                            this.tr("所有冲突块已解决并暂存", "All hunks resolved & staged")
                                .into()
                        } else {
                            format!("Resolved hunk; {remaining} conflict hunk(s) left")
                        };
                        this.refresh_review(cx);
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

    pub fn apply_review_diff_line(
        &mut self,
        hunk_idx: usize,
        line_idx: usize,
        cached: bool,
        reverse: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(file_path) = self.review.selected.clone() else {
            return;
        };
        let hunks = review::parse_unified_diff(&self.review.diff);
        let Some(hunk) = hunks.get(hunk_idx).cloned() else {
            return;
        };
        let (_, extras) = self.resolve_scoped_review_roots();
        self.run_review_git_op(
            move |ws| async move {
                let (repo, rel) = review::resolve_multi_repo_target(&ws, &extras, &file_path);
                let Some(patch) = review::build_line_patch(&rel, &hunk, &[line_idx], reverse)
                else {
                    return Ok(());
                };
                review::apply_hunk_patch(&repo, &patch, cached, reverse).await
            },
            cx,
        );
    }

    pub fn export_review_workspace_patch_action(
        &mut self,
        copy_only: bool,
        cx: &mut Context<Self>,
    ) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_scoped_review_repo_dir();
        let mode = self.review.mode;
        let custom_base = self.review_ui.review_custom_base_ref.clone();
        self.review_ui.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            let patch = review::export_workspace_patch(&ws, mode, custom_base.as_deref()).await?;
            if patch.trim().is_empty() {
                return anyhow::Ok((None, None));
            }
            if copy_only {
                return anyhow::Ok((Some(patch), None));
            }
            let file_name = format!("codex-review-{}.patch", desktop_state::now());
            let out_path = ws.join(&file_name);
            tokio::task::spawn_blocking(move || std::fs::write(&out_path, patch))
                .await
                .map_err(|err| anyhow::anyhow!("Export failed: {err}"))??;
            anyhow::Ok((None, Some(file_name)))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok((Some(patch), None))) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(patch));
                        this.review_ui.review_action_notice = this
                            .tr("已复制 .patch 到剪贴板", "Copied patch to clipboard")
                            .into();
                    }
                    Ok(Ok((None, Some(file_name)))) => {
                        this.review_ui.review_action_notice = format!("Exported {file_name}");
                    }
                    Ok(Ok((None, None))) => {
                        this.review_ui.review_action_notice = this
                            .tr("当前范围无差异可导出", "No diff in current scope")
                            .into();
                    }
                    Ok(Ok((Some(_), Some(_)))) => {}
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn apply_clipboard_patch_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            self.review_ui.review_action_notice =
                self.tr("剪贴板为空", "Clipboard is empty").into();
            cx.notify();
            return;
        };
        let Some(patch_text) = item.text() else {
            self.review_ui.review_action_notice = self
                .tr("剪贴板不含文本补丁", "Clipboard has no text patch")
                .into();
            cx.notify();
            return;
        };
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { review::apply_raw_patch(&ws, &patch_text).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_action_notice = msg;
                        this.refresh_review(cx);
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

    pub fn preview_mcp_resource_action(
        &mut self,
        server_id: String,
        uri: String,
        cx: &mut Context<Self>,
    ) {
        let mgr = self.mcp_manager.clone();
        let sid = server_id.clone();
        let sid_bg = sid.clone();
        let uri_arg = uri.clone();
        self.mcp_ui.mcp_inspector_server_id = Some(server_id);
        let worker = self
            .runtime
            .spawn(async move { mgr.read_resource(&sid_bg, &uri_arg).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(items)) => {
                        let body = items
                            .into_iter()
                            .filter_map(|c| c.text)
                            .collect::<Vec<_>>()
                            .join("\n---\n");
                        let clipped: String = body.chars().take(12_000).collect();
                        this.mcp_ui.mcp_resource_preview = Some((sid, uri, clipped));
                    }
                    Ok(Err(err)) => {
                        this.mcp_ui.mcp_resource_preview =
                            Some((sid, uri, format!("Resource read error: {err:#}")));
                    }
                    Err(err) => {
                        this.mcp_ui.mcp_resource_preview =
                            Some((sid, uri, format!("Resource task error: {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn respond_mcp_elicitation_action(
        &mut self,
        accept: bool,
        cancel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut pending) = self.overlay_ui.pending_mcp_elicitation.take() else {
            return;
        };
        self.ensure_mcp_ui_inputs(window, cx);
        let raw = self
            .mcp_ui
            .inputs
            .as_ref()
            .map(|m| {
                let val = m.mcp_elicitation_input.read(cx).value().trim().to_string();
                m.mcp_elicitation_input
                    .update(cx, |inp, cx| inp.clean(window, cx));
                val
            })
            .unwrap_or_default();
        let response = if accept {
            let content = serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .filter(|v| v.is_object())
                .unwrap_or_else(|| serde_json::json!({ "value": raw }));
            cnx_runtime::McpElicitationResponse::accept(content)
        } else if cancel {
            cnx_runtime::McpElicitationResponse::cancel()
        } else {
            cnx_runtime::McpElicitationResponse::decline()
        };
        if let Some(tx) = pending.responder.take() {
            let _ = tx.send(response);
        }
        cx.notify();
    }

    pub fn respond_mcp_sampling_action(&mut self, approve: bool, cx: &mut Context<Self>) {
        let Some(mut pending) = self.overlay_ui.pending_mcp_sampling.take() else {
            return;
        };
        let Some(responder) = pending.responder.take() else {
            cx.notify();
            return;
        };
        if !approve {
            let _ = responder.send(cnx_runtime::McpSamplingResponse {
                approved: false,
                model: String::new(),
                content: String::new(),
                stop_reason: None,
            });
            cx.notify();
            return;
        }
        let (mut model_cfg, extra_headers) = self.resolve_oneshot_model_config(None, 0.2);
        if let Some(max_tok) = pending.max_tokens {
            model_cfg.max_tokens = Some(max_tok.max(64));
        }
        let model_name = model_cfg.model.clone();
        let mut msgs = Vec::new();
        if let Some(sys) = pending
            .system_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            msgs.push(cnx_runtime::Message::system(sys));
        }
        for m in pending.messages {
            let role = m.role.to_ascii_lowercase();
            if role == "assistant" {
                msgs.push(cnx_runtime::Message::assistant(m.content));
            } else {
                msgs.push(cnx_runtime::Message::user(m.content));
            }
        }
        self.mcp_ui.mcp_notice = self
            .tr(
                "正在执行 MCP Sampling 生成...",
                "Running MCP sampling completion...",
            )
            .into();
        let srv_id = pending.server_id;
        let task = self.runtime.spawn(async move {
            let client = cnx_runtime::LlmClient::new().with_extra_headers(extra_headers);
            let (tx, _rx) = tokio::sync::mpsc::channel(16);
            client.stream_chat(&model_cfg, &msgs, None, tx).await
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let reply = match res {
                Ok(Ok(msg)) => cnx_runtime::McpSamplingResponse {
                    approved: true,
                    model: model_name,
                    content: msg.content,
                    stop_reason: Some("endTurn".into()),
                },
                _ => cnx_runtime::McpSamplingResponse {
                    approved: false,
                    model: model_name,
                    content: String::new(),
                    stop_reason: None,
                },
            };
            let ok = reply.approved;
            let _ = responder.send(reply);
            let _ = this.update(cx, |this, cx| {
                this.mcp_ui.mcp_notice = if ok {
                    format!("MCP Sampling completed for {srv_id}")
                } else {
                    format!("MCP Sampling failed for {srv_id}")
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn steer_subagent_node(
        &mut self,
        workflow_id: String,
        node_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let msg = self
            .aux_ui
            .subagent_steer_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if msg.is_empty() {
            return;
        }
        let ok = self
            .workflow_controls
            .steer_node(&workflow_id, &node_id, msg.clone());
        self.aux_ui
            .subagent_steer_input
            .update(cx, |inp, cx| inp.clean(window, cx));
        if ok {
            self.aux_ui.subagent_steer_target = None;
            self.status_message = format!("Steered {node_id}: {msg}");
        }
        cx.notify();
    }

    pub fn stop_subagent_node(
        &mut self,
        workflow_id: String,
        node_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.workflow_controls.stop_node(&workflow_id, &node_id) {
            self.status_message = format!("Stopped subagent {node_id}");
        }
        cx.notify();
    }

    pub fn revert_single_checkpoint_file_action(
        &mut self,
        turn_id: String,
        file_path: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let baseline = self
            .task_states
            .get(&self.session.id)
            .and_then(|s| s.rewind_records.get(&turn_id))
            .and_then(|r| r.files.iter().find(|f| f.path == file_path).cloned());
        let Some(base) = baseline else {
            return;
        };
        let rewind_root = self.active_workspace_dir();
        let single = cnx_runtime::rewind::TurnRewindRecord {
            turn_id: turn_id.clone(),
            files: vec![base],
            rewound: false,
        };
        match cnx_runtime::rewind::rewind_turn(&rewind_root, &single, false) {
            Ok(cnx_runtime::rewind::RewindOutcome::Restored { .. }) => {
                self.status_message = format!("Reverted {file_path}");
                self.refresh_review(cx);
            }
            Ok(cnx_runtime::rewind::RewindOutcome::Conflict { .. }) => {
                self.run_error = Some(format!("Cannot revert {file_path}: modified externally"));
            }
            Ok(cnx_runtime::rewind::RewindOutcome::Unrewoundable { reasons }) => {
                self.run_error = Some(reasons.join("; "));
            }
            Err(err) => self.run_error = Some(err.to_string()),
        }
        cx.notify();
    }

    pub fn submit_quick_ask_with_attachments(
        &mut self,
        prompt: String,
        skills: Vec<String>,
        files: Vec<String>,
        images: Vec<cnx_runtime::ImageAttachment>,
        cx: &mut Context<Self>,
    ) {
        if prompt.trim().is_empty() && images.is_empty() {
            return;
        }
        self.submit_prompt_with_attachments(prompt, skills, files, images, cx);
        cx.notify();
    }

    pub fn start_voice_ptt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.native_ui.voice_input.is_active() {
            return;
        }
        self.aux_ui.voice_prefix = Some(self.input_state.read(cx).value().to_string());
        if self.native_ui.voice_input.start().is_ok() {
            self.native_ui.voice_status = voice_input::VoiceStatus::Recording;
            self.status_message = self
                .tr(
                    "按住说话中 (Push-to-Talk)...",
                    "Recording (Push-to-Talk)...",
                )
                .into();
            self.poll_voice_events(window, cx);
        }
        cx.notify();
    }

    pub fn stop_voice_ptt(&mut self, cx: &mut Context<Self>) {
        if self.native_ui.voice_input.is_active() {
            self.native_ui.voice_status = voice_input::VoiceStatus::Transcribing;
            self.native_ui.voice_input.stop();
            cx.notify();
        }
    }

    pub fn save_web_search_settings(&mut self, cx: &mut Context<Self>) {
        self.preferences.web_search_config.searxng_url = self
            .aux_ui
            .web_search_searxng_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let brave = self
            .aux_ui
            .web_search_brave_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.preferences.web_search_config.brave_api_key = (!brave.is_empty()).then_some(brave);
        let tavily = self
            .aux_ui
            .web_search_tavily_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.preferences.web_search_config.tavily_api_key = (!tavily.is_empty()).then_some(tavily);
        self.schedule_save(cx);
        self.status_message = self
            .tr(
                "联网搜索后端设置已保存",
                "Web search backend settings saved",
            )
            .into();
        cx.notify();
    }

    pub fn start_timer(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.auto_state.timer = Some(cx.spawn_in(window, async move |this, cx| {
            let mut last_ide_mtime: Option<std::time::SystemTime> = None;
            let mut last_shared_dir_sig: u64 = 0;
            let mut prev_codex_cfg_fp: u64 = 0;
            let mut idle_secs: u64 = 0;
            let mut shared_elapsed: u64 = 0;
            let mut ws_probe_elapsed: u64 = 0;
            let mut cdp_elapsed: u64 = 0;
            loop {
                let step_secs = if idle_secs >= 10 { 3 } else { 1 };
                cx.background_executor()
                    .timer(Duration::from_secs(step_secs))
                    .await;
                shared_elapsed = shared_elapsed.saturating_add(step_secs);
                ws_probe_elapsed = ws_probe_elapsed.saturating_add(step_secs);
                cdp_elapsed = cdp_elapsed.saturating_add(step_secs);

                let snap = match this.read_with(cx, |this, _| {
                    if this.persistence.storage_read_failed {
                        return None;
                    }
                    let allow_auto_triggers = !this.preferences.automations_paused_all
                        && !desktop_state::is_in_quiet_hours(
                            desktop_state::current_local_hour(),
                            this.preferences.automation_quiet_hours,
                        );
                    let has_git_commit_auto = allow_auto_triggers
                        && this.auto_state.automations.iter().any(|j| {
                            j.enabled
                                && j.trigger_kind == desktop_state::AutomationTriggerKind::GitCommit
                        });
                    let has_file_watch_auto = allow_auto_triggers
                        && this.auto_state.automations.iter().any(|j| {
                            j.enabled
                                && j.trigger_kind == desktop_state::AutomationTriggerKind::FileWatch
                        });
                    let idle_for_watch = this.active_runs.is_empty();
                    let watch_preview = if !this.ws_ops.preview_edit_mode {
                        this.ws_ops.selected_preview_file.clone()
                    } else {
                        None
                    };
                    let now = desktop_state::now();
                    let cdp_active = this.dev_preview.preview_live_auto_refresh
                        && !this.dev_preview.preview_cdp_busy
                        && this.review_ui.review_visible
                        && this.overlay_ui.right_panel_tab == RightPanelTab::Preview;
                    let gist_push_due = this.preferences.gist_sync.enabled
                        && this.preferences.gist_sync.auto_sync
                        && !this.sync_remote.gist_sync_busy
                        && this
                            .sync_remote.gist_sync_dirty_at
                            .is_some_and(|t| now.saturating_sub(t) >= 5);
                    let user_idle_ready = idle_for_watch
                        && this.native_ui.last_user_activity_at.elapsed()
                            >= std::time::Duration::from_secs(180);
                    let scheduled_auto_due = allow_auto_triggers
                        && this.auto_state.automations.iter().any(|job| {
                            job.enabled
                                && job.next_run <= now
                                && (matches!(
                                    job.trigger_kind,
                                    desktop_state::AutomationTriggerKind::Schedule
                                        | desktop_state::AutomationTriggerKind::GitHubIssues
                                        | desktop_state::AutomationTriggerKind::GitHubPrComments
                                        | desktop_state::AutomationTriggerKind::GitHubCiFailed
                                ) || (user_idle_ready
                                    && job.trigger_kind
                                        == desktop_state::AutomationTriggerKind::IdleQueue))
                        });
                    let skill_rec_active = this.native_ui.live_skill_recorder.is_recording();
                    let has_fast_work = !idle_for_watch
                        || skill_rec_active
                        || cdp_active
                        || gist_push_due
                        || scheduled_auto_due
                        || this.sync_remote.gist_sync_dirty_at.is_some()
                        || has_git_commit_auto
                        || has_file_watch_auto;
                    Some((
                        this.active_workspace_dir(),
                        this.codex_eco.ide_context.as_ref().map(|c| c.updated_at).unwrap_or(0),
                        has_git_commit_auto,
                        has_file_watch_auto,
                        idle_for_watch,
                        watch_preview,
                        this.ws_index.last_workspace_fingerprint,
                        cdp_active,
                        gist_push_due,
                        scheduled_auto_due,
                        has_fast_work,
                        skill_rec_active,
                    ))
                }) {
                    Ok(Some(s)) => s,
                    Ok(None) => continue,
                    Err(_) => break,
                };
                let (
                    ws_poll,
                    prev_ide_ts,
                    has_git_commit_auto,
                    has_file_watch_auto,
                    idle_for_watch,
                    watch_preview,
                    prev_ws_fp,
                    cdp_active,
                    gist_push_due,
                    scheduled_auto_due,
                    has_fast_work,
                    skill_rec_active,
                ) = snap;
                let check_shared = shared_elapsed >= 3;
                if check_shared {
                    shared_elapsed = 0;
                }
                let check_live_watch = check_shared && idle_for_watch;
                let check_ws_probes =
                    ws_probe_elapsed >= 5 && (has_git_commit_auto || has_file_watch_auto);
                if check_ws_probes {
                    ws_probe_elapsed = 0;
                }
                let cdp_refresh_due = cdp_active && cdp_elapsed >= 2;
                if cdp_refresh_due || !cdp_active {
                    cdp_elapsed = 0;
                }
                let bg = cx
                    .background_executor()
                    .spawn(async move {
                        let ide_path = cnx_runtime::default_ide_context_path();
                        let cur_ide_mtime = std::fs::metadata(&ide_path)
                            .and_then(|m| m.modified())
                            .ok();
                        let ide_snap = if cur_ide_mtime.is_some()
                            && (cur_ide_mtime != last_ide_mtime || prev_ide_ts == 0)
                        {
                            cnx_runtime::read_ide_context_snapshot(&ide_path)
                        } else {
                            None
                        };

                        let mut shared_sig = last_shared_dir_sig;
                        let mut shared_sessions = Vec::new();
                        if check_shared {
                            let shared_dir = cnx_runtime::default_shared_sessions_dir();
                            let mut sig = 0u64;
                            if let Ok(rd) = fs::read_dir(&shared_dir) {
                                use std::hash::{Hash, Hasher};
                                for entry in rd.flatten() {
                                    let mut h = std::collections::hash_map::DefaultHasher::new();
                                    entry.file_name().hash(&mut h);
                                    if let Ok(meta) = entry.metadata() {
                                        meta.len().hash(&mut h);
                                        if let Ok(mt) = meta.modified() {
                                            mt.duration_since(std::time::UNIX_EPOCH)
                                                .unwrap_or_default()
                                                .as_nanos()
                                                .hash(&mut h);
                                        }
                                    }
                                    sig = sig.wrapping_add(
                                        h.finish().rotate_left(7) ^ 0x9e37_79b9_7f4a_7c15,
                                    );
                                }
                            }
                            if sig != last_shared_dir_sig {
                                shared_sig = sig;
                                if sig != 0 {
                                    shared_sessions =
                                        cnx_runtime::list_shared_sessions(&shared_dir);
                                }
                            }
                        }

                        let mut git_head = String::new();
                        let mut watch_fp = 0u64;
                        let live_ws_fp = if check_live_watch {
                            let preview_abs = watch_preview
                                .as_deref()
                                .map(|rel| ws_poll.join(rel));
                            crate::workspace_watch::compute_workspace_git_fingerprint(
                                &ws_poll,
                                preview_abs.as_deref(),
                            )
                        } else {
                            0
                        };
                        let live_codex_cfg_fp = if check_shared {
                            let codex_home = cnx_runtime::codex_config::default_codex_dir();
                            crate::workspace_watch::compute_codex_config_fingerprint(
                                &ws_poll,
                                codex_home.as_deref(),
                            )
                        } else {
                            0
                        };
                        if check_ws_probes {
                            if has_git_commit_auto {
                                let mut cmd = std::process::Command::new("git");
                                cmd.args(["rev-parse", "HEAD"]).current_dir(&ws_poll);
                                git_head = crate::file_browser::run_std_command_bounded(
                                    &mut cmd,
                                    "git rev-parse",
                                    Duration::from_secs(5),
                                    16 * 1024,
                                )
                                .ok()
                                .filter(|o| o.status.success())
                                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                                .unwrap_or_default();
                            }
                            if has_file_watch_auto {
                                if let Ok(rd) = fs::read_dir(&ws_poll) {
                                    for entry in rd.flatten().take(40) {
                                        if let Ok(meta) = entry.metadata() {
                                            if let Ok(mt) = meta.modified() {
                                                watch_fp = watch_fp.wrapping_add(
                                                    mt.duration_since(std::time::UNIX_EPOCH)
                                                        .unwrap_or_default()
                                                        .as_secs(),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        (
                            cur_ide_mtime,
                            ide_snap,
                            shared_sig,
                            shared_sessions,
                            git_head,
                            watch_fp,
                            live_ws_fp,
                            live_codex_cfg_fp,
                        )
                    })
                    .await;
                last_ide_mtime = bg.0;
                last_shared_dir_sig = bg.2;
                let (
                    _cur_ide_mtime,
                    ide_snap,
                    _shared_sig,
                    shared_sessions,
                    head_out,
                    fp,
                    live_ws_fp,
                    live_codex_cfg_fp,
                ) = bg;

                let live_ws_changed = live_ws_fp != 0 && live_ws_fp != prev_ws_fp;
                let codex_cfg_changed = if live_codex_cfg_fp != 0 && live_codex_cfg_fp != prev_codex_cfg_fp {
                    let changed_after_boot = prev_codex_cfg_fp != 0;
                    prev_codex_cfg_fp = live_codex_cfg_fp;
                    changed_after_boot
                } else {
                    false
                };
                let ws_probe_hit = check_ws_probes && (!head_out.is_empty() || fp != 0);
                let needs_update = ide_snap.is_some()
                    || skill_rec_active
                    || !shared_sessions.is_empty()
                    || live_ws_changed
                    || codex_cfg_changed
                    || cdp_refresh_due
                    || gist_push_due
                    || scheduled_auto_due
                    || ws_probe_hit;

                if needs_update || has_fast_work {
                    idle_secs = 0;
                } else {
                    idle_secs = idle_secs.saturating_add(step_secs);
                }
                if !needs_update {
                    continue;
                }

                if this
                    .update_in(cx, |this, _window, cx| {
                        if this.persistence.storage_read_failed {
                            return;
                        }
                        this.ingest_agent_scheduled_followups(cx);
                        if skill_rec_active {
                            cx.notify();
                        }
                        if let Some(snap) = ide_snap {
                            let prev_ts =
                                this.codex_eco.ide_context.as_ref().map(|c| c.updated_at).unwrap_or(0);
                            if snap.updated_at > prev_ts || this.codex_eco.ide_context.as_ref().is_none() {
                                if this.codex_eco.ide_context.is_none() {
                                    this.codex_eco.ide_context_attached = true;
                                }
                                this.codex_eco.ide_context = Some(snap);
                                this.notify_composer(cx);
                            }
                        }
                        for shared in shared_sessions {
                            if shared.id == this.session.id
                                && !this.is_executing
                                && shared.updated_at > this.session.updated_at
                            {
                                this.session.messages = shared.messages;
                                this.session.updated_at = shared.updated_at;
                                cx.notify();
                            } else if let Some(local) = this.session_history.get_mut(&shared.id) {
                                if !this.active_runs.contains_key(&shared.id)
                                    && shared.updated_at > local.updated_at
                                {
                                    local.messages = shared.messages;
                                    local.updated_at = shared.updated_at;
                                    cx.notify();
                                }
                            }
                        }
                        let now = desktop_state::now();
                        if cdp_refresh_due
                            && this.dev_preview.preview_live_auto_refresh
                            && !this.dev_preview.preview_cdp_busy
                            && this.review_ui.review_visible
                            && this.overlay_ui.right_panel_tab == RightPanelTab::Preview
                        {
                            this.capture_cdp_preview_action(cx);
                        }
                        if this.preferences.gist_sync.enabled
                            && this.preferences.gist_sync.auto_sync
                            && !this.sync_remote.gist_sync_busy
                            && this
                                .sync_remote.gist_sync_dirty_at
                                .is_some_and(|t| now.saturating_sub(t) >= 5)
                        {
                            this.sync_remote.gist_sync_dirty_at = None;
                            this.gist_sync_push_now(cx);
                        }
                        let ws = this.active_workspace_dir();
                        if codex_cfg_changed {
                            *this.caches.context_instructions_cache.borrow_mut() = None;
                            this.invalidate_subagent_profiles_cache();
                            this.invalidate_general_context_cache();
                            this.invalidate_workspace_trust_cache();
                            this.invalidate_workspace_hooks_cache();
                            this.invalidate_disk_skills_cache();
                            if this.preferences.codex_rules_enabled
                                && this.preferences.codex_auto_sync_enabled
                            {
                                cx.spawn(async move |this, cx| {
                                    let rules = cx
                                        .background_executor()
                                        .spawn(async move {
                                            cnx_runtime::load_default_codex_approval_rules()
                                        })
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        if this.preferences.codex_rules_enabled
                                            && this.preferences.codex_auto_sync_enabled
                                        {
                                            this.policy_hooks.codex_approval_rules = rules;
                                            cx.notify();
                                        }
                                    });
                                })
                                .detach();
                            } else {
                                this.policy_hooks.codex_approval_rules = Vec::new();
                            }
                            this.status_message = this
                                .tr(
                                    "已热重载工作区 AGENTS.md / .codex 配置",
                                    "Hot-reloaded workspace AGENTS.md / .codex config",
                                )
                                .into();
                            cx.notify();
                        }
                        if live_ws_fp != 0 && live_ws_fp != this.ws_index.last_workspace_fingerprint {
                            let had_prev_fp = this.ws_index.last_workspace_fingerprint != 0;
                            this.ws_index.last_workspace_fingerprint = live_ws_fp;
                            if had_prev_fp && this.active_runs.is_empty() {
                                if this.review_ui.review_visible {
                                    this.refresh_review(cx);
                                }
                                if this.review_ui.review_visible
                                    && this.overlay_ui.right_panel_tab == RightPanelTab::Files
                                    && !this.ws_ops.preview_edit_mode
                                {
                                    if let Some(rel) = this.ws_ops.selected_preview_file.clone() {
                                        this.open_file_preview_with_line(
                                            rel,
                                            this.ws_ops.preview_line_start,
                                            cx,
                                        );
                                    }
                                }
                            }
                        }
                        if check_ws_probes {
                            if has_git_commit_auto
                                && !head_out.is_empty()
                                && head_out != this.auto_state.automation_git_head
                            {
                                let had_prev = !this.auto_state.automation_git_head.is_empty();
                                this.auto_state.automation_git_head = head_out.clone();
                                if had_prev {
                                    let idxs: Vec<usize> = this
                                        .auto_state.automations
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, j)| {
                                            j.enabled
                                                && j.trigger_kind
                                                    == desktop_state::AutomationTriggerKind::GitCommit
                                        })
                                        .map(|(i, _)| i)
                                        .collect();
                                    for idx in idxs {
                                        this.auto_state.automations[idx].last_event_cursor = head_out.clone();
                                        this.trigger_automation_job_with_context(
                                            idx,
                                            Some(format!("New Git commit: {head_out}")),
                                            cx,
                                        );
                                    }
                                }
                            }
                            if has_file_watch_auto
                                && fp != 0
                                && fp != this.auto_state.automation_watch_fingerprint
                            {
                                let had_prev = this.auto_state.automation_watch_fingerprint != 0;
                                this.auto_state.automation_watch_fingerprint = fp;
                                if had_prev {
                                    let idxs: Vec<usize> = this
                                        .auto_state.automations
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, j)| {
                                            j.enabled
                                                && j.trigger_kind
                                                    == desktop_state::AutomationTriggerKind::FileWatch
                                        })
                                        .map(|(i, _)| i)
                                        .collect();
                                    for idx in idxs {
                                        this.trigger_automation_job_with_context(
                                            idx,
                                            Some("Workspace file modification detected".into()),
                                            cx,
                                        );
                                    }
                                }
                            }
                        }
                        let idle_queue_ready = this.active_runs.is_empty()
                            && this.native_ui.last_user_activity_at.elapsed()
                                >= std::time::Duration::from_secs(180);
                        if let Some(index) = this.auto_state.automations.iter().position(|job| {
                            job.enabled
                                && job.next_run <= now
                                && (matches!(
                                    job.trigger_kind,
                                    desktop_state::AutomationTriggerKind::Schedule
                                        | desktop_state::AutomationTriggerKind::GitHubIssues
                                        | desktop_state::AutomationTriggerKind::GitHubPrComments
                                        | desktop_state::AutomationTriggerKind::GitHubCiFailed
                                ) || (idle_queue_ready
                                    && job.trigger_kind
                                        == desktop_state::AutomationTriggerKind::IdleQueue))
                        }) {
                            let kind = this.auto_state.automations[index].trigger_kind;
                            if matches!(
                                kind,
                                desktop_state::AutomationTriggerKind::Schedule
                                    | desktop_state::AutomationTriggerKind::IdleQueue
                            ) {
                                this.trigger_automation_job(index, cx);
                            } else {
                                this.auto_state.automations[index].next_run =
                                    this.auto_state.automations[index].next_run_after(now);
                                let filter = this.auto_state.automations[index].trigger_filter.clone();
                                let cursor = this.auto_state.automations[index].last_event_cursor.clone();
                                let auto_id = this.auto_state.automations[index].id.clone();
                                let ws_poll = ws.clone();
                                let proxy = this.preferences.proxy.clone();
                                let worker = this.runtime.spawn_blocking(move || {
                                    github::poll_github_automation_event(
                                        &ws_poll, kind, &filter, &cursor, &proxy,
                                    )
                                });
                                cx.spawn(async move |this_weak, cx| {
                                    if let Ok(Ok(Some((new_cursor, ctx)))) = worker.await {
                                        let _ = this_weak.update(cx, |this, cx| {
                                            if let Some(pos) =
                                                this.auto_state.automations.iter().position(|j| j.id == auto_id)
                                            {
                                                this.auto_state.automations[pos].last_event_cursor =
                                                    new_cursor;
                                                this.trigger_automation_job_with_context(
                                                    pos,
                                                    Some(ctx),
                                                    cx,
                                                );
                                            }
                                        });
                                    }
                                })
                                .detach();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}
