use super::*;
use pi_agent_core::{ToolApprovalDecision, ToolCall};

pub(crate) fn format_approval_preview(call: &ToolCall) -> String {
    match call.name.as_str() {
        "bash" | "execute" | "shell" => call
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
        _ => serde_json::to_string_pretty(&call.arguments)
            .unwrap_or_else(|_| call.arguments.to_string()),
    }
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
        let preview = format_approval_preview(&pending.call);

        let title = self.tr("需要执行审批", "Approval required");
        let allow_once_label = self.tr("允许一次", "Allow once");
        let allow_session_label = self.tr("本会话总是允许", "Always allow in session");
        let deny_label = self.tr("拒绝", "Deny");

        let rule_pattern = match pending.call.name.as_str() {
            "bash" | "execute" | "shell" => pending
                .call
                .arguments
                .get("command")
                .and_then(|v| v.as_str())
                .map(pi_agent_core::suggest_command_prefix)
                .unwrap_or_else(|| "*".into()),
            "write_file" | "edit_file" => pending
                .call
                .arguments
                .get("path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| "*".into()),
            _ => "*".into(),
        };
        let allow_rule_label = format!(
            "{} ({})",
            self.tr("始终允许规则", "Always allow rule"),
            rule_pattern.chars().take(24).collect::<String>()
        );

        let sid_once = session_id.clone();
        let sid_session = session_id.clone();
        let sid_rule = session_id.clone();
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
                                .id("tool-approval-preview")
                                .w_full()
                                .max_h(px(120.))
                                .overflow_y_scroll()
                                .rounded(px(8.))
                                .px(px(10.))
                                .py(px(8.))
                                .bg(rgba(c.card_user_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(self.ui_text(12.))
                                .line_height(relative(1.45))
                                .text_color(rgb(c.text_primary))
                                .child(gpui_kit::base::SelectableText::new(
                                    "tool-approval-preview-text",
                                    preview,
                                )),
                        )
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
                                    Button::new("approval-allow-rule")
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
                                                .child(Icon::new(Glyph::ShieldCheck).size(px(14.)))
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.))
                                                        .child(allow_rule_label),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.resolve_tool_approval(
                                                &sid_rule,
                                                ToolApprovalDecision::AllowWithRule {
                                                    pattern: rule_pattern.clone(),
                                                    scope: pi_agent_core::ApprovalRuleScope::Project,
                                                },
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
    use pi_agent_core::ToolCall;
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
}
