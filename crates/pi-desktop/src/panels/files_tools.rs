use super::*;

impl PiDesktopApp {
    pub(super) fn files_env_drawer(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.dev_tools.env_editor_open {
            let snap_opt = self.dev_tools.env_snapshot.as_ref();
            let selected_file = &self.dev_tools.env_selected_file;
            Some(
                div()
                    .p_2()
                    .mb_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(div().text_size(px(11.5)).font_semibold().child(
                                        self.tr("本地 .env 脱敏编辑器", "Masked .env Editor"),
                                    ))
                                    .children(
                                        [".env", ".env.local", ".env.development"].into_iter().map(
                                            |f| {
                                                let active = selected_file == f;
                                                let f_str = f.to_string();
                                                Button::new(format!("env-sel-{f}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(active)
                                                    .child(f)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.select_env_file_action(
                                                            f_str.clone(),
                                                            cx,
                                                        );
                                                    }))
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                Button::new("env-close-btn")
                                    .ghost()
                                    .xsmall()
                                    .child("×")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_env_editor_action(cx);
                                    })),
                            ),
                    )
                    .when_some(snap_opt, |card, snap| {
                        let missing_count = snap.missing_from_example.len();
                        card.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(if snap.gitignored {
                                            rgb(colors.accent_green)
                                        } else {
                                            rgb(colors.workflow_error)
                                        })
                                        .child(if snap.gitignored {
                                            self.tr(
                                                "✓ 已受 .gitignore 保护",
                                                "✓ Protected by .gitignore",
                                            )
                                        } else {
                                            self.tr("⚠ 未加入 .gitignore", "⚠ Not in .gitignore")
                                        }),
                                )
                                .when(!snap.gitignored, |row| {
                                    row.child(
                                        Button::new("env-add-gitignore")
                                            .secondary()
                                            .xsmall()
                                            .child(
                                                self.tr("一键加入 .gitignore", "Add to .gitignore"),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.add_env_to_gitignore_action(cx);
                                            })),
                                    )
                                })
                                .when(missing_count > 0, |row| {
                                    row.child(
                                        Button::new("env-sync-example")
                                            .primary()
                                            .xsmall()
                                            .child(format!(
                                                "{} ({missing_count})",
                                                self.tr(
                                                    "补齐 .env.example 缺失键",
                                                    "Fill Missing Keys"
                                                )
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sync_missing_env_keys_action(cx);
                                            })),
                                    )
                                }),
                        )
                        .when(!snap.entries.is_empty(), |c| {
                            c.child(
                                div()
                                    .id("env-entries-scroll")
                                    .max_h(px(150.))
                                    .overflow_y_scroll()
                                    .v_flex()
                                    .gap(px(3.))
                                    .children(snap.entries.iter().map(|entry| {
                                        let revealed =
                                            self.dev_tools.env_revealed_keys.contains(&entry.key);
                                        let k_toggle = entry.key.clone();
                                        let k_del = entry.key.clone();
                                        let display_val = if revealed {
                                            entry.value.as_str()
                                        } else if entry.value.is_empty() {
                                            "(empty)"
                                        } else {
                                            "••••••••"
                                        };
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.card_user_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(
                                                        cx.theme().mono_font_family.clone(),
                                                    )
                                                    .text_size(px(10.5))
                                                    .child(format!(
                                                        "{} = {}",
                                                        entry.key, display_val
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("env-rev-{}", entry.key))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(if revealed {
                                                        self.tr("隐藏", "Hide")
                                                    } else {
                                                        self.tr("显示", "Show")
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            if !this
                                                                .dev_tools
                                                                .env_revealed_keys
                                                                .remove(&k_toggle)
                                                            {
                                                                this.dev_tools
                                                                    .env_revealed_keys
                                                                    .insert(k_toggle.clone());
                                                            }
                                                            this.notify_review(cx);
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("env-del-{}", entry.key))
                                                    .ghost()
                                                    .xsmall()
                                                    .child("×")
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.delete_env_key_action(
                                                                k_del.clone(),
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                    })),
                            )
                        })
                    })
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .items_center()
                            .child(
                                div().w(px(130.)).child(
                                    Input::new(&self.dev_tools.env_new_key_input).h(px(24.)),
                                ),
                            )
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.dev_tools.env_new_val_input).h(px(24.)),
                                ),
                            )
                            .child(
                                Button::new("env-save-key-btn")
                                    .primary()
                                    .xsmall()
                                    .child(self.tr("保存", "Save"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_env_key_action(window, cx);
                                    })),
                            ),
                    )
                    .when(!self.dev_tools.env_notice.is_empty(), |c| {
                        c.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(self.dev_tools.env_notice.clone()),
                        )
                    }),
            )
        } else {
            None
        }
    }

    pub(super) fn files_stats_drawer(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.dev_tools.workspace_stats_open {
            let st_opt = self.dev_tools.workspace_stats.as_ref();
            Some(
                div()
                    .p_2()
                    .mb_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div().text_size(px(11.5)).font_semibold().child(
                                    self.tr("仓库代码行数与大文件统计", "Workspace Code Stats"),
                                ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("fb-stats-refresh")
                                            .ghost()
                                            .xsmall()
                                            .disabled(self.dev_tools.workspace_stats_loading)
                                            .child(self.tr("重新统计", "Refresh"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_workspace_stats_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("fb-stats-close")
                                            .ghost()
                                            .xsmall()
                                            .child("×")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dev_tools.workspace_stats_open = false;
                                                this.notify_review(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when_some(st_opt, |card, stats| {
                        card.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(format!(
                                    "{} files · {} lines · {:.1} KB{}",
                                    stats.total_files,
                                    stats.total_lines,
                                    stats.total_bytes as f64 / 1024.0,
                                    if stats.truncated { " (capped)" } else { "" }
                                )),
                        )
                        .when(!stats.languages.is_empty(), |c| {
                            c.child(div().h_flex().flex_wrap().gap(px(4.)).children(
                                stats.languages.iter().take(8).map(|l| {
                                    div()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgba(colors.card_user_bg))
                                        .text_size(px(10.))
                                        .child(format!(
                                            ".{} ({} · {}L)",
                                            l.ext, l.file_count, l.line_count
                                        ))
                                }),
                            ))
                        })
                        .when(!stats.largest_files.is_empty(), |c| {
                            c.child(div().v_flex().gap(px(2.)).children(
                                stats.largest_files.iter().take(5).map(|lf| {
                                    let open_rel = lf.rel_path.clone();
                                    Button::new(format!("stat-lf-{}", lf.rel_path))
                                        .ghost()
                                        .xsmall()
                                        .w_full()
                                        .justify_start()
                                        .child(format!(
                                            "{} ({:.1} KB · {}L)",
                                            lf.rel_path,
                                            lf.bytes as f64 / 1024.0,
                                            lf.line_count
                                        ))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_file_preview_at_line(open_rel.clone(), 1, cx);
                                        }))
                                }),
                            ))
                        })
                    }),
            )
        } else {
            None
        }
    }

    pub(super) fn files_deps_drawer(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.dev_tools.ws_deps_open {
            let rep_opt = self.dev_tools.ws_deps_report.as_ref();
            Some(
                div()
                    .p_2()
                    .mb_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .child(div().text_size(px(11.5)).font_semibold().child(self.tr(
                                "工作区依赖清单 (Cargo / npm / Python)",
                                "Workspace Dependencies",
                            )))
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("fb-deps-outdated-btn")
                                            .secondary()
                                            .xsmall()
                                            .disabled(self.dev_tools.ws_deps_busy)
                                            .child(self.tr("查过时包", "Check Outdated"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.check_outdated_deps_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("fb-deps-ai-btn")
                                            .ghost()
                                            .xsmall()
                                            .disabled(self.is_executing || rep_opt.is_none())
                                            .child(self.tr("AI 评估", "Ask AI"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ask_ai_about_deps_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("fb-deps-close")
                                            .ghost()
                                            .xsmall()
                                            .child("×")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dev_tools.ws_deps_open = false;
                                                this.notify_review(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(!self.dev_tools.ws_deps_notice.is_empty(), |c| {
                        c.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(self.dev_tools.ws_deps_notice.clone()),
                        )
                    })
                    .when_some(rep_opt, |card, report| {
                        card.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(format!(
                                    "Manifests: {} · {} deps",
                                    if report.manifests_found.is_empty() {
                                        "none".to_string()
                                    } else {
                                        report.manifests_found.join(", ")
                                    },
                                    report.items.len()
                                )),
                        )
                        .children(report.items.iter().take(12).map(|dep| {
                            let badge = if let Some(lat) = dep.latest.as_deref() {
                                format!("-> {lat}")
                            } else if dep.dev {
                                "dev".to_string()
                            } else {
                                dep.ecosystem.clone()
                            };
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .child(format!(
                                            "[{}] {} ({})",
                                            dep.ecosystem, dep.name, dep.version_req
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(badge),
                                )
                        }))
                    }),
            )
        } else {
            None
        }
    }

    pub(super) fn files_caches_drawer(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.dev_tools.ws_caches_open {
            Some(
                div()
                    .p_2()
                    .mb_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(11.5)).font_semibold().child(
                                self.tr("构建缓存体积扫描与安全清理", "Build Cache Disk Inspector"),
                            ))
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("fb-caches-scan")
                                            .ghost()
                                            .xsmall()
                                            .disabled(self.dev_tools.ws_caches_busy)
                                            .child(self.tr("重扫", "Scan"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.scan_workspace_caches_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("fb-caches-close")
                                            .ghost()
                                            .xsmall()
                                            .child("×")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dev_tools.ws_caches_open = false;
                                                this.notify_review(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(!self.dev_tools.ws_caches_notice.is_empty(), |c| {
                        c.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(colors.accent_green))
                                .child(self.dev_tools.ws_caches_notice.clone()),
                        )
                    })
                    .children(self.dev_tools.ws_caches.iter().take(10).map(|entry| {
                        let rp = entry.rel_path.clone();
                        let confirming = self.dev_tools.ws_cache_confirm_path.as_deref()
                            == Some(entry.rel_path.as_str());
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(rgba(colors.card_user_bg))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .child(format!(
                                        "{} · {}",
                                        entry.rel_path,
                                        file_browser::format_bytes_human(entry.size_bytes)
                                    )),
                            )
                            .child(
                                Button::new(format!("fb-cache-clean-{}", entry.rel_path))
                                    .danger()
                                    .xsmall()
                                    .disabled(self.dev_tools.ws_caches_busy)
                                    .child(if confirming {
                                        self.tr("确认删除?", "Confirm Clean?")
                                    } else {
                                        self.tr("清理", "Clean")
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.clean_workspace_cache_action(rp.clone(), cx);
                                    })),
                            )
                    })),
            )
        } else {
            None
        }
    }
}
