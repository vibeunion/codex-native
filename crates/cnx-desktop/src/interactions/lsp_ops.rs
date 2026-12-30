use super::*;

/// Builds a user-facing notice describing which local language servers are
/// missing (or that no probe has run yet).
pub(crate) fn lsp_server_availability_notice(
    servers: &[cnx_runtime::lsp::LspServerStatus],
    is_zh: bool,
) -> Option<String> {
    if servers.is_empty() {
        return Some(if is_zh {
            "尚未检测本机语言服务器。点击「刷新 LSP」检查 rust-analyzer / typescript-language-server / pyright 或 pylsp / gopls / clangd；未安装时诊断结果为空。".into()
        } else {
            "No language servers checked yet. Click Check LSP to probe rust-analyzer / typescript-language-server / pyright or pylsp / gopls / clangd; diagnostics stay empty until one is installed.".into()
        });
    }
    let missing: Vec<String> = servers
        .iter()
        .filter(|s| !s.available)
        .map(|s| format!("{} ({})", s.language, s.command))
        .collect();
    if missing.is_empty() {
        return None;
    }
    let available = servers.iter().filter(|s| s.available).count();
    if is_zh {
        if available == 0 {
            Some(format!(
                "未检测到任何本机语言服务器：{}。安装后重新点击「刷新 LSP」即可启用诊断。",
                missing.join(", ")
            ))
        } else {
            Some(format!(
                "部分语言服务器未安装：{}。其余语言诊断可用。",
                missing.join(", ")
            ))
        }
    } else if available == 0 {
        Some(format!(
            "No local language servers found: {}. Install one and click Check LSP to enable diagnostics.",
            missing.join(", ")
        ))
    } else {
        Some(format!(
            "Missing language servers: {}. Diagnostics for other languages remain available.",
            missing.join(", ")
        ))
    }
}

impl PiDesktopApp {
    pub(crate) fn lsp_availability_notice(&self) -> Option<String> {
        lsp_server_availability_notice(&self.ws_ops.lsp_servers, self.language == Language::Chinese)
    }

