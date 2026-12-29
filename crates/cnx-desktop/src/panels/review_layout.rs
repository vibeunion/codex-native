use super::*;
use crate::ui_state::PinnedInspectorTab;

impl PiDesktopApp {
    pub fn detach_side_pane_to_window(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.side_pane_detached {
            return;
        }
        self.review_ui.review_visible = true;
        self.review_ui.side_pane_detached = true;
        if self.overlay_ui.focused_island_index == 2 {
            self.overlay_ui.focused_island_index = 0;
        }
        let app_ent = cx.entity();
        let lang = self.language;
        crate::popout_window::open_detached_dock_window(
            app_ent,
            crate::popout_window::DetachedDockKind::SidePane,
            lang,
            cx,
        );
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn dock_back_side_pane(&mut self, cx: &mut Context<Self>) {
        self.review_ui.side_pane_detached = false;
        self.review_ui.review_visible = true;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_detach_side_pane_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.side_pane_detached {
            self.dock_back_side_pane(cx);
        } else {
            self.detach_side_pane_to_window(cx);
        }
    }

    pub fn detach_terminal_to_window(&mut self, cx: &mut Context<Self>) {
        if self.terminal_ui.terminal_detached {
            return;
        }
        self.terminal_ui.terminal_visible = true;
        if !self.pty_manager.show_agent_logs {
            let cwd = self.active_workspace_dir();
            let _ = self.pty_manager.ensure_tab(&cwd);
            self.sync_terminal_workspaces(cx);
            self.start_pty_poller(cx);
        }
        self.terminal_ui.terminal_detached = true;
        if self.overlay_ui.focused_island_index == 1 {
            self.overlay_ui.focused_island_index = 0;
        }
        let app_ent = cx.entity();
        let lang = self.language;
        crate::popout_window::open_detached_dock_window(
            app_ent,
            crate::popout_window::DetachedDockKind::Terminal,
            lang,
            cx,
        );
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn dock_back_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal_ui.terminal_detached = false;
        self.terminal_ui.terminal_visible = true;
        self.start_pty_poller(cx);
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_detach_terminal_action(&mut self, cx: &mut Context<Self>) {
        if self.terminal_ui.terminal_detached {
            self.dock_back_terminal(cx);
        } else {
            self.detach_terminal_to_window(cx);
        }
    }

    /// Cycles keyboard focus across the 3 docked workbench islands:
    /// `0` = `ConversationIsland`, `1` = `TerminalIsland`, `2` = `SidePaneIsland`.
    /// If only `ConversationIsland` is docked open, pressing the shortcut opens & focuses
    /// `TerminalIsland` (`delta > 0`) or `SidePaneIsland` (`delta < 0`) so navigation is immediate.
    pub fn cycle_workspace_island_focus(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.show_settings {
            self.settings_ui.show_settings = false;
        }
        let vp_w = crate::window_geometry::effective_viewport_size(window).width;
        let mut available: Vec<u8> = vec![0];
        if self.is_terminal_docked_open() {
            available.push(1);
        }
        if self.is_side_pane_docked_open(vp_w) || self.is_side_pane_narrow_docked_open(vp_w) {
            available.push(2);
        }
        let target_island = if available.len() <= 1 {
            if delta >= 0 && !self.terminal_ui.terminal_detached {
                self.terminal_ui.terminal_visible = true;
                if !self.pty_manager.show_agent_logs {
                    let cwd = self.active_workspace_dir();
                    let _ = self.pty_manager.ensure_tab(&cwd);
                    self.sync_terminal_workspaces(cx);
                    self.start_pty_poller(cx);
                }
                1
            } else if !self.review_ui.side_pane_detached {
                self.review_ui.review_visible = true;
                self.refresh_review(cx);
                2
            } else {
                0
            }
        } else {
            // Detect currently focused island from live GPUI focus handles, falling back to state
            let live_island = if self.terminal_ui.terminal_workspaces.iter().any(|ws| {
                let mut panes = Vec::new();
                ws.root.collect_panes(&mut panes);
                panes
                    .into_iter()
                    .any(|p| p.focus.as_ref().is_some_and(|fh| fh.is_focused(window)))
            }) {
                1
            } else if self.review_ui.side_pane_focus.is_focused(window)
                || self
                    .review_ui
                    .review_search
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            {
                2
            } else if self
                .input_state
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            {
                0
            } else {
                self.overlay_ui.focused_island_index
            };
            let pos = available
                .iter()
                .position(|&idx| idx == live_island)
                .unwrap_or(0) as isize;
            let len = available.len() as isize;
            let next_pos = ((pos + delta).rem_euclid(len)) as usize;
            available[next_pos]
        };

        self.overlay_ui.focused_island_index = target_island;
        match target_island {
            0 => {
                self.input_state.update(cx, |inp, cx| inp.focus(window, cx));
            }
            1 => {
                self.sync_terminal_workspaces(cx);
                if let Some(active_gid) = self.terminal_ui.active_workspace_group_id.clone() {
                    if let Some(ws) = self
                        .terminal_ui
                        .terminal_workspaces
                        .iter()
                        .find(|w| w.group_id == active_gid)
                    {
                        let pid = ws.focused_pane().pane_id.clone();
                        self.focus_terminal_pane_action(&active_gid, &pid, Some(window), cx);
                    }
                } else {
                    self.terminal_ui.terminal_pty_focus.focus(window, cx);
                }
            }
            2 => {
                if self.overlay_ui.right_panel_tab == RightPanelTab::Diff {
                    self.review_ui
                        .review_search
                        .update(cx, |inp, cx| inp.focus(window, cx));
                } else {
                    self.review_ui.side_pane_focus.focus(window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn write_workbench_layout_into_preferences(
        &self,
        prefs: &mut cnx_app::desktop_state::Preferences,
    ) {
        use cnx_app::desktop_state::PersistedWorkspaceWorkbenchLayout;
        let ws_key = self.active_workspace_dir().display().to_string();
        if ws_key.trim().is_empty() {
            return;
        }
        let active_terminal_workspace_index = self
            .terminal_ui
            .active_workspace_group_id
            .as_deref()
            .and_then(|gid| {
                self.terminal_ui
                    .terminal_workspaces
                    .iter()
                    .position(|w| w.group_id == gid)
            })
            .unwrap_or(0);
        let pty_tabs = &self.pty_manager.tabs;
        let lookup_cwd = |pty_tab_id: &str| -> Option<String> {
            pty_tabs
                .iter()
                .find(|t| t.id == pty_tab_id)
                .map(|t| t.display_cwd().display().to_string())
        };
        let terminal_workspaces = self
            .terminal_ui
            .terminal_workspaces
            .iter()
            .take(12)
            .map(|ws| ws.to_persisted(&lookup_cwd))
            .collect();
        let pinned_inspector_tabs = self
            .overlay_ui
            .pinned_inspector_tabs
            .iter()
            .take(20)
            .map(PinnedInspectorTab::to_persisted)
            .collect();

        let snapshot = PersistedWorkspaceWorkbenchLayout {
            review_visible: self.review_ui.review_visible,
            side_pane_detached: self.review_ui.side_pane_detached,
            right_panel_tab_key: crate::ui_state::right_panel_tab_to_key(
                self.overlay_ui.right_panel_tab,
            )
            .to_string(),
            terminal_visible: self.terminal_ui.terminal_visible,
            terminal_detached: self.terminal_ui.terminal_detached,
            terminal_tools_drawer_open: self.terminal_ui.terminal_tools_drawer_open,
            active_terminal_workspace_index,
            terminal_workspaces,
            pinned_inspector_tabs,
            active_pinned_tab_id: self.overlay_ui.active_pinned_tab_id.clone(),
        };
        if prefs.workspace_workbench_layouts.len() >= 32
            && !prefs.workspace_workbench_layouts.contains_key(&ws_key)
        {
            if let Some(victim) = prefs.workspace_workbench_layouts.keys().next().cloned() {
                prefs.workspace_workbench_layouts.remove(&victim);
            }
        }
        prefs.workspace_workbench_layouts.insert(ws_key, snapshot);
    }

    pub(crate) fn snapshot_active_workspace_workbench_layout(&mut self) {
        let mut next_map = std::mem::take(&mut self.preferences.workspace_workbench_layouts);
        let mut scratch = cnx_app::desktop_state::Preferences {
            workspace_workbench_layouts: std::mem::take(&mut next_map),
            ..cnx_app::desktop_state::Preferences::default()
        };
        self.write_workbench_layout_into_preferences(&mut scratch);
        self.preferences.workspace_workbench_layouts = scratch.workspace_workbench_layouts;
    }

    pub(crate) fn restore_active_workspace_workbench_layout(
        &mut self,
        spawn_detached_windows: bool,
        cx: &mut Context<Self>,
    ) {
        let ws_dir = self.active_workspace_dir();
        let ws_key = ws_dir.display().to_string();
        let Some(saved) = self
            .preferences
            .workspace_workbench_layouts
            .get(&ws_key)
            .cloned()
        else {
            return;
        };

        self.overlay_ui.pinned_inspector_tabs = saved
            .pinned_inspector_tabs
            .iter()
            .map(PinnedInspectorTab::from_persisted)
            .collect();
        self.overlay_ui.active_pinned_tab_id = saved.active_pinned_tab_id.filter(|aid| {
            self.overlay_ui
                .pinned_inspector_tabs
                .iter()
                .any(|t| &t.id == aid)
        });
        if !saved.right_panel_tab_key.is_empty() {
            self.overlay_ui.right_panel_tab =
                crate::ui_state::right_panel_tab_from_key(&saved.right_panel_tab_key);
        }
        self.review_ui.review_visible = saved.review_visible || saved.side_pane_detached;
        self.terminal_ui.terminal_visible = saved.terminal_visible || saved.terminal_detached;
        self.terminal_ui.terminal_tools_drawer_open = saved.terminal_tools_drawer_open;

        // Reconstruct persisted binary split terminal workspaces when terminal is active in GUI mode
        if spawn_detached_windows
            && self.terminal_ui.terminal_visible
            && !self.pty_manager.show_agent_logs
            && self.terminal_ui.terminal_workspaces.is_empty()
        {
            let fallback_ws = ws_dir.clone();
            let mut next_seq = self.terminal_ui.next_terminal_seq;
            let mut restored_workspaces = Vec::new();
            for (ws_idx, saved_ws) in saved.terminal_workspaces.iter().enumerate() {
                let root_opt = crate::terminal_split::TerminalSplitNode::from_persisted(
                    &saved_ws.root,
                    0,
                    &mut next_seq,
                    &mut |cwd_opt, pane_seq| {
                        let target_dir = cwd_opt
                            .map(std::path::PathBuf::from)
                            .filter(|p| p.is_dir())
                            .unwrap_or_else(|| fallback_ws.clone());
                        let opened = self.pty_manager.open_tab(&target_dir).ok()?;
                        let tab_id = opened.id.clone();
                        let focus = cx.focus_handle();
                        Some(crate::terminal_split::TerminalPaneRuntime::new(
                            format!("term-pane-{pane_seq}"),
                            tab_id,
                            focus,
                        ))
                    },
                );
                if let Some(root) = root_opt {
                    let mut leaf_panes = Vec::new();
                    root.collect_panes(&mut leaf_panes);
                    let focus_idx = saved_ws
                        .focused_leaf_index
                        .min(leaf_panes.len().saturating_sub(1));
                    let focused_pane_id = leaf_panes
                        .get(focus_idx)
                        .map(|p| p.pane_id.clone())
                        .unwrap_or_else(|| root.first_pane().pane_id.clone());
                    let group_id = format!("term-ws-restored-{ws_idx}-{next_seq}");
                    next_seq = next_seq.saturating_add(1);
                    restored_workspaces.push(crate::terminal_split::TerminalWorkspaceTab {
                        group_id,
                        root,
                        focused_pane_id,
                    });
                }
            }
            self.terminal_ui.next_terminal_seq = next_seq;
            if !restored_workspaces.is_empty() {
                let active_idx = saved
                    .active_terminal_workspace_index
                    .min(restored_workspaces.len() - 1);
                let active_gid = restored_workspaces[active_idx].group_id.clone();
                let active_pty_id = restored_workspaces[active_idx]
                    .focused_pane()
                    .pty_tab_id
                    .clone();
                self.terminal_ui.terminal_workspaces = restored_workspaces;
                self.terminal_ui.active_workspace_group_id = Some(active_gid);
                self.pty_manager.active_tab_id = Some(active_pty_id);
                self.start_pty_poller(cx);
            } else if self.pty_manager.ensure_tab(&ws_dir).is_ok() {
                self.sync_terminal_workspaces(cx);
                self.start_pty_poller(cx);
            }
        }

        if self.review_ui.review_visible {
            self.refresh_review(cx);
        }
        if let Some(active_pin) = self.overlay_ui.active_pinned_tab_id.clone() {
            self.activate_pinned_inspector_tab(&active_pin, cx);
        }

        if spawn_detached_windows {
            if saved.side_pane_detached {
                self.review_ui.side_pane_detached = false;
                self.detach_side_pane_to_window(cx);
            }
            if saved.terminal_detached {
                self.terminal_ui.terminal_detached = false;
                self.detach_terminal_to_window(cx);
            }
        } else {
            self.review_ui.side_pane_detached = saved.side_pane_detached;
            self.terminal_ui.terminal_detached = saved.terminal_detached;
        }
    }

    pub(crate) fn handle_detach_slash_command(
        &mut self,
        target: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let norm = target.unwrap_or("side").trim().to_ascii_lowercase();
        let ws = self.active_workspace_dir();
        let lang = self.language;
        match norm.as_str() {
            "" | "side" | "review" | "inspector" => {
                if self.review_ui.side_pane_detached {
                    self.dock_back_side_pane(cx);
                } else {
                    self.detach_side_pane_to_window(cx);
                }
            }
            "terminal" | "term" | "pty" => {
                if self.terminal_ui.terminal_detached {
                    self.dock_back_terminal(cx);
                } else {
                    self.detach_terminal_to_window(cx);
                }
            }
            "trajectory" | "trace" => {
                let weak = cx.entity().downgrade();
                let sid = self.session.id.clone();
                let rf = self.overlay_ui.trajectory_role_filter;
                crate::popout_window::open_popout_trajectory_live(weak, sid, rf, lang, cx);
            }
            "diff" => {
                crate::popout_window::open_popout_diff(ws, lang, cx);
            }
            "thread" | "chat" => {
                let weak = cx.entity().downgrade();
                let sid = self.session.id.clone();
                let title = self.session.title.clone();
                let msgs = self.session.messages.clone();
                let running = self.is_executing;
                crate::popout_window::open_popout_thread_live(
                    weak, sid, title, msgs, running, lang, cx,
                );
            }
            "dock" | "back" | "all" => {
                if self.review_ui.side_pane_detached {
                    self.dock_back_side_pane(cx);
                }
                if self.terminal_ui.terminal_detached {
                    self.dock_back_terminal(cx);
                }
            }
            _ => {
                self.detach_side_pane_to_window(cx);
            }
        }
    }

    pub(crate) fn preferences_with_workbench_layout(&self) -> cnx_app::desktop_state::Preferences {
        let mut preferences = self.preferences.clone();
        self.write_workbench_layout_into_preferences(&mut preferences);
        preferences
    }
}
