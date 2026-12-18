use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiagLogLevel {
    Info,
    Warn,
    Error,
}

impl DiagLogLevel {
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::Info => 0,
            Self::Warn => 1,
            Self::Error => 2,
        }
    }

    pub(crate) fn badge(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERR ",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiagLogRow {
    pub(crate) timestamp_ms: i64,
    pub(crate) timestamp_label: String,
    pub(crate) source_id: String,
    pub(crate) level: DiagLogLevel,
    pub(crate) message: String,
}

pub(crate) fn filter_diag_log_rows(
    rows: &[DiagLogRow],
    source_filter: &str,
    min_level_rank: u8,
    cleared_at_ms: i64,
) -> Vec<DiagLogRow> {
    let want_all = source_filter.is_empty() || source_filter == "all";
    rows.iter()
        .filter(|r| {
            r.timestamp_ms >= cleared_at_ms
                && (want_all || r.source_id == source_filter)
                && r.level.rank() >= min_level_rank
        })
        .cloned()
        .collect()
}

fn now_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn format_hms_label(timestamp_ms: i64) -> String {
    if timestamp_ms <= 0 {
        return "00:00".to_string();
    }
    let total_secs = (timestamp_ms / 1000).rem_euclid(86_400);
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    format!("{h:02}:{m:02}")
}

impl PiDesktopApp {
    fn collect_diagnostic_log_rows(
        &self,
        cx: &mut Context<Self>,
    ) -> (Vec<String>, Vec<DiagLogRow>) {
        let mut sources: Vec<String> = vec![
            "host-sandbox".to_string(),
            "lifecycle-hooks".to_string(),
            "workspace-mcp".to_string(),
        ];
        let mut rows: Vec<DiagLogRow> = Vec::new();
        let fallback_ts = now_epoch_ms();

        // 1. Host & Sandbox runtime diagnostics
        if let Some(err) = &self.review.error {
            if !err.trim().is_empty() {
                rows.push(DiagLogRow {
                    timestamp_ms: fallback_ts,
                    timestamp_label: "git".to_string(),
                    source_id: "host-sandbox".to_string(),
                    level: DiagLogLevel::Warn,
                    message: format!("Review probe: {}", err.trim()),
                });
            }
        }
        for ev in &self.activity.activity_events {
            let level = match ev.kind {
                ActivityEventKind::Error => DiagLogLevel::Error,
                ActivityEventKind::Warning => DiagLogLevel::Warn,
                ActivityEventKind::Info | ActivityEventKind::Success => DiagLogLevel::Info,
            };
            let msg = if ev.detail.trim().is_empty() {
                ev.title.clone()
            } else {
                format!("{} — {}", ev.title, ev.detail.trim())
            };
            rows.push(DiagLogRow {
                timestamp_ms: ev.timestamp_ms,
                timestamp_label: format_hms_label(ev.timestamp_ms),
                source_id: "host-sandbox".to_string(),
                level,
                message: msg,
            });
        }

        // 2. Lifecycle Hooks SHA-256 trust & admission diagnostics
        if self.preferences.enforce_hook_hash_trust {
            let entries = self.cached_hook_trust_entries(cx);
            for entry in entries.iter() {
                if !entry.hook.enabled {
                    continue;
                }
                let src_id = format!("hook:{}", entry.hook.id);
                if !sources.iter().any(|s| s == &src_id) {
                    sources.push(src_id.clone());
                }
                let name = if entry.hook.name.trim().is_empty() {
                    entry.hook.id.as_str()
                } else {
                    entry.hook.name.as_str()
                };
                let (level, status_label) = match &entry.status {
                    cnx_runtime::HookTrustStatus::BlockedByManagedOnlyPolicy => (
                        DiagLogLevel::Error,
                        "blocked by managed-only policy".to_string(),
                    ),
                    cnx_runtime::HookTrustStatus::ManagedTrusted => {
                        (DiagLogLevel::Info, "managed trusted".to_string())
                    }
                    cnx_runtime::HookTrustStatus::Trusted { hash } => (
                        DiagLogLevel::Info,
                        format!("trusted [{}]", &hash[..hash.len().min(12)]),
                    ),
                    cnx_runtime::HookTrustStatus::NeedsReview { current_hash, .. } => (
                        DiagLogLevel::Warn,
                        format!(
                            "pending admission [{}]",
                            &current_hash[..current_hash.len().min(12)]
                        ),
                    ),
                };
                rows.push(DiagLogRow {
                    timestamp_ms: fallback_ts,
                    timestamp_label: "hook".to_string(),
                    source_id: "lifecycle-hooks".to_string(),
                    level,
                    message: format!("{name} ({:?}) — {status_label}", entry.hook.event),
                });
            }
        }

        // 3. Workspace .mcp.json / .codex/mcp.json admission rows
        let ws_mcp = self.cached_workspace_mcp_scan(cx);
        for decl in &ws_mcp.declarations {
            let src_id = format!("mcp:{}", decl.server_id);
            if !sources.iter().any(|s| s == &src_id) {
                sources.push(src_id.clone());
            }
            let is_trusted = self
                .preferences
                .trusted_workspace_mcp_hashes
                .values()
                .any(|h| h == &decl.sha256_digest);
            rows.push(DiagLogRow {
                timestamp_ms: fallback_ts,
                timestamp_label: "mcp".to_string(),
                source_id: src_id,
                level: if is_trusted {
                    DiagLogLevel::Info
                } else {
                    DiagLogLevel::Warn
                },
                message: format!(
                    "Workspace MCP `{}` ({}, {}) — {} [sha256:{}]",
                    decl.server_id,
                    decl.source_rel_path,
                    decl.transport_summary,
                    if is_trusted {
                        "trusted"
                    } else {
                        "untrusted / pending admission"
                    },
                    &decl.sha256_digest[..decl.sha256_digest.len().min(12)],
                ),
            });
        }

        (sources, rows)
    }

