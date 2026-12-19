use crate::types::{Message, Role};
use std::collections::{HashMap, HashSet};
use std::sync::{OnceLock, RwLock};

pub const CLEARED_TOOL_RESULT_MARKER: &str = "[Old tool result content cleared]";
pub const FOLDED_IMAGE_MARKER: &str = "[Historical screenshot omitted to save vision tokens]";
pub const DEFAULT_KEEP_RECENT_TOOL_RESULTS: usize = 5;
pub const DEFAULT_KEEP_RECENT_IMAGE_MESSAGES: usize = 2;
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
                "browser".into(),
                "desktop".into(),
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
    pub summary_text: Option<String>,
    pub preserved_pinned: usize,
}

/// Zero-allocation predicate checking whether `messages` has more tool image attachments
/// than `keep_recent`.
pub fn needs_historical_image_pruning(messages: &[Message], keep_recent: usize) -> bool {
    let mut count = 0usize;
    for msg in messages {
        if msg.role == Role::Tool
            && msg
                .tool_result
                .as_ref()
                .is_some_and(|r| !r.images.is_empty())
        {
            count += 1;
            if count > keep_recent {
                return true;
            }
        }
    }
    false
}

/// Drops multimodal images from older tool results in `messages` beyond the most recent
/// `keep_recent` image-bearing tool messages in place, bounding LLM vision tokens.
pub fn prune_historical_tool_images_in_place(messages: &mut [Message], keep_recent: usize) {
    let image_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter_map(|(idx, msg)| {
            (msg.role == Role::Tool
                && msg
                    .tool_result
                    .as_ref()
                    .is_some_and(|r| !r.images.is_empty()))
            .then_some(idx)
        })
        .collect();

    let keep_start = image_indices.len().saturating_sub(keep_recent);
    for &idx in &image_indices[..keep_start] {
        let msg = &mut messages[idx];
        let Some(result) = msg.tool_result.as_mut() else {
            continue;
        };
        let removed_count = result.images.len();
        result.images.clear();
        let note = format!("{FOLDED_IMAGE_MARKER} ({removed_count} image(s))");
        if !result.output.contains(FOLDED_IMAGE_MARKER) {
            if !result.output.is_empty() {
                result.output.push('\n');
            }
            result.output.push_str(&note);
        }
        if !msg.content.contains(FOLDED_IMAGE_MARKER) {
            if !msg.content.is_empty() {
                msg.content.push('\n');
            }
            msg.content.push_str(&note);
        }
    }
}

/// Non-destructively clones `messages` and drops multimodal images from older
/// tool results beyond the most recent `keep_recent` image-bearing tool messages,
/// preserving canonical session history for UI replay while bounding LLM vision tokens.
pub fn prune_historical_tool_images(messages: &[Message], keep_recent: usize) -> Vec<Message> {
    let mut cloned = messages.to_vec();
    prune_historical_tool_images_in_place(&mut cloned, keep_recent);
    cloned
}

/// Folds oversized historical tool outputs in place without calling an LLM,
/// preserving pinned messages and the trailing `keep_recent_messages` turns.
/// Returns `(pruned_message_count, total_chars_freed)`.
pub fn prune_large_tool_outputs_in_place(
    messages: &mut [Message],
    keep_recent_messages: usize,
    max_tool_chars: usize,
) -> (usize, usize) {
    let min_threshold = max_tool_chars.max(200);
    let cutoff = messages.len().saturating_sub(keep_recent_messages);
    let mut pruned = 0usize;
    let mut chars_freed = 0usize;

    for msg in &mut messages[..cutoff] {
        if msg.pinned || msg.role != Role::Tool {
            continue;
        }
        let Some(result) = msg.tool_result.as_mut() else {
            continue;
        };
        let char_len = result.output.chars().count();
        if char_len <= min_threshold {
            continue;
        }
        let head_len = min_threshold / 2;
        let tail_len = min_threshold / 4;
        let omitted = char_len.saturating_sub(head_len + tail_len);
        let head_end = result
            .output
            .char_indices()
            .nth(head_len)
            .map(|(idx, _)| idx)
            .unwrap_or(result.output.len());
        let tail_start = if tail_len == 0 {
            result.output.len()
        } else {
            result
                .output
                .char_indices()
                .rev()
                .nth(tail_len - 1)
                .map(|(idx, _)| idx)
                .unwrap_or(0)
        };
        let compacted = format!(
            "{}\n... [pruned {omitted} chars locally] ...\n{}",
            &result.output[..head_end],
            &result.output[tail_start..]
        );
        let after_len = compacted.chars().count();
        chars_freed += char_len.saturating_sub(after_len);
        result.output = compacted.clone();
        if msg.content.chars().count() > min_threshold {
            msg.content = compacted;
        }
        pruned += 1;
    }

    (pruned, chars_freed)
}

/// Deterministic character-based token estimate across message text, reasoning, and tool payloads.
pub fn estimate_message_tokens(messages: &[Message]) -> usize {
    messages.iter().map(estimate_single_message_tokens).sum()
}

