use anyhow::{Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
};

use cnx_protocol::{
    session::{extract_codex_content_text, Session},
    types::{EngineKind, Message, SessionSource, ToolCall},
};

use super::paths::{normalize_project_key, open_sqlite_readonly, table_exists};
use super::{
    CodexBatchImportResult, CodexDiscovery, CodexImportOptions, DiscoveredCodexThread,
    ImportedCodexSession,
};

pub fn load_codex_session(
    discovery: &CodexDiscovery,
    thread: &DiscoveredCodexThread,
    keep_raw_events: bool,
) -> Result<Session> {
    let history_conn = discovery
        .history_db_path
        .as_deref()
        .and_then(|path| open_sqlite_readonly(path).ok());
    load_codex_session_with_conn(history_conn.as_ref(), thread, keep_raw_events)
}

fn apply_codex_thread_metadata(session: &mut Session, thread: &DiscoveredCodexThread) {
    let cwd_str = thread.cwd.to_string_lossy();
    if !cwd_str.trim().is_empty() {
        session.cwd = Some(cwd_str.into_owned());
    }
    if let Some(ref branch) = thread.git_branch {
        session.git_branch = Some(branch.clone());
    }
    if let Some(ref model) = thread.model {
        session.model = Some(model.clone());
    }
    if let Some(ref provider) = thread.model_provider {
        session.model_provider = Some(provider.clone());
    }
    if let Some(ref pid) = thread.project_id {
        session.codex_project_id = Some(pid.clone());
    }
    if thread.created_at_ms > 0 {
        session.created_at = thread.created_at_ms;
    }
    if thread.updated_at_ms > 0 {
        session.updated_at = thread.updated_at_ms;
    }
}

fn load_codex_session_with_conn(
    history_conn: Option<&Connection>,
    thread: &DiscoveredCodexThread,
    keep_raw_events: bool,
) -> Result<Session> {
    let mut session = Session::new(thread.id.clone(), thread.title.clone());
    session.engine = EngineKind::CodexCompatible;
    session.source = SessionSource::CodexDesktop;
    session.codex_thread_id = Some(thread.id.clone());

    if let Some(conn) = history_conn {
        if table_exists(conn, "thread_items") {
            let mut stmt = conn.prepare(
                "SELECT item_type, item_json, created_at_ms
                 FROM thread_items
                 WHERE thread_id = ?1
                 ORDER BY rollout_ordinal ASC",
            )?;
            let rows = stmt.query_map([&thread.id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2).unwrap_or(0),
                ))
            })?;
            for row in rows {
                let (item_type, item_json, created_at_ms) = row?;
                if let Ok(val) = serde_json::from_str::<Value>(&item_json) {
                    append_thread_item_messages(
                        &mut session.messages,
                        &item_type,
                        &val,
                        created_at_ms,
                    );
                }
            }
        }
    }

    if session.messages.is_empty() {
        if let Some(ref rollout_path) = thread.rollout_path {
            if rollout_path.is_file() {
                let raw = fs::read_to_string(rollout_path).with_context(|| {
                    format!("Failed to read rollout file {}", rollout_path.display())
                })?;
                let mut parsed = Session::import_codex_json_with_options(&raw, keep_raw_events)?;
                parsed.id = thread.id.clone();
                parsed.codex_thread_id = Some(thread.id.clone());
                if !thread.title.trim().is_empty() && thread.title != "Imported Codex session" {
                    parsed.title = thread.title.clone();
                }
                apply_codex_thread_metadata(&mut parsed, thread);
                return Ok(parsed);
            }
        }
    }

    apply_codex_thread_metadata(&mut session, thread);
    Ok(session)
}

