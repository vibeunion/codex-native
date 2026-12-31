use super::automations::{Automation, AutomationInboxItem, AutomationRunRecord};
use super::new_id;
use super::preferences::{Preferences, ProjectOverrides};
use super::usage::UsageLedgerEntry;
use anyhow::Context as _;
use cnx_runtime::{EngineKind, Session};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

const JOURNAL_COMPACT_MAX_BYTES: u64 = 512 * 1024;
pub(super) const JOURNAL_COMPACT_MAX_LINES: usize = 64;
const CANONICAL_CACHE_MAX_ENTRIES: usize = 2048;

fn lock_unpoisoned<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn remove_file_if_exists(path: &Path, label: &str, id: &str) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => tracing::warn!("Failed removing {label} for {id}: {err}"),
    }
}

fn recover_session_from_meta(
    id: &str,
    title: &str,
    updated_at: i64,
    meta: Option<&SavedDesktopMeta>,
    journal_path: &Path,
    tail_messages: &[(usize, cnx_runtime::Message)],
) -> Session {
    let mut session = Session::new(id, title);
    if let Some(summary) = meta.and_then(|m| m.session_summaries.get(id)) {
        session.created_at = summary.created_at;
        session.archived = summary.archived;
        session.pinned = summary.pinned;
        let (initiator, initiator_label) = summary.effective_initiator();
        session.initiator = initiator;
        session.initiator_label = initiator_label;
        session.worktree_branch = summary.worktree_branch.clone();
        session.git_branch = summary.git_branch.clone();
        session.model = summary.model.clone();
        session.cwd = summary.cwd.clone();
        session.codex_thread_id = summary.codex_thread_id.clone();
        session.tags = summary.tags.clone();
        session.sandbox_mode_override = summary.sandbox_mode_override.clone();
        session.policy_profile_override = summary.policy_profile_override.clone();
        session.package_scope = summary.package_scope.clone();
        session.approvals_reviewer_override = summary.approvals_reviewer_override.clone();
    }
    if journal_path.exists() {
        let _ = replay_session_journal(journal_path, &mut session);
    }
    session.updated_at = session.updated_at.max(updated_at);
    if !title.is_empty() {
        session.title = title.to_string();
    }
    for (seq_index, msg) in tail_messages {
        if *seq_index < session.messages.len() {
            session.messages[*seq_index] = msg.clone();
        } else {
            session.messages.push(msg.clone());
        }
    }
    restore_tool_result_contents(&mut session);
    session
}

fn should_compact_journal(journal_path: &Path, byte_len: u64) -> bool {
    if byte_len >= JOURNAL_COMPACT_MAX_BYTES {
        return true;
    }
    let Ok(file) = fs::File::open(journal_path) else {
        return false;
    };
    let mut reader = BufReader::new(file);
    let mut lines = 0usize;
    let mut buf = Vec::new();
    while lines < JOURNAL_COMPACT_MAX_LINES {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => lines += 1,
            Err(_) => break,
        }
    }
    lines >= JOURNAL_COMPACT_MAX_LINES
}

#[cfg(unix)]
type FileStamp = (u64, u64, u64, Option<std::time::SystemTime>);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived: bool,
    pub pinned: bool,
    pub message_count: usize,
    pub has_worktree: bool,
    #[serde(default)]
    pub has_changes: bool,
    #[serde(default)]
    pub has_errors: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_profile_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approvals_reviewer_override: Option<String>,
    #[serde(default)]
    pub source: cnx_runtime::SessionSource,
    #[serde(default)]
    pub initiator: cnx_runtime::SessionInitiator,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initiator_label: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_draft: bool,
}

impl SessionSummary {
    pub fn from_session(s: &Session) -> Self {
        let has_changes = s.messages.iter().any(|m| {
            m.tool_calls
                .iter()
                .flatten()
                .any(|c| matches!(c.name.as_str(), "write_file" | "edit_file"))
        });
        let has_errors = s
            .messages
            .iter()
            .any(|m| m.tool_result.as_ref().is_some_and(|r| r.is_error));
        let (initiator, initiator_label) = cnx_runtime::effective_session_initiator(
            s.initiator,
            s.initiator_label.as_deref(),
            s.source,
            &s.title,
        );
        Self {
            id: s.id.clone(),
            title: s.title.clone(),
            created_at: s.created_at,
            updated_at: s.updated_at,
            archived: s.archived,
            pinned: s.pinned,
            message_count: s.messages.len(),
            has_worktree: s.worktree_branch.is_some(),
            has_changes,
            has_errors,
            worktree_branch: s.worktree_branch.clone(),
            git_branch: s.git_branch.clone(),
            model: s.model.clone(),
            cwd: s.cwd.clone(),
            codex_thread_id: s.codex_thread_id.clone(),
            tags: s.tags.clone(),
            sandbox_mode_override: s.sandbox_mode_override.clone(),
            policy_profile_override: s.policy_profile_override.clone(),
            package_scope: s.package_scope.clone(),
            approvals_reviewer_override: s.approvals_reviewer_override.clone(),
            source: s.source,
            initiator,
            initiator_label,
            has_draft: false,
        }
    }

    pub fn effective_initiator(&self) -> (cnx_runtime::SessionInitiator, Option<String>) {
        cnx_runtime::effective_session_initiator(
            self.initiator,
            self.initiator_label.as_deref(),
            self.source,
            &self.title,
        )
    }
}

fn drafts_contain_payload(
    drafts: &HashMap<String, String>,
    draft_skills: &HashMap<String, Vec<String>>,
    draft_files: &HashMap<String, Vec<String>>,
    draft_images: &HashMap<String, Vec<cnx_runtime::ImageAttachment>>,
    session_id: &str,
) -> bool {
    drafts
        .get(session_id)
        .is_some_and(|draft| !draft.trim().is_empty())
        || draft_files
            .get(session_id)
            .is_some_and(|files| !files.is_empty())
        || draft_images
            .get(session_id)
            .is_some_and(|images| !images.is_empty())
        || draft_skills
            .get(session_id)
            .is_some_and(|skills| !skills.is_empty())
}

fn is_blank_skeleton_summary(summary: &SessionSummary, has_draft: bool) -> bool {
    summary.message_count == 0
        && !summary.pinned
        && !summary.has_worktree
        && summary.worktree_branch.is_none()
        && !has_draft
        && cnx_runtime::is_default_new_task_title(&summary.title)
}

fn filter_blank_skeleton_summaries(
    summaries: &mut HashMap<String, SessionSummary>,
    drafts: &HashMap<String, String>,
    draft_skills: &HashMap<String, Vec<String>>,
    draft_files: &HashMap<String, Vec<String>>,
    draft_images: &HashMap<String, Vec<cnx_runtime::ImageAttachment>>,
) {
    for (id, summary) in summaries.iter_mut() {
        let (eff_init, eff_label) = summary.effective_initiator();
        summary.initiator = eff_init;
        if summary.initiator_label.is_none() {
            summary.initiator_label = eff_label;
        }
        summary.has_draft =
            drafts_contain_payload(drafts, draft_skills, draft_files, draft_images, id);
    }
    summaries.retain(|_, summary| !is_blank_skeleton_summary(summary, summary.has_draft));
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedDesktopMeta {
    #[serde(default)]
    pub state_schema_version: u32,
    pub preferences: Preferences,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub session_summaries: HashMap<String, SessionSummary>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub session_files: HashMap<String, String>,
    pub task_states: HashMap<String, crate::task_state::TaskState>,
    pub active_id: String,
    pub drafts: HashMap<String, String>,
    #[serde(default)]
    pub draft_skills: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub draft_files: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub draft_images: HashMap<String, Vec<cnx_runtime::ImageAttachment>>,
    #[serde(default)]
    pub plan_mode_sessions: HashSet<String>,
    pub expanded_tools: HashSet<String>,
    pub automations: Vec<Automation>,
    #[serde(default)]
    pub automation_inbox: Vec<AutomationInboxItem>,
    #[serde(default)]
    pub automation_runs: Vec<AutomationRunRecord>,
    #[serde(default)]
    pub project_overrides: ProjectOverrides,
    #[serde(default)]
    pub approval_rules: Vec<cnx_runtime::ApprovalRule>,
    #[serde(default)]
    pub project_approval_rules: Vec<cnx_runtime::ApprovalRule>,
    #[serde(default)]
    pub lifecycle_hooks: Vec<cnx_runtime::HookConfig>,
    #[serde(default)]
    pub disabled_skills: HashSet<String>,
    #[serde(default)]
    pub usage_ledger: Vec<UsageLedgerEntry>,
    pub agentconfig_configurations: Vec<crate::agentconfig_sources::Configuration>,
}

impl SavedDesktopMeta {
    pub fn session_has_draft_payload(&self, session_id: &str) -> bool {
        drafts_contain_payload(
            &self.drafts,
            &self.draft_skills,
            &self.draft_files,
            &self.draft_images,
            session_id,
        )
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedDesktop {
    #[serde(default)]
    pub state_schema_version: u32,
    pub preferences: Preferences,
    pub sessions: HashMap<String, Session>,
    pub task_states: HashMap<String, crate::task_state::TaskState>,
    pub active_id: String,
    pub drafts: HashMap<String, String>,
    #[serde(default)]
    pub draft_skills: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub draft_files: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub draft_images: HashMap<String, Vec<cnx_runtime::ImageAttachment>>,
    #[serde(default)]
    pub plan_mode_sessions: HashSet<String>,
    pub expanded_tools: HashSet<String>,
    pub automations: Vec<Automation>,
    #[serde(default)]
    pub automation_inbox: Vec<AutomationInboxItem>,
    #[serde(default)]
    pub automation_runs: Vec<AutomationRunRecord>,
    #[serde(default)]
    pub project_overrides: ProjectOverrides,
    #[serde(default)]
    pub approval_rules: Vec<cnx_runtime::ApprovalRule>,
    #[serde(default)]
    pub project_approval_rules: Vec<cnx_runtime::ApprovalRule>,
    #[serde(default)]
    pub lifecycle_hooks: Vec<cnx_runtime::HookConfig>,
    #[serde(default)]
    pub disabled_skills: HashSet<String>,
    #[serde(default)]
    pub usage_ledger: Vec<UsageLedgerEntry>,
    pub agentconfig_configurations: Vec<crate::agentconfig_sources::Configuration>,
}
impl SavedDesktop {
    pub fn skip_missed_automations(&mut self, now: u64) {
        for job in &mut self.automations {
            if job.enabled && job.next_run <= now {
                job.next_run = job.next_run_after(now);
            }
        }
    }
}
pub struct Store {
    pub(super) path: PathBuf,
    fallback_paths: Vec<PathBuf>,
    pub(super) observed_revision: Mutex<Option<u64>>,
    #[cfg(unix)]
    observed_file_stamp: Mutex<Option<FileStamp>>,
    last_written_meta_hash: Mutex<Option<u64>>,
}

#[cfg(unix)]
fn current_file_stamp(path: &Path) -> Option<FileStamp> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino(), meta.len(), meta.modified().ok()))
}

