use crate::types::{Message, Role};
use std::collections::HashSet;

pub const CLEARED_TOOL_RESULT_MARKER: &str = "[Old tool result content cleared]";
pub const DEFAULT_KEEP_RECENT_TOOL_RESULTS: usize = 5;
pub const DEFAULT_KEEP_RECENT_TURNS: usize = 4;
pub const DEFAULT_AUTO_COMPACT_THRESHOLD_TOKENS: usize = 64_000;
pub const DEFAULT_MIN_TOKEN_SAVINGS: usize = 256;

#[derive(Debug, Clone)]
pub struct MicrocompactConfig {
    pub enabled: bool,
    pub threshold_tokens: usize,
    pub keep_recent_tool_results: usize,
    pub clear_error_results: bool,
    pub min_token_savings: usize,
    pub compactable_tools: Vec<String>,
}

impl Default for MicrocompactConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            threshold_tokens: DEFAULT_AUTO_COMPACT_THRESHOLD_TOKENS,
            keep_recent_tool_results: DEFAULT_KEEP_RECENT_TOOL_RESULTS,
            clear_error_results: false,
            min_token_savings: DEFAULT_MIN_TOKEN_SAVINGS,
            compactable_tools: vec![
                "read_file".into(),
                "bash".into(),
                "grep".into(),
                "find".into(),
                "edit_file".into(),
                "write_file".into(),
                "office".into(),
                "calc".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicrocompactReason {
    Disabled,
    NotTriggered,
    NoCandidates,
    NothingToClear,
    BelowMinSavings,
    Applied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrocompactReport {
    pub reason: MicrocompactReason,
    pub pre_tokens: usize,
    pub post_tokens: usize,
    pub cleared_count: usize,
    pub tokens_saved: usize,
}

#[derive(Debug, Clone)]
pub struct ManualCompactOptions {
    pub keep_recent_turns: usize,
    pub instructions: Option<String>,
    pub max_summary_chars: usize,
}

impl Default for ManualCompactOptions {
    fn default() -> Self {
        Self {
            keep_recent_turns: DEFAULT_KEEP_RECENT_TURNS,
            instructions: None,
            max_summary_chars: 4_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualCompactReport {
    pub pre_messages: usize,
    pub post_messages: usize,
    pub pre_tokens: usize,
    pub post_tokens: usize,
    pub compacted_turns: usize,
    pub cleared_tool_results: usize,
}

/// Deterministic character-based token estimate across message text, reasoning, and tool payloads.
pub fn estimate_message_tokens(messages: &[Message]) -> usize {
    messages.iter().map(estimate_single_message_tokens).sum()
}

fn estimate_single_message_tokens(message: &Message) -> usize {
    let mut chars = message.content.chars().count();
    if let Some(reasoning) = &message.reasoning {
        chars += reasoning.chars().count();
    }
    if let Some(calls) = &message.tool_calls {
        for call in calls {
            chars += call.name.chars().count();
            chars += call.arguments.to_string().chars().count();
        }
    }
    if let Some(result) = &message.tool_result {
        chars += result.name.chars().count();
        if result.output != message.content {
            chars += result.output.chars().count();
        }
    }
    chars.div_ceil(4) + 4
}

pub fn microcompact_messages(
    messages: &mut [Message],
    config: &MicrocompactConfig,
) -> MicrocompactReport {
    let pre_tokens = estimate_message_tokens(messages);
    if !config.enabled {
        return MicrocompactReport {
            reason: MicrocompactReason::Disabled,
            pre_tokens,
            post_tokens: pre_tokens,
            cleared_count: 0,
            tokens_saved: 0,
        };
    }
    if pre_tokens < config.threshold_tokens {
        return MicrocompactReport {
            reason: MicrocompactReason::NotTriggered,
            pre_tokens,
            post_tokens: pre_tokens,
            cleared_count: 0,
            tokens_saved: 0,
        };
    }

    let compactable: HashSet<&str> = config
        .compactable_tools
        .iter()
        .map(String::as_str)
        .collect();
    let candidate_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| {
            if message.role != Role::Tool {
                return None;
            }
            let result = message.tool_result.as_ref()?;
            if !compactable.contains(result.name.as_str()) {
                return None;
            }
            if result.is_error && !config.clear_error_results {
                return None;
            }
            if result.output == CLEARED_TOOL_RESULT_MARKER {
                return None;
            }
            Some(index)
        })
        .collect();

    if candidate_indices.is_empty() {
        return MicrocompactReport {
            reason: MicrocompactReason::NoCandidates,
            pre_tokens,
            post_tokens: pre_tokens,
            cleared_count: 0,
            tokens_saved: 0,
        };
    }

    let keep_count = config.keep_recent_tool_results.max(1);
    if candidate_indices.len() <= keep_count {
        return MicrocompactReport {
            reason: MicrocompactReason::NothingToClear,
            pre_tokens,
            post_tokens: pre_tokens,
            cleared_count: 0,
            tokens_saved: 0,
        };
    }

    let clear_end = candidate_indices.len() - keep_count;
    let mut backups = Vec::with_capacity(clear_end);
    for &index in &candidate_indices[..clear_end] {
        let message = &mut messages[index];
        let old_content =
            std::mem::replace(&mut message.content, CLEARED_TOOL_RESULT_MARKER.into());
        let old_output = message
            .tool_result
            .as_mut()
            .map(|result| std::mem::replace(&mut result.output, CLEARED_TOOL_RESULT_MARKER.into()));
        backups.push((index, old_content, old_output));
    }

    let post_tokens = estimate_message_tokens(messages);
    let tokens_saved = pre_tokens.saturating_sub(post_tokens);
    if tokens_saved < config.min_token_savings {
        for (index, old_content, old_output) in backups {
            let message = &mut messages[index];
            message.content = old_content;
            if let (Some(result), Some(output)) = (message.tool_result.as_mut(), old_output) {
                result.output = output;
            }
        }
        return MicrocompactReport {
            reason: MicrocompactReason::BelowMinSavings,
            pre_tokens,
            post_tokens: pre_tokens,
            cleared_count: 0,
            tokens_saved: 0,
        };
    }

    MicrocompactReport {
        reason: MicrocompactReason::Applied,
        pre_tokens,
        post_tokens,
        cleared_count: clear_end,
        tokens_saved,
    }
}

/// Group non-system messages into user-initiated turns without splitting tool call/result pairs.
fn split_turn_ranges(messages: &[Message], start: usize) -> Vec<(usize, usize)> {
    if start >= messages.len() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut turn_start = start;
    for (index, message) in messages.iter().enumerate().skip(start + 1) {
        if message.role == Role::User {
            ranges.push((turn_start, index));
            turn_start = index;
        }
    }
    ranges.push((turn_start, messages.len()));
    ranges
}

pub fn compact_conversation(
    messages: &mut Vec<Message>,
    options: &ManualCompactOptions,
) -> ManualCompactReport {
    let pre_messages = messages.len();
    let pre_tokens = estimate_message_tokens(messages);
    let leading_system = messages
        .iter()
        .take_while(|message| message.role == Role::System)
        .count();
    let turns = split_turn_ranges(messages, leading_system);
    if turns.is_empty() {
        return ManualCompactReport {
            pre_messages,
            post_messages: pre_messages,
            pre_tokens,
            post_tokens: pre_tokens,
            compacted_turns: 0,
            cleared_tool_results: 0,
        };
    }

    // First clear verbose tool outputs from turns older than the most recent two turns.
    let mut cleared_tool_results = 0;
    if turns.len() > 2 {
        let older_end = turns[turns.len() - 2].0;
        let recent_tool_count = messages[older_end..]
            .iter()
            .filter(|message| message.role == Role::Tool)
            .count();
        let micro_cfg = MicrocompactConfig {
            threshold_tokens: 1,
            min_token_savings: 1,
            keep_recent_tool_results: recent_tool_count.max(1),
            ..MicrocompactConfig::default()
        };
        let report = microcompact_messages(&mut messages[leading_system..], &micro_cfg);
        if report.reason == MicrocompactReason::Applied {
            cleared_tool_results = report.cleared_count;
        }
    }

    let has_instructions = options
        .instructions
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty());
    let should_fold =
        turns.len() > options.keep_recent_turns.max(1) || (has_instructions && turns.len() >= 2);

    let mut compacted_turns = 0;
    if should_fold {
        let keep_turns = if turns.len() > options.keep_recent_turns.max(1) {
            options.keep_recent_turns.max(1)
        } else {
            1
        };
        let fold_count = turns.len().saturating_sub(keep_turns);
        if fold_count > 0 {
            let fold_end = turns[fold_count].0;
            let summary = build_compacted_summary(
                &turns[..fold_count],
                messages,
                options.instructions.as_deref(),
                options.max_summary_chars,
            );
            let mut candidate =
                Vec::with_capacity(leading_system + 1 + (messages.len().saturating_sub(fold_end)));
            candidate.extend_from_slice(&messages[..leading_system]);
            candidate.push(Message::assistant(summary));
            candidate.extend_from_slice(&messages[fold_end..]);

            let current_tokens = estimate_message_tokens(messages);
            let candidate_tokens = estimate_message_tokens(&candidate);
            if candidate_tokens <= current_tokens {
                *messages = candidate;
                compacted_turns = fold_count;
            }
        }
    }

    let post_tokens = estimate_message_tokens(messages);
    ManualCompactReport {
        pre_messages,
        post_messages: messages.len(),
        pre_tokens,
        post_tokens,
        compacted_turns,
        cleared_tool_results,
    }
}

fn build_compacted_summary(
    folded_turns: &[(usize, usize)],
    messages: &[Message],
    instructions: Option<&str>,
    max_chars: usize,
) -> String {
    let mut lines = vec![format!(
        "[Compacted history: {} earlier turns]",
        folded_turns.len()
    )];
    if let Some(focus) = instructions.map(str::trim).filter(|text| !text.is_empty()) {
        lines.push(format!("Focus: {}", truncate_chars(focus, 200)));
    }

    for (turn_idx, &(start, end)) in folded_turns.iter().enumerate() {
        let slice = &messages[start..end];
        let user_prompt = slice
            .iter()
            .find(|message| message.role == Role::User)
            .map(|message| single_line_excerpt(&message.content, 140))
            .unwrap_or_else(|| "(context)".into());

        let mut edited_files = Vec::new();
        let mut commands = Vec::new();
        let ok_ids: HashSet<&str> = slice
            .iter()
            .filter_map(|message| {
                message
                    .tool_result
                    .as_ref()
                    .filter(|result| !result.is_error)
                    .map(|result| result.tool_call_id.as_str())
            })
            .collect();

        for message in slice {
            for call in message.tool_calls.iter().flatten() {
                if !ok_ids.contains(call.id.as_str()) {
                    continue;
                }
                match call.name.as_str() {
                    "write_file" | "edit_file" => {
                        if let Some(path) = call.arguments.get("path").and_then(|v| v.as_str()) {
                            if !edited_files.iter().any(|existing| existing == path) {
                                edited_files.push(path.to_string());
                            }
                        }
                    }
                    "bash" => {
                        if let Some(cmd) = call.arguments.get("command").and_then(|v| v.as_str()) {
                            commands.push(single_line_excerpt(cmd, 60));
                        }
                    }
                    _ => {}
                }
            }
        }

        let outcome = slice
            .iter()
            .rev()
            .find(|message| message.role == Role::Assistant && !message.content.trim().is_empty())
            .map(|message| single_line_excerpt(&message.content, 160));

        let mut bullet = format!("- Turn {}: {}", turn_idx + 1, user_prompt);
        if !edited_files.is_empty() {
            bullet.push_str(&format!(" | files: {}", edited_files.join(", ")));
        }
        if !commands.is_empty() {
            bullet.push_str(&format!(" | cmds: {}", commands.join("; ")));
        }
        if let Some(outcome) = outcome {
            bullet.push_str(&format!(" => {outcome}"));
        }
        lines.push(bullet);
    }

    truncate_chars(&lines.join("\n"), max_chars.max(200))
}

fn single_line_excerpt(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, max_chars)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ToolCall;
    use serde_json::json;

    fn tool_call_msg(id: &str, name: &str, args: serde_json::Value) -> Message {
        let mut msg = Message::assistant("");
        msg.tool_calls = Some(vec![ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: args,
        }]);
        msg
    }

    #[test]
    fn microcompact_clears_only_older_non_error_compactable_results() {
        let big = "x".repeat(2_000);
        let mut messages = vec![
            Message::user("inspect"),
            tool_call_msg("1", "read_file", json!({"path": "a.rs"})),
            Message::tool_result("1", "read_file", big.clone(), false),
            tool_call_msg("2", "bash", json!({"command": "bad"})),
            Message::tool_result("2", "bash", big.clone(), true),
            tool_call_msg("3", "grep", json!({"pattern": "foo"})),
            Message::tool_result("3", "grep", big.clone(), false),
            tool_call_msg("4", "find", json!({"pattern": "*"})),
            Message::tool_result("4", "find", big, false),
        ];

        let cfg = MicrocompactConfig {
            threshold_tokens: 100,
            keep_recent_tool_results: 2,
            min_token_savings: 100,
            ..Default::default()
        };
        let report = microcompact_messages(&mut messages, &cfg);
        assert_eq!(report.reason, MicrocompactReason::Applied);
        assert_eq!(report.cleared_count, 1);
        assert!(report.tokens_saved > 100);
        assert_eq!(messages[2].content, CLEARED_TOOL_RESULT_MARKER);
        assert_eq!(
            messages[2].tool_result.as_ref().unwrap().output,
            CLEARED_TOOL_RESULT_MARKER
        );
        // Error result was preserved, and the two newest compactable results were kept.
        assert_ne!(messages[4].content, CLEARED_TOOL_RESULT_MARKER);
        assert_ne!(messages[6].content, CLEARED_TOOL_RESULT_MARKER);
        assert_ne!(messages[8].content, CLEARED_TOOL_RESULT_MARKER);

        // Second pass is a no-op (NothingToClear).
        let second = microcompact_messages(&mut messages, &cfg);
        assert_eq!(second.reason, MicrocompactReason::NothingToClear);
    }

    #[test]
    fn microcompact_rolls_back_when_savings_below_threshold() {
        let mut messages = vec![
            Message::tool_result("1", "read_file", "short", false),
            Message::tool_result("2", "read_file", "recent", false),
        ];
        let cfg = MicrocompactConfig {
            threshold_tokens: 1,
            keep_recent_tool_results: 1,
            min_token_savings: 500,
            ..Default::default()
        };
        let report = microcompact_messages(&mut messages, &cfg);
        assert_eq!(report.reason, MicrocompactReason::BelowMinSavings);
        assert_eq!(messages[0].content, "short");
    }

    #[test]
    fn manual_compaction_folds_older_turns_and_preserves_system_and_recent_turns() {
        let mut messages = vec![Message::system("system prompt")];
        for i in 1..=6 {
            let prompt = format!(
                "Turn {i}: refactor module {i} with detailed context {}",
                "detail ".repeat(30)
            );
            messages.push(Message::user(prompt));
            messages.push(tool_call_msg(
                &format!("call-{i}"),
                "edit_file",
                json!({"path": format!("src/mod_{i}.rs")}),
            ));
            messages.push(Message::tool_result(
                format!("call-{i}"),
                "edit_file",
                "ok ".repeat(120),
                false,
            ));
            messages.push(Message::assistant(format!(
                "Completed module {i} changes and verified behavior {}",
                "ok ".repeat(30)
            )));
        }

        let report = compact_conversation(
            &mut messages,
            &ManualCompactOptions {
                keep_recent_turns: 2,
                instructions: Some("preserve edited paths".into()),
                max_summary_chars: 4_000,
            },
        );
        assert_eq!(report.compacted_turns, 4);
        assert!(report.post_tokens < report.pre_tokens);
        assert_eq!(messages[0].role, Role::System);
        assert_eq!(messages[1].role, Role::Assistant);
        assert!(messages[1]
            .content
            .contains("[Compacted history: 4 earlier turns]"));
        assert!(messages[1].content.contains("Focus: preserve edited paths"));
        assert!(messages[1].content.contains("src/mod_1.rs"));
        assert!(messages[1].content.contains("src/mod_4.rs"));
        // Remaining 2 recent turns keep intact user + tool call + tool result + assistant messages.
        assert_eq!(messages[2].role, Role::User);
        assert!(messages[2].content.starts_with("Turn 5:"));
    }

    #[test]
    fn manual_compaction_is_noop_on_short_or_empty_history() {
        let mut empty: Vec<Message> = Vec::new();
        let report = compact_conversation(&mut empty, &ManualCompactOptions::default());
        assert_eq!(report.compacted_turns, 0);
        assert!(empty.is_empty());

        let mut short = vec![Message::user("hi"), Message::assistant("hello")];
        let before = short.clone();
        let report = compact_conversation(&mut short, &ManualCompactOptions::default());
        assert_eq!(report.compacted_turns, 0);
        assert_eq!(short.len(), before.len());
        assert_eq!(short[0].content, "hi");
    }
}