    pub fn refresh_lsp_diagnostics_action(&mut self, cx: &mut Context<Self>) {
        if self.ws_ops.lsp_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let mgr = self
            .ws_ops
            .lsp_manager
            .clone()
            .filter(|m| m.workspace_dir() == ws.as_path())
            .unwrap_or_else(|| {
                let m = Arc::new(cnx_runtime::lsp::LspManager::new(ws.clone()));
                self.ws_ops.lsp_manager = Some(Arc::clone(&m));
                m
            });
        let target_file = self.review.selected.clone();
        self.ws_ops.lsp_loading = true;
        cx.notify();
        let task = self.runtime.spawn(async move {
            let servers = mgr.available_servers();
            let diags = mgr
                .diagnostics(target_file.as_deref())
                .await
                .unwrap_or_default();
            let lsp_syms = mgr.workspace_symbols("").await.unwrap_or_default();
            (servers, diags, lsp_syms)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((servers, diags, lsp_syms)) = res {
                    this.ws_ops.lsp_servers = servers;
                    this.ws_ops.lsp_diagnostics = diags;
                    if !lsp_syms.is_empty() {
                        let prev = std::mem::take(&mut this.ws_index.workspace_symbols);
                        this.ws_index.workspace_symbols =
                            workbench::mentions::merge_lsp_symbols(prev, &lsp_syms, "");
                    }
                }
                this.ws_ops.lsp_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn jump_to_lsp_diagnostic_action(
        &mut self,
        file: String,
        line: u32,
        cx: &mut Context<Self>,
    ) {
        self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
        self.review_ui.review_visible = true;
        self.review.selected = Some(file.clone());
        self.review_ui.review_highlight_line = Some((file, line.max(1) as usize));
        self.refresh_review(cx);
        cx.notify();
    }

    pub fn apply_swarm_node_worktree_action(
        &mut self,
        worktree_path: String,
        cx: &mut Context<Self>,
    ) {
        let main_ws = self.active_workspace_dir();
        let wt = PathBuf::from(worktree_path);
        self.run_error = None;
        let task = self
            .runtime
            .spawn(async move { cnx_runtime::apply_swarm_worktree_patch(&main_ws, &wt).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        this.review_ui.review_visible = true;
                        this.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                        this.ws_ops.worktree_notice = msg;
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => {
                        this.run_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.run_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn remove_swarm_node_worktree_action(
        &mut self,
        worktree_path: String,
        branch_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let main_ws = self.active_workspace_dir();
        let wt = PathBuf::from(worktree_path);
        let task = self.runtime.spawn(async move {
            cnx_runtime::cleanup_swarm_worktree(&main_ws, &wt, branch_name.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.ws_ops.worktree_notice = this
                            .tr(
                                "已清理子智能体 Worktree",
                                "Cleaned up swarm worker worktree",
                            )
                            .into();
                    }
                    Ok(Err(err)) => {
                        this.run_error = Some(err.to_string());
                    }
                    Err(err) => {
                        this.run_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_context_xray_action(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.context_xray_open = !self.aux_ui.context_xray_open;
        self.notify_composer(cx);
    }

    pub fn toggle_instruction_label_action(&mut self, label: String, cx: &mut Context<Self>) {
        if !self
            .aux_ui
            .disabled_instruction_labels
            .insert(label.clone())
        {
            self.aux_ui.disabled_instruction_labels.remove(&label);
        }
        self.notify_composer(cx);
    }

    pub fn toggle_context_skills_action(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.context_include_skills = !self.aux_ui.context_include_skills;
        self.notify_composer(cx);
    }

    pub fn toggle_context_memories_action(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.context_include_memories = !self.aux_ui.context_include_memories;
        self.notify_composer(cx);
    }

    pub fn toggle_context_docs_action(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.context_include_docs = !self.aux_ui.context_include_docs;
        *self.caches.context_xray_cache.borrow_mut() = None;
        self.notify_composer(cx);
    }

    pub(crate) fn prune_session_tool_outputs_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let (pruned, chars_freed) = cnx_runtime::compact::prune_large_tool_outputs_in_place(
            &mut self.session.messages,
            6,
            1200,
        );
        if pruned > 0 {
            *self.caches.context_usage_cache.borrow_mut() = None;
            *self.caches.context_xray_cache.borrow_mut() = None;
            self.persist_active_session();
            let approx_tok = chars_freed / 4;
            self.status_message = if self.language == Language::Chinese {
                format!("已折叠 {pruned} 条旧工具输出（释放约 {approx_tok} tokens）")
            } else {
                format!("Pruned {pruned} old tool outputs (~{approx_tok} tokens freed)")
            };
        } else {
            self.status_message = self
                .tr(
                    "当前没有可折叠的超长旧工具输出。",
                    "No oversized old tool outputs to prune.",
                )
                .into();
        }
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn compute_context_xray_breakdown(
        &self,
        cx: &mut Context<Self>,
    ) -> cnx_runtime::PromptContextBreakdown {
        use std::hash::{Hash, Hasher};
        let ws = self.active_workspace_dir();
        let mut active_paths: Vec<PathBuf> = self
            .active_draft_files()
            .iter()
            .map(|f| ws.join(f))
            .collect();
        if let Some(ide_file) = self
            .codex_eco
            .ide_context
            .as_ref()
            .and_then(|c| c.active_file.as_deref())
        {
            active_paths.push(PathBuf::from(ide_file));
        }
        let paths_sig = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            ws.hash(&mut h);
            for p in &active_paths {
                p.hash(&mut h);
            }
            h.finish()
        };

        let instrs = {
            let now = std::time::Instant::now();
            let mut cache = self.caches.context_instructions_cache.borrow_mut();
            let fresh = cache.as_ref().is_some_and(|(cws, csig, ts, _)| {
                cws == &ws
                    && *csig == paths_sig
                    && now.duration_since(*ts) < std::time::Duration::from_secs(10)
            });
            if fresh {
                cache.as_ref().unwrap().3.clone()
            } else {
                let placeholder = cache
                    .as_ref()
                    .filter(|(cws, _, _, _)| cws == &ws)
                    .map(|(_, _, _, list)| list.clone())
                    .unwrap_or_default();
                *cache = Some((ws.clone(), paths_sig, now, placeholder.clone()));
                drop(cache);
                let ws_bg = ws.clone();
                let ws_done = ws.clone();
                let active_bg = active_paths.clone();
                cx.spawn(async move |this, cx| {
                    let loaded = cx
                        .background_executor()
                        .spawn(async move {
                            cnx_runtime::discover_instructions_for_paths(
                                &ws_bg,
                                cnx_runtime::workspace_context::user_home_dir().as_deref(),
                                &active_bg,
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        let changed = {
                            let cache = this.caches.context_instructions_cache.borrow();
                            cache.as_ref().is_none_or(|(cws, csig, _, prev)| {
                                cws != &ws_done
                                    || *csig != paths_sig
                                    || prev.len() != loaded.len()
                                    || prev.iter().zip(loaded.iter()).any(|(a, b)| {
                                        a.label != b.label
                                            || a.estimated_tokens != b.estimated_tokens
                                    })
                            })
                        };
                        *this.caches.context_instructions_cache.borrow_mut() =
                            Some((ws_done, paths_sig, std::time::Instant::now(), loaded));
                        *this.caches.context_xray_cache.borrow_mut() = None;
                        if changed {
                            this.notify_composer(cx);
                        }
                    });
                })
                .detach();
                placeholder
            }
        };

        let xray_sig = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            paths_sig.hash(&mut h);
            instrs.len().hash(&mut h);
            for ins in &instrs {
                ins.label.hash(&mut h);
                ins.estimated_tokens.hash(&mut h);
            }
            let mut disabled_acc = 0u64;
            for lbl in &self.aux_ui.disabled_instruction_labels {
                let mut lh = std::collections::hash_map::DefaultHasher::new();
                lbl.hash(&mut lh);
                disabled_acc =
                    disabled_acc.wrapping_add(lh.finish().rotate_left(9) ^ 0x517cc1b727220a95);
            }
            disabled_acc.hash(&mut h);
            self.session.id.hash(&mut h);
            self.session.messages.len().hash(&mut h);
            if let Some(last) = self.session.messages.last() {
                last.id.hash(&mut h);
                last.content.len().hash(&mut h);
            }
            self.aux_ui.context_include_skills.hash(&mut h);
            self.agent.skills.skills().len().hash(&mut h);
            self.agent.disabled_skills.len().hash(&mut h);
            self.preferences.use_local_memories.hash(&mut h);
            self.aux_ui.context_include_memories.hash(&mut h);
            self.sync_remote.local_memories.len().hash(&mut h);
            self.aux_ui.context_include_docs.hash(&mut h);
            self.sync_remote.cached_docs.len().hash(&mut h);
            for d in &self.sync_remote.cached_docs {
                d.slug.hash(&mut h);
                d.chunk_count.hash(&mut h);
            }
            self.codex_eco.ide_context_attached.hash(&mut h);
            self.codex_eco
                .ide_context
                .as_ref()
                .map(|c| c.updated_at)
                .hash(&mut h);
            self.agent.tools.iter_tools().len().hash(&mut h);
            self.preferences.mcp_deferred_loading.hash(&mut h);
            h.finish()
        };

        if let Some((csig, cached)) = self.caches.context_xray_cache.borrow().as_ref() {
            if *csig == xray_sig {
                return cached.clone();
            }
        }

        let skills_tokens = if self.aux_ui.context_include_skills {
            cnx_runtime::estimate_tokens(
                &self
                    .agent
                    .skills
                    .build_system_prompt_appendix_filtered(&self.agent.disabled_skills),
            )
        } else {
            0
        };
        let memories_tokens =
            if self.preferences.use_local_memories && self.aux_ui.context_include_memories {
                let ws_key = ws.display().to_string();
                cnx_runtime::estimate_tokens(&cnx_runtime::format_memories_appendix(
                    &self.sync_remote.local_memories,
                    &ws_key,
                    4000,
                ))
            } else {
                0
            };
        let knowledge_tokens = if self.aux_ui.context_include_docs {
            cnx_runtime::format_knowledge_catalog_appendix(&self.sync_remote.cached_docs, 700)
                .map(|s| cnx_runtime::estimate_tokens(&s))
                .unwrap_or(0)
        } else {
            0
        };
        let ide_tokens = if self.codex_eco.ide_context_attached {
            self.codex_eco
                .ide_context
                .as_ref()
                .and_then(|ctx| cnx_runtime::format_ide_context_prompt(ctx, &ws))
                .map(|s| cnx_runtime::estimate_tokens(&s))
                .unwrap_or(0)
        } else {
            0
        };
        let mut builtin_tools_tokens = 0usize;
        let mut raw_mcp_tokens = 0usize;
        for tool in self.agent.tools.iter_tools() {
            let schema_tok = cnx_runtime::estimate_tokens(&tool.parameters_schema().to_string())
                .saturating_add(cnx_runtime::estimate_tokens(tool.description()))
                .saturating_add(8);
            let tname = tool.name();
            if tname.starts_with("mcp__") || tname.starts_with("mcp_") {
                raw_mcp_tokens = raw_mcp_tokens.saturating_add(schema_tok);
            } else {
                builtin_tools_tokens = builtin_tools_tokens.saturating_add(schema_tok);
            }
        }
        let deferred_preview = self.mcp_manager.deferred_stats_preview(
            self.preferences
                .mcp_deferred_loading
                .then_some(cnx_runtime::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD),
        );
        let mcp_tokens = raw_mcp_tokens.saturating_sub(deferred_preview.estimated_tokens_saved);
        let history_tokens: usize = self
            .session
            .messages
            .iter()
            .map(|m| cnx_runtime::estimate_tokens(&m.content))
            .sum();
        let breakdown = cnx_runtime::build_prompt_context_breakdown_full(
            350,
            &instrs,
            &self.aux_ui.disabled_instruction_labels,
            skills_tokens,
            memories_tokens,
            knowledge_tokens,
            ide_tokens,
            builtin_tools_tokens,
            mcp_tokens,
            history_tokens,
        );
        *self.caches.context_xray_cache.borrow_mut() = Some((xray_sig, breakdown.clone()));
        breakdown
    }

    pub fn ensure_native_helper_poller(&mut self, cx: &mut Context<Self>) {
        if self.native_ui.native_helper_poller.is_some() {
            return;
        }
        let bc = Arc::clone(&self.native_ui.browser_canvas);
        let tray = Arc::clone(&self.native_ui.native_tray);
        if !bc.is_open() && !tray.is_running() {
            return;
        }
        self.native_ui.native_helper_poller = Some(cx.spawn(async move |this, cx| {
            let mut last_tray_seq = u64::MAX;
            let mut idle_ticks = 0u8;
            let mut live_frame_tick = 0u8;
            loop {
                let poll_ms = if bc.is_open() || idle_ticks < 20 {
                    220
                } else {
                    1000
                };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(poll_ms))
                    .await;
                let tray_seq = tray.event_seq();
                let alive_bg = bc.is_open() || tray.is_running();
                if alive_bg && !bc.is_open() && tray_seq == last_tray_seq {
                    idle_ticks = idle_ticks.saturating_add(1);
                    continue;
                }
                idle_ticks = 0;
                last_tray_seq = tray_seq;
                let keep = this
                    .update_in(cx, |this, window, cx| {
                        let bc_events = this.native_ui.browser_canvas.drain_events();
                        let tray_events = this.native_ui.native_tray.drain_events();
                        let mut changed = false;
                        for ev in bc_events {
                            changed = true;
                            match ev {
                                crate::cdp_canvas::BrowserCanvasEvent::ElementPicked {
                                    selector,
                                    tag,
                                    text,
                                    x_pct,
                                    y_pct,
                                    source_location,
                                } => {
                                    let ws_dir = this.active_workspace_dir();
                                    let resolved_src =
                                        crate::cdp_canvas::resolve_dom_element_to_workspace_source(
                                            &ws_dir,
                                            &selector,
                                            &tag,
                                            &text,
                                            source_location.as_deref(),
                                        );
                                    let src_suffix = if let Some((ref rel_file, line_no)) = resolved_src {
                                        let entry = this
                                            .draft_state
                                            .draft_files
                                            .entry(this.session.id.clone())
                                            .or_default();
                                        if !entry.contains(rel_file) {
                                            entry.push(rel_file.clone());
                                        }
                                        format!(" @{rel_file}:{line_no}")
                                    } else {
                                        String::new()
                                    };
                                    let existing = this.input_state.read(cx).value().to_string();
                                    let trimmed_text = text.trim();
                                    let coord = format!("{x_pct:.0}%,{y_pct:.0}%");
                                    let line = if trimmed_text.is_empty() {
                                        format!(
                                            "[Browser Canvas Element `{selector}` <{tag}> ({coord}){src_suffix}]"
                                        )
                                    } else {
                                        format!(
                                            "[Browser Canvas Element `{selector}` <{tag}> ({coord}){src_suffix}] {trimmed_text}"
                                        )
                                    };
                                    let composed = if existing.trim().is_empty() {
                                        line
                                    } else {
                                        format!("{}\n{}", existing.trim_end(), line)
                                    };
                                    this.draft_state
                                        .drafts
                                        .insert(this.session.id.clone(), composed.clone());
                                    this.input_state.update(cx, |inp, cx| {
                                        inp.replace_all(composed.clone(), window, cx);
                                        let end = composed.len();
                                        inp.set_selected_range(end..end, cx);
                                    });
                                    this.sync_remote.browser_cdp_notice = if this.language
                                        == Language::Chinese
                                    {
                                        format!("已添加页面元素批注：`{selector}`")
                                    } else {
                                        format!("Added page annotation for `{selector}`")
                                    };
                                    this.focus_composer(window, cx);
                                }
                                crate::cdp_canvas::BrowserCanvasEvent::ConsoleError { message } => {
                                    this.sync_remote.browser_cdp_notice =
                                        format!("Console Error: {message}");
                                    if !this
                                        .dev_preview
                                        .preview_console_errors
                                        .iter()
                                        .any(|e| e == &message)
                                    {
                                        if this.dev_preview.preview_console_errors.len() >= 20 {
                                            this.dev_preview.preview_console_errors.remove(0);
                                        }
                                        this.dev_preview.preview_console_errors.push(message);
                                    }
                                    this.notify_review(cx);
                                }
                                crate::cdp_canvas::BrowserCanvasEvent::NetworkError {
                                    method,
                                    url,
                                    status,
                                } => {
                                    let entry = format!("HTTP {status} ({method}): {url}");
                                    this.sync_remote.browser_cdp_notice = entry.clone();
                                    if !this
                                        .dev_preview
                                        .preview_failed_requests
                                        .iter()
                                        .any(|e| e == &entry)
                                    {
                                        if this.dev_preview.preview_failed_requests.len() >= 20 {
                                            this.dev_preview.preview_failed_requests.remove(0);
                                        }
                                        this.dev_preview.preview_failed_requests.push(entry);
                                    }
                                    this.notify_review(cx);
                                }
                                crate::cdp_canvas::BrowserCanvasEvent::Navigated { url } => {
                                    if let Some(dev) = this.dev_preview.inputs.as_ref() {
                                        dev.preview_url_input
                                            .update(cx, |inp, cx| inp.set_value(url, window, cx));
                                    }
                                }
                                crate::cdp_canvas::BrowserCanvasEvent::TakeoverChanged {
                                    active,
                                } => {
                                    if active {
                                        this.overlay_ui.preview_mode =
                                            PreviewInteractionMode::Interact;
                                    }
                                    this.notify_review(cx);
                                }
                                crate::cdp_canvas::BrowserCanvasEvent::Closed => {}
                            }
                        }
                        for ev in tray_events {
                            changed = true;
                            match ev {
                                crate::native_tray::TrayMenuEvent::ShowMainWindow => {
                                    crate::window_geometry::restore_and_activate_native_window(
                                        window,
                                    );
                                    this.on_host_window_geometry_changed(true, window, cx);
                                }
                                crate::native_tray::TrayMenuEvent::OpenQuickAsk => {
                                    let app_weak = cx.entity().downgrade();
                                    let lang = this.language;
                                    crate::popout_window::open_quick_ask_window(app_weak, lang, cx);
                                }
                                crate::native_tray::TrayMenuEvent::OpenApprovals => {
                                    crate::window_geometry::restore_and_activate_native_window(
                                        window,
                                    );
                                    this.on_host_window_geometry_changed(true, window, cx);
                                }
                                crate::native_tray::TrayMenuEvent::ToggleVoice => {
                                    crate::window_geometry::restore_and_activate_native_window(
                                        window,
                                    );
                                    this.on_host_window_geometry_changed(true, window, cx);
                                    this.toggle_voice_input(window, cx);
                                }
                                crate::native_tray::TrayMenuEvent::Quit => {
                                    cx.quit();
                                }
                            }
                        }
                        if this.native_ui.browser_canvas.is_open()
                            && this.native_ui.browser_canvas.is_live_stream_active()
                            && !this.dev_preview.preview_cdp_busy
                            && this.review_ui.review_visible
                            && this.overlay_ui.right_panel_tab == RightPanelTab::Preview
                        {
                            live_frame_tick = live_frame_tick.wrapping_add(1);
                            if live_frame_tick.is_multiple_of(2) {
                                this.capture_cdp_preview_silent_action(cx);
                            }
                        }
                        if changed {
                            cx.notify();
                        }
                        let alive = this.native_ui.browser_canvas.is_open()
                            || this.native_ui.native_tray.is_running();
                        if !alive {
                            this.native_ui.native_helper_poller = None;
                        }
                        alive
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    pub fn force_close_browser_canvas_action(&mut self, cx: &mut Context<Self>) {
        self.aux_ui.browser_dirty_nav_confirm = None;
        self.native_ui.browser_canvas.close();
        self.dev_preview.preview_live_auto_refresh = false;
        self.runtime.spawn(async move {
            cnx_runtime::close_live_cdp_preview().await;
        });
        self.sync_remote.browser_cdp_notice = self
            .tr(
                "已关闭纯 GPUI 浏览器画布",
                "Closed Pure-GPUI Browser Canvas",
            )
            .into();
        cx.notify();
    }

    pub fn toggle_browser_canvas_action(&mut self, cx: &mut Context<Self>) {
        if self.native_ui.browser_canvas.is_open() {
            let check_worker = self
                .runtime
                .spawn(async move { cnx_runtime::check_live_cdp_preview_unsaved_changes().await });
            cx.spawn(async move |this, cx| {
                let dirty = check_worker.await.unwrap_or(false);
                let _ = this.update(cx, |this, cx| {
                    if dirty {
                        this.aux_ui.browser_dirty_nav_confirm = Some("__CLOSE__".to_string());
                        cx.notify();
                    } else {
                        this.force_close_browser_canvas_action(cx);
                    }
                });
            })
            .detach();
            return;
        }
        let raw_url = self
            .dev_preview
            .inputs
            .as_ref()
            .map(|d| d.preview_url_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let url = if raw_url.is_empty() {
            self.dev_preview
                .dev_server
                .snapshot()
                .detected_url
                .unwrap_or_else(|| format!("{}://127.0.0.1:3000", "http"))
        } else {
            raw_url
        };
        let annotate = self.overlay_ui.preview_mode == PreviewInteractionMode::Annotate;
        let bc = self.native_ui.browser_canvas.clone();
        self.sync_remote.browser_cdp_notice = self
            .tr(
                "正在连接纯 GPUI CDP 浏览器画布...",
                "Connecting Pure-GPUI CDP Browser Canvas...",
            )
            .into();
        let task = self
            .runtime
            .spawn_blocking(move || bc.open_or_navigate(&url, annotate));
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => {
                        this.dev_preview.preview_live_auto_refresh = true;
                        this.dev_preview.preview_canvas_expanded = true;
                        this.sync_remote.browser_cdp_notice = this
                            .tr(
                                "纯 GPUI 浏览器画布实时流已就绪",
                                "Pure-GPUI Live Browser Canvas ready",
                            )
                            .into();
                        this.ensure_native_helper_poller(cx);
                        this.capture_cdp_preview_action(cx);
                    }
                    Ok(Err(err)) => this.sync_remote.browser_cdp_notice = err.to_string(),
                    Err(err) => this.sync_remote.browser_cdp_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// `Cmd/Ctrl + Shift + B` cycle: Open Split Preview -> Expand Browser Canvas -> Collapse Panel.
    pub fn toggle_browser_preview_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_dev_preview_inputs(window, cx);
        if self.review_ui.review_visible
            && self.overlay_ui.right_panel_tab == RightPanelTab::Preview
        {
            if !self.dev_preview.preview_canvas_expanded {
                self.dev_preview.preview_canvas_expanded = true;
                if !self.native_ui.browser_canvas.is_open() {
                    self.toggle_browser_canvas_action(cx);
                    return;
                }
            } else {
                self.review_ui.review_visible = false;
            }
            cx.notify();
            return;
        }
        self.review_ui.review_visible = true;
        self.overlay_ui.right_panel_tab = RightPanelTab::Preview;
        if !self.native_ui.browser_canvas.is_open()
            && self.dev_preview.preview_snapshot_image.is_none()
        {
            self.toggle_browser_canvas_action(cx);
        } else {
            self.refresh_live_cdp_tabs_action(cx);
            cx.notify();
        }
    }

    pub fn refresh_live_cdp_tabs_action(&mut self, cx: &mut Context<Self>) {
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        let worker = self
            .runtime
            .spawn(async move { cnx_runtime::list_live_cdp_tabs(cdp_ep.as_deref()).await });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(tabs)) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    this.dev_preview.preview_tabs = tabs;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn new_live_cdp_tab_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_dev_preview_inputs(window, cx);
        let raw_url = self.current_preview_target_url(cx);
        let target_url = if raw_url.trim().is_empty() {
            "about:blank".to_string()
        } else {
            raw_url
        };
        let viewport = self.dev_preview.preview_viewport;
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        let worker = self.runtime.spawn(async move {
            cnx_runtime::new_live_cdp_tab(&target_url, viewport, cdp_ep.as_deref()).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(Ok((tabs, frame))) => {
                        this.dev_preview.preview_tabs = tabs;
                        if !frame.page_url.is_empty() && frame.page_url != "about:blank" {
                            if let Some(ref dp) = this.dev_preview.inputs {
                                let u = frame.page_url.clone();
                                dp.preview_url_input
                                    .update(cx, |inp, cx| inp.set_value(u, window, cx));
                            }
                        }
                        this.dev_preview.preview_snapshot_image =
                            Self::decode_preview_image("cdp-new-tab.png", frame.png_bytes.clone());
                        this.dev_preview.preview_snapshot_bytes = Some(frame.png_bytes);
                    }
                    Ok(Err(err)) => {
                        this.dev_preview.dev_server_notice = format!("New tab failed: {err:#}");
                    }
                    Err(err) => {
                        this.dev_preview.dev_server_notice = format!("New tab error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn activate_live_cdp_tab_action(
        &mut self,
        tab_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_dev_preview_inputs(window, cx);
        let viewport = self.dev_preview.preview_viewport;
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        let worker = self.runtime.spawn(async move {
            cnx_runtime::activate_live_cdp_tab(&tab_id, viewport, cdp_ep.as_deref()).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(Ok((tabs, frame))) => {
                        this.dev_preview.preview_tabs = tabs;
                        if !frame.page_url.is_empty() {
                            if let Some(ref dp) = this.dev_preview.inputs {
                                let u = frame.page_url.clone();
                                dp.preview_url_input
                                    .update(cx, |inp, cx| inp.set_value(u, window, cx));
                            }
                        }
                        this.dev_preview.preview_snapshot_image = Self::decode_preview_image(
                            "cdp-active-tab.png",
                            frame.png_bytes.clone(),
                        );
                        this.dev_preview.preview_snapshot_bytes = Some(frame.png_bytes);
                    }
                    Ok(Err(err)) => {
                        this.dev_preview.dev_server_notice =
                            format!("Activate tab failed: {err:#}");
                    }
                    Err(err) => {
                        this.dev_preview.dev_server_notice = format!("Activate tab error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_live_cdp_tab_action(
        &mut self,
        tab_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_dev_preview_inputs(window, cx);
        let viewport = self.dev_preview.preview_viewport;
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        let worker = self.runtime.spawn(async move {
            cnx_runtime::close_live_cdp_tab(&tab_id, viewport, cdp_ep.as_deref()).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Ok((tabs, frame_opt))) = res {
                    if let Some(active) = tabs.iter().find(|t| t.active) {
                        if !active.url.is_empty() {
                            if let Some(ref dp) = this.dev_preview.inputs {
                                let u = active.url.clone();
                                dp.preview_url_input
                                    .update(cx, |inp, cx| inp.set_value(u, window, cx));
                            }
                        }
                    }
                    this.dev_preview.preview_tabs = tabs;
                    if let Some(frame) = frame_opt {
                        this.dev_preview.preview_snapshot_image = Self::decode_preview_image(
                            "cdp-closed-tab.png",
                            frame.png_bytes.clone(),
                        );
                        this.dev_preview.preview_snapshot_bytes = Some(frame.png_bytes);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_live_cdp_style_adjust_action(&mut self, cx: &mut Context<Self>) {
        let Some(selector) = self
            .dev_preview
            .preview_last_dom_hit
            .as_ref()
            .map(|h| h.selector.trim().to_string())
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let Some(ref dp) = self.dev_preview.inputs else {
            return;
        };
        let opt_val = |inp: &Entity<InputState>| -> Option<String> {
            let v = inp.read(cx).value().trim().to_string();
            (!v.is_empty()).then_some(v)
        };
        let patch = cnx_runtime::CdpStyleAdjustPatch {
            selector,
            text_override: opt_val(&dp.style_text_input),
            font_size: opt_val(&dp.style_font_input),
            color: opt_val(&dp.style_color_input),
            background_color: opt_val(&dp.style_bg_input),
            padding: opt_val(&dp.style_padding_input),
            border_radius: None,
        };
        let summary = patch.to_annotation_summary();
        if summary.is_empty() {
            return;
        }
        let viewport = self.dev_preview.preview_viewport;
        let url = self.current_preview_target_url(cx);
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        let patch_for_worker = patch.clone();
        self.dev_preview.preview_cdp_busy = true;
        let worker = self.runtime.spawn(async move {
            cnx_runtime::apply_live_cdp_style_adjust(
                &url,
                viewport,
                patch_for_worker,
                cdp_ep.as_deref(),
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_preview.preview_cdp_busy = false;
                match res {
                    Ok(Ok(cap)) => {
                        this.dev_preview.preview_snapshot_image = Self::decode_preview_image(
                            "cdp-style-preview.png",
                            cap.png_bytes.clone(),
                        );
                        this.dev_preview.preview_snapshot_bytes = Some(cap.png_bytes);
                        this.dev_preview.preview_last_style_patch = Some(patch);
                        this.dev_preview.dev_server_notice =
                            format!("Live DOM style preview applied: {summary}");
                    }
                    Ok(Err(err)) => {
                        this.dev_preview.dev_server_notice =
                            format!("Style preview failed: {err:#}");
                    }
                    Err(err) => {
                        this.dev_preview.dev_server_notice = format!("Style preview error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_native_tray_action(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.preferences.native_tray_enabled = enabled;
        self.schedule_save(cx);
        if !enabled {
            self.native_ui.native_tray.stop();
            cx.notify();
            return;
        }
        let tray = self.native_ui.native_tray.clone();
        let running = self.active_runs.len();
        let approvals = self
            .active_runs
            .values()
            .filter(|r| r.pending_approval.is_some())
            .count();
        let task = self.runtime.spawn_blocking(move || {
            tray.start()?;
            tray.update_status(running, approvals);
            Ok::<_, anyhow::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(())) => this.ensure_native_helper_poller(cx),
                    Ok(Err(err)) => this.run_error = Some(err.to_string()),
                    Err(err) => this.run_error = Some(err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_git_blame_action(&mut self, cx: &mut Context<Self>) {
        self.git_tools.blame_visible = !self.git_tools.blame_visible;
        if !self.git_tools.blame_visible {
            self.git_tools.blame_lines.clear();
            self.git_tools.blame_ownership.clear();
            cx.notify();
            return;
        }
        let Some(rel_path) = self.review.selected.clone() else {
            self.git_tools.blame_visible = false;
            cx.notify();
            return;
        };
        let ws = self.active_workspace_dir();
        let task = self.runtime.spawn(async move {
            let lines = review::git_blame_file(&ws, &rel_path, 300).await?;
            let ownership = review::summarize_blame_ownership(&lines);
            Ok::<_, anyhow::Error>((lines, ownership))
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok((lines, ownership))) = res {
                    this.git_tools.blame_lines = lines;
                    this.git_tools.blame_ownership = ownership;
                } else {
                    this.git_tools.blame_lines.clear();
                    this.git_tools.blame_ownership.clear();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn select_git_history_subtab(&mut self, tab: u8, cx: &mut Context<Self>) {
        self.git_tools.git_history_subtab = tab;
        let ws = self.active_workspace_dir();
        if tab == 1 {
            let task = self
                .runtime
                .spawn(async move { review::git_commit_graph(&ws, 40).await });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(entries)) = task.await {
                    let _ = this.update(cx, |this, cx| {
                        this.git_tools.git_graph_entries = entries;
                        cx.notify();
                    });
                }
            })
            .detach();
        } else if tab == 2 {
            let task = self
                .runtime
                .spawn(async move { review::git_reflog(&ws, 30).await });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(entries)) = task.await {
                    let _ = this.update(cx, |this, cx| {
                        this.git_tools.git_reflog_entries = entries;
                        cx.notify();
                    });
                }
            })
            .detach();
        } else if tab == 3 {
            self.refresh_git_remotes_action(cx);
        } else if tab == 5 && self.git_tools.git_compare_report.is_none() {
            self.compare_git_refs_action(cx);
        } else if tab == 6 {
            self.refresh_git_bisect_action(cx);
        }
        cx.notify();
    }

    pub fn restore_reflog_entry_action(&mut self, hash: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let task = self
            .runtime
            .spawn(async move { review::git_reset_to_ref(&ws, &hash, true).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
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
    }

    pub fn select_skill_eval_target_action(&mut self, skill_id: String, cx: &mut Context<Self>) {
        self.skill_prompt.skill_eval_target_id = skill_id;
        self.skill_prompt.skill_eval_report = None;
        cx.notify();
    }

    pub fn run_skill_trigger_eval_action(&mut self, cx: &mut Context<Self>) {
        let target_id = self.skill_prompt.skill_eval_target_id.clone();
        let Some(target) = self
            .agent
            .skills
            .all()
            .iter()
            .find(|s| s.id == target_id)
            .cloned()
        else {
            self.skill_prompt.skill_status_notice = self
                .tr("未找到选中的 Skill", "Selected skill not found")
                .into();
            cx.notify();
            return;
        };
        let raw = self
            .skill_prompt
            .inputs
            .as_ref()
            .map(|sp| sp.skill_eval_input.read(cx).value().to_string())
            .unwrap_or_default();
        let mut cases = cnx_runtime::parse_skill_eval_cases(&raw);
        if cases.is_empty() {
            cases.push(cnx_runtime::SkillEvalCase {
                prompt: format!("{} {}", target.name_en, target.description_en),
                expect_triggered: true,
            });
            cases.push(cnx_runtime::SkillEvalCase {
                prompt: "unrelated arithmetic calculation 2+2".into(),
                expect_triggered: false,
            });
        }
        let report = cnx_runtime::evaluate_skill_triggers(&target, self.agent.skills.all(), &cases);
        self.skill_prompt.skill_eval_report = Some(report);
        cx.notify();
    }

    pub fn run_skill_ab_eval_action(&mut self, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let target_id = self.skill_prompt.skill_eval_target_id.clone();
        let Some(target) = self
            .agent
            .skills
            .all()
            .iter()
            .find(|s| s.id == target_id)
            .cloned()
        else {
            return;
        };
        let sample = self
            .skill_prompt
            .inputs
            .as_ref()
            .and_then(|sp| {
                sp.skill_eval_input.read(cx).value().lines().find_map(|l| {
                    let t = l.trim().trim_start_matches('+').trim();
                    (!t.is_empty() && !t.starts_with('-')).then(|| t.to_string())
                })
            })
            .unwrap_or_else(|| target.description_en.clone());
        let prompt = cnx_runtime::build_skill_ab_eval_prompt(&target, &sample);
        self.settings_ui.show_settings = false;
        self.sidebar.selected_nav = "chat";
        self.submit_prompt(prompt, cx);
    }

    pub fn refresh_whisper_status_action(&mut self, cx: &mut Context<Self>) {
        let cfg = self.effective_voice_config();
        self.native_ui.whisper_status = crate::voice_input::detect_whisper_cli(&cfg.binary_path);
        cx.notify();
    }

    pub fn install_whisper_cli_prebuilt_action(&mut self, cx: &mut Context<Self>) {
        if self.aux_ui.voice_download_busy {
            return;
        }
        self.aux_ui.voice_download_busy = true;
        self.aux_ui.voice_notice = self
            .tr(
                "正在下载并安装 whisper-cli...",
                "Downloading and installing whisper-cli...",
            )
            .into();
        let proxy = self.preferences.proxy.clone();
        let task = self.runtime.spawn(async move {
            let dir = cnx_runtime::voice_models::default_whisper_cli_bin_dir();
            cnx_runtime::voice_models::download_and_install_whisper_cli_windows(&dir, &proxy).await
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.aux_ui.voice_download_busy = false;
                match res {
                    Ok(Ok(path)) => {
                        let cfg = this.effective_voice_config();
                        this.native_ui.whisper_status =
                            crate::voice_input::detect_whisper_cli(&cfg.binary_path);
                        this.caches.cached_voice_ready.set(None);
                        this.aux_ui.voice_notice = if this.language == Language::Chinese {
                            format!("whisper-cli 已安装：{}", path.display())
                        } else {
                            format!("whisper-cli installed: {}", path.display())
                        };
                    }
                    Ok(Err(err)) => {
                        this.aux_ui.voice_notice = err.to_string();
                    }
                    Err(err) => {
                        this.aux_ui.voice_notice = err.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn install_whisper_cli_brew_action(&mut self, cx: &mut Context<Self>) {
        let cfg = self.effective_voice_config();
        self.aux_ui.voice_notice = self
            .tr(
                "正在运行 `brew install whisper-cpp`...",
                "Running `brew install whisper-cpp`...",
            )
            .into();
        let task = self.runtime.spawn(async move {
            let mut cmd = tokio::process::Command::new("brew");
            cmd.args(["install", "whisper-cpp"]);
            let (status_exit, _, stderr_b) = run_tokio_command_bounded(
                &mut cmd,
                "brew install whisper-cpp",
                Duration::from_secs(300),
                256 * 1024,
            )
            .await?;
            let status = crate::voice_input::detect_whisper_cli(&cfg.binary_path);
            if !status_exit.success() {
                anyhow::bail!(
                    "brew install failed: {}",
                    String::from_utf8_lossy(&stderr_b).trim()
                );
            }
            Ok::<_, anyhow::Error>(status)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(status)) => {
                        this.native_ui.whisper_status = status;
                        this.aux_ui.voice_notice = this
                            .tr("whisper-cpp 安装完成", "whisper-cpp installed cleanly")
                            .into();
                    }
                    Ok(Err(err)) => this.aux_ui.voice_notice = err.to_string(),
                    Err(err) => this.aux_ui.voice_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn transcribe_audio_file_action(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.aux_ui.audio_transcribing {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.tr(
                    "选择要离线转写的音频文件 (.wav/.m4a/.mp3/.ogg/.flac)",
                    "Select an audio file to transcribe offline (.wav/.m4a/.mp3/.ogg/.flac)",
                )
                .into(),
            ),
        });
        let cfg = self.effective_voice_config();
        let rt = self.runtime.handle().clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(audio_path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.aux_ui.audio_transcribing = true;
                this.aux_ui.voice_notice = format!("Transcribing {}...", audio_path.display());
                cx.notify();
            });
            let fname = audio_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("audio")
                .to_string();
            let res = rt
                .spawn_blocking(move || {
                    crate::voice_input::transcribe_audio_file(&cfg, &audio_path)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.aux_ui.audio_transcribing = false;
                match res {
                    Ok(Ok(text)) if !text.trim().is_empty() => {
                        let block = format!("[Audio Transcript: {fname}]\n{}", text.trim());
                        let existing = this.input_state.read(cx).value().to_string();
                        let composed = crate::voice_input::compose_transcript(&existing, &block);
                        this.input_state.update(cx, |inp, cx| {
                            inp.replace_all(composed.clone(), window, cx);
                            let end = composed.len();
                            inp.set_selected_range(end..end, cx);
                        });
                        this.aux_ui.voice_notice = format!("Transcribed {fname}");
                    }
                    Ok(Ok(_)) => {
                        this.aux_ui.voice_notice = this
                            .tr("未识别到有效语音内容", "No speech recognized in audio file")
                            .into();
                    }
                    Ok(Err(err)) => {
                        this.aux_ui.voice_notice = err.to_string();
                    }
                    Err(err) => {
                        this.aux_ui.voice_notice = err.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn add_dlp_custom_pattern_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_policy_hooks_inputs(window, cx);
        let Some(ph) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let pattern = ph.dlp_pattern_input.read(cx).value().trim().to_string();
        if pattern.is_empty() {
            return;
        }
        if !cnx_runtime::dlp::is_valid_custom_pattern(&pattern) {
            self.policy_hooks.dlp_test_result = self
                .tr(
                    "无效的正则表达式，请检查语法后重试。",
                    "Invalid regular expression; please check syntax.",
                )
                .into();
            cx.notify();
            return;
        }
        if !self.preferences.dlp_custom_patterns.contains(&pattern) {
            self.preferences.dlp_custom_patterns.push(pattern);
            self.persist_active_session();
        }
        if let Some(ph) = self.policy_hooks.inputs.as_ref() {
            ph.dlp_pattern_input.update(cx, |i, cx| {
                i.set_value("", window, cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn remove_dlp_custom_pattern_action(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.preferences.dlp_custom_patterns.len() {
            self.preferences.dlp_custom_patterns.remove(idx);
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn test_dlp_redaction_action(&mut self, cx: &mut Context<Self>) {
        let Some(ph) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let sample = ph.dlp_test_input.read(cx).value().to_string();
        if sample.is_empty() {
            self.policy_hooks.dlp_test_result = self
                .tr(
                    "请输入要测试的示例文本。",
                    "Enter sample text to test DLP redaction.",
                )
                .into();
            cx.notify();
            return;
        }
        let cfg = cnx_runtime::dlp::DlpConfig {
            enabled: true,
            custom_patterns: self.preferences.dlp_custom_patterns.clone(),
        };
        let (clean, report) = cnx_runtime::dlp::redact_outbound_text(&sample, &cfg);
        self.policy_hooks.dlp_test_result = if report.count == 0 {
            self.tr("未命中任何敏感信息规则。", "No sensitive patterns matched.")
                .into()
        } else {
            let cats = report.categories.join(", ");
            if self.language == Language::Chinese {
                format!("命中 {} 处（{}）-> {}", report.count, cats, clean)
            } else {
                format!("{} hits ({}) -> {}", report.count, cats, clean)
            }
        };
        cx.notify();
    }

    // ── Wave 14: Workspace Multi-File Find & Replace ─────────────────────

    pub fn preview_workspace_replace_action(&mut self, cx: &mut Context<Self>) {
        if self.ws_ops.ws_replace_busy {
            return;
        }
        let query = self
            .ws_ops
            .ws_search_query_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if query.is_empty() {
            self.ws_ops.ws_search_notice = self
                .tr("请先输入查找关键词。", "Enter a search query first.")
                .into();
            cx.notify();
            return;
        }
        let replacement = self.ws_ops.ws_replace_input.read(cx).value().to_string();
        let path_filter = self
            .ws_ops
            .ws_search_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let use_regex = self.ws_ops.ws_search_regex;
        let case_sensitive = self.ws_ops.ws_search_case;
        let ws = self.active_workspace_dir();
        self.ws_ops.ws_replace_busy = true;
        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::preview_workspace_replace(
                &ws,
                &query,
                &replacement,
                use_regex,
                case_sensitive,
                &path_filter,
                80,
            )
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.ws_replace_busy = false;
                match res {
                    Ok(Ok(report)) => {
                        this.ws_ops.ws_search_notice = if this.language == Language::Chinese {
                            format!(
                                "Dry-Run 预览：将在 {} 个文件中替换 {} 处",
                                report.files_matched, report.total_replacements
                            )
                        } else {
                            format!(
                                "Dry-Run: {} replacement(s) across {} file(s)",
                                report.total_replacements, report.files_matched
                            )
                        };
                        this.ws_ops.ws_replace_preview = Some(report);
                    }
                    Ok(Err(err)) => this.ws_ops.ws_search_notice = format!("{err:#}"),
                    Err(err) => this.ws_ops.ws_search_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn apply_workspace_replace_action(
        &mut self,
        only_rel_path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.ws_ops.ws_replace_busy {
            return;
        }
        let query = self
            .ws_ops
            .ws_search_query_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if query.is_empty() {
            return;
        }
        let replacement = self.ws_ops.ws_replace_input.read(cx).value().to_string();
        let path_filter = self
            .ws_ops
            .ws_search_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let use_regex = self.ws_ops.ws_search_regex;
        let case_sensitive = self.ws_ops.ws_search_case;
        let ws = self.active_workspace_dir();
        self.ws_ops.ws_replace_busy = true;
        let single_target = only_rel_path.clone();
        let worker = self.runtime.spawn_blocking(move || {
            let applied = cnx_runtime::apply_workspace_replace(
                &ws,
                &query,
                &replacement,
                use_regex,
                case_sensitive,
                &path_filter,
                only_rel_path.as_deref(),
            )?;
            let next_preview = if only_rel_path.is_some() {
                cnx_runtime::preview_workspace_replace(
                    &ws,
                    &query,
                    &replacement,
                    use_regex,
                    case_sensitive,
                    &path_filter,
                    80,
                )
                .ok()
            } else {
                None
            };
            Ok::<_, anyhow::Error>((applied, next_preview))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.ws_replace_busy = false;
                match res {
                    Ok(Ok((applied, next_preview))) => {
                        this.ws_ops.ws_replace_preview = next_preview;
                        this.ws_ops.ws_search_notice = if let Some(ref f) = single_target {
                            if this.language == Language::Chinese {
                                format!("已在 {f} 替换 {} 处", applied.total_replacements)
                            } else {
                                format!("Replaced {} match(es) in {f}", applied.total_replacements)
                            }
                        } else if this.language == Language::Chinese {
                            format!(
                                "已在 {} 个文件中替换 {} 处",
                                applied.files_matched, applied.total_replacements
                            )
                        } else {
                            format!(
                                "Replaced {} match(es) in {} file(s)",
                                applied.total_replacements, applied.files_matched
                            )
                        };
                        this.invalidate_workspace_file_cache();
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.ws_ops.ws_search_notice = format!("{err:#}"),
                    Err(err) => this.ws_ops.ws_search_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    // ── Wave 14: Commit Diff Inspector ───────────────────────────────────

    pub fn inspect_commit_diff_action(&mut self, hash: String, cx: &mut Context<Self>) {
        if self.git_tools.commit_diff_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        self.git_tools.commit_diff_loading = true;
        let worker = self
            .runtime
            .spawn(async move { review::show_commit_diff(&ws, &hash).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.commit_diff_loading = false;
                match res {
                    Ok(Ok(detail)) => {
                        this.git_tools.commit_diff_preview = Some(detail);
                    }
                    Ok(Err(err)) => {
                        this.review.error = Some(format!("{err:#}"));
                    }
                    Err(err) => {
                        this.review.error = Some(format!("Task error: {err}"));
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn explain_commit_with_ai_action(
        &mut self,
        hash: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(detail) = self
            .git_tools
            .commit_diff_preview
            .as_ref()
            .filter(|d| d.hash == hash)
        {
            let prompt = review::build_commit_explain_prompt(detail);
            self.input_state.update(cx, |i, cx| {
                i.set_value(prompt.clone(), window, cx);
                i.focus(window, cx);
            });
            self.draft_state
                .drafts
                .insert(self.session.id.clone(), prompt);
            self.notify_composer(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        let win = window.window_handle();
        let worker = self
            .runtime
            .spawn(async move { review::show_commit_diff(&ws, &hash).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Ok(detail)) => {
                            let prompt = review::build_commit_explain_prompt(&detail);
                            this.git_tools.commit_diff_preview = Some(detail);
                            this.input_state.update(cx, |i, cx| {
                                i.set_value(prompt.clone(), window, cx);
                                i.focus(window, cx);
                            });
                            this.draft_state
                                .drafts
                                .insert(this.session.id.clone(), prompt);
                            this.notify_composer(cx);
                        }
                        Ok(Err(err)) => this.review.error = Some(format!("{err:#}")),
                        Err(err) => this.review.error = Some(format!("Task error: {err}")),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    // ── Wave 14: Review Hunk Copy/AI & Word Wrap ─────────────────────────

    pub fn toggle_diff_word_wrap_action(&mut self, cx: &mut Context<Self>) {
        self.preferences.diff_word_wrap = !self.preferences.diff_word_wrap;
        self.persist_active_session();
        self.notify_review(cx);
    }

    pub fn copy_review_hunk_patch_action(&mut self, hunk_idx: usize, cx: &mut Context<Self>) {
        let Some(file_path) = self.review.selected.as_deref() else {
            return;
        };
        let hunks = review::parse_unified_diff(&self.review.diff);
        let Some(hunk) = hunks.get(hunk_idx) else {
            return;
        };
        let patch = review::build_hunk_patch(file_path, hunk);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(patch));
        self.status_message = self
            .tr("已复制 Hunk Patch", "Copied hunk patch to clipboard")
            .into();
        cx.notify();
    }

    pub fn explain_review_hunk_with_ai_action(
        &mut self,
        hunk_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file_path) = self.review.selected.clone() else {
            return;
        };
        let hunks = review::parse_unified_diff(&self.review.diff);
        let Some(hunk) = hunks.get(hunk_idx) else {
            return;
        };
        let patch = review::build_hunk_patch(&file_path, hunk);
        let prompt = format!(
            "Explain this diff hunk in `{file_path}`, check for subtle bugs or edge cases, and suggest focused unit tests:\n\n```diff\n{patch}\n```"
        );
        self.input_state.update(cx, |i, cx| {
            i.set_value(prompt.clone(), window, cx);
            i.focus(window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), prompt);
        self.notify_composer(cx);
    }

    // ── Wave 14: GitHub PR Meta, Alerts & Inbox ──────────────────────────

    pub fn submit_pr_metadata_edit_action(
        &mut self,
        pr_number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gh.gh_loading {
            return;
        }
        self.ensure_github_inputs(window, cx);
        let Some(g) = self.gh.inputs.as_ref() else {
            return;
        };
        let labels: Vec<String> = g
            .gh_pr_labels_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let reviewers: Vec<String> = g
            .gh_pr_reviewers_input
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if labels.is_empty() && reviewers.is_empty() {
            self.gh.gh_error = self
                .tr(
                    "请输入至少一个标签或 Reviewer。",
                    "Enter at least one label or reviewer.",
                )
                .into();
            cx.notify();
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let win = window.window_handle();
        let worker = self.runtime.spawn_blocking(move || {
            github::edit_pr_metadata(&ws, pr_number, &labels, &reviewers, &[], &proxy)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.gh_loading = false;
                    match res {
                        Ok(Ok(_)) => {
                            this.gh.gh_pr_meta_target = None;
                            if let Some(g) = this.gh.inputs.as_ref() {
                                let (l_in, r_in) = (
                                    g.gh_pr_labels_input.clone(),
                                    g.gh_pr_reviewers_input.clone(),
                                );
                                l_in.update(cx, |i, cx| i.set_value("", window, cx));
                                r_in.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.status_message = this
                                .tr("已更新 PR 元数据", "Updated PR labels / reviewers")
                                .into();
                            this.refresh_github_panel(cx);
                        }
                        Ok(Err(err)) => this.gh.gh_error = format!("PR edit failed: {err:#}"),
                        Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn convert_pr_to_draft_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::convert_pr_to_draft(&ws, pr_number, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => {
                        this.status_message = this
                            .tr("已将 PR 转回 Draft", "Converted PR back to Draft")
                            .into();
                        this.refresh_github_panel(cx);
                    }
                    Ok(Err(err)) => this.gh.gh_error = format!("Draft failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn set_pr_state_action(&mut self, pr_number: u64, close: bool, cx: &mut Context<Self>) {
        if self.gh.gh_loading {
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::set_pr_state(&ws, pr_number, close, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(_)) => this.refresh_github_panel(cx),
                    Ok(Err(err)) => this.gh.gh_error = format!("PR state failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn refresh_gh_security_alerts_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_security_notice.clear();
        let worker = self
            .runtime
            .spawn_blocking(move || github::list_security_alerts(&ws, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(alerts)) => {
                        if alerts.is_empty() {
                            this.gh.gh_security_notice = this
                                .tr(
                                    "未发现开放的安全告警（或仓库未开启）。",
                                    "No open security alerts (or disabled).",
                                )
                                .into();
                        }
                        this.gh.gh_security_alerts = alerts;
                    }
                    Ok(Err(err)) => this.gh.gh_security_notice = format!("{err:#}"),
                    Err(err) => this.gh.gh_security_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn fix_gh_security_alert_with_ai_action(
        &mut self,
        alert: github::GhSecurityAlert,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = github::format_security_alert_fix_prompt(&alert);
        self.input_state.update(cx, |i, cx| {
            i.set_value(prompt.clone(), window, cx);
            i.focus(window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), prompt);
        self.notify_composer(cx);
    }

    pub fn refresh_gh_inbox_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_inbox_notice.clear();
        let worker = self.runtime.spawn_blocking(move || {
            let prs = github::list_review_requested_prs(&ws, &proxy);
            let notifs = github::list_github_notifications(&ws, &proxy);
            (prs, notifs)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok((Ok(prs), Ok(notifs))) => {
                        if prs.is_empty() && notifs.is_empty() {
                            this.gh.gh_inbox_notice = this
                                .tr(
                                    "当前无待你评审的 PR 或未读通知。",
                                    "No review-requested PRs or notifications.",
                                )
                                .into();
                        }
                        this.gh.gh_review_requested_prs = prs;
                        this.gh.gh_notifications = notifs;
                    }
                    Ok((prs_res, notif_res)) => {
                        if let Ok(prs) = prs_res {
                            this.gh.gh_review_requested_prs = prs;
                        }
                        if let Ok(notifs) = notif_res {
                            this.gh.gh_notifications = notifs;
                        }
                        this.gh.gh_inbox_notice = this
                            .tr(
                                "部分 GitHub 收件箱数据拉取受限。",
                                "Some GitHub inbox endpoints were unavailable.",
                            )
                            .into();
                    }
                    Err(err) => this.gh.gh_inbox_notice = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    // ── Wave 14: Local .env Masked Editor ────────────────────────────────

    pub fn refresh_env_snapshot_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let file = self.dev_tools.env_selected_file.clone();
        let worker = cx.background_executor().spawn(async move {
            let res = file_browser::load_workspace_env_snapshot(&ws, &file);
            (file, res)
        });
        cx.spawn(async move |this, cx| {
            let (file, res) = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.dev_tools.env_selected_file != file {
                    return;
                }
                match res {
                    Ok(snap) => {
                        this.dev_tools.env_snapshot = Some(snap);
                        this.dev_tools.env_notice.clear();
                    }
                    Err(err) => {
                        this.dev_tools.env_notice = format!("{err:#}");
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn toggle_env_editor_action(&mut self, cx: &mut Context<Self>) {
        self.dev_tools.env_editor_open = !self.dev_tools.env_editor_open;
        if self.dev_tools.env_editor_open {
            self.refresh_env_snapshot_action(cx);
        } else {
            self.notify_review(cx);
        }
    }

    pub fn select_env_file_action(&mut self, file_name: String, cx: &mut Context<Self>) {
        self.dev_tools.env_selected_file = file_name;
        self.dev_tools.env_revealed_keys.clear();
        self.refresh_env_snapshot_action(cx);
    }

    pub fn save_env_key_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .dev_tools
            .env_new_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let val = self
            .dev_tools
            .env_new_val_input
            .read(cx)
            .value()
            .to_string();
        let ws = self.active_workspace_dir();
        let file = self.dev_tools.env_selected_file.clone();
        let worker = cx.background_executor().spawn(async move {
            let res = file_browser::save_workspace_env_key(&ws, &file, &key, &val);
            (file, key, res)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (file, key, res) = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(snap) => {
                        if this.dev_tools.env_selected_file == file {
                            this.dev_tools.env_snapshot = Some(snap);
                        }
                        this.dev_tools
                            .env_new_key_input
                            .update(cx, |i, cx| i.set_value("", window, cx));
                        this.dev_tools
                            .env_new_val_input
                            .update(cx, |i, cx| i.set_value("", window, cx));
                        this.dev_tools.env_notice = format!("Saved {key} in {file}");
                        this.invalidate_workspace_file_cache();
                    }
                    Err(err) => this.dev_tools.env_notice = format!("{err:#}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn delete_env_key_action(&mut self, key: String, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let file = self.dev_tools.env_selected_file.clone();
        let worker = cx.background_executor().spawn(async move {
            let res = file_browser::delete_workspace_env_key(&ws, &file, &key);
            (file, key, res)
        });
        cx.spawn(async move |this, cx| {
            let (file, key, res) = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(snap) => {
                        if this.dev_tools.env_selected_file == file {
                            this.dev_tools.env_snapshot = Some(snap);
                        }
                        this.dev_tools.env_revealed_keys.remove(&key);
                        this.dev_tools.env_notice = format!("Removed {key} from {file}");
                    }
                    Err(err) => this.dev_tools.env_notice = format!("{err:#}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn sync_missing_env_keys_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let file = self.dev_tools.env_selected_file.clone();
        let worker = cx.background_executor().spawn(async move {
            let res = file_browser::sync_missing_env_keys_from_example(&ws, &file);
            (file, res)
        });
        cx.spawn(async move |this, cx| {
            let (file, res) = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok((snap, added)) => {
                        if this.dev_tools.env_selected_file == file {
                            this.dev_tools.env_snapshot = Some(snap);
                        }
                        this.dev_tools.env_notice = if this.language == Language::Chinese {
                            format!("已从 .env.example 补齐 {added} 个缺失键")
                        } else {
                            format!("Added {added} missing key(s) from .env.example")
                        };
                    }
                    Err(err) => this.dev_tools.env_notice = format!("{err:#}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn add_env_to_gitignore_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let file = self.dev_tools.env_selected_file.clone();
        let worker = self
            .runtime
            .spawn(async move { review::append_to_gitignore(&ws, &file).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(Ok(_)) => {
                    this.dev_tools.env_notice = this
                        .tr("已加入 .gitignore 保护。", "Added to .gitignore.")
                        .into();
                    this.refresh_env_snapshot_action(cx);
                }
                Ok(Err(err)) => {
                    this.dev_tools.env_notice = format!("{err:#}");
                    this.notify_review(cx);
                }
                Err(err) => {
                    this.dev_tools.env_notice = format!("Task error: {err}");
                    this.notify_review(cx);
                }
            });
        })
        .detach();
    }

    // ── Wave 14: Agent Background Process Console ────────────────────────

    pub fn send_agent_process_stdin_action(
        &mut self,
        proc_id: String,
        override_text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = override_text.unwrap_or_else(|| {
            self.dev_preview
                .inputs
                .as_ref()
                .map(|d| d.agent_proc_stdin_input.read(cx).value().to_string())
                .unwrap_or_default()
        });
        let payload = if raw.ends_with('\n') {
            raw
        } else {
            format!("{raw}\n")
        };
        let pm = self.dev_preview.agent_process_manager.clone();
        let id_log = proc_id.clone();
        let clear_input = self
            .dev_preview
            .inputs
            .as_ref()
            .map(|d| d.agent_proc_stdin_input.clone());
        let win = window.window_handle();
        let worker = self
            .runtime
            .spawn(async move { pm.write_stdin(&proc_id, &payload, Some(250)).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Ok(_)) => {
                            if let Some(clear_input) = clear_input {
                                clear_input.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                            this.ws_ops.worktree_notice = format!("Sent stdin to {id_log}");
                        }
                        Ok(Err(err)) => {
                            this.ws_ops.worktree_notice = format!("stdin failed: {err:#}")
                        }
                        Err(err) => this.ws_ops.worktree_notice = format!("Task error: {err}"),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn stop_all_agent_processes_action(&mut self, cx: &mut Context<Self>) {
        self.dev_preview.agent_process_manager.stop_all();
        self.ws_ops.worktree_notice = self
            .tr(
                "已停止所有 Agent 后台进程。",
                "Stopped all agent background processes.",
            )
            .into();
        self.notify_review(cx);
    }

    // ── Wave 14: Single-File Git History ─────────────────────────────────

    pub fn toggle_file_history_action(&mut self, cx: &mut Context<Self>) {
        self.git_tools.file_history_visible = !self.git_tools.file_history_visible;
        if !self.git_tools.file_history_visible {
            self.git_tools.file_history_entries.clear();
            self.git_tools.file_history_diff_preview = None;
            self.notify_review(cx);
            return;
        }
        let target = self
            .review
            .selected
            .clone()
            .or_else(|| self.ws_ops.selected_preview_file.clone());
        let Some(rel_path) = target else {
            self.git_tools.file_history_visible = false;
            self.notify_review(cx);
            return;
        };
        let ws = self.active_workspace_dir();
        self.git_tools.file_history_loading = true;
        self.git_tools.file_history_diff_preview = None;
        let worker = self
            .runtime
            .spawn(async move { review::git_file_history(&ws, &rel_path, 15).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.git_tools.file_history_loading = false;
                match res {
                    Ok(Ok(entries)) => this.git_tools.file_history_entries = entries,
                    Ok(Err(err)) => this.review.error = Some(format!("{err:#}")),
                    Err(err) => this.review.error = Some(format!("Task error: {err}")),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn load_file_history_commit_diff_action(&mut self, hash: String, cx: &mut Context<Self>) {
        let Some(rel_path) = self
            .review
            .selected
            .clone()
            .or_else(|| self.ws_ops.selected_preview_file.clone())
        else {
            return;
        };
        let ws = self.active_workspace_dir();
        let hash_clone = hash.clone();
        let worker = self.runtime.spawn(async move {
            review::show_file_at_commit_diff(&ws, &hash_clone, &rel_path).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(diff)) => {
                        this.git_tools.file_history_diff_preview = Some((hash, diff));
                    }
                    Ok(Err(err)) => this.review.error = Some(format!("{err:#}")),
                    Err(err) => this.review.error = Some(format!("Task error: {err}")),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    // ── Wave 14: Thread Scratchpad ───────────────────────────────────────

    pub fn sync_current_thread_note_from_input(&mut self, cx: &mut Context<Self>) {
        let val = self.aux_ui.thread_notes_input.read(cx).value().to_string();
        if val.trim().is_empty() {
            if self
                .preferences
                .thread_notes
                .remove(&self.session.id)
                .is_some()
            {
                self.schedule_save(cx);
            }
        } else {
            let changed = self
                .preferences
                .thread_notes
                .get(&self.session.id)
                .map(|old| old != &val)
                .unwrap_or(true);
            if changed {
                self.preferences
                    .thread_notes
                    .insert(self.session.id.clone(), val);
                self.schedule_save(cx);
            }
        }
    }

    pub fn toggle_thread_notes_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.aux_ui.thread_notes_open = !self.aux_ui.thread_notes_open;
        if self.aux_ui.thread_notes_open {
            let note = self
                .preferences
                .thread_notes
                .get(&self.session.id)
                .cloned()
                .unwrap_or_default();
            self.aux_ui.thread_notes_input.update(cx, |inp, cx| {
                inp.set_value(note, window, cx);
                inp.focus(window, cx);
            });
        } else {
            self.sync_current_thread_note_from_input(cx);
        }
        cx.notify();
    }

    pub fn insert_thread_note_into_composer_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let note = self
            .aux_ui
            .thread_notes_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if note.is_empty() {
            return;
        }
        let existing = self.input_state.read(cx).value().to_string();
        let next = if existing.trim().is_empty() {
            note
        } else {
            format!("{existing}\n\n{note}")
        };
        self.input_state.update(cx, |inp, cx| {
            inp.set_value(next.clone(), window, cx);
            inp.focus(window, cx);
        });
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), next);
        self.notify_composer(cx);
    }

    pub fn send_thread_note_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self
            .aux_ui
            .thread_notes_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if note.is_empty() {
            return;
        }
        let sid = self.session.id.clone();
        if self.is_session_executing(&sid) {
            self.follow_up_queues
                .entry(sid)
                .or_default()
                .push(desktop_state::QueuedPromptItem {
                    id: desktop_state::new_id(),
                    text: note,
                    mode: desktop_state::QueuedPromptMode::AfterTurn,
                    skills: Vec::new(),
                    files: Vec::new(),
                    images: Vec::new(),
                    enqueued_after_message_id: self.session.messages.last().map(|m| m.id.clone()),
                });
            self.clear_thread_note_action(window, cx);
            let msg = self
                .tr(
                    "便签已加入待执行后续指令队列",
                    "Scratchpad note added to follow-up queue",
                )
                .to_string();
            self.status_message = msg;
            self.notify_composer(cx);
            cx.notify();
            return;
        }
        self.clear_thread_note_action(window, cx);
        self.submit_prompt(note, cx);
    }

    pub fn clear_thread_note_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.thread_notes.remove(&self.session.id);
        self.aux_ui
            .thread_notes_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.schedule_save(cx);
        cx.notify();
    }

    // ── Wave 14: Local Listening Ports Detector ──────────────────────────

    pub fn refresh_local_dev_ports_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_tools.local_dev_ports_loading {
            return;
        }
        self.dev_tools.local_dev_ports_loading = true;
        self.dev_tools.local_dev_ports_notice.clear();
        let worker = self
            .runtime
            .spawn_blocking(file_browser::discover_local_listening_ports);
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_tools.local_dev_ports_loading = false;
                match res {
                    Ok(ports) => {
                        if ports.is_empty() {
                            this.dev_tools.local_dev_ports_notice = this
                                .tr(
                                    "未探测到本机 TCP LISTEN 端口。",
                                    "No local TCP LISTEN ports found.",
                                )
                                .into();
                        }
                        this.dev_tools.local_dev_ports = ports;
                    }
                    Err(err) => {
                        this.dev_tools.local_dev_ports_notice = format!("Task error: {err}")
                    }
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn open_local_port_in_preview_action(
        &mut self,
        port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = format!("http://127.0.0.1:{port}");
        self.ensure_dev_preview_inputs(window, cx);
        if let Some(dev) = self.dev_preview.inputs.as_ref() {
            dev.preview_url_input
                .update(cx, |i, cx| i.set_value(url.clone(), window, cx));
        }
        self.dev_tools.local_dev_ports_notice = format!("Loaded {url}");
        self.notify_review(cx);
    }

    pub fn kill_local_port_pid_action(&mut self, pid: u32, cx: &mut Context<Self>) {
        let worker = self
            .runtime
            .spawn_blocking(move || file_browser::terminate_local_pid(pid));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(Ok(())) => {
                    this.dev_tools.local_dev_ports_notice = format!("Terminated PID {pid}");
                    this.refresh_local_dev_ports_action(cx);
                }
                Ok(Err(err)) => {
                    this.dev_tools.local_dev_ports_notice = format!("{err:#}");
                    this.notify_review(cx);
                }
                Err(err) => {
                    this.dev_tools.local_dev_ports_notice = format!("Task error: {err}");
                    this.notify_review(cx);
                }
            });
        })
        .detach();
    }

    // ── Wave 14: Sidebar Sort Mode ───────────────────────────────────────

    pub fn set_sidebar_sort_mode_action(
        &mut self,
        mode: desktop_state::SidebarSortMode,
        cx: &mut Context<Self>,
    ) {
        self.preferences.sidebar_sort_mode = mode;
        self.persist_active_session();
        self.notify_sidebar(cx);
    }

    // ── Wave 15: Activity & Notification Center ──────────────────────────

    pub(crate) fn push_activity_event(
        &mut self,
        kind: ActivityEventKind,
        title: impl Into<String>,
        detail: impl Into<String>,
        session_id: Option<String>,
    ) {
        let id = self.activity.activity_next_id;
        self.activity.activity_next_id = self.activity.activity_next_id.saturating_add(1);
        let timestamp_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        self.activity.activity_events.push_front(ActivityEvent {
            id,
            timestamp_ms,
            kind,
            title: title.into(),
            detail: detail.into(),
            session_id,
        });
        while self.activity.activity_events.len() > 100 {
            self.activity.activity_events.pop_back();
        }
        if !self.activity.activity_drawer_open {
            self.activity.activity_unread = self.activity.activity_unread.saturating_add(1);
        }
    }

    pub fn toggle_activity_drawer_action(&mut self, cx: &mut Context<Self>) {
        self.activity.activity_drawer_open = !self.activity.activity_drawer_open;
        if self.activity.activity_drawer_open {
            self.activity.activity_unread = 0;
        }
        cx.notify();
    }

    pub fn clear_activity_events_action(&mut self, cx: &mut Context<Self>) {
        self.activity.activity_events.clear();
        self.activity.activity_unread = 0;
        cx.notify();
    }

    // ── Wave 15: Diff Before Apply for AI Code Blocks ────────────────────

    pub fn preview_code_block_apply_action(
        &mut self,
        rel_path: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        match file_browser::preview_code_block_diff(&ws, &rel_path, &code) {
            Ok(preview) => {
                self.aux_ui.pending_code_apply_preview = Some((rel_path, code, preview));
            }
            Err(err) => {
                self.status_message = format!("{err:#}");
                self.push_activity_event(
                    ActivityEventKind::Error,
                    "Diff preview failed",
                    self.status_message.clone(),
                    Some(self.session.id.clone()),
                );
            }
        }
        cx.notify();
    }

    pub fn confirm_code_block_apply_action(&mut self, cx: &mut Context<Self>) {
        let Some((rel_path, code, _)) = self.aux_ui.pending_code_apply_preview.take() else {
            return;
        };
        let ws = self.active_workspace_dir();
        match file_browser::write_code_block_to_workspace(&ws, &rel_path, &code) {
            Ok(_) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("已应用修改到 {rel_path}")
                } else {
                    format!("Applied code block to {rel_path}")
                };
                self.push_activity_event(
                    ActivityEventKind::Success,
                    format!("Applied {rel_path}"),
                    self.status_message.clone(),
                    Some(self.session.id.clone()),
                );
                self.invalidate_workspace_file_cache();
                self.refresh_review(cx);
            }
            Err(err) => {
                self.status_message = format!("{err:#}");
                self.push_activity_event(
                    ActivityEventKind::Error,
                    format!("Apply failed: {rel_path}"),
                    self.status_message.clone(),
                    Some(self.session.id.clone()),
                );
            }
        }
        cx.notify();
    }

    // ── Wave 15: Branch Rename / Delete / Rebase & Commit Prefixes ───────

    pub fn apply_commit_prefix_action(
        &mut self,
        prefix: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self
            .review_ui
            .review_commit_input
            .read(cx)
            .value()
            .to_string();
        let next = review::apply_conventional_commit_prefix(&cur, prefix);
        self.review_ui.review_commit_input.update(cx, |inp, cx| {
            inp.set_value(next, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    pub fn rename_current_branch_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let new_name = self
            .review_ui
            .review_rename_branch_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if new_name.is_empty() {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let win = window.window_handle();
        let worker = self
            .runtime
            .spawn(async move { review::rename_current_branch(&ws, &new_name).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.review_ui.review_action_busy = false;
                    match res {
                        Ok(Ok(name)) => {
                            this.review_ui
                                .review_rename_branch_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.status_message = format!("Renamed branch -> {name}");
                            this.push_activity_event(
                                ActivityEventKind::Success,
                                "Branch renamed",
                                this.status_message.clone(),
                                Some(this.session.id.clone()),
                            );
                            this.refresh_review(cx);
                        }
                        Ok(Err(err)) => this.review.error = Some(format!("{err:#}")),
                        Err(err) => this.review.error = Some(format!("Task error: {err}")),
                    }
                    this.notify_review(cx);
                });
            });
        })
        .detach();
    }

    pub fn delete_local_branch_action(
        &mut self,
        branch: String,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let b_log = branch.clone();
        self.review_ui.review_action_busy = true;
        let worker = self
            .runtime
            .spawn(async move { review::delete_local_branch(&ws, &branch, force).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(_)) => {
                        this.status_message = format!("Deleted branch {b_log}");
                        this.push_activity_event(
                            ActivityEventKind::Info,
                            "Branch deleted",
                            this.status_message.clone(),
                            None,
                        );
                        this.refresh_review(cx);
                    }
                    Ok(Err(err)) => this.review.error = Some(format!("{err:#}")),
                    Err(err) => this.review.error = Some(format!("Task error: {err}")),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn rebase_onto_branch_action(&mut self, target_ref: String, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        let target_log = target_ref.clone();
        self.review_ui.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            let res = review::rebase_onto_branch(&ws, &target_ref).await;
            let in_prog = review::is_rebase_in_progress(&ws);
            (res, in_prog)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok((Ok(out), in_prog)) => {
                        this.review_ui.review_rebase_in_progress = in_prog;
                        this.status_message = if out.is_empty() {
                            format!("Rebased onto {target_log}")
                        } else {
                            out
                        };
                        this.push_activity_event(
                            ActivityEventKind::Success,
                            format!("Rebase -> {target_log}"),
                            this.status_message.clone(),
                            Some(this.session.id.clone()),
                        );
                        this.refresh_review(cx);
                    }
                    Ok((Err(err), in_prog)) => {
                        this.review_ui.review_rebase_in_progress = in_prog;
                        let msg = format!("{err:#}");
                        this.review.error = Some(msg.clone());
                        this.push_activity_event(
                            ActivityEventKind::Warning,
                            format!("Rebase onto {target_log}"),
                            msg,
                            Some(this.session.id.clone()),
                        );
                        this.refresh_review(cx);
                    }
                    Err(err) => this.review.error = Some(format!("Task error: {err}")),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    pub fn rebase_continue_or_abort_action(&mut self, abort: bool, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.review_ui.review_action_busy = true;
        let worker = self.runtime.spawn(async move {
            let res = review::rebase_continue_or_abort(&ws, abort).await;
            let in_prog = review::is_rebase_in_progress(&ws);
            (res, in_prog)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok((Ok(out), in_prog)) => {
                        this.review_ui.review_rebase_in_progress = in_prog;
                        this.status_message = if out.is_empty() {
                            if abort {
                                "Rebase aborted".to_string()
                            } else {
                                "Rebase continued".to_string()
                            }
                        } else {
                            out
                        };
                        this.refresh_review(cx);
                    }
                    Ok((Err(err), in_prog)) => {
                        this.review_ui.review_rebase_in_progress = in_prog;
                        this.review.error = Some(format!("{err:#}"));
                        this.refresh_review(cx);
                    }
                    Err(err) => this.review.error = Some(format!("Task error: {err}")),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }

    // ── Wave 15: GitHub Jobs / Cancel / Issue Edit / PR Checkout ─────────

    pub fn inspect_gh_workflow_jobs_action(&mut self, run_id: u64, cx: &mut Context<Self>) {
        if self.gh.gh_wf_jobs_target == Some(run_id) {
            self.gh.gh_wf_jobs_target = None;
            self.gh.gh_wf_jobs.clear();
            self.notify_review(cx);
            return;
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        self.gh.gh_wf_jobs_target = Some(run_id);
        self.gh.gh_wf_jobs.clear();
        self.gh.gh_loading = true;
        let worker = self
            .runtime
            .spawn_blocking(move || github::fetch_workflow_run_jobs(&ws, run_id, &proxy));
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(jobs)) => this.gh.gh_wf_jobs = jobs,
                    Ok(Err(err)) => this.gh.gh_error = format!("Jobs fetch failed: {err:#}"),
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                this.notify_review(cx);
            });
        })
        .detach();
    }
}
