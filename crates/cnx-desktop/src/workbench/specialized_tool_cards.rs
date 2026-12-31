//! Specialized Tool Call Renderers, Live Composer `TodoPanel`, Structured AI Code Review

use super::*;
use crate::brand_icons::{
    file_type_icon, workflow_agent_face, AgentFaceExpression, VectorMicroGlyph,
};

// ============================================================================
// 1. Inline Composer `@file` / `/slash` / `@virtual` Rich Tokens & Atomic Backspace
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineComposerTokenKind {
    SlashCommand,
    VirtualMention,
    SkillMention,
    FilePath,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineComposerToken {
    pub kind: InlineComposerTokenKind,
    pub raw_token: String,
    pub display_label: String,
    pub start_byte: usize,
    pub end_byte: usize,
}

fn classify_completed_token(
    tok: &str,
    is_first_token: bool,
) -> Option<(InlineComposerTokenKind, String)> {
    if is_first_token && tok.starts_with('/') && tok.len() > 1 {
        let name = &tok[1..];
        if name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':' | '?'))
        {
            return Some((InlineComposerTokenKind::SlashCommand, tok.to_string()));
        }
    }
    if let Some(rest) = tok.strip_prefix('$') {
        if !rest.is_empty()
            && rest
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':'))
        {
            return Some((InlineComposerTokenKind::SkillMention, tok.to_string()));
        }
    }
    if let Some(rest) = tok.strip_prefix('@') {
        if rest.is_empty() {
            return None;
        }
        if rest.starts_with("doc:")
            || rest.starts_with("mcp:")
            || rest.starts_with("plugin/")
            || rest.starts_with("plugin:")
            || rest.starts_with("subagent:")
            || rest.starts_with("sym:")
            || mentions::VIRTUAL_MENTIONS.iter().any(|v| v.token == tok)
        {
            return Some((InlineComposerTokenKind::VirtualMention, tok.to_string()));
        }
        if (rest.contains('/') || rest.contains('.'))
            && !rest.contains("..")
            && rest.chars().all(|ch| {
                ch.is_ascii_alphanumeric() || matches!(ch, '/' | '\\' | '.' | '_' | '-' | ':')
            })
        {
            return Some((InlineComposerTokenKind::FilePath, rest.to_string()));
        }
    }
    None
}

/// Extracts completed inline tokens (`/command`, `@path/to/file.rs`, `@docs`, `@doc:<slug>`, `$skill`)
/// that have already been committed with trailing whitespace or a newline in the Composer draft.
pub(crate) fn extract_inline_composer_tokens(draft: &str) -> Vec<InlineComposerToken> {
    let mut out = Vec::new();
    let bytes = draft.as_bytes();
    let len = bytes.len();
    let mut idx = 0usize;
    let mut is_first_non_ws = true;

    while idx < len {
        while idx < len && draft[idx..].chars().next().is_some_and(char::is_whitespace) {
            let ch = draft[idx..].chars().next().unwrap_or(' ');
            idx += ch.len_utf8();
        }
        if idx >= len {
            break;
        }
        let start = idx;
        while idx < len && !draft[idx..].chars().next().is_some_and(char::is_whitespace) {
            let ch = draft[idx..].chars().next().unwrap_or(' ');
            idx += ch.len_utf8();
        }
        let end = idx;
        // Only treat tokens followed by whitespace/newline as finalized capsules so we never
        // fight the active autocomplete query being typed at the cursor tail.
        let followed_by_ws = end < len;
        if followed_by_ws {
            let raw = &draft[start..end];
            if let Some((kind, display_label)) = classify_completed_token(raw, is_first_non_ws) {
                out.push(InlineComposerToken {
                    kind,
                    raw_token: raw.to_string(),
                    display_label,
                    start_byte: start,
                    end_byte: end,
                });
            }
        }
        is_first_non_ws = false;
    }
    out
}

/// Removes `[start_byte..end_byte]` (plus one adjacent space when appropriate) from `draft`.
pub(crate) fn remove_inline_token_range(draft: &str, start_byte: usize, end_byte: usize) -> String {
    if start_byte >= end_byte || end_byte > draft.len() {
        return draft.to_string();
    }
    let prefix = &draft[..start_byte];
    let mut suffix = &draft[end_byte..];
    if (prefix.is_empty() || prefix.ends_with(' ') || prefix.ends_with('\n'))
        && suffix.starts_with(' ')
    {
        suffix = &suffix[1..];
    }
    format!("{prefix}{suffix}")
}

/// When the draft ends right after a completed `@mention`, `$skill`, or leading `/command`
/// (with at most one trailing space, e.g. `"/review "` or `"check @src/main.rs "`), pressing
/// `Backspace` removes the entire token cleanly instead of eating it character-by-character.
pub(crate) fn try_atomic_backspace_token(draft: &str) -> Option<String> {
    if draft.is_empty() {
        return None;
    }
    let trimmed_single_space = draft.strip_suffix(' ').unwrap_or(draft);
    if trimmed_single_space.is_empty() || trimmed_single_space.ends_with(char::is_whitespace) {
        return None;
    }
    let token_start = trimmed_single_space
        .rfind(char::is_whitespace)
        .map(|pos| {
            pos + trimmed_single_space[pos..]
                .chars()
                .next()
                .map_or(1, char::len_utf8)
        })
        .unwrap_or(0);
    let candidate = &trimmed_single_space[token_start..];
    let is_first = draft[..token_start].trim().is_empty();
    // Require either a trailing space (committed token like `/review ` or `@docs `)
    // or a structured `@...` token with `:`, `/`, or `.` so partial typing like `@d` edits normally.
    let has_trailing_space = draft.ends_with(' ');
    let structured_without_space = candidate.starts_with("@doc:")
        || candidate.starts_with("@mcp:")
        || candidate.starts_with("@plugin/")
        || candidate.starts_with("@subagent:")
        || (candidate.starts_with('@') && (candidate.contains('/') || candidate.contains('.')));
    if !has_trailing_space && !structured_without_space {
        return None;
    }
    classify_completed_token(candidate, is_first)?;
    Some(draft[..token_start].to_string())
}

