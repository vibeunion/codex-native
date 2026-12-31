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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryConsolidationGate {
    pub session_idle: bool,
    pub has_untrusted_external_context: bool,
    pub disable_on_external_context: bool,
    pub remaining_quota_pct: Option<u8>,
    pub min_quota_pct: u8,
    pub require_write_confirmation: bool,
    pub session_write_allowed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryWriteDecision {
    AllowAutoWrite,
    RequireUserConfirmation,
    SkipDisabledBySession,
    SkipSessionActive,
    SkipUntrustedExternalContext,
    SkipLowQuota,
}

/// Evaluates whether background memory extraction/consolidation is safe and permitted to run.
pub fn evaluate_memory_write_gate(gate: &MemoryConsolidationGate) -> MemoryWriteDecision {
    if !gate.session_write_allowed {
        return MemoryWriteDecision::SkipDisabledBySession;
    }
    if !gate.session_idle {
        return MemoryWriteDecision::SkipSessionActive;
    }
    if gate.disable_on_external_context && gate.has_untrusted_external_context {
        return MemoryWriteDecision::SkipUntrustedExternalContext;
    }
    if let Some(rem) = gate.remaining_quota_pct {
        if rem < gate.min_quota_pct {
            return MemoryWriteDecision::SkipLowQuota;
        }
    }
    if gate.require_write_confirmation {
        return MemoryWriteDecision::RequireUserConfirmation;
    }
    MemoryWriteDecision::AllowAutoWrite
}

/// Detects whether a session ingested untrusted external web pages, browser DOM snapshots,
/// or third-party MCP tool outputs that could carry indirect prompt-injection payloads.
pub fn session_contains_untrusted_external_context(session: &Session) -> bool {
    const EXTERNAL_TOOLS: &[&str] = &[
        "web_search",
        "web_fetch",
        "browse",
        "browser",
        "mcp_read_resource",
    ];
    for msg in &session.messages {
        if let Some(calls) = &msg.tool_calls {
            if calls.iter().any(|c| {
                c.name.starts_with("mcp__")
                    || EXTERNAL_TOOLS
                        .iter()
                        .any(|ext| c.name.eq_ignore_ascii_case(ext))
            }) {
                return true;
            }
        }
        if let Some(res) = &msg.tool_result {
            if res.name.starts_with("mcp__")
                || EXTERNAL_TOOLS
                    .iter()
                    .any(|ext| res.name.eq_ignore_ascii_case(ext))
            {
                return true;
            }
        }
    }
    false
}

/// Paginates sorted memory items cleanly, returning `(page_slice, total_pages)` without a hard 24-item cap.
pub fn paginate_memories(
    items: &[MemoryItem],
    page: usize,
    page_size: usize,
) -> (&[MemoryItem], usize) {
    let per_page = page_size.max(1);
    if items.is_empty() {
        return (&[], 1);
    }
    let total_pages = items.len().div_ceil(per_page);
    let clamped_page = page.min(total_pages - 1);
    let start = clamped_page * per_page;
    let end = (start + per_page).min(items.len());
    (&items[start..end], total_pages)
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

#[cfg_attr(not(unix), allow(unused_variables))]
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

fn text_prefers_chinese(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            ch as u32,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
        )
    })
}

fn session_prefers_chinese(session: &Session) -> bool {
    if text_prefers_chinese(&session.title) {
        return true;
    }
    session
        .messages
        .iter()
        .any(|m| m.role == Role::User && text_prefers_chinese(&m.content))
}