fn hash_meta_bytes(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

#[derive(Deserialize)]
pub(super) struct StateRevision {
    #[serde(default)]
    pub(super) store_revision: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LoadedDesktopDoc {
    store_revision: u64,
    state_schema_version: u32,
    preferences: Preferences,
    sessions: HashMap<String, Session>,
    session_summaries: HashMap<String, SessionSummary>,
    session_files: HashMap<String, String>,
    task_states: HashMap<String, crate::task_state::TaskState>,
    active_id: String,
    drafts: HashMap<String, String>,
    draft_skills: HashMap<String, Vec<String>>,
    draft_files: HashMap<String, Vec<String>>,
    draft_images: HashMap<String, Vec<cnx_runtime::ImageAttachment>>,
    plan_mode_sessions: HashSet<String>,
    expanded_tools: HashSet<String>,
    automations: Vec<Automation>,
    automation_inbox: Vec<AutomationInboxItem>,
    automation_runs: Vec<AutomationRunRecord>,
    project_overrides: ProjectOverrides,
    approval_rules: Vec<cnx_runtime::ApprovalRule>,
    project_approval_rules: Vec<cnx_runtime::ApprovalRule>,
    lifecycle_hooks: Vec<cnx_runtime::HookConfig>,
    disabled_skills: HashSet<String>,
    usage_ledger: Vec<UsageLedgerEntry>,
    agentconfig_configurations: Vec<crate::agentconfig_sources::Configuration>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SummariesDoc {
    session_summaries: HashMap<String, SessionSummary>,
    session_files: HashMap<String, String>,
    sessions: HashMap<String, Session>,
    active_id: String,
    drafts: HashMap<String, String>,
    draft_skills: HashMap<String, Vec<String>>,
    draft_files: HashMap<String, Vec<String>>,
    draft_images: HashMap<String, Vec<cnx_runtime::ImageAttachment>>,
}

pub(super) enum StateLock {
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    File(fs::File),
    #[cfg(target_os = "windows")]
    NamedMutex(#[allow(dead_code)] win_state_lock::WindowsNamedMutex),
}

impl Drop for StateLock {
    fn drop(&mut self) {
        match self {
            Self::File(file) => {
                // A spawning child can briefly inherit the descriptor; close alone can delay release.
                let _ = file.unlock();
            }
            #[cfg(target_os = "windows")]
            Self::NamedMutex(_) => {}
        }
    }
}
#[derive(Serialize)]
struct CompactMessageRef<'a> {
    id: &'a str,
    role: cnx_runtime::Role,
    content: &'a str,
    #[serde(skip_serializing_if = "cnx_runtime::MessageSemanticKind::is_standard")]
    semantic_kind: cnx_runtime::MessageSemanticKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_signature: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    encrypted_reasoning: &'a Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: &'a Option<Vec<cnx_runtime::ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_result: &'a Option<cnx_runtime::ToolResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skills: &'a Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: &'a Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    images: &'a Option<Vec<cnx_runtime::ImageAttachment>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
    timestamp: i64,
}

#[derive(Serialize)]
struct CompactSessionRef<'a> {
    id: &'a str,
    title: &'a str,
    created_at: i64,
    updated_at: i64,
    messages: Vec<CompactMessageRef<'a>>,
    engine: EngineKind,
    source: cnx_runtime::SessionSource,
    initiator: cnx_runtime::SessionInitiator,
    #[serde(skip_serializing_if = "Option::is_none")]
    initiator_label: &'a Option<String>,
    codex_thread_id: &'a Option<String>,
    parent_session_id: &'a Option<String>,
    schema_version: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    raw_events: &'a Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    branch_points: &'a Vec<cnx_runtime::session::MessageBranchPoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree_path: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree_branch: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_branch: &'a Option<String>,
    pinned: bool,
    archived: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tags: &'a Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_sandbox_id: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_sandbox_endpoint: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_branch: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_provider: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    codex_project_id: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandbox_mode_override: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    policy_profile_override: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    package_scope: &'a Option<String>,
}

#[derive(Serialize)]
struct SessionJournalEntryRef<'a> {
    seq_index: usize,
    updated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    message: CompactMessageRef<'a>,
}

#[derive(Deserialize)]
struct SessionJournalEntry {
    seq_index: usize,
    updated_at: i64,
    #[serde(default)]
    title: Option<String>,
    message: cnx_runtime::Message,
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum SessionSaveOp {
    Full(Session),
    TailDelta {
        title: String,
        updated_at: i64,
        tail_messages: Vec<(usize, cnx_runtime::Message)>,
    },
}

fn replay_session_journal(journal_path: &Path, session: &mut Session) -> anyhow::Result<()> {
    let raw = match fs::read_to_string(journal_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    let lines: Vec<&str> = raw.lines().collect();
    for (line_idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<SessionJournalEntry>(trimmed) {
            Ok(entry) => {
                session.updated_at = session.updated_at.max(entry.updated_at);
                if let Some(title) = entry.title {
                    session.title = title;
                }
                if entry.seq_index < session.messages.len() {
                    session.messages[entry.seq_index] = entry.message;
                } else {
                    session.messages.push(entry.message);
                }
            }
            Err(err) => {
                if line_idx + 1 == lines.len() {
                    tracing::warn!(
                        "Ignoring partial trailing journal line in {}: {err}",
                        journal_path.display()
                    );
                    break;
                } else {
                    tracing::warn!(
                        "Skipping malformed journal line {} in {}: {err}",
                        line_idx + 1,
                        journal_path.display()
                    );
                }
            }
        }
    }
    restore_tool_result_contents(session);
    Ok(())
}

fn compact_message_ref(m: &cnx_runtime::Message) -> CompactMessageRef<'_> {
    let dedup_content = m.role == cnx_runtime::Role::Tool
        && m.tool_result
            .as_ref()
            .is_some_and(|r| r.output == m.content);
    CompactMessageRef {
        id: &m.id,
        role: m.role.clone(),
        content: if dedup_content { "" } else { &m.content },
        semantic_kind: m.effective_semantic_kind(),
        reasoning: &m.reasoning,
        reasoning_signature: &m.reasoning_signature,
        encrypted_reasoning: &m.encrypted_reasoning,
        reasoning_duration_ms: m.reasoning_duration_ms,
        tool_calls: &m.tool_calls,
        tool_result: &m.tool_result,
        skills: &m.skills,
        files: &m.files,
        images: &m.images,
        pinned: m.pinned,
        timestamp: m.timestamp,
    }
}

pub fn serialize_session_compact(session: &Session) -> anyhow::Result<Vec<u8>> {
    let messages = session.messages.iter().map(compact_message_ref).collect();
    let compact = CompactSessionRef {
        id: &session.id,
        title: &session.title,
        created_at: session.created_at,
        updated_at: session.updated_at,
        messages,
        engine: session.engine,
        source: session.source,
        initiator: session.initiator,
        initiator_label: &session.initiator_label,
        codex_thread_id: &session.codex_thread_id,
        parent_session_id: &session.parent_session_id,
        schema_version: session.schema_version,
        raw_events: &session.raw_events,
        branch_points: &session.branch_points,
        worktree_path: &session.worktree_path,
        worktree_branch: &session.worktree_branch,
        base_branch: &session.base_branch,
        pinned: session.pinned,
        archived: session.archived,
        tags: &session.tags,
        remote_sandbox_id: &session.remote_sandbox_id,
        remote_sandbox_endpoint: &session.remote_sandbox_endpoint,
        cwd: &session.cwd,
        git_branch: &session.git_branch,
        model: &session.model,
        model_provider: &session.model_provider,
        codex_project_id: &session.codex_project_id,
        sandbox_mode_override: &session.sandbox_mode_override,
        policy_profile_override: &session.policy_profile_override,
        package_scope: &session.package_scope,
    };
    Ok(serde_json::to_vec(&compact)?)
}

fn restore_tool_result_contents(session: &mut Session) {
    for msg in &mut session.messages {
        if msg.role == cnx_runtime::Role::Tool && msg.content.is_empty() {
            if let Some(tr) = &msg.tool_result {
                if !tr.output.is_empty() {
                    msg.content = tr.output.clone();
                }
            }
        }
    }
}

pub fn deserialize_session_compact(bytes: &[u8]) -> anyhow::Result<Session> {
    let mut session: Session = serde_json::from_slice(bytes)?;
    restore_tool_result_contents(&mut session);
    Ok(session)
}

pub type LoadedMetadataAndActive = (
    SavedDesktopMeta,
    Option<Session>,
    HashMap<String, Session>,
    HashSet<String>,
);

fn read_desktop_revision(path: &Path) -> Option<u64> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<StateRevision>(&bytes)
        .ok()
        .map(|rev| rev.store_revision)
}

fn is_permission_denied_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            io.kind() == std::io::ErrorKind::PermissionDenied
                || matches!(io.raw_os_error(), Some(5))
        })
    })
}

impl Store {
    pub fn for_path(path: PathBuf) -> Self {
        Self {
            path,
            fallback_paths: Vec::new(),
            observed_revision: Mutex::new(None),
            #[cfg(unix)]
            observed_file_stamp: Mutex::new(None),
            last_written_meta_hash: Mutex::new(None),
        }
    }