    pub(super) fn extension_logs_panel(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = Theme::global(cx).is_dark();
        let warning_bg = colors.semantic(dark).warning_surface;
        let code_px = self.code_text_px();
        let active_source = self.overlay_ui.ext_logs_source_filter.clone();
        let min_level = self.overlay_ui.ext_logs_level_filter;
        let auto_scroll = self.overlay_ui.ext_logs_auto_scroll;
        let cleared_at_ms = self.overlay_ui.ext_logs_cleared_at_ms;

        let (sources, all_rows) = self.collect_diagnostic_log_rows(cx);
        let visible_rows =
            filter_diag_log_rows(&all_rows, &active_source, min_level, cleared_at_ms);

        let source_btn_label: SharedString = if active_source.is_empty() || active_source == "all" {
            self.tr("all", "all").into()
        } else {
            active_source.clone().into()
        };
        let level_btn_label: SharedString = match min_level {
            2 => self.tr("仅错误", "Errors").into(),
            1 => self.tr("警告+", "Warn+").into(),
            _ => self.tr("全部级别", "All levels").into(),
        };

        let sources_for_menu = sources.clone();
        let active_source_menu = active_source.clone();
        let entity_src = cx.entity().downgrade();
        let source_trigger = Button::new("ext-logs-source-filter")
            .small()
            .ghost()
            .child(
                div()
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(11.))
                    .text_color(rgb(colors.text_primary))
                    .child(source_btn_label),
            )
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _window, _cx| {
                let e_all = entity_src.clone();
                menu = menu.item(
                    PopupMenuItem::new("all")
                        .checked(active_source_menu == "all" || active_source_menu.is_empty())
                        .on_click(move |_, _, cx| {
                            let _ = e_all.update(cx, |this, cx| {
                                this.overlay_ui.ext_logs_source_filter = "all".to_string();
                                this.notify_review(cx);
                            });
                        }),
                );
                for src in &sources_for_menu {
                    let src_val = src.clone();
                    let checked = active_source_menu == src_val;
                    let e_item = entity_src.clone();
                    menu = menu.item(
                        PopupMenuItem::new(src_val.clone())
                            .checked(checked)
                            .on_click(move |_, _, cx| {
                                let next = src_val.clone();
                                let _ = e_item.update(cx, |this, cx| {
                                    this.overlay_ui.ext_logs_source_filter = next;
                                    this.notify_review(cx);
                                });
                            }),
                    );
                }
                menu
            });

        let entity_lvl = cx.entity().downgrade();
        let is_zh = self.language == Language::Chinese;
        let level_trigger = Button::new("ext-logs-level-filter")
            .small()
            .ghost()
            .label(level_btn_label)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _window, _cx| {
                let e0 = entity_lvl.clone();
                let e1 = entity_lvl.clone();
                let e2 = entity_lvl.clone();
                menu.item(
                    PopupMenuItem::new(if is_zh {
                        "全部级别 (All)"
                    } else {
                        "All levels"
                    })
                    .checked(min_level == 0)
                    .on_click(move |_, _, cx| {
                        let _ = e0.update(cx, |this, cx| {
                            this.overlay_ui.ext_logs_level_filter = 0;
                            this.notify_review(cx);
                        });
                    }),
                )
                .item(
                    PopupMenuItem::new(if is_zh {
                        "警告与错误 (Warn+)"
                    } else {
                        "Warnings & Errors"
                    })
                    .checked(min_level == 1)
                    .on_click(move |_, _, cx| {
                        let _ = e1.update(cx, |this, cx| {
                            this.overlay_ui.ext_logs_level_filter = 1;
                            this.notify_review(cx);
                        });
                    }),
                )
                .item(
                    PopupMenuItem::new(if is_zh {
                        "仅错误 (Error)"
                    } else {
                        "Errors only"
                    })
                    .checked(min_level == 2)
                    .on_click(move |_, _, cx| {
                        let _ = e2.update(cx, |this, cx| {
                            this.overlay_ui.ext_logs_level_filter = 2;
                            this.notify_review(cx);
                        });
                    }),
                )
            });

        let copy_payload: String = visible_rows
            .iter()
            .map(|r| {
                format!(
                    "{} {} [{}] {}",
                    r.timestamp_label,
                    r.level.badge().trim(),
                    r.source_id,
                    r.message
                )
            })
            .collect::<Vec<_>>()
            .join("\n");

        div()
            .id("extension-logs-pane")
            .v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(rgba(colors.card_border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(source_trigger)
                            .child(level_trigger)
                            .child(
                                div()
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_size(px(10.5))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .pl(px(4.))
                                    .child(format!("{}", visible_rows.len())),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("ext-logs-autoscroll")
                                    .small()
                                    .ghost()
                                    .label(if auto_scroll {
                                        self.tr("跟随: 开", "Follow: On")
                                    } else {
                                        self.tr("跟随: 关", "Follow: Off")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.overlay_ui.ext_logs_auto_scroll =
                                            !this.overlay_ui.ext_logs_auto_scroll;
                                        this.notify_review(cx);
                                    })),
                            )
                            .child(
                                icon_button("ext-logs-copy", self.tr("复制", "Copy"), Glyph::Copy)
                                    .tooltip(self.tr("复制可见日志", "Copy visible logs"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy_payload.clone(),
                                        ));
                                        this.push_toast(
                                            crate::toast_stack::ToastKind::Success,
                                            this.tr("已复制诊断日志", "Diagnostic logs copied"),
                                            None,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                icon_button("ext-logs-clear", self.tr("清空", "Clear"), Glyph::Trash)
                                    .tooltip(self.tr("清空当前视图", "Clear view"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.overlay_ui.ext_logs_cleared_at_ms =
                                            now_epoch_ms().saturating_add(1);
                                        this.push_toast(
                                            crate::toast_stack::ToastKind::Info,
                                            this.tr("已清空日志视图", "Log view cleared"),
                                            None,
                                            cx,
                                        );
                                        this.notify_review(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("extension-logs-scroll")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .py(px(4.))
                    .when(visible_rows.is_empty(), |el| {
                        el.child(
                            div()
                                .px(px(14.))
                                .py(px(24.))
                                .text_size(px(12.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(self.tr(
                                    "当前筛选条件下暂无宿主、Hook 或 MCP 诊断记录。",
                                    "No Host, Hook, or MCP diagnostic entries match the active filter.",
                                )),
                        )
                    })
                    .children(visible_rows.into_iter().enumerate().map(|(idx, row)| {
                        let level_fg = match row.level {
                            DiagLogLevel::Error => rgb(colors.workflow_error),
                            DiagLogLevel::Warn => rgb(colors.git_modified),
                            DiagLogLevel::Info => rgba(colors.foreground_subtle),
                        };
                        div()
                            .id(("ext-log-row", idx))
                            .h_flex()
                            .w_full()
                            .items_start()
                            .gap(px(8.))
                            .px(px(10.))
                            .py(px(3.5))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(code_px)
                            .when(row.level == DiagLogLevel::Warn, |el| el.bg(warning_bg))
                            .when(row.level == DiagLogLevel::Error, |el| {
                                el.bg(rgba(colors.destructive_surface))
                            })
                            .child(
                                div()
                                    .w(px(44.))
                                    .flex_shrink_0()
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(row.timestamp_label),
                            )
                            .child(
                                div()
                                    .w(px(38.))
                                    .flex_shrink_0()
                                    .text_color(level_fg)
                                    .child(row.level.badge()),
                            )
                            .child(
                                div()
                                    .w(px(124.))
                                    .flex_shrink_0()
                                    .truncate()
                                    .text_color(rgb(colors.workspace_admission_unread))
                                    .child(format!("[{}]", row.source_id)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(colors.text_primary))
                                    .child(row.message),
                            )
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{filter_diag_log_rows, DiagLogLevel, DiagLogRow};

    #[test]
    fn ext_logs_filter_respects_source_level_and_clear_watermark() {
        let sample = vec![
            DiagLogRow {
                timestamp_ms: 100,
                timestamp_label: "00:00".into(),
                source_id: "host-sandbox".into(),
                level: DiagLogLevel::Info,
                message: "boot ok".into(),
            },
            DiagLogRow {
                timestamp_ms: 200,
                timestamp_label: "00:00".into(),
                source_id: "lifecycle-hooks".into(),
                level: DiagLogLevel::Warn,
                message: "pending hook admission".into(),
            },
            DiagLogRow {
                timestamp_ms: 300,
                timestamp_label: "00:00".into(),
                source_id: "mcp:filesystem".into(),
                level: DiagLogLevel::Error,
                message: "transport closed".into(),
            },
        ];
        assert_eq!(filter_diag_log_rows(&sample, "all", 1, 0).len(), 2);
        assert_eq!(
            filter_diag_log_rows(&sample, "mcp:filesystem", 2, 0).len(),
            1
        );
        assert_eq!(filter_diag_log_rows(&sample, "all", 0, 250).len(), 1);
    }
}
