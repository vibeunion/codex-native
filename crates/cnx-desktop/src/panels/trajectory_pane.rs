//! Pure-GPUI 6-Color Model Trajectory Timeline Inspector (`ZCode ModelTrajectoryTimeline.tsx` &
//! `ModelTrajectoryRoleStyles.ts` parity).
//!
//! Decomposes the active thread into chronological `System` / `User` / `Reasoning` /
//! `ToolCall` / `ToolResult` / `Assistant` trajectory entries using ZCode's exact 6-role
//! light/dark `--color-trajectory-*` palette, role filter pills, live search, token estimates,
//! expandable raw JSON/text payloads, and one-click transcript jump — with zero `crate::workbench`
//! references (0 SCC cycles).

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TrajectoryRole {
    System,
    User,
    Reasoning,
    ToolCall,
    ToolResult,
    Assistant,
}

impl TrajectoryRole {
    pub(crate) const ALL: [Self; 6] = [
        Self::System,
        Self::User,
        Self::Reasoning,
        Self::ToolCall,
        Self::ToolResult,
        Self::Assistant,
    ];

    pub(crate) fn filter_code(self) -> u8 {
        match self {
            Self::System => 1,
            Self::User => 2,
            Self::Reasoning => 3,
            Self::ToolCall => 4,
            Self::ToolResult => 5,
            Self::Assistant => 6,
        }
    }

    pub(crate) fn label(self, is_zh: bool) -> &'static str {
        match (self, is_zh) {
            (Self::System, true) => "系统",
            (Self::System, false) => "System",
            (Self::User, true) => "用户",
            (Self::User, false) => "User",
            (Self::Reasoning, true) => "思考",
            (Self::Reasoning, false) => "Reasoning",
            (Self::ToolCall, true) => "调用",
            (Self::ToolCall, false) => "Tool Call",
            (Self::ToolResult, true) => "结果",
            (Self::ToolResult, false) => "Tool Result",
            (Self::Assistant, true) => "助手",
            (Self::Assistant, false) => "Assistant",
        }
    }

    /// Exact ZCode `--color-trajectory-*` light & dark role accent RGB (`styles.css`).
    pub(crate) fn accent_rgb(self, is_dark: bool) -> u32 {
        match (self, is_dark) {
            (Self::System, false) => 0x595959,
            (Self::System, true) => 0xb3b3b3,
            (Self::User, false) => 0x2563eb,
            (Self::User, true) => 0x60a5fa,
            (Self::Assistant, false) => 0x0f766e,
            (Self::Assistant, true) => 0x2dd4bf,
            (Self::Reasoning, false) => 0x7c3aed,
            (Self::Reasoning, true) => 0xa78bfa,
            (Self::ToolCall, false) => 0xd97706,
            (Self::ToolCall, true) => 0xf59e0b,
            (Self::ToolResult, false) => 0x0284c7,
            (Self::ToolResult, true) => 0x38bdf8,
        }
    }

    pub(crate) fn surface_tint_rgba(self, is_dark: bool) -> u32 {
        let rgb24 = self.accent_rgb(is_dark) & 0x00ff_ffff;
        let alpha = if is_dark { 0x22 } else { 0x16 };
        (rgb24 << 8) | alpha
    }

    pub(crate) fn border_tint_rgba(self, is_dark: bool) -> u32 {
        let rgb24 = self.accent_rgb(is_dark) & 0x00ff_ffff;
        let alpha = if is_dark { 0x52 } else { 0x3d };
        (rgb24 << 8) | alpha
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrajectoryEntry {
    pub key: String,
    pub step_index: usize,
    pub role: TrajectoryRole,
    pub title: String,
    pub summary: String,
    pub payload: String,
    pub estimated_tokens: usize,
    pub is_error: bool,
    pub jump_message_id: Option<String>,
}

fn estimate_text_tokens(text: &str) -> usize {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let mut ascii = 0usize;
    let mut non_ascii = 0usize;
    for ch in trimmed.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            non_ascii += 1;
        }
    }
    (ascii.div_ceil(4) + (non_ascii * 3).div_ceil(2)).max(1)
}

fn one_line_excerpt(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max_chars {
        format!("{}…", collapsed.chars().take(max_chars).collect::<String>())
    } else {
        collapsed
    }
}