    fn raw_str_fnv1a_hex(raw: &str) -> String {
        let hash = raw.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
        format!("{hash:016x}")
    }

    pub fn workspace_hash_hex(workspace: &Path) -> String {
        // Fixed FNV-1a over normalized non-verbatim path prevents duplicate hashes on Windows.
        let norm = normalize_workspace_identity_path(workspace);
        Self::raw_str_fnv1a_hex(&norm.to_string_lossy())
    }

    fn legacy_workspace_hash_variants(workspace: &Path) -> Vec<String> {
        let primary = Self::workspace_hash_hex(workspace);
        let raw = workspace.to_string_lossy().to_string();
        let norm = normalize_workspace_identity_path(workspace)
            .to_string_lossy()
            .to_string();
        let mut variants = Vec::new();
        let mut push_hash = |s: &str| {
            if s.is_empty() {
                return;
            }
            let h = Self::raw_str_fnv1a_hex(s);
            if h != primary && !variants.contains(&h) {
                variants.push(h);
            }
        };
        push_hash(&raw);
        push_hash(&norm);
        if norm.as_bytes().get(1) == Some(&b':') {
            let win_bs = norm.replace('/', "\\");
            let win_fs = norm.replace('\\', "/");
            push_hash(&win_bs);
            push_hash(&win_fs);
            push_hash(&format!(r"\\?\{win_bs}"));
            let lower_drive = {
                let mut ch = win_bs.chars();
                match ch.next() {
                    Some(c) => format!("{}{}", c.to_ascii_lowercase(), ch.as_str()),
                    None => win_bs.clone(),
                }
            };
            push_hash(&lower_drive);
            push_hash(&format!(r"\\?\{lower_drive}"));
            push_hash(&lower_drive.replace('\\', "/"));
        } else if let Some(unc) = norm.strip_prefix(r"\\") {
            push_hash(&format!(r"\\?\UNC\{unc}"));
        }
        variants
    }

    fn merge_legacy_workspace_dirs_into(root: &Path, workspace: &Path, dst_ws_dir: &Path) {
        let variants = Self::legacy_workspace_hash_variants(workspace);
        if variants.is_empty() {
            return;
        }
        for legacy_hash in variants {
            let legacy_dir = root.join(&legacy_hash);
            if legacy_dir == dst_ws_dir || !legacy_dir.is_dir() {
                continue;
            }
            let legacy_json = legacy_dir.join("desktop.json");
            let dst_json = dst_ws_dir.join("desktop.json");
            if !dst_json.is_file() {
                let _ = cnx_protocol::paths::migrate_workspace_state_dir(&legacy_dir, dst_ws_dir);
                continue;
            }
            let legacy_sessions_dir = legacy_dir.join("sessions");
            let dst_sessions_dir = dst_ws_dir.join("sessions");
            if legacy_sessions_dir.is_dir() && fs::create_dir_all(&dst_sessions_dir).is_ok() {
                if let Ok(entries) = fs::read_dir(&legacy_sessions_dir) {
                    for entry in entries.flatten() {
                        let src_file = entry.path();
                        if !src_file.is_file() {
                            continue;
                        }
                        let dst_file = dst_sessions_dir.join(entry.file_name());
                        if !dst_file.exists() {
                            let _ = fs::copy(&src_file, &dst_file);
                        }
                    }
                }
            }
            if let (Ok(dst_bytes), Ok(leg_bytes)) = (fs::read(&dst_json), fs::read(&legacy_json)) {
                if let (Ok(mut dst_val), Ok(leg_val)) = (
                    serde_json::from_slice::<serde_json::Value>(&dst_bytes),
                    serde_json::from_slice::<serde_json::Value>(&leg_bytes),
                ) {
                    let mut changed = false;
                    for map_key in [
                        "sessions",
                        "session_summaries",
                        "session_files",
                        "task_states",
                        "drafts",
                    ] {
                        if let Some(leg_obj) = leg_val.get(map_key).and_then(|v| v.as_object()) {
                            if leg_obj.is_empty() {
                                continue;
                            }
                            if dst_val.get(map_key).is_none() {
                                dst_val[map_key] = serde_json::json!({});
                            }
                            if let Some(dst_obj) =
                                dst_val.get_mut(map_key).and_then(|v| v.as_object_mut())
                            {
                                for (k, v) in leg_obj {
                                    if !dst_obj.contains_key(k) {
                                        dst_obj.insert(k.clone(), v.clone());
                                        changed = true;
                                    }
                                }
                            }
                        }
                    }
                    if changed {
                        if let Ok(encoded) = serde_json::to_vec_pretty(&dst_val) {
                            let _ = write_atomic_file(dst_ws_dir, &dst_json, &encoded, false);
                        }
                    }
                }
            }
        }
    }

    pub fn for_workspace(workspace: &Path) -> Self {
        let root = state_root();
        let fallback_roots = cnx_protocol::paths::default_fallback_managed_data_dirs(&root);
        let refs: Vec<&Path> = fallback_roots.iter().map(PathBuf::as_path).collect();
        Self::for_workspace_with_fallbacks(&root, &refs, workspace)
    }

    pub fn for_workspace_with_fallback(
        root: &Path,
        fallback_root: Option<&Path>,
        workspace: &Path,
    ) -> Self {
        match fallback_root {
            Some(fb) => Self::for_workspace_with_fallbacks(root, &[fb], workspace),
            None => Self::for_workspace_with_fallbacks(root, &[], workspace),
        }
    }

    pub fn for_workspace_with_fallbacks(
        root: &Path,
        fallback_roots: &[&Path],
        workspace: &Path,
    ) -> Self {
        let hash_hex = Self::workspace_hash_hex(workspace);
        let primary_ws_dir = root.join(&hash_hex);
        Self::merge_legacy_workspace_dirs_into(root, workspace, &primary_ws_dir);
        let primary_json = primary_ws_dir.join("desktop.json");
        let mut candidates: Vec<(PathBuf, PathBuf)> = Vec::new();
        for fb_root in fallback_roots {
            if *fb_root == root || fb_root.as_os_str().is_empty() {
                continue;
            }
            let ws_dir = fb_root.join(&hash_hex);
            let json = ws_dir.join("desktop.json");
            if json != primary_json && !candidates.iter().any(|(_, existing)| existing == &json) {
                candidates.push((ws_dir, json));
            }
        }
        if candidates.is_empty() {
            return Self::for_path(primary_json);
        }

        if !cnx_protocol::paths::is_workspace_state_dir_writable(&primary_ws_dir) {
            for (idx, (fb_ws_dir, fb_json)) in candidates.iter().enumerate() {
                if cnx_protocol::paths::migrate_workspace_state_dir(&primary_ws_dir, fb_ws_dir)
                    && cnx_protocol::paths::is_workspace_state_dir_writable(fb_ws_dir)
                {
                    for (earlier_ws_dir, _) in &candidates[..idx] {
                        if earlier_ws_dir.is_dir() {
                            let _ = cnx_protocol::paths::migrate_workspace_state_dir(
                                earlier_ws_dir,
                                fb_ws_dir,
                            );
                        }
                    }
                    let mut store = Self::for_path(fb_json.clone());
                    store.fallback_paths = candidates[idx + 1..]
                        .iter()
                        .map(|(_, j)| j.clone())
                        .collect();
                    return store;
                }
            }
        } else {
            // Keep using the highest-revision writable fallback store (including LocalLow)
            // if it holds newer state than primary so restarts after Low-IL repair never lose chats.
            let mut best_rev = read_desktop_revision(&primary_json);
            let mut chosen_idx: Option<usize> = None;
            for (idx, (fb_ws_dir, fb_json)) in candidates.iter().enumerate() {
                if fb_json.is_file()
                    && cnx_protocol::paths::is_workspace_state_dir_writable(fb_ws_dir)
                {
                    let fb_rev = read_desktop_revision(fb_json);
                    if fb_rev.is_some() && (best_rev.is_none() || fb_rev > best_rev) {
                        best_rev = fb_rev;
                        chosen_idx = Some(idx);
                    }
                }
            }
            if let Some(idx) = chosen_idx {
                let mut store = Self::for_path(candidates[idx].1.clone());
                store.fallback_paths = candidates
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != idx)
                    .map(|(_, (_, j))| j.clone())
                    .collect();
                return store;
            }
        }

