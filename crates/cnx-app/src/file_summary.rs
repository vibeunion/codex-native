use crate::task_state::{FileChangeItem, TaskState, TurnFileChanges};
use cnx_runtime::{Message, Role};
use std::collections::{BTreeMap, HashMap};

pub struct TurnSummary {
    pub turn_id: String,
    pub changes: TurnFileChanges,
}

pub fn disclosure_key(session: &str, turn: &str) -> String {
    format!(
        "file-summary:{}:{session}{}:{turn}",
        session.len(),
        turn.len()
    )
}

/// Summaries belong to the user turn, after its final visible message. A tool
/// request is not a write receipt; successful local tools establish only paths,
/// since their results do not report a before/after diff.
pub fn by_row(messages: &[&Message], state: Option<&TaskState>) -> HashMap<usize, TurnSummary> {
    let mut summaries = HashMap::new();
    let mut start = 0;
    while start < messages.len() {
        if messages[start].role != Role::User {
            start += 1;
            continue;
        }
        let end = messages[start + 1..]
            .iter()
            .position(|message| message.role == Role::User)
            .map_or(messages.len(), |offset| start + 1 + offset);
        let turn = &messages[start..end];
        let results: HashMap<_, _> = turn
            .iter()
            .enumerate()
            .filter_map(|(index, message)| {
                message
                    .tool_result
                    .as_ref()
                    .map(|result| (result.tool_call_id.as_str(), (index, result)))
            })
            .collect();
        let mut files = BTreeMap::new();
        for (index, message) in turn.iter().enumerate() {
            for call in message.tool_calls.iter().flatten() {
                if !matches!(call.name.as_str(), "write_file" | "edit_file") {
                    continue;
                }
                let Some(path) = call
                    .arguments
                    .get("path")
                    .and_then(|p| p.as_str())
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                else {
                    continue;
                };
                let Some((result_index, result)) = results.get(call.id.as_str()) else {
                    continue;
                };
                if *result_index <= index || result.is_error || result.name != call.name {
                    continue;
                }
                files
                    .entry(path.to_owned())
                    .or_insert_with(|| FileChangeItem {
                        path: path.to_owned(),
                        additions: None,
                        deletions: None,
                    });
            }
        }
        // Enrich only receipt-confirmed paths with persisted observations.
        // Old snapshots cannot turn a failed request into a successful write.
        if let Some(state) = state {
            for message in turn {
                if let Some(changes) = state.get_file_changes(&message.id) {
                    for item in &changes.items {
                        if let Some(file) = files.get_mut(&item.path) {
                            *file = item.clone();
                        }
                    }
                }
            }
        }
        if !files.is_empty() {
            summaries.insert(
                end - 1,
                TurnSummary {
                    turn_id: messages[start].id.clone(),
                    changes: TurnFileChanges {
                        items: files.into_values().collect(),
                    },
                },
            );
        }
        start = end;
    }
    summaries
}

