//! Cross-tool importer for Claude Code sessions (`~/.claude/projects/*.jsonl`) & Cursor/Claude MCP configs.

use cnx_mcp::{parse_mcp_json, McpServerConfig};
use cnx_protocol::session::Session;
use cnx_protocol::types::{EngineKind, Message, SessionSource};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct CrossToolImportSummary {
    pub claude_sessions: Vec<Session>,
    pub mcp_servers: Vec<McpServerConfig>,
}

fn extract_claude_content_text(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|it| {
                let kind = it.get("type").and_then(Value::as_str).unwrap_or("");
                if kind == "text" {
                    it.get("text").and_then(Value::as_str).map(str::to_string)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn read_non_symlink_utf8_prefix(path: &Path, max_bytes: usize) -> Option<String> {
    use std::io::Read as _;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(max_bytes).min(64 * 1024));
    (&mut file)
        .take(max_bytes as u64)
        .read_to_end(&mut buf)
        .ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Discovers and converts Claude Code JSONL transcripts under `claude_home/projects/`.
pub fn discover_claude_code_sessions(claude_home: &Path, limit: usize) -> Vec<Session> {
    const MAX_JSONL_SCAN: usize = 500;
    const MAX_JSONL_BYTES: usize = 8 * 1024 * 1024;
    let projects_dir = claude_home.join("projects");
    let Ok(pdir_meta) = std::fs::symlink_metadata(&projects_dir) else {
        return Vec::new();
    };
    if pdir_meta.file_type().is_symlink() || !pdir_meta.is_dir() {
        return Vec::new();
    }
    let mut jsonl_files: Vec<PathBuf> = Vec::new();
    if let Ok(proj_entries) = std::fs::read_dir(&projects_dir) {
        for proj in proj_entries.flatten() {
            if jsonl_files.len() >= MAX_JSONL_SCAN {
                break;
            }
            let p = proj.path();
            if proj
                .file_type()
                .map(|ft| ft.is_symlink() || !ft.is_dir())
                .unwrap_or(true)
            {
                continue;
            }
            if let Ok(files) = std::fs::read_dir(&p) {
                for f in files.flatten() {
                    if jsonl_files.len() >= MAX_JSONL_SCAN {
                        break;
                    }
                    if f.file_type()
                        .map(|ft| ft.is_symlink() || !ft.is_file())
                        .unwrap_or(true)
                    {
                        continue;
                    }
                    let fp = f.path();
                    if fp.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                        jsonl_files.push(fp);
                    }
                }
            }
        }
    }
    jsonl_files.sort_by_key(|p| {
        std::fs::symlink_metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .map(std::cmp::Reverse)
    });

    let mut sessions = Vec::new();
    for file in jsonl_files.into_iter().take(limit) {
        let Some(raw) = read_non_symlink_utf8_prefix(&file, MAX_JSONL_BYTES) else {
            continue;
        };
        let fallback_id = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("claude-import")
            .to_string();
        let mut session_id = format!("claude-{fallback_id}");
        let mut title = String::new();
        let mut msgs: Vec<Message> = Vec::new();

        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if let Some(sid) = v.get("sessionId").and_then(Value::as_str) {
                if !sid.trim().is_empty() {
                    session_id = format!("claude-{}", sid.trim());
                }
            }
            let entry_type = v.get("type").and_then(Value::as_str).unwrap_or("");
            let msg_obj = v.get("message").unwrap_or(&v);
            let content_val = msg_obj.get("content").unwrap_or(&Value::Null);
            let text = extract_claude_content_text(content_val).trim().to_string();
            if text.is_empty() {
                continue;
            }
            match entry_type {
                "user" => {
                    if title.is_empty() {
                        title = text.chars().take(48).collect();
                    }
                    msgs.push(Message::user(text));
                }
                "assistant" => {
                    msgs.push(Message::assistant(text));
                }
                _ => {}
            }
        }
        if msgs.is_empty() {
            continue;
        }
        let mut s = Session::new(
            session_id,
            if title.is_empty() {
                format!("Claude Code ({fallback_id})")
            } else {
                title
            },
        );
        s.engine = EngineKind::PiNative;
        s.source = SessionSource::Pi;
        s.messages = msgs;
        sessions.push(s);
    }
    sessions
}

/// Discovers MCP server configurations from Claude (`~/.claude.json`) and Cursor (`.cursor/mcp.json`).
pub fn discover_cross_tool_mcp_servers(home: &Path, workspace: &Path) -> Vec<McpServerConfig> {
    const MAX_MCP_JSON_BYTES: usize = 1024 * 1024;
    let candidates = [
        (None, home.join(".claude.json"), "claude-code"),
        (None, home.join(".cursor").join("mcp.json"), "cursor-global"),
        (
            Some(workspace),
            workspace.join(".cursor").join("mcp.json"),
            "cursor-project",
        ),
    ];
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (ws_boundary, path, tag) in candidates {
        let raw_opt = match ws_boundary {
            Some(ws) => cnx_protocol::paths::read_contained_utf8(ws, &path, MAX_MCP_JSON_BYTES),
            None => read_non_symlink_utf8_prefix(&path, MAX_MCP_JSON_BYTES),
        };
        let Some(raw) = raw_opt else {
            continue;
        };
        let res = parse_mcp_json(&raw, Some(workspace), tag);
        for srv in res.servers {
            if seen.insert(srv.id.clone()) {
                out.push(srv);
            }
        }
    }
    out
}

pub fn discover_all_cross_tool_imports(home: &Path, workspace: &Path) -> CrossToolImportSummary {
    CrossToolImportSummary {
        claude_sessions: discover_claude_code_sessions(&home.join(".claude"), 30),
        mcp_servers: discover_cross_tool_mcp_servers(home, workspace),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_claude_code_jsonl_sessions_and_cursor_mcp() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("repo");
        let proj = home.join(".claude").join("projects").join("demo");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::create_dir_all(ws.join(".cursor")).unwrap();

        let jsonl = r#"{"type":"user","sessionId":"s123","message":{"role":"user","content":"Audit cargo dependencies"}}
{"type":"assistant","sessionId":"s123","message":{"role":"assistant","content":[{"type":"text","text":"All dependencies look healthy."}]}}"#;
        std::fs::write(proj.join("s123.jsonl"), jsonl).unwrap();

        std::fs::write(
            ws.join(".cursor").join("mcp.json"),
            r#"{"mcpServers":{"sqlite":{"command":"uvx","args":["mcp-server-sqlite"]}}}"#,
        )
        .unwrap();

        let summary = discover_all_cross_tool_imports(&home, &ws);
        assert_eq!(summary.claude_sessions.len(), 1);
        assert_eq!(summary.claude_sessions[0].id, "claude-s123");
        assert_eq!(summary.claude_sessions[0].messages.len(), 2);
        assert_eq!(summary.mcp_servers.len(), 1);
        assert_eq!(summary.mcp_servers[0].name, "sqlite");
    }
}