        let mut store = Self::for_path(primary_json);
        store.fallback_paths = candidates.into_iter().map(|(_, j)| j).collect();
        store
    }

    /// Migrates this store to the next user-writable fallback directory in its chain when a
    /// runtime save hits `PermissionDenied` (`os error 5` on Windows) due to ACLs or Low-IL MIC.
    pub fn try_migrate_to_fallback_on_permission_error(&mut self, err: &anyhow::Error) -> bool {
        if !is_permission_denied_error(err) {
            return false;
        }
        while !self.fallback_paths.is_empty() {
            let fallback_path = self.fallback_paths.remove(0);
            if fallback_path == self.path {
                continue;
            }
            let (Some(src_ws_dir), Some(dst_ws_dir)) = (self.path.parent(), fallback_path.parent())
            else {
                continue;
            };
            if !cnx_protocol::paths::migrate_workspace_state_dir(src_ws_dir, dst_ws_dir)
                || !cnx_protocol::paths::is_workspace_state_dir_writable(dst_ws_dir)
            {
                continue;
            }
            tracing::warn!(
                "Migrating desktop state store from {} to {} after permission error: {err:#}",
                self.path.display(),
                fallback_path.display()
            );
            self.path = fallback_path;
            #[cfg(unix)]
            {
                *lock_unpoisoned(&self.observed_file_stamp) = None;
            }
            *lock_unpoisoned(&self.last_written_meta_hash) = None;
            if let Ok(rev) = self.disk_revision() {
                *lock_unpoisoned(&self.observed_revision) = rev;
            }
            return true;
        }
        false
    }

    pub fn for_workspace_in_root(root: &Path, workspace: &Path) -> Self {
        let hash_hex = Self::workspace_hash_hex(workspace);
        let ws_dir = root.join(&hash_hex);
        Self::merge_legacy_workspace_dirs_into(root, workspace, &ws_dir);
        Self::for_path(ws_dir.join("desktop.json"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn state_dir(&self) -> PathBuf {
        self.path.parent().expect("state parent").to_path_buf()
    }

    pub fn session_filename(session_id: &str) -> String {
        let hash = session_id
            .bytes()
            .fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        format!("{hash:016x}.json")
    }

    pub fn session_journal_filename(session_id: &str) -> String {
        let hash = session_id
            .bytes()
            .fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        format!("{hash:016x}.jsonl")
    }

    fn load_external_session_by_name(
        sessions_dir: &Path,
        session_id: &str,
        filename: &str,
    ) -> anyhow::Result<Option<Session>> {
        let session_path = sessions_dir.join(filename);
        let mut session = match fs::read(&session_path) {
            Ok(bytes) => deserialize_session_compact(&bytes).with_context(|| {
                format!("Failed to parse session file {}", session_path.display())
            })?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let journal_path = sessions_dir.join(Self::session_journal_filename(session_id));
        replay_session_journal(&journal_path, &mut session)?;
        Ok(Some(session))
    }

    pub fn load_session_from_dir(
        sessions_dir: &Path,
        session_id: &str,
    ) -> anyhow::Result<Option<Session>> {
        Self::load_external_session_by_name(
            sessions_dir,
            session_id,
            &Self::session_filename(session_id),
        )
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.path.parent().expect("state parent").join("sessions")
    }

    pub fn load(&self) -> anyhow::Result<SavedDesktop> {
        self.load_with_externalized().map(|(saved, _)| saved)
    }

    pub fn load_with_externalized(&self) -> anyhow::Result<(SavedDesktop, HashSet<String>)> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let doc: LoadedDesktopDoc = serde_json::from_slice(&bytes)?;
                *lock_unpoisoned(&self.observed_revision) = Some(doc.store_revision);
                #[cfg(unix)]
                {
                    *lock_unpoisoned(&self.observed_file_stamp) = current_file_stamp(&self.path);
                }
                let mut sessions = doc.sessions;
                let mut externalized = HashSet::new();
                let sessions_dir = self.sessions_dir();
                for (id, filename) in &doc.session_files {
                    if sessions.contains_key(id) {
                        continue;
                    }
                    let is_safe_name = Path::new(filename)
                        .file_name()
                        .is_some_and(|name| name == OsStr::new(filename.as_str()));
                    if !is_safe_name {
                        tracing::warn!("Ignoring invalid session filename {filename}");
                        continue;
                    }
                    match Self::load_external_session_by_name(&sessions_dir, id, filename) {
                        Ok(Some(session)) => {
                            sessions.insert(id.clone(), session);
                            externalized.insert(id.clone());
                        }
                        Ok(None) => {
                            tracing::warn!(
                                "Missing externalized session file {}",
                                sessions_dir.join(filename).display()
                            );
                        }
                        Err(err) => return Err(err),
                    }
                }
                let mut saved = SavedDesktop {
                    state_schema_version: doc.state_schema_version,
                    preferences: doc.preferences,
                    sessions,
                    task_states: doc.task_states,
                    active_id: doc.active_id,
                    drafts: doc.drafts,
                    draft_skills: doc.draft_skills,
                    draft_files: doc.draft_files,
                    draft_images: doc.draft_images,
                    plan_mode_sessions: doc.plan_mode_sessions,
                    expanded_tools: doc.expanded_tools,
                    automations: doc.automations,
                    automation_inbox: doc.automation_inbox,
                    automation_runs: doc.automation_runs,
                    project_overrides: doc.project_overrides,
                    approval_rules: doc.approval_rules,
                    project_approval_rules: doc.project_approval_rules,
                    lifecycle_hooks: doc.lifecycle_hooks,
                    disabled_skills: doc.disabled_skills,
                    usage_ledger: doc.usage_ledger,
                    agentconfig_configurations: doc.agentconfig_configurations,
                };
                let _ = super::migrations::migrate_saved_desktop_in_place(&mut saved);
                Ok((saved, externalized))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                *lock_unpoisoned(&self.observed_revision) = None;
                #[cfg(unix)]
                {
                    *lock_unpoisoned(&self.observed_file_stamp) = None;
                }
                *lock_unpoisoned(&self.last_written_meta_hash) = None;
                Ok((SavedDesktop::default(), HashSet::new()))
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn load_session(&self, session_id: &str) -> anyhow::Result<Option<Session>> {
        Self::load_session_from_dir(&self.sessions_dir(), session_id)
    }

    pub fn load_metadata_and_active(&self) -> anyhow::Result<LoadedMetadataAndActive> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let mut doc: LoadedDesktopDoc = serde_json::from_slice(&bytes)?;
                *lock_unpoisoned(&self.observed_revision) = Some(doc.store_revision);
                #[cfg(unix)]
                {
                    *lock_unpoisoned(&self.observed_file_stamp) = current_file_stamp(&self.path);
                }

                if !doc.sessions.is_empty() {
                    for session in doc.sessions.values_mut() {
                        restore_tool_result_contents(session);
                    }
                    let mut summaries = doc.session_summaries;
                    let mut files = doc.session_files;
                    for (id, session) in &doc.sessions {
                        summaries
                            .entry(id.clone())
                            .or_insert_with(|| SessionSummary::from_session(session));
                        files
                            .entry(id.clone())
                            .or_insert_with(|| Self::session_filename(id));
                    }
                    let mut meta = SavedDesktopMeta {
                        state_schema_version: doc.state_schema_version,
                        preferences: doc.preferences,
                        session_summaries: summaries,
                        session_files: files,
                        task_states: doc.task_states,
                        active_id: doc.active_id,
                        drafts: doc.drafts,
                        draft_skills: doc.draft_skills,
                        draft_files: doc.draft_files,
                        draft_images: doc.draft_images,
                        plan_mode_sessions: doc.plan_mode_sessions,
                        expanded_tools: doc.expanded_tools,
                        automations: doc.automations,
                        automation_inbox: doc.automation_inbox,
                        automation_runs: doc.automation_runs,
                        project_overrides: doc.project_overrides,
                        approval_rules: doc.approval_rules,
                        project_approval_rules: doc.project_approval_rules,
                        lifecycle_hooks: doc.lifecycle_hooks,
                        disabled_skills: doc.disabled_skills,
                        usage_ledger: doc.usage_ledger,
                        agentconfig_configurations: doc.agentconfig_configurations,
                    };
                    let _ = super::migrations::migrate_desktop_meta_in_place(
                        &mut meta,
                        None,
                        &mut doc.sessions,
                    );
                    return Ok((meta, None, doc.sessions, HashSet::new()));
                }

                let target_active_id = if !doc.active_id.is_empty()
                    && doc.session_files.contains_key(&doc.active_id)
                {
                    Some(doc.active_id.clone())
                } else {
                    doc.session_summaries
                        .values()
                        .filter(|s| doc.session_files.contains_key(&s.id))
                        .max_by_key(|s| s.updated_at)
                        .map(|s| s.id.clone())
                };
                let active_session = match target_active_id {
                    Some(id) => {
                        let filename = &doc.session_files[&id];
                        let is_safe_name = Path::new(filename)
                            .file_name()
                            .is_some_and(|name| name == OsStr::new(filename.as_str()));
                        if is_safe_name {
                            let sessions_dir = self.sessions_dir();
                            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                Self::load_external_session_by_name(&sessions_dir, &id, filename)
                            })) {
                                Ok(Ok(Some(sess))) => Some(sess),
                                Ok(Ok(None)) => {
                                    tracing::warn!(
                                        "Missing active session file {}",
                                        sessions_dir.join(filename).display()
                                    );
                                    None
                                }
                                Ok(Err(err)) => {
                                    tracing::warn!(
                                        "Corrupt active session file {} ({err:#}); falling back to fresh session while preserving history files",
                                        sessions_dir.join(filename).display()
                                    );
                                    None
                                }
                                Err(_) => {
                                    tracing::error!(
                                        "Panicked while restoring active session file {}; falling back to fresh session while preserving history files",
                                        sessions_dir.join(filename).display()
                                    );
                                    None
                                }
                            }
                        } else {
                            None
                        }
                    }
                    None => None,
                };
                let mut active_session = active_session;
                let externalized: HashSet<String> = doc.session_files.keys().cloned().collect();
                self.reconcile_summaries_with_external_sessions(
                    &mut doc.session_summaries,
                    &doc.session_files,
                );
                let mut meta = SavedDesktopMeta {
                    state_schema_version: doc.state_schema_version,
                    preferences: doc.preferences,
                    session_summaries: doc.session_summaries,
                    session_files: doc.session_files,
                    task_states: doc.task_states,
                    active_id: doc.active_id,
                    drafts: doc.drafts,
                    draft_skills: doc.draft_skills,
                    draft_files: doc.draft_files,
                    draft_images: doc.draft_images,
                    plan_mode_sessions: doc.plan_mode_sessions,
                    expanded_tools: doc.expanded_tools,
                    automations: doc.automations,
                    automation_inbox: doc.automation_inbox,
                    automation_runs: doc.automation_runs,
                    project_overrides: doc.project_overrides,
                    approval_rules: doc.approval_rules,
                    project_approval_rules: doc.project_approval_rules,
                    lifecycle_hooks: doc.lifecycle_hooks,
                    disabled_skills: doc.disabled_skills,
                    usage_ledger: doc.usage_ledger,
                    agentconfig_configurations: doc.agentconfig_configurations,
                };
                let mut empty_inline = HashMap::new();
                let _ = super::migrations::migrate_desktop_meta_in_place(
                    &mut meta,
                    active_session.as_mut(),
                    &mut empty_inline,
                );
                Ok((meta, active_session, empty_inline, externalized))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                *lock_unpoisoned(&self.observed_revision) = None;
                #[cfg(unix)]
                {
                    *lock_unpoisoned(&self.observed_file_stamp) = None;
                }
                *lock_unpoisoned(&self.last_written_meta_hash) = None;
                Ok((
                    SavedDesktopMeta::default(),
                    None,
                    HashMap::new(),
                    HashSet::new(),
                ))
            }
            Err(error) => Err(error.into()),
        }
    }

    fn reconcile_summaries_with_external_sessions(
        &self,
        summaries: &mut HashMap<String, SessionSummary>,
        session_files: &HashMap<String, String>,
    ) {
        let sessions_dir = self.sessions_dir();
        if !sessions_dir.is_dir() {
            return;
        }
        for (id, filename) in session_files {
            let is_safe_name = Path::new(filename)
                .file_name()
                .is_some_and(|name| name == OsStr::new(filename.as_str()));
            if !is_safe_name {
                continue;
            }
            let has_journal = sessions_dir
                .join(Self::session_journal_filename(id))
                .is_file();
            let stale_zero_summary = summaries.get(id).is_none_or(|s| s.message_count == 0)
                && fs::metadata(sessions_dir.join(filename))
                    .map(|m| m.len() > 340)
                    .unwrap_or(false);
            if !has_journal && !stale_zero_summary {
                continue;
            }
            if let Ok(Some(replayed)) =
                Self::load_external_session_by_name(&sessions_dir, id, filename)
            {
                if !replayed.messages.is_empty() || !summaries.contains_key(id) {
                    summaries.insert(id.clone(), SessionSummary::from_session(&replayed));
                }
            }
        }
    }

    pub fn load_session_summaries(&self) -> anyhow::Result<Vec<SessionSummary>> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let mut doc: SummariesDoc = serde_json::from_slice(&bytes)?;
                if !doc.session_summaries.is_empty() || !doc.session_files.is_empty() {
                    self.reconcile_summaries_with_external_sessions(
                        &mut doc.session_summaries,
                        &doc.session_files,
                    );
                    filter_blank_skeleton_summaries(
                        &mut doc.session_summaries,
                        &doc.drafts,
                        &doc.draft_skills,
                        &doc.draft_files,
                        &doc.draft_images,
                    );
                    Ok(doc.session_summaries.into_values().collect())
                } else {
                    let summaries: Vec<SessionSummary> = doc
                        .sessions
                        .values()
                        .map(SessionSummary::from_session)
                        .filter(|summary| {
                            !is_blank_skeleton_summary(
                                summary,
                                drafts_contain_payload(
                                    &doc.drafts,
                                    &doc.draft_skills,
                                    &doc.draft_files,
                                    &doc.draft_images,
                                    &summary.id,
                                ),
                            )
                        })
                        .collect();
                    Ok(summaries)
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, state: &SavedDesktop) -> anyhow::Result<()> {
        let mut session_summaries = HashMap::with_capacity(state.sessions.len());
        let mut session_files = HashMap::with_capacity(state.sessions.len());
        let mut expected_files = HashSet::with_capacity(state.sessions.len());
        for (id, session) in &state.sessions {
            let filename = Self::session_filename(id);
            expected_files.insert(filename.clone());
            session_files.insert(id.clone(), filename);
            let has_draft = drafts_contain_payload(
                &state.drafts,
                &state.draft_skills,
                &state.draft_files,
                &state.draft_images,
                id,
            );
            if session.should_include_in_persisted_summaries(has_draft) {
                let mut summary = SessionSummary::from_session(session);
                summary.has_draft = has_draft;
                session_summaries.insert(id.clone(), summary);
            }
        }
        let meta = SavedDesktopMeta {
            state_schema_version: super::migrations::CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
            preferences: state.preferences.clone(),
            session_summaries,
            session_files,
            task_states: state.task_states.clone(),
            active_id: state.active_id.clone(),
            drafts: state.drafts.clone(),
            draft_skills: state.draft_skills.clone(),
            draft_files: state.draft_files.clone(),
            draft_images: state.draft_images.clone(),
            plan_mode_sessions: state.plan_mode_sessions.clone(),
            expanded_tools: state.expanded_tools.clone(),
            automations: state.automations.clone(),
            automation_inbox: state.automation_inbox.clone(),
            automation_runs: state.automation_runs.clone(),
            project_overrides: state.project_overrides.clone(),
            approval_rules: state.approval_rules.clone(),
            project_approval_rules: state.project_approval_rules.clone(),
            lifecycle_hooks: state.lifecycle_hooks.clone(),
            disabled_skills: state.disabled_skills.clone(),
            usage_ledger: state.usage_ledger.clone(),
            agentconfig_configurations: state.agentconfig_configurations.clone(),
        };
        let full_ops: HashMap<String, SessionSaveOp> = state
            .sessions
            .iter()
            .map(|(id, s)| (id.clone(), SessionSaveOp::Full(s.clone())))
            .collect();
        self.save_delta_ops_inner(
            Some(&meta),
            &full_ops,
            &HashSet::new(),
            Some(&expected_files),
        )
    }

    pub fn save_delta(
        &self,
        meta: &SavedDesktopMeta,
        dirty_sessions: &HashMap<String, Session>,
        removed_session_ids: &HashSet<String>,
    ) -> anyhow::Result<()> {
        let ops: HashMap<String, SessionSaveOp> = dirty_sessions
            .iter()
            .map(|(id, s)| (id.clone(), SessionSaveOp::Full(s.clone())))
            .collect();
        self.save_delta_ops(meta, &ops, removed_session_ids)
    }

    pub fn save_delta_ops(
        &self,
        meta: &SavedDesktopMeta,
        dirty_ops: &HashMap<String, SessionSaveOp>,
        removed_session_ids: &HashSet<String>,
    ) -> anyhow::Result<()> {
        self.save_delta_ops_inner(Some(meta), dirty_ops, removed_session_ids, None)
    }

    pub fn save_session_ops_only(
        &self,
        dirty_ops: &HashMap<String, SessionSaveOp>,
        removed_session_ids: &HashSet<String>,
    ) -> anyhow::Result<()> {
        self.save_delta_ops_inner(None, dirty_ops, removed_session_ids, None)
    }

    fn save_delta_ops_inner(
        &self,
        meta: Option<&SavedDesktopMeta>,
        dirty_ops: &HashMap<String, SessionSaveOp>,
        removed_session_ids: &HashSet<String>,
        prune_expected_json: Option<&HashSet<String>>,
    ) -> anyhow::Result<()> {
        let parent = self.path.parent().expect("state parent");
        fs::create_dir_all(parent)?;
        ensure_private_writable_state_dir(parent)?;
        let _lock = self.lock_state()?;
        let disk_revision = self.disk_revision()?;
        let observed = *lock_unpoisoned(&self.observed_revision);
        if meta.is_some() && disk_revision != observed {
            anyhow::bail!("本地状态已被其他实例更新，请重新打开 / State changed in another instance; reopen before saving");
        }
        let revision = disk_revision
            .unwrap_or(0)
            .checked_add(1)
            .context("Desktop state revision exhausted")?;

        let sessions_dir = self.sessions_dir();
        if !dirty_ops.is_empty() {
            fs::create_dir_all(&sessions_dir)?;
            ensure_private_writable_state_dir(&sessions_dir)?;
            for (id, op) in dirty_ops {
                let base_path = sessions_dir.join(Self::session_filename(id));
                let journal_path = sessions_dir.join(Self::session_journal_filename(id));
                match op {
                    SessionSaveOp::Full(session) => {
                        let session_encoded = serialize_session_compact(session)?;
                        write_atomic_file(&sessions_dir, &base_path, &session_encoded, true)?;
                        remove_file_if_exists(&journal_path, "compacted session journal", id);
                    }
                    SessionSaveOp::TailDelta {
                        title,
                        updated_at,
                        tail_messages,
                    } => {
                        if !base_path.exists() {
                            tracing::warn!(
                                "Base session file {} missing for {id}; writing recovered full snapshot",
                                base_path.display()
                            );
                            let recovered = recover_session_from_meta(
                                id,
                                title,
                                *updated_at,
                                meta,
                                &journal_path,
                                tail_messages,
                            );
                            let session_encoded = serialize_session_compact(&recovered)?;
                            write_atomic_file(&sessions_dir, &base_path, &session_encoded, true)?;
                            remove_file_if_exists(&journal_path, "recovered session journal", id);
                            continue;
                        }
                        if !tail_messages.is_empty() {
                            let mut buf = Vec::new();
                            for (seq_index, msg) in tail_messages {
                                let entry = SessionJournalEntryRef {
                                    seq_index: *seq_index,
                                    updated_at: *updated_at,
                                    title: Some(title.as_str()),
                                    message: compact_message_ref(msg),
                                };
                                serde_json::to_writer(&mut buf, &entry)?;
                                buf.push(b'\n');
                            }
                            let created_new_journal = !journal_path.exists();
                            let mut file =
                                open_journal_for_append(&journal_path).with_context(|| {
                                    format!("failed writing {}", journal_path.display())
                                })?;
                            file.write_all(&buf)?;
                            file.sync_data()?;
                            let byte_len = file.metadata().map(|m| m.len()).unwrap_or(0);
                            drop(file);
                            if created_new_journal {
                                sync_parent_dir(&sessions_dir);
                            }
                            if should_compact_journal(&journal_path, byte_len) {
                                if let Some(compacted) = Self::load_external_session_by_name(
                                    &sessions_dir,
                                    id,
                                    &Self::session_filename(id),
                                )? {
                                    let session_encoded = serialize_session_compact(&compacted)?;
                                    write_atomic_file(
                                        &sessions_dir,
                                        &base_path,
                                        &session_encoded,
                                        true,
                                    )?;
                                    remove_file_if_exists(
                                        &journal_path,
                                        "auto-compacted session journal",
                                        id,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        for id in removed_session_ids {
            if dirty_ops.contains_key(id) {
                continue;
            }
            for target in [
                sessions_dir.join(Self::session_filename(id)),
                sessions_dir.join(Self::session_journal_filename(id)),
            ] {
                remove_file_if_exists(&target, "old session file", id);
            }
        }

        if let Some(expected_files) = prune_expected_json {
            if let Ok(entries) = fs::read_dir(&sessions_dir) {
                for entry in entries.flatten() {
                    if let Some(name) = entry.file_name().to_str() {
                        let is_orphan_json =
                            name.ends_with(".json") && !expected_files.contains(name);
                        let is_orphan_jsonl = name.ends_with(".jsonl");
                        if is_orphan_json || is_orphan_jsonl {
                            let _ = fs::remove_file(entry.path());
                        }
                    }
                }
            }
        }

        let Some(meta) = meta else {
            return Ok(());
        };
        let meta_bytes = serde_json::to_vec(meta)?;
        let meta_hash = hash_meta_bytes(&meta_bytes);
        let pure_tail_deltas = !dirty_ops.is_empty()
            && dirty_ops
                .values()
                .all(|op| matches!(op, SessionSaveOp::TailDelta { .. }))
            && removed_session_ids.is_empty()
            && prune_expected_json.is_none();
        if pure_tail_deltas
            && observed.is_some()
            && *lock_unpoisoned(&self.last_written_meta_hash) == Some(meta_hash)
        {
            return Ok(());
        }

        let encoded = if meta_bytes.starts_with(b"{") && meta_bytes.len() > 2 {
            let prefix = format!("{{\"store_revision\":{revision},");
            let mut buf = Vec::with_capacity(prefix.len() + meta_bytes.len() - 1);
            buf.extend_from_slice(prefix.as_bytes());
            buf.extend_from_slice(&meta_bytes[1..]);
            buf
        } else {
            format!("{{\"store_revision\":{revision}}}").into_bytes()
        };
        write_atomic_file(parent, &self.path, &encoded, true)?;
        *lock_unpoisoned(&self.observed_revision) = Some(revision);
        #[cfg(unix)]
        {
            *lock_unpoisoned(&self.observed_file_stamp) = current_file_stamp(&self.path);
        }
        *lock_unpoisoned(&self.last_written_meta_hash) = Some(meta_hash);
        Ok(())
    }

    pub(super) fn lock_state(&self) -> anyhow::Result<StateLock> {
        // On Windows a kernel named mutex avoids file ACL/read-only/AV access-denied (os error 5)
        // failures that previously prevented desktop.json/session saves entirely.
        acquire_state_lock(&self.path.with_extension("lock"))
    }

    pub(super) fn disk_revision(&self) -> anyhow::Result<Option<u64>> {
        #[cfg(unix)]
        {
            let observed = *lock_unpoisoned(&self.observed_revision);
            let prev_stamp = *lock_unpoisoned(&self.observed_file_stamp);
            if let (Some(rev), Some(stamp)) = (observed, prev_stamp) {
                if current_file_stamp(&self.path) == Some(stamp) {
                    return Ok(Some(rev));
                }
            }
        }
        match fs::read(&self.path) {
            Ok(bytes) => {
                let revision: StateRevision = serde_json::from_slice(&bytes)?;
                #[cfg(unix)]
                {
                    *lock_unpoisoned(&self.observed_file_stamp) = current_file_stamp(&self.path);
                }
                Ok(Some(revision.store_revision))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                #[cfg(unix)]
                {
                    *lock_unpoisoned(&self.observed_file_stamp) = None;
                }
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

fn ensure_private_writable_state_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(dir)?;
        let mode = meta.permissions().mode();
        if mode & 0o200 == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("state directory is not writable: {}", dir.display()),
            ));
        }
        if mode & 0o077 != 0 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

fn sync_parent_dir(dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
}

#[cfg_attr(not(unix), allow(clippy::permissions_set_readonly_false))]
fn clear_readonly_if_set(path: &Path) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        if mode & 0o200 == 0 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o200));
        }
    }
    #[cfg(not(unix))]
    {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn sanitized_user_lock_tag() -> String {
    let raw = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "user".to_string());
    let clean: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(24)
        .collect();
    if clean.is_empty() {
        "user".to_string()
    } else {
        clean
    }
}

fn fallback_lock_candidates(lock_path: &Path) -> Vec<PathBuf> {
    let hash = lock_path
        .to_string_lossy()
        .bytes()
        .fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    let user_tag = sanitized_user_lock_tag();
    let file_name = format!("cnx-state-lock-{user_tag}-{hash:016x}.lock");
    let mut candidates = Vec::with_capacity(4);
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_DATA_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
    {
        candidates.push(local_app_data.join("codex-native/locks").join(&file_name));
    }
    if let Some(home) = cnx_protocol::paths::user_home_dir() {
        candidates.push(home.join(".cache/codex-native-locks").join(&file_name));
    }
    let temp = std::env::temp_dir();
    candidates.push(temp.join(&file_name));
    candidates.push(temp.join(format!(
        "cnx-state-lock-pid-{}-{hash:016x}.lock",
        std::process::id()
    )));
    candidates
}

fn acquire_state_lock(lock_path: &Path) -> anyhow::Result<StateLock> {
    #[cfg(target_os = "windows")]
    {
        win_state_lock::WindowsNamedMutex::acquire(lock_path).map(StateLock::NamedMutex)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let lock = open_state_lock_file(lock_path)?;
        lock.try_lock()
            .context("另一个实例正在保存 / Another instance is saving")?;
        Ok(StateLock::File(lock))
    }
}

#[cfg(target_os = "windows")]
mod win_state_lock {
    use std::ffi::c_void;
    use std::path::Path;

    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn ReleaseMutex(h_mutex: Handle) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
    }

    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_ABANDONED: u32 = 0x80;

    pub(in crate::desktop_state) struct WindowsNamedMutex {
        handle: Handle,
    }

    // Win32 mutexes are thread-owned (`ReleaseMutex` must run on the acquiring thread),
    // so keep `WindowsNamedMutex` `!Send` via its raw `Handle` field.

    impl WindowsNamedMutex {
        pub(super) fn acquire(lock_path: &Path) -> anyhow::Result<Self> {
            let hash = lock_path
                .to_string_lossy()
                .bytes()
                .fold(0xcbf29ce484222325u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
                });
            // Session-local namespace matches the per-user/per-session desktop process scope.
            let name = format!("Local\\codex-native-state-lock-{hash:016x}");
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
            if handle.is_null() {
                anyhow::bail!(
                    "failed creating state lock mutex {}: {}",
                    lock_path.display(),
                    std::io::Error::last_os_error()
                );
            }
            let wait = unsafe { WaitForSingleObject(handle, 0) };
            if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
                Ok(Self { handle })
            } else {
                unsafe {
                    CloseHandle(handle);
                }
                anyhow::bail!("另一个实例正在保存 / Another instance is saving")
            }
        }
    }

    impl Drop for WindowsNamedMutex {
        fn drop(&mut self) {
            unsafe {
                ReleaseMutex(self.handle);
                CloseHandle(self.handle);
            }
        }
    }
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn open_state_lock_file(lock_path: &Path) -> anyhow::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_WRITE: u32 = 0x0000_0002;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
    }
    if let Some(parent) = lock_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = fs::create_dir_all(parent);
    }
    clear_readonly_if_set(lock_path);
    match options.open(lock_path) {
        Ok(file) => Ok(file),
        Err(primary_err) => {
            clear_readonly_if_set(lock_path);
            if let Ok(file) = options.open(lock_path) {
                return Ok(file);
            }
            for candidate in fallback_lock_candidates(lock_path) {
                if let Some(parent) = candidate.parent().filter(|p| !p.as_os_str().is_empty()) {
                    let _ = fs::create_dir_all(parent);
                }
                clear_readonly_if_set(&candidate);
                if let Ok(file) = options.open(&candidate) {
                    return Ok(file);
                }
            }
            Err(primary_err)
                .with_context(|| format!("failed opening state lock {}", lock_path.display()))
        }
    }
}

