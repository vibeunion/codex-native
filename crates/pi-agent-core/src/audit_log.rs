//! Append-only local JSONL audit log for tool executions and policy decisions.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub timestamp: u64,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub sandbox_mode: String,
    pub tool_name: String,
    #[serde(default)]
    pub args_summary: String,
    #[serde(default)]
    pub decision: String,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub duration_ms: u64,
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn default_audit_log_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    match home {
        Some(dir) => dir.join(".codex-native").join("audit_log.jsonl"),
        None => std::env::temp_dir().join("codex-native-audit.jsonl"),
    }
}

pub fn summarize_tool_args(args: &serde_json::Value) -> String {
    let raw = match args {
        serde_json::Value::Object(map) => {
            if let Some(cmd) = map.get("command").and_then(|v| v.as_str()) {
                cmd.to_string()
            } else if let Some(path) = map
                .get("path")
                .or_else(|| map.get("Path"))
                .and_then(|v| v.as_str())
            {
                path.to_string()
            } else if let Some(url) = map.get("url").and_then(|v| v.as_str()) {
                url.to_string()
            } else {
                args.to_string()
            }
        }
        _ => args.to_string(),
    };
    let clipped: String = raw.replace(['\n', '\r'], " ").chars().take(180).collect();
    clipped
}

pub fn append_audit_entry(path: &Path, entry: &AuditLogEntry) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create audit dir {}", parent.display()))?;
    }
    let mut line = serde_json::to_string(entry)?;
    line.push('\n');
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("Failed to open audit log {}", path.display()))?;
    f.write_all(line.as_bytes())?;
    Ok(())
}

/// Reads up to `limit` newest audit log entries (reverse chronological order).
pub fn read_audit_entries(path: &Path, limit: usize) -> Vec<AuditLogEntry> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut items: Vec<AuditLogEntry> = raw
        .lines()
        .filter_map(|line| {
            let clean = line.trim();
            if clean.is_empty() {
                None
            } else {
                serde_json::from_str::<AuditLogEntry>(clean).ok()
            }
        })
        .collect();
    items.reverse();
    if limit > 0 && items.len() > limit {
        items.truncate(limit);
    }
    items
}

fn csv_escape(raw: &str) -> String {
    let escaped = raw.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

pub fn export_audit_csv(entries: &[AuditLogEntry]) -> String {
    let mut out = String::from(
        "timestamp,session_id,workspace,model,sandbox_mode,tool_name,args_summary,decision,is_error,duration_ms\n",
    );
    for e in entries {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            e.timestamp,
            csv_escape(&e.session_id),
            csv_escape(&e.workspace),
            csv_escape(&e.model),
            csv_escape(&e.sandbox_mode),
            csv_escape(&e.tool_name),
            csv_escape(&e.args_summary),
            csv_escape(&e.decision),
            e.is_error,
            e.duration_ms
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_reads_newest_first_and_exports_csv() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("audit.jsonl");

        let e1 = AuditLogEntry {
            timestamp: 100,
            session_id: "s1".into(),
            workspace: "/repo".into(),
            model: "gpt-5.4".into(),
            sandbox_mode: "workspace_write".into(),
            tool_name: "bash".into(),
            args_summary: "cargo test".into(),
            decision: "allowed".into(),
            is_error: false,
            duration_ms: 42,
        };
        let e2 = AuditLogEntry {
            timestamp: 200,
            session_id: "s1".into(),
            workspace: "/repo".into(),
            model: "gpt-5.4".into(),
            sandbox_mode: "workspace_write".into(),
            tool_name: "bash".into(),
            args_summary: "git push --force".into(),
            decision: "denied".into(),
            is_error: true,
            duration_ms: 1,
        };
        append_audit_entry(&path, &e1).unwrap();
        append_audit_entry(&path, &e2).unwrap();

        let loaded = read_audit_entries(&path, 10);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].timestamp, 200);
        assert_eq!(loaded[1].timestamp, 100);

        let csv = export_audit_csv(&loaded);
        assert!(csv.contains("\"git push --force\""));
        assert!(csv.contains(",\"denied\",true,1"));
    }
}