/// Aggregates all receipt-confirmed file modifications across a session,
/// ordered by touch frequency descending then path ascending.
pub fn collect_session_touched_files(
    messages: &[&Message],
    state: Option<&TaskState>,
) -> Vec<(String, usize)> {
    let per_turn = by_row(messages, state);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for summary in per_turn.into_values() {
        for item in summary.changes.items {
            *counts.entry(item.path).or_default() += 1;
        }
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Returns the receipt-confirmed file paths modified in a specific user turn.
pub fn collect_turn_touched_files(
    messages: &[&Message],
    state: Option<&TaskState>,
    turn_id: &str,
) -> Vec<String> {
    let Some(start) = messages.iter().position(|m| m.id == turn_id) else {
        return Vec::new();
    };
    if messages[start].role != Role::User {
        return Vec::new();
    }
    let end = messages[start + 1..]
        .iter()
        .position(|message| message.role == Role::User)
        .map_or(messages.len(), |offset| start + 1 + offset);
    let turn = &messages[start..end];
    let mut turn_paths = collect_turn_paths(turn, state);
    turn_paths.sort();
    turn_paths
}

fn collect_turn_paths(turn: &[&Message], state: Option<&TaskState>) -> Vec<String> {
    use std::collections::BTreeSet;
    let results: HashMap<_, _> = turn
        .iter()
        .enumerate()
        .filter_map(|(index, message)| {
            message
                .tool_result
                .as_ref()
                .map(|result| (result.tool_call_id.as_str(), (index, result)))
        })
        .collect();
    let mut turn_paths: BTreeSet<String> = BTreeSet::new();
    for (index, message) in turn.iter().enumerate() {
        for call in message.tool_calls.iter().flatten() {
            let Some((result_index, result)) = results.get(call.id.as_str()) else {
                continue;
            };
            if *result_index <= index || result.is_error || result.name != call.name {
                continue;
            }
            match call.name.as_str() {
                "write_file" | "edit_file" | "file_change" => {
                    if let Some(p) = call
                        .arguments
                        .get("path")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        turn_paths.insert(p.to_owned());
                    }
                }
                "apply_patch" => {
                    if let Some(patch_raw) = call
                        .arguments
                        .get("patch")
                        .or_else(|| call.arguments.get("input"))
                        .and_then(|v| v.as_str())
                    {
                        for line in patch_raw.lines() {
                            for prefix in [
                                "*** Update File: ",
                                "*** Add File: ",
                                "*** Delete File: ",
                                "+++ b/",
                            ] {
                                if let Some(p) = line.strip_prefix(prefix).map(str::trim) {
                                    if !p.is_empty() && p != "/dev/null" {
                                        turn_paths.insert(p.to_owned());
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(st) = state {
        for message in turn {
            if let Some(changes) = st.get_file_changes(&message.id) {
                for item in &changes.items {
                    if !item.path.trim().is_empty() {
                        turn_paths.insert(item.path.trim().to_owned());
                    }
                }
            }
        }
    }
    turn_paths.into_iter().collect()
}

/// Returns the receipt-confirmed file paths modified in the latest turn that produced file edits
/// (covering `write_file`, `edit_file`, `apply_patch` patch headers, `file_change`, and `TaskState`).
pub fn collect_latest_turn_touched_files(
    messages: &[&Message],
    state: Option<&TaskState>,
) -> Vec<String> {
    let mut latest: Vec<String> = Vec::new();
    let mut start = 0;
    while start < messages.len() {
        if messages[start].role != Role::User {
            start += 1;
            continue;
        }
        let end = messages[start + 1..]
            .iter()
            .position(|message| message.role == Role::User)
            .map_or(messages.len(), |offset| start + 1 + offset);
        let turn_paths = collect_turn_paths(&messages[start..end], state);
        if !turn_paths.is_empty() {
            latest = turn_paths;
        }
        start = end;
    }
    latest
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_runtime::ToolCall;
    use serde_json::json;

    fn call(id: &str, name: &str, path: &str) -> Message {
        let mut message = Message::assistant("");
        message.tool_calls = Some(vec![ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: json!({
                "path": path,
                "content": "Not evidence of additions",
                "target_content": "old",
                "replacement_content": "new",
            }),
        }]);
        message
    }

    fn summarize(messages: &[Message]) -> HashMap<usize, TurnSummary> {
        by_row(&messages.iter().collect::<Vec<_>>(), None)
    }

    #[test]
    fn calls_without_successful_matching_results_have_no_summary() {
        for messages in [
            vec![Message::user("edit"), call("a", "edit_file", "a.rs")],
            vec![
                Message::user("edit"),
                call("a", "edit_file", "a.rs"),
                Message::tool_result("a", "edit_file", "failed", true),
            ],
            vec![
                Message::user("edit"),
                call("a", "edit_file", "a.rs"),
                Message::tool_result("other", "edit_file", "ok", false),
            ],
            vec![
                Message::user("edit"),
                call("a", "edit_file", "a.rs"),
                Message::tool_result("a", "read_file", "ok", false),
            ],
            vec![
                Message::user("edit"),
                Message::tool_result("a", "edit_file", "ok", false),
                call("a", "edit_file", "a.rs"),
            ],
            vec![
                Message::user("patch"),
                call("a", "apply_patch", "a.rs"),
                Message::tool_result("a", "apply_patch", "ok", false),
            ],
        ] {
            assert!(summarize(&messages).is_empty());
        }
    }

    #[test]
    fn successful_writes_are_deduplicated_at_the_turn_tail_without_guessed_counts() {
        let user = Message::user("update");
        let id = user.id.clone();
        let messages = [
            user,
            call("a", "write_file", "a.rs"),
            Message::tool_result("a", "write_file", "ok", false),
            call("b", "edit_file", "a.rs"),
            Message::tool_result("b", "edit_file", "ok", false),
            call("c", "edit_file", "b.rs"),
            Message::tool_result("c", "edit_file", "ok", false),
            Message::assistant("Done"),
        ];
        let summaries = summarize(&messages);
        assert_eq!(summaries.len(), 1);
        let summary = &summaries[&7];
        assert_eq!(summary.turn_id, id);
        assert_eq!(summary.changes.files_count(), 2);
        assert_eq!(summary.changes.items[0].path, "a.rs");
        assert_eq!(summary.changes.total_additions(), None);
        assert_eq!(summary.changes.total_deletions(), None);
    }

    #[test]
    fn results_cannot_confirm_calls_from_another_turn() {
        let messages = vec![
            Message::user("first"),
            call("a", "write_file", "a.rs"),
            Message::user("second"),
            Message::tool_result("a", "write_file", "ok", false),
        ];
        assert!(summarize(&messages).is_empty());
    }

    #[test]
    fn explicit_observations_override_unknown_counts_and_preserve_legacy_numbers() {
        let messages = [
            Message::user("update"),
            call("a", "edit_file", "a.rs"),
            Message::tool_result("a", "edit_file", "ok", false),
            Message::assistant("Done"),
        ];
        let mut state = TaskState::default();
        state.file_changes.insert(
            messages[0].id.clone(),
            serde_json::from_value(json!({
                "items": [{ "path": "a.rs", "additions": 2, "deletions": 1 }]
            }))
            .unwrap(),
        );
        let summaries = by_row(&messages.iter().collect::<Vec<_>>(), Some(&state));
        assert_eq!(summaries[&3].changes.total_additions(), Some(2));
        assert_eq!(summaries[&3].changes.total_deletions(), Some(1));
    }

    #[test]
    fn observations_cannot_create_a_summary_without_a_tool_receipt() {
        let messages = vec![
            Message::user("failed update"),
            call("a", "write_file", "unrelated.rs"),
            Message::tool_result("a", "write_file", "failed", true),
            Message::assistant("failed"),
        ];
        let mut state = TaskState::default();
        for message in &messages {
            state.file_changes.insert(
                message.id.clone(),
                serde_json::from_value(json!({
                    "items": [{ "path": "unrelated.rs", "additions": 9, "deletions": 8 }]
                }))
                .unwrap(),
            );
        }
        assert!(by_row(&messages.iter().collect::<Vec<_>>(), Some(&state)).is_empty());
    }

    #[test]
    fn disclosure_is_scoped_to_session_and_unambiguous_turn_identity() {
        assert_ne!(
            disclosure_key("chat-a", "same"),
            disclosure_key("chat-b", "same")
        );
        assert_ne!(disclosure_key("a:1", "b"), disclosure_key("a", "1:b"));
    }

    #[test]
    fn collect_session_touched_files_aggregates_and_sorts_by_frequency() {
        let messages = vec![
            Message::user("t1"),
            call("1", "edit_file", "src/lib.rs"),
            Message::tool_result("1", "edit_file", "ok", false),
            call("2", "write_file", "src/main.rs"),
            Message::tool_result("2", "write_file", "ok", false),
            Message::assistant("done1"),
            Message::user("t2"),
            call("3", "edit_file", "src/lib.rs"),
            Message::tool_result("3", "edit_file", "ok", false),
            Message::assistant("done2"),
        ];
        let refs: Vec<&Message> = messages.iter().collect();
        let rollup = collect_session_touched_files(&refs, None);
        assert_eq!(
            rollup,
            vec![
                ("src/lib.rs".to_string(), 2),
                ("src/main.rs".to_string(), 1),
            ]
        );
    }

    #[test]
    fn collect_latest_turn_touched_files_scopes_to_latest_turn_and_parses_apply_patch() {
        let mut patch_msg = Message::assistant("");
        patch_msg.tool_calls = Some(vec![ToolCall {
            id: "p1".into(),
            name: "apply_patch".into(),
            arguments: json!({
                "patch": "*** Begin Patch\n*** Update File: src/new_ui.rs\n@@\n-old\n+new\n*** End Patch"
            }),
        }]);
        let messages = [
            Message::user("turn 1"),
            call("1", "write_file", "src/old.rs"),
            Message::tool_result("1", "write_file", "ok", false),
            Message::assistant("done 1"),
            Message::user("turn 2"),
            patch_msg,
            Message::tool_result("p1", "apply_patch", "Applied patch", false),
            Message::assistant("done 2"),
        ];
        let refs: Vec<&Message> = messages.iter().collect();
        assert_eq!(
            collect_latest_turn_touched_files(&refs, None),
            vec!["src/new_ui.rs".to_string()]
        );
    }
}