fn append_thread_item_messages(
    messages: &mut Vec<Message>,
    item_type: &str,
    val: &Value,
    created_at_ms: i64,
) {
    let apply_ts = |mut msg: Message| -> Message {
        if created_at_ms > 0 {
            msg.timestamp = created_at_ms;
        }
        msg
    };
    let item_id = val
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("item-{created_at_ms}"));

    match item_type {
        "userMessage" => {
            let text = extract_codex_content_text(val.get("content"));
            if !text.trim().is_empty() {
                messages.push(apply_ts(Message::user(text)));
            }
        }
        "agentMessage" => {
            let text = val.get("text").and_then(Value::as_str).unwrap_or_default();
            if !text.trim().is_empty() {
                messages.push(apply_ts(Message::assistant(text)));
            }
        }
        "reasoning" => {
            let mut text = extract_codex_content_text(val.get("summary"));
            if text.trim().is_empty() {
                text = extract_codex_content_text(val.get("content"));
            }
            if !text.trim().is_empty() {
                let mut msg = Message::assistant("");
                msg.reasoning = Some(text);
                messages.push(apply_ts(msg));
            }
        }
        "commandExecution" => {
            let command = val
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let cwd = val.get("cwd").and_then(Value::as_str).unwrap_or_default();
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: "bash".into(),
                arguments: json!({ "command": command, "cwd": cwd }),
            }]);
            messages.push(apply_ts(call_msg));

            let output = val
                .get("aggregatedOutput")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let exit_code = val.get("exitCode").and_then(Value::as_i64);
            let status = val
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let is_error = exit_code.is_some_and(|code| code != 0) || status == "failed";
            messages.push(apply_ts(Message::tool_result(
                item_id, "bash", output, is_error,
            )));
        }
        "fileChange" => {
            let changes = val.get("changes").and_then(Value::as_array);
            let paths: Vec<String> = changes
                .into_iter()
                .flatten()
                .filter_map(|c| c.get("path").and_then(Value::as_str).map(str::to_string))
                .collect();
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: "apply_patch".into(),
                arguments: json!({ "files": paths }),
            }]);
            messages.push(apply_ts(call_msg));

            let summary = changes
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    let path = c.get("path").and_then(Value::as_str)?;
                    let diff = c.get("diff").and_then(Value::as_str).unwrap_or_default();
                    if diff.is_empty() {
                        Some(path.to_string())
                    } else {
                        Some(format!("{path}\n{diff}"))
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            let status = val
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            messages.push(apply_ts(Message::tool_result(
                item_id,
                "apply_patch",
                summary,
                status == "failed",
            )));
        }
        "webSearch" => {
            let query = val
                .get("query")
                .or_else(|| val.get("action").and_then(|a| a.get("query")))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: "web_search".into(),
                arguments: json!({ "query": query }),
            }]);
            messages.push(apply_ts(call_msg));
            if let Some(results) = val.get("results").filter(|r| !r.is_null()) {
                let output = serde_json::to_string_pretty(results).unwrap_or_default();
                messages.push(apply_ts(Message::tool_result(
                    item_id,
                    "web_search",
                    output,
                    false,
                )));
            }
        }
        "mcpToolCall" => {
            let server = val.get("server").and_then(Value::as_str).unwrap_or("mcp");
            let tool = val.get("tool").and_then(Value::as_str).unwrap_or("call");
            let name = format!("{server}:{tool}");
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: name.clone(),
                arguments: val.get("arguments").cloned().unwrap_or_else(|| json!({})),
            }]);
            messages.push(apply_ts(call_msg));

            let has_error = val.get("error").is_some_and(|e| !e.is_null())
                || val.get("status").and_then(Value::as_str) == Some("failed");
            let output = if let Some(err) = val.get("error").filter(|e| !e.is_null()) {
                err.to_string()
            } else {
                extract_codex_content_text(val.get("result").and_then(|r| r.get("content")))
            };
            messages.push(apply_ts(Message::tool_result(
                item_id, name, output, has_error,
            )));
        }
        "dynamicToolCall" => {
            let ns = val
                .get("namespace")
                .and_then(Value::as_str)
                .unwrap_or("tool");
            let tool = val.get("tool").and_then(Value::as_str).unwrap_or("call");
            let name = format!("{ns}:{tool}");
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: name.clone(),
                arguments: val.get("arguments").cloned().unwrap_or_else(|| json!({})),
            }]);
            messages.push(apply_ts(call_msg));

            let output = extract_codex_content_text(val.get("contentItems"));
            let is_error = val.get("success").and_then(Value::as_bool) == Some(false)
                || val.get("status").and_then(Value::as_str) == Some("failed");
            messages.push(apply_ts(Message::tool_result(
                item_id, name, output, is_error,
            )));
        }
        "collabAgentToolCall" => {
            let tool = val
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or("subagent");
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: tool.to_string(),
                arguments: json!({
                    "prompt": val.get("prompt").cloned().unwrap_or(Value::Null),
                    "receivers": val.get("receiverThreadIds").cloned().unwrap_or_else(|| json!([])),
                }),
            }]);
            messages.push(apply_ts(call_msg));

            let status = val
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            messages.push(apply_ts(Message::tool_result(
                item_id,
                tool,
                status,
                status == "failed",
            )));
        }
        "imageView" => {
            let path = val.get("path").and_then(Value::as_str).unwrap_or_default();
            let mut call_msg = Message::assistant("");
            call_msg.tool_calls = Some(vec![ToolCall {
                id: item_id.clone(),
                name: "view_image".into(),
                arguments: json!({ "path": path }),
            }]);
            messages.push(apply_ts(call_msg));
            messages.push(apply_ts(Message::tool_result(
                item_id,
                "view_image",
                path,
                false,
            )));
        }
        _ => {}
    }
}