// ============================================================================
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TodoStepStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

impl TodoStepStatus {
    fn from_str_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "in_progress" | "in-progress" | "running" | "active" => Self::InProgress,
            "completed" | "done" | "complete" => Self::Completed,
            "cancelled" | "canceled" | "skipped" => Self::Cancelled,
            _ => Self::Pending,
        }
    }

    pub(crate) fn is_settled(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TodoStepItem {
    pub id: String,
    pub content: String,
    pub status: TodoStepStatus,
    pub priority: Option<String>,
}

pub(crate) fn extract_todo_items_from_call(
    arguments: Option<&serde_json::Value>,
    output: Option<&str>,
) -> Vec<TodoStepItem> {
    if let Some(items_arr) = arguments
        .and_then(|v| {
            v.get("items")
                .or_else(|| v.get("todos"))
                .or_else(|| v.get("plan"))
        })
        .and_then(|v| v.as_array())
    {
        let mut parsed = Vec::with_capacity(items_arr.len());
        for (idx, entry) in items_arr.iter().enumerate() {
            let content = entry
                .get("content")
                .or_else(|| entry.get("step"))
                .or_else(|| entry.get("title"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if content.is_empty() {
                continue;
            }
            let id = entry
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| (idx + 1).to_string());
            let status = entry
                .get("status")
                .and_then(|v| v.as_str())
                .map(TodoStepStatus::from_str_loose)
                .unwrap_or(TodoStepStatus::Pending);
            let priority = entry
                .get("priority")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("medium"))
                .map(str::to_string);
            if !parsed.iter().any(|existing: &TodoStepItem| {
                existing.status == status && existing.content == content
            }) {
                parsed.push(TodoStepItem {
                    id,
                    content: content.to_string(),
                    status,
                    priority,
                });
            }
        }
        if !parsed.is_empty() {
            return parsed;
        }
    }

    let Some(out_txt) = output else {
        return Vec::new();
    };
    let mut parsed = Vec::new();
    for line in out_txt.lines() {
        let trimmed = line.trim();
        let (status, rest) = if let Some(r) = trimmed.strip_prefix("[x]") {
            (TodoStepStatus::Completed, r)
        } else if let Some(r) = trimmed.strip_prefix("[~]") {
            (TodoStepStatus::InProgress, r)
        } else if let Some(r) = trimmed.strip_prefix("[ ]") {
            (TodoStepStatus::Pending, r)
        } else if let Some(r) = trimmed.strip_prefix("[-]") {
            (TodoStepStatus::Cancelled, r)
        } else {
            continue;
        };
        let rest = rest.trim();
        let (id, body) = match rest.split_once(':') {
            Some((id_part, b)) if id_part.len() <= 16 => (id_part.trim().to_string(), b.trim()),
            _ => ((parsed.len() + 1).to_string(), rest),
        };
        if !body.is_empty()
            && !parsed.iter().any(|existing: &TodoStepItem| {
                existing.status == status && existing.content == body
            })
        {
            parsed.push(TodoStepItem {
                id,
                content: body.to_string(),
                status,
                priority: None,
            });
        }
    }
    parsed
}

/// Reconstructs the current running turn's `todo` checklist (only messages after the latest user message).
pub(crate) fn extract_current_turn_todos(messages: &[Message]) -> Vec<TodoStepItem> {
    let slice = match messages
        .iter()
        .rposition(|m| m.role == cnx_runtime::Role::User)
    {
        Some(idx) if idx + 1 < messages.len() => &messages[idx + 1..],
        Some(_) => return Vec::new(),
        None => messages,
    };
    extract_latest_session_todos(slice)
}

/// Reconstructs the active thread's latest `todo` checklist from `messages`.
pub(crate) fn extract_latest_session_todos(messages: &[Message]) -> Vec<TodoStepItem> {
    let mut call_args_by_id: std::collections::HashMap<&str, &serde_json::Value> =
        std::collections::HashMap::new();
    for msg in messages {
        if let Some(ref calls) = msg.tool_calls {
            for c in calls {
                if c.name == "todo" {
                    call_args_by_id.insert(c.id.as_str(), &c.arguments);
                }
            }
        }
    }
    for msg in messages.iter().rev() {
        if let Some(ref tr) = msg.tool_result {
            if tr.name == "todo" && !tr.is_error {
                let args = call_args_by_id.get(tr.tool_call_id.as_str()).copied();
                let items = extract_todo_items_from_call(args, Some(tr.output.as_str()));
                if !items.is_empty() || tr.output.contains("No todos") {
                    return items;
                }
            }
        }
        if let Some(ref calls) = msg.tool_calls {
            for c in calls.iter().rev() {
                if c.name == "todo" {
                    let items = extract_todo_items_from_call(Some(&c.arguments), None);
                    if !items.is_empty() {
                        return items;
                    }
                }
            }
        }
    }
    Vec::new()
}

// ============================================================================
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AskQuestionResolvedRow {
    pub question: String,
    pub answer_display: String,
    pub is_muted_fallback: bool,
}

pub(crate) fn extract_ask_question_rows(
    arguments: Option<&serde_json::Value>,
    output: &str,
    is_error: bool,
    is_zh: bool,
) -> Vec<AskQuestionResolvedRow> {
    let questions: Vec<String> = arguments
        .and_then(|v| v.get("questions"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|q| {
                    q.get("question")
                        .or_else(|| q.get("header"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    if questions.is_empty() {
        return Vec::new();
    }

    let parsed_json = serde_json::from_str::<serde_json::Value>(output.trim()).ok();
    let cancelled = is_error
        || parsed_json
            .as_ref()
            .and_then(|v| v.get("cancelled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        || output.trim().eq_ignore_ascii_case("cancelled");

    let answers_vec: Vec<Vec<String>> = parsed_json
        .as_ref()
        .and_then(|v| v.get("answers"))
        .and_then(|v| v.as_array())
        .map(|outer| {
            outer
                .iter()
                .map(|entry| {
                    if let Some(arr) = entry.as_array() {
                        arr.iter()
                            .filter_map(|s| s.as_str().map(str::trim))
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    } else if let Some(s) = entry.as_str() {
                        let s = s.trim();
                        if s.is_empty() {
                            Vec::new()
                        } else {
                            vec![s.to_string()]
                        }
                    } else {
                        Vec::new()
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let sep = if is_zh { "、" } else { ", " };
    questions
        .into_iter()
        .enumerate()
        .map(|(idx, question)| {
            if cancelled {
                return AskQuestionResolvedRow {
                    question,
                    answer_display: if is_zh {
                        "已取消".to_string()
                    } else {
                        "Cancelled".to_string()
                    },
                    is_muted_fallback: true,
                };
            }
            let selected = answers_vec.get(idx).cloned().unwrap_or_default();
            if !selected.is_empty() {
                AskQuestionResolvedRow {
                    question,
                    answer_display: selected.join(sep),
                    is_muted_fallback: false,
                }
            } else if parsed_json.is_none() && idx == 0 && !output.trim().is_empty() {
                let one_line: String = output
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(140)
                    .collect();
                AskQuestionResolvedRow {
                    question,
                    answer_display: one_line,
                    is_muted_fallback: false,
                }
            } else {
                AskQuestionResolvedRow {
                    question,
                    answer_display: if is_zh {
                        "自动继续".to_string()
                    } else {
                        "Auto-continued".to_string()
                    },
                    is_muted_fallback: true,
                }
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DelegatedAgentPreviewRow {
    pub label: String,
    pub profile: Option<String>,
    pub model_tier: Option<String>,
    pub prompt_excerpt: String,
    pub expression: AgentFaceExpression,
}

pub(crate) fn extract_delegate_agents_preview(
    arguments: Option<&serde_json::Value>,
    output: &str,
    is_error: bool,
    is_running: bool,
    is_zh: bool,
) -> Option<(String, String, Vec<DelegatedAgentPreviewRow>)> {
    let args = arguments?;
    let tasks = args.get("tasks").and_then(|v| v.as_array())?;
    if tasks.is_empty() {
        return None;
    }
    let default_title = if is_zh {
        "并行子代理任务"
    } else {
        "Parallel Subagents"
    };
    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_title)
        .to_string();
    let mode = args
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("read_only")
        .to_string();
    let default_expr = if is_error {
        AgentFaceExpression::Sad
    } else if is_running {
        AgentFaceExpression::Focused
    } else if output.contains("Interrupted") || output.contains("已中断") {
        AgentFaceExpression::Confused
    } else if output.trim().is_empty() {
        AgentFaceExpression::Sleepy
    } else {
        AgentFaceExpression::Happy
    };

    let mut rows = Vec::with_capacity(tasks.len());
    for (idx, t) in tasks.iter().enumerate() {
        let task_expr = match t
            .get("status")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "queued" | "pending" | "waiting" | "idle" | "paused" => AgentFaceExpression::Sleepy,
            "running" | "in_progress" | "active" => AgentFaceExpression::Focused,
            "failed" | "error" => AgentFaceExpression::Sad,
            "cancelled" | "canceled" | "interrupted" => AgentFaceExpression::Confused,
            "completed" | "done" => AgentFaceExpression::Happy,
            _ => default_expr,
        };
        let label = t
            .get("label")
            .or_else(|| t.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if is_zh {
                    format!("子代理 {}", idx + 1)
                } else {
                    format!("Agent {}", idx + 1)
                }
            });
        let profile = t
            .get("profile")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let model_tier = t
            .get("model_tier")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("inherit"))
            .map(str::to_string);
        let prompt_raw = t
            .get("prompt")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let prompt_excerpt: String = if prompt_raw.chars().count() > 110 {
            format!("{}…", prompt_raw.chars().take(110).collect::<String>())
        } else {
            prompt_raw
        };
        rows.push(DelegatedAgentPreviewRow {
            label,
            profile,
            model_tier,
            prompt_excerpt,
            expression: task_expr,
        });
    }
    Some((title, mode, rows))
}

// ============================================================================
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssistantCodeComment {
    pub title: String,
    pub body: String,
    pub file: Option<String>,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    pub priority: Option<u8>,
}

fn parse_directive_attributes(attr_src: &str) -> std::collections::HashMap<String, String> {
    let mut attrs = std::collections::HashMap::new();
    let chars: Vec<char> = attr_src.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    while i < n {
        while i < n && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
        if i >= n {
            break;
        }
        let key_start = i;
        while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '-') {
            i += 1;
        }
        if i == key_start {
            i += 1;
            continue;
        }
        let key: String = chars[key_start..i].iter().collect();
        while i < n && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= n || chars[i] != '=' {
            continue;
        }
        i += 1;
        while i < n && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        let open_q = chars[i];
        let close_q = match open_q {
            '"' => Some('"'),
            '\'' => Some('\''),
            '“' => Some('”'),
            _ => None,
        };
        let mut val = String::new();
        if let Some(end_q) = close_q {
            i += 1;
            while i < n {
                if chars[i] == '\\' && i + 1 < n {
                    i += 1;
                    match chars[i] {
                        'n' => val.push('\n'),
                        't' => val.push('\t'),
                        other => val.push(other),
                    }
                } else if chars[i] == end_q || (open_q == '“' && chars[i] == '"') {
                    i += 1;
                    break;
                } else {
                    val.push(chars[i]);
                }
                i += 1;
            }
        } else {
            let v_start = i;
            while i < n && !chars[i].is_whitespace() && chars[i] != '}' && chars[i] != ',' {
                i += 1;
            }
            val = chars[v_start..i].iter().collect();
        }
        attrs.insert(key.to_ascii_lowercase(), val);
    }
    attrs
}

fn parse_file_and_line_token(raw: &str) -> Option<(String, Option<usize>, Option<usize>)> {
    let cleaned = raw
        .trim()
        .trim_matches(|ch: char| matches!(ch, '`' | '(' | ')' | '[' | ']' | ',' | ';'));
    if cleaned.is_empty() || cleaned.contains("://") || cleaned.starts_with('/') {
        return None;
    }
    let (path_part, range_part) = match cleaned.split_once(':') {
        Some((p, r)) => (p.trim(), Some(r.trim())),
        None => (cleaned, None),
    };
    let leaf = path_part.rsplit('/').next().unwrap_or(path_part);
    if !leaf.contains('.')
        || path_part.contains(char::is_whitespace)
        || !path_part
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '.' | '_' | '-'))
    {
        return None;
    }
    let (mut start_line, mut end_line) = (None, None);
    if let Some(r) = range_part {
        let r = r.trim_start_matches(['L', 'l']);
        let r_clean: String = r
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || matches!(ch, '-' | '–'))
            .collect();
        if let Some((a, b)) = r_clean.split_once(['-', '–']) {
            start_line = a.parse::<usize>().ok().filter(|&n| n > 0);
            end_line = b.parse::<usize>().ok().filter(|&n| n > 0);
        } else {
            start_line = r_clean.parse::<usize>().ok().filter(|&n| n > 0);
        }
    }
    Some((path_part.to_string(), start_line, end_line))
}

fn parse_markdown_review_finding_line(line: &str) -> Option<AssistantCodeComment> {
    let trimmed = line.trim().trim_start_matches(['-', '*', '+']).trim();
    if !trimmed.contains("[P0")
        && !trimmed.contains("[P1")
        && !trimmed.contains("[P2")
        && !trimmed.contains("[P3")
        && !trimmed.contains("[CRITICAL")
        && !trimmed.contains("[HIGH")
    {
        return None;
    }
    let open_bracket = trimmed.find('[')?;
    let close_bracket = trimmed[open_bracket + 1..].find(']')? + open_bracket + 1;
    let tag_inner = trimmed[open_bracket + 1..close_bracket].trim();
    let tag_upper = tag_inner.to_ascii_uppercase();
    let priority = if tag_upper == "P0"
        || tag_upper.starts_with("P0 ")
        || tag_upper.starts_with("CRITICAL")
    {
        Some(0)
    } else if tag_upper == "P1" || tag_upper.starts_with("P1 ") || tag_upper.starts_with("HIGH") {
        Some(1)
    } else if tag_upper == "P2" || tag_upper.starts_with("P2 ") || tag_upper.starts_with("MEDIUM") {
        Some(2)
    } else if tag_upper == "P3" || tag_upper.starts_with("P3 ") || tag_upper.starts_with("LOW") {
        Some(3)
    } else {
        return None;
    };

    let after_tag = trimmed[close_bracket + 1..].trim_start_matches(['*', ' ', ':', '-', '—']);
    // Locate a backticked or parenthesized `path/to/file.ext:line` reference on the line.
    let mut found_loc: Option<(String, Option<usize>, Option<usize>)> = None;
    let mut cursor = after_tag;
    while let Some(bt_start) = cursor.find('`') {
        let rest = &cursor[bt_start + 1..];
        let Some(bt_end) = rest.find('`') else {
            break;
        };
        let inside = &rest[..bt_end];
        let after_bt = &rest[bt_end + 1..];
        let combined = if let Some(line_sfx) = after_bt
            .strip_prefix(":L")
            .or_else(|| after_bt.strip_prefix(':'))
        {
            let digits: String = line_sfx
                .chars()
                .take_while(|ch| ch.is_ascii_digit() || matches!(ch, '-' | '–'))
                .collect();
            if digits.is_empty() {
                inside.to_string()
            } else {
                format!("{inside}:{digits}")
            }
        } else {
            inside.to_string()
        };
        if let Some(loc) = parse_file_and_line_token(&combined) {
            found_loc = Some(loc);
            break;
        }
        cursor = after_bt;
    }
    if found_loc.is_none() {
        for word in after_tag.split_whitespace() {
            if let Some(loc) = parse_file_and_line_token(word) {
                found_loc = Some(loc);
                break;
            }
        }
    }
    let (file, start_line, end_line) = found_loc?;
    let clean_text = after_tag.replace("**", "").replace('`', "");
    let (raw_title, raw_body) = clean_text
        .split_once(" — ")
        .or_else(|| clean_text.split_once(" - "))
        .unwrap_or((clean_text.as_str(), ""));
    let mut title = raw_title
        .replace(&file, "")
        .trim()
        .trim_matches(|ch: char| matches!(ch, '(' | ')' | ':' | '-' | '—' | '·'))
        .trim()
        .to_string();
    let mut body = raw_body.trim().to_string();
    if title.is_empty() || title.starts_with('L') && title[1..].chars().all(|c| c.is_ascii_digit())
    {
        if !body.is_empty() {
            title = body.clone();
            body.clear();
        } else {
            title = file.clone();
        }
    }
    Some(AssistantCodeComment {
        title,
        body,
        file: Some(file),
        start_line,
        end_line,
        priority,
    })
}

/// Extracts structured AI code review comments from assistant Markdown:
/// 2. Structured `[P0]`–`[P3]` / `[CRITICAL]` / `[HIGH]` findings referencing `path/file.ext:line`.
pub(crate) fn extract_assistant_code_comments(markdown: &str) -> Vec<AssistantCodeComment> {
    if !markdown.contains("code-comment")
        && !markdown.contains("[P0")
        && !markdown.contains("[P1")
        && !markdown.contains("[P2")
        && !markdown.contains("[P3")
        && !markdown.contains("[CRITICAL")
        && !markdown.contains("[HIGH")
    {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut in_fence = false;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(dir_pos) = trimmed.find(":code-comment{") {
            let brace_start = dir_pos + ":code-comment{".len();
            let rest = &trimmed[brace_start..];
            if let Some(brace_end) = rest.rfind('}') {
                let attrs = parse_directive_attributes(&rest[..brace_end]);
                let title = attrs
                    .get("title")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                let body = attrs
                    .get("body")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if !title.is_empty() || !body.is_empty() {
                    let file = attrs
                        .get("file")
                        .or_else(|| attrs.get("path"))
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let start_line = attrs
                        .get("start")
                        .or_else(|| attrs.get("line"))
                        .and_then(|s| s.parse::<usize>().ok())
                        .filter(|&n| n > 0);
                    let end_line = attrs
                        .get("end")
                        .and_then(|s| s.parse::<usize>().ok())
                        .filter(|&n| n > 0);
                    let priority = attrs
                        .get("priority")
                        .and_then(|s| s.trim_start_matches(['P', 'p']).parse::<u8>().ok())
                        .filter(|&p| p <= 3);
                    out.push(AssistantCodeComment {
                        title: if title.is_empty() {
                            body.lines().next().unwrap_or("Review comment").to_string()
                        } else {
                            title
                        },
                        body,
                        file,
                        start_line,
                        end_line,
                        priority,
                    });
                    continue;
                }
            }
        }
        if let Some(finding) = parse_markdown_review_finding_line(trimmed) {
            out.push(finding);
        }
    }
    out
}

pub(crate) fn format_code_comment_location(comment: &AssistantCodeComment) -> Option<String> {
    let file = comment.file.as_deref()?;
    match (comment.start_line, comment.end_line) {
        (Some(s), Some(e)) if e > s => Some(format!("{file}:{s}–{e}")),
        (Some(s), _) => Some(format!("{file}:{s}")),
        (None, _) => Some(file.to_string()),
    }
}

// ============================================================================
// 5. Pure-GPUI Renderers on `PiDesktopApp`
// ============================================================================

impl PiDesktopApp {
    /// - Hides completely when 100% of items are completed/cancelled.
    /// - Freezes active streaming spinner when `!self.is_executing`.
    /// - Expanded list displays ONLY remaining (`InProgress` / `Pending`) items so long lists
    ///   never push the Composer off-screen.
    pub(super) fn render_composer_todo_panel(
        &self,
        target_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.is_executing {
            return None;
        }
        let todos = extract_current_turn_todos(&self.session.messages);
        if todos.is_empty() {
            return None;
        }
        let total = todos.len();
        let completed = todos.iter().filter(|t| t.status.is_settled()).count();
        if completed >= total {
            return None;
        }
        let remaining: Vec<&TodoStepItem> =
            todos.iter().filter(|t| !t.status.is_settled()).collect();
        let show_loading = self.is_executing;
        let active_step = remaining
            .iter()
            .copied()
            .find(|t| t.status == TodoStepStatus::InProgress)
            .or_else(|| remaining.first().copied())?;

        let panel_key = format!("composer-todo-panel:{}", self.session.id);
        let expanded = self.transcript_ui.expanded_tools.contains(&panel_key);
        let is_zh = self.language == Language::Chinese;
        let header_title = if expanded {
            self.tr("任务进度", "Task Progress").to_string()
        } else if is_zh {
            format!("任务进度 · {}", active_step.content)
        } else {
            format!("Task Progress · {}", active_step.content)
        };
        let progress_label = if is_zh {
            format!("{completed}/{total} 已完成")
        } else {
            format!("{completed}/{total} done")
        };

        Some(
            div()
                .id("composer-live-todo-panel")
                .w(target_width)
                .max_w_full()
                .mb(px(6.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgba(c.dock_border))
                .bg(rgb(c.card_bg))
                .overflow_hidden()
                .v_flex()
                .child(
                    div()
                        .id("composer-todo-panel-header")
                        .h(px(36.))
                        .px(px(12.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(c.hover)))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .on_click(cx.listener({
                            let key = panel_key.clone();
                            move |this, _, _, cx| {
                                this.toggle_tool_expansion(&key);
                                this.notify_composer(cx);
                            }
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .h_flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    Icon::new(
                                        if show_loading
                                            && active_step.status == TodoStepStatus::InProgress
                                        {
                                            Glyph::LoaderCircle
                                        } else {
                                            Glyph::Circle
                                        },
                                    )
                                    .size(px(13.5))
                                    .flex_shrink_0()
                                    .text_color(
                                        if show_loading {
                                            rgb(c.workflow_active)
                                        } else {
                                            rgba(c.foreground_subtle)
                                        },
                                    ),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(self.ui_text(12.5))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(header_title),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.5))
                                        .rounded_full()
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .font_medium()
                                        .font_features(crate::theme::tabular_nums())
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(progress_label),
                                )
                                .child(
                                    Icon::new(if expanded {
                                        Glyph::ChevronDown
                                    } else {
                                        Glyph::ChevronRight
                                    })
                                    .size(px(13.5))
                                    .text_color(rgba(c.foreground_subtlest)),
                                ),
                        ),
                )
                .when(expanded, |card| {
                    card.child(
                        div()
                            .id("composer-todo-panel-remaining")
                            .max_h(px(148.))
                            .overflow_y_scroll()
                            .px(px(12.))
                            .py(px(8.))
                            .border_t_1()
                            .border_color(rgba(c.settings_border))
                            .v_flex()
                            .gap(px(5.))
                            .children(todos.iter().map(|step| {
                                let is_done = step.status.is_settled();
                                let is_active = !is_done
                                    && show_loading
                                    && step.status == TodoStepStatus::InProgress;
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .min_w_0()
                                    .child(
                                        Icon::new(if is_done {
                                            Glyph::Check
                                        } else if is_active {
                                            Glyph::LoaderCircle
                                        } else {
                                            Glyph::Circle
                                        })
                                        .size(px(12.5))
                                        .flex_shrink_0()
                                        .text_color(
                                            if is_done {
                                                rgb(c.accent_green)
                                            } else if is_active {
                                                rgb(c.workflow_active)
                                            } else {
                                                rgba(c.foreground_subtlest)
                                            },
                                        ),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(self.ui_text(12.))
                                            .when(is_active, |d| d.font_medium())
                                            .when(is_done, |d| d.line_through())
                                            .text_color(if is_done {
                                                rgba(c.foreground_subtlest)
                                            } else if is_active {
                                                rgb(c.text_primary)
                                            } else {
                                                rgba(c.foreground_subtle)
                                            })
                                            .child(step.content.clone()),
                                    )
                                    .when_some(step.priority.as_deref(), |row, prio| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.))
                                                .py(px(0.5))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtlest))
                                                .child(prio.to_ascii_uppercase()),
                                        )
                                    })
                            })),
                    )
                })
                .into_any_element(),
        )
    }

    /// Expanded `"todo"` tool call checklist card inside chat transcript (`message_parts.rs`).
    pub(super) fn render_todo_tool_card(
        &self,
        tool_call_id: &str,
        items: &[TodoStepItem],
        c: &ThemeColors,
    ) -> AnyElement {
        let done_count = items
            .iter()
            .filter(|i| i.status == TodoStepStatus::Completed)
            .count();
        let show_loading = self.is_executing;
        div()
            .id(SharedString::from(format!("todo-tool-card-{tool_call_id}")))
            .mt(px(8.))
            .mb(px(6.))
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.panel_bg))
            .overflow_hidden()
            .v_flex()
            .child(
                div()
                    .px(px(12.))
                    .py(px(7.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr("任务步骤清单", "Task Plan")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .font_features(crate::theme::tabular_nums())
                            .text_color(rgba(c.foreground_subtle))
                            .child(format!("{done_count}/{}", items.len())),
                    ),
            )
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .v_flex()
                    .gap(px(6.))
                    .children(items.iter().map(|item| {
                        let (glyph, col) = match item.status {
                            TodoStepStatus::Completed => {
                                (Glyph::CircleCheck, gpui::Hsla::from(rgb(c.accent_green)))
                            }
                            TodoStepStatus::InProgress if show_loading => (
                                Glyph::LoaderCircle,
                                gpui::Hsla::from(rgb(c.workflow_active)),
                            ),
                            TodoStepStatus::Cancelled => (
                                Glyph::CircleX,
                                gpui::Hsla::from(rgba(c.foreground_subtlest)),
                            ),
                            _ => (Glyph::Circle, gpui::Hsla::from(rgba(c.foreground_subtlest))),
                        };
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .min_w_0()
                            .child(
                                Icon::new(glyph)
                                    .size(px(13.5))
                                    .flex_shrink_0()
                                    .text_color(col),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(self.ui_text(12.5))
                                    .when(item.status == TodoStepStatus::Completed, |d| {
                                        d.text_color(rgba(c.foreground_subtle))
                                    })
                                    .when(item.status != TodoStepStatus::Completed, |d| {
                                        d.text_color(rgb(c.text_primary))
                                    })
                                    .child(item.content.clone()),
                            )
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_ask_question_tool_card(
        &self,
        tool_call_id: &str,
        rows: &[AskQuestionResolvedRow],
        c: &ThemeColors,
    ) -> AnyElement {
        div()
            .id(SharedString::from(format!("ask-q-card-{tool_call_id}")))
            .ml(px(8.))
            .mt(px(6.))
            .mb(px(4.))
            .pl(px(12.))
            .pr(px(10.))
            .py(px(6.))
            .border_l_2()
            .border_color(rgba(c.dock_border_active))
            .v_flex()
            .gap(px(8.))
            .children(rows.iter().map(|row| {
                div()
                    .v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(row.question.clone()),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(12.5))
                            .text_color(if row.is_muted_fallback {
                                rgba(c.foreground_subtlest)
                            } else {
                                rgba(c.foreground_subtle)
                            })
                            .child(row.answer_display.clone()),
                    )
            }))
            .into_any_element()
    }

    /// Expanded `"delegate_agents"` subagent roster card with 9-color geometric `WorkflowAgentFace` tiles.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_delegate_agents_tool_card(
        &self,
        tool_call_id: &str,
        title: &str,
        mode: &str,
        agents: &[DelegatedAgentPreviewRow],
        raw_output: &str,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mode_badge = if mode.contains("write") {
            self.tr("Worktree 隔离可写", "Worktree Write")
        } else {
            self.tr("并行只读探索", "Parallel Read-Only")
        };
        let out_trimmed = raw_output.trim();
        let out_excerpt: Option<String> = (!out_trimmed.is_empty()).then(|| {
            if out_trimmed.chars().count() > 640 {
                format!("{}…", out_trimmed.chars().take(640).collect::<String>())
            } else {
                out_trimmed.to_string()
            }
        });
        let ins_id = tool_call_id.to_string();
        let ins_title = title.to_string();
        let ins_body = raw_output.to_string();

        div()
            .id(SharedString::from(format!(
                "delegate-agents-card-{tool_call_id}"
            )))
            .mt(px(8.))
            .mb(px(6.))
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.panel_bg))
            .overflow_hidden()
            .v_flex()
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(self.ui_text(12.5))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(title.to_string()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .bg(rgba(c.card_user_bg))
                                    .text_size(px(10.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(mode_badge),
                            ),
                    )
                    .when(!out_trimmed.is_empty(), |hdr| {
                        hdr.child(
                            Button::new(format!("delegate-card-inspect-{tool_call_id}"))
                                .ghost()
                                .xsmall()
                                .child(self.tr("侧栏检视 ↗", "Inspect ↗"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_side_inspector_artifact(
                                        ins_id.clone(),
                                        ins_title.clone(),
                                        "markdown".to_string(),
                                        ins_body.clone(),
                                        cx,
                                    );
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .v_flex()
                    .gap(px(6.))
                    .children(agents.iter().enumerate().map(|(idx, ag)| {
                        div()
                            .px(px(9.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.card_bg))
                            .h_flex()
                            .items_start()
                            .gap(px(9.))
                            .child(div().pt(px(1.)).child(workflow_agent_face(
                                Some(idx as i32),
                                &ag.label,
                                ag.expression,
                                20.,
                            )))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.5))
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(ag.label.clone()),
                                            )
                                            .when_some(ag.profile.as_deref(), |row, prof| {
                                                row.child(
                                                    div()
                                                        .px(px(5.))
                                                        .py(px(0.5))
                                                        .rounded(px(4.))
                                                        .bg(rgba(c.shortcut_bg))
                                                        .text_size(px(10.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(prof.to_string()),
                                                )
                                            })
                                            .when_some(ag.model_tier.as_deref(), |row, tier| {
                                                row.child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(3.))
                                                        .px(px(5.))
                                                        .py(px(0.5))
                                                        .rounded(px(4.))
                                                        .bg(rgba(c.selected))
                                                        .text_size(px(10.))
                                                        .text_color(rgb(c.link))
                                                        .child(
                                                            crate::brand_icons::vector_micro_icon(
                                                                VectorMicroGlyph::Bolt,
                                                                9.5,
                                                                c.link,
                                                            ),
                                                        )
                                                        .child(tier.to_string()),
                                                )
                                            }),
                                    )
                                    .when(!ag.prompt_excerpt.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_size(self.ui_text(11.5))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(ag.prompt_excerpt.clone()),
                                        )
                                    }),
                            )
                    }))
                    .when_some(out_excerpt, |col, excerpt| {
                        col.child(
                            div()
                                .mt(px(2.))
                                .p(px(8.))
                                .rounded(px(8.))
                                .bg(rgba(c.card_user_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(11.))
                                .line_height(relative(1.45))
                                .text_color(rgba(c.foreground_subtle))
                                .child(excerpt),
                        )
                    }),
            )
            .into_any_element()
    }

    /// `:code-comment{...}` directives or structured `[P0]`–`[P3]` file:line findings exist.
    /// Clicking any comment row jumps the right native File Viewer straight to `file:start_line`!
    pub(super) fn render_assistant_code_comment_cards(
        &self,
        message_id: &str,
        markdown: &str,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let comments = extract_assistant_code_comments(markdown);
        if comments.is_empty() {
            return None;
        }
        let collapsed_key = format!("code-comments-collapsed:{}:{message_id}", self.session.id);
        let open = !self.transcript_ui.expanded_tools.contains(&collapsed_key);
        let (_, chevron_radians) = disclosure_motion(
            DisclosureMotionOptions {
                id: format!("{collapsed_key}:chevron").into(),
                revealed: true,
                expanded: open,
                reduced_motion: self.preferences.reduced_motion,
                duration_ms: 150,
                ease: [0.4, 0.0, 0.2, 1.0],
            },
            window,
            cx,
        );
        let count = comments.len();
        let header_label = if self.language == Language::Chinese {
            format!("{count} 条代码批注")
        } else if count == 1 {
            "1 code comment".to_string()
        } else {
            format!("{count} code comments")
        };
        let is_dark = Theme::global(cx).is_dark();

        Some(
            div()
                .id(SharedString::from(format!(
                    "assistant-code-comments-{message_id}"
                )))
                .w_full()
                .min_w_0()
                .rounded(px(12.))
                .border_1()
                .border_color(rgba(c.settings_border))
                .bg(rgb(c.card_bg))
                .overflow_hidden()
                .v_flex()
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "assistant-code-comments-hdr-{message_id}"
                        )))
                        .h(px(40.))
                        .px(px(12.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(c.selected)))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_tool_expansion(&collapsed_key);
                            this.notify_transcript(cx);
                        }))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(Glyph::ChevronRight)
                                        .size(px(14.))
                                        .flex_shrink_0()
                                        .text_color(rgba(c.foreground_subtlest))
                                        .rotate(gpui::radians(chevron_radians)),
                                )
                                .child(
                                    div()
                                        .text_size(self.ui_text(13.5))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(header_label),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtlest))
                                .child(self.tr("点击定位代码行", "Click to jump to line")),
                        ),
                )
                .when(open, |card| {
                    card.child(
                        div()
                            .border_t_1()
                            .border_color(rgba(c.settings_border))
                            .v_flex()
                            .children(comments.into_iter().enumerate().map(|(idx, comment)| {
                                let location = format_code_comment_location(&comment);
                                let target_file = comment.file.clone();
                                let target_line = comment.start_line.unwrap_or(1);
                                let is_p0 = comment.priority == Some(0);
                                let row = div()
                                    .id(SharedString::from(format!(
                                        "code-comment-row-{message_id}-{idx}"
                                    )))
                                    .px(px(12.))
                                    .py(px(10.))
                                    .when(idx > 0, |r| {
                                        r.border_t_1().border_color(rgba(c.settings_border))
                                    })
                                    .when(target_file.is_some(), |r| {
                                        r.cursor_pointer().hover(|s| s.bg(rgba(c.hover)))
                                    })
                                    .v_flex()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .when_some(comment.priority, |hdr, prio| {
                                                hdr.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(5.))
                                                        .border_1()
                                                        .border_color(if is_p0 {
                                                            rgba(c.destructive_border)
                                                        } else {
                                                            rgba(c.card_border)
                                                        })
                                                        .bg(if is_p0 {
                                                            rgba(c.destructive_surface)
                                                        } else {
                                                            rgb(c.root_bg)
                                                        })
                                                        .font_family(
                                                            cx.theme().mono_font_family.clone(),
                                                        )
                                                        .text_size(px(10.5))
                                                        .font_semibold()
                                                        .text_color(if is_p0 {
                                                            rgb(c.workflow_error)
                                                        } else {
                                                            rgba(c.foreground_subtle)
                                                        })
                                                        .child(format!("P{prio}")),
                                                )
                                            })
                                            .when_some(comment.file.as_deref(), |hdr, fp| {
                                                hdr.child(file_type_icon(fp, 14., is_dark))
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .text_size(self.ui_text(13.))
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(comment.title.clone()),
                                            )
                                            .when_some(location, |hdr, loc| {
                                                hdr.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_family(
                                                            cx.theme().mono_font_family.clone(),
                                                        )
                                                        .text_size(px(11.))
                                                        .font_features(crate::theme::tabular_nums())
                                                        .text_color(rgb(c.link))
                                                        .child(loc),
                                                )
                                            }),
                                    )
                                    .when(!comment.body.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .text_size(self.ui_text(12.5))
                                                .line_height(relative(1.5))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(comment.body.clone()),
                                        )
                                    });
                                if let Some(fp) = target_file {
                                    row.on_click(cx.listener(
                                        move |this, ev: &gpui::ClickEvent, window, cx| {
                                            if ev.modifiers().shift {
                                                this.open_review_file(fp.clone(), window, cx);
                                            } else {
                                                this.review_ui.review_visible = true;
                                                this.overlay_ui.right_panel_tab =
                                                    RightPanelTab::Files;
                                                this.open_file_preview_at_line(
                                                    fp.clone(),
                                                    target_line,
                                                    cx,
                                                );
                                            }
                                        },
                                    ))
                                } else {
                                    row
                                }
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        extract_ask_question_rows, extract_assistant_code_comments, extract_inline_composer_tokens,
        extract_latest_session_todos, extract_todo_items_from_call, format_code_comment_location,
        remove_inline_token_range, try_atomic_backspace_token, InlineComposerTokenKind,
        TodoStepStatus,
    };
    use cnx_runtime::Message;

    #[test]
    fn extracts_inline_tokens_and_handles_atomic_backspace() {
        let draft = "/review check @crates/cnx-desktop/src/theme.rs and @doc:repo-wiki typing";
        let tokens = extract_inline_composer_tokens(draft);
        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[0].kind, InlineComposerTokenKind::SlashCommand);
        assert_eq!(tokens[0].raw_token, "/review");
        assert_eq!(tokens[1].kind, InlineComposerTokenKind::FilePath);
        assert_eq!(tokens[1].display_label, "crates/cnx-desktop/src/theme.rs");
        assert_eq!(tokens[2].kind, InlineComposerTokenKind::VirtualMention);
        assert_eq!(tokens[2].raw_token, "@doc:repo-wiki");

        let removed = remove_inline_token_range(draft, tokens[1].start_byte, tokens[1].end_byte);
        assert_eq!(removed, "/review check and @doc:repo-wiki typing");

        assert_eq!(
            try_atomic_backspace_token("inspect @crates/cnx-desktop/src/theme.rs "),
            Some("inspect ".to_string())
        );
        assert_eq!(try_atomic_backspace_token("/review "), Some(String::new()));
        assert_eq!(try_atomic_backspace_token("hello world "), None);
        assert_eq!(try_atomic_backspace_token("check @th"), None);
    }

    #[test]
    fn extracts_latest_todos_and_ask_question_rows() {
        let args = serde_json::json!({
            "action": "write",
            "items": [
                { "id": "1", "content": "Inspect model tokens", "status": "completed", "priority": "high" },
                { "id": "2", "content": "Wire Pure-GPUI TodoPanel", "status": "in_progress", "priority": "high" }
            ]
        });
        let items = extract_todo_items_from_call(Some(&args), None);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].status, TodoStepStatus::Completed);
        assert_eq!(items[1].status, TodoStepStatus::InProgress);

        let mut call_msg = Message::assistant("");
        call_msg.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: "tc-todo-1".into(),
            name: "todo".into(),
            arguments: args,
        }]);
        let res_msg = Message::tool_result("tc-todo-1", "todo", "Todos: 2 total", false);
        let session_todos = extract_latest_session_todos(&[call_msg, res_msg]);
        assert_eq!(session_todos.len(), 2);

        let q_args = serde_json::json!({
            "questions": [
                { "question": "选择目标平台？" },
                { "question": "是否启用沙箱？" }
            ]
        });
        let rows = extract_ask_question_rows(
            Some(&q_args),
            r#"{"answers":[["macOS","Windows"],[]],"cancelled":false}"#,
            false,
            true,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].answer_display, "macOS、Windows");
        assert!(!rows[0].is_muted_fallback);
        assert_eq!(rows[1].answer_display, "自动继续");
        assert!(rows[1].is_muted_fallback);
    }

    #[test]
    fn extracts_code_comments_from_directives_and_priority_bullets_skipping_fences() {
        let md = r#"
审查结果如下：

::code-comment{title="避免持有跨 await 的 MutexGuard" body="在异步连接前先释放锁。" file="crates/cnx-mcp/src/manager.rs" start=84 end=92 priority=0}

```markdown
::code-comment{title="代码块内示例不应被解析" file="ignored.rs" start=1 priority=0}
```

- **[P1] 退格删除边界未校验 UTF-8** (`crates/cnx-desktop/src/workbench/composer.rs:120-126`) — 需按字符边界切片避免 panic。
"#;
        let comments = extract_assistant_code_comments(md);
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0].priority, Some(0));
        assert_eq!(
            format_code_comment_location(&comments[0]).as_deref(),
            Some("crates/cnx-mcp/src/manager.rs:84–92")
        );
        assert_eq!(comments[1].priority, Some(1));
        assert_eq!(
            comments[1].file.as_deref(),
            Some("crates/cnx-desktop/src/workbench/composer.rs")
        );
        assert_eq!(comments[1].start_line, Some(120));
        assert_eq!(comments[1].end_line, Some(126));
    }
}
