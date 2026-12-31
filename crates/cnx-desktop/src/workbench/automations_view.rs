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
        let run_count = self.auto_state.automation_runs.len();
        let paused_all = self.preferences.automations_paused_all;
        let quiet_hours = self.preferences.automation_quiet_hours;

        let mut project_choices: Vec<(String, String)> = Vec::new();
        let active_ws = self.active_workspace_dir().to_string_lossy().into_owned();
        let active_ws_name = self
            .active_workspace_dir()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_string();
        project_choices.push((active_ws.clone(), active_ws_name));
        for grp in &self.project_nav.project_tree_groups {
            let p = grp.root.to_string_lossy().into_owned();
            if !project_choices.iter().any(|(existing, _)| existing == &p) {
                project_choices.push((p, grp.name.clone()));
            }
        }
        if let Some(ref custom_ws) = self.auto_state.automation_form_workspace {
            if !custom_ws.trim().is_empty() && !project_choices.iter().any(|(p, _)| p == custom_ws)
            {
                let lbl = std::path::Path::new(custom_ws)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(custom_ws.as_str())
                    .to_string();
                project_choices.push((custom_ws.clone(), lbl));
            }
        }

        let mut model_choices: Vec<(String, String)> = Vec::new();
        for m in self.provider_ui.provider_registry.enabled_models() {
            if !model_choices.iter().any(|(id, _)| id == &m.model_id) {
                model_choices.push((m.model_id.clone(), m.display_name.clone()));
            }
        }
        if model_choices.is_empty() {
            for (lbl, id) in MODELS {
                model_choices.push(((*id).to_string(), (*lbl).to_string()));
            }
        }
        for cm in self
            .codex_eco
            .codex_model_catalog
            .iter()
            .filter(|m| m.visibility.as_deref() != Some("hide"))
            .take(16)
        {
            if !model_choices.iter().any(|(id, _)| id == &cm.slug) {
                model_choices.push((cm.slug.clone(), cm.display_name.clone()));
            }
        }

        let selected_ws = self
            .auto_state
            .automation_form_workspace
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| active_ws.clone());
        let selected_ws_label = project_choices
            .iter()
            .find(|(p, _)| p == &selected_ws)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| selected_ws.clone());

        let selected_model_label = self
            .auto_state
            .automation_form_model
            .as_ref()
            .map(|m| {
                model_choices
                    .iter()
                    .find(|(id, _)| id == m)
                    .map(|(_, name)| name.clone())
                    .unwrap_or_else(|| m.clone())
            })
            .unwrap_or_else(|| self.tr("默认模型", "Default Model").to_string());

        let effort_options: [(&'static str, &'static str, &'static str); 5] = [
            ("", "默认思考", "Default Effort"),
            ("low", "低 (Low)", "Low"),
            ("medium", "中 (Medium)", "Medium"),
            ("high", "高 (High)", "High"),
            ("xhigh", "极高 (XHigh)", "Extra High"),
        ];
        let selected_effort_raw = self
            .auto_state
            .automation_form_effort
            .as_deref()
            .unwrap_or("");
        let selected_effort_label = effort_options
            .iter()
            .find(|(code, _, _)| *code == selected_effort_raw)
            .map(|(_, zh, en)| if is_zh { *zh } else { *en })
            .unwrap_or(if is_zh {
                "默认思考"
            } else {
                "Default Effort"
            });

        let overflow_app = cx.entity().downgrade();
        let history_lbl = format!(
            "{} ({run_count})",
            self.tr("查看运行历史", "View Run History")
        );
        let import_codex_lbl = self.tr("从 ~/.codex 导入规则", "Import from ~/.codex");
        let sync_secret_lbl = self.tr(
            "同步 API Key 到 GitHub Secret",
            "Sync API Key to GitHub Secret",
        );
        let pause_all_lbl = if paused_all {
            self.tr("恢复全部自动化调度", "Resume All Automations")
        } else {
            self.tr("全局暂停全部自动化", "Pause All Automations")
        };
        let quiet_lbl = match quiet_hours {
            Some((s, e)) => {
                if is_zh {
                    format!("静默时段：{s:02}:00–{e:02}:00（点击切换）")
                } else {
                    format!("Quiet Hours: {s:02}:00–{e:02}:00 (Cycle)")
                }
            }
            None => self
                .tr("静默时段：已关闭（点击切换）", "Quiet Hours: Off (Cycle)")
                .to_string(),
        };
        let export_json_lbl = self.tr(
            "导出项目规则 (.codex/automations.json)",
            "Export .codex/automations.json",
        );
        let import_json_lbl = self.tr(
            "导入项目规则 (.codex/automations.json)",
            "Import .codex/automations.json",
        );
        let is_history_tab = self.auto_state.automations_tab == 2;

        div()
            .id("automations-scroll")
            .w_full()
            .min_w_0()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .px_4()
            .py_5()
            .gap_4()
            // Clean Official Header: Title + Segmented Control + New Automation + More menu
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(heading(self.t().automations))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .p(px(2.))
                                    .gap(px(2.))
                                    .rounded(px(9.))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .bg(rgba(c.card_user_bg))
                                    .child(
                                        Button::new("auto-tab-schedules")
                                            .ghost()
                                            .xsmall()
                                            .selected(self.auto_state.automations_tab == 0)
                                            .child(format!(
                                                "{} ({})",
                                                self.tr("规则", "Rules"),
                                                self.auto_state.automations.len()
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.auto_state.automations_tab = 0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("auto-tab-inbox")
                                            .ghost()
                                            .xsmall()
                                            .selected(self.auto_state.automations_tab == 1)
                                            .child(if unread_inbox > 0 {
                                                format!(
                                                    "{} ({unread_inbox})",
                                                    self.tr("收件箱", "Inbox")
                                                )
                                            } else {
                                                self.tr("收件箱", "Inbox").into()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.auto_state.automations_tab = 1;
                                                cx.notify();
                                            })),
                                    )
                                    .when(is_history_tab, |seg| {
                                        seg.child(
                                            Button::new("auto-tab-history-active")
                                                .ghost()
                                                .xsmall()
                                                .selected(true)
                                                .child(format!(
                                                    "{} ({run_count})",
                                                    self.tr("运行历史", "History")
                                                )),
                                        )
                                    }),
                            )
                            .when(paused_all, |row| {
                                row.child(
                                    div()
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded_full()
                                        .bg(rgba((c.workflow_active << 8) | 0x24))
                                        .text_size(px(11.))
                                        .text_color(rgb(c.workflow_active))
                                        .child(self.tr("已全局暂停", "Paused All")),
                                )
                            })
                            .when_some(quiet_hours, |row, (s, e)| {
                                row.child(
                                    div()
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded_full()
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(format!("Quiet {s:02}–{e:02}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("toggle-os-bg-scheduler")
                                    .secondary()
                                    .small()
                                    .selected(self.preferences.bg_automation_daemon_enabled)
                                    .tooltip(self.tr(
                                        "注册操作系统级后台定时唤醒任务（macOS LaunchAgent / Linux systemd --user / Windows 计划任务），关闭窗口后仍可按时执行到期自动化",
                                        "Register OS-level unattended scheduler (LaunchAgent / systemd --user / schtasks) so due automations run even while the app window is closed",
                                    ))
                                    .child(if self.preferences.bg_automation_daemon_enabled {
                                        self.tr("✓ 关窗后台守护", "✓ Unattended Daemon")
                                    } else {
                                        self.tr("关窗后台守护", "Unattended Daemon")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_os_background_scheduler_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("create-automation")
                                    .primary()
                                    .small()
                                    .icon(Glyph::Plus)
                                    .child(self.tr("新建自动化", "New automation"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.auto_state.automations_tab = 0;
                                        this.edit_automation(None, window, cx);
                                    })),
                            )
                            .child(
                                icon_button(
                                    "automations-more-menu",
                                    self.tr("更多自动化操作", "More automation actions"),
                                    Glyph::Ellipsis,
                                )
                                .dropdown_menu(move |menu, _, _| {
                                    let hist_app = overflow_app.clone();
                                    let codex_app = overflow_app.clone();
                                    let gh_app = overflow_app.clone();
                                    let pause_app = overflow_app.clone();
                                    let quiet_app = overflow_app.clone();
                                    let exp_app = overflow_app.clone();
                                    let imp_app = overflow_app.clone();
                                    menu.item(
                                        PopupMenuItem::new(history_lbl.clone())
                                            .checked(is_history_tab)
                                            .on_click(move |_, _, cx| {
                                                let _ = hist_app.update(cx, |this, cx| {
                                                    this.auto_state.automations_tab =
                                                        if this.auto_state.automations_tab == 2 {
                                                            0
                                                        } else {
                                                            2
                                                        };
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                    .separator()
                                    .item(PopupMenuItem::new(pause_all_lbl).checked(paused_all).on_click(
                                        move |_, _, cx| {
                                            let _ = pause_app.update(cx, |this, cx| {
                                                this.toggle_automations_paused_all(cx);
                                            });
                                        },
                                    ))
                                    .item(
                                        PopupMenuItem::new(quiet_lbl.clone())
                                            .checked(quiet_hours.is_some())
                                            .on_click(move |_, _, cx| {
                                                let _ = quiet_app.update(cx, |this, cx| {
                                                    this.cycle_automation_quiet_hours(cx);
                                                });
                                            }),
                                    )
                                    .separator()
                                    .item(PopupMenuItem::new(import_codex_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = codex_app.update(cx, |this, cx| {
                                                this.import_codex_automations(cx);
                                            });
                                        },
                                    ))
                                    .item(PopupMenuItem::new(export_json_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = exp_app.update(cx, |this, cx| {
                                                this.export_automations_bundle_action(cx);
                                            });
                                        },
                                    ))
                                    .item(PopupMenuItem::new(import_json_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = imp_app.update(cx, |this, cx| {
                                                this.import_automations_bundle_action(cx);
                                            });
                                        },
                                    ))
                                    .separator()
                                    .item(PopupMenuItem::new(sync_secret_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = gh_app.update(cx, |this, cx| {
                                                this.push_active_api_secret_to_github(cx);
                                            });
                                        },
                                    ))
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "按计划或 Git 事件自动在目标项目（本地工作区或隔离 Worktree）后台运行，结果自动投递至收件箱与待办中心。",
                        "Run scheduled or Git-triggered background tasks in Local or isolated Worktree environments; results arrive in Inbox & Activity.",
                    )),
            )
            .child(self.render_automations_engineering_hub(c, cx))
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
            // TAB 1: INBOX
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
                .child(
                    div()
                        .v_flex()
                        .gap_3()
                        .children(inbox_items.into_iter().map(|item| {
                            let open_id = item.id.clone();
                            let apply_id = item.id.clone();
                            let review_id = item.id.clone();
                                            let archive_id = item.id.clone();
                            let has_wt = item.worktree_path.is_some();
                            let confirm_apply = self.auto_state.inbox_apply_confirm.as_deref()
                                == Some(item.id.as_str());
                            let apply_target = item
                                .base_branch
                                .clone()
                                .unwrap_or_else(|| self.tr("目标分支", "target branch").to_string());
                            div()
                                .p_4()
                                .rounded(px(12.))
                                .border_1()
                                .border_color(if item.unread {
                                    rgb(c.link)
                                } else {
                                    rgba(c.card_border)
                                })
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
                                                .child(
                                                    div()
                                                        .font_semibold()
                                                        .child(item.automation_name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(2.))
                                                        .rounded_full()
                                                        .bg(rgba(c.card_user_bg))
                                                        .text_size(px(11.))
                                                        .child(item.status.clone()),
                                                )
                                                .when_some(
                                                    item.worktree_branch.clone(),
                                                    |r, br| {
                                                        r.child(
                                                            div()
                                                                .px(px(6.))
                                                                .py(px(2.))
                                                                .rounded_full()
                                                                .bg(rgba(c.card_user_bg))
                                                                .text_size(px(11.))
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                                .child(br),
                                                        )
                                                    },
                                                ),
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
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.open_inbox_item(
                                                                    &open_id, window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .when(has_wt && !confirm_apply, |r| {
                                                    r.child(
                                                        Button::new(format!(
                                                            "inbox-review-apply-{}",
                                                            item.id
                                                        ))
                                                        .ghost()
                                                        .small()
                                                        .child(self.tr("审查并应用", "Review & Apply"))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.begin_inbox_apply_review(
                                                                    &review_id, window, cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                                })
                                                .when(has_wt && confirm_apply, |r| {
                                                    r.child(
                                                        Button::new(format!(
                                                            "inbox-apply-{}",
                                                            item.id
                                                        ))
                                                        .primary()
                                                        .small()
                                                        .child(format!(
                                                            "{} {}",
                                                            self.tr("确认应用到", "Confirm apply to"),
                                                            apply_target
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.apply_inbox_worktree(
                                                                    &apply_id, cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "inbox-cancel-apply-{}",
                                                            item.id
                                                        ))
                                                        .ghost()
                                                        .small()
                                                        .child(self.tr("取消", "Cancel"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.cancel_inbox_apply(cx);
                                                            },
                                                        )),
                                                    )
                                                })
                                                .child(
                                                    Button::new(format!("inbox-arch-{}", item.id))
                                                        .ghost()
                                                        .small()
                                                        .child(self.tr("归档", "Archive"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.archive_inbox_item(
                                                                    &archive_id, cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(self.ui_text(13.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(item.summary),
                                )
                                .when(confirm_apply, |card| {
                                    card.child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(c.workflow_active))
                                            .child(format!(
                                                "{} {}（{}）",
                                                self.tr(
                                                    "已要求先审查变更；确认后仅将源工作树差异应用到",
                                                    "Review the changes first; confirming applies only the source worktree diff to"
                                                ),
                                                apply_target,
                                                item.worktree_path.clone().unwrap_or_default()
                                            )),
                                    )
                                })
                        })),
                )
            })
            // TAB 2: HISTORY (opened via ⋯ More Menu)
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
                            .child(
                                self.tr("暂无自动化执行历史", "No automation run history yet"),
                            ),
                    );
                }
                view.child(
                    div()
                        .v_flex()
                        .gap_2()
                        .children(self.auto_state.automation_runs.iter().take(40).map(|rec| {
                            let rerun_id = rec.automation_id.clone();
                            let rerun_dry = rec.dry_run;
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
                                                        Button::new(format!(
                                                            "push-auto-fix-{}",
                                                            rec.id
                                                        ))
                                                        .secondary()
                                                        .xsmall()
                                                        .child(
                                                            self.tr("推送修复分支", "Push Fix"),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.push_pr_automation_fix(
                                                                    push_sid.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                                })
                                                .child(
                                                    Button::new(format!("rerun-auto-{}", rec.id))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(if rec.dry_run {
                                                            self.tr("再次试跑", "Dry-Run again")
                                                        } else {
                                                            self.tr("重跑", "Rerun")
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if rerun_dry {
                                                                    this.dry_run_automation(
                                                                        &rerun_id, cx,
                                                                    );
                                                                } else {
                                                                    this.run_automation_now(
                                                                        &rerun_id, cx,
                                                                    );
                                                                }
                                                            },
                                                        )),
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
                        })),
                )
            })
            // TAB 0: AUTOMATION CREATION / EDIT FORM (with inline Project / Local-vs-Worktree / Model / Reasoning / Reuse-thread)
            .when(
                self.auto_state.automations_tab == 0 && self.auto_state.automation_form,
                |view| {
                    let ws_app = cx.entity().downgrade();
                    let model_app = cx.entity().downgrade();
                    let effort_app = cx.entity().downgrade();
                    let default_model_lbl = self.tr("跟随当前默认模型", "Follow Active Default Model");
                    let cur_model_opt = self.auto_state.automation_form_model.clone();
                    let cur_ws_val = selected_ws.clone();
                    let cur_effort_val = selected_effort_raw.to_string();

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
                                    .children(
                                        crate::ui_primitives::BUILTIN_AUTOMATION_TEMPLATES
                                            .iter()
                                            .enumerate()
                                            .map(|(tpl_idx, tpl)| {
                                                let lbl =
                                                    if is_zh { tpl.name_zh } else { tpl.name_en };
                                                Button::new(format!("auto-tpl-form-{}", tpl.id))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(lbl)
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.apply_automation_template(
                                                                tpl_idx, window, cx,
                                                            );
                                                        },
                                                    ))
                                            }),
                                    ),
                            )
                            // Official Inline Execution Context Bar: Target Project + Local/Worktree + Model + Reasoning + Same-Thread
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .p_2()
                                    .rounded(px(10.))
                                    .bg(rgba(c.card_user_bg))
                                    // 1. Target Project Picker
                                    .child(
                                        Button::new("auto-form-project-picker")
                                            .secondary()
                                            .xsmall()
                                            .icon(Glyph::Folder)
                                            .child(selected_ws_label)
                                            .dropdown_menu(move |mut menu, _, _| {
                                                for (ws_path, ws_name) in &project_choices {
                                                    let app = ws_app.clone();
                                                    let p = ws_path.clone();
                                                    let checked = cur_ws_val == p;
                                                    menu = menu.item(
                                                        PopupMenuItem::new(format!(
                                                            "{ws_name}  ({ws_path})"
                                                        ))
                                                        .checked(checked)
                                                        .on_click(move |_, _, cx| {
                                                            let _ = app.update(cx, |this, cx| {
                                                                this.auto_state
                                                                    .automation_form_workspace =
                                                                    Some(p.clone());
                                                                cx.notify();
                                                            });
                                                        }),
                                                    );
                                                }
                                                menu
                                            }),
                                    )
                                    // 2. Execution Target: Local vs Worktree segmented pills
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .p(px(1.))
                                            .gap(px(2.))
                                            .rounded(px(7.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .bg(rgb(c.card_bg))
                                            .child(
                                                Button::new("auto-env-local")
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(!self.auto_state.automation_use_worktree)
                                                    .child(self.tr("本地 (Local)", "Local"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.auto_state.automation_use_worktree = false;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Button::new("auto-env-worktree")
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(self.auto_state.automation_use_worktree)
                                                    .child(self.tr("隔离树 (Worktree)", "Worktree"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.auto_state.automation_use_worktree = true;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    // 3. Model Picker
                                    .child(
                                        Button::new("auto-form-model-picker")
                                            .secondary()
                                            .xsmall()
                                            .child(format!(
                                                "{}: {}",
                                                self.tr("模型", "Model"),
                                                selected_model_label
                                            ))
                                            .dropdown_menu(move |mut menu, _, _| {
                                                let def_app = model_app.clone();
                                                menu = menu
                                                    .item(
                                                        PopupMenuItem::new(default_model_lbl)
                                                            .checked(cur_model_opt.is_none())
                                                            .on_click(move |_, _, cx| {
                                                                let _ =
                                                                    def_app.update(cx, |this, cx| {
                                                                        this.auto_state
                                                                            .automation_form_model =
                                                                            None;
                                                                        cx.notify();
                                                                    });
                                                            }),
                                                    )
                                                    .separator();
                                                for (mid, mlabel) in &model_choices {
                                                    let app = model_app.clone();
                                                    let m_val = mid.clone();
                                                    let checked =
                                                        cur_model_opt.as_deref() == Some(mid.as_str());
                                                    menu = menu.item(
                                                        PopupMenuItem::new(mlabel.clone())
                                                            .checked(checked)
                                                            .on_click(move |_, _, cx| {
                                                                let _ = app.update(cx, |this, cx| {
                                                                    this.auto_state
                                                                        .automation_form_model =
                                                                        Some(m_val.clone());
                                                                    cx.notify();
                                                                });
                                                            }),
                                                    );
                                                }
                                                menu
                                            }),
                                    )
                                    // 4. Reasoning Effort Picker
                                    .child(
                                        Button::new("auto-form-effort-picker")
                                            .secondary()
                                            .xsmall()
                                            .child(selected_effort_label)
                                            .dropdown_menu(move |mut menu, _, _| {
                                                for (code, zh, en) in effort_options {
                                                    let app = effort_app.clone();
                                                    let lbl = if is_zh { zh } else { en };
                                                    let checked = cur_effort_val == code;
                                                    let next_opt = if code.is_empty() {
                                                        None
                                                    } else {
                                                        Some(code.to_string())
                                                    };
                                                    menu = menu.item(
                                                        PopupMenuItem::new(lbl)
                                                            .checked(checked)
                                                            .on_click(move |_, _, cx| {
                                                                let _ = app.update(cx, |this, cx| {
                                                                    this.auto_state
                                                                        .automation_form_effort =
                                                                        next_opt.clone();
                                                                    cx.notify();
                                                                });
                                                            }),
                                                    );
                                                }
                                                menu
                                            }),
                                    )
                                    // 5. Same-Thread Context Toggle
                                    .child(
                                        Button::new("auto-reuse-thread-toggle")
                                            .ghost()
                                            .xsmall()
                                            .selected(self.auto_state.automation_reuse_thread)
                                            .child(self.tr("复用同一线程", "Reuse Same Thread"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.auto_state.automation_reuse_thread =
                                                    !this.auto_state.automation_reuse_thread;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .when_some(self.auto_state.inputs.as_ref(), |col, auto_inputs| {
                                col.child(automation_field(
                                    self.tr("名称", "Name"),
                                    &auto_inputs.automation_name,
                                    c,
                                ))
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(14.))
                                                .line_height(px(20.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(self.tr("任务或 $ 命令", "Task or $ command")),
                                        )
                                        .child(
                                            Textarea::new(&auto_inputs.automation_prompt)
                                                .min_h(px(116.))
                                                .max_h(px(156.))
                                                .text_size(px(14.))
                                                .line_height(px(20.))
                                                .rounded(px(12.))
                                                .bg(rgb(c.dock_bg))
                                                .aria_label(
                                                    self.tr("任务或 $ 命令", "Task or $ command"),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .children(
                                        [
                                            desktop_state::AutomationScheduleKind::Interval,
                                            desktop_state::AutomationScheduleKind::Daily,
                                            desktop_state::AutomationScheduleKind::Weekly,
                                            desktop_state::AutomationScheduleKind::Cron,
                                        ]
                                        .into_iter()
                                        .map(|kind| {
                                            let lbl =
                                                if is_zh { kind.label_zh() } else { kind.label_en() };
                                            Button::new(format!("sched-kind-{kind:?}"))
                                                .ghost()
                                                .small()
                                                .selected(
                                                    self.auto_state.automation_schedule_kind == kind,
                                                )
                                                .child(lbl)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.auto_state.automation_schedule_kind = kind;
                                                    cx.notify();
                                                }))
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .children(
                                        desktop_state::AutomationTriggerKind::ALL.into_iter().map(
                                            |tk| {
                                                let lbl =
                                                    if is_zh { tk.label_zh() } else { tk.label_en() };
                                                Button::new(format!("trig-kind-{tk:?}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(
                                                        self.auto_state.automation_trigger_kind
                                                            == tk,
                                                    )
                                                    .child(lbl)
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.auto_state
                                                                .automation_trigger_kind = tk;
                                                            cx.notify();
                                                        },
                                                    ))
                                            },
                                        ),
                                    ),
                            )
                            .when(
                                self.auto_state.automation_trigger_kind
                                    == desktop_state::AutomationTriggerKind::IdleQueue,
                                |f| {
                                    f.child(
                                        div()
                                            .px_3()
                                            .py_2()
                                            .rounded(px(8.))
                                            .bg(rgba(c.idle_task_surface))
                                            .text_size(px(11.5))
                                            .text_color(rgb(c.idle_task_fg))
                                            .child(self.tr(
                                                "空闲队列模式：当无活跃运行任务且工作台空闲满 3 分钟时自动按队列派发执行。",
                                                "Idle Queue mode: automatically dispatches queued maintenance tasks when no runs are active and the desktop has been idle for 3+ minutes.",
                                            )),
                                    )
                                },
                            )
                            .when(
                                !matches!(
                                    self.auto_state.automation_trigger_kind,
                                    desktop_state::AutomationTriggerKind::Schedule
                                        | desktop_state::AutomationTriggerKind::IdleQueue
                                ),
                                |f| {
                                    f.when_some(
                                        self.auto_state.inputs.as_ref(),
                                        |f, auto_inputs| {
                                            f.child(automation_field(
                                                self.tr(
                                                    "事件过滤词（分支 / 标签 / 路径）",
                                                    "Event Filter (branch / label / path)",
                                                ),
                                                &auto_inputs.automation_trigger_filter_input,
                                                c,
                                            ))
                                        },
                                    )
                                },
                            )
                            .when(
                                self.auto_state.automation_schedule_kind
                                    == desktop_state::AutomationScheduleKind::Interval,
                                |f| {
                                    f.when_some(
                                        self.auto_state.inputs.as_ref(),
                                        |f, auto_inputs| {
                                            f.child(automation_field(
                                                self.tr("间隔（分钟）", "Interval (minutes)"),
                                                &auto_inputs.automation_minutes,
                                                c,
                                            ))
                                        },
                                    )
                                },
                            )
                            .when(
                                self.auto_state.automation_schedule_kind
                                    == desktop_state::AutomationScheduleKind::Cron,
                                |f| {
                                    f.when_some(
                                        self.auto_state.inputs.as_ref(),
                                        |f, auto_inputs| {
                                            f.child(automation_field(
                                                self.tr(
                                                    "Cron 表达式（分 时 日 月 周，UTC）",
                                                    "Cron (min hour dom mon dow, UTC)",
                                                ),
                                                &auto_inputs.automation_cron_input,
                                                c,
                                            ))
                                        },
                                    )
                                },
                            )
                            .child({
                                let prompt_live = self
                                    .auto_state
                                    .inputs
                                    .as_ref()
                                    .map(|inp| inp.automation_prompt.read(cx).value().to_string())
                                    .unwrap_or_default();
                                let probe_job = desktop_state::Automation {
                                    prompt: prompt_live,
                                    sandbox_mode: self.overlay_ui.automation_form_sandbox_mode,
                                    allow_network: self.overlay_ui.automation_form_allow_network,
                                    ..Default::default()
                                };
                                let preflight = probe_job.diagnose_automation_sandbox_preflight(
                                    self.preferences.sandbox_mode,
                                    self.preferences.sandbox_allow_network,
                                );
                                let cur_sb = self.overlay_ui.automation_form_sandbox_mode;
                                let cur_net = self.overlay_ui.automation_form_allow_network;
                                div()
                                    .v_flex()
                                    .gap_2()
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
                                                    .child(self.tr("任务专属沙箱：", "Job Sandbox:")),
                                            )
                                            .child(
                                                Button::new("auto-sb-inherit")
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(cur_sb.is_none())
                                                    .child(self.tr("跟随默认", "Inherit"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.overlay_ui.automation_form_sandbox_mode = None;
                                                        cx.notify();
                                                    })),
                                            )
                                            .children(cnx_runtime::SandboxMode::ALL.into_iter().map(|m| {
                                                let lbl = if is_zh { m.label_zh() } else { m.label_en() };
                                                Button::new(format!("auto-sb-{m:?}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(cur_sb == Some(m))
                                                    .child(lbl)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.overlay_ui.automation_form_sandbox_mode = Some(m);
                                                        cx.notify();
                                                    }))
                                            }))
                                            .child(
                                                Button::new("auto-sb-net-toggle")
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(cur_net == Some(true))
                                                    .child(match cur_net {
                                                        Some(true) => self.tr("允许联网", "Network: Allow"),
                                                        Some(false) => self.tr("禁止联网", "Network: Block"),
                                                        None => self.tr("联网：跟随默认", "Network: Inherit"),
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.overlay_ui.automation_form_allow_network = match this.overlay_ui.automation_form_allow_network {
                                                            None => Some(true),
                                                            Some(true) => Some(false),
                                                            Some(false) => None,
                                                        };
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .when_some(preflight, |col, diag| {
                                        let rec_mode = diag.recommended_mode;
                                        let rec_net = diag.recommended_allow_network;
                                        let warn_txt = if is_zh { diag.warning_zh } else { diag.warning_en };
                                        col.child(
                                            div()
                                                .id("automation-sandbox-preflight-banner")
                                                .px_3()
                                                .py_2()
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgb(c.workflow_active))
                                                .bg(rgba((c.workflow_active << 8) | 0x14))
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
                                                        .text_color(rgb(c.workflow_active))
                                                        .child(warn_txt),
                                                )
                                                .child(
                                                    Button::new("auto-sb-apply-recommended")
                                                        .secondary()
                                                        .xsmall()
                                                        .child(self.tr(
                                                            "一键应用推荐权限",
                                                            "Apply Recommended Permissions",
                                                        ))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.overlay_ui.automation_form_sandbox_mode = Some(rec_mode);
                                                            this.overlay_ui.automation_form_allow_network = Some(rec_net);
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                    })
                            })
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
                                    .child(
                                        action(
                                            "save-automation",
                                            self.tr("保存", "Save"),
                                            Glyph::Check,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_automation(cx)
                                        })),
                                    )
                                    .child(
                                        action(
                                            "cancel-automation",
                                            self.tr("取消", "Cancel"),
                                            Glyph::X,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.auto_state.automation_form = false;
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                },
            )
            // TAB 0: EMPTY STATE
            .when(
                self.auto_state.automations_tab == 0 && self.auto_state.automations.is_empty(),
                |view| {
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
                            .child(self.tr(
                                "还没有自动化任务，可从下方本地 / GitHub 模板快速创建：",
                                "No automations yet — pick a local / GitHub template to start:",
                            ))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .justify_center()
                                    .gap(px(6.))
                                    .children(
                                        crate::ui_primitives::BUILTIN_AUTOMATION_TEMPLATES
                                            .iter()
                                            .enumerate()
                                            .map(|(tpl_idx, tpl)| {
                                                let lbl =
                                                    if is_zh { tpl.name_zh } else { tpl.name_en };
                                                Button::new(format!("auto-tpl-empty-{}", tpl.id))
                                                    .secondary()
                                                    .xsmall()
                                                    .child(lbl)
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.apply_automation_template(
                                                                tpl_idx, window, cx,
                                                            );
                                                        },
                                                    ))
                                            }),
                                    ),
                            ),
                    )
                },
            )
            // TAB 0: AUTOMATION RULE CARDS
            .when(
                self.auto_state.automations_tab == 0 && !self.auto_state.automations.is_empty(),
                |view| {
                    view.child(
                        div()
                            .grid()
                            .grid_cols(automation_grid_columns(
                                crate::window_geometry::effective_viewport_size(window).width,
                            ))
                            .gap_4()
                            .children(self.auto_state.automations.iter().map(|job| {
                                let edit = job.id.clone();
                                let job_id = job.id.clone();
                                let app = cx.entity().downgrade();
                                let enabled = job.enabled;
                                let toggle_label = if enabled {
                                    self.tr("暂停", "Pause")
                                } else {
                                    self.tr("启用", "Enable")
                                };
                                let edit_label = self.tr("编辑", "Edit");
                                let run_label = self.tr("立即后台运行", "Run in Background");
                                let dry_run_label =
                                    self.tr("只读试跑 (Dry-Run)", "Dry-Run (Read-Only)");
                                let export_gh_label = self.tr(
                                    "导出为 GitHub Actions YAML",
                                    "Export GitHub Actions YAML",
                                );
                                let delete_label = self.tr("删除", "Delete");
                                let is_idle_job =
                                    job.trigger_kind == desktop_state::AutomationTriggerKind::IdleQueue;
                                let sched_text: String = if is_idle_job {
                                    self.tr("空闲队列 (空闲 ≥ 3m)", "Idle Queue (idle >= 3m)")
                                        .into()
                                } else {
                                    match job.schedule_kind {
                                        desktop_state::AutomationScheduleKind::Interval => {
                                            automation_schedule_label(job.minutes, is_zh)
                                        }
                                        desktop_state::AutomationScheduleKind::Cron => {
                                            format!("cron: {}", job.cron_expr)
                                        }
                                        other => if is_zh {
                                            other.label_zh()
                                        } else {
                                            other.label_en()
                                        }
                                        .into(),
                                    }
                                };
                                let proj_badge = job
                                    .workspace_dir
                                    .as_deref()
                                    .and_then(|p| std::path::Path::new(p).file_name())
                                    .and_then(|n| n.to_str())
                                    .map(str::to_string);
                                div()
                                    .relative()
                                    .h(px(142.))
                                    .min_w_0()
                                    .child(
                                        Button::new(format!("automation-{}", job.id))
                                            .custom(
                                                gpui_kit::component::button::ButtonCustomVariant::new(
                                                    cx,
                                                )
                                                .color(rgb(c.root_bg).into())
                                                .hover(rgba(c.hover).into())
                                                .active(rgba(c.selected).into()),
                                            )
                                            .w_full()
                                            .h_full()
                                            .min_w_0()
                                            .p_3()
                                            .rounded(px(12.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .accessibility_label(format!(
                                                "{} · {}",
                                                job.name, edit_label
                                            ))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h_full()
                                                    .min_w_0()
                                                    .v_flex()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .pr(px(48.))
                                                            .truncate()
                                                            .text_size(px(14.))
                                                            .line_height(px(20.))
                                                            .font_medium()
                                                            .child(job.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .h(px(40.))
                                                            .min_h(px(40.))
                                                            .overflow_hidden()
                                                            .whitespace_normal()
                                                            .text_size(px(13.))
                                                            .line_height(px(19.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(job.prompt.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .mt_auto()
                                                            .h(px(24.))
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(5.))
                                                            .min_w_0()
                                                            .text_size(px(12.))
                                                            .text_color(if is_idle_job {
                                                                gpui::Hsla::from(rgb(c.idle_task_fg))
                                                            } else {
                                                                gpui::Hsla::from(rgba(c.foreground_subtle))
                                                            })
                                                            .child(
                                                                Icon::new(Glyph::Clock)
                                                                    .size(px(14.)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .when(is_idle_job, |d| {
                                                                        d.px(px(5.))
                                                                            .py(px(1.))
                                                                            .rounded(px(4.))
                                                                            .bg(rgba(c.idle_task_surface))
                                                                    })
                                                                    .child(sched_text),
                                                            )
                                                            .when_some(proj_badge, |r, pn| {
                                                                r.child(
                                                                    div()
                                                                        .max_w(px(88.))
                                                                        .truncate()
                                                                        .rounded(px(5.))
                                                                        .px(px(5.))
                                                                        .py(px(1.))
                                                                        .bg(rgba(c.card_user_bg))
                                                                        .text_size(px(10.))
                                                                        .child(pn),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .rounded(px(5.))
                                                                    .px(px(5.))
                                                                    .py(px(1.))
                                                                    .bg(rgba(c.card_user_bg))
                                                                    .text_size(px(10.))
                                                                    .child(if job.use_worktree {
                                                                        "WT"
                                                                    } else {
                                                                        "Local"
                                                                    }),
                                                            )
                                                            .when_some(
                                                                job.model.as_deref(),
                                                                |r, mdl| {
                                                                    r.child(
                                                                        div()
                                                                            .max_w(px(72.))
                                                                            .truncate()
                                                                            .rounded(px(5.))
                                                                            .px(px(5.))
                                                                            .py(px(1.))
                                                                            .bg(rgba(
                                                                                c.card_user_bg,
                                                                            ))
                                                                            .text_size(px(10.))
                                                                            .child(mdl.to_string()),
                                                                    )
                                                                },
                                                            )
                                                            .child(
                                                                div()
                                                                    .rounded(px(6.))
                                                                    .px(px(6.))
                                                                    .py(px(2.))
                                                                    .bg(rgba(c.card_user_bg))
                                                                    .child(if enabled {
                                                                        self.tr(
                                                                            "已启用",
                                                                            "Enabled",
                                                                        )
                                                                    } else {
                                                                        self.tr(
                                                                            "已暂停",
                                                                            "Paused",
                                                                        )
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.edit_automation(
                                                    Some(edit.clone()),
                                                    window,
                                                    cx,
                                                )
                                            })),
                                    )
                                    .child(
                                        icon_button(
                                            format!("automation-menu-{}", job.id),
                                            self.tr("任务操作", "Task actions"),
                                            Glyph::Ellipsis,
                                        )
                                        .w(px(24.))
                                        .h(px(24.))
                                        .rounded(px(6.))
                                        .absolute()
                                        .right(px(12.))
                                        .top(px(12.))
                                        .dropdown_menu(move |menu, _, _| {
                                            let toggle_app = app.clone();
                                            let toggle_id = job_id.clone();
                                            let run_app = app.clone();
                                            let run_id = job_id.clone();
                                            let dry_app = app.clone();
                                            let dry_id = job_id.clone();
                                            let gh_app = app.clone();
                                            let gh_id = job_id.clone();
                                            let edit_app = app.clone();
                                            let edit_id = job_id.clone();
                                            let delete_app = app.clone();
                                            let delete_id = job_id.clone();
                                            menu.item(PopupMenuItem::new(toggle_label).on_click(
                                                move |_, _, cx| {
                                                    let _ = toggle_app.update(cx, |this, cx| {
                                                        if let Some(job) = this
                                                            .auto_state
                                                            .automations
                                                            .iter_mut()
                                                            .find(|job| job.id == toggle_id)
                                                        {
                                                            job.enabled = !job.enabled;
                                                            job.next_run = job.next_run_after(
                                                                desktop_state::now(),
                                                            );
                                                        }
                                                        this.persist_active_session();
                                                        cx.notify();
                                                    });
                                                },
                                            ))
                                            .item(PopupMenuItem::new(run_label).on_click(
                                                move |_, _, cx| {
                                                    let _ = run_app.update(cx, |this, cx| {
                                                        this.run_automation_now(&run_id, cx);
                                                    });
                                                },
                                            ))
                                            .item(PopupMenuItem::new(dry_run_label).on_click(
                                                move |_, _, cx| {
                                                    let _ = dry_app.update(cx, |this, cx| {
                                                        this.dry_run_automation(&dry_id, cx);
                                                    });
                                                },
                                            ))
                                            .item(PopupMenuItem::new(export_gh_label).on_click(
                                                move |_, _, cx| {
                                                    let _ = gh_app.update(cx, |this, cx| {
                                                        this.export_automation_to_github_actions(
                                                            &gh_id, cx,
                                                        );
                                                    });
                                                },
                                            ))
                                            .item(PopupMenuItem::new(edit_label).on_click(
                                                move |_, window, cx| {
                                                    let _ = edit_app.update(cx, |this, cx| {
                                                        this.edit_automation(
                                                            Some(edit_id.clone()),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                },
                                            ))
                                            .item(PopupMenuItem::new(delete_label).on_click(
                                                move |_, _, cx| {
                                                    let _ = delete_app.update(cx, |this, cx| {
                                                        this.auto_state
                                                            .automations
                                                            .retain(|job| job.id != delete_id);
                                                        this.persist_active_session();
                                                        cx.notify();
                                                    });
                                                },
                                            ))
                                        }),
                                    )
                            })),
                    )
                },
            )
            .into_any_element()
    }

    pub(crate) fn toggle_os_background_scheduler_action(&mut self, cx: &mut Context<Self>) {
        let is_zh = self.language == Language::Chinese;
        if self.preferences.bg_automation_daemon_enabled {
            match cnx_runtime::bg_scheduler::uninstall_os_background_scheduler() {
                Ok(_) => {
                    self.preferences.bg_automation_daemon_enabled = false;
                    self.auto_state.automation_gh_notice = if is_zh {
                        "已卸载系统后台自动化定时守护（仅在应用窗口开启时调度）。".to_string()
                    } else {
                        "Uninstalled OS background automation scheduler.".to_string()
                    };
                    self.persist_active_session();
                }
                Err(err) => {
                    self.auto_state.automation_gh_notice = if is_zh {
                        format!("卸载系统后台守护失败：{err}")
                    } else {
                        format!("Failed to uninstall OS background scheduler: {err}")
                    };
                }
            }
        } else {
            let exe_opt = std::env::current_exe().ok();
            match cnx_runtime::bg_scheduler::install_os_background_scheduler(exe_opt.as_deref()) {
                Ok(status) => {
                    self.preferences.bg_automation_daemon_enabled = true;
                    let loc = status
                        .descriptor_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| status.platform_mechanism.to_string());
                    self.auto_state.automation_gh_notice = if is_zh {
                        format!(
                            "已开启关窗后台自动化守护（{} · {}），每 60 秒检查并执行到期规则。",
                            status.platform_mechanism, loc
                        )
                    } else {
                        format!(
                            "Enabled unattended OS scheduler ({} · {}), polling due rules every 60s.",
                            status.platform_mechanism, loc
                        )
                    };
                    self.persist_active_session();
                }
                Err(err) => {
                    self.auto_state.automation_gh_notice = if is_zh {
                        format!("安装系统后台守护失败：{err}")
                    } else {
                        format!("Failed to install OS background scheduler: {err}")
                    };
                }
            }
        }
        cx.notify();
    }
}
