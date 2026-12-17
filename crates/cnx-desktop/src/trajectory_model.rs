//! Pure data model & chronological builder for the 6-role Model Trajectory Timeline.
//!
//! Kept in a leaf module with zero panels or workbench UI imports so both
//! the docked inspector (`panels::trajectory_pane`) and torn-off companion windows
//! (`popout_window`) share it while maintaining strictly 0 intra-crate SCC cycles.

use cnx_runtime::Message;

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