fn open_journal_for_append(path: &Path) -> std::io::Result<fs::File> {
    const RETRY_DELAYS_MS: [u64; 5] = [10, 20, 40, 80, 150];
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    clear_readonly_if_set(path);
    let mut last_err = match options.open(path) {
        Ok(file) => return Ok(file),
        Err(err) => err,
    };
    if last_err.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(last_err.raw_os_error(), Some(5 | 32 | 33))
    {
        for delay_ms in RETRY_DELAYS_MS {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            clear_readonly_if_set(path);
            match options.open(path) {
                Ok(file) => return Ok(file),
                Err(err) => {
                    last_err = err;
                    if last_err.kind() != std::io::ErrorKind::PermissionDenied
                        && !matches!(last_err.raw_os_error(), Some(5 | 32 | 33))
                    {
                        break;
                    }
                }
            }
        }
    }
    Err(last_err)
}

fn write_atomic_file(dir: &Path, target: &Path, bytes: &[u8], sync: bool) -> anyhow::Result<()> {
    let _ = new_id;
    cnx_protocol::paths::write_atomic_file_secure(target, bytes, sync)
        .with_context(|| format!("failed writing {}", target.display()))?;
    if sync {
        sync_parent_dir(dir);
    }
    Ok(())
}
pub fn validate_endpoint(endpoint: &str) -> bool {
    reqwest::Url::parse(endpoint).is_ok_and(|url| {
        matches!(url.scheme(), "https" | "http")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

pub fn state_root() -> PathBuf {
    cnx_protocol::paths::default_managed_data_dir().unwrap_or_else(|| {
        resolve_state_root(
            std::env::var_os("APP_STATE_DIR")
                .or_else(|| std::env::var_os("CODEX_NATIVE_STATE_DIR"))
                .map(PathBuf::from),
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from),
        )
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProjectRegistryEntry {
    pub path: PathBuf,
    pub name: Option<String>,
    pub codex_project_id: Option<String>,
    pub last_opened_at: u64,
    #[serde(default)]
    pub allow_offline: bool,
}

impl Default for ProjectRegistryEntry {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            name: None,
            codex_project_id: None,
            last_opened_at: 0,
            allow_offline: false,
        }
    }
}

#[derive(Default)]
struct CanonicalPathCache(Mutex<HashMap<PathBuf, Option<PathBuf>>>);

impl CanonicalPathCache {
    fn get_or_resolve(&self, path: &Path) -> Option<PathBuf> {
        {
            let guard = lock_unpoisoned(&self.0);
            if let Some(cached) = guard.get(path) {
                return cached.clone();
            }
        }
        let resolved = path.canonicalize().ok();
        let mut guard = lock_unpoisoned(&self.0);
        if guard.len() >= CANONICAL_CACHE_MAX_ENTRIES {
            guard.clear();
        }
        guard
            .entry(path.to_path_buf())
            .or_insert_with(|| resolved.clone());
        resolved
    }

    fn insert(&self, path: PathBuf, canonical: Option<PathBuf>) {
        let mut guard = lock_unpoisoned(&self.0);
        if guard.len() >= CANONICAL_CACHE_MAX_ENTRIES {
            guard.clear();
        }
        guard.insert(path, canonical);
    }
}

impl Clone for CanonicalPathCache {
    fn clone(&self) -> Self {
        let cloned = lock_unpoisoned(&self.0).clone();
        Self(Mutex::new(cloned))
    }
}

impl std::fmt::Debug for CanonicalPathCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CanonicalPathCache(..)")
    }
}

impl PartialEq for CanonicalPathCache {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for CanonicalPathCache {}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProjectRegistry {
    pub entries: Vec<ProjectRegistryEntry>,
    #[serde(skip)]
    canonical_cache: CanonicalPathCache,
}

impl ProjectRegistry {
    /// Inserts or updates a project root while preserving an existing symlink alias key.
    pub fn upsert(
        &mut self,
        path: PathBuf,
        name: Option<String>,
        codex_project_id: Option<String>,
        opened_at: u64,
    ) -> PathBuf {
        self.upsert_with_offline(path, name, codex_project_id, opened_at, false)
    }

    fn find_entry_index(&self, path: &Path) -> Option<(usize, Option<PathBuf>)> {
        let target_key = workspace_identity_key(path);
        if let Some(idx) = self
            .entries
            .iter()
            .position(|entry| workspace_identity_key(&entry.path) == target_key)
        {
            return Some((idx, None));
        }
        let canonical = self.canonical_cache.get_or_resolve(path);
        if let Some(ref canon_path) = canonical {
            let canon_key = workspace_identity_key(canon_path);
            let idx = self.entries.iter().position(|entry| {
                self.canonical_cache
                    .get_or_resolve(&entry.path)
                    .as_deref()
                    .map(workspace_identity_key)
                    .as_deref()
                    == Some(canon_key.as_str())
            });
            if let Some(idx) = idx {
                return Some((idx, canonical));
            }
        }
        None
    }

    pub fn deduplicate_in_place(&mut self) -> bool {
        let mut merged: Vec<ProjectRegistryEntry> = Vec::with_capacity(self.entries.len());
        let mut changed = false;
        for entry in std::mem::take(&mut self.entries) {
            let clean_path = normalize_workspace_identity_path(&entry.path);
            if clean_path != entry.path {
                changed = true;
            }
            let key = workspace_identity_key(&clean_path);
            let canon_key = self
                .canonical_cache
                .get_or_resolve(&clean_path)
                .as_deref()
                .map(workspace_identity_key);
            if let Some(existing) = merged.iter_mut().find(|cand| {
                workspace_identity_key(&cand.path) == key
                    || (canon_key.is_some()
                        && self
                            .canonical_cache
                            .get_or_resolve(&cand.path)
                            .as_deref()
                            .map(workspace_identity_key)
                            == canon_key)
            }) {
                changed = true;
                existing.last_opened_at = existing.last_opened_at.max(entry.last_opened_at);
                if existing.name.as_deref().unwrap_or("").trim().is_empty() {
                    existing.name = entry.name.filter(|n| !n.trim().is_empty());
                }
                if existing
                    .codex_project_id
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .is_empty()
                {
                    existing.codex_project_id =
                        entry.codex_project_id.filter(|id| !id.trim().is_empty());
                }
                existing.allow_offline |= entry.allow_offline;
            } else {
                merged.push(ProjectRegistryEntry {
                    path: clean_path,
                    name: entry.name.filter(|n| !n.trim().is_empty()),
                    codex_project_id: entry.codex_project_id.filter(|id| !id.trim().is_empty()),
                    last_opened_at: entry.last_opened_at,
                    allow_offline: entry.allow_offline,
                });
            }
        }
        self.entries = merged;
        changed
    }

    pub fn upsert_with_offline(
        &mut self,
        path: PathBuf,
        name: Option<String>,
        codex_project_id: Option<String>,
        opened_at: u64,
        allow_offline: bool,
    ) -> PathBuf {
        let clean_input = normalize_workspace_identity_path(&path);
        if let Some((idx, _)) = self.find_entry_index(&clean_input) {
            let existing = &mut self.entries[idx];
            existing.path = normalize_workspace_identity_path(&existing.path);
            if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
                existing.name = Some(name);
            }
            if let Some(project_id) = codex_project_id.filter(|id| !id.trim().is_empty()) {
                existing.codex_project_id = Some(project_id);
            }
            if allow_offline {
                existing.allow_offline = true;
            }
            existing.last_opened_at = existing.last_opened_at.max(opened_at);
            return existing.path.clone();
        }
        let canonical = self.canonical_cache.get_or_resolve(&clean_input);
        let stored = normalize_workspace_identity_path(
            canonical.as_deref().unwrap_or(clean_input.as_path()),
        );
        let stored_ret = stored.clone();
        self.canonical_cache.insert(stored.clone(), canonical);
        self.entries.push(ProjectRegistryEntry {
            path: stored,
            name: name.filter(|n| !n.trim().is_empty()),
            codex_project_id: codex_project_id.filter(|id| !id.trim().is_empty()),
            last_opened_at: opened_at,
            allow_offline,
        });
        stored_ret
    }

    pub fn display_name(&self, path: &Path) -> Option<&str> {
        let (idx, _) = self.find_entry_index(path)?;
        self.entries[idx]
            .name
            .as_deref()
            .filter(|n| !n.trim().is_empty())
    }

    pub fn is_offline_allowed(&self, path: &Path) -> bool {
        self.find_entry_index(path)
            .is_some_and(|(idx, _)| self.entries[idx].allow_offline)
    }

    pub fn roots(&self) -> Vec<PathBuf> {
        let mut indexed: Vec<(usize, &ProjectRegistryEntry)> =
            self.entries.iter().enumerate().collect();
        indexed.sort_by(|(idx_a, a), (idx_b, b)| {
            b.last_opened_at
                .cmp(&a.last_opened_at)
                .then_with(|| idx_a.cmp(idx_b))
        });
        indexed
            .into_iter()
            .map(|(_, entry)| entry.path.clone())
            .collect()
    }
}

pub struct ProjectRegistryStore {
    path: PathBuf,
}

impl ProjectRegistryStore {
    pub fn default_store() -> Self {
        Self::for_root(state_root())
    }

    pub fn for_root(root: PathBuf) -> Self {
        Self {
            path: root.join("projects.json"),
        }
    }

    pub fn load(&self) -> anyhow::Result<ProjectRegistry> {
        match fs::read(&self.path) {
            Ok(bytes) => {
                let mut reg: ProjectRegistry = serde_json::from_slice(&bytes)?;
                if reg.deduplicate_in_place() {
                    let _ = self.save(&reg);
                }
                Ok(reg)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(ProjectRegistry::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, registry: &ProjectRegistry) -> anyhow::Result<()> {
        let parent = self.path.parent().expect("registry parent");
        fs::create_dir_all(parent)?;
        ensure_private_writable_state_dir(parent)?;
        let _lock = acquire_state_lock(&parent.join("projects.lock"))
            .context("Failed locking project registry for save")?;
        let encoded = serde_json::to_vec_pretty(registry)?;
        write_atomic_file(parent, &self.path, &encoded, true)
    }
}

pub fn normalize_workspace_identity_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let mut s = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };
    let is_win_drive = s.as_bytes().get(1) == Some(&b':')
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic);
    let is_unc = s.starts_with(r"\\");
    if is_win_drive || is_unc || cfg!(windows) {
        s = s.replace('/', "\\");
    }
    if is_win_drive {
        let mut chars = s.chars();
        if let Some(first) = chars.next() {
            s = format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
        }
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
    } else if is_unc {
        while s.len() > 2 && s.ends_with('\\') {
            s.pop();
        }
    } else {
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
    }
    PathBuf::from(s)
}

pub fn workspace_identity_key(path: &Path) -> String {
    let norm = normalize_workspace_identity_path(path)
        .to_string_lossy()
        .to_string();
    let is_win_like = (norm.as_bytes().get(1) == Some(&b':')
        && norm.as_bytes().first().is_some_and(u8::is_ascii_alphabetic))
        || norm.starts_with(r"\\");
    if is_win_like || cfg!(any(windows, target_os = "macos")) {
        norm.to_lowercase()
    } else {
        norm
    }
}

pub fn same_workspace_identity(a: &Path, b: &Path) -> bool {
    workspace_identity_key(a) == workspace_identity_key(b)
}

pub(super) fn resolve_state_root(
    explicit_root: Option<PathBuf>,
    home_dir: Option<PathBuf>,
) -> PathBuf {
    if let Some(root) = explicit_root.filter(|path| !path.as_os_str().is_empty()) {
        return root;
    }
    home_dir
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_default()
        .join(".local")
        .join("share")
        .join("codex-native")
}

#[cfg(test)]
mod lock_recovery_tests {
    use super::{open_state_lock_file, SavedDesktop, Store};
    use tempfile::tempdir;

    #[test]
    fn open_state_lock_file_falls_back_on_non_permission_denied_lock_collision() {
        let dir = tempdir().unwrap();
        let bad_lock = dir.path().join("desktop.lock");
        // Simulate a corrupted directory at desktop.lock (triggers IsADirectory, not PermissionDenied).
        std::fs::create_dir_all(&bad_lock).unwrap();
        let lock_file = open_state_lock_file(&bad_lock).expect("fallback lock must succeed");
        lock_file
            .try_lock()
            .expect("fallback lock must be lockable");
        let _ = lock_file.unlock();
    }

    #[test]
    fn store_for_workspace_with_fallback_migrates_only_poisoned_workspace() {
        let dir = tempdir().unwrap();
        let primary_root = dir.path().join("primary");
        let fallback_root = dir.path().join("fallback");
        let ws_poisoned = dir.path().join("repo-poisoned");
        let ws_healthy = dir.path().join("repo-healthy");
        std::fs::create_dir_all(&primary_root).unwrap();

        let healthy_store =
            Store::for_workspace_with_fallback(&primary_root, Some(&fallback_root), &ws_healthy);
        assert!(healthy_store.path().starts_with(&primary_root));
        healthy_store.save(&SavedDesktop::default()).unwrap();

        let poisoned_hash = Store::workspace_hash_hex(&ws_poisoned);
        let poisoned_dir = primary_root.join(&poisoned_hash);
        std::fs::create_dir_all(&poisoned_dir).unwrap();
        // Directory occupying desktop.lock makes is_workspace_state_dir_writable return false on all OSes.
        std::fs::create_dir_all(poisoned_dir.join("desktop.lock")).unwrap();
        std::fs::write(
            poisoned_dir.join("desktop.json"),
            br#"{"store_revision":2,"active_id":"migrated-session"}"#,
        )
        .unwrap();

        let migrated_store =
            Store::for_workspace_with_fallback(&primary_root, Some(&fallback_root), &ws_poisoned);
        assert!(migrated_store.path().starts_with(&fallback_root));
        let loaded = migrated_store.load().unwrap();
        assert_eq!(loaded.active_id, "migrated-session");
        migrated_store.save(&loaded).unwrap();
    }

    #[test]
    fn store_for_workspace_with_fallbacks_selects_highest_revision_tier() {
        let dir = tempdir().unwrap();
        let primary_root = dir.path().join("primary");
        let local_fb = dir.path().join("local");
        let locallow_fb = dir.path().join("locallow");
        let ws = dir.path().join("repo-lowil-repaired");
        let hash = Store::workspace_hash_hex(&ws);

        for (root, rev, active) in [
            (&primary_root, 2u64, "old-primary"),
            (&local_fb, 5u64, "mid-local"),
            (&locallow_fb, 9u64, "latest-locallow"),
        ] {
            let ws_dir = root.join(&hash);
            std::fs::create_dir_all(&ws_dir).unwrap();
            std::fs::write(
                ws_dir.join("desktop.json"),
                format!(r#"{{"store_revision":{rev},"active_id":"{active}"}}"#),
            )
            .unwrap();
        }

        let reopened = Store::for_workspace_with_fallbacks(
            &primary_root,
            &[local_fb.as_path(), locallow_fb.as_path()],
            &ws,
        );
        assert!(
            reopened.path().starts_with(&locallow_fb),
            "must select the LocalLow tier holding revision 9: {}",
            reopened.path().display()
        );
        let loaded = reopened.load().unwrap();
        assert_eq!(loaded.active_id, "latest-locallow");
    }

    #[test]
    fn incremental_session_ops_survive_unclean_exit_and_reconcile_sidebar_summaries() {
        use super::SessionSaveOp;
        use cnx_runtime::{Message, Session};
        use std::collections::{HashMap, HashSet};

        let dir = tempdir().unwrap();
        let ws = dir.path().join("failure-analysis");
        let store = Store::for_workspace_in_root(dir.path(), &ws);

        // Initial workspace creation writes an empty 0-message active session shell.
        let empty_sess = Session::new("sess-438", "New Conversation");
        let mut initial = SavedDesktop {
            active_id: empty_sess.id.clone(),
            ..Default::default()
        };
        initial
            .sessions
            .insert(empty_sess.id.clone(), empty_sess.clone());
        store.save(&initial).unwrap();

        // Mid-turn incremental flushes write TailDelta journal entries without rewriting desktop.json,
        // even if observed_revision on an independent handle is uninitialized.
        let streaming_handle = Store::for_workspace_in_root(dir.path(), &ws);
        let mut ops = HashMap::new();
        ops.insert(
            "sess-438".to_string(),
            SessionSaveOp::TailDelta {
                title: "Analyze failure report".to_string(),
                updated_at: 1_798_103_309_000,
                tail_messages: vec![
                    (0, Message::user("Inspect failure root cause")),
                    (
                        1,
                        Message::assistant("Partial streaming response before power cut"),
                    ),
                ],
            },
        );
        streaming_handle
            .save_session_ops_only(&ops, &HashSet::new())
            .unwrap();

        // Next startup must recover both the active messages and non-zero sidebar SessionSummary.
        let reopened = Store::for_workspace_in_root(dir.path(), &ws);
        let summaries = reopened.load_session_summaries().unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].id, "sess-438");
        assert_eq!(summaries[0].title, "Analyze failure report");
        assert_eq!(summaries[0].message_count, 2);

        let (meta, active_opt, _, _) = reopened.load_metadata_and_active().unwrap();
        assert_eq!(meta.session_summaries["sess-438"].message_count, 2);
        let active = active_opt.expect("active session recovered");
        assert_eq!(active.messages.len(), 2);
        assert_eq!(
            active.messages[1].content,
            "Partial streaming response before power cut"
        );
    }

    #[test]
    fn legacy_initiator_inference_and_blank_skeleton_cleanup_survives_reload() {
        use super::SessionSummary;
        use cnx_runtime::{Message, Session, SessionInitiator};

        let legacy_auto: SessionSummary = serde_json::from_str(
            r#"{"id":"legacy-auto","title":"[Auto] Nightly Audit","message_count":2}"#,
        )
        .unwrap();
        assert_eq!(
            legacy_auto.effective_initiator(),
            (
                SessionInitiator::Automation,
                Some("Nightly Audit".to_string())
            )
        );
        let legacy_arena: SessionSummary = serde_json::from_str(
            r#"{"id":"legacy-arena","title":"[Arena #1/2] compare","message_count":1}"#,
        )
        .unwrap();
        assert_eq!(
            legacy_arena.effective_initiator(),
            (SessionInitiator::AgentDelegated, Some("Arena".to_string()))
        );
        let legacy_imported: SessionSummary = serde_json::from_str(
            r#"{"id":"legacy-import","title":"Codex chat","message_count":1,"source":"codex_desktop"}"#,
        )
        .unwrap();
        assert_eq!(
            legacy_imported.effective_initiator(),
            (SessionInitiator::Imported, None)
        );

        let dir = tempdir().unwrap();
        let ws = dir.path().join("skeleton-ws");
        let store = Store::for_workspace_in_root(dir.path(), &ws);
        let mut state = SavedDesktop::default();
        let blank = Session::new("blank-skel", "New Task");
        state.active_id = blank.id.clone();
        state.sessions.insert(blank.id.clone(), blank);
        let draft = Session::new("draft-only", "新建任务");
        state.sessions.insert(draft.id.clone(), draft);
        state
            .drafts
            .insert("draft-only".into(), "half written prompt".into());
        let mut auto = Session::new("auto-old", "[Auto] Legacy Job");
        auto.messages.push(Message::user("run"));
        state.sessions.insert(auto.id.clone(), auto);
        let mut arena = Session::new("arena-old", "[Arena #1/2] task");
        arena.messages.push(Message::user("compare"));
        state.sessions.insert(arena.id.clone(), arena);
        store.save(&state).unwrap();

        let reopened = Store::for_workspace_in_root(dir.path(), &ws);
        let summaries = reopened.load_session_summaries().unwrap();
        let ids: Vec<&str> = summaries.iter().map(|s| s.id.as_str()).collect();
        assert!(
            !ids.contains(&"blank-skel"),
            "blank skeleton leaked: {ids:?}"
        );
        assert!(ids.contains(&"draft-only"));
        let draft_sum = summaries.iter().find(|s| s.id == "draft-only").unwrap();
        assert!(draft_sum.has_draft);
        assert_eq!(
            summaries
                .iter()
                .find(|s| s.id == "auto-old")
                .unwrap()
                .effective_initiator(),
            (SessionInitiator::Automation, Some("Legacy Job".to_string()))
        );
        assert_eq!(
            summaries
                .iter()
                .find(|s| s.id == "arena-old")
                .unwrap()
                .effective_initiator(),
            (SessionInitiator::AgentDelegated, Some("Arena".to_string()))
        );

        let (meta, active_opt, _, _) = reopened.load_metadata_and_active().unwrap();
        assert!(!meta.session_summaries.contains_key("blank-skel"));
        assert!(meta.session_summaries.contains_key("draft-only"));
        assert!(meta.session_summaries["draft-only"].has_draft);
        let active = active_opt.expect("active skeleton remains loadable for startup");
        assert!(active.is_ephemeral_blank_skeleton());
        assert_eq!(active.initiator, SessionInitiator::User);

        state.active_id = "auto-old".to_string();
        store.save(&state).unwrap();
        let (meta2, active_opt2, _, _) = Store::for_workspace_in_root(dir.path(), &ws)
            .load_metadata_and_active()
            .unwrap();
        assert!(!meta2.session_summaries.contains_key("blank-skel"));
        assert_eq!(active_opt2.unwrap().id, "auto-old");
    }

    #[test]
    fn corrupt_active_session_file_degrades_gracefully_while_preserving_other_sessions() {
        use cnx_runtime::{Message, Session};

        let dir = tempdir().unwrap();
        let ws = dir.path().join("ai-test");
        let store = Store::for_workspace_in_root(dir.path(), &ws);

        let mut state = SavedDesktop::default();
        let mut s_good = Session::new("good-sess", "保留会话");
        s_good.messages.push(Message::user("D:/工作记录/report.md"));
        let mut s_bad = Session::new("bad-active", "损坏会话");
        s_bad.messages.push(Message::user("broken payload"));
        state.active_id = "bad-active".into();
        state.preferences.model = "deepseek-v4-flash".into();
        state.sessions.insert(s_good.id.clone(), s_good);
        state.sessions.insert(s_bad.id.clone(), s_bad);
        store.save(&state).unwrap();

        let bad_file = store
            .sessions_dir()
            .join(Store::session_filename("bad-active"));
        let good_file = store
            .sessions_dir()
            .join(Store::session_filename("good-sess"));
        std::fs::write(&bad_file, b"{corrupt_json_payload").unwrap();

        let (meta, active_opt, _, externalized) = store
            .load_metadata_and_active()
            .expect("corrupt active session file must not abort startup");
        assert!(active_opt.is_none());
        assert_eq!(meta.preferences.model, "deepseek-v4-flash");
        assert!(meta.session_summaries.contains_key("good-sess"));
        assert!(externalized.contains("good-sess"));
        assert!(good_file.is_file());
        assert!(bad_file.is_file());
    }
}