pub(crate) fn build_session_trajectory_entries(
    messages: &[Message],
    synthetic_system_overview: Option<(&str, usize)>,
) -> Vec<TrajectoryEntry> {
    let mut out = Vec::with_capacity(messages.len() * 2 + 1);
    let mut step_index = 1usize;
    let mut user_turn = 0usize;

    let has_explicit_system = messages.iter().any(|m| m.role == cnx_runtime::Role::System);
    if !has_explicit_system {
        if let Some((sys_summary, sys_tokens)) = synthetic_system_overview {
            if sys_tokens > 0 && !sys_summary.trim().is_empty() {
                out.push(TrajectoryEntry {
                    key: "traj-synthetic-system".to_string(),
                    step_index,
                    role: TrajectoryRole::System,
                    title: "System & Workspace Instructions".to_string(),
                    summary: one_line_excerpt(sys_summary, 110),
                    payload: sys_summary.to_string(),
                    estimated_tokens: sys_tokens,
                    is_error: false,
                    jump_message_id: None,
                });
                step_index += 1;
            }
        }
    }

    for msg in messages {
        match msg.role {
            cnx_runtime::Role::System => {
                if !msg.content.trim().is_empty() {
                    out.push(TrajectoryEntry {
                        key: format!("traj-sys-{}", msg.id),
                        step_index,
                        role: TrajectoryRole::System,
                        title: "System Prompt".to_string(),
                        summary: one_line_excerpt(&msg.content, 110),
                        payload: msg.content.clone(),
                        estimated_tokens: estimate_text_tokens(&msg.content),
                        is_error: false,
                        jump_message_id: None,
                    });
                    step_index += 1;
                }
            }
            cnx_runtime::Role::User => {
                user_turn += 1;
                let mut attach_notes = Vec::new();
                if let Some(ref files) = msg.files {
                    if !files.is_empty() {
                        attach_notes.push(format!("files={}", files.len()));
                    }
                }
                if let Some(ref imgs) = msg.images {
                    if !imgs.is_empty() {
                        attach_notes.push(format!("images={}", imgs.len()));
                    }
                }
                if let Some(ref sks) = msg.skills {
                    if !sks.is_empty() {
                        attach_notes.push(format!("skills={}", sks.len()));
                    }
                }
                let title = if attach_notes.is_empty() {
                    format!("User Turn #{user_turn}")
                } else {
                    format!("User Turn #{user_turn} ({})", attach_notes.join(", "))
                };
                out.push(TrajectoryEntry {
                    key: format!("traj-user-{}", msg.id),
                    step_index,
                    role: TrajectoryRole::User,
                    title,
                    summary: one_line_excerpt(&msg.content, 110),
                    payload: msg.content.clone(),
                    estimated_tokens: estimate_text_tokens(&msg.content),
                    is_error: false,
                    jump_message_id: Some(msg.id.clone()),
                });
                step_index += 1;
            }
            cnx_runtime::Role::Assistant => {
                if let Some(ref reasoning) = msg.reasoning {
                    if !reasoning.trim().is_empty() {
                        let dur_suffix = msg
                            .reasoning_duration_ms
                            .map(|ms| format!(" · {:.1}s", ms as f32 / 1000.0))
                            .unwrap_or_default();
                        out.push(TrajectoryEntry {
                            key: format!("traj-reason-{}", msg.id),
                            step_index,
                            role: TrajectoryRole::Reasoning,
                            title: format!("Reasoning{dur_suffix}"),
                            summary: one_line_excerpt(reasoning, 110),
                            payload: reasoning.clone(),
                            estimated_tokens: estimate_text_tokens(reasoning),
                            is_error: false,
                            jump_message_id: Some(msg.id.clone()),
                        });
                        step_index += 1;
                    }
                }
                if let Some(ref calls) = msg.tool_calls {
                    for call in calls {
                        let pretty_args = serde_json::to_string_pretty(&call.arguments)
                            .unwrap_or_else(|_| call.arguments.to_string());
                        let compact_args = call.arguments.to_string();
                        out.push(TrajectoryEntry {
                            key: format!("traj-call-{}-{}", msg.id, call.id),
                            step_index,
                            role: TrajectoryRole::ToolCall,
                            title: format!("Tool Call · {}", call.name),
                            summary: one_line_excerpt(&compact_args, 110),
                            payload: pretty_args.clone(),
                            estimated_tokens: estimate_text_tokens(&compact_args),
                            is_error: false,
                            jump_message_id: Some(msg.id.clone()),
                        });
                        step_index += 1;
                    }
                }
                if !msg.content.trim().is_empty() {
                    out.push(TrajectoryEntry {
                        key: format!("traj-asst-{}", msg.id),
                        step_index,
                        role: TrajectoryRole::Assistant,
                        title: "Assistant Response".to_string(),
                        summary: one_line_excerpt(&msg.content, 110),
                        payload: msg.content.clone(),
                        estimated_tokens: estimate_text_tokens(&msg.content),
                        is_error: false,
                        jump_message_id: Some(msg.id.clone()),
                    });
                    step_index += 1;
                }
            }
            cnx_runtime::Role::Tool => {
                if let Some(ref tr) = msg.tool_result {
                    let status_sfx = if tr.is_error { " (Error)" } else { "" };
                    out.push(TrajectoryEntry {
                        key: format!("traj-res-{}-{}", msg.id, tr.tool_call_id),
                        step_index,
                        role: TrajectoryRole::ToolResult,
                        title: format!("Tool Result · {}{status_sfx}", tr.name),
                        summary: one_line_excerpt(&tr.output, 110),
                        payload: tr.output.clone(),
                        estimated_tokens: estimate_text_tokens(&tr.output),
                        is_error: tr.is_error,
                        jump_message_id: Some(msg.id.clone()),
                    });
                    step_index += 1;
                }
            }
        }
    }
    out
}

