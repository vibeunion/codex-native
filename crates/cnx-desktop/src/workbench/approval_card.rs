use super::*;
use cnx_runtime::{ToolApprovalDecision, ToolCall};

pub(crate) fn format_approval_preview(call: &ToolCall) -> String {
    match call.name.as_str() {
        "bash" | "exec_command" | "execute" | "shell" => call
            .arguments
            .get("command")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| call.arguments.to_string()),
        "write_file" => {
            let path = call
                .arguments
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("<unknown>");
            let bytes = call
                .arguments
                .get("content")
                .and_then(|v| v.as_str())
                .map(str::len)
                .unwrap_or(0);
            format!("{path} ({bytes} bytes)")
        }
        "edit_file" => {
            let path = call
                .arguments
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("<unknown>");
            let target_len = call
                .arguments
                .get("target_content")
                .and_then(|v| v.as_str())
                .map(|s| s.lines().count())
                .unwrap_or(0);
            let replace_len = call
                .arguments
                .get("replacement_content")
                .and_then(|v| v.as_str())
                .map(|s| s.lines().count())
                .unwrap_or(0);
            format!("{path} (-{target_len} / +{replace_len} lines)")
        }
        "desktop" => {
            let action = call
                .arguments
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("desktop");
            let detail = call
                .arguments
                .get("app")
                .and_then(|v| v.as_str())
                .map(|app| format!("app={app}"))
                .or_else(|| {
                    call.arguments
                        .get("x")
                        .and_then(|v| v.as_f64())
                        .zip(call.arguments.get("y").and_then(|v| v.as_f64()))
                        .map(|(x, y)| format!("({x:.0}, {y:.0})"))
                })
                .or_else(|| {
                    call.arguments
                        .get("text")
                        .and_then(|v| v.as_str())
                        .map(|t| format!("text={} chars", t.chars().count()))
                })
                .or_else(|| {
                    call.arguments
                        .get("hotkey")
                        .and_then(|v| v.as_str())
                        .map(|hk| format!("hotkey={hk}"))
                })
                .or_else(|| {
                    call.arguments
                        .get("keys")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            let joined: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                            format!("keys={}", joined.join("+"))
                        })
                })
                .unwrap_or_default();
            if detail.is_empty() {
                action.to_string()
            } else {
                format!("{action} ({detail})")
            }
        }
        "browser" => {
            let action = call
                .arguments
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("browser");
            let detail = call
                .arguments
                .get("url")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .or_else(|| {
                    call.arguments
                        .get("ref_id")
                        .and_then(|v| v.as_str())
                        .map(|r| format!("ref={r}"))
                })
                .or_else(|| {
                    call.arguments
                        .get("selector")
                        .and_then(|v| v.as_str())
                        .map(|s| format!("selector={s}"))
                })
                .unwrap_or_default();
            if detail.is_empty() {
                action.to_string()
            } else {
                format!("{action} ({detail})")
            }
        }
        "apply_patch" => {
            let lines = call
                .arguments
                .get("patch")
                .or_else(|| call.arguments.get("input"))
                .and_then(|v| v.as_str())
                .map(|s| s.lines().count())
                .unwrap_or(0);
            format!("apply_patch ({lines} lines)")
        }
        _ => serde_json::to_string_pretty(&call.arguments)
            .unwrap_or_else(|_| call.arguments.to_string()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffPreviewLineKind {
    Context,
    Added,
    Removed,
    Header,
}

pub(crate) struct CachedApprovalPreview {
    pub call_id: String,
    pub preview: String,
    pub diff_lines: std::sync::Arc<Vec<(DiffPreviewLineKind, String)>>,
}

pub(crate) fn build_approval_diff_preview(call: &ToolCall) -> Vec<(DiffPreviewLineKind, String)> {
    const MAX_DIFF_LINES: usize = 26;
    let mut lines: Vec<(DiffPreviewLineKind, String)> = Vec::new();
    match call.name.as_str() {
        "edit_file" => {
            let path = call
                .arguments
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("<unknown>");
            lines.push((DiffPreviewLineKind::Header, format!("--- a/{path}")));
            lines.push((DiffPreviewLineKind::Header, format!("+++ b/{path}")));
            if let Some(old) = call
                .arguments
                .get("target_content")
                .or_else(|| call.arguments.get("old_text"))
                .and_then(|v| v.as_str())
            {
                for l in old.lines() {
                    if lines.len() >= MAX_DIFF_LINES {
                        break;
                    }
                    lines.push((DiffPreviewLineKind::Removed, format!("- {l}")));
                }
            }
            if let Some(new) = call
                .arguments
                .get("replacement_content")
                .or_else(|| call.arguments.get("new_text"))
                .and_then(|v| v.as_str())
            {
                for l in new.lines() {
                    if lines.len() >= MAX_DIFF_LINES {
                        break;
                    }
                    lines.push((DiffPreviewLineKind::Added, format!("+ {l}")));
                }
            }
        }
        "apply_patch" => {
            if let Some(raw) = call
                .arguments
                .get("patch")
                .or_else(|| call.arguments.get("input"))
                .and_then(|v| v.as_str())
            {
                for raw_line in raw.lines() {
                    if lines.len() >= MAX_DIFF_LINES {
                        lines.push((
                            DiffPreviewLineKind::Context,
                            "... (diff preview truncated)".into(),
                        ));
                        break;
                    }
                    let kind = if raw_line.starts_with("@@")
                        || raw_line.starts_with("***")
                        || raw_line.starts_with("--- ")
                        || raw_line.starts_with("+++ ")
                    {
                        DiffPreviewLineKind::Header
                    } else if raw_line.starts_with('+') {
                        DiffPreviewLineKind::Added
                    } else if raw_line.starts_with('-') {
                        DiffPreviewLineKind::Removed
                    } else {
                        DiffPreviewLineKind::Context
                    };
                    lines.push((kind, raw_line.to_string()));
                }
            }
        }
        "write_file" => {
            let path = call
                .arguments
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("<unknown>");
            lines.push((DiffPreviewLineKind::Header, format!("+++ b/{path}")));
            if let Some(content) = call.arguments.get("content").and_then(|v| v.as_str()) {
                for l in content.lines().take(21) {
                    lines.push((DiffPreviewLineKind::Added, format!("+ {l}")));
                }
                let total = content.as_bytes().iter().filter(|&&b| b == b'\n').count()
                    + usize::from(!content.is_empty() && !content.ends_with('\n'));
                if total >= 22 {
                    lines.push((
                        DiffPreviewLineKind::Context,
                        format!("... ({} more line(s))", total.saturating_sub(21)),
                    ));
                }
            }
        }
        _ => {}
    }
    lines
}

impl PiDesktopApp {
    pub(super) fn approval_card(
        &self,
        width: Pixels,
        empty: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.active_pending_approval()?;
        let session_id = self.session.id.clone();
        let tool_name = pending.call.name.clone();
        let reason = pending.reason.clone();
        let (preview, diff_lines) = {
            let hit = self
                .caches
                .approval_preview_cache
                .borrow()
                .as_ref()
                .filter(|c| c.call_id == pending.call.id)
                .map(|c| (c.preview.clone(), std::sync::Arc::clone(&c.diff_lines)));
            if let Some(pair) = hit {
                pair
            } else {
                let preview = format_approval_preview(&pending.call);
                let diff_lines = std::sync::Arc::new(build_approval_diff_preview(&pending.call));
                *self.caches.approval_preview_cache.borrow_mut() = Some(CachedApprovalPreview {
                    call_id: pending.call.id.clone(),
                    preview: preview.clone(),
                    diff_lines: std::sync::Arc::clone(&diff_lines),
                });
                (preview, diff_lines)
            }
        };
        let has_diff_lines = !diff_lines.is_empty();
        let approval_call_id = pending.call.id.clone();

        let outbound_preview = cnx_runtime::extract_outbound_submission_preview(&pending.call);
        let is_outbound = outbound_preview.is_some();
        let tech_key = format!("approval-tech:{}:{approval_call_id}", self.session.id);
        let tech_open = self.transcript_ui.expanded_tools.contains(&tech_key);
        let tech_key_toggle = tech_key.clone();
        let title = if outbound_preview.is_some() {
            self.tr("外发提交预览与确认", "Confirm External Submission")
        } else {
            self.tr("需要执行审批", "Approval required")
        };
        let risk = cnx_runtime::assess_tool_approval_risk(&pending.call, &pending.approval_key);
        let is_zh = self.language == Language::Chinese;
        let risk_badge_label = if is_zh {
            risk.level.label_zh()
        } else {
            risk.level.label_en()
        };
        let risk_summary = if is_zh {
            risk.summary_zh
        } else {
            risk.summary_en
        };
        let (risk_fg, risk_bg) = match risk.level {
            cnx_runtime::ApprovalRiskLevel::Low => {
                (rgb(c.accent_green), rgba((c.accent_green << 8) | 0x22))
            }
            cnx_runtime::ApprovalRiskLevel::Medium => (rgb(c.link), rgba(c.card_user_bg)),
            cnx_runtime::ApprovalRiskLevel::High => (
                rgb(c.workflow_active),
                rgba((c.workflow_active << 8) | 0x22),
            ),
            cnx_runtime::ApprovalRiskLevel::Critical => {
                (rgb(c.workflow_error), rgba(c.destructive_surface))
            }
        };
        let desktop_target_app = (pending.call.name == "desktop")
            .then(|| {
                pending
                    .call
                    .arguments
                    .get("app")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .flatten();
        let allow_once_label = if outbound_preview.is_some() {
            self.tr("确认提交 ↵", "Confirm submit ↵")
        } else {
            self.tr("允许一次 ↵", "Allow once ↵")
        };
        let allow_session_label: String = if outbound_preview.is_some() {
            self.tr("本会话允许同类外发", "Allow similar outbound in session")
                .to_string()
        } else if let Some(ref app) = desktop_target_app {
            if is_zh {
                format!("本会话允许 {app}")
            } else {
                format!("Allow {app} in session")
            }
        } else {
            self.tr("本会话总是允许", "Always allow in session")
                .to_string()
        };
        let deny_label = self.tr("拒绝 Esc", "Deny Esc");

        let sid_once = session_id.clone();
        let sid_session = session_id.clone();
        let sid_deny = session_id;

        Some(
            composer_column(width, empty)
                .id("tool-approval-card")
                .mb(px(8.))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .v_flex()
                        .gap(px(8.))
                        .p(px(12.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgb(c.workflow_active))
                        .bg(rgb(c.card_bg))
                        .shadow_sm()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    Icon::new(Glyph::Hand)
                                        .size(px(16.))
                                        .flex_shrink_0()
                                        .text_color(rgb(c.workflow_active)),
                                )
                                .child(
                                    div()
                                        .font_medium()
                                        .text_size(self.ui_text(13.))
                                        .text_color(rgb(c.text_primary))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.interaction_confirmation_surface))
                                        .border_b_1()
                                        .border_color(rgba(c.interaction_ask_fill))
                                        .font_medium()
                                        .text_size(self.ui_text(10.5))
                                        .text_color(rgb(c.interaction_confirmation_fg))
                                        .child(self.tr("等待确认", "Awaiting confirmation")),
                                )
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(self.ui_text(11.))
                                        .text_color(rgb(c.text_primary))
                                        .child(tool_name),
                                )
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .bg(risk_bg)
                                        .font_semibold()
                                        .text_size(self.ui_text(10.5))
                                        .text_color(risk_fg)
                                        .child(risk_badge_label),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(self.ui_text(12.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(reason),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(self.ui_text(11.5))
                                .text_color(risk_fg)
                                .child(risk_summary),
                        )
                        .when_some(outbound_preview, |card, outbound| {
                            let kind_badge = if is_zh {
                                outbound.kind.badge_zh()
                            } else {
                                outbound.kind.badge_en()
                            };
                            let title_bytes = outbound.title_utf8_bytes.unwrap_or(0);
                            let title_over_limit = title_bytes > 255;
                            let local_image_thumbs: Vec<std::path::PathBuf> = outbound
                                .attachments
                                .iter()
                                .filter_map(|att| {
                                    let p = std::path::Path::new(att);
                                    let ext = p
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .unwrap_or("")
                                        .to_ascii_lowercase();
                                    (matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif")
                                        && p.is_file())
                                    .then(|| p.to_path_buf())
                                })
                                .take(4)
                                .collect();
                            card.child(
                                div()
                                    .id("outbound-submission-preview-card")
                                    .w_full()
                                    .min_w_0()
                                    .p(px(10.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgba(c.dock_border_active))
                                    .bg(rgba(c.card_user_bg))
                                    .v_flex()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .h_flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(1.5))
                                                    .rounded(px(5.))
                                                    .bg(rgb(c.card_bg))
                                                    .text_size(px(10.5))
                                                    .font_semibold()
                                                    .text_color(rgb(c.link))
                                                    .child(kind_badge),
                                            )
                                            .when_some(outbound.method, |row, m| {
                                                row.child(
                                                    div()
                                                        .px(px(5.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgb(c.card_bg))
                                                        .font_family(
                                                            cx.theme().mono_font_family.clone(),
                                                        )
                                                        .text_size(px(10.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(m),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .truncate()
                                                    .font_family(
                                                        cx.theme().mono_font_family.clone(),
                                                    )
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(outbound.target),
                                            ),
                                    )
                                    .when_some(outbound.title, |col, t| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .v_flex()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .font_medium()
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                                .child(self.tr(
                                                                    "外发标题",
                                                                    "Submission Title",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(5.))
                                                                .py(px(0.5))
                                                                .rounded(px(4.))
                                                                .bg(if title_over_limit {
                                                                    rgba(c.destructive_surface)
                                                                } else {
                                                                    rgb(c.card_bg)
                                                                })
                                                                .text_size(px(10.))
                                                                .text_color(if title_over_limit {
                                                                    rgb(c.workflow_error)
                                                                } else {
                                                                    rgba(c.foreground_subtlest)
                                                                })
                                                                .child(if is_zh {
                                                                    format!("{title_bytes} 字节")
                                                                } else {
                                                                    format!("{title_bytes} bytes")
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .px(px(8.))
                                                        .py(px(5.))
                                                        .rounded(px(6.))
                                                        .bg(rgb(c.card_bg))
                                                        .text_size(self.ui_text(12.5))
                                                        .font_semibold()
                                                        .text_color(rgb(c.text_primary))
                                                        .child(t),
                                                ),
                                        )
                                    })
                                    .when_some(outbound.body_excerpt, |col, body_txt| {
                                        col.child(
                                            div()
                                                .id("outbound-body-preview-scroll")
                                                .w_full()
                                                .max_h(px(110.))
                                                .overflow_y_scroll()
                                                .px(px(8.))
                                                .py(px(6.))
                                                .rounded(px(6.))
                                                .bg(rgb(c.card_bg))
                                                .text_size(self.ui_text(11.5))
                                                .line_height(relative(1.45))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(body_txt),
                                        )
                                    })
                                    .when(!outbound.attachments.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .v_flex()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap(px(5.))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .font_medium()
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                                .child(self.tr(
                                                                    "附件 / 配图:",
                                                                    "Attachments:",
                                                                )),
                                                        )
                                                        .children(outbound.attachments.into_iter().map(
                                                            |att| {
                                                                let leaf = att
                                                                    .rsplit(['/', '\\'])
                                                                    .next()
                                                                    .unwrap_or(&att)
                                                                    .to_string();
                                                                div()
                                                                    .px(px(6.))
                                                                    .py(px(1.))
                                                                    .rounded(px(4.))
                                                                    .bg(rgb(c.card_bg))
                                                                    .font_family(
                                                                        cx.theme()
                                                                            .mono_font_family
                                                                            .clone(),
                                                                    )
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgb(
                                                                        c.text_primary,
                                                                    ))
                                                                    .child(leaf)
                                                            },
                                                        )),
                                                )
                                                .when(!local_image_thumbs.is_empty(), |att_col| {
                                                    att_col.child(
                                                        div()
                                                            .h_flex()
                                                            .flex_wrap()
                                                            .gap(px(6.))
                                                            .children(local_image_thumbs.into_iter().map(
                                                                |img_path| {
                                                                    div()
                                                                        .rounded(px(6.))
                                                                        .overflow_hidden()
                                                                        .border_1()
                                                                        .border_color(rgba(
                                                                            c.card_border,
                                                                        ))
                                                                        .bg(rgb(c.card_bg))
                                                                        .child(
                                                                            gpui::img(img_path)
                                                                                .max_w(px(120.))
                                                                                .max_h(px(76.))
                                                                                .object_fit(
                                                                                    gpui::ObjectFit::Contain,
                                                                                ),
                                                                        )
                                                                },
                                                            )),
                                                    )
                                                }),
                                        )
                                    }),
                            )
                        })
                        .when(is_outbound, |card| {
                            card.child(
                                div()
                                    .w_full()
                                    .h_flex()
                                    .justify_end()
                                    .child(
                                        Button::new("approval-tech-toggle")
                                            .ghost()
                                            .xsmall()
                                            .child(if tech_open {
                                                self.tr("收起技术详情 ▾", "Hide technical details ▾")
                                            } else {
                                                self.tr("查看技术详情 ▸", "Show technical details ▸")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this
                                                    .transcript_ui
                                                    .expanded_tools
                                                    .remove(&tech_key_toggle)
                                                {
                                                    this.transcript_ui
                                                        .expanded_tools
                                                        .insert(tech_key_toggle.clone());
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            )
                        })
                        .when(is_outbound, |card| {
                            card.child(
                                div()
                                    .w_full()
                                    .text_size(self.ui_text(11.5))
                                    .text_color(rgb(c.workflow_active))
                                    .child(self.tr(
                                        "将向外部仓库发布上述内容，提交后不可撤回。",
                                        "The content above will be published to the external repository and cannot be undone.",
                                    )),
                            )
                        })
                        .when(!is_outbound || tech_open, |card| {
                            card.child(
                            div()
                                .id("tool-approval-preview")
                                .w_full()
                                .max_h(px(120.))
                                .overflow_y_scroll()
                                .rounded(px(8.))
                                .px(px(10.))
                                .py(px(8.))
                                .bg(rgba(c.card_user_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(self.code_text_px())
                                .line_height(relative(1.45))
                                .text_color(rgb(c.text_primary))
                                .when(has_diff_lines, |box_col| {
                                    box_col.v_flex().gap(px(1.)).children(diff_lines.iter().map(
                                        |(kind, line)| {
                                            let color = match *kind {
                                                DiffPreviewLineKind::Added => {
                                                    gpui::Hsla::from(rgb(c.accent_green))
                                                }
                                                DiffPreviewLineKind::Removed => {
                                                    gpui::Hsla::from(rgb(c.workflow_error))
                                                }
                                                DiffPreviewLineKind::Header => {
                                                    gpui::Hsla::from(rgb(c.link))
                                                }
                                                DiffPreviewLineKind::Context => {
                                                    gpui::Hsla::from(rgba(c.foreground_subtle))
                                                }
                                            };
                                            div()
                                                .w_full()
                                                .whitespace_nowrap()
                                                .overflow_hidden()
                                                .text_color(color)
                                                .child(line.clone())
                                        },
                                    ))
                                })
                                .when(!has_diff_lines, |box_col| {
                                    box_col.child(gpui_kit::base::SelectableText::new(
                                        "tool-approval-preview-text",
                                        preview,
                                    ))
                                }),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    Button::new("approval-deny")
                                        .ghost()
                                        .small()
                                        .h(px(28.))
                                        .px(px(10.))
                                        .rounded(px(8.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(
                                                    Icon::new(Glyph::X)
                                                        .size(px(14.))
                                                        .text_color(rgb(c.workflow_error)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.))
                                                        .text_color(rgb(c.workflow_error))
                                                        .child(deny_label),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.resolve_tool_approval(
                                                &sid_deny,
                                                ToolApprovalDecision::Deny { reason: None },
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("approval-allow-session")
                                        .ghost()
                                        .small()
                                        .h(px(28.))
                                        .px(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.dock_border))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(Icon::new(Glyph::CircleCheck).size(px(14.)))
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.))
                                                        .child(allow_session_label),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.resolve_tool_approval(
                                                &sid_session,
                                                ToolApprovalDecision::AllowForSession,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("approval-allow-once")
                                        .secondary()
                                        .small()
                                        .h(px(28.))
                                        .px(px(10.))
                                        .rounded(px(8.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(Icon::new(Glyph::Check).size(px(14.)))
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.))
                                                        .font_medium()
                                                        .child(allow_once_label),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.resolve_tool_approval(
                                                &sid_once,
                                                ToolApprovalDecision::AllowOnce,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::format_approval_preview;
    use cnx_runtime::ToolCall;
    use serde_json::json;

    #[test]
    fn format_approval_preview_summarizes_bash_write_edit_and_other_tools() {
        let bash = ToolCall {
            id: "1".into(),
            name: "bash".into(),
            arguments: json!({"command": "cargo test --workspace"}),
        };
        assert_eq!(format_approval_preview(&bash), "cargo test --workspace");

        let write = ToolCall {
            id: "2".into(),
            name: "write_file".into(),
            arguments: json!({"path": "src/lib.rs", "content": "hello"}),
        };
        assert_eq!(format_approval_preview(&write), "src/lib.rs (5 bytes)");

        let edit = ToolCall {
            id: "3".into(),
            name: "edit_file".into(),
            arguments: json!({
                "path": "src/main.rs",
                "target_content": "a\nb",
                "replacement_content": "c"
            }),
        };
        assert_eq!(
            format_approval_preview(&edit),
            "src/main.rs (-2 / +1 lines)"
        );

        let office = ToolCall {
            id: "4".into(),
            name: "office".into(),
            arguments: json!({"action": "slides_gen", "title": "Deck"}),
        };
        let preview = format_approval_preview(&office);
        assert!(preview.contains("\"action\": \"slides_gen\""));
    }

    #[test]
    fn builds_unified_diff_preview_for_edit_write_and_apply_patch() {
        let edit = ToolCall {
            id: "e1".into(),
            name: "edit_file".into(),
            arguments: json!({
                "path": "src/lib.rs",
                "target_content": "old line",
                "replacement_content": "new line"
            }),
        };
        let rows = super::build_approval_diff_preview(&edit);
        assert_eq!(
            rows[0],
            (
                super::DiffPreviewLineKind::Header,
                "--- a/src/lib.rs".into()
            )
        );
        assert_eq!(
            rows[2],
            (super::DiffPreviewLineKind::Removed, "- old line".into())
        );
        assert_eq!(
            rows[3],
            (super::DiffPreviewLineKind::Added, "+ new line".into())
        );

        let patch = ToolCall {
            id: "p1".into(),
            name: "apply_patch".into(),
            arguments: json!({"patch": "@@ -1,1 +1,1 @@\n-foo\n+bar\n"}),
        };
        let p_rows = super::build_approval_diff_preview(&patch);
        assert_eq!(p_rows[1].0, super::DiffPreviewLineKind::Removed);
        assert_eq!(p_rows[2].0, super::DiffPreviewLineKind::Added);
    }
}
