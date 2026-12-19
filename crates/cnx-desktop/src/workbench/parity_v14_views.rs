//! Pure-Rust GPUI Wave 14 Parity Surface Helpers (Zero Embedded Browser Views):
//! - Parallel Worktree Conflict Radar Strip (`#worktree-conflict-radar-bar`)
//! - In-Conversation Automation Draft Suggestion Card (`#automation-draft-card`)
//! - Live Workflow Concurrency & Node Reuse Badge (`#workflow-reuse-badge`)
//! - Per-Thread Approval Override / Unsandboxed Retry Gate Badge (`#thread-approval-badge`)
//! - Remote IM Steering Status Chip (`#im-steering-chip`)
//! - Resilient Stale-Diff & Quiet-Hour Status Pill (`#review-stale-banner`)
//! - Flattened Nested Subagent Tree & Lazy MCP Startup Badge (`#subagent-tree-view`)

use super::*;

#[allow(dead_code)]
impl PiDesktopApp {
    pub(super) fn render_worktree_conflict_radar_bar(
        &self,
        report: &cnx_runtime::worktree_radar::WorktreeConflictReport,
        c: &ThemeColors,
    ) -> Option<AnyElement> {
        if !report.has_conflicts() {
            return None;
        }
        let is_zh = self.language == Language::Chinese;
        let files = report.file_conflicts.len();
        let ports = report.port_conflicts.len();
        let label = if is_zh {
            format!("并行冲突预警：{files} 个重叠文件 · {ports} 个冲突端口")
        } else {
            format!("Parallel conflicts: {files} overlapping file(s) · {ports} port collision(s)")
        };

        Some(
            div()
                .id("worktree-conflict-radar-bar")
                .px_3()
                .py_1p5()
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(c.card_border))
                .bg(rgb(c.card_bg))
                .h_flex()
                .items_center()
                .gap_2()
                .text_size(self.ui_text(11.5))
                .text_color(rgba(c.foreground_subtle))
                .child(Icon::new(Glyph::TriangleAlert).size(px(13.)))
                .child(label)
                .into_any_element(),
        )
    }

    pub(super) fn render_automation_draft_card(
        &self,
        draft: &cnx_runtime::automation_draft::AutomationDraftSuggestion,
        c: &ThemeColors,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let subtitle = if is_zh {
            format!("建议频率：{} ({})", draft.schedule_kind, draft.cron_expr)
        } else {
            format!(
                "Suggested schedule: {} ({})",
                draft.schedule_kind, draft.cron_expr
            )
        };
        div()
            .id("automation-draft-card")
            .px_3()
            .py_2()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(draft.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(11.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(subtitle),
                    ),
            )
            .child(
                Button::new("automation-draft-create-btn")
                    .ghost()
                    .xsmall()
                    .flex_shrink_0()
                    .child(if is_zh { "创建自动化" } else { "Create" }),
            )
            .into_any_element()
    }

    pub(super) fn render_workflow_reuse_badge(
        &self,
        max_concurrency: usize,
        reuse: &cnx_runtime::workflow_control::WorkflowNodeReusePlan,
        c: &ThemeColors,
    ) -> AnyElement {
        let pct = (reuse.reuse_ratio() * 100.0).round() as u32;
        let is_zh = self.language == Language::Chinese;
        let text = if is_zh {
            format!("并发 {max_concurrency} · 节点复用 {pct}%")
        } else {
            format!("Concurrency {max_concurrency} · Reuse {pct}%")
        };
        div()
            .id("workflow-reuse-badge")
            .px_2()
            .py_0p5()
            .rounded(px(6.))
            .border_1()
            .border_color(rgba(c.card_border))
            .text_size(self.ui_text(11.))
            .text_color(rgba(c.foreground_subtle))
            .child(text)
            .into_any_element()
    }

    pub(super) fn render_review_stale_banner(
        &self,
        last_error: Option<&str>,
        quiet_active: bool,
        c: &ThemeColors,
    ) -> Option<AnyElement> {
        let err = last_error?;
        let is_zh = self.language == Language::Chinese;
        let mut msg = if is_zh {
            format!("刷新失败，已保留上一份可用差异视图（{err}）")
        } else {
            format!("Refresh failed; showing last good diff ({err})")
        };
        if quiet_active {
            msg.push_str(if is_zh {
                " · 静默时段"
            } else {
                " · Quiet hours"
            });
        }
        Some(
            div()
                .id("review-stale-banner")
                .px_3()
                .py_1p5()
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(c.card_border))
                .bg(rgb(c.card_bg))
                .text_size(self.ui_text(11.5))
                .text_color(rgba(c.foreground_subtle))
                .child(msg)
                .into_any_element(),
        )
    }

    pub(super) fn render_subagent_tree_rows(
        &self,
        nodes: &[cnx_runtime::subagent_tree::SubagentNode],
        active_id: &str,
        mcp_decision: cnx_runtime::subagent_tree::McpStartupDecision,
        c: &ThemeColors,
    ) -> AnyElement {
        let rows = cnx_runtime::subagent_tree::flatten_subagent_tree(nodes);
        let is_zh = self.language == Language::Chinese;
        let mcp_label = match mcp_decision {
            cnx_runtime::subagent_tree::McpStartupDecision::StartEagerly => {
                if is_zh {
                    "MCP 即时启动"
                } else {
                    "MCP eager"
                }
            }
            cnx_runtime::subagent_tree::McpStartupDecision::DeferUntilFirstCall => {
                if is_zh {
                    "MCP 按需启动"
                } else {
                    "MCP lazy"
                }
            }
            cnx_runtime::subagent_tree::McpStartupDecision::RetryNextTurn => {
                if is_zh {
                    "MCP 下轮重试"
                } else {
                    "MCP retry next turn"
                }
            }
        };
        div()
            .id("subagent-tree-view")
            .v_flex()
            .gap_1()
            .child(
                div()
                    .text_size(self.ui_text(10.5))
                    .text_color(rgba(c.foreground_subtle))
                    .child(mcp_label),
            )
            .children(rows.into_iter().map(|row| {
                let is_active = row.node.id == active_id;
                let indent = px((row.depth * 14) as f32);
                div()
                    .pl(indent)
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_size(self.ui_text(11.5))
                    .text_color(if is_active {
                        rgb(c.text_primary)
                    } else {
                        rgba(c.foreground_subtle)
                    })
                    .child(row.node.label)
                    .child(row.node.status)
            }))
            .into_any_element()
    }
}
