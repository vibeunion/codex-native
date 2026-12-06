use super::*;

impl PiDesktopApp {
    pub(super) fn automations_view(
        &self,
        window: &Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let unread_inbox = self
            .auto_state
            .automation_inbox
            .iter()
            .filter(|i| !i.archived && i.unread)
            .count();
        let inbox_items: Vec<_> = self
            .auto_state
            .automation_inbox
            .iter()
            .filter(|i| !i.archived)
            .cloned()
            .collect();
        let is_zh = self.language == Language::Chinese;
        let create = action(
            "create-automation",
            self.tr("新建自动化", "New automation"),
            Glyph::Plus,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.auto_state.automations_tab = 0;
            this.edit_automation(None, window, cx);
        }));
        div()
            .id("automations-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .p_6()
            .gap_4()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(heading(self.t().automations))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("auto-tab-schedules")
                                    .ghost()
                                    .small()
                                    .selected(self.auto_state.automations_tab == 0)
                                    .child(self.tr("定时规则", "Schedules"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.auto_state.automations_tab = 0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("auto-tab-inbox")
                                    .ghost()
                                    .small()
                                    .selected(self.auto_state.automations_tab == 1)
                                    .child(if unread_inbox > 0 {
                                        format!("{} ({unread_inbox})", self.tr("收件箱", "Inbox"))
                                    } else {
                                        self.tr("收件箱", "Inbox").into()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.auto_state.automations_tab = 1;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("auto-tab-history")
                                    .ghost()
                                    .small()
                                    .selected(self.auto_state.automations_tab == 2)
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("运行历史", "History"),
                                        self.auto_state.automation_runs.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.auto_state.automations_tab = 2;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("auto-import-codex-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("从 ~/.codex 导入", "Import Codex"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_codex_automations(cx);
                                    })),
                            )
                            .child(
                                Button::new("auto-gh-secret-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("同步 API Key 到 GitHub Secret", "Sync Secret to GitHub"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.push_active_api_secret_to_github(cx);
                                    })),
                            )
                            .child(
                                Button::new("auto-pause-all-btn")
                                    .ghost()
                                    .small()
                                    .selected(self.preferences.automations_paused_all)
                                    .child(if self.preferences.automations_paused_all {
                                        self.tr("已全局暂停", "Paused All")
                                    } else {
                                        self.tr("全部暂停", "Pause All")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_automations_paused_all(cx);
                                    })),
                            )
                            .child(
                                Button::new("auto-quiet-hours-btn")
                                    .ghost()
                                    .small()
                                    .selected(self.preferences.automation_quiet_hours.is_some())
                                    .child(match self.preferences.automation_quiet_hours {
                                        Some((s, e)) => format!("Quiet {s:02}–{e:02}"),
                                        None => self.tr("静默时段: 关", "Quiet: Off").to_string(),
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cycle_automation_quiet_hours(cx);
                                    })),
                            )
                            .child(
                                Button::new("auto-export-bundle-btn")
                                    .ghost()
                                    .small()
                                    .tooltip(".codex/automations.json")
                                    .child(self.tr("导出 JSON", "Export JSON"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_automations_bundle_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("auto-import-bundle-btn")
                                    .ghost()
                                    .small()
                                    .tooltip(".codex/automations.json")
                                    .child(self.tr("导入 JSON", "Import JSON"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_automations_bundle_action(cx);
                                    })),
                            )
                            .child(create),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "支持间隔 / 每日 / 每周 / Cron 表达式；默认在独立 Git Worktree 后台执行，也可导出为 GitHub Actions YAML 实现关机后按计划运行。",
                        "Supports Interval / Daily / Weekly / Cron schedules; runs in an isolated Git Worktree or exports to GitHub Actions YAML for offline execution.",
                    )),
            )
            .when(!self.auto_state.automation_gh_notice.is_empty(), |view| {
                view.child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgba(c.card_user_bg))
                        .text_size(px(12.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.auto_state.automation_gh_notice.clone()),
                )
            })
            .when(self.auto_state.automations_tab == 1, |view| {
                if inbox_items.is_empty() {
                    return view.child(
                        div()
                            .h(px(180.))
                            .h_flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.root_bg))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("收件箱暂无自动化结果", "Automation Inbox is empty")),
                    );
                }
                view.child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(format!(
                                    "{} · {} unread",
                                    inbox_items.len(),
                                    unread_inbox
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .child(
                                    Button::new("inbox-mark-all-read")
                                        .ghost()
                                        .small()
                                        .disabled(unread_inbox == 0)
                                        .child(self.tr("全部标为已读", "Mark All Read"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mark_all_inbox_read(cx);
                                        })),
                                )
                                .child(
                                    Button::new("inbox-archive-read")
                                        .ghost()
                                        .small()
                                        .child(self.tr("归档已读条目", "Archive Read"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.archive_read_inbox_items(cx);
                                        })),
                                ),
                        ),
                )
                .child(div().v_flex().gap_3().children(inbox_items.into_iter().map(|item| {
                    let open_id = item.id.clone();
                    let apply_id = item.id.clone();
                    let archive_id = item.id.clone();
                    let has_wt = item.worktree_path.is_some();
                    div()
                        .p_4()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(if item.unread { rgb(c.link) } else { rgba(c.card_border) })
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(div().font_semibold().child(item.automation_name.clone()))
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(11.))
                                                .child(item.status.clone()),
                                        )
                                        .when_some(item.worktree_branch.clone(), |r, br| {
                                            r.child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded_full()
                                                    .bg(rgba(c.card_user_bg))
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(br),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_1()
                                        .child(
                                            Button::new(format!("inbox-open-{}", item.id))
                                                .primary()
                                                .small()
                                                .child(self.tr("查看线程", "Open"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_inbox_item(&open_id, window, cx);
                                                })),
                                        )
                                        .when(has_wt, |r| {
                                            r.child(
                                                Button::new(format!("inbox-apply-{}", item.id))
                                                    .ghost()
                                                    .small()
                                                    .child(self.tr("应用变更", "Apply"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.apply_inbox_worktree(&apply_id, cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new(format!("inbox-arch-{}", item.id))
                                                .ghost()
                                                .small()
                                                .child(self.tr("归档", "Archive"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.archive_inbox_item(&archive_id, cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(item.summary),
                        )
                })))
            })
            .when(self.auto_state.automations_tab == 2, |view| {
                if self.auto_state.automation_runs.is_empty() {
                    return view.child(
                        div()
                            .h(px(180.))
                            .h_flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.root_bg))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr("暂无自动化执行历史", "No automation run history yet")),
                    );
                }
                view.child(div().v_flex().gap_2().children(self.auto_state.automation_runs.iter().take(40).map(|rec| {
                    let rerun_id = rec.automation_id.clone();
                    let push_sid = rec.session_id.clone();
                    let has_worktree = self
                        .session_ref(&rec.session_id)
                        .and_then(|s| s.worktree_path.as_ref())
                        .is_some();
                    let ok = rec.status == "completed" || rec.status == "succeeded";
                    div()
                        .p_3()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap_1()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(if ok {
                                                    rgba(0x16a34a28)
                                                } else {
                                                    rgba(0xe0313128)
                                                })
                                                .text_size(px(11.))
                                                .text_color(if ok {
                                                    rgb(c.accent_green)
                                                } else {
                                                    rgb(c.workflow_error)
                                                })
                                                .child(rec.status.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(self.ui_text(13.))
                                                .font_medium()
                                                .child(rec.automation_name.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(format!(
                                                    "{}s · {}+{}/tok · {}",
                                                    rec.duration_secs,
                                                    rec.input_tokens,
                                                    rec.output_tokens,
                                                    rec.cost_usd
                                                )),
                                        )
                                        .when(ok && has_worktree, |row| {
                                            row.child(
                                                Button::new(format!("push-auto-fix-{}", rec.id))
                                                    .secondary()
                                                    .xsmall()
                                                    .child(self.tr("推送修复分支", "Push Fix"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.push_pr_automation_fix(
                                                            push_sid.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new(format!("rerun-auto-{}", rec.id))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("重跑", "Rerun"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.run_automation_now(&rerun_id, cx);
                                                })),
                                        ),
                                ),
                        )
                        .when(!rec.diff_summary.is_empty(), |card| {
                            card.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtlest))
                                    .child(rec.diff_summary.clone()),
                            )
                        })
                        .when(!rec.summary.is_empty(), |card| {
                            card.child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(rec.summary.clone()),
                            )
                        })
                })))
            })
            .when(self.auto_state.automations_tab == 0 && self.auto_state.automation_form, |view| {
                view.child(
                    div()
                        .v_flex()
                        .gap_3()
                        .p_4()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr("快速模板：", "Templates:")),
                                )
                                .children(crate::ui_primitives::BUILTIN_AUTOMATION_TEMPLATES.iter().enumerate().map(|(tpl_idx, tpl)| {
                                    let lbl = if is_zh { tpl.name_zh } else { tpl.name_en };
                                    Button::new(format!("auto-tpl-form-{}", tpl.id))
                                        .ghost()
                                        .xsmall()
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_automation_template(tpl_idx, window, cx);
                                        }))
                                })),
                        )
                        .when_some(self.auto_state.inputs.as_ref(), |col, auto_inputs| {
                            col.child(automation_field(self.tr("名称", "Name"), &auto_inputs.automation_name, c))
                                .child(
                                    div().v_flex().gap(px(6.))
                                        .child(div().text_size(px(14.)).line_height(px(20.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("任务或 $ 命令", "Task or $ command")))
                                        .child(Textarea::new(&auto_inputs.automation_prompt)
                                            .min_h(px(116.)).max_h(px(156.))
                                            .text_size(px(14.)).line_height(px(20.))
                                            .rounded(px(12.)).bg(rgb(c.dock_bg))
                                            .aria_label(self.tr("任务或 $ 命令", "Task or $ command"))),
                                )
                        })
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .children([
                                    desktop_state::AutomationScheduleKind::Interval,
                                    desktop_state::AutomationScheduleKind::Daily,
                                    desktop_state::AutomationScheduleKind::Weekly,
                                    desktop_state::AutomationScheduleKind::Cron,
                                ].into_iter().map(|kind| {
                                    let lbl = if is_zh { kind.label_zh() } else { kind.label_en() };
                                    Button::new(format!("sched-kind-{kind:?}"))
                                        .ghost()
                                        .small()
                                        .selected(self.auto_state.automation_schedule_kind == kind)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.auto_state.automation_schedule_kind = kind;
                                            cx.notify();
                                        }))
                                }))
                                .child(
                                    Button::new("auto-wt-toggle")
                                        .ghost()
                                        .small()
                                        .selected(self.auto_state.automation_use_worktree)
                                        .child(self.tr("Worktree 隔离运行", "Worktree Isolated"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.auto_state.automation_use_worktree = !this.auto_state.automation_use_worktree;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("auto-reuse-thread-toggle")
                                        .ghost()
                                        .small()
                                        .selected(self.auto_state.automation_reuse_thread)
                                        .child(self.tr("复用线程上下文", "Reuse Thread Context"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.auto_state.automation_reuse_thread = !this.auto_state.automation_reuse_thread;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .children(desktop_state::AutomationTriggerKind::ALL.into_iter().map(|tk| {
                                    let lbl = if is_zh { tk.label_zh() } else { tk.label_en() };
                                    Button::new(format!("trig-kind-{tk:?}"))
                                        .ghost()
                                        .xsmall()
                                        .selected(self.auto_state.automation_trigger_kind == tk)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.auto_state.automation_trigger_kind = tk;
                                            cx.notify();
                                        }))
                                })),
                        )
                        .when(
                            self.auto_state.automation_trigger_kind
                                != desktop_state::AutomationTriggerKind::Schedule,
                            |f| {
                                f.when_some(self.auto_state.inputs.as_ref(), |f, auto_inputs| {
                                    f.child(automation_field(
                                        self.tr("事件过滤词（分支 / 标签 / 路径）", "Event Filter (branch / label / path)"),
                                        &auto_inputs.automation_trigger_filter_input,
                                        c,
                                    ))
                                })
                            },
                        )
                        .when(
                            self.auto_state.automation_schedule_kind == desktop_state::AutomationScheduleKind::Interval,
                            |f| {
                                f.when_some(self.auto_state.inputs.as_ref(), |f, auto_inputs| {
                                    f.child(automation_field(
                                        self.tr("间隔（分钟）", "Interval (minutes)"),
                                        &auto_inputs.automation_minutes,
                                        c,
                                    ))
                                })
                            },
                        )
                        .when(
                            self.auto_state.automation_schedule_kind == desktop_state::AutomationScheduleKind::Cron,
                            |f| {
                                f.when_some(self.auto_state.inputs.as_ref(), |f, auto_inputs| {
                                    f.child(automation_field(
                                        self.tr("Cron 表达式（分 时 日 月 周，UTC）", "Cron (min hour dom mon dow, UTC)"),
                                        &auto_inputs.automation_cron_input,
                                        c,
                                    ))
                                })
                            },
                        )
                        .when(!self.auto_state.automation_error.is_empty(), |view| {
                            view.child(
                                div()
                                    .text_color(rgb(c.workflow_error))
                                    .child(self.auto_state.automation_error.clone()),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .child(action(
                                    "save-automation",
                                    self.tr("保存", "Save"),
                                    Glyph::Check,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_automation(cx)
                                })))
                                .child(action(
                                    "cancel-automation",
                                    self.tr("取消", "Cancel"),
                                    Glyph::X,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.auto_state.automation_form = false;
                                    cx.notify();
                                }))),
                        ),
                )
            })
            .when(self.auto_state.automations_tab == 0 && self.auto_state.automations.is_empty(), |view| {
                view.child(
                    div()
                        .min_h(px(226.))
                        .p_4()
                        .v_flex()
                        .gap_3()
                        .items_center()
                        .justify_center()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.root_bg))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.tr("还没有自动化任务，可从下方本地 / GitHub 模板快速创建：", "No automations yet — pick a local / GitHub template to start:"))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .justify_center()
                                .gap(px(6.))
                                .children(crate::ui_primitives::BUILTIN_AUTOMATION_TEMPLATES.iter().enumerate().map(|(tpl_idx, tpl)| {
                                    let lbl = if is_zh { tpl.name_zh } else { tpl.name_en };
                                    Button::new(format!("auto-tpl-empty-{}", tpl.id))
                                        .secondary()
                                        .xsmall()
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_automation_template(tpl_idx, window, cx);
                                        }))
                                })),
                        ),
                )
            })
            .when(self.auto_state.automations_tab == 0 && !self.auto_state.automations.is_empty(), |view| {
                view.child(div().grid().grid_cols(automation_grid_columns(window.viewport_size().width)).gap_4()
                    .children(self.auto_state.automations.iter().map(|job| {
                        let edit = job.id.clone();
                        let job_id = job.id.clone();
                        let app = cx.entity().downgrade();
                        let enabled = job.enabled;
                        let toggle_label = if enabled { self.tr("暂停", "Pause") } else { self.tr("启用", "Enable") };
                        let edit_label = self.tr("编辑", "Edit");
                        let run_label = self.tr("立即后台运行", "Run in Background");
                        let dry_run_label = self.tr("只读试跑 (Dry-Run)", "Dry-Run (Read-Only)");
                        let export_gh_label = self.tr(
                            "导出为 GitHub Actions YAML",
                            "Export GitHub Actions YAML",
                        );
                        let delete_label = self.tr("删除", "Delete");
                        let sched_text = match job.schedule_kind {
                            desktop_state::AutomationScheduleKind::Interval => {
                                automation_schedule_label(job.minutes, is_zh)
                            }
                            desktop_state::AutomationScheduleKind::Cron => {
                                format!("cron: {}", job.cron_expr)
                            }
                            other => if is_zh { other.label_zh() } else { other.label_en() }.into(),
                        };
                        div().relative().h(px(136.)).min_w_0()
                            .child(Button::new(format!("automation-{}", job.id)).custom(
                                gpui_kit::component::button::ButtonCustomVariant::new(cx)
                                    .color(rgb(c.root_bg).into())
                                    .hover(rgba(c.hover).into())
                                    .active(rgba(c.selected).into())
                            )
                                .w_full().h_full().min_w_0().p_3().rounded(px(12.))
                                .border_1().border_color(rgba(c.card_border))
                                .accessibility_label(format!("{} · {}", job.name, edit_label))
                                .child(div().w_full().h_full().min_w_0().v_flex().gap_3()
                                    .child(div().pr(px(48.)).truncate().text_size(px(14.)).line_height(px(20.)).font_medium().child(job.name.clone()))
                                    .child(div().h(px(40.)).min_h(px(40.)).overflow_hidden().whitespace_normal().text_size(px(14.)).line_height(px(20.)).text_color(rgba(c.foreground_subtle)).child(job.prompt.clone()))
                                    .child(div().h(px(24.)).h_flex().gap_2().min_w_0().text_size(px(13.)).text_color(rgba(c.foreground_subtle))
                                        .child(Icon::new(Glyph::Clock).size(px(15.)))
                                        .child(div().flex_1().min_w_0().truncate().child(sched_text))
                                        .when(job.use_worktree, |r| {
                                            r.child(div().rounded(px(5.)).px(px(5.)).py(px(1.)).bg(rgba(c.card_user_bg)).text_size(px(10.)).child("WT"))
                                        })
                                        .child(div().rounded(px(6.)).px(px(6.)).py(px(2.)).bg(rgba(c.card_user_bg)).child(if enabled {self.tr("已启用", "Enabled")} else {self.tr("已暂停", "Paused")}))))
                                .on_click(cx.listener(move |this, _, window, cx| this.edit_automation(Some(edit.clone()), window, cx))))
                            .child(icon_button(format!("automation-menu-{}", job.id), self.tr("任务操作", "Task actions"), Glyph::Ellipsis)
                                .w(px(24.)).h(px(24.)).rounded(px(6.))
                                .absolute().right(px(12.)).top(px(12.))
                                .dropdown_menu(move |menu, _, _| {
                                    let toggle_app=app.clone();let toggle_id=job_id.clone();
                                    let run_app=app.clone();let run_id=job_id.clone();
                                    let dry_app=app.clone();let dry_id=job_id.clone();
                                    let gh_app=app.clone();let gh_id=job_id.clone();
                                    let edit_app=app.clone();let edit_id=job_id.clone();
                                    let delete_app=app.clone();let delete_id=job_id.clone();
                                    menu.item(PopupMenuItem::new(toggle_label).on_click(move |_, _, cx| {
                                        let _=toggle_app.update(cx, |this, cx| {
                                            if let Some(job)=this.auto_state.automations.iter_mut().find(|job|job.id==toggle_id) {
                                                job.enabled = !job.enabled;
                                                job.next_run = job.next_run_after(desktop_state::now());
                                            }
                                            this.persist_active_session();cx.notify();
                                        });
                                    }))
                                    .item(PopupMenuItem::new(run_label).on_click(move |_, _, cx| {
                                        let _=run_app.update(cx, |this, cx| {
                                            this.run_automation_now(&run_id, cx);
                                        });
                                    }))
                                    .item(PopupMenuItem::new(dry_run_label).on_click(move |_, _, cx| {
                                        let _=dry_app.update(cx, |this, cx| {
                                            this.dry_run_automation(&dry_id, cx);
                                        });
                                    }))
                                    .item(PopupMenuItem::new(export_gh_label).on_click(move |_, _, cx| {
                                        let _=gh_app.update(cx, |this, cx| {
                                            this.export_automation_to_github_actions(&gh_id, cx);
                                        });
                                    }))
                                    .item(PopupMenuItem::new(edit_label).on_click(move |_, window, cx| {
                                        let _=edit_app.update(cx, |this,cx| this.edit_automation(Some(edit_id.clone()),window,cx));
                                    }))
                                    .item(PopupMenuItem::new(delete_label).on_click(move |_, _, cx| {
                                        let _=delete_app.update(cx, |this,cx| {
                                            this.auto_state.automations.retain(|job|job.id!=delete_id);
                                            this.persist_active_session();cx.notify();
                                        });
                                    }))
                                }))
                    })))
            })
            .into_any_element()
    }
}
