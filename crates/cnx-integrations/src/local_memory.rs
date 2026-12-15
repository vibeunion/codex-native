//! Cross-session local memory store, distillation, prompt injection, and MEMORY.md export.

use anyhow::{bail, Context, Result};
use cnx_protocol::{session::Session, types::Role};
use cnx_tools::skill_recorder::redact_sensitive_text;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    Global,
    #[default]
    Workspace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: String,
    #[serde(default)]
    pub scope: MemoryScope,
    #[serde(default)]
    pub workspace_key: Option<String>,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub updated_at: u64,
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn default_memory_store_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    match home {
        Some(dir) => dir.join(".codex-native").join("memories.json"),
        None => std::env::temp_dir().join("codex-native-memories.json"),
    }
}

fn read_non_symlink_bounded(path: &Path, max_bytes: usize) -> Option<String> {
    use std::io::Read as _;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > max_bytes as u64 {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    (&mut file)
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn write_atomic_non_symlink(path: &Path, content: &[u8], secret_mode: bool) -> Result<()> {
    use std::io::Write as _;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        anyhow::ensure!(
            !meta.file_type().is_symlink(),
            "Refusing to overwrite symlink {}",
            path.display()
        );
    }
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Missing parent directory for {}", path.display()))?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create memory dir {}", parent.display()))?;
    let nonce: u64 = rand::random();
    let stage = parent.join(format!(".tmp-mem-{}-{nonce:016x}", std::process::id()));
    let write_res = (|| -> Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if secret_mode {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut f = opts.open(&stage)?;
        f.write_all(content)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&stage);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&stage, path) {
        let _ = std::fs::remove_file(&stage);
        return Err(err).with_context(|| format!("Failed to write {}", path.display()));
    }
    Ok(())
}

pub fn load_memories(path: &Path) -> Vec<MemoryItem> {
    let Some(raw) = read_non_symlink_bounded(path, 8 * 1024 * 1024) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<MemoryItem>>(&raw).unwrap_or_default()
}

pub fn save_memories(path: &Path, items: &[MemoryItem]) -> Result<()> {
    let body = serde_json::to_string_pretty(items)?;
    write_atomic_non_symlink(path, body.as_bytes(), true)
}

fn looks_like_preference_or_rule(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    [
        "remember",
        "always use",
        "never use",
        "don't use",
        "do not use",
        "must not",
        "stop using",
        "instead of",
        "strictly without",
        "prefer ",
        "convention",
        "from now on",
        "记住",
        "以后都",
        "不要用",
        "不要再",
        "不能使用",
        "禁止使用",
        "严禁",
        "改成用",
        "必须用",
        "一律",
        "务必",
        "约定",
        "规范",
    ]
    .iter()
    .any(|kw| lower.contains(kw) || line.contains(kw))
}

fn is_recurring_verify_command(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() || trimmed.len() > 120 || trimmed.contains('\n') {
        return false;
    }
    [
        "cargo test",
        "cargo clippy",
        "npm test",
        "pnpm test",
        "yarn test",
        "pytest",
        "go test",
        "mvn test",
        "gradle test",
    ]
    .iter()
    .any(|pat| trimmed.starts_with(pat))
}