fn estimate_json_value_chars(val: &serde_json::Value) -> usize {
    match val {
        serde_json::Value::Null => 4,
        serde_json::Value::Bool(b) => {
            if *b {
                4
            } else {
                5
            }
        }
        serde_json::Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                8
            } else {
                12
            }
        }
        serde_json::Value::String(s) => s.chars().count() + 2,
        serde_json::Value::Array(arr) => {
            2 + arr.iter().map(estimate_json_value_chars).sum::<usize>()
                + arr.len().saturating_sub(1)
        }
        serde_json::Value::Object(map) => {
            2 + map
                .iter()
                .map(|(k, v)| k.chars().count() + 3 + estimate_json_value_chars(v))
                .sum::<usize>()
                + map.len().saturating_sub(1)
        }
    }
}

fn estimate_single_message_tokens(message: &Message) -> usize {
    let mut chars = message.content.chars().count();
    if let Some(reasoning) = &message.reasoning {
        chars += reasoning.chars().count();
    }
    if let Some(calls) = &message.tool_calls {
        for call in calls {
            chars += call.name.chars().count();
            chars += estimate_json_value_chars(&call.arguments);
        }
    }
    if let Some(result) = &message.tool_result {
        chars += result.name.chars().count();
        if result.output != message.content {
            chars += result.output.chars().count();
        }
        for image in &result.images {
            // Base64 screenshots carry substantial token cost even when text output is short.
            chars += image.data_base64.len().max(4096);
        }
    }
    if let Some(images) = &message.images {
        for image in images {
            chars += image.data_base64.len().max(4096);
        }
    }
    chars.div_ceil(4) + 4
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPricing {
    pub context_window: usize,
    pub input_per_1m: f64,
    pub output_per_1m: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextUsage {
    pub estimated_tokens: usize,
    pub context_window: usize,
    pub usage_pct: u8,
    pub estimated_cost_usd: f64,
}

static MODEL_CONTEXT_OVERRIDES: OnceLock<RwLock<HashMap<String, usize>>> = OnceLock::new();

fn context_overrides_map() -> &'static RwLock<HashMap<String, usize>> {
    MODEL_CONTEXT_OVERRIDES.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn register_model_context_windows(entries: &[(String, usize)]) {
    if let Ok(mut guard) = context_overrides_map().write() {
        for (slug, window) in entries {
            let key = slug.trim().to_ascii_lowercase();
            if !key.is_empty() && *window > 0 {
                guard.insert(key, *window);
            }
        }
    }
}

pub fn model_pricing(model_id: &str) -> ModelPricing {
    let lower = model_id.trim().to_ascii_lowercase();
    let mut pricing = if lower.contains("gpt-6") {
        ModelPricing {
            context_window: 400_000,
            input_per_1m: 1.75,
            output_per_1m: 7.00,
        }
    } else if lower.contains("gpt-5") || lower.contains("codex") {
        ModelPricing {
            context_window: 400_000,
            input_per_1m: 1.50,
            output_per_1m: 6.00,
        }
    } else if lower.contains("o3") || lower.contains("o4") {
        ModelPricing {
            context_window: 200_000,
            input_per_1m: 2.00,
            output_per_1m: 8.00,
        }
    } else if lower.contains("claude") {
        ModelPricing {
            context_window: 200_000,
            input_per_1m: 3.00,
            output_per_1m: 15.00,
        }
    } else if lower.contains("gemini") {
        ModelPricing {
            context_window: 1_000_000,
            input_per_1m: 1.25,
            output_per_1m: 5.00,
        }
    } else if lower.contains("deepseek") {
        ModelPricing {
            context_window: 128_000,
            input_per_1m: 0.27,
            output_per_1m: 1.10,
        }
    } else {
        ModelPricing {
            context_window: 128_000,
            input_per_1m: 2.50,
            output_per_1m: 10.00,
        }
    };
    if let Ok(guard) = context_overrides_map().read() {
        if let Some(&override_win) = guard.get(&lower) {
            pricing.context_window = override_win;
        }
    }
    pricing
}

pub fn estimate_context_usage(messages: &[Message], model_id: &str) -> ContextUsage {
    let pricing = model_pricing(model_id);
    let mut input_tokens = 0usize;
    let mut output_tokens = 0usize;
    for msg in messages {
        let tok = estimate_single_message_tokens(msg);
        if msg.role == Role::Assistant {
            output_tokens += tok;
        } else {
            input_tokens += tok;
        }
    }
    let estimated_tokens = input_tokens + output_tokens;
    let pct = ((estimated_tokens as f64 / pricing.context_window.max(1) as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let estimated_cost_usd = (input_tokens as f64 / 1_000_000.0) * pricing.input_per_1m
        + (output_tokens as f64 / 1_000_000.0) * pricing.output_per_1m;
    ContextUsage {
        estimated_tokens,
        context_window: pricing.context_window,
        usage_pct: pct,
        estimated_cost_usd,
    }
}

pub fn should_auto_compact_with_tokens(
    message_count: usize,
    estimated_tokens: usize,
    model_id: &str,
    threshold_pct: u8,
) -> bool {
    if message_count < 4 || threshold_pct == 0 {
        return false;
    }
    let pricing = model_pricing(model_id);
    let pct = ((estimated_tokens as f64 / pricing.context_window.max(1) as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    pct >= threshold_pct
}

pub fn should_auto_compact(messages: &[Message], model_id: &str, threshold_pct: u8) -> bool {
    if messages.len() < 4 || threshold_pct == 0 {
        return false;
    }
    let usage = estimate_context_usage(messages, model_id);
    usage.usage_pct >= threshold_pct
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
            if message.role != Role::Tool || message.pinned {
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
    let mut tokens_saved = 0usize;
    for &index in &candidate_indices[..clear_end] {
        let before_tok = estimate_single_message_tokens(&messages[index]);
        let message = &mut messages[index];
        let old_content =
            std::mem::replace(&mut message.content, CLEARED_TOOL_RESULT_MARKER.into());
        let (old_output, old_images) = message
            .tool_result
            .as_mut()
            .map(|result| {
                (
                    Some(std::mem::replace(
                        &mut result.output,
                        CLEARED_TOOL_RESULT_MARKER.into(),
                    )),
                    std::mem::take(&mut result.images),
                )
            })
            .unwrap_or((None, Vec::new()));
        let after_tok = estimate_single_message_tokens(message);
        tokens_saved += before_tok.saturating_sub(after_tok);
        backups.push((index, old_content, old_output, old_images));
    }

    let post_tokens = pre_tokens.saturating_sub(tokens_saved);
    if tokens_saved < config.min_token_savings {
        for (index, old_content, old_output, old_images) in backups {
            let message = &mut messages[index];
            message.content = old_content;
            if let Some(result) = message.tool_result.as_mut() {
                if let Some(output) = old_output {
                    result.output = output;
                }
                result.images = old_images;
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

fn align_fold_end_for_tool_pairs(
    messages: &[Message],
    leading_system: usize,
    mut fold_end: usize,
) -> usize {
    loop {
        if fold_end <= leading_system || fold_end >= messages.len() {
            break;
        }
        let mut kept_call_ids: HashSet<&str> = HashSet::new();
        for msg in &messages[fold_end..] {
            for call in msg.tool_calls.iter().flatten() {
                kept_call_ids.insert(call.id.as_str());
            }
        }
        let mut orphan_call_id: Option<&str> = None;
        for msg in &messages[fold_end..] {
            if msg.role == Role::Tool {
                if let Some(tr) = msg.tool_result.as_ref() {
                    if !kept_call_ids.contains(tr.tool_call_id.as_str()) {
                        orphan_call_id = Some(tr.tool_call_id.as_str());
                        break;
                    }
                }
            }
        }
        let Some(missing_id) = orphan_call_id else {
            break;
        };
        let owner_idx = (leading_system..fold_end).rev().find(|&idx| {
            messages[idx]
                .tool_calls
                .iter()
                .flatten()
                .any(|c| c.id == missing_id)
        });
        match owner_idx {
            Some(idx) => fold_end = idx,
            None => break,
        }
    }
    fold_end
}

fn collect_paired_pinned_messages(folded: &[Message]) -> Vec<Message> {
    if folded.is_empty() || !folded.iter().any(|m| m.pinned) {
        return Vec::new();
    }
    let mut keep: Vec<bool> = folded.iter().map(|m| m.pinned).collect();
    let mut assistant_by_call_id: HashMap<&str, usize> = HashMap::new();
    let mut tools_by_call_id: HashMap<&str, Vec<usize>> = HashMap::new();
    for (idx, msg) in folded.iter().enumerate() {
        for call in msg.tool_calls.iter().flatten() {
            assistant_by_call_id.entry(call.id.as_str()).or_insert(idx);
        }
        if msg.role == Role::Tool {
            if let Some(tr) = msg.tool_result.as_ref() {
                tools_by_call_id
                    .entry(tr.tool_call_id.as_str())
                    .or_default()
                    .push(idx);
            }
        }
    }

    loop {
        let mut changed = false;
        for idx in 0..folded.len() {
            if !keep[idx] {
                continue;
            }
            for call in folded[idx].tool_calls.iter().flatten() {
                if let Some(tool_indices) = tools_by_call_id.get(call.id.as_str()) {
                    for &t_idx in tool_indices {
                        if !keep[t_idx] {
                            keep[t_idx] = true;
                            changed = true;
                        }
                    }
                }
            }
            if folded[idx].role == Role::Tool {
                if let Some(tr) = folded[idx].tool_result.as_ref() {
                    if let Some(&asst_idx) = assistant_by_call_id.get(tr.tool_call_id.as_str()) {
                        if !keep[asst_idx] {
                            keep[asst_idx] = true;
                            changed = true;
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    let kept_asst_ids: HashSet<&str> = folded
        .iter()
        .enumerate()
        .filter(|(i, _)| keep[*i])
        .flat_map(|(_, m)| m.tool_calls.iter().flatten().map(|c| c.id.as_str()))
        .collect();
    let kept_tool_ids: HashSet<&str> = folded
        .iter()
        .enumerate()
        .filter(|(i, m)| keep[*i] && m.role == Role::Tool)
        .filter_map(|(_, m)| m.tool_result.as_ref().map(|r| r.tool_call_id.as_str()))
        .collect();

    let mut out = Vec::new();
    for (idx, msg) in folded.iter().enumerate() {
        if !keep[idx] {
            continue;
        }
        if msg.role == Role::Tool {
            let valid = msg
                .tool_result
                .as_ref()
                .is_some_and(|r| kept_asst_ids.contains(r.tool_call_id.as_str()));
            if valid {
                out.push(msg.clone());
            }
            continue;
        }
        if let Some(calls) = msg.tool_calls.as_ref() {
            let mut cloned = msg.clone();
            let filtered: Vec<crate::types::ToolCall> = calls
                .iter()
                .filter(|c| kept_tool_ids.contains(c.id.as_str()))
                .cloned()
                .collect();
            cloned.tool_calls = (!filtered.is_empty()).then_some(filtered);
            if cloned.tool_calls.is_none()
                && !msg.pinned
                && cloned.content.trim().is_empty()
                && cloned
                    .reasoning
                    .as_deref()
                    .is_none_or(|r| r.trim().is_empty())
            {
                continue;
            }
            out.push(cloned);
            continue;
        }
        out.push(msg.clone());
    }
    out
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
            summary_text: None,
            preserved_pinned: 0,
        };
    }

    // First clear verbose tool outputs from turns older than the most recent two turns.
    let mut cleared_tool_results = 0;
    let mut current_tokens = pre_tokens;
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
            current_tokens = pre_tokens.saturating_sub(report.tokens_saved);
        }
    }

    let has_instructions = options
        .instructions
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty());
    let should_fold =
        turns.len() > options.keep_recent_turns.max(1) || (has_instructions && turns.len() >= 2);

    let mut compacted_turns = 0;
    let mut summary_text = None;
    let mut preserved_pinned = 0;
    let mut cached_post_tokens = Some(current_tokens);
    if should_fold {
        let keep_turns = if turns.len() > options.keep_recent_turns.max(1) {
            options.keep_recent_turns.max(1)
        } else {
            1
        };
        let fold_count = turns.len().saturating_sub(keep_turns);
        if fold_count > 0 {
            let fold_end =
                align_fold_end_for_tool_pairs(messages, leading_system, turns[fold_count].0);
            let effective_fold_turns = turns
                .iter()
                .take_while(|(start, _)| *start < fold_end)
                .count();
            if fold_end > leading_system && effective_fold_turns > 0 {
                let pinned_in_folded =
                    collect_paired_pinned_messages(&messages[leading_system..fold_end]);
                let summary = build_compacted_summary(
                    &turns[..effective_fold_turns],
                    messages,
                    options.instructions.as_deref(),
                    options.max_summary_chars,
                );
                let summary_msg = Message::assistant(summary.clone());
                let folded_tokens: usize = messages[leading_system..fold_end]
                    .iter()
                    .map(estimate_single_message_tokens)
                    .sum();
                let pinned_tokens: usize = pinned_in_folded
                    .iter()
                    .map(estimate_single_message_tokens)
                    .sum();
                let summary_tokens = estimate_single_message_tokens(&summary_msg);
                let candidate_tokens =
                    current_tokens.saturating_sub(folded_tokens) + summary_tokens + pinned_tokens;
                // Microcompaction may already have shrunk older tool results, so a
                // summary that is larger than the cleared turns can still leave the
                // conversation smaller than it was before compaction. Compare the
                // candidate against both the intermediate and the original size.
                if candidate_tokens <= current_tokens || candidate_tokens < pre_tokens {
                    let mut candidate = Vec::with_capacity(
                        leading_system
                            + 1
                            + pinned_in_folded.len()
                            + (messages.len().saturating_sub(fold_end)),
                    );
                    candidate.extend_from_slice(&messages[..leading_system]);
                    candidate.push(summary_msg);
                    let pinned_count = pinned_in_folded.iter().filter(|m| m.pinned).count();
                    candidate.extend(pinned_in_folded);
                    candidate.extend_from_slice(&messages[fold_end..]);
                    *messages = candidate;
                    compacted_turns = effective_fold_turns;
                    summary_text = Some(summary);
                    preserved_pinned = pinned_count;
                    cached_post_tokens = Some(candidate_tokens);
                }
            }
        }
    }

    let post_tokens = cached_post_tokens.unwrap_or_else(|| estimate_message_tokens(messages));
    ManualCompactReport {
        pre_messages,
        post_messages: messages.len(),
        pre_tokens,
        post_tokens,
        compacted_turns,
        cleared_tool_results,
        summary_text,
        preserved_pinned,
    }
}

/// Attempts an LLM-powered 5-section semantic handoff compaction of folded turns,
/// preserving pinned messages and the most recent turns. Falls back automatically to
/// rule-based [`compact_conversation`] on network error, timeout, or empty summary.
/// Clamps reasoning effort down to `Low` and caps `max_tokens` (`<= 4096`) and `temperature`
/// (`<= 0.2`) so manual or automatic compaction never inherits `High`/`XHigh` thinking pauses.
pub fn build_low_latency_compaction_request(
    client: &crate::provider::LlmClient,
    model_config: &crate::types::ModelConfig,
) -> (crate::provider::LlmClient, crate::types::ModelConfig) {
    let clamped_effort = cnx_protocol::types::ReasoningEffort::Low;
    let fast_client = client.clone().with_reasoning_effort(clamped_effort);
    let mut fast_cfg = model_config.clone();
    fast_cfg.temperature = fast_cfg.temperature.min(0.2);
    fast_cfg.max_tokens = Some(fast_cfg.max_tokens.unwrap_or(4096).clamp(1024, 4096));
    (fast_client, fast_cfg)
}

pub async fn compact_conversation_with_llm(
    client: &crate::provider::LlmClient,
    model_config: &crate::types::ModelConfig,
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
        return compact_conversation(messages, options);
    }

    let has_instructions = options
        .instructions
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty());
    let should_fold =
        turns.len() > options.keep_recent_turns.max(1) || (has_instructions && turns.len() >= 2);
    if !should_fold {
        return compact_conversation(messages, options);
    }

    let keep_turns = if turns.len() > options.keep_recent_turns.max(1) {
        options.keep_recent_turns.max(1)
    } else {
        1
    };
    let raw_fold_count = turns.len().saturating_sub(keep_turns);
    if raw_fold_count == 0 {
        return compact_conversation(messages, options);
    }

    let fold_end = align_fold_end_for_tool_pairs(messages, leading_system, turns[raw_fold_count].0);
    let fold_count = turns
        .iter()
        .take_while(|(start, _)| *start < fold_end)
        .count();
    if fold_end <= leading_system || fold_count == 0 {
        return compact_conversation(messages, options);
    }
    let pinned_in_folded = collect_paired_pinned_messages(&messages[leading_system..fold_end]);

    // Build a bounded transcript excerpt of earlier turns for the summarizer model.
    let mut digest = String::new();
    const MAX_DIGEST_CHARS: usize = 24_000;
    for msg in &messages[leading_system..fold_end] {
        if digest.len() >= MAX_DIGEST_CHARS {
            break;
        }
        let role_tag = match msg.role {
            Role::User => "USER",
            Role::Assistant => "ASSISTANT",
            Role::Tool => "TOOL",
            Role::System => "SYSTEM",
        };
        let snippet = match msg.role {
            Role::Tool => {
                let name = msg
                    .tool_result
                    .as_ref()
                    .map(|r| r.name.as_str())
                    .unwrap_or("tool");
                let err_tag = msg
                    .tool_result
                    .as_ref()
                    .filter(|r| r.is_error)
                    .map(|_| " ERROR")
                    .unwrap_or("");
                format!(
                    "[{name}{err_tag}] {}",
                    truncate_chars(msg.content.trim(), 280)
                )
            }
            _ => truncate_chars(msg.content.trim(), 1200),
        };
        if !snippet.is_empty() {
            digest.push_str(&format!("\n### {role_tag}\n{snippet}\n"));
        }
    }

    let focus_clause = options
        .instructions
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("\nSpecial focus instruction from user: {s}\n"))
        .unwrap_or_default();

    let prompt = format!(
        "Summarize the following earlier conversation turns ({fold_count} turns) into a concise, \
         high-signal engineering handoff so work can continue seamlessly without losing constraints.\n\
         {focus_clause}\
         Output ONLY Markdown using these 5 headings:\n\
         ## Goal & Constraints\n\
         ## Architecture & Decisions\n\
         ## Files Modified & Verified\n\
         ## Active Errors & Open Issues\n\
         ## Next Steps\n\n\
         Keep total output under {} characters.\n\n\
         --- CONVERSATION HISTORY TO COMPACT ---\n{}",
        options.max_summary_chars.max(2000),
        digest
    );

    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let drain_task = tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let llm_req = vec![
        Message::system(
            "You are a precise coding-session compactor. Preserve exact file paths, symbol names, test statuses, errors, and user constraints.",
        ),
        Message::user(prompt),
    ];

    let (fast_client, fast_model_cfg) =
        build_low_latency_compaction_request(client, model_config);
    let llm_result = tokio::time::timeout(
        std::time::Duration::from_secs(25),
        fast_client.stream_chat(&fast_model_cfg, &llm_req, None, tx),
    )
    .await;
    drain_task.abort();

    let Ok(Ok(summary_msg)) = llm_result else {
        return compact_conversation(messages, options);
    };
    let raw_summary = summary_msg.content.trim();
    if raw_summary.len() < 40 {
        return compact_conversation(messages, options);
    }

    let directives_block = collect_preserved_user_directives(&turns[..fold_count], messages, 1_600)
        .map(|d| format!("\n\n{d}"))
        .unwrap_or_default();
    let formatted_summary = format!(
        "[Compacted history ({fold_count} earlier turns · LLM semantic summary)]\n{}{directives_block}",
        truncate_chars(raw_summary, options.max_summary_chars.max(2000))
    );
    let summary_msg = Message::assistant(formatted_summary.clone());
    let folded_tokens: usize = messages[leading_system..fold_end]
        .iter()
        .map(estimate_single_message_tokens)
        .sum();
    let pinned_tokens: usize = pinned_in_folded
        .iter()
        .map(estimate_single_message_tokens)
        .sum();
    let summary_tokens = estimate_single_message_tokens(&summary_msg);
    let candidate_tokens =
        pre_tokens.saturating_sub(folded_tokens) + summary_tokens + pinned_tokens;
    if candidate_tokens >= pre_tokens {
        return compact_conversation(messages, options);
    }

    let mut candidate = Vec::with_capacity(
        leading_system + 1 + pinned_in_folded.len() + (messages.len().saturating_sub(fold_end)),
    );
    candidate.extend_from_slice(&messages[..leading_system]);
    candidate.push(summary_msg);
    let pinned_count = pinned_in_folded.iter().filter(|m| m.pinned).count();
    candidate.extend(pinned_in_folded);
    candidate.extend_from_slice(&messages[fold_end..]);

    *messages = candidate;
    let post_tokens = candidate_tokens;
    ManualCompactReport {
        pre_messages,
        post_messages: messages.len(),
        pre_tokens,
        post_tokens,
        compacted_turns: fold_count,
        cleared_tool_results: 0,
        summary_text: Some(formatted_summary),
        preserved_pinned: pinned_count,
    }
}

/// Non-destructively compacts a clone of `messages` for LLM context submission while
/// leaving the canonical UI session history untouched.
pub fn compact_conversation_non_destructive(
    messages: &[Message],
    options: &ManualCompactOptions,
) -> (Vec<Message>, ManualCompactReport) {
    let mut cloned = messages.to_vec();
    let report = compact_conversation(&mut cloned, options);
    (cloned, report)
}

fn collect_preserved_user_directives(
    folded_turns: &[(usize, usize)],
    messages: &[Message],
    max_chars: usize,
) -> Option<String> {
    let mut items = Vec::new();
    let mut used = 0usize;
    for (turn_idx, &(start, end)) in folded_turns.iter().enumerate() {
        for msg in &messages[start..end] {
            if msg.role != Role::User {
                continue;
            }
            let trimmed = msg.content.trim();
            if trimmed.is_empty()
                || trimmed.starts_with("<environment_context>")
                || trimmed.starts_with("<ide_context")
            {
                continue;
            }
            let excerpt = single_line_excerpt(trimmed, 220);
            if excerpt.is_empty() || items.iter().any(|(_, prev)| prev == &excerpt) {
                continue;
            }
            if used + excerpt.len() > max_chars {
                break;
            }
            used += excerpt.len();
            items.push((turn_idx + 1, excerpt));
        }
        if used >= max_chars {
            break;
        }
    }
    if items.is_empty() {
        return None;
    }
    let mut out = String::from("[Preserved earlier user directives]");
    for (turn_no, text) in items {
        out.push_str(&format!("\n- [T{turn_no}] {text}"));
    }
    Some(out)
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
    if let Some(directives) =
        collect_preserved_user_directives(folded_turns, messages, max_chars / 3)
    {
        lines.push(directives);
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
                    "bash" | "exec_command" => {
                        if let Some(cmd) = crate::extract_command_display_string(&call.arguments) {
                            commands.push(single_line_excerpt(&cmd, 60));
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

        let original = messages.clone();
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
        assert!(report.cleared_tool_results > 0);

        // Reproduce the post-microcompaction size without folding. The summary is
        // larger than the cleared folded turns, so the fold above is only accepted
        // by the pre_tokens fallback, not by the intermediate-size check.
        let mut micro_only = original;
        let micro_only_report = compact_conversation(
            &mut micro_only,
            &ManualCompactOptions {
                keep_recent_turns: usize::MAX,
                instructions: None,
                max_summary_chars: 4_000,
            },
        );
        assert_eq!(micro_only_report.compacted_turns, 0);
        assert!(
            report.post_tokens > micro_only_report.post_tokens,
            "expected the accepted fold to exceed the post-microcompaction size"
        );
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

    #[test]
    fn microcompact_clears_old_browser_and_desktop_images() {
        let img = crate::ImageAttachment {
            mime_type: "image/png".into(),
            data_base64: "A".repeat(4000),
            width: Some(800),
            height: Some(600),
        };
        let mut messages = vec![
            Message::tool_result_with_images("1", "browser", "shot 1", vec![img.clone()], false),
            Message::tool_result_with_images("2", "desktop", "shot 2", vec![img], false),
        ];
        let cfg = MicrocompactConfig {
            threshold_tokens: 100,
            keep_recent_tool_results: 1,
            min_token_savings: 100,
            ..Default::default()
        };
        let report = microcompact_messages(&mut messages, &cfg);
        assert_eq!(report.reason, MicrocompactReason::Applied);
        assert!(messages[0].tool_result.as_ref().unwrap().images.is_empty());
        assert_eq!(messages[1].tool_result.as_ref().unwrap().images.len(), 1);
    }

    #[test]
    fn prune_historical_tool_images_keeps_latest_n_without_mutating_source() {
        let img = crate::ImageAttachment {
            mime_type: "image/jpeg".into(),
            data_base64: "AQID".into(),
            width: Some(1280),
            height: Some(720),
        };
        let messages = vec![
            Message::tool_result_with_images("1", "desktop", "shot 1", vec![img.clone()], false),
            Message::tool_result_with_images("2", "browser", "shot 2", vec![img.clone()], false),
            Message::tool_result_with_images("3", "desktop", "shot 3", vec![img.clone()], false),
            Message::tool_result_with_images("4", "browser", "shot 4", vec![img], false),
        ];

        let pruned = prune_historical_tool_images(&messages, 2);
        // Canonical input remains untouched
        assert_eq!(messages[0].tool_result.as_ref().unwrap().images.len(), 1);
        assert_eq!(messages[1].tool_result.as_ref().unwrap().images.len(), 1);

        // Older 2 are folded, latest 2 retain images
        assert!(pruned[0].tool_result.as_ref().unwrap().images.is_empty());
        assert!(pruned[0].content.contains(FOLDED_IMAGE_MARKER));
        assert!(pruned[1].tool_result.as_ref().unwrap().images.is_empty());
        assert!(pruned[1]
            .tool_result
            .as_ref()
            .unwrap()
            .output
            .contains(FOLDED_IMAGE_MARKER));
        assert_eq!(pruned[2].tool_result.as_ref().unwrap().images.len(), 1);
        assert_eq!(pruned[3].tool_result.as_ref().unwrap().images.len(), 1);

        let mut inplace = messages;
        prune_historical_tool_images_in_place(&mut inplace, 2);
        assert_eq!(
            serde_json::to_value(&inplace).unwrap(),
            serde_json::to_value(&pruned).unwrap()
        );
    }

    #[test]
    fn context_usage_and_auto_compact_threshold_follow_model_window() {
        let msgs = vec![
            Message::user("hello ".repeat(200)),
            Message::assistant("reply ".repeat(200)),
        ];
        let gpt5 = estimate_context_usage(&msgs, "gpt-5.3-codex");
        assert_eq!(gpt5.context_window, 400_000);
        assert!(gpt5.estimated_tokens > 0);
        assert!(gpt5.estimated_cost_usd > 0.0);

        let gemini = estimate_context_usage(&msgs, "gemini-2.5-pro");
        assert_eq!(gemini.context_window, 1_000_000);

        assert!(!should_auto_compact(&msgs, "gpt-5.3-codex", 80));
        let huge = vec![
            Message::user("a".repeat(200_000)),
            Message::assistant("b".repeat(200_000)),
            Message::user("c".repeat(120_000)),
            Message::assistant("d".repeat(120_000)),
        ];
        assert!(should_auto_compact(&huge, "gpt-4o", 80));
        assert!(should_auto_compact_with_tokens(
            huge.len(),
            estimate_message_tokens(&huge),
            "gpt-4o",
            80
        ));

        register_model_context_windows(&[("test-catalog-model-xyz".to_string(), 272_000)]);
        assert_eq!(
            model_pricing("test-catalog-model-xyz").context_window,
            272_000
        );

        let big_out = "line\n".repeat(400);
        let mut pinned_old = Message::tool_result("t0", "bash", big_out.clone(), false);
        pinned_old.pinned = true;
        let old_huge = Message::tool_result("t1", "bash", big_out.clone(), false);
        let recent_huge = Message::tool_result("t2", "bash", big_out, false);
        let mut hist = vec![pinned_old, old_huge, recent_huge];
        let (count, freed) = prune_large_tool_outputs_in_place(&mut hist, 1, 300);
        assert_eq!(count, 1);
        assert!(freed > 1000);
        assert!(hist[0].tool_result.as_ref().unwrap().output.len() > 1000);
        assert!(hist[1]
            .tool_result
            .as_ref()
            .unwrap()
            .output
            .contains("[pruned"));
        assert!(hist[2].tool_result.as_ref().unwrap().output.len() > 1000);

        let unicode_out = "前段中文🚀".repeat(50) + &"后段文字✨".repeat(50);
        let mut unicode_hist = vec![
            Message::tool_result("u1", "bash", unicode_out, false),
            Message::tool_result("u2", "bash", "keep", false),
        ];
        let (u_count, _) = prune_large_tool_outputs_in_place(&mut unicode_hist, 1, 200);
        assert_eq!(u_count, 1);
        let pruned_text = &unicode_hist[0].tool_result.as_ref().unwrap().output;
        assert!(pruned_text.starts_with("前段中文🚀"));
        assert!(pruned_text.ends_with("后段文字✨"));
    }

    #[test]
    fn estimate_json_value_chars_matches_serialized_scale_without_stringification() {
        let payload = serde_json::json!({
            "path": "/src/main.rs",
            "overwrite": true,
            "count": 42,
            "items": ["alpha", null, false, {"k": "中文字符"}]
        });
        let direct = payload.to_string().chars().count();
        let est = estimate_json_value_chars(&payload);
        assert!((est as isize - direct as isize).abs() <= 16);

        let mut msg = Message::assistant("");
        msg.tool_calls = Some(vec![crate::types::ToolCall {
            id: "call_1".into(),
            name: "write_file".into(),
            arguments: payload,
        }]);
        assert!(estimate_single_message_tokens(&msg) >= direct.div_ceil(4));
    }

    #[test]
    fn compaction_preserves_pinned_tool_call_and_result_pairs_and_boundary() {
        // 1. Pinning assistant(tool_calls) keeps its matching tool result
        let mut asst1 = tool_call_msg("tc-1", "read_file", json!({"path": "a.rs"}));
        asst1.pinned = true;
        let res1 = Message::tool_result("tc-1", "read_file", "file body", false);
        let mut msgs = vec![
            Message::user("turn 1"),
            asst1,
            res1,
            Message::user("turn 2"),
            Message::assistant("ok 2"),
            Message::user("turn 3"),
            Message::assistant("ok 3"),
        ];
        compact_conversation(
            &mut msgs,
            &ManualCompactOptions {
                keep_recent_turns: 1,
                instructions: None,
                max_summary_chars: 4000,
            },
        );
        assert!(msgs
            .iter()
            .any(|m| m.tool_calls.iter().flatten().any(|c| c.id == "tc-1")));
        assert!(msgs.iter().any(|m| m
            .tool_result
            .as_ref()
            .is_some_and(|r| r.tool_call_id == "tc-1")));

        // 2. Pinning Role::Tool result keeps its owning assistant(tool_calls)
        let asst2 = tool_call_msg("tc-2", "grep", json!({"pattern": "foo"}));
        let mut res2 = Message::tool_result("tc-2", "grep", "match", false);
        res2.pinned = true;
        let mut msgs2 = vec![
            Message::user("turn 1"),
            asst2,
            res2,
            Message::user("turn 2"),
            Message::assistant("ok 2"),
            Message::user("turn 3"),
            Message::assistant("ok 3"),
        ];
        compact_conversation(
            &mut msgs2,
            &ManualCompactOptions {
                keep_recent_turns: 1,
                instructions: None,
                max_summary_chars: 4000,
            },
        );
        assert!(msgs2
            .iter()
            .any(|m| m.tool_calls.iter().flatten().any(|c| c.id == "tc-2")));
        assert!(msgs2.iter().any(|m| m
            .tool_result
            .as_ref()
            .is_some_and(|r| r.tool_call_id == "tc-2")));

        // 3. Steer user message between assistant(tool_calls) and tool_result aligns fold_end safely
        let msgs3 = vec![
            Message::user("turn 1"),
            tool_call_msg("tc-3", "bash", json!({"command": "ls"})),
            Message::user("steer mid-tool"),
            Message::tool_result("tc-3", "bash", "src\n", false),
        ];
        let aligned = align_fold_end_for_tool_pairs(&msgs3, 0, 2);
        assert_eq!(aligned, 1);
    }

    #[test]
    fn non_destructive_compaction_preserves_early_user_directives_without_mutating_ui_history() {
        let mut original = vec![Message::system("AGENTS.md workspace instructions")];
        original.push(Message::user(
            "全局硬约束：必须保持 0 SCCs 架构图无环，且禁止破坏 Pi-Only (CNX-only) 编译模式",
        ));
        original.push(Message::assistant("收到，已记录硬约束。".repeat(40)));
        for i in 2..=5 {
            original.push(Message::user(format!("步骤 {i}：继续推进模块改造")));
            original.push(Message::assistant("已完成子任务校验 ".repeat(50)));
        }
        let orig_len = original.len();

        let (compacted, report) = compact_conversation_non_destructive(
            &original,
            &ManualCompactOptions {
                keep_recent_turns: 1,
                instructions: None,
                max_summary_chars: 4_000,
            },
        );
        assert_eq!(
            original.len(),
            orig_len,
            "canonical UI transcript must stay intact"
        );
        assert!(report.compacted_turns >= 3);
        assert_eq!(compacted[0].role, Role::System);
        assert!(compacted[1]
            .content
            .contains("[Preserved earlier user directives]"));
        assert!(compacted[1].content.contains("必须保持 0 SCCs 架构图无环"));
    }
}