pub fn load_codex_batch(
    discovery: &CodexDiscovery,
    selected_roots: &HashSet<PathBuf>,
    options: &CodexImportOptions,
) -> CodexBatchImportResult {
    let mut result = CodexBatchImportResult::default();
    let normalized_selected: HashSet<PathBuf> = selected_roots
        .iter()
        .map(|p| normalize_project_key(p))
        .collect();

    for project in &discovery.projects {
        if normalized_selected.contains(&normalize_project_key(&project.root_path)) {
            result.project_roots.push((
                project.root_path.clone(),
                project.name.clone(),
                project.codex_project_id.clone(),
            ));
        }
    }

    let history_conn = match discovery.history_db_path.as_deref() {
        Some(path) => match open_sqlite_readonly(path) {
            Ok(conn) => Some(conn),
            Err(error) => {
                result
                    .warnings
                    .push(format!("Could not open {}: {error}", path.display()));
                None
            }
        },
        None => None,
    };

    let mut per_project: HashMap<PathBuf, Vec<&DiscoveredCodexThread>> = HashMap::new();
    for thread in &discovery.threads {
        if !options.include_archived && thread.archived {
            continue;
        }
        if !options.include_subagents && thread.is_subagent {
            continue;
        }
        if !options.include_exec && thread.is_exec {
            continue;
        }
        let key = normalize_project_key(&thread.project_root);
        if !normalized_selected.contains(&key) {
            continue;
        }
        per_project.entry(key).or_default().push(thread);
    }

    for (_, mut threads) in per_project {
        threads.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        if let Some(limit) = options.max_sessions_per_project {
            threads.truncate(limit);
        }
        for thread in threads {
            match load_codex_session_with_conn(
                history_conn.as_ref(),
                thread,
                options.keep_raw_events,
            ) {
                Ok(session) => {
                    if session.messages.is_empty() {
                        result.warnings.push(format!(
                            "Skipped empty Codex session {} (no SQLite items or rollout file found)",
                            thread.id
                        ));
                        continue;
                    }
                    result.sessions.push(ImportedCodexSession {
                        project_root: thread.project_root.clone(),
                        session,
                    });
                }
                Err(error) => {
                    result
                        .failed_threads
                        .push((thread.id.clone(), format!("{error:#}")));
                }
            }
        }
    }

    result
}