impl PiDesktopApp {
    pub(crate) fn open_trajectory_inspector_action(&mut self, cx: &mut Context<Self>) {
        self.workflow_pane = None;
        self.review_ui.review_visible = true;
        self.overlay_ui.right_panel_tab = RightPanelTab::Summary;
        self.overlay_ui.summary_section_filter = 5;
        cx.notify();
    }

    pub(super) fn render_summary_trajectory_section(
        &self,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_dark = Theme::global(cx).is_dark();
        let xray = self.compute_context_xray_breakdown(cx);
        let active_rules: Vec<String> = xray
            .instruction_items
            .iter()
            .filter(|i| i.enabled)
            .map(|i| format!("{} (~{} tok)", i.label, i.tokens))
            .collect();
        let sys_non_hist_tokens = xray.total_tokens.saturating_sub(xray.history_tokens);
        let sys_overview = format!(
            "Model: {}\nSystem prompt: ~{} tok\nActive rules ({}): {}\nSkills: ~{} tok · Memories: ~{} tok · Docs/Wiki: ~{} tok · Tools: ~{} tok · MCP: ~{} tok",
            self.effective_model_id(),
            xray.system_tokens,
            active_rules.len(),
            if active_rules.is_empty() {
                "none".to_string()
            } else {
                active_rules.join(", ")
            },
            xray.skills_tokens,
            xray.memories_tokens,
            xray.knowledge_tokens,
            xray.tools_tokens,
            xray.mcp_tokens,
        );

        let all_entries = build_session_trajectory_entries(
            &self.session.messages,
            Some((&sys_overview, sys_non_hist_tokens)),
        );
        let total_traj_tokens: usize = all_entries.iter().map(|e| e.estimated_tokens).sum();
        let role_filter = self.overlay_ui.trajectory_role_filter;
        let query = self
            .overlay_ui
            .trajectory_search_input
            .read(cx)
            .value()
            .trim()
            .to_string();

        let mut role_counts = [0usize; 7];
        role_counts[0] = all_entries.len();
        for entry in &all_entries {
            role_counts[entry.role.filter_code() as usize] += 1;
        }

        let filtered: Vec<&TrajectoryEntry> = all_entries
            .iter()
            .filter(|e| role_filter == 0 || e.role.filter_code() == role_filter)
            .filter(|e| {
                query.is_empty()
                    || cnx_protocol::util::contains_ignore_case(&e.title, &query)
                    || cnx_protocol::util::contains_ignore_case(&e.summary, &query)
                    || cnx_protocol::util::contains_ignore_case(&e.payload, &query)
            })
            .collect();

        div()
            .id("summary-trajectory-timeline-card")
            .p_2p5()
            .rounded(px(10.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border_subtle)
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
                            .text_size(self.ui_px(12.))
                            .font_semibold()
                            .text_color(colors.text)
                            .child(if is_zh {
                                format!("模型轨迹时间轴 ({} 步)", all_entries.len())
                            } else {
                                format!("Model Trajectory ({} steps)", all_entries.len())
                            }),
                    )
                    .child(
                        div()
                            .text_size(self.ui_px(10.5))
                            .font_features(crate::theme::tabular_nums())
                            .text_color(colors.text_muted)
                            .child(format!(
                                "~{}",
                                crate::ui_primitives::compact_token_count(total_traj_tokens)
                            )),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.overlay_ui.trajectory_search_input).small()),
                    )
                    .when(!query.is_empty(), |row| {
                        row.child(
                            Button::new("traj-clear-search")
                                .ghost()
                                .xsmall()
                                .icon(Glyph::X)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.overlay_ui
                                        .trajectory_search_input
                                        .update(cx, |inp, cx| inp.clean(window, cx));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("traj-role-all")
                            .ghost()
                            .xsmall()
                            .selected(role_filter == 0)
                            .child(format!(
                                "{} ({})",
                                if is_zh { "全部" } else { "All" },
                                role_counts[0]
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlay_ui.trajectory_role_filter = 0;
                                cx.notify();
                            })),
                    )
                    .children(TrajectoryRole::ALL.into_iter().filter_map(|role| {
                        let code = role.filter_code();
                        let cnt = role_counts[code as usize];
                        if cnt == 0 {
                            return None;
                        }
                        let dot_rgb = role.accent_rgb(is_dark);
                        Some(
                            Button::new(("traj-role-pill", code as usize))
                                .ghost()
                                .xsmall()
                                .selected(role_filter == code)
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .w(px(6.))
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(rgb(dot_rgb)),
                                        )
                                        .child(
                                            div()
                                                .font_features(crate::theme::tabular_nums())
                                                .child(format!("{} {cnt}", role.label(is_zh))),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.overlay_ui.trajectory_role_filter =
                                        if this.overlay_ui.trajectory_role_filter == code {
                                            0
                                        } else {
                                            code
                                        };
                                    cx.notify();
                                })),
                        )
                    })),
            )
            .when(filtered.is_empty(), |col| {
                col.child(
                    div()
                        .py_2()
                        .text_size(self.ui_px(11.5))
                        .text_color(colors.text_muted)
                        .child(if is_zh {
                            "没有匹配的轨迹节点。"
                        } else {
                            "No matching trajectory entries."
                        }),
                )
            })
            .children(filtered.into_iter().map(|entry| {
                let accent = entry.role.accent_rgb(is_dark);
                let pill_bg = entry.role.surface_tint_rgba(is_dark);
                let pill_border = entry.role.border_tint_rgba(is_dark);
                let is_open = self
                    .overlay_ui
                    .expanded_trajectory_keys
                    .contains(&entry.key);
                let toggle_key = entry.key.clone();
                let copy_payload = entry.payload.clone();
                let jump_mid = entry.jump_message_id.clone();
                let pct = if total_traj_tokens > 0 {
                    (entry.estimated_tokens as f32 / total_traj_tokens as f32) * 100.0
                } else {
                    0.0
                };

                div()
                    .id(SharedString::from(format!("traj-item-{}", entry.key)))
                    .relative()
                    .pl(px(10.))
                    .border_l_2()
                    .border_color(if entry.is_error {
                        colors.danger_text
                    } else {
                        rgb(accent).into()
                    })
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .id(SharedString::from(format!("traj-hdr-{}", entry.key)))
                            .cursor_pointer()
                            .px_2()
                            .py_1p5()
                            .rounded(px(7.))
                            .bg(colors.panel_surface)
                            .hover(|s| s.bg(colors.hover_row))
                            .v_flex()
                            .gap(px(3.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.overlay_ui.expanded_trajectory_keys.remove(&toggle_key) {
                                    this.overlay_ui
                                        .expanded_trajectory_keys
                                        .insert(toggle_key.clone());
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                                    .text_size(px(10.))
                                                    .font_features(crate::theme::tabular_nums())
                                                    .text_color(colors.text_muted)
                                                    .child(format!("#{:02}", entry.step_index)),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(5.5))
                                                    .py(px(1.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgba(pill_border))
                                                    .bg(rgba(pill_bg))
                                                    .text_size(px(10.))
                                                    .font_semibold()
                                                    .text_color(rgb(accent))
                                                    .child(entry.role.label(is_zh)),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(self.ui_px(11.5))
                                                    .font_medium()
                                                    .text_color(if entry.is_error {
                                                        colors.danger_text
                                                    } else {
                                                        colors.text
                                                    })
                                                    .child(entry.title.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .font_features(crate::theme::tabular_nums())
                                                    .text_color(colors.text_muted)
                                                    .child(format!(
                                                        "~{} ({pct:.0}%)",
                                                        crate::ui_primitives::compact_token_count(
                                                            entry.estimated_tokens
                                                        )
                                                    )),
                                            )
                                            .child(
                                                Icon::new(if is_open {
                                                    Glyph::ChevronDown
                                                } else {
                                                    Glyph::ChevronRight
                                                })
                                                .size(px(12.))
                                                .text_color(colors.text_muted),
                                            ),
                                    ),
                            )
                            .when(!entry.summary.is_empty() && !is_open, |card| {
                                card.child(
                                    div()
                                        .truncate()
                                        .text_size(self.ui_px(11.))
                                        .text_color(colors.text_muted)
                                        .child(entry.summary.clone()),
                                )
                            }),
                    )
                    .when(is_open, |col| {
                        let clipped: String = entry.payload.chars().take(12_000).collect();
                        col.child(
                            div()
                                .p_2()
                                .rounded(px(7.))
                                .bg(colors.panel_surface)
                                .border_1()
                                .border_color(colors.border_subtle)
                                .v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .font_features(crate::theme::tabular_nums())
                                                .text_color(colors.text_muted)
                                                .child(format!(
                                                    "{} chars · {} lines",
                                                    entry.payload.chars().count(),
                                                    entry.payload.lines().count().max(1)
                                                )),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_1()
                                                .when_some(jump_mid, |row, mid| {
                                                    row.child(
                                                        Button::new(SharedString::from(format!(
                                                            "traj-jump-{}",
                                                            entry.key
                                                        )))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(if is_zh {
                                                            "定位对话"
                                                        } else {
                                                            "Jump"
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.scroll_to_message_id(&mid, cx);
                                                            },
                                                        )),
                                                    )
                                                })
                                                .child(
                                                    Button::new(SharedString::from(format!(
                                                        "traj-copy-{}",
                                                        entry.key
                                                    )))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(if is_zh { "复制" } else { "Copy" })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            gpui::ClipboardItem::new_string(
                                                                copy_payload.clone(),
                                                            ),
                                                        );
                                                        this.status_message = this
                                                            .tr(
                                                                "已复制轨迹节点内容",
                                                                "Copied trajectory payload",
                                                            )
                                                            .into();
                                                        cx.notify();
                                                    })),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "traj-payload-scroll-{}",
                                            entry.key
                                        )))
                                        .max_h(px(220.))
                                        .overflow_y_scroll()
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_size(self.ui_px(10.5))
                                        .text_color(colors.text)
                                        .child(gpui_kit::base::SelectableText::new(
                                            format!("traj-sel-{}", entry.key),
                                            clipped,
                                        )),
                                ),
                        )
                    })
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{build_session_trajectory_entries, TrajectoryRole};
    use cnx_runtime::Message;

    #[test]
    fn decomposes_messages_into_six_colored_trajectory_roles() {
        let mut asst = Message::assistant("Done updating theme.");
        asst.reasoning = Some("Inspecting ZCode tokens first.".into());
        asst.reasoning_duration_ms = Some(1800);
        asst.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "tc-1".into(),
            name: "edit_file".into(),
            arguments: serde_json::json!({ "path": "src/theme.rs" }),
        }]);
        let tool_res = Message::tool_result("tc-1", "edit_file", "Applied edit", false);
        let entries = build_session_trajectory_entries(
            &[Message::user("Upgrade theme"), asst, tool_res],
            Some(("System instructions", 420)),
        );
        let roles: Vec<TrajectoryRole> = entries.iter().map(|e| e.role).collect();
        assert_eq!(
            roles,
            vec![
                TrajectoryRole::System,
                TrajectoryRole::User,
                TrajectoryRole::Reasoning,
                TrajectoryRole::ToolCall,
                TrajectoryRole::Assistant,
                TrajectoryRole::ToolResult,
            ]
        );
        assert_eq!(TrajectoryRole::User.accent_rgb(false), 0x2563eb);
        assert_eq!(TrajectoryRole::User.accent_rgb(true), 0x60a5fa);
        assert_eq!(TrajectoryRole::Reasoning.accent_rgb(false), 0x7c3aed);
        assert_eq!(TrajectoryRole::Reasoning.accent_rgb(true), 0xa78bfa);
    }
}