/// Distills durable user preferences and recurring project test/lint commands from a session.
pub fn distill_session_memories(session: &Session, workspace_key: &str) -> Vec<MemoryItem> {
    let now = unix_secs();
    let mut distilled = Vec::new();
    let mut seq = 0usize;

    for msg in &session.messages {
        if msg.role == Role::User {
            for raw_line in msg.content.lines() {
                let line = raw_line.trim();
                if line.len() < 8 || line.len() > 260 {
                    continue;
                }
                if looks_like_preference_or_rule(line) {
                    let clean = redact_sensitive_text(line);
                    let title: String = clean.chars().take(48).collect();
                    seq += 1;
                    distilled.push(MemoryItem {
                        id: format!("mem-{now}-{seq}"),
                        scope: MemoryScope::Workspace,
                        workspace_key: Some(workspace_key.to_string()),
                        title,
                        content: clean,
                        pinned: false,
                        updated_at: now,
                    });
                }
            }
        }
        if let Some(calls) = &msg.tool_calls {
            for call in calls {
                if call.name == "bash" {
                    if let Some(cmd) = call.arguments.get("command").and_then(|v| v.as_str()) {
                        if is_recurring_verify_command(cmd) {
                            let clean = redact_sensitive_text(cmd.trim());
                            seq += 1;
                            distilled.push(MemoryItem {
                                id: format!("mem-{now}-{seq}"),
                                scope: MemoryScope::Workspace,
                                workspace_key: Some(workspace_key.to_string()),
                                title: "Project check command".into(),
                                content: format!(
                                    "Run `{clean}` to verify changes in this repository."
                                ),
                                pinned: false,
                                updated_at: now,
                            });
                        }
                    }
                }
            }
        }
    }

    distilled.truncate(12);
    distilled
}

/// Merges new memory entries into `existing`, deduplicating by normalized scope/workspace/content.
/// Returns the number of newly added items.
pub fn merge_memories(existing: &mut Vec<MemoryItem>, incoming: Vec<MemoryItem>) -> usize {
    let mut seen: HashSet<(u8, String, String)> = existing
        .iter()
        .map(|m| {
            let s = match m.scope {
                MemoryScope::Global => 0,
                MemoryScope::Workspace => 1,
            };
            (
                s,
                m.workspace_key.clone().unwrap_or_default(),
                m.content.trim().to_ascii_lowercase(),
            )
        })
        .collect();

    let mut added = 0usize;
    for mut item in incoming {
        item.content = redact_sensitive_text(item.content.trim());
        item.title = redact_sensitive_text(item.title.trim());
        if item.content.is_empty() {
            continue;
        }
        let s = match item.scope {
            MemoryScope::Global => 0,
            MemoryScope::Workspace => 1,
        };
        let key = (
            s,
            item.workspace_key.clone().unwrap_or_default(),
            item.content.to_ascii_lowercase(),
        );
        if seen.insert(key) {
            existing.push(item);
            added += 1;
        }
    }

    if existing.len() > 200 {
        let excess = existing.len() - 200;
        existing.drain(..excess);
    }
    added
}

/// Formats matching Global and Workspace memories into a compact system prompt section,
/// prioritizing pinned memories first.
pub fn format_memories_appendix(
    items: &[MemoryItem],
    workspace_key: &str,
    max_chars: usize,
) -> String {
    let mut matching: Vec<&MemoryItem> = items
        .iter()
        .filter(|m| match m.scope {
            MemoryScope::Global => true,
            MemoryScope::Workspace => m.workspace_key.as_deref() == Some(workspace_key),
        })
        .collect();
    if matching.is_empty() || max_chars == 0 {
        return String::new();
    }

    matching.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    let mut out = String::from("\n\n## Persistent Local Memories:\n");
    for m in matching.into_iter().take(24) {
        let tag = match m.scope {
            MemoryScope::Global => "global",
            MemoryScope::Workspace => "workspace",
        };
        let pin = if m.pinned { "[pinned] " } else { "" };
        let line = format!("- [{tag}] {pin}{}: {}\n", m.title, m.content);
        if out.chars().count() + line.chars().count() > max_chars {
            break;
        }
        out.push_str(&line);
    }
    out
}

pub fn update_memory_item(
    items: &mut [MemoryItem],
    id: &str,
    new_title: &str,
    new_content: &str,
) -> bool {
    let clean_content = redact_sensitive_text(new_content.trim());
    if clean_content.is_empty() {
        return false;
    }
    let clean_title = redact_sensitive_text(new_title.trim());
    if let Some(item) = items.iter_mut().find(|m| m.id == id) {
        item.title = if clean_title.is_empty() {
            clean_content.chars().take(48).collect()
        } else {
            clean_title
        };
        item.content = clean_content;
        item.updated_at = unix_secs();
        true
    } else {
        false
    }
}

