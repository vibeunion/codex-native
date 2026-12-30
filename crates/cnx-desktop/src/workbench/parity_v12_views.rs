//! Pure-Rust + GPUI Above-Composer & Inspector Surfaces (Zero Embedded Browser Views):
//! - Active Background Commands Control Strip (`#active-bg-commands-bar`)
//! - Lifecycle Hooks SHA-256 Trust Banner & `/hooks` Inspector (`#hooks-trust-inspector`)
//! - `/presets` 10-Slot Numbered Reusable Prompt Popover (`#presets-slots-popover`)
//! - Side-by-Side / Tabbed Live Subagent Transcripts Inspector (`#subagent-transcripts-inspector`)

use super::*;

impl PiDesktopApp {
    pub(super) fn render_active_bg_commands_bar(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.session.messages.is_empty() {
            return None;
        }
        let normalize_ws_path = |raw: &str| -> String {
            let trimmed = raw.trim().trim_start_matches(r"\\?\").replace('\\', "/");
            let stripped = trimmed.trim_end_matches('/');
            if cfg!(windows) {
                stripped.to_lowercase()
            } else {
                stripped.to_string()
            }
        };
        let active_ws_norm = normalize_ws_path(&self.active_workspace_dir().to_string_lossy());
        let running_procs: Vec<cnx_runtime::process_manager::ProcessSnapshot> = self
            .dev_preview
            .agent_process_manager
            .list_processes()
            .into_iter()
            .filter(|p| {
                if !p.running {
                    return false;
                }
                let cwd_norm = normalize_ws_path(&p.cwd);
                if cwd_norm.is_empty() || active_ws_norm.is_empty() {
                    return false;
                }
                cwd_norm == active_ws_norm
                    || cwd_norm
                        .strip_prefix(&active_ws_norm)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .collect();
        if running_procs.is_empty() {
            return None;
        }
        let now_ms = (desktop_state::now() as i64).saturating_mul(1000);
        let count = running_procs.len();

        Some(
            div()
                .id("active-bg-commands-bar")
                .w(target_width)
                .max_w_full()
                .mb_2()
                .px_3()
                .py_2()
                .rounded(px(10.))
                .border_1()
                .border_color(rgba(c.card_border))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    Icon::new(Glyph::SquareTerminal)
                                        .size(px(13.))
                                        .text_color(rgb(c.accent_green)),
                                )
                                .child(
                                    div()
                                        .text_size(self.ui_text(12.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .child(if self.language == Language::Chinese {
                                            format!("活动后台命令 ({count})")
                                        } else {
                                            format!("Active Background Commands ({count})")
                                        }),
                                ),
                        )
                        .child(
                            Button::new("bg-cmd-open-term")
                                .ghost()
                                .xsmall()
                                .child(self.tr("切换终端面板", "Toggle Terminal"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_terminal(cx);
                                })),
                        ),
                )
                .children(running_procs.into_iter().take(4).map(|proc_snap| {
                    let pid = proc_snap.id.clone();
                    let stop_id = pid.clone();
                    let elapsed_s =
                        ((now_ms.saturating_sub(proc_snap.started_at_ms)) / 1000).max(0);
                    let cmd_short: String = proc_snap
                        .command
                        .lines()
                        .next()
                        .unwrap_or(&proc_snap.command)
                        .chars()
                        .take(58)
                        .collect();
                    let last_out: String = proc_snap
                        .recent_output
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("")
                        .trim()
                        .chars()
                        .take(48)
                        .collect();
                    div()
                        .id(format!("bg-cmd-row-{pid}"))
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .bg(rgb(c.root_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .text_color(rgb(c.link))
                                        .child(format!("{pid} · {elapsed_s}s")),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(self.ui_text(11.5))
                                        .text_color(rgb(c.text_primary))
                                        .child(cmd_short),
                                )
                                .when(!last_out.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(format!("↳ {last_out}")),
                                    )
                                }),
                        )
                        .child(
                            Button::new(format!("bg-cmd-stop-{pid}"))
                                .secondary()
                                .xsmall()
                                .child(self.tr("停止", "Stop"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.stop_background_exec_process_action(stop_id.clone(), cx);
                                })),
                        )
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_hooks_trust_banner_and_inspector(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entries = self.cached_hook_trust_entries(cx);
        let pending_count = entries
            .iter()
            .filter(|e| matches!(e.status, cnx_runtime::HookTrustStatus::NeedsReview { .. }))
            .count();
        if pending_count == 0 && !self.aux_ui.hooks_inspector_open {
            return None;
        }

        if !self.aux_ui.hooks_inspector_open {
            return Some(
                div()
                    .id("hooks-untrusted-warning-banner")
                    .w(target_width)
                    .max_w_full()
                    .mb_2()
                    .px_3()
                    .py_2()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(c.workflow_active))
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(self.ui_text(12.))
                            .text_color(rgb(c.workflow_active))
                            .child(if self.language == Language::Chinese {
                                format!(
                                    "检测到 {pending_count} 条新增或磁盘已变更的工作区/插件 Hook（SHA-256 未授权前自动跳过执行）"
                                )
                            } else {
                                format!(
                                    "{pending_count} new or modified workspace/plugin hook(s) skipped until SHA-256 hash is trusted"
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("open-hooks-review-btn")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr("审查 Hook (/hooks)", "Review Hooks (/hooks)"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.aux_ui.hooks_inspector_open = true;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("trust-all-hooks-quick-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("全部信任", "Trust All"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trust_all_pending_hooks_action(cx);
                                    })),
                            ),
                    )
                    .into_any_element(),
            );
        }

        Some(
            div()
                .id("hooks-trust-inspector")
                .w(target_width)
                .max_w_full()
                .mb_2()
                .p_3()
                .rounded(px(10.))
                .border_1()
                .border_color(rgba(c.card_border))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .font_semibold()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "生命周期钩子 SHA-256 信任审查器 (/hooks)",
                                    "Lifecycle Hooks SHA-256 Trust Browser (/hooks)",
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .when(pending_count > 0, |bar| {
                                    bar.child(
                                        Button::new("hooks-inspector-trust-all")
                                            .secondary()
                                            .xsmall()
                                            .child(self.tr("全部批准", "Trust All Pending"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.trust_all_pending_hooks_action(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("hooks-inspector-close")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("关闭", "Close"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.aux_ui.hooks_inspector_open = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .when(entries.is_empty(), |card| {
                    card.child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "当前未发现任何系统、全局、插件或项目 .codex/hooks.json 钩子。",
                                "No system, global, plugin, or workspace .codex/hooks.json hooks configured.",
                            )),
                    )
                })
                .children(entries.iter().cloned().enumerate().map(|(idx, entry)| {
                    let key = entry.trust_key.clone();
                    let src_lbl = if self.language == Language::Chinese {
                        entry.hook.source_kind.label_zh()
                    } else {
                        entry.hook.source_kind.label_en()
                    };
                    let cmd_preview = if entry.hook.kind == cnx_runtime::HookKind::McpTool {
                        format!(
                            "mcp_tool: {}.{}",
                            entry.hook.mcp_server.as_deref().unwrap_or(""),
                            entry.hook.mcp_tool.as_deref().unwrap_or("")
                        )
                    } else {
                        entry.hook.command.chars().take(72).collect()
                    };
                    let (badge_txt, badge_color, action_btn) = match entry.status {
                        cnx_runtime::HookTrustStatus::ManagedTrusted => (
                            self.tr("托管策略已锁定", "Managed Policy").to_string(),
                            rgb(c.accent_green),
                            None,
                        ),
                        cnx_runtime::HookTrustStatus::BlockedByManagedOnlyPolicy => (
                            self.tr("被托管策略禁用", "Blocked by Policy").to_string(),
                            rgba(c.foreground_subtle),
                            None,
                        ),
                        cnx_runtime::HookTrustStatus::Trusted { hash } => {
                            let short_h = hash[..10.min(hash.len())].to_string();
                            let revoke_btn = if entry.hook.source_kind.requires_hash_trust() {
                                let k = key.clone();
                                Some(
                                    Button::new(format!("hook-revoke-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("撤销信任", "Revoke"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.revoke_hook_hash_trust_action(k.clone(), cx);
                                        }))
                                        .into_any_element(),
                                )
                            } else {
                                None
                            };
                            (
                                format!("Trusted · {short_h}"),
                                rgb(c.accent_green),
                                revoke_btn,
                            )
                        }
                        cnx_runtime::HookTrustStatus::NeedsReview {
                            current_hash,
                            previous_hash,
                        } => {
                            let short_h = current_hash[..10.min(current_hash.len())].to_string();
                            let tag = if previous_hash.is_some() {
                                format!(
                                    "{} · {short_h}",
                                    self.tr("磁盘已修改·待重审", "Modified · Needs Re-Trust")
                                )
                            } else {
                                format!(
                                    "{} · {short_h}",
                                    self.tr("未信任·已跳过", "Untrusted · Skipped")
                                )
                            };
                            let k = key.clone();
                            let h_full = current_hash;
                            let btn = Button::new(format!("hook-trust-{idx}"))
                                .secondary()
                                .xsmall()
                                .child(self.tr("信任此哈希", "Trust Hash"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.trust_single_hook_hash_action(
                                        k.clone(),
                                        h_full.clone(),
                                        cx,
                                    );
                                }))
                                .into_any_element();
                            (tag, rgb(c.workflow_active), Some(btn))
                        }
                    };

                    div()
                        .px_2()
                        .py_1p5()
                        .rounded(px(6.))
                        .bg(rgb(c.root_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .v_flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(self.ui_text(12.))
                                                .font_semibold()
                                                .text_color(rgb(c.text_primary))
                                                .child(format!(
                                                    "{} [{}]",
                                                    entry.hook.name,
                                                    entry.hook.event.label_en()
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(badge_color)
                                                .child(format!("{src_lbl} · {badge_txt}")),
                                        ),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(cmd_preview),
                                ),
                        )
                        .when_some(action_btn, |row, btn| row.child(btn))
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_presets_popover(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.aux_ui.presets_popover_open {
            return None;
        }
        let slots = if self.preferences.prompt_presets.is_empty() {
            desktop_state::default_prompt_presets()
        } else {
            self.preferences.prompt_presets.clone()
        };

        Some(
            div()
                .id("presets-slots-popover")
                .w(target_width)
                .max_w_full()
                .mb_2()
                .p_3()
                .rounded(px(10.))
                .border_1()
                .border_color(rgba(c.card_border))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap_1p5()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .font_semibold()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "快捷提示词与命令槽位 (/presets 1..0)",
                                    "Reusable Prompt & Slash Command Presets (/presets 1..0)",
                                )),
                        )
                        .child(
                            Button::new("presets-popover-close")
                                .ghost()
                                .xsmall()
                                .child(self.tr("关闭", "Close"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.aux_ui.presets_popover_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .children(slots.into_iter().map(|item| {
                    let s = item.slot;
                    let preview: String = item.prompt.chars().take(68).collect();
                    div()
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .bg(rgb(c.root_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .bg(rgb(c.card_bg))
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .text_color(rgb(c.link))
                                        .child(format!("#{s}")),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(self.ui_text(12.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(item.label),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(preview),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new(format!("preset-use-{s}"))
                                        .secondary()
                                        .xsmall()
                                        .child(self.tr("填入", "Use"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_prompt_preset_slot_action(s, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("preset-save-{s}"))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("存草稿", "Save Draft"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.save_current_draft_as_preset_slot_action(s, cx);
                                        })),
                                ),
                        )
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_subagent_transcripts_inspector(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let live_wf_nodes: Vec<(String, String)> = self
            .task_states
            .get(&self.session.id)
            .map(|state| {
                state
                    .workflows
                    .iter()
                    .flat_map(|wf| wf.stages.iter())
                    .flat_map(|st| st.nodes.iter())
                    .filter(|n| {
                        n.kind == cnx_protocol::workflow::NodeKind::Agent
                            && n.status == cnx_protocol::workflow::Status::Running
                    })
                    .map(|n| {
                        let wid = n.worker_id.clone().unwrap_or_else(|| n.id.clone());
                        (wid, n.label.clone())
                    })
                    .collect()
            })
            .unwrap_or_default();

        if !self.aux_ui.subagent_inspector_open {
            let active_subagent_count = live_wf_nodes.len();
            if active_subagent_count == 0 {
                return None;
            }
            let chips: Vec<(String, String)> = live_wf_nodes.into_iter().take(4).collect();
            return Some(
                div()
                    .id("active-subagents-live-bar")
                    .w(target_width)
                    .max_w_full()
                    .mb_2()
                    .px_3()
                    .py_2()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(Icon::new(Glyph::Bot).size(px(13.)).text_color(rgb(c.link)))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(if self.language == Language::Chinese {
                                        format!("活跃子智能体 ({active_subagent_count})")
                                    } else {
                                        format!("Active Subagents ({active_subagent_count})")
                                    }),
                            )
                            .children(chips.into_iter().map(|(wid, lbl)| {
                                Button::new(format!("live-sub-open-{wid}"))
                                    .ghost()
                                    .xsmall()
                                    .child(lbl)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.aux_ui.selected_subagent_worker_id = Some(wid.clone());
                                        this.aux_ui.subagent_inspector_open = true;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("live-subagents-expand")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("展开面板 (/subagents)", "Expand (/subagents)"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.aux_ui.subagent_inspector_open = true;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("live-subagents-stop-all")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr("全部停止", "Stop All"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stop_all_active_subagents_action(cx);
                                    })),
                            ),
                    )
                    .into_any_element(),
            );
        }

        let runs = self.cached_persisted_subagent_runs(cx);
        let persisted_running_cnt = runs
            .iter()
            .filter(|r| {
                r.status.eq_ignore_ascii_case("running")
                    && (r.parent_session_id.is_empty() || r.parent_session_id == self.session.id)
            })
            .count();
        let active_subagent_count = live_wf_nodes.len().max(persisted_running_cnt);

        let active_run = self
            .aux_ui
            .selected_subagent_worker_id
            .as_deref()
            .and_then(|id| runs.iter().find(|r| r.worker_id == id))
            .or_else(|| runs.first())
            .cloned();

        Some(
            div()
                .id("subagent-transcripts-inspector")
                .w(target_width)
                .max_w_full()
                .mb_2()
                .p_3()
                .rounded(px(10.))
                .border_1()
                .border_color(rgba(c.card_border))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .font_semibold()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "子智能体并排轨迹检视器 (/subagents)",
                                    "Subagent Transcripts Inspector (/subagents)",
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .when(active_subagent_count > 0, |bar| {
                                    bar.child(
                                        Button::new("subagent-inspector-stop-all")
                                            .secondary()
                                            .xsmall()
                                            .child(self.tr("全部停止", "Stop All"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.stop_all_active_subagents_action(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("subagent-inspector-close")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("关闭", "Close"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.aux_ui.subagent_inspector_open = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .when(runs.is_empty(), |card| {
                    card.child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "暂无子智能体运行记录（支持从 ~/.codex/agents/*.toml 与 .codex/agents/*.toml 自动加载角色并在执行时实时写入轨迹）。",
                                "No subagent transcripts recorded yet (custom roles load automatically from ~/.codex/agents/*.toml and .codex/agents/*.toml).",
                            )),
                    )
                })
                .when(!runs.is_empty(), |card| {
                    let selected_wid = active_run
                        .as_ref()
                        .map(|r| r.worker_id.clone())
                        .unwrap_or_default();
                    card.child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_1()
                            .children(runs.iter().map(|run| {
                                let wid = run.worker_id.clone();
                                let is_sel = wid == selected_wid;
                                let title = if run.label.trim().is_empty() {
                                    wid.clone()
                                } else {
                                    format!("{} ({})", run.label, run.status)
                                };
                                Button::new(format!("sub-tab-{wid}"))
                                    .xsmall()
                                    .selected(is_sel)
                                    .ghost()
                                    .child(title)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.aux_ui.selected_subagent_worker_id = Some(wid.clone());
                                        cx.notify();
                                    }))
                            })),
                    )
                })
                .when_some(active_run, |card, run| {
                    let meta_line = format!(
                        "worker: {} · model: {} · status: {}{}{}",
                        run.worker_id,
                        if run.model.is_empty() { "default" } else { &run.model },
                        if run.status.is_empty() { "completed" } else { &run.status },
                        run.profile_name
                            .as_deref()
                            .map(|p| format!(" · profile: {p}"))
                            .unwrap_or_default(),
                        run.branch_name
                            .as_deref()
                            .map(|b| format!(" · worktree: {b}"))
                            .unwrap_or_default(),
                    );
                    card.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.link))
                            .child(meta_line),
                    )
                    .child(
                        div()
                            .id("subagent-transcript-scroll")
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .p_2()
                            .rounded(px(6.))
                            .bg(rgb(c.root_bg))
                            .v_flex()
                            .gap_1p5()
                            .children(
                                run.messages
                                    .into_iter()
                                    .filter(|m| m.role != cnx_runtime::Role::System)
                                    .enumerate()
                                    .map(|(m_idx, msg)| {
                                        let role_tag = match msg.role {
                                            cnx_runtime::Role::User => "Prompt",
                                            cnx_runtime::Role::Assistant => "Subagent",
                                            cnx_runtime::Role::Tool => "Tool",
                                            cnx_runtime::Role::System => "System",
                                        };
                                        let excerpt: String =
                                            msg.content.trim().chars().take(600).collect();
                                        div()
                                            .id(format!("sub-msg-{m_idx}"))
                                            .v_flex()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_semibold()
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(role_tag),
                                            )
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(11.5))
                                                    .text_color(rgb(c.text_primary))
                                                    .child(if excerpt.is_empty() {
                                                        "[tool call]".to_string()
                                                    } else {
                                                        excerpt
                                                    }),
                                            )
                                    }),
                            ),
                    )
                })
                .into_any_element(),
        )
    }
}
