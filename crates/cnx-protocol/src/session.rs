use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;

use crate::types::{EngineKind, Message, Role, SessionInitiator, SessionSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionLifecycleState {
    /// Uncommitted, 0-message, 0-draft default-titled editor buffer; never shown in sidebar summaries.
    EphemeralScratchpad,
    /// 0-message user session holding unsent composer draft text, files, images, or skills.
    Draft,
    /// Active persisted conversation with messages, custom title, pinned flag, or dedicated worktree.
    Committed,
    /// Explicitly archived conversation.
    Archived,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageBranchPoint {
    pub anchor_index: usize,
    pub branches: Vec<Vec<Message>>,
    pub active_branch: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub messages: Vec<Message>,
    pub engine: EngineKind,
    pub source: SessionSource,
    #[serde(default)]
    pub initiator: SessionInitiator,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initiator_label: Option<String>,
    pub codex_thread_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_events: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branch_points: Vec<MessageBranchPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_sandbox_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_sandbox_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// True for read-only automation dry-run sessions (not derived from title).
    #[serde(default)]
    pub dry_run: bool,
    /// Per-session interactive generative widget states (`widget_id -> WidgetStateEntry` JSON).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub widget_states: HashMap<String, Value>,
    /// Optional per-thread sandbox mode override (`"read_only"` | `"workspace_write"` | `"full_access"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode_override: Option<String>,
    /// Optional per-thread approval policy override (`"codex_strict"` | `"pi_balanced"` | `"pi_unrestricted"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_profile_override: Option<String>,
    /// Optional monorepo sub-package relative directory focus scope (e.g. `"crates/cnx-app"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_scope: Option<String>,
    /// Optional per-thread approvals reviewer override (`"user"` | `"auto_review"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approvals_reviewer_override: Option<String>,
    /// Per-item pinned context identifiers preserved across compaction (`@file`, `rule:...`, `mem:...`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_context_items: Vec<String>,
    /// Per-item explicitly dropped context identifiers omitted from turn prompt construction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped_context_items: Vec<String>,
    /// Per-session 2D memory control: whether existing workspace/global memories are injected (`None` = inherit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_read_enabled: Option<bool>,
    /// Per-session 2D memory control: whether this session may contribute new memories (`None` = inherit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_write_enabled: Option<bool>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new("local-session", "New session")
    }
}

impl Session {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::new_with_initiator(id, title, SessionInitiator::User, None)
    }

    pub fn new_with_initiator(
        id: impl Into<String>,
        title: impl Into<String>,
        initiator: SessionInitiator,
        initiator_label: Option<String>,
    ) -> Self {
        let now = now_ms();
        Self {
            id: id.into(),
            title: title.into(),
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
            engine: EngineKind::default(),
            source: SessionSource::default(),
            initiator,
            initiator_label: initiator_label.filter(|s| !s.trim().is_empty()),
            codex_thread_id: None,
            parent_session_id: None,
            schema_version: 1,
            raw_events: Vec::new(),
            branch_points: Vec::new(),
            worktree_path: None,
            worktree_branch: None,
            base_branch: None,
            pinned: false,
            archived: false,
            remote_sandbox_id: None,
            remote_sandbox_endpoint: None,
            cwd: None,
            git_branch: None,
            model: None,
            model_provider: None,
            codex_project_id: None,
            tags: Vec::new(),
            dry_run: false,
            widget_states: HashMap::new(),
            sandbox_mode_override: None,
            policy_profile_override: None,
            package_scope: None,
            approvals_reviewer_override: None,
            pinned_context_items: Vec::new(),
            dropped_context_items: Vec::new(),
            memory_read_enabled: None,
            memory_write_enabled: None,
        }
    }

    pub fn toggle_pin_context_item(&mut self, item_key: &str) -> bool {
        let clean = item_key.trim();
        if clean.is_empty() {
            return false;
        }
        self.dropped_context_items.retain(|k| k != clean);
        if let Some(pos) = self.pinned_context_items.iter().position(|k| k == clean) {
            self.pinned_context_items.remove(pos);
            false
        } else {
            self.pinned_context_items.push(clean.to_string());
            true
        }
    }

    pub fn toggle_drop_context_item(&mut self, item_key: &str) -> bool {
        let clean = item_key.trim();
        if clean.is_empty() {
            return false;
        }
        self.pinned_context_items.retain(|k| k != clean);
        if let Some(pos) = self.dropped_context_items.iter().position(|k| k == clean) {
            self.dropped_context_items.remove(pos);
            false
        } else {
            self.dropped_context_items.push(clean.to_string());
            true
        }
    }

    pub fn is_context_item_dropped(&self, item_key: &str) -> bool {
        let clean = item_key.trim();
        self.dropped_context_items.iter().any(|k| k == clean)
    }

    pub fn is_context_item_pinned(&self, item_key: &str) -> bool {
        let clean = item_key.trim();
        self.pinned_context_items.iter().any(|k| k == clean)
    }

    pub fn effective_workspace(&self, project_root: &Path) -> std::path::PathBuf {
        if let Some(wt) = self
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            let wt_path = std::path::PathBuf::from(wt);
            if wt_path.exists() {
                return wt_path;
            }
        }
        if let Some(cwd) = self.cwd.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            let cwd_path = std::path::PathBuf::from(cwd);
            if cwd_path.is_dir() {
                return cwd_path;
            }
        }
        project_root.to_path_buf()
    }

    pub fn set_engine(&mut self, engine: EngineKind) {
        self.engine = engine;
        self.source = match engine {
            EngineKind::CodexCompatible => SessionSource::CodexHarness,
            EngineKind::PiNative => SessionSource::Pi,
        };
        self.updated_at = now_ms();
    }

    pub fn fork(&self, id: impl Into<String>, engine: EngineKind) -> Self {
        let mut fork = self.clone();
        fork.id = id.into();
        fork.parent_session_id = Some(self.id.clone());
        fork.set_engine(engine);
        fork.codex_thread_id = None;
        fork.raw_events = self.raw_events.clone();
        fork.branch_points = Vec::new();
        fork.worktree_path = None;
        fork.worktree_branch = None;
        fork.base_branch = None;
        fork.pinned = false;
        fork.archived = false;
        fork.remote_sandbox_id = None;
        fork.remote_sandbox_endpoint = None;
        fork
    }

    pub fn mark_codex_thread(&mut self, thread_id: impl Into<String>) {
        self.set_engine(EngineKind::CodexCompatible);
        self.codex_thread_id = Some(thread_id.into());
        self.updated_at = now_ms();
    }

    /// Saves the current suffix from `anchor_index` onward into a branch point, then switches to a new branch starting with `replacement_prefix`.
    pub fn fork_branch_at(
        &mut self,
        anchor_index: usize,
        replacement_prefix: Vec<Message>,
    ) -> usize {
        if anchor_index > self.messages.len() {
            return 0;
        }
        let current_suffix = self.messages.split_off(anchor_index);
        self.branch_points
            .retain(|bp| bp.anchor_index <= anchor_index);
        let active_idx = if let Some(bp) = self
            .branch_points
            .iter_mut()
            .find(|bp| bp.anchor_index == anchor_index)
        {
            let active = bp.active_branch.min(bp.branches.len().saturating_sub(1));
            if active < bp.branches.len() {
                bp.branches[active] = current_suffix;
            }
            bp.branches.push(replacement_prefix.clone());
            bp.active_branch = bp.branches.len() - 1;
            bp.active_branch
        } else {
            self.branch_points.push(MessageBranchPoint {
                anchor_index,
                branches: vec![current_suffix, replacement_prefix.clone()],
                active_branch: 1,
            });
            1
        };
        self.messages.extend(replacement_prefix);
        self.updated_at = now_ms();
        active_idx
    }

    /// Switches active branch at `anchor_index` by `delta` (-1 or +1) and returns `(1-based_idx, total)`.
    pub fn switch_branch_at(
        &mut self,
        anchor_index: usize,
        delta: isize,
    ) -> Option<(usize, usize)> {
        let bp_idx = self
            .branch_points
            .iter()
            .position(|bp| bp.anchor_index == anchor_index)?;
        if self.branch_points[bp_idx].branches.len() < 2 || anchor_index > self.messages.len() {
            return None;
        }
        let current_suffix = self.messages.split_off(anchor_index);
        let bp = &mut self.branch_points[bp_idx];
        let old_active = bp.active_branch.min(bp.branches.len() - 1);
        bp.branches[old_active] = current_suffix;
        let len = bp.branches.len() as isize;
        let next_active = (old_active as isize + delta).rem_euclid(len) as usize;
        bp.active_branch = next_active;
        let next_suffix = bp.branches[next_active].clone();
        let total = bp.branches.len();
        self.messages.extend(next_suffix);
        self.updated_at = now_ms();
        Some((next_active + 1, total))
    }

    /// Returns `(1-based_active, total_branches)` when a message index has multiple branches.
    pub fn branch_indicator(&self, anchor_index: usize) -> Option<(usize, usize)> {
        let bp = self
            .branch_points
            .iter()
            .find(|bp| bp.anchor_index == anchor_index)?;
        if bp.branches.len() < 2 {
            return None;
        }
        Some((
            bp.active_branch.min(bp.branches.len() - 1) + 1,
            bp.branches.len(),
        ))
    }

    pub fn import_codex_json(raw: &str) -> Result<Self> {
        Self::import_codex_json_with_options(raw, true)
    }

    pub fn import_codex_json_with_options(raw: &str, keep_raw_events: bool) -> Result<Self> {
        let value: Value = match serde_json::from_str(raw) {
            Ok(value) => value,
            Err(error) => {
                let items = raw
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(serde_json::from_str::<Value>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|_| error)
                    .context("Codex session JSON is invalid")?;
                json!({ "items": items })
            }
        };
        Self::from_codex_value_with_options(&value, keep_raw_events)
    }

    pub fn from_codex_value(value: &Value) -> Result<Self> {
        Self::from_codex_value_with_options(value, true)
    }

    pub fn from_codex_value_with_options(value: &Value, keep_raw_events: bool) -> Result<Self> {
        let root = value.get("thread").unwrap_or(value);
        let entries = root
            .get("messages")
            .or_else(|| root.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let raw_events = if keep_raw_events {
            root.get("events")
                .or_else(|| root.get("items"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let is_rollout_envelope = entries.iter().any(|entry| {
            matches!(
                entry.get("type").and_then(Value::as_str),
                Some(
                    "session_meta"
                        | "response_item"
                        | "event_msg"
                        | "turn_context"
                        | "world_state"
                        | "token_usage_record"
                        | "compacted"
                )
            )
        });

        let mut id = first_string(root, &["thread_id", "id", "session_id"]);
        let mut created_at_ms = root
            .get("created_at")
            .or_else(|| root.get("createdAt"))
            .and_then(parse_timestamp_ms);
        let mut updated_at_ms = root
            .get("updated_at")
            .or_else(|| root.get("updatedAt"))
            .and_then(parse_timestamp_ms);

        let mut messages = Vec::new();
        if is_rollout_envelope {
            let mut call_names: HashMap<String, String> = HashMap::new();
            for entry in &entries {
                if let Some(ts) = entry.get("timestamp").and_then(parse_timestamp_ms) {
                    if created_at_ms.is_none() {
                        created_at_ms = Some(ts);
                    }
                    updated_at_ms = Some(updated_at_ms.map_or(ts, |prev| prev.max(ts)));
                }
                match entry.get("type").and_then(Value::as_str) {
                    Some("session_meta") => {
                        if let Some(payload) = entry.get("payload") {
                            if id.is_none() {
                                id = first_string(payload, &["id", "session_id", "thread_id"]);
                            }
                            if let Some(ts) = payload.get("timestamp").and_then(parse_timestamp_ms)
                            {
                                created_at_ms = Some(created_at_ms.map_or(ts, |prev| prev.min(ts)));
                                updated_at_ms = Some(updated_at_ms.map_or(ts, |prev| prev.max(ts)));
                            }
                        }
                    }
                    Some("response_item") => {
                        if let Some(payload) = entry.get("payload") {
                            if let Some(message) =
                                message_from_rollout_response_item(payload, &mut call_names)
                            {
                                messages.push(message);
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Fallback to event_msg only when response_item yielded no messages, avoiding duplicates.
            if messages.is_empty() {
                for entry in &entries {
                    if entry.get("type").and_then(Value::as_str) == Some("event_msg") {
                        if let Some(payload) = entry.get("payload") {
                            if let Some(message) = message_from_rollout_event_msg(payload) {
                                messages.push(message);
                            }
                        }
                    }
                }
            }
        } else {
            for entry in &entries {
                if let Some(message) = message_from_codex_value(entry) {
                    messages.push(message);
                }
            }
        }

        let id = id.unwrap_or_else(|| format!("codex-{}", now_ms()));
        let explicit_title = first_string(root, &["title", "name"]);
        let title = explicit_title
            .or_else(|| derive_title_from_messages(&messages))
            .unwrap_or_else(|| "Imported Codex session".into());

        let mut session = Self::new(id.clone(), title);
        session.engine = EngineKind::CodexCompatible;
        session.source = SessionSource::CodexDesktop;
        session.initiator = SessionInitiator::Imported;
        session.codex_thread_id = Some(id);
        session.raw_events = raw_events;
        session.messages = messages;
        if let Some(ts) = created_at_ms {
            session.created_at = ts;
        }
        if let Some(ts) = updated_at_ms {
            session.updated_at = ts;
        }
        Ok(session)
    }

    pub fn is_ephemeral_blank_skeleton(&self) -> bool {
        self.messages.is_empty()
            && !self.pinned
            && self.worktree_branch.is_none()
            && self.worktree_path.is_none()
            && self.remote_sandbox_id.is_none()
            && is_default_new_task_title(&self.title)
    }

    pub fn lifecycle_state(&self, has_external_draft: bool) -> SessionLifecycleState {
        if self.archived {
            SessionLifecycleState::Archived
        } else if !self.messages.is_empty()
            || self.pinned
            || self.worktree_branch.is_some()
            || self.worktree_path.is_some()
            || self.remote_sandbox_id.is_some()
            || !is_default_new_task_title(&self.title)
        {
            SessionLifecycleState::Committed
        } else if has_external_draft {
            SessionLifecycleState::Draft
        } else {
            SessionLifecycleState::EphemeralScratchpad
        }
    }

    pub fn should_include_in_persisted_summaries(&self, has_external_draft: bool) -> bool {
        !matches!(
            self.lifecycle_state(has_external_draft),
            SessionLifecycleState::EphemeralScratchpad
        )
    }

    pub fn export_codex_value(&self) -> Value {
        json!({
            "thread_id": self.codex_thread_id.as_ref().unwrap_or(&self.id),
            "title": self.title,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "messages": self.messages,
            "events": self.raw_events,
            "engine": self.engine,
            "source": self.source,
            "parent_session_id": self.parent_session_id,
        })
    }

    pub fn save_to_file(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        crate::paths::write_atomic_file_secure(path, json.as_bytes(), true)
            .with_context(|| format!("failed saving session file {}", path.display()))
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let session = serde_json::from_str(&content)?;
        Ok(session)
    }
}

pub fn is_default_new_task_title(title: &str) -> bool {
    matches!(
        title.trim().to_lowercase().as_str(),
        "" | "新建任务"
            | "新对话"
            | "新会话"
            | "new task"
            | "new conversation"
            | "new session"
            | "new thread"
            | "new chat"
    )
}

pub fn effective_session_initiator(
    initiator: SessionInitiator,
    initiator_label: Option<&str>,
    source: SessionSource,
    title: &str,
) -> (SessionInitiator, Option<String>) {
    let label = initiator_label
        .filter(|label| !label.trim().is_empty())
        .map(str::to_string);
    if initiator != SessionInitiator::User || label.is_some() {
        return (initiator, label);
    }
    let trimmed_title = title.trim_start();
    if let Some(name) = trimmed_title.strip_prefix("[Auto] ") {
        return (SessionInitiator::Automation, Some(name.trim().to_string()));
    }
    if let Some(name) = trimmed_title.strip_prefix("[Dry-Run] ") {
        return (
            SessionInitiator::Automation,
            Some(format!("{} (Dry-Run)", name.trim())),
        );
    }
    if trimmed_title.starts_with("[Arena #") {
        return (SessionInitiator::AgentDelegated, Some("Arena".into()));
    }
    if matches!(
        source,
        SessionSource::CodexDesktop | SessionSource::Imported
    ) {
        return (SessionInitiator::Imported, None);
    }
    if trimmed_title.starts_with("[CLI] ") || trimmed_title.starts_with("[RPC] ") {
        return (SessionInitiator::Automation, Some("CLI / RPC".into()));
    }
    (SessionInitiator::User, None)
}

fn now_ms() -> i64 {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    i64::try_from(ms).unwrap_or(i64::MAX)
}

fn first_string(value: &Value, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|name| value.get(*name).and_then(Value::as_str).map(str::to_string))
}

pub fn extract_codex_content_text(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    if let Some(text) = value.as_str() {
        return text.to_string();
    }
    if let Some(items) = value.as_array() {
        let mut parts = Vec::new();
        for item in items {
            if let Some(text) = item.as_str() {
                if !text.is_empty() {
                    parts.push(text.to_string());
                }
                continue;
            }
            let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
            if let Some(text) = item
                .get("text")
                .or_else(|| item.get("input_text"))
                .or_else(|| item.get("output_text"))
                .and_then(Value::as_str)
            {
                if !text.is_empty() {
                    parts.push(text.to_string());
                }
            } else if item_type.contains("image") {
                parts.push("[image]".to_string());
            }
        }
        return parts.join("\n");
    }
    if let Some(text) = value
        .get("text")
        .or_else(|| value.get("output"))
        .and_then(Value::as_str)
    {
        return text.to_string();
    }
    String::new()
}

pub fn parse_timestamp_ms(value: &Value) -> Option<i64> {
    if let Some(num) = value.as_i64() {
        return Some(if num.abs() < 100_000_000_000 {
            num * 1000
        } else {
            num
        });
    }
    if let Some(num) = value.as_f64() {
        if num.is_finite() {
            return Some(if num.abs() < 100_000_000_000.0 {
                (num * 1000.0).round() as i64
            } else {
                num.round() as i64
            });
        }
    }
    value.as_str().and_then(parse_iso8601_ms)
}

fn parse_iso8601_ms(raw: &str) -> Option<i64> {
    // Expected format: YYYY-MM-DDTHH:MM:SS(.fff...)Z
    let trimmed = raw.trim();
    let core = trimmed.strip_suffix('Z').unwrap_or(trimmed);
    let (date_part, time_part) = core.split_once('T')?;
    let mut date_iter = date_part.split('-');
    let year: i64 = date_iter.next()?.parse().ok()?;
    let month: i64 = date_iter.next()?.parse().ok()?;
    let day: i64 = date_iter.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let (hms, frac_str) = match time_part.split_once('.') {
        Some((hms, frac)) => (hms, Some(frac)),
        None => (time_part, None),
    };
    let mut hms_iter = hms.split(':');
    let hour: i64 = hms_iter.next()?.parse().ok()?;
    let minute: i64 = hms_iter.next()?.parse().ok()?;
    let second: i64 = hms_iter.next()?.parse().ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=60).contains(&second) {
        return None;
    }

    let millis: i64 = if let Some(frac) = frac_str {
        let digits: String = frac
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .take(3)
            .collect();
        if digits.is_empty() {
            0
        } else {
            let mut val: i64 = digits.parse().ok()?;
            for _ in digits.len()..3 {
                val *= 10;
            }
            val
        }
    } else {
        0
    };

    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + hour * 3_600 + minute * 60 + second) * 1000 + millis)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn derive_title_from_messages(messages: &[Message]) -> Option<String> {
    let first_user = messages
        .iter()
        .find(|m| m.role == Role::User && !m.content.trim().is_empty())?;
    let cleaned = crate::util::clean_session_title_text(&first_user.content, 60);
    if cleaned.is_empty() {
        return None;
    }
    let _ = truncate_chars;
    Some(cleaned)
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

fn is_injected_user_wrapper(payload: &Value, text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.starts_with("<environment_context>")
        || trimmed.starts_with("<permissions instructions>")
        || trimmed.starts_with("<INSTRUCTIONS>")
        || trimmed.starts_with("<collaboration_mode>")
    {
        return true;
    }
    if let Some(kinds) = payload
        .get("internal_chat_message_metadata_passthrough")
        .and_then(|m| m.get("content_item_kinds"))
        .and_then(Value::as_array)
    {
        if !kinds.is_empty()
            && kinds.iter().all(|k| {
                k.as_str().is_some_and(|s| {
                    matches!(
                        s,
                        "environment_context"
                            | "permissions"
                            | "agents_md"
                            | "developer_instructions"
                            | "user_instructions"
                            | "skill_instructions"
                    )
                })
            })
        {
            return true;
        }
    }
    false
}

fn parse_tool_arguments(raw: Option<&Value>) -> Value {
    match raw {
        Some(Value::String(s)) => {
            serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({ "raw": s }))
        }
        Some(other) => other.clone(),
        None => json!({}),
    }
}

fn output_indicates_error(payload: &Value, output_text: &str) -> bool {
    if payload.get("is_error").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    if let Ok(parsed) = serde_json::from_str::<Value>(output_text) {
        if let Some(code) = parsed
            .get("metadata")
            .and_then(|m| m.get("exit_code"))
            .or_else(|| parsed.get("exit_code"))
            .and_then(Value::as_i64)
        {
            return code != 0;
        }
    }
    false
}

fn message_from_rollout_response_item(
    payload: &Value,
    call_names: &mut HashMap<String, String>,
) -> Option<Message> {
    let kind = payload
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match kind {
        "message" => {
            let role = payload
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if matches!(role, "developer" | "system") {
                return None;
            }
            let text = extract_codex_content_text(payload.get("content"));
            if text.trim().is_empty() {
                return None;
            }
            if role == "user" {
                if is_injected_user_wrapper(payload, &text) {
                    return None;
                }
                Some(Message::user(text))
            } else {
                Some(Message::assistant(text))
            }
        }
        "function_call" => {
            let call_id = first_string(payload, &["call_id", "id"])
                .unwrap_or_else(|| format!("call-{}", now_ms()));
            let name = first_string(payload, &["name", "tool"]).unwrap_or_else(|| "tool".into());
            call_names.insert(call_id.clone(), name.clone());
            let call = crate::types::ToolCall {
                id: call_id,
                name,
                arguments: parse_tool_arguments(payload.get("arguments")),
            };
            let mut message = Message::assistant("");
            message.tool_calls = Some(vec![call]);
            Some(message)
        }
        "function_call_output" | "custom_tool_call_output" => {
            let call_id =
                first_string(payload, &["call_id", "tool_call_id", "id"]).unwrap_or_default();
            let name = first_string(payload, &["name", "tool"])
                .or_else(|| call_names.get(&call_id).cloned())
                .unwrap_or_else(|| "tool".into());
            let output = extract_codex_content_text(payload.get("output"));
            let is_error = output_indicates_error(payload, &output);
            Some(Message::tool_result(call_id, name, output, is_error))
        }
        "custom_tool_call" => {
            let call_id = first_string(payload, &["call_id", "id"])
                .unwrap_or_else(|| format!("call-{}", now_ms()));
            let name =
                first_string(payload, &["name", "tool"]).unwrap_or_else(|| "custom_tool".into());
            call_names.insert(call_id.clone(), name.clone());
            let arguments = payload
                .get("input")
                .map(|input| match input {
                    Value::String(s) => {
                        serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({ "input": s }))
                    }
                    other => json!({ "input": other }),
                })
                .unwrap_or_else(|| json!({}));
            let mut message = Message::assistant("");
            message.tool_calls = Some(vec![crate::types::ToolCall {
                id: call_id,
                name,
                arguments,
            }]);
            Some(message)
        }
        "reasoning" => {
            let mut summary_text = extract_codex_content_text(payload.get("summary"));
            if summary_text.trim().is_empty() {
                summary_text = extract_codex_content_text(payload.get("content"));
            }
            if summary_text.trim().is_empty() {
                return None;
            }
            let mut message = Message::assistant("");
            message.reasoning = Some(summary_text);
            Some(message)
        }
        "web_search_call" => {
            let call_id = first_string(payload, &["id", "call_id"])
                .unwrap_or_else(|| format!("search-{}", now_ms()));
            let query = payload
                .get("action")
                .and_then(|a| a.get("query"))
                .or_else(|| payload.get("query"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut message = Message::assistant("");
            message.tool_calls = Some(vec![crate::types::ToolCall {
                id: call_id,
                name: "web_search".into(),
                arguments: json!({ "query": query }),
            }]);
            Some(message)
        }
        _ => None,
    }
}

fn message_from_rollout_event_msg(payload: &Value) -> Option<Message> {
    let kind = payload
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match kind {
        "user_message" => {
            let text = payload
                .get("message")
                .or_else(|| payload.get("text"))
                .or_else(|| payload.get("content"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            (!text.trim().is_empty()).then(|| Message::user(text))
        }
        "agent_message" => {
            let text = payload
                .get("message")
                .or_else(|| payload.get("text"))
                .or_else(|| payload.get("content"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            (!text.trim().is_empty()).then(|| Message::assistant(text))
        }
        "agent_reasoning" => {
            let text = payload
                .get("text")
                .or_else(|| payload.get("message"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if text.trim().is_empty() {
                return None;
            }
            let mut message = Message::assistant("");
            message.reasoning = Some(text.to_string());
            Some(message)
        }
        "item_completed" => {
            let item = payload.get("item")?;
            let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
            match item_type {
                "userMessage" => {
                    let text = extract_codex_content_text(item.get("content"));
                    (!text.trim().is_empty()).then(|| Message::user(text))
                }
                "agentMessage" => {
                    let text = item.get("text").and_then(Value::as_str).unwrap_or_default();
                    (!text.trim().is_empty()).then(|| Message::assistant(text))
                }
                "reasoning" => {
                    let summary = extract_codex_content_text(item.get("summary"));
                    if summary.trim().is_empty() {
                        return None;
                    }
                    let mut message = Message::assistant("");
                    message.reasoning = Some(summary);
                    Some(message)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn message_from_codex_value(value: &Value) -> Option<Message> {
    let kind = value
        .get("type")
        .or_else(|| value.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let role = value
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let content = value
        .get("content")
        .or_else(|| value.get("text"))
        .or_else(|| value.get("output"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    match (kind, role) {
        ("tool_call", _) | ("function_call", _) => {
            let call = crate::types::ToolCall {
                id: first_string(value, &["id", "call_id"])
                    .unwrap_or_else(|| format!("call-{}", now_ms())),
                name: first_string(value, &["name", "tool"]).unwrap_or_else(|| "tool".into()),
                arguments: value.get("arguments").cloned().unwrap_or_else(|| json!({})),
            };
            let mut message = Message::assistant("");
            message.tool_calls = Some(vec![call]);
            Some(message)
        }
        ("tool_result", _) | ("function_result", _) => Some(Message::tool_result(
            first_string(value, &["tool_call_id", "call_id", "id"]).unwrap_or_default(),
            first_string(value, &["name", "tool"]).unwrap_or_else(|| "tool".into()),
            content,
            value
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )),
        (_, "system") => Some(Message::system(content)),
        (_, "user") | ("user_message", _) => Some(Message::user(content)),
        (_, "tool") => Some(Message::tool_result(
            first_string(value, &["tool_call_id", "call_id"]).unwrap_or_default(),
            first_string(value, &["name", "tool"]).unwrap_or_else(|| "tool".into()),
            content,
            value
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )),
        ("reasoning", _) => {
            let mut message = Message::assistant("");
            message.reasoning = Some(content.into());
            Some(message)
        }
        _ => Some(Message::assistant(content)),
    }
}

/// Strips trailing ` (Fork)`, ` (Fork #N)`, or localized fork suffixes from a session title.
pub fn strip_fork_title_suffix(title: &str) -> &str {
    let mut cur = title.trim_end();
    loop {
        if let Some(base) = cur
            .strip_suffix(" (Fork)")
            .or_else(|| cur.strip_suffix(" (分支)"))
        {
            cur = base.trim_end();
            continue;
        }
        if let Some(open_idx) = cur.rfind(" (Fork #").or_else(|| cur.rfind(" (分支 #")) {
            if let Some(rest) = cur[open_idx..].strip_suffix(')') {
                let num_part = rest
                    .trim_start_matches(" (Fork #")
                    .trim_start_matches(" (分支 #");
                if !num_part.is_empty() && num_part.chars().all(|c| c.is_ascii_digit()) {
                    cur = cur[..open_idx].trim_end();
                    continue;
                }
            }
        }
        break;
    }
    if cur.is_empty() {
        title.trim()
    } else {
        cur
    }
}

/// Computes an auto-numbered fork title (`Base (Fork)`, `Base (Fork #2)`, `Base (Fork #3)`)
/// that never produces nested `(Fork) (Fork)` suffixes or collides with existing sibling forks.
pub fn next_numbered_fork_title(
    source_title: &str,
    existing_titles: &[&str],
    is_chinese: bool,
) -> String {
    let base = strip_fork_title_suffix(source_title);
    let first_candidate = if is_chinese {
        format!("{base} (分支)")
    } else {
        format!("{base} (Fork)")
    };
    let exists = |cand: &str| existing_titles.iter().any(|t| t.trim() == cand);
    if !exists(&first_candidate) {
        return first_candidate;
    }
    let mut n = 2usize;
    loop {
        let cand = if is_chinese {
            format!("{base} (分支 #{n})")
        } else {
            format!("{base} (Fork #{n})")
        };
        if !exists(&cand) {
            return cand;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn next_numbered_fork_title_increments_cleanly_without_nesting() {
        let t1 = super::next_numbered_fork_title("Refactor router", &["Refactor router"], false);
        assert_eq!(t1, "Refactor router (Fork)");
        let t2 = super::next_numbered_fork_title(&t1, &["Refactor router", &t1], false);
        assert_eq!(t2, "Refactor router (Fork #2)");
        let t3 = super::next_numbered_fork_title(&t2, &["Refactor router", &t1, &t2], false);
        assert_eq!(t3, "Refactor router (Fork #3)");
        let zh1 = super::next_numbered_fork_title("重构网关 (分支)", &["重构网关 (分支)"], true);
        assert_eq!(zh1, "重构网关 (分支 #2)");
    }

    use super::*;

    #[test]
    fn imports_common_codex_messages_and_preserves_raw_items() {
        let session = Session::import_codex_json(
            r#"{
                "thread_id":"thread-1",
                "title":"Fix auth",
                "items":[
                    {"type":"user_message","content":"Implement login"},
                    {"type":"agent_message","content":"I will inspect the project."},
                    {"type":"tool_call","id":"call-1","name":"bash","arguments":{"command":"pwd"}},
                    {"type":"tool_result","tool_call_id":"call-1","name":"bash","output":"/workspace"}
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(session.source, SessionSource::CodexDesktop);
        assert_eq!(session.engine, EngineKind::CodexCompatible);
        assert_eq!(session.messages.len(), 4);
        assert_eq!(session.raw_events.len(), 4);
        assert_eq!(session.export_codex_value()["thread_id"], "thread-1");
    }

    #[test]
    fn fork_keeps_lineage_and_changes_runtime() {
        let session = Session::new("source", "Source");
        let fork = session.fork("fork", EngineKind::PiNative);
        assert_eq!(fork.parent_session_id.as_deref(), Some("source"));
        assert_eq!(fork.engine, EngineKind::PiNative);
        assert_eq!(fork.source, SessionSource::Pi);
    }

    #[test]
    fn new_and_legacy_sessions_use_the_compiled_default_engine() {
        let session = Session::new("default", "Default");
        assert_eq!(session.engine, EngineKind::default());
        assert_eq!(
            session.source,
            match session.engine {
                EngineKind::CodexCompatible => SessionSource::CodexHarness,
                EngineKind::PiNative => SessionSource::Pi,
            }
        );

        let legacy: Session = serde_json::from_str(r#"{"id":"legacy","title":"Legacy"}"#).unwrap();
        assert_eq!(legacy.engine, EngineKind::default());
        assert_eq!(
            legacy.source,
            match legacy.engine {
                EngineKind::CodexCompatible => SessionSource::CodexHarness,
                EngineKind::PiNative => SessionSource::Pi,
            }
        );
    }

    #[test]
    fn imports_codex_jsonl_exports_as_a_compatible_session() {
        let session = Session::import_codex_json(
            r#"{"type":"user_message","content":"hello"}
{"type":"agent_message","content":"world"}"#,
        )
        .unwrap();
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.raw_events.len(), 2);
    }

    #[test]
    fn imports_modern_codex_rollout_jsonl_envelopes_without_duplicating_event_msg() {
        let rollout = [
            r#"{"timestamp":"2026-12-01T10:00:00.000Z","type":"session_meta","payload":{"id":"thread-real-1","timestamp":"2026-12-01T10:00:00.000Z","cwd":"/workspace"}}"#,
            r#"{"timestamp":"2026-12-01T10:00:01.000Z","type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"system prompt"}]}}"#,
            r#"{"timestamp":"2026-12-01T10:00:01.100Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>hidden</environment_context>"}]}}"#,
            r#"{"timestamp":"2026-12-01T10:00:02.000Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Fix login bug"}]}}"#,
            r#"{"timestamp":"2026-12-01T10:00:03.000Z","type":"response_item","payload":{"type":"reasoning","summary":["Inspect auth module"]}}"#,
            r#"{"timestamp":"2026-12-01T10:00:04.000Z","type":"response_item","payload":{"type":"function_call","call_id":"call-9","name":"exec_command","arguments":"{\"cmd\":\"ls\"}"}}"#,
            r#"{"timestamp":"2026-12-01T10:00:05.000Z","type":"response_item","payload":{"type":"function_call_output","call_id":"call-9","output":"{\"output\":\"ok\",\"metadata\":{\"exit_code\":0}}"}}"#,
            r#"{"timestamp":"2026-12-01T10:00:06.000Z","type":"response_item","payload":{"type":"custom_tool_call","call_id":"call-10","name":"apply_patch","input":"*** Begin Patch"}}"#,
            r#"{"timestamp":"2026-12-01T10:00:07.000Z","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"call-10","output":"patched"}}"#,
            r#"{"timestamp":"2026-12-01T10:00:08.000Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done fixing login bug."}]}}"#,
            r#"{"timestamp":"2026-12-01T10:00:08.500Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"agentMessage","text":"Done fixing login bug."}}}"#,
        ]
        .join("\n");

        let session = Session::import_codex_json_with_options(&rollout, false).unwrap();
        assert_eq!(session.id, "thread-real-1");
        assert_eq!(session.codex_thread_id.as_deref(), Some("thread-real-1"));
        assert_eq!(session.title, "Fix login bug");
        assert!(session.raw_events.is_empty());
        assert_eq!(session.messages.len(), 7);
        assert_eq!(session.messages[0].role, Role::User);
        assert_eq!(session.messages[0].content, "Fix login bug");
        assert_eq!(
            session.messages[1].reasoning.as_deref(),
            Some("Inspect auth module")
        );
        let first_call = &session.messages[2].tool_calls.as_ref().unwrap()[0];
        assert_eq!(first_call.name, "exec_command");
        assert_eq!(first_call.arguments["cmd"], "ls");
        let first_res = session.messages[3].tool_result.as_ref().unwrap();
        assert_eq!(first_res.name, "exec_command");
        assert!(!first_res.is_error);
        assert_eq!(
            session.messages[4].tool_calls.as_ref().unwrap()[0].name,
            "apply_patch"
        );
        assert_eq!(
            session.messages[5].tool_result.as_ref().unwrap().name,
            "apply_patch"
        );
        assert_eq!(session.messages[6].content, "Done fixing login bug.");
        assert!(session.created_at > 0);
        assert!(session.updated_at >= session.created_at);
    }

    #[test]
    fn imports_event_msg_only_rollout_as_fallback() {
        let rollout = [
            r#"{"type":"session_meta","payload":{"id":"thread-legacy-1"}}"#,
            r#"{"type":"event_msg","payload":{"type":"user_message","message":"Hello legacy"}}"#,
            r#"{"type":"event_msg","payload":{"type":"agent_reasoning","text":"Thinking"}}"#,
            r#"{"type":"event_msg","payload":{"type":"agent_message","message":"Reply legacy"}}"#,
        ]
        .join("\n");

        let session = Session::import_codex_json(&rollout).unwrap();
        assert_eq!(session.id, "thread-legacy-1");
        assert_eq!(session.title, "Hello legacy");
        assert_eq!(session.messages.len(), 3);
        assert_eq!(session.messages[0].content, "Hello legacy");
        assert_eq!(session.messages[1].reasoning.as_deref(), Some("Thinking"));
        assert_eq!(session.messages[2].content, "Reply legacy");
        assert_eq!(session.raw_events.len(), 4);
    }

    #[test]
    fn message_branching_edit_regenerate_and_switch_preserves_branches() {
        let mut s = Session::new("s1", "Demo");
        s.messages.push(Message::user("first prompt"));
        s.messages.push(Message::assistant("first reply"));

        let active = s.fork_branch_at(0, vec![Message::user("edited prompt")]);
        assert_eq!(active, 1);
        assert_eq!(s.messages.len(), 1);
        assert_eq!(s.messages[0].content, "edited prompt");
        s.messages.push(Message::assistant("edited reply"));
        assert_eq!(s.branch_indicator(0), Some((2, 2)));

        let switched = s.switch_branch_at(0, -1).unwrap();
        assert_eq!(switched, (1, 2));
        assert_eq!(s.messages.len(), 2);
        assert_eq!(s.messages[0].content, "first prompt");
        assert_eq!(s.messages[1].content, "first reply");

        let back = s.switch_branch_at(0, 1).unwrap();
        assert_eq!(back, (2, 2));
        assert_eq!(s.messages[1].content, "edited reply");
    }

    #[test]
    fn default_new_task_titles_and_blank_skeletons_are_recognized() {
        for title in [
            "",
            "   ",
            "新建任务",
            "新对话",
            "新会话",
            "new task",
            "New Conversation",
            " new thread ",
            "NEW CHAT",
        ] {
            assert!(super::is_default_new_task_title(title), "{title:?}");
        }
        assert!(!super::is_default_new_task_title("Fix sidebar"));
        let blank = Session::new("blank", " 新建任务 ");
        assert!(blank.is_ephemeral_blank_skeleton());
        let mut with_message = blank.clone();
        with_message.messages.push(Message::user("hi"));
        assert!(!with_message.is_ephemeral_blank_skeleton());
        let mut pinned = blank.clone();
        pinned.pinned = true;
        assert!(!pinned.is_ephemeral_blank_skeleton());
        let mut worktree = blank.clone();
        worktree.worktree_branch = Some("feat".into());
        assert!(!worktree.is_ephemeral_blank_skeleton());
        let mut remote = blank.clone();
        remote.remote_sandbox_id = Some("sbx".into());
        assert!(!remote.is_ephemeral_blank_skeleton());
    }

    #[test]
    fn legacy_title_and_source_initiator_inference_is_stable() {
        assert_eq!(
            super::effective_session_initiator(
                SessionInitiator::User,
                None,
                SessionSource::Pi,
                "[Auto] Nightly Audit",
            ),
            (SessionInitiator::Automation, Some("Nightly Audit".into()))
        );
        assert_eq!(
            super::effective_session_initiator(
                SessionInitiator::User,
                None,
                SessionSource::Pi,
                "[Dry-Run] Nightly Audit",
            ),
            (
                SessionInitiator::Automation,
                Some("Nightly Audit (Dry-Run)".into())
            )
        );
        assert_eq!(
            super::effective_session_initiator(
                SessionInitiator::User,
                None,
                SessionSource::Pi,
                "[Arena #1/2] compare",
            ),
            (SessionInitiator::AgentDelegated, Some("Arena".into()))
        );
        assert_eq!(
            super::effective_session_initiator(
                SessionInitiator::User,
                None,
                SessionSource::CodexDesktop,
                "Imported thread",
            ),
            (SessionInitiator::Imported, None)
        );
        assert_eq!(
            super::effective_session_initiator(
                SessionInitiator::Automation,
                Some("Explicit"),
                SessionSource::Pi,
                "[Auto] Ignored",
            ),
            (SessionInitiator::Automation, Some("Explicit".into()))
        );
        assert_eq!(
            super::effective_session_initiator(
                SessionInitiator::User,
                None,
                SessionSource::Pi,
                "Normal chat",
            ),
            (SessionInitiator::User, None)
        );
        let imported = Session::from_codex_value(&serde_json::json!({
            "thread_id": "t-import",
            "items": [{"type": "user_message", "content": "hello"}]
        }))
        .unwrap();
        assert_eq!(imported.initiator, SessionInitiator::Imported);
    }

    #[test]
    fn save_to_file_is_atomic_and_cleans_temp_files() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pi_protocol_session_{nanos}"));
        let path = dir.join("sess.json");
        let mut s = Session::new("s-atomic", "Atomic Save");
        s.messages.push(Message::user("hello"));
        s.save_to_file(&path).unwrap();
        let loaded = Session::load_from_file(&path).unwrap();
        assert_eq!(loaded.id, "s-atomic");
        assert_eq!(loaded.messages.len(), 1);
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