pub fn toggle_memory_pin(items: &mut [MemoryItem], id: &str) -> Option<bool> {
    let item = items.iter_mut().find(|m| m.id == id)?;
    item.pinned = !item.pinned;
    item.updated_at = unix_secs();
    Some(item.pinned)
}

pub fn toggle_memory_scope(
    items: &mut [MemoryItem],
    id: &str,
    workspace_key: &str,
) -> Option<MemoryScope> {
    let item = items.iter_mut().find(|m| m.id == id)?;
    match item.scope {
        MemoryScope::Workspace => {
            item.scope = MemoryScope::Global;
            item.workspace_key = None;
        }
        MemoryScope::Global => {
            item.scope = MemoryScope::Workspace;
            item.workspace_key = Some(workspace_key.to_string());
        }
    }
    item.updated_at = unix_secs();
    Some(item.scope)
}

/// Exports workspace & global memories as `<workspace>/.codex/MEMORY.md` for version control or review.
pub fn export_workspace_memory_md(workspace: &Path, items: &[MemoryItem]) -> Result<PathBuf> {
    if !workspace.is_dir() {
        bail!(
            "Workspace directory does not exist: {}",
            workspace.display()
        );
    }
    let ws_key = workspace.display().to_string();
    let canon_ws = std::fs::canonicalize(workspace)?;
    let dir = workspace.join(".codex");
    std::fs::create_dir_all(&dir)?;
    anyhow::ensure!(
        !std::fs::symlink_metadata(&dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
            && std::fs::canonicalize(&dir)?.starts_with(&canon_ws),
        "Memory export directory escapes workspace"
    );
    let path = dir.join("MEMORY.md");
    let mut md = String::from("# Local Memories\n\n");
    for m in items {
        if matches!(m.scope, MemoryScope::Global)
            || m.workspace_key.as_deref() == Some(ws_key.as_str())
        {
            let scope = match m.scope {
                MemoryScope::Global => "Global",
                MemoryScope::Workspace => "Workspace",
            };
            md.push_str(&format!("- **[{scope}] {}**: {}\n", m.title, m.content));
        }
    }
    write_atomic_non_symlink(&path, md.as_bytes(), false)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::types::{Message, ToolCall};
    use serde_json::json;

    #[test]
    fn distills_merges_redacts_formats_and_exports_memories() {
        let dir = tempfile::tempdir().unwrap();
        let ws_key = dir.path().display().to_string();

        let mut session = Session::new("m1", "Memory Test");
        session.messages.push(Message::user(
            "记住：以后都优先使用 pnpm 而不是 npm，Bearer secret_token_123456 不要写进代码",
        ));
        let mut asst = Message::assistant("Running checks");
        asst.tool_calls = Some(vec![ToolCall {
            id: "t1".into(),
            name: "bash".into(),
            arguments: json!({ "command": "cargo test -p cnx-runtime --lib" }),
        }]);
        session.messages.push(asst);

        let distilled = distill_session_memories(&session, &ws_key);
        assert_eq!(distilled.len(), 2);
        assert!(!distilled[0].content.contains("secret_token_123456"));

        let mut store = Vec::new();
        assert_eq!(merge_memories(&mut store, distilled.clone()), 2);
        assert_eq!(merge_memories(&mut store, distilled), 0);

        let store_path = dir.path().join("memories.json");
        save_memories(&store_path, &store).unwrap();
        let reloaded = load_memories(&store_path);
        assert_eq!(reloaded.len(), 2);

        let appendix = format_memories_appendix(&reloaded, &ws_key, 2000);
        assert!(appendix.contains("Persistent Local Memories"));
        assert!(appendix.contains("cargo test -p cnx-runtime --lib"));

        let md_path = export_workspace_memory_md(dir.path(), &reloaded).unwrap();
        let md = std::fs::read_to_string(md_path).unwrap();
        assert!(md.contains("Project check command"));
    }
}
