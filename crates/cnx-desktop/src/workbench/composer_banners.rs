use super::*;
#[path = "plan_card.rs"]
mod plan_card;

impl PiDesktopApp {
    pub(super) fn render_storage_error_banner(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.persistence.storage_error.is_empty() {
            return None;
        }
        let read_failed = self.persistence.storage_read_failed;
        let details_open = self.persistence.storage_error_details_open;
        let low_il = cnx_protocol::paths::is_current_process_low_integrity();
        let session_durable = self.persistence.save_worker.is_last_session_durable();
        let summary = if read_failed {
            self.tr(
                "历史记录读取失败，已暂停写入以保护现有数据",
                "History could not be read; writes are paused to protect existing data",
            )
        } else if low_il {
            self.tr(
                "检测到应用正以 Windows 低完整性受限模式运行，写入受阻（请提权修复目录权限后重启）",
                "App is running at Windows Low Integrity; disk writes are restricted (repair permissions & restart)",
            )
        } else if !session_durable {
            self.tr(
                "会话与设置写入磁盘失败，关闭窗口后当前对话可能丢失（请先导出对话或重试）",
                "Session and settings could not be written to disk; current chat may be lost on close",
            )
        } else {
            self.tr(
                "设置保存失败，不影响当前对话",
                "Settings could not be saved; conversations are still available",
            )
        };
        let detail_text = self.persistence.storage_error.clone();
        Some(
            div()
                .id("workbench-storage-error-banner")
                .px_3()
                .py_1p5()
                .v_flex()
                .gap_1()
                .border_b_1()
                .border_color(rgba(colors.card_border))
                .text_size(px(12.))
                .text_color(rgb(colors.workflow_error))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().min_w_0().flex_1().truncate().child(summary))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .child(
                                    Button::new("toggle-storage-error-details-btn")
                                        .ghost()
                                        .xsmall()
                                        .child(if details_open {
                                            self.tr("收起详情", "Hide details")
                                        } else {
                                            self.tr("详情", "Details")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.persistence.storage_error_details_open =
                                                !this.persistence.storage_error_details_open;
                                            cx.notify();
                                        })),
                                )
                                .when(low_il, |row| {
                                    row.child(
                                        Button::new("repair-win-integrity-btn")
                                            .primary()
                                            .xsmall()
                                            .accessibility_label(
                                                self.tr("提权修复权限", "Repair Permissions"),
                                            )
                                            .child(self.tr("提权修复权限", "Repair Permissions"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.repair_windows_app_integrity_action(cx);
                                            })),
                                    )
                                })
                                .when(!read_failed, |row| {
                                    row.child(
                                        Button::new("retry-storage-save-btn")
                                            .outline()
                                            .xsmall()
                                            .accessibility_label(self.tr("重试保存", "Retry Save"))
                                            .child(self.tr("重试保存", "Retry"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.retry_persist_active_session_action(cx);
                                                this.focus_composer(window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("dismiss-storage-warn-btn")
                                        .ghost()
                                        .xsmall()
                                        .accessibility_label(self.tr("忽略保存提示", "Dismiss"))
                                        .child(self.tr("忽略", "Dismiss"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.dismiss_storage_warning_action(cx);
                                            this.focus_composer(window, cx);
                                        })),
                                ),
                        ),
                )
                .when(details_open, |banner| {
                    banner.child(
                        div()
                            .id("workbench-storage-error-details")
                            .w_full()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgb(colors.card_bg))
                            .px_2()
                            .py_1p5()
                            .text_size(px(11.))
                            .text_color(rgba(colors.foreground_subtle))
                            .child(detail_text),
                    )
                })
                .into_any_element(),
        )
    }

    pub(super) fn composer_user_question_card(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.active_pending_question().map(|pq| {
            let sid_submit = self.session.id.clone();
            let sid_cancel = self.session.id.clone();
            let is_zh = self.language == Language::Chinese;
            div()
                .id(format!("uq-card-{}", pq.id))
                .w(target_width)
                .max_w_full()
                .mb(px(8.))
                .p(px(12.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(c.link))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap(px(8.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Icon::new(Glyph::MessageCircle)
                                .size(px(15.))
                                .text_color(rgb(c.link)),
                        )
                        .child(
                            div()
                                .font_medium()
                                .text_size(self.ui_text(13.))
                                .child(self.tr("请确认选择以继续", "Clarification requested")),
                        ),
                )
                .children(pq.questions.iter().enumerate().map(|(q_idx, q)| {
                    let chosen = pq.selections.get(q_idx);
                    div()
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(self.ui_text(12.))
                                .font_medium()
                                .child(format!(
                                    "{}{}",
                                    q.question,
                                    if q.multi_select {
                                        if is_zh {
                                            " (可多选)"
                                        } else {
                                            " (multi-select)"
                                        }
                                    } else {
                                        ""
                                    }
                                )),
                        )
                        .child(div().h_flex().flex_wrap().gap(px(6.)).children(
                            q.options.iter().enumerate().map(|(o_idx, opt)| {
                                let is_selected =
                                    chosen.is_some_and(|set| set.contains(&opt.label));
                                let lbl = opt.label.clone();
                                let lbl_click = opt.label.clone();
                                let sid_opt = self.session.id.clone();
                                let mut btn = Button::new(format!("uq-opt-{q_idx}-{o_idx}"))
                                    .ghost()
                                    .small()
                                    .selected(is_selected)
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .child(lbl);
                                if let Some(desc) = &opt.description {
                                    btn = btn.tooltip(desc.clone());
                                }
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_user_question_option(
                                        &sid_opt,
                                        q_idx,
                                        lbl_click.clone(),
                                        cx,
                                    );
                                }))
                            }),
                        ))
                }))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&self.overlay_ui.user_question_input).h(px(30.))),
                        )
                        .child(
                            Button::new("uq-cancel")
                                .ghost()
                                .small()
                                .child(self.tr("取消", "Cancel"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cancel_user_question(&sid_cancel, cx);
                                })),
                        )
                        .child(
                            Button::new("uq-submit")
                                .primary()
                                .small()
                                .child(self.tr("确认提交", "Submit Answer"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.submit_user_question_response(&sid_submit, window, cx);
                                })),
                        ),
                )
                .into_any_element()
        })
    }

    pub(super) fn append_composer_dock_overlays(
        &self,
        dock: Div,
        target_width: Pixels,
        show_plan_approve_bar: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let dock = if self.overlay_ui.background_close_banner_visible
            && !self.preferences.background_close_notice_shown
        {
            dock.child(
                div()
                    .id("bg-close-daemon-notice-banner")
                    .w(target_width)
                    .max_w_full()
                    .mb(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(self.ui_text(12.))
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "已启用后台自动化守护：关闭主窗口后定时任务仍会在后台按期执行。",
                                "Background automation daemon is enabled: scheduled tasks keep running after window close.",
                            )),
                    )
                    .child(
                        Button::new("bg-close-daemon-ack-btn")
                            .ghost()
                            .xsmall()
                            .child(self.tr("知道了", "Got it"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preferences.background_close_notice_shown = true;
                                this.overlay_ui.background_close_banner_visible = false;
                                this.persist_active_session();
                                this.notify_composer(cx);
                                cx.notify();
                            })),
                    ),
            )
        } else {
            dock
        };

        let dock = if self.overlay_ui.crash_sentinel.safe_mode_recommended
            || self.overlay_ui.crash_sentinel.safe_mode_active
        {
            let active_safe = self.overlay_ui.crash_sentinel.safe_mode_active;
            let details_open = self.overlay_ui.crash_details_expanded;
            let is_zh = self.language == Language::Chinese;
            let unclean_exits = self.overlay_ui.crash_sentinel.unclean_exit_streak().max(1);
            let msg = if active_safe {
                self.tr(
                    "已启用安全恢复模式：仅本次运行临时跳过外部重型 MCP 自启与非信任钩子（不影响现有对话与文件）。",
                    "Safe Mode active: skipping heavy external MCP auto-launch and untrusted hooks for this run (chats and files unaffected).",
                )
                .to_string()
            } else if is_zh {
                if unclean_exits <= 1 {
                    "检测到上次运行异常退出，可展开详情排查原因或启用安全恢复模式。".to_string()
                } else {
                    format!(
                        "检测到连续 {unclean_exits} 次异常退出，可展开详情排查原因或启用安全恢复模式。"
                    )
                }
            } else if unclean_exits <= 1 {
                "Detected an unclean exit from the previous run; inspect details or enter Safe Mode."
                    .to_string()
            } else {
                format!(
                    "Detected {unclean_exits} consecutive unclean exits; inspect details or enter Safe Mode."
                )
            };
            let incidents = self.overlay_ui.crash_sentinel.recent_unclean_exits.clone();
            dock.child(
                div()
                    .id("safe-mode-recovery-banner")
                    .w(target_width)
                    .max_w_full()
                    .mb(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(c.workflow_error))
                    .bg(rgb(c.card_bg))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgb(c.text_primary))
                                    .child(msg),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .flex_shrink_0()
                                    .child(
                                        Button::new("safe-mode-details-btn")
                                            .ghost()
                                            .xsmall()
                                            .accessibility_label(if details_open {
                                                self.tr("收起退出详情", "Hide Exit Details")
                                            } else {
                                                self.tr("查看退出详情", "View Exit Details")
                                            })
                                            .child(if details_open {
                                                self.tr("收起详情", "Hide Details")
                                            } else {
                                                self.tr("查看详情", "Details")
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.overlay_ui.crash_details_expanded =
                                                    !this.overlay_ui.crash_details_expanded;
                                                this.notify_composer(cx);
                                                cx.notify();
                                            })),
                                    )
                                    .when(!active_safe, |row| {
                                        row.child(
                                            Button::new("safe-mode-enter-btn")
                                                .primary()
                                                .xsmall()
                                                .accessibility_label(
                                                    self.tr("启用安全模式", "Enter Safe Mode"),
                                                )
                                                .child(self.tr("启用安全模式", "Enter Safe Mode"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.enter_crash_safe_mode_action(cx);
                                                })),
                                        )
                                    })
                                    .when(active_safe, |row| {
                                        row.child(
                                            Button::new("safe-mode-exit-btn")
                                                .primary()
                                                .xsmall()
                                                .accessibility_label(self.tr(
                                                    "退出安全模式（恢复 MCP 与钩子）",
                                                    "Exit Safe Mode (Restore MCP & Hooks)",
                                                ))
                                                .child(self.tr(
                                                    "退出安全模式（恢复 MCP 与钩子）",
                                                    "Exit Safe Mode",
                                                ))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.exit_crash_safe_mode_action(cx);
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("safe-mode-copy-diag-btn")
                                            .outline()
                                            .xsmall()
                                            .accessibility_label(
                                                self.tr("复制崩溃诊断", "Copy Crash Report"),
                                            )
                                            .child(self.tr("复制崩溃诊断", "Copy Crash Report"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.copy_local_diagnostic_report_action(
                                                    window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("safe-mode-dismiss-btn")
                                            .ghost()
                                            .xsmall()
                                            .accessibility_label(
                                                self.tr("忽略异常退出提示", "Dismiss"),
                                            )
                                            .child(self.tr("忽略", "Dismiss"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.overlay_ui.crash_details_expanded = false;
                                                this.dismiss_crash_safe_mode_banner_action(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(details_open, |card| {
                        let scope_note = self.tr(
                            "安全恢复模式说明：仅在本次运行临时跳过外部重型 MCP 服务自启与非信任工作区钩子，不会删除、重置或修改任何现有对话、项目配置与本地文件。",
                            "Safe Mode scope: temporarily skips heavy external MCP auto-launch and untrusted workspace hooks for this run only; existing chats, project configs, and local files are never modified.",
                        );
                        card.child(
                            div()
                                .id("safe-mode-recovery-details")
                                .w_full()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(c.card_border))
                                .bg(rgba(c.card_user_bg))
                                .px(px(10.))
                                .py(px(8.))
                                .v_flex()
                                .gap(px(6.))
                                .text_size(self.ui_text(11.5))
                                .child(
                                    div()
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(scope_note),
                                )
                                .when(incidents.is_empty(), |panel| {
                                    panel.child(
                                        div().text_color(rgba(c.foreground_subtle)).child(self.tr(
                                            "当前异常计数来自升级前的旧版哨兵记录（当时未保存上下文明细）；后续异常退出将自动在此列出时间、工作区、会话与退出原因，并同步写入 logs/last-crash.log。",
                                            "This counter came from a legacy sentinel file without incident metadata; future unclean exits automatically record timestamp, workspace, session, and cause here and in logs/last-crash.log.",
                                        )),
                                    )
                                })
                                .children(incidents.into_iter().take(5).enumerate().map(
                                    |(idx, inc)| {
                                        let last_seen = cnx_app::crash_sentinel::format_epoch_utc(
                                            inc.last_seen_at_epoch_secs,
                                        );
                                        let ws = inc
                                            .workspace
                                            .as_deref()
                                            .unwrap_or_else(|| self.tr("未记录工作区", "Unknown workspace"));
                                        let sess = match (
                                            inc.session_title.as_deref(),
                                            inc.session_id.as_deref(),
                                        ) {
                                            (Some(title), Some(sid)) => {
                                                let short_id: String = sid.chars().take(8).collect();
                                                format!("{title} ({short_id})")
                                            }
                                            (Some(title), None) => title.to_string(),
                                            (None, Some(sid)) => sid.to_string(),
                                            (None, None) => {
                                                self.tr("未记录会话", "Unknown session").to_string()
                                            }
                                        };
                                        let exec_tag = if inc.was_executing {
                                            self.tr("对话执行中", "turn running")
                                        } else {
                                            self.tr("空闲状态", "idle")
                                        };
                                        let reason_text = match (is_zh, inc.reason_code.as_str()) {
                                            (true, "unlogged_forced_termination") => {
                                                "进程未经过正常退出或崩溃捕获即终止（可能为外部结束进程、系统休眠断电或宿主强制关闭）".to_string()
                                            }
                                            (true, "windows_console_signal" | "system_or_console_signal") => {
                                                format!("收到系统或控制台关闭信号：{}", inc.reason_summary)
                                            }
                                            (true, "windows_seh_exception") => {
                                                format!("原生 Windows SEH 异常：{}", inc.reason_summary)
                                            }
                                            (true, "rust_panic") => {
                                                format!("未捕获运行期 Panic：{}", inc.reason_summary)
                                            }
                                            (true, "os_crash_dump") => {
                                                format!("检测到系统崩溃转储：{}", inc.reason_summary)
                                            }
                                            _ => inc.reason_summary.clone(),
                                        };
                                        let header_line = if is_zh {
                                            format!(
                                                "#{} · 最后活动 {} · 工作区：{} · 会话：{}（{}）",
                                                idx + 1,
                                                last_seen,
                                                ws,
                                                sess,
                                                exec_tag
                                            )
                                        } else {
                                            format!(
                                                "#{} · Last active {} · Workspace: {} · Session: {} ({})",
                                                idx + 1,
                                                last_seen,
                                                ws,
                                                sess,
                                                exec_tag
                                            )
                                        };
                                        let reason_line = if is_zh {
                                            format!("原因：{reason_text}")
                                        } else {
                                            format!("Cause: {reason_text}")
                                        };
                                        div()
                                            .v_flex()
                                            .gap(px(2.))
                                            .pt(px(4.))
                                            .border_t_1()
                                            .border_color(rgba(c.card_border))
                                            .child(
                                                div()
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(header_line),
                                            )
                                            .child(
                                                div()
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(reason_line),
                                            )
                                    },
                                )),
                        )
                    }),
            )
        } else {
            dock
        };

        let dock = if let Some(qp) = self
            .task_states
            .get(&self.session.id)
            .and_then(|st| st.quota_pause.clone())
        {
            let now_ms = desktop_state::now().saturating_mul(1000);
            let countdown = qp.format_countdown(now_ms);
            let sid_toggle = self.session.id.clone();
            let sid_resume = self.session.id.clone();
            let sid_dismiss = self.session.id.clone();
            let headline = if self.language == Language::Chinese {
                if qp.auto_resumable {
                    format!("{} · 倒计时 {countdown} 后可续跑", qp.summary_zh)
                } else {
                    qp.summary_zh.clone()
                }
            } else if qp.auto_resumable {
                format!("{} · resets in {countdown}", qp.summary_en)
            } else {
                qp.summary_en.clone()
            };
            let auto_lbl = if qp.auto_resume_enabled {
                self.tr("到点自动续跑：开启", "Auto-Resume: ON")
            } else {
                self.tr("到点自动续跑：关闭", "Auto-Resume: OFF")
            };
            dock.child(
                div()
                    .id("quota-pause-countdown-card")
                    .w(target_width)
                    .max_w_full()
                    .mb(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(c.link))
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(self.ui_text(12.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(headline),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .when(qp.auto_resumable, |row| {
                                row.child(
                                    Button::new("quota-auto-resume-toggle")
                                        .ghost()
                                        .xsmall()
                                        .selected(qp.auto_resume_enabled)
                                        .child(auto_lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_quota_auto_resume_action(&sid_toggle, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("quota-resume-now-btn")
                                    .primary()
                                    .xsmall()
                                    .child(self.tr("立即续跑", "Resume Now"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.resume_quota_paused_session_now_action(
                                            &sid_resume,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("quota-dismiss-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("忽略", "Dismiss"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dismiss_quota_pause_card_action(&sid_dismiss, cx);
                                    })),
                            ),
                    ),
            )
        } else {
            dock
        };

        let dock = if let Some(audit) = self
            .overlay_ui
            .last_design_audit
            .as_ref()
            .filter(|r| !r.findings.is_empty())
        {
            let count = audit.findings.len();
            let summary = if self.language == Language::Chinese {
                format!("设计规范与无障碍巡检发现 {count} 项问题（硬编码色值 / 间距脱网 / 对比度或标签缺失）")
            } else {
                format!("Design-system & a11y audit found {count} issue(s) (tokens, grid spacing, contrast, or labels)")
            };
            dock.child(
                div()
                    .id("design-audit-summary-banner")
                    .w(target_width)
                    .max_w_full()
                    .mb(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(self.ui_text(12.))
                            .text_color(rgb(c.text_primary))
                            .child(summary),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Button::new("design-audit-autofix-btn")
                                    .primary()
                                    .xsmall()
                                    .child(self.tr("一键填入修复提示", "Prefill Fix Prompt"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run_workspace_design_audit_action(
                                            true,
                                            Some(window),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("design-audit-dismiss-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("关闭", "Dismiss"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.overlay_ui.last_design_audit = None;
                                        this.notify_composer(cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
        } else {
            dock
        };

        dock.when_some(
            self.overlay_ui.handoff_preflight_notice.clone(),
            |dock, notice| {
                dock.child(
                    div()
                        .id("worktree-handoff-preflight-banner")
                        .w(target_width)
                        .max_w_full()
                        .mb(px(6.))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgb(c.link))
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(11.5))
                                .text_color(rgb(c.text_primary))
                                .child(notice),
                        )
                        .child(
                            Button::new("dismiss-handoff-preflight")
                                .ghost()
                                .xsmall()
                                .child(self.tr("关闭", "Dismiss"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overlay_ui.handoff_preflight_notice = None;
                                    cx.notify();
                                })),
                        ),
                )
            },
        )
        .when(self.overlay_ui.local_env_editor_open, |dock| {
            dock.child(
                div()
                    .id("local-env-visual-editor-card")
                    .w(target_width)
                    .max_w_full()
                    .mb(px(6.))
                    .p(px(10.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(c.link))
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
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .child(self.tr(
                                        "本地环境可视化配置 (.codex/environment.toml)",
                                        "Local Environment Configuration (.codex/environment.toml)",
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("local-env-save-btn")
                                            .primary()
                                            .xsmall()
                                            .child(self.tr("保存", "Save"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_local_env_editor_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("local-env-cancel-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("关闭", "Close"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.overlay_ui.local_env_editor_open = false;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(Input::new(&self.overlay_ui.local_env_setup_input).h(px(28.)))
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.overlay_ui.local_env_run_input).h(px(28.))))
                            .child(div().flex_1().child(Input::new(&self.overlay_ui.local_env_test_input).h(px(28.)))),
                    ),
            )
        })
        .when_some(
            self.render_worktree_zero_config_doctor_banner(target_width, c, cx),
            |dock, el| dock.child(el),
        )
        .when_some(
            self.render_non_blocking_clarification_bar(target_width, c, cx),
            |dock, el| dock.child(el),
        )
        .when_some(
            self.render_inline_annotations_tray_and_editor(target_width, c, cx),
            |dock, el| dock.child(el),
        )
        .when_some(
            self.render_composer_todo_panel(target_width, c, cx),
            |dock, el| dock.child(el),
        )
        .when_some(
            self.render_active_bg_commands_bar(target_width, c, cx),
            |dock, el| dock.child(el),
        )
        .when_some(
            self.render_hooks_trust_banner_and_inspector(target_width, c, cx),
            |dock, el| dock.child(el),
        )
        .when_some(
            self.render_presets_popover(target_width, c, cx),
            |dock, el| dock.child(el),
        )
        .when_some(
            self.render_subagent_transcripts_inspector(target_width, c, cx),
            |dock, el| dock.child(el),
        )
        .when_some(
            self.aux_ui.worktree_checkout_warning.clone(),
            |dock, warn_msg| {
                    dock.child(
                        div()
                            .id("worktree-incomplete-warning-banner")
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
                                        format!("Worktree 检出可能不完整（已自动保留上一版正常快照）：{warn_msg}")
                                    } else {
                                        format!("Worktree checkout may be incomplete (kept last good snapshot): {warn_msg}")
                                    }),
                            )
                            .child(
                                Button::new("dismiss-wt-warn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("知道了", "Dismiss"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.aux_ui.worktree_checkout_warning = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                },
            )
            .when(
                self.is_active_session_interrupted_resumable_24h(),
                |dock| {
                    let sid_dismiss = self.session.id.clone();
                    dock.child(
                        div()
                            .id("interrupted-chat-resume-banner")
                            .w(target_width)
                            .max_w_full()
                            .mb_2()
                            .px_3()
                            .py_2()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(c.link))
                            .bg(rgb(c.card_bg))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(self.ui_text(12.5))
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "检测到此本地会话在过去 24 小时内因退出而中断，是否从断点继续执行？",
                                        "This local chat was interrupted within the last 24 hours. Resume where it left off?",
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("resume-interrupted-24h-btn")
                                            .primary()
                                            .xsmall()
                                            .accessibility_label(self.tr("继续执行", "Resume"))
                                            .child(self.tr("继续执行", "Resume"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.resume_interrupted_24h_session(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("dismiss-interrupted-24h-btn")
                                            .ghost()
                                            .xsmall()
                                            .accessibility_label(self.tr("忽略", "Dismiss"))
                                            .child(self.tr("忽略", "Dismiss"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.aux_ui
                                                    .dismissed_interrupted_sessions
                                                    .insert(sid_dismiss.clone());
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when_some(
                self.computer_use_permission_wizard_banner(c, cx),
                |dock, card| dock.child(div().w(target_width).max_w_full().child(card)),
            )
            .when_some(self.render_ephemeral_slash_popover(cx), |dock, card| {
                dock.child(div().w(target_width).max_w_full().child(card))
            })
            .when_some(
                self.follow_up_queues
                    .get(&self.session.id)
                    .filter(|q| !q.is_empty())
                    .cloned(),
                |dock, items| {
                    let queue_paused = self
                        .task_states
                        .get(&self.session.id)
                        .is_some_and(|s| s.queue_paused);
                    let can_merge = items.len() >= 2;
                    let paused_tag = if queue_paused {
                        if self.language == Language::Chinese {
                            " · 已暂停"
                        } else {
                            " · Paused"
                        }
                    } else {
                        ""
                    };
                    dock.child(
                        div()
                            .w(target_width)
                            .max_w_full()
                            .mb(px(6.))
                            .p(px(8.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_semibold()
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(format!(
                                                "{} ({}){}",
                                                self.tr("待执行后续指令队列", "Queued Follow-Up Prompts"),
                                                items.len(),
                                                paused_tag
                                            )),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap(px(4.))
                                            .when(can_merge, |row| {
                                                row.child(
                                                    Button::new("q-merge-all")
                                                        .ghost()
                                                        .xsmall()
                                                        .tooltip(self.tr(
                                                            "合并队列中的所有指令为一条",
                                                            "Merge all queued prompts into one",
                                                        ))
                                                        .child(self.tr("合并", "Merge"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.merge_follow_up_queue_items(cx);
                                                        })),
                                                )
                                            })
                                            .child(
                                                Button::new("q-pause-toggle")
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(queue_paused)
                                                    .child(if queue_paused {
                                                        self.tr("继续队列", "Resume")
                                                    } else {
                                                        self.tr("暂停队列", "Pause")
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_follow_up_queue_paused(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("q-clear-all")
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("清空", "Clear"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.clear_follow_up_queue(cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .children(items.into_iter().map(|item| {
                                let id_mode = item.id.clone();
                                let id_up = item.id.clone();
                                let id_down = item.id.clone();
                                let id_edit = item.id.clone();
                                let id_run = item.id.clone();
                                let id_del = item.id.clone();
                                let is_steer = item.mode == desktop_state::QueuedPromptMode::SteerNow;
                                let preview = item.display_preview();
                                let img_count = item.images.len();
                                let file_count = item.files.len();
                                let skill_count = item.skills.len();
                                let mut meta_parts = Vec::new();
                                if img_count > 0 {
                                    meta_parts.push(format!("🖼 {img_count}"));
                                }
                                if file_count > 0 {
                                    meta_parts.push(format!("📎 {file_count}"));
                                }
                                if skill_count > 0 {
                                    meta_parts.push(format!("✦ {skill_count}"));
                                }
                                let meta_badge = (!meta_parts.is_empty()).then(|| meta_parts.join(" "));
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(4.))
                                    .px(px(6.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .child(
                                        Button::new(format!("q-mode-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .selected(is_steer)
                                            .tooltip(if is_steer {
                                                self.tr(
                                                    "当前为引导模式：在运行中轮次注入补充指令（点击切换为下一条）",
                                                    "Steer mode: inject into current running turn (click to switch to Next)",
                                                )
                                            } else {
                                                self.tr(
                                                    "当前为排队模式：等待本轮结束后作为下一条发送（点击切换为引导）",
                                                    "Next mode: send after current turn finishes (click to switch to Steer)",
                                                )
                                            })
                                            .child(if is_steer {
                                                self.tr("引导", "Steer")
                                            } else {
                                                self.tr("下一条", "Next")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_queue_item_mode(&id_mode, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.))
                                            .child(preview),
                                    )
                                    .when_some(meta_badge, |row, badge| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.selected))
                                                .text_size(px(10.5))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(badge),
                                        )
                                    })
                                    .child(
                                        Button::new(format!("q-up-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child("↑")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_queue_item(&id_up, -1, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("q-down-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child("↓")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_queue_item(&id_down, 1, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("q-run-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .tooltip(if self.is_executing {
                                                self.tr(
                                                    "立即作为引导指令注入当前运行任务",
                                                    "Steer into the active turn immediately",
                                                )
                                            } else {
                                                self.tr("立即发送此条指令", "Run this queued prompt now")
                                            })
                                            .child(if self.is_executing {
                                                self.tr("立即引导 ▶", "Steer ▶")
                                            } else {
                                                self.tr("发送 ▶", "Run ▶")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_queue_item_now(&id_run, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("q-edit-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .tooltip(self.tr("回填到输入框编辑", "Edit in Composer"))
                                            .child("✎")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.edit_queue_item_in_composer(
                                                    &id_edit, window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("q-del-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child("×")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.remove_queue_item(&id_del, cx);
                                            })),
                                    )
                            })),
                    )
                },
            )
            .when(self.skill_prompt.prompt_history_search_open, |dock| {
                let Some(sp_inputs) = self.skill_prompt.inputs.as_ref() else {
                    return dock;
                };
                let q = sp_inputs.prompt_history_query_input.read(cx).value().to_string();
                let matches = draft_prompts::search_prompt_history(
                    &self.preferences.prompt_history,
                    &q,
                    10,
                );
                dock.child(
                    div()
                        .w_full()
                        .max_w(px(760.))
                        .mx_auto()
                        .mb_1()
                        .p_2()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.panel_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .text_color(rgba(c.foreground_subtle))
                                        .child("Ctrl+R"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&sp_inputs.prompt_history_query_input).h(px(26.))),
                                )
                                .child(
                                    Button::new("prompt-hist-close-btn")
                                        .ghost()
                                        .xsmall()
                                        .child("×")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.skill_prompt.prompt_history_search_open = false;
                                            this.focus_composer(window, cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(matches.is_empty(), |box_el| {
                            box_el.child(
                                div()
                                    .px_2()
                                    .py(px(4.))
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("没有匹配的历史提示词。", "No matching prompt history.")),
                            )
                        })
                        .children(matches.into_iter().map(|(hidx, entry)| {
                            let apply_text = entry.clone();
                            Button::new(format!("prompt-hist-hit-{hidx}"))
                                .ghost()
                                .xsmall()
                                .w_full()
                                .justify_start()
                                .child(div().truncate().text_size(px(11.5)).child(entry))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_prompt_history_entry(apply_text.clone(), window, cx);
                                }))
                        })),
                )
            })
            .when_some(self.codex_eco.ide_context.clone(), |dock, ctx| {
                let fname = ctx
                    .active_file
                    .as_deref()
                    .and_then(|p| std::path::Path::new(p).file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("IDE")
                    .to_string();
                let line_part = match (ctx.selection_start_line, ctx.selection_end_line) {
                    (Some(a), Some(b)) if b >= a => format!("L{a}-{b}"),
                    _ => ctx
                        .cursor_line
                        .map(|l| format!("L{l}"))
                        .unwrap_or_default(),
                };
                let diag_count = ctx.diagnostics.len();
                let attached = self.codex_eco.ide_context_attached;
                let editor = if ctx.editor.trim().is_empty() {
                    "IDE".to_string()
                } else {
                    ctx.editor
                };
                dock.child(
                    div()
                        .w(target_width)
                        .max_w_full()
                        .mb(px(6.))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(if attached {
                            rgb(c.link)
                        } else {
                            rgba(c.card_border)
                        })
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Button::new("ide-ctx-toggle")
                                .ghost()
                                .xsmall()
                                .child(format!(
                                    "{}: {} {} {} ({})",
                                    editor,
                                    fname,
                                    line_part,
                                    if diag_count > 0 {
                                        format!("· {diag_count} diag")
                                    } else {
                                        String::new()
                                    },
                                    if attached {
                                        self.tr("已附加", "Attached")
                                    } else {
                                        self.tr("未附加", "Muted")
                                    }
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_ide_context_attached(cx);
                                })),
                        )
                        .child(
                            Button::new("ide-ctx-clear")
                                .ghost()
                                .xsmall()
                                .child(Icon::new(Glyph::X).size(px(12.)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_ide_context(cx);
                                })),
                        ),
                )
            })
            .when(self.aux_ui.context_xray_open, |dock| {
                let xray = self.compute_context_xray_breakdown(cx);
                let active_rules = xray.instruction_items.iter().filter(|i| i.enabled).count();
                let rules_tokens: usize = xray
                    .instruction_items
                    .iter()
                    .filter(|i| i.enabled)
                    .map(|i| i.tokens)
                    .sum();
                let deferred_preview = self.mcp_manager.deferred_stats_preview(
                    self.preferences
                        .mcp_deferred_loading
                        .then_some(cnx_runtime::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD),
                );
                let summary_line = if deferred_preview.deferred_tools > 0 {
                    format!(
                        "System: ~{} · Rules: ~{} · Docs/Wiki: ~{} · Tools: ~{} · MCP: ~{} (-~{} deferred / {} tools) · IDE: ~{} · History: ~{} tok",
                        xray.system_tokens,
                        rules_tokens,
                        xray.knowledge_tokens,
                        xray.tools_tokens,
                        xray.mcp_tokens,
                        deferred_preview.estimated_tokens_saved,
                        deferred_preview.deferred_tools,
                        xray.ide_tokens,
                        xray.history_tokens
                    )
                } else {
                    format!(
                        "System: ~{} · Rules: ~{} · Docs/Wiki: ~{} · Tools: ~{} · MCP: ~{} · IDE: ~{} · History: ~{} tok",
                        xray.system_tokens,
                        rules_tokens,
                        xray.knowledge_tokens,
                        xray.tools_tokens,
                        xray.mcp_tokens,
                        xray.ide_tokens,
                        xray.history_tokens
                    )
                };
                dock.child(
                    div()
                        .w(target_width)
                        .max_w_full()
                        .mb(px(6.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgb(c.link))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    Button::new("ctx-xray-toggle")
                                        .ghost()
                                        .xsmall()
                                        .accessibility_label(self.tr(
                                            "上下文透视",
                                            "Context X-Ray",
                                        ))
                                        .child(format!(
                                            "{}: ~{} tok · {} rules · {} docs · {} hist",
                                            self.tr("上下文透视", "Context X-Ray"),
                                            xray.total_tokens,
                                            active_rules,
                                            self.sync_remote.cached_docs.len(),
                                            xray.history_tokens
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_context_xray_action(cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("ctx-xray-skills")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.aux_ui.context_include_skills)
                                                .child(format!("Skills ~{}", xray.skills_tokens))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_context_skills_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("ctx-xray-mem")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.aux_ui.context_include_memories)
                                                .child(format!("Mem ~{}", xray.memories_tokens))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_context_memories_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("ctx-xray-docs")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.aux_ui.context_include_docs)
                                                .tooltip(self.tr(
                                                    "一键开关参考资料库与 Repo Wiki 紧凑目录提示",
                                                    "Toggle Reference Docs & Repo Wiki catalog appendix",
                                                ))
                                                .child(format!("Docs ~{}", xray.knowledge_tokens))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_context_docs_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("ctx-xray-prune-tools")
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.is_executing)
                                                .tooltip(self.tr(
                                                    "零 Token 就地折叠旧轮次超长工具输出（跳过已固定与最近消息）",
                                                    "Fold oversized old tool outputs locally (0 LLM tokens; skips pinned & recent turns)",
                                                ))
                                                .child(self.tr("瘦身输出", "Prune Tools"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.prune_session_tool_outputs_action(cx);
                                                })),
                                        )
                                        .when(self.policy_hooks.dlp_redacted_count > 0, |row| {
                                            row.child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(6.))
                                                    .bg(rgba(c.card_user_bg))
                                                    .text_size(px(10.))
                                                    .font_features(crate::theme::tabular_nums())
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(crate::brand_icons::vector_micro_icon(
                                                        crate::brand_icons::VectorMicroGlyph::Shield,
                                                        10.,
                                                        c.muted_foreground,
                                                    ))
                                                    .child(format!(
                                                        "DLP: {}",
                                                        self.policy_hooks.dlp_redacted_count
                                                    )),
                                            )
                                        })
                                        .child(
                                            Button::new("ctx-xray-trajectory")
                                                .ghost()
                                                .xsmall()
                                                .tooltip(self.tr(
                                                    "打开右侧 6 色模型轨迹时间轴检视器 (/trajectory)",
                                                    "Open 6-color Model Trajectory Timeline inspector (/trajectory)",
                                                ))
                                                .child(self.tr("轨迹 ↗", "Trajectory ↗"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_trajectory_inspector_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("ctx-xray-compact")
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.is_executing)
                                                .child(self.tr("压缩", "Compact"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.compact_active_session(None, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("ctx-xray-close")
                                                .ghost()
                                                .xsmall()
                                                .accessibility_label(self.tr(
                                                    "关闭上下文透视",
                                                    "Close Context X-Ray",
                                                ))
                                                .child("×")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.aux_ui.context_xray_open = false;
                                                    this.notify_composer(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(summary_line),
                        )
                        .when(!self.active_draft_files().is_empty(), |card| {
                            let files = self.active_draft_files();
                            card.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(files.iter().enumerate().map(|(f_idx, rel)| {
                                        let key = format!("@{rel}");
                                        let pinned = self.session.is_context_item_pinned(&key);
                                        let pin_key = key.clone();
                                        let drop_rel = rel.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(2.))
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .child(
                                                Button::new(("ctx-item-pin", f_idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(pinned)
                                                    .child(format!(
                                                        "{} {rel}",
                                                        if pinned { "📌" } else { "@" }
                                                    ))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.session
                                                            .toggle_pin_context_item(&pin_key);
                                                        this.persist_active_session();
                                                        this.notify_composer(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(("ctx-item-drop", f_idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .child("×")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let drop_key = format!("@{drop_rel}");
                                                        this.session
                                                            .toggle_drop_context_item(&drop_key);
                                                        this.detach_draft_file(&drop_rel, cx);
                                                        this.persist_active_session();
                                                        this.notify_composer(cx);
                                                    })),
                                            )
                                    })),
                            )
                        })
                        .when(!xray.instruction_items.is_empty(), |card| {
                            card.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(xray.instruction_items.into_iter().enumerate().map(
                                        |(idx, item)| {
                                            let lbl = item.label.clone();
                                            Button::new(format!("ctx-xray-rule-{idx}"))
                                                .ghost()
                                                .xsmall()
                                                .selected(item.enabled)
                                                .child(format!(
                                                    "{} {} (~{})",
                                                    if item.enabled { "[x]" } else { "[ ]" },
                                                    item.label,
                                                    item.tokens
                                                ))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_instruction_label_action(
                                                        lbl.clone(),
                                                        cx,
                                                    );
                                                }))
                                        },
                                    )),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    Button::new("ctx-xray-heavy-toggle")
                                        .ghost()
                                        .xsmall()
                                        .selected(self.aux_ui.xray_breakdown_open)
                                        .child(self.tr("Top Token 占用明细 (按轮次/工具)", "Top Context Consumers (Per Turn/Tool)"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.aux_ui.xray_breakdown_open = !this.aux_ui.xray_breakdown_open;
                                            this.notify_composer(cx);
                                        })),
                                ),
                        )
                        .when(self.aux_ui.xray_breakdown_open, |card| {
                            let heavy = compute_context_heavy_items(&self.session.messages, 8);
                            card.child(
                                div()
                                    .v_flex()
                                    .gap(px(3.))
                                    .pt(px(2.))
                                    .children(heavy.into_iter().enumerate().map(|(hidx, h)| {
                                        let mid_fold = h.message_id.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(c.card_user_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(10.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(format!(
                                                        "{} · ~{} tok ({:.1}%) · {}",
                                                        h.label, h.tokens, h.pct, h.preview
                                                    )),
                                            )
                                            .when(h.can_fold_tool, |row| {
                                                row.child(
                                                    Button::new(format!("ctx-fold-tool-{hidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(self.is_executing)
                                                        .child(self.tr("折叠", "Fold"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.prune_single_tool_output_action(
                                                                mid_fold.clone(),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                            })
                                    })),
                            )
                        }),
                )
            })
            .when(self.overlay_ui.editing_message_id.is_some(), |dock| {
                dock.child(
                    div()
                        .w(target_width)
                        .max_w_full()
                        .mb(px(6.))
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgb(c.link))
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_size(self.ui_text(12.))
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "正在编辑历史消息，发送后将分叉重跑该节点。",
                                    "Editing message — sending will create a sibling branch.",
                                )),
                        )
                        .child(
                            Button::new("edit-rewind-toggle")
                                .ghost()
                                .small()
                                .selected(self.aux_ui.editing_rewind_files)
                                .child(self.tr("回滚该轮文件", "Rewind files"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.aux_ui.editing_rewind_files = !this.aux_ui.editing_rewind_files;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("cancel-edit-msg")
                                .ghost()
                                .small()
                                .child(self.tr("取消", "Cancel"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.overlay_ui.editing_message_id = None;
                                    this.input_state.update(cx, |i, cx| i.clean(window, cx));
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(
                self.overlay_ui.pending_mcp_elicitation.as_ref().map(|e| {
                    (
                        e.server_id.clone(),
                        e.message.clone(),
                        e.schema_preview.clone(),
                    )
                }),
                |dock, (srv, msg, schema)| {
                    dock.child(
                        div()
                            .w(target_width)
                            .max_w_full()
                            .mb(px(8.))
                            .p_3()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgb(c.link))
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
                                            .text_size(self.ui_text(13.))
                                            .font_semibold()
                                            .child(format!("MCP Elicitation · {srv}")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgb(c.text_primary))
                                    .child(msg),
                            )
                            .when(!schema.is_empty(), |card| {
                                card.child(
                                    div()
                                        .id("mcp-elicitation-schema-scroll")
                                        .max_h(px(80.))
                                        .overflow_y_scroll()
                                        .p(px(6.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(11.))
                                        .child(schema),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when_some(self.mcp_ui.inputs.as_ref(), |row, mcp_inputs| {
                                        row.child(
                                            div()
                                                .flex_1()
                                                .child(Input::new(&mcp_inputs.mcp_elicitation_input)),
                                        )
                                    })
                                    .child(
                                        Button::new("mcp-elicit-accept")
                                            .primary()
                                            .small()
                                            .child(self.tr("提交", "Submit"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.respond_mcp_elicitation_action(
                                                    true, false, window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-elicit-decline")
                                            .ghost()
                                            .small()
                                            .child(self.tr("拒绝", "Decline"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.respond_mcp_elicitation_action(
                                                    false, false, window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-elicit-cancel")
                                            .ghost()
                                            .small()
                                            .child(self.tr("取消", "Cancel"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.respond_mcp_elicitation_action(
                                                    false, true, window, cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when_some(
                self.overlay_ui.pending_mcp_sampling
                    .as_ref()
                    .map(|s| (s.server_id.clone(), s.prompt_preview.clone())),
                |dock, (srv, preview)| {
                    dock.child(
                        div()
                            .w(target_width)
                            .max_w_full()
                            .mb(px(8.))
                            .p_3()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgb(c.link))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .child(format!("MCP Sampling · {srv}")),
                            )
                            .child(
                                div()
                                    .id("mcp-sampling-preview-scroll")
                                    .max_h(px(90.))
                                    .overflow_y_scroll()
                                    .p(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(11.))
                                    .child(preview),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("mcp-sampling-approve")
                                            .primary()
                                            .small()
                                            .child(self.tr("批准并调用模型", "Approve & Generate"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.respond_mcp_sampling_action(true, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("mcp-sampling-decline")
                                            .ghost()
                                            .small()
                                            .child(self.tr("拒绝", "Decline"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.respond_mcp_sampling_action(false, cx);
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when_some(
                self.aux_ui.last_blocked_action.clone(),
                |dock, blocked| {
                    let tool_for_ro = blocked.tool_name.clone();
                    dock.child(
                        div()
                            .id("blocked-turn-guidance-banner")
                            .w(target_width)
                            .max_w_full()
                            .mb(px(8.))
                            .px(px(14.))
                            .py(px(10.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgba(c.dock_border))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.5))
                                            .font_semibold()
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(if self.language == Language::Chinese {
                                                format!(
                                                    "上一步操作已阻断：`{}` ({})",
                                                    blocked.tool_name, blocked.action_preview
                                                )
                                            } else {
                                                format!(
                                                    "Last action blocked: `{}` ({})",
                                                    blocked.tool_name, blocked.action_preview
                                                )
                                            }),
                                    )
                                    .child(
                                        Button::new("dismiss-blocked-guidance-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("关闭", "Dismiss"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.aux_ui.last_blocked_action = None;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(blocked.reason),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("blocked-allow-ws-write-continue")
                                            .primary()
                                            .xsmall()
                                            .child(self.tr(
                                                "切换工作区可写并继续",
                                                "Allow Workspace Write & Continue",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.aux_ui.last_blocked_action = None;
                                                this.set_sandbox_mode(
                                                    cnx_runtime::SandboxMode::WorkspaceWrite,
                                                    cx,
                                                );
                                                if !this.is_executing {
                                                    let prompt = this
                                                        .tr(
                                                            "已开启工作区写入权限，请继续完成刚才被阻断的步骤。",
                                                            "Workspace write access is now enabled. Continue the previously blocked step.",
                                                        )
                                                        .to_string();
                                                    this.submit_prompt(prompt, cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("blocked-readonly-workaround-btn")
                                            .secondary()
                                            .xsmall()
                                            .child(self.tr(
                                                "改用只读分析绕过",
                                                "Continue Read-Only",
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.aux_ui.last_blocked_action = None;
                                                if !this.is_executing {
                                                    let prompt = if this.language == Language::Chinese
                                                    {
                                                        format!(
                                                            "工具 `{tool_for_ro}` 当前受策略限制，请在不执行该受限操作的前提下改用只读检索或给出手动执行命令。"
                                                        )
                                                    } else {
                                                        format!(
                                                            "Tool `{tool_for_ro}` is restricted; proceed using read-only inspection or provide manual commands instead."
                                                        )
                                                    };
                                                    this.submit_prompt(prompt, cx);
                                                }
                                            })),
                                    )
                                    .child({
                                        let tool_for_safe = blocked.tool_name.clone();
                                        Button::new("blocked-safe-plan-followup-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr(
                                                "生成零副作用分步方案",
                                                "Suggest Safe Step-by-Step Plan",
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.aux_ui.last_blocked_action = None;
                                                if !this.is_executing {
                                                    let prompt = if this.language == Language::Chinese
                                                    {
                                                        format!(
                                                            "请避免触发受策略或安全护栏限制的操作（`{tool_for_safe}`），在不扩大权限的前提下给出可审阅的最小变更补丁草案与验证步骤。"
                                                        )
                                                    } else {
                                                        format!(
                                                            "Without escalating permissions or invoking restricted `{tool_for_safe}`, propose a safe, reviewable minimal diff and manual verification plan."
                                                        )
                                                    };
                                                    this.submit_prompt(prompt, cx);
                                                }
                                            }))
                                    }),
                            ),
                    )
                },
            )
            .when(show_plan_approve_bar, |dock| {
                dock.child(
                    div()
                        .w(target_width)
                        .max_w_full()
                        .mb(px(8.))
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgb(c.link))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .w_full()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.))
                                .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(Glyph::FileText)
                                        .size(px(15.))
                                        .text_color(rgb(c.link)),
                                )
                                .child(
                                    div()
                                        .text_size(self.ui_text(13.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .truncate()
                                        .child(match self
                                            .task_states
                                            .get(&self.session.id)
                                            .and_then(|s| s.plan_candidate.as_ref())
                                        {
                                            Some(plan) if self.language == Language::Chinese => {
                                                format!(
                                                    "只读计划模式：方案 v{} 待批准（绑定消息 `{}`）",
                                                    plan.revision,
                                                    plan.message_id.chars().take(8).collect::<String>()
                                                )
                                            }
                                            Some(plan) => format!(
                                                "Plan Mode (read-only): plan v{} ready (message `{}`)",
                                                plan.revision,
                                                plan.message_id.chars().take(8).collect::<String>()
                                            ),
                                            None => self
                                                .tr(
                                                    "只读计划模式：已有已批准方案",
                                                    "Plan Mode (read-only): approved plan ready",
                                                )
                                                .to_string(),
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .flex_shrink_0()
                                .child(
                                    Button::new("plan-revise-btn")
                                        .ghost()
                                        .small()
                                        .child(self.tr("提出修改意见", "Revise Plan"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.focus_composer(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("plan-exit-btn")
                                        .ghost()
                                        .small()
                                        .child(self.tr("退出计划", "Exit Plan"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_plan_mode(false, cx);
                                        })),
                                )
                                .child(
                                    Button::new("plan-clear-ctx-implement-btn")
                                        .secondary()
                                        .small()
                                        .child(self.tr("清空上下文并实施", "Clear Context & Implement"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.approve_plan_clear_context_and_implement(
                                                window, cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("plan-approve-btn")
                                        .primary()
                                        .small()
                                        .child(self.tr("批准并执行", "Approve & Execute"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.approve_plan_and_execute(cx);
                                        })),
                                ),
                                ),
                        )
                        .when_some(
                            self.render_editable_blueprint_steps_list(*c, cx),
                            |card, bp_el| card.child(bp_el),
                        ),
                )
            })
    }

    pub(crate) fn toggle_active_goal_paused(&mut self, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        let (now_paused, objective) = {
            let Some(state) = self.task_states.get_mut(&sid) else {
                return;
            };
            let Some(goal) = state.goal.as_ref() else {
                return;
            };
            let obj = goal.objective.clone();
            if goal.is_paused() {
                state.resume_goal();
                state.queue_paused = false;
                (false, obj)
            } else {
                state.pause_goal();
                state.queue_paused = true;
                (true, obj)
            }
        };
        if now_paused {
            if self.is_session_executing(&sid) {
                self.stop_session_run(&sid, cx);
                if let Some(state) = self.task_states.get_mut(&sid) {
                    state.pause_goal();
                }
            }
            self.status_message = self
                .tr("目标已暂停（耗时计量已冻结）", "Goal paused (timer frozen)")
                .into();
            self.persist_active_session();
            cx.notify();
        } else {
            self.status_message = self.tr("目标已恢复推进", "Goal resumed").into();
            self.persist_active_session();
            if !self.is_session_executing(&sid) && !objective.trim().is_empty() {
                let prompt = if self.language == Language::Chinese {
                    format!(
                        "[目标续跑] 当前目标：{objective}\n请基于已完成进度继续推进剩余步骤，避免重复已完成工作；全部验证完成后汇总结论并等待用户验收。"
                    )
                } else {
                    format!(
                        "[Goal Resume] Active objective: {objective}\nContinue remaining steps from the current checkpoint without repeating completed work; summarize the verified result for user acceptance."
                    )
                };
                self.submit_prompt(prompt, cx);
            } else {
                cx.notify();
            }
        }
    }

    pub(crate) fn goal_banner(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.render_living_goal_contract_card(c, cx)
    }

    pub(crate) fn draft_onboard_banner(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.model_setup_notice(content_width, c, cx)
    }

    pub(crate) fn pending_recovery_banner(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.task_states.get(&self.session.id)?;
        let pending_text = state.pending_recovery.clone()?;
        let empty = !self
            .session
            .messages
            .iter()
            .any(|message| message.role != cnx_runtime::Role::System);
        let retry_text = pending_text.clone();
        Some(
            recovery::wrapper(empty)
                .id("pending-command-recovery-banner")
                .role(Role::Status)
                .child(
                    recovery::column(content_width, empty).child(
                        recovery::surface(self.ui_text(14.), c)
                        .child(
                            recovery::message(self.tr(
                                "CLI 重启前已提交的输入没有进入对话",
                                "A command submitted before the CLI restarted did not enter the conversation.",
                            )),
                        )
                        .child(
                            recovery::resend_button(
                                self.tr("重新发送", "Resend"),
                                self.ui_text(14.),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(state) = this.task_states.get_mut(&this.session.id) {
                                    state.pending_recovery = None;
                                }
                                this.input_state.update(cx, |input, cx| {
                                    input.set_value(retry_text.clone(), window, cx);
                                });
                                this.draft_state.drafts.insert(this.session.id.clone(), retry_text.clone());
                                this.persist_active_session();
                                this.focus_composer(window, cx);
                            })),
                        )
                        .child(
                            recovery::dismiss_button(
                                self.tr("忽略", "Dismiss"),
                                self.ui_text(14.),
                                c,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(state) = this.task_states.get_mut(&this.session.id) {
                                    state.pending_recovery = None;
                                }
                                this.persist_active_session();
                                cx.notify();
                            })),
                        ),
                    ),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn open_inline_annotation_editor(
        &mut self,
        kind: crate::inline_annotations::AnnotationTargetKind,
        anchor_key: String,
        title: String,
        excerpt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_inline_annotation_editor_with_raw(
            kind, anchor_key, title, excerpt, None, window, cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_inline_annotation_editor_with_raw(
        &mut self,
        kind: crate::inline_annotations::AnnotationTargetKind,
        anchor_key: String,
        title: String,
        excerpt: String,
        raw_en: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing_comment = self
            .draft_state
            .inline_annotations
            .get(&self.session.id)
            .and_then(|q| q.items().iter().find(|i| i.anchor_key == anchor_key))
            .map(|i| i.comment.clone())
            .unwrap_or_default();
        self.overlay_ui.active_annotation_raw_en = raw_en;
        self.overlay_ui.show_annotation_raw_en = false;
        self.draft_state.active_annotation_target = Some((kind, anchor_key, title, excerpt));
        self.overlay_ui
            .annotation_comment_input
            .update(cx, |inp, cx| {
                inp.set_value(existing_comment, window, cx);
                inp.focus(window, cx);
            });
        self.notify_domains(
            crate::ui_state::DOMAIN_COMPOSER | crate::ui_state::DOMAIN_TRANSCRIPT,
            cx,
        );
    }

    pub(crate) fn commit_active_inline_annotation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let comment = self
            .overlay_ui
            .annotation_comment_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if comment.is_empty() {
            return;
        }
        let Some((kind, anchor_key, title, excerpt)) =
            self.draft_state.active_annotation_target.take()
        else {
            return;
        };
        self.overlay_ui.active_annotation_raw_en = None;
        self.overlay_ui.show_annotation_raw_en = false;
        self.draft_state
            .inline_annotations
            .entry(self.session.id.clone())
            .or_default()
            .upsert(kind, anchor_key, title, excerpt, comment);
        self.overlay_ui
            .annotation_comment_input
            .update(cx, |inp, cx| inp.clean(window, cx));
        self.focus_composer(window, cx);
        self.notify_domains(
            crate::ui_state::DOMAIN_COMPOSER | crate::ui_state::DOMAIN_TRANSCRIPT,
            cx,
        );
    }

    fn render_inline_annotations_tray_and_editor(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let active_target = self.draft_state.active_annotation_target.clone();
        let queued_items: Vec<crate::inline_annotations::InlineSpanAnnotation> = self
            .draft_state
            .inline_annotations
            .get(&self.session.id)
            .map(|q| q.items().to_vec())
            .unwrap_or_default();
        if active_target.is_none() && queued_items.is_empty() {
            return None;
        }
        let is_zh = self.language == Language::Chinese;
        Some(
            div()
                .id("inline-annotations-composer-tray")
                .w(target_width)
                .max_w_full()
                .mb(px(6.))
                .p(px(8.))
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(c.link))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap(px(6.))
                .when_some(active_target, |card, (kind, _key, title, excerpt)| {
                    let raw_en_opt = self.overlay_ui.active_annotation_raw_en.clone();
                    let showing_raw_en = self.overlay_ui.show_annotation_raw_en;
                    let preview: String = excerpt.chars().take(96).collect();
                    card.child(
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .font_medium()
                                            .text_color(rgb(c.link))
                                            .child(format!(
                                                "{}: {} — {}",
                                                kind.label(is_zh),
                                                title,
                                                preview.replace('\n', " ")
                                            )),
                                    )
                                    .when(is_zh && raw_en_opt.is_some(), |row| {
                                        row.child(
                                            Button::new("ann-editor-toggle-raw-en")
                                                .ghost()
                                                .xsmall()
                                                .child(if showing_raw_en {
                                                    "收起英文原文"
                                                } else {
                                                    "查看英文原文"
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.overlay_ui.show_annotation_raw_en =
                                                        !this.overlay_ui.show_annotation_raw_en;
                                                    this.notify_domains(
                                                        crate::ui_state::DOMAIN_COMPOSER,
                                                        cx,
                                                    );
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("ann-editor-cancel")
                                            .ghost()
                                            .xsmall()
                                            .child("×")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.draft_state.active_annotation_target = None;
                                                this.overlay_ui.active_annotation_raw_en = None;
                                                this.overlay_ui.show_annotation_raw_en = false;
                                                this.focus_composer(window, cx);
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .when_some(raw_en_opt.filter(|_| showing_raw_en), |col, raw_en_body| {
                                let clipped: String = raw_en_body.chars().take(360).collect();
                                col.child(
                                    div()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(5.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(11.))
                                        .line_height(px(16.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .whitespace_normal()
                                        .child(clipped),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div().flex_1().child(
                                            Input::new(&self.overlay_ui.annotation_comment_input)
                                                .h(px(28.)),
                                        ),
                                    )
                                    .child(
                                        Button::new("ann-editor-save")
                                            .primary()
                                            .xsmall()
                                            .child(self.tr("加入批注队列", "Queue Note"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.commit_active_inline_annotation(window, cx);
                                            })),
                                    ),
                            ),
                    )
                })
                .when(!queued_items.is_empty(), |card| {
                    card.child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(if is_zh {
                                        format!(
                                            "待随下一条消息一并注入的多处批注 ({})",
                                            queued_items.len()
                                        )
                                    } else {
                                        format!(
                                            "Queued Span Annotations ({}) — injected on next send",
                                            queued_items.len()
                                        )
                                    }),
                            )
                            .child(
                                Button::new("ann-tray-clear-all")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("清空批注", "Clear All"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft_state
                                            .inline_annotations
                                            .remove(&this.session.id);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(queued_items.into_iter().map(|ann| {
                        let num = ann.number;
                        let badge = crate::inline_annotations::circled_annotation_badge(num);
                        let edit_kind = ann.kind;
                        let edit_key = ann.anchor_key.clone();
                        let edit_title = ann.target_title.clone();
                        let edit_exc = ann.excerpt.clone();
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(rgba(c.card_user_bg))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(c.text_primary))
                                    .child(format!(
                                        "{badge} [{}] {}: {}",
                                        ann.kind.label(is_zh),
                                        ann.target_title,
                                        ann.comment
                                    )),
                            )
                            .child(
                                Button::new(format!("ann-item-edit-{num}"))
                                    .ghost()
                                    .xsmall()
                                    .child("✎")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_inline_annotation_editor(
                                            edit_kind,
                                            edit_key.clone(),
                                            edit_title.clone(),
                                            edit_exc.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("ann-item-del-{num}"))
                                    .ghost()
                                    .xsmall()
                                    .child("×")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(q) = this
                                            .draft_state
                                            .inline_annotations
                                            .get_mut(&this.session.id)
                                        {
                                            q.remove_by_number(num);
                                        }
                                        cx.notify();
                                    })),
                            )
                    }))
                })
                .into_any_element(),
        )
    }

    fn render_non_blocking_clarification_bar(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let items = self
            .overlay_ui
            .pending_inline_clarifications
            .get(&self.session.id)
            .filter(|v| !v.is_empty())?
            .clone();
        let first = items.first()?.clone();
        let assumed = first.resolved_assumption();
        let is_zh = self.language == Language::Chinese;
        Some(
            div()
                .id("non-blocking-inline-clarification-bar")
                .w(target_width)
                .max_w_full()
                .mb(px(6.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(c.link))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap(px(5.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(12.))
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(if is_zh {
                                    format!(
                                        "非阻塞确认（已按默认假设「{}」继续推进，可随时点选纠偏）：{}",
                                        assumed, first.question
                                    )
                                } else {
                                    format!(
                                        "Proceeding with assumption '{}'; tap to steer: {}",
                                        assumed, first.question
                                    )
                                }),
                        )
                        .child(
                            Button::new("nb-clarify-dismiss")
                                .ghost()
                                .xsmall()
                                .child(self.tr("保持默认", "Keep Default"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(list) = this
                                        .overlay_ui
                                        .pending_inline_clarifications
                                        .get_mut(&this.session.id)
                                    {
                                        if !list.is_empty() {
                                            list.remove(0);
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div().h_flex().flex_wrap().gap(px(5.)).children(
                        first.options.into_iter().enumerate().map(|(oidx, opt)| {
                            let lbl = opt.label.clone();
                            let q_txt = first.question.clone();
                            Button::new(format!("nb-clarify-opt-{oidx}"))
                                .secondary()
                                .xsmall()
                                .child(lbl.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let sid = this.session.id.clone();
                                    if let Some(list) = this
                                        .overlay_ui
                                        .pending_inline_clarifications
                                        .get_mut(&sid)
                                    {
                                        if !list.is_empty() {
                                            list.remove(0);
                                        }
                                    }
                                    let steer_msg = if this.language == Language::Chinese {
                                        format!(
                                            "针对问题「{q_txt}」，请改按以下选择执行：{lbl}"
                                        )
                                    } else {
                                        format!(
                                            "For '{q_txt}', switch to option: {lbl}"
                                        )
                                    };
                                    if let Some(run) = this.active_runs.get(&sid) {
                                        if let Ok(mut q) = run.steer_queue.lock() {
                                            q.push_back(steer_msg);
                                        }
                                        this.status_message = this
                                            .tr(
                                                "已将新偏好注入运行中回合",
                                                "Steered active run with selected option",
                                            )
                                            .into();
                                        cx.notify();
                                    } else {
                                        this.submit_prompt(steer_msg, cx);
                                    }
                                }))
                        }),
                    ),
                )
                .into_any_element(),
        )
    }

    fn render_worktree_zero_config_doctor_banner(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let wt_str = self
            .session
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let wt_path = PathBuf::from(wt_str);
        if self
            .overlay_ui
            .dismissed_worktree_bootstrap
            .contains(&wt_path)
            || wt_path == self.workspace_dir
            || !wt_path.is_dir()
        {
            return None;
        }
        let suggestions = cnx_runtime::worktree::detect_worktree_bootstrap_suggestions(
            &self.workspace_dir,
            &wt_path,
        );
        if suggestions.is_empty() {
            return None;
        }
        let names: Vec<String> = suggestions
            .missing_dependency_dirs
            .iter()
            .chain(suggestions.missing_env_files.iter())
            .take(5)
            .cloned()
            .collect();
        let wt_apply = wt_path.clone();
        let wt_save = wt_path.clone();
        let wt_dismiss = wt_path;
        let is_zh = self.language == Language::Chinese;
        Some(
            div()
                .id("worktree-zero-config-doctor-banner")
                .w(target_width)
                .max_w_full()
                .mb(px(6.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(c.link))
                .bg(rgb(c.card_bg))
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(11.5))
                        .text_color(rgb(c.text_primary))
                        .child(if is_zh {
                            format!(
                                "隔离树环境自愈检测：发现主仓库已有 {}，可一键软链依赖缓存并同步环境变量（免重复安装）。",
                                names.join(", ")
                            )
                        } else {
                            format!(
                                "Worktree Doctor: found {} in main repo — link dependency caches & copy env in 1 click.",
                                names.join(", ")
                            )
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            Button::new("wt-doctor-apply-once")
                                .primary()
                                .xsmall()
                                .child(self.tr("一键软链并同步", "Link & Sync"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Ok(done) =
                                        cnx_runtime::worktree::apply_worktree_zero_config_bootstrap(
                                            &this.workspace_dir,
                                            &wt_apply,
                                            false,
                                        )
                                    {
                                        let count = done.copied.len() + done.symlinked.len();
                                        this.status_message = if this.language == Language::Chinese {
                                            format!("已完成隔离树依赖软链与环境同步 ({count} 项)")
                                        } else {
                                            format!("Bootstrapped worktree ({count} items)")
                                        };
                                    }
                                    this.overlay_ui
                                        .dismissed_worktree_bootstrap
                                        .insert(wt_apply.clone());
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("wt-doctor-apply-and-save")
                                .secondary()
                                .xsmall()
                                .tooltip(self.tr(
                                    "执行并保存至 .codex/worktree.json 供后续新建隔离树自动生效",
                                    "Apply now and persist in .codex/worktree.json for future worktrees",
                                ))
                                .child(self.tr("同步并记住配置", "Sync & Save Rule"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ =
                                        cnx_runtime::worktree::apply_worktree_zero_config_bootstrap(
                                            &this.workspace_dir,
                                            &wt_save,
                                            true,
                                        );
                                    this.overlay_ui
                                        .dismissed_worktree_bootstrap
                                        .insert(wt_save.clone());
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("wt-doctor-dismiss")
                                .ghost()
                                .xsmall()
                                .child(self.tr("忽略", "Dismiss"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.overlay_ui
                                        .dismissed_worktree_bootstrap
                                        .insert(wt_dismiss.clone());
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}