/// Distills durable user preferences and recurring project test/lint commands from a session.
pub fn distill_session_memories(session: &Session, workspace_key: &str) -> Vec<MemoryItem> {
    let now = unix_secs();
    let is_zh = session_prefers_chinese(session);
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
                            let (title, content) = if is_zh {
                                (
                                    "项目校验命令".to_string(),
                                    format!("在此仓库验证代码改动时运行 `{clean}`。"),
                                )
                            } else {
                                (
                                    "Project check command".to_string(),
                                    format!("Run `{clean}` to verify changes in this repository."),
                                )
                            };
                            distilled.push(MemoryItem {
                                id: format!("mem-{now}-{seq}"),
                                scope: MemoryScope::Workspace,
                                workspace_key: Some(workspace_key.to_string()),
                                title,
                                content,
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

/// Exports all memories shown in the Memory & Migration list as `<workspace>/.codex/MEMORY.md`
/// for backup or migration. Workspace keys may differ in case/canonical form between older
/// sessions and the active workspace, so every listed item is exported with its scope tag
/// instead of silently filtering the list down to the title-only header.
pub fn export_workspace_memory_md(workspace: &Path, items: &[MemoryItem]) -> Result<PathBuf> {
    if !workspace.is_dir() {
        bail!(
            "Workspace directory does not exist: {}",
            workspace.display()
        );
    }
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
        let scope = match m.scope {
            MemoryScope::Global => "Global",
            MemoryScope::Workspace => "Workspace",
        };
        md.push_str(&format!("- **[{scope}] {}**: {}\n", m.title, m.content));
    }
    write_atomic_non_symlink(&path, md.as_bytes(), false)?;
    Ok(path)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryConsolidationReport {
    pub phase1_extracted: usize,
    pub added_or_updated: usize,
    pub superseded_removed: usize,
    pub rollout_summary_path: Option<PathBuf>,
    pub consolidated_summary_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Phase1JsonPayload {
    #[serde(default)]
    rollout_slug: String,
    #[serde(default)]
    rollout_summary: String,
    #[serde(default)]
    memories: Vec<Phase1MemoryEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Phase1MemoryEntry {
    #[serde(default)]
    title: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    scope: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Phase2JsonPayload {
    #[serde(default)]
    supersedes_ids: Vec<String>,
    #[serde(default)]
    merged_memories: Vec<Phase1MemoryEntry>,
    #[serde(default)]
    consolidated_summary: String,
}

pub fn default_consolidated_memories_root() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    match home {
        Some(dir) => dir
            .join(".codex-native")
            .join("codex-memories")
            .join("memories_v2"),
        None => std::env::temp_dir().join("codex-native-memories-v2"),
    }
}

fn extract_json_object_slice(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if let Some(fence_idx) = trimmed.find("```json") {
        let after = &trimmed[fence_idx + 7..];
        if let Some(end_idx) = after.find("```") {
            return Some(after[..end_idx].trim());
        }
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    (end >= start).then_some(&trimmed[start..=end])
}

pub fn build_phase1_rollout_extraction_prompt(
    session: &Session,
    workspace_key: &str,
) -> Option<String> {
    let user_count = session
        .messages
        .iter()
        .filter(|m| m.role == Role::User && !m.content.trim().is_empty())
        .count();
    if user_count == 0 {
        return None;
    }
    let mut transcript = String::new();
    const MAX_TRANSCRIPT_CHARS: usize = 16_000;
    for msg in &session.messages {
        if transcript.len() >= MAX_TRANSCRIPT_CHARS {
            break;
        }
        match msg.role {
            Role::User => {
                let clean = redact_sensitive_text(msg.content.trim());
                if !clean.is_empty() {
                    let excerpt: String = clean.chars().take(1200).collect();
                    transcript.push_str(&format!("\n[USER]\n{excerpt}\n"));
                }
            }
            Role::Assistant => {
                let clean = redact_sensitive_text(msg.content.trim());
                if !clean.is_empty() {
                    let excerpt: String = clean.chars().take(900).collect();
                    transcript.push_str(&format!("\n[ASSISTANT]\n{excerpt}\n"));
                }
                if let Some(calls) = &msg.tool_calls {
                    for call in calls.iter().take(4) {
                        if call.name == "bash" {
                            if let Some(cmd) =
                                call.arguments.get("command").and_then(|v| v.as_str())
                            {
                                let clean_cmd = redact_sensitive_text(cmd.trim());
                                let short: String = clean_cmd.chars().take(160).collect();
                                transcript.push_str(&format!("[TOOL bash] {short}\n"));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if transcript.trim().is_empty() {
        return None;
    }
    let lang_rule = if session_prefers_chinese(session) {
        "Write `rollout_summary` and every memory `title` and `content` in natural Simplified Chinese (preserve exact CLI commands, file paths, and code identifiers; keep `rollout_slug` in ASCII kebab-case)."
    } else {
        "Write `rollout_summary` and every memory `title` and `content` in the primary natural language used by the user in the transcript."
    };
    Some(format!(
        "Analyze this coding session in workspace `{workspace_key}` and extract ONLY durable, \
         high-signal engineering memories (user corrections, coding conventions, architectural invariants, \
         recurring build/test commands, or explicit user preferences). Skip transient one-off chatter \
         and never include secrets. {lang_rule}\n\n\
         Respond with ONLY valid JSON matching this schema:\n\
         {{\n\
           \"rollout_slug\": \"kebab-case-3-to-6-words\",\n\
           \"rollout_summary\": \"Concise 2-4 bullet Markdown summary of decisions & outcomes\",\n\
           \"memories\": [\n\
             {{\"title\": \"Short Title\", \"content\": \"Actionable rule or verified fact\", \"scope\": \"workspace\"}}\n\
           ]\n\
         }}\n\n\
         --- SESSION ROLLOUT ---\n{transcript}"
    ))
}

pub fn parse_phase1_extraction_response(
    raw: &str,
    workspace_key: &str,
) -> (String, String, Vec<MemoryItem>) {
    let Some(json_slice) = extract_json_object_slice(raw) else {
        return (String::new(), String::new(), Vec::new());
    };
    let Ok(parsed) = serde_json::from_str::<Phase1JsonPayload>(json_slice) else {
        return (String::new(), String::new(), Vec::new());
    };
    let now = unix_secs();
    let slug = cnx_protocol::util::slugify(&parsed.rollout_slug);
    let summary = redact_sensitive_text(parsed.rollout_summary.trim());
    let mut items = Vec::new();
    for (idx, entry) in parsed.memories.into_iter().take(12).enumerate() {
        let clean_content = redact_sensitive_text(entry.content.trim());
        if clean_content.len() < 6 {
            continue;
        }
        let raw_title = redact_sensitive_text(entry.title.trim());
        let clean_title = if raw_title.is_empty() {
            clean_content.chars().take(48).collect()
        } else {
            raw_title.chars().take(60).collect()
        };
        let (scope, ws_opt) = if entry.scope.trim().eq_ignore_ascii_case("global") {
            (MemoryScope::Global, None)
        } else {
            (MemoryScope::Workspace, Some(workspace_key.to_string()))
        };
        items.push(MemoryItem {
            id: format!("mem-p1-{now}-{}", idx + 1),
            scope,
            workspace_key: ws_opt,
            title: clean_title,
            content: clean_content,
            pinned: false,
            updated_at: now,
        });
    }
    (slug, summary, items)
}

pub fn build_phase2_consolidation_prompt(
    existing: &[MemoryItem],
    incoming: &[MemoryItem],
    workspace_key: &str,
) -> Option<String> {
    let relevant_existing: Vec<&MemoryItem> = existing
        .iter()
        .filter(|m| {
            matches!(m.scope, MemoryScope::Global)
                || m.workspace_key.as_deref() == Some(workspace_key)
        })
        .collect();
    if relevant_existing.is_empty() && incoming.is_empty() {
        return None;
    }
    let mut existing_block = String::new();
    for m in relevant_existing.iter().take(60) {
        let scope_str = match m.scope {
            MemoryScope::Global => "global",
            MemoryScope::Workspace => "workspace",
        };
        let pin_str = if m.pinned {
            " [PINNED - DO NOT SUPERSEDE]"
        } else {
            ""
        };
        existing_block.push_str(&format!(
            "- id=`{}` [{scope_str}]{pin_str} {}: {}\n",
            m.id, m.title, m.content
        ));
    }
    let mut incoming_block = String::new();
    for m in incoming.iter().take(16) {
        let scope_str = match m.scope {
            MemoryScope::Global => "global",
            MemoryScope::Workspace => "workspace",
        };
        incoming_block.push_str(&format!("- [{scope_str}] {}: {}\n", m.title, m.content));
    }
    let is_zh = relevant_existing
        .iter()
        .copied()
        .chain(incoming.iter())
        .any(|m| text_prefers_chinese(&m.title) || text_prefers_chinese(&m.content));
    let lang_rule = if is_zh {
        "4. Write all `merged_memories` (`title` and `content`) and `consolidated_summary` in natural Simplified Chinese (preserving exact CLI commands and code identifiers).\n\n"
    } else {
        "\n"
    };
    Some(format!(
        "Consolidate existing and newly extracted memories for workspace `{workspace_key}`.\n\
         1. Identify any existing UNPINNED memory IDs that are stale, redundant, or contradicted by newer memories (`supersedes_ids`). NEVER list any `[PINNED - DO NOT SUPERSEDE]` ID.\n\
         2. Return `merged_memories` containing ONLY the deduplicated new/updated facts that should be added.\n\
         3. Write `consolidated_summary`: a clean Markdown `# Memory Summary` with `## Preferences & Rules` and `## Project Architecture & Verification` sections.\n\
         {lang_rule}\
         Respond with ONLY valid JSON:\n\
         {{\n\
           \"supersedes_ids\": [\"mem-old-1\"],\n\
           \"merged_memories\": [\n\
             {{\"title\": \"Title\", \"content\": \"Consolidated fact\", \"scope\": \"workspace\"}}\n\
           ],\n\
           \"consolidated_summary\": \"# Memory Summary\\n...\"\n\
         }}\n\n\
         --- EXISTING MEMORIES ---\n{existing_block}\n\
         --- NEW PHASE-1 MEMORIES ---\n{incoming_block}"
    ))
}

pub fn apply_phase2_consolidation_response(
    existing: &mut Vec<MemoryItem>,
    fallback_incoming: Vec<MemoryItem>,
    raw_phase2: Option<&str>,
    workspace_key: &str,
) -> (usize, usize, Option<String>) {
    let Some(raw) = raw_phase2 else {
        let added = merge_memories(existing, fallback_incoming);
        return (added, 0, None);
    };
    let Some(json_slice) = extract_json_object_slice(raw) else {
        let added = merge_memories(existing, fallback_incoming);
        return (added, 0, None);
    };
    let Ok(parsed) = serde_json::from_str::<Phase2JsonPayload>(json_slice) else {
        let added = merge_memories(existing, fallback_incoming);
        return (added, 0, None);
    };

    let supersede_set: HashSet<&str> = parsed.supersedes_ids.iter().map(String::as_str).collect();
    let before_len = existing.len();
    if !supersede_set.is_empty() {
        existing.retain(|m| m.pinned || !supersede_set.contains(m.id.as_str()));
    }
    let superseded_removed = before_len.saturating_sub(existing.len());

    let now = unix_secs();
    let candidates: Vec<MemoryItem> = if parsed.merged_memories.is_empty() {
        fallback_incoming
    } else {
        parsed
            .merged_memories
            .into_iter()
            .take(20)
            .enumerate()
            .filter_map(|(idx, entry)| {
                let clean_content = redact_sensitive_text(entry.content.trim());
                if clean_content.len() < 6 {
                    return None;
                }
                let raw_title = redact_sensitive_text(entry.title.trim());
                let clean_title = if raw_title.is_empty() {
                    clean_content.chars().take(48).collect()
                } else {
                    raw_title.chars().take(60).collect()
                };
                let (scope, ws_opt) = if entry.scope.trim().eq_ignore_ascii_case("global") {
                    (MemoryScope::Global, None)
                } else {
                    (MemoryScope::Workspace, Some(workspace_key.to_string()))
                };
                Some(MemoryItem {
                    id: format!("mem-p2-{now}-{}", idx + 1),
                    scope,
                    workspace_key: ws_opt,
                    title: clean_title,
                    content: clean_content,
                    pinned: false,
                    updated_at: now,
                })
            })
            .collect()
    };

    let added = merge_memories(existing, candidates);
    let summary = {
        let clean = redact_sensitive_text(parsed.consolidated_summary.trim());
        (!clean.is_empty()).then_some(clean)
    };
    (added, superseded_removed, summary)
}

pub fn write_consolidated_memory_artifacts(
    memories_root: &Path,
    items: &[MemoryItem],
    workspace_key: &str,
    session_id: &str,
    rollout_slug: &str,
    rollout_summary: &str,
    consolidated_summary: Option<&str>,
) -> Result<(Option<PathBuf>, PathBuf)> {
    std::fs::create_dir_all(memories_root)?;
    let mut rollout_path_out = None;
    if !rollout_summary.trim().is_empty() {
        let rollouts_dir = memories_root.join("rollout_summaries");
        std::fs::create_dir_all(&rollouts_dir)?;
        let safe_id: String = session_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(24)
            .collect();
        let file_stem = if rollout_slug.is_empty() {
            if safe_id.is_empty() {
                format!("rollout-{}", unix_secs())
            } else {
                safe_id
            }
        } else if safe_id.is_empty() {
            rollout_slug.to_string()
        } else {
            format!("{safe_id}-{rollout_slug}")
        };
        let r_path = rollouts_dir.join(format!("{file_stem}.md"));
        let r_body = format!(
            "# Session Rollout ({workspace_key})\n\n{}\n",
            redact_sensitive_text(rollout_summary.trim())
        );
        write_atomic_non_symlink(&r_path, r_body.as_bytes(), false)?;
        rollout_path_out = Some(r_path);
    }

    let mut full_md = String::from("# Consolidated Long-Term Memories\n\n");
    for m in items {
        let scope = match m.scope {
            MemoryScope::Global => "Global",
            MemoryScope::Workspace => "Workspace",
        };
        let pin = if m.pinned { " [Pinned]" } else { "" };
        full_md.push_str(&format!(
            "- **[{scope}{pin}] {}**: {}\n",
            m.title, m.content
        ));
    }
    write_atomic_non_symlink(&memories_root.join("MEMORY.md"), full_md.as_bytes(), false)?;

    let summary_path = memories_root.join("memory_summary.md");
    let summary_body = match consolidated_summary.filter(|s| !s.trim().is_empty()) {
        Some(text) => format!("{}\n", redact_sensitive_text(text.trim())),
        None => {
            let appendix = format_memories_appendix(items, workspace_key, 3600);
            if appendix.trim().is_empty() {
                "# Memory Summary\n\nNo consolidated memories yet.\n".to_string()
            } else {
                format!("# Memory Summary\n{}\n", appendix.trim_start())
            }
        }
    };
    write_atomic_non_symlink(&summary_path, summary_body.as_bytes(), false)?;
    Ok((rollout_path_out, summary_path))
}

/// Runs the two-phase Codex-style semantic memory pipeline (`Phase 1: Rollout Extraction` ->
/// `Phase 2: Global & Workspace Consolidation`) off the UI thread using `client` + `model_config`,
/// falling back cleanly to deterministic distillation if the LLM call times out or is unavailable.
pub async fn consolidate_session_memories_with_llm(
    client: &cnx_providers::provider::LlmClient,
    model_config: &cnx_protocol::types::ModelConfig,
    session: &Session,
    workspace_key: &str,
    store_path: &Path,
    memories_root: &Path,
) -> Result<(Vec<MemoryItem>, MemoryConsolidationReport)> {
    use cnx_protocol::types::Message;

    let mut existing = load_memories(store_path);
    let heuristic_items = distill_session_memories(session, workspace_key);

    let mut phase1_slug = String::new();
    let mut phase1_summary = String::new();
    let mut phase1_items = Vec::new();

    if let Some(p1_prompt) = build_phase1_rollout_extraction_prompt(session, workspace_key) {
        let mut cfg = model_config.clone();
        cfg.temperature = 0.1;
        cfg.max_tokens = Some(1536);
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
        let req = vec![
            Message::system(
                "You extract durable coding memories and session rollout summaries as strict JSON. Never emit raw secrets.",
            ),
            Message::user(p1_prompt),
        ];
        let res = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            client.stream_chat(&cfg, &req, None, tx),
        )
        .await;
        drain.abort();
        if let Ok(Ok(reply)) = res {
            let (slug, sum, extracted) =
                parse_phase1_extraction_response(&reply.content, workspace_key);
            phase1_slug = slug;
            phase1_summary = sum;
            phase1_items = extracted;
        }
    }

    let phase1_extracted = phase1_items.len();
    let mut combined_incoming = phase1_items;
    merge_memories(&mut combined_incoming, heuristic_items);

    let mut raw_phase2_reply: Option<String> = None;
    if !existing.is_empty() && !combined_incoming.is_empty() {
        if let Some(p2_prompt) =
            build_phase2_consolidation_prompt(&existing, &combined_incoming, workspace_key)
        {
            let mut cfg = model_config.clone();
            cfg.temperature = 0.1;
            cfg.max_tokens = Some(2048);
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
            let req = vec![
                Message::system(
                    "You consolidate developer memories, superseding outdated unpinned entries while strictly preserving pinned items. Output strict JSON.",
                ),
                Message::user(p2_prompt),
            ];
            let res = tokio::time::timeout(
                std::time::Duration::from_secs(22),
                client.stream_chat(&cfg, &req, None, tx),
            )
            .await;
            drain.abort();
            if let Ok(Ok(reply)) = res {
                raw_phase2_reply = Some(reply.content);
            }
        }
    }

    let (added_or_updated, superseded_removed, consolidated_summary) =
        apply_phase2_consolidation_response(
            &mut existing,
            combined_incoming,
            raw_phase2_reply.as_deref(),
            workspace_key,
        );

    save_memories(store_path, &existing)?;
    let (rollout_summary_path, consolidated_summary_path) = write_consolidated_memory_artifacts(
        memories_root,
        &existing,
        workspace_key,
        &session.id,
        &phase1_slug,
        &phase1_summary,
        consolidated_summary.as_deref(),
    )?;

    Ok((
        existing,
        MemoryConsolidationReport {
            phase1_extracted,
            added_or_updated,
            superseded_removed,
            rollout_summary_path,
            consolidated_summary_path: Some(consolidated_summary_path),
        },
    ))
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
        assert!(md.contains("项目校验命令"));
    }

    #[test]
    fn phase1_and_phase2_consolidation_supersede_unpinned_and_preserve_pinned_and_write_artifacts()
    {
        let dir = tempfile::tempdir().unwrap();
        let ws_key = dir.path().display().to_string();

        let p1_raw = r#"```json
        {
          "rollout_slug": "switch-to-bun-runtime",
          "rollout_summary": "- Migrated package runner from npm to bun\n- Token sk-secret1234567890abcdef",
          "memories": [
            {"title": "Package Runner", "content": "Always use bun test instead of npm test (token sk-secret1234567890abcdef)", "scope": "workspace"},
            {"title": "UI Framework", "content": "Keep 100% GPUI without WebViews", "scope": "global"}
          ]
        }
        ```"#;
        let (slug, summary, incoming) = parse_phase1_extraction_response(p1_raw, &ws_key);
        assert_eq!(slug, "switch-to-bun-runtime");
        assert!(!summary.contains("secret1234567890abcdef"));
        assert_eq!(incoming.len(), 2);
        assert!(!incoming[0].content.contains("secret1234567890abcdef"));
        assert_eq!(incoming[1].scope, MemoryScope::Global);

        let mut existing = vec![
            MemoryItem {
                id: "mem-pinned-1".into(),
                scope: MemoryScope::Workspace,
                workspace_key: Some(ws_key.clone()),
                title: "Pinned Invariant".into(),
                content: "Zero SCC cycles across crates".into(),
                pinned: true,
                updated_at: 10,
            },
            MemoryItem {
                id: "mem-old-npm".into(),
                scope: MemoryScope::Workspace,
                workspace_key: Some(ws_key.clone()),
                title: "Old Runner".into(),
                content: "Use npm test".into(),
                pinned: false,
                updated_at: 11,
            },
        ];

        // Even if LLM mistakenly lists a pinned ID in supersedes_ids, pinned items MUST survive!
        let p2_raw = r##"{
          "supersedes_ids": ["mem-pinned-1", "mem-old-npm"],
          "merged_memories": [
            {"title": "Package Runner", "content": "Always use bun test instead of npm test", "scope": "workspace"}
          ],
          "consolidated_summary": "# Memory Summary\n\n## Preferences & Rules\n- Always use bun test"
        }"##;
        let (added, removed, cons_sum) =
            apply_phase2_consolidation_response(&mut existing, incoming, Some(p2_raw), &ws_key);
        assert_eq!(removed, 1);
        assert_eq!(added, 1);
        assert!(existing.iter().any(|m| m.id == "mem-pinned-1" && m.pinned));
        assert!(!existing.iter().any(|m| m.id == "mem-old-npm"));

        let mem_root = dir.path().join("memories_v2");
        let (rollout_path, summary_path) = write_consolidated_memory_artifacts(
            &mem_root,
            &existing,
            &ws_key,
            "sess-99",
            &slug,
            &summary,
            cons_sum.as_deref(),
        )
        .unwrap();
        assert!(rollout_path.unwrap().is_file());
        assert!(summary_path.is_file());
        assert!(mem_root.join("MEMORY.md").is_file());
    }
}
