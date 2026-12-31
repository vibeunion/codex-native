use super::{PiAgent, ToolApprovalRequest};
use crate::{
    types::{AgentEvent, Message, ToolCall},
    workflow::{
        build_workflow_artifacts_for_snapshot, FileChange, Node, NodeKind, SavedWorkflowTaskSpec,
        Stage, StageProgress, Status, WorkflowJournalPayload, WorkflowRunJournal, WorkflowRunMeta,
        WorkflowSnapshot, WorkflowToolTrace,
    },
};
use anyhow::{bail, Context, Result};
use futures::{stream::FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;

pub const TOOL_NAME: &str = "delegate_agents";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DelegationMode {
    ReadOnly,
    WorktreeWrite,
}

impl DelegationMode {
    fn from_raw(raw: Option<&str>) -> Result<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("read_only") => Ok(Self::ReadOnly),
            Some("worktree_write") => Ok(Self::WorktreeWrite),
            Some(other) => bail!("Unsupported delegate_agents mode '{other}'; expected 'read_only' or 'worktree_write'"),
        }
    }
}

/// Parse the reviewer verdict line (`VERDICT: PASS` / `VERDICT: NEEDS_WORK`)
/// from the first non-empty lines of the review output.
fn parse_review_verdict(text: &str) -> Option<bool> {
    for line in text.lines().take(6) {
        let upper = line.trim().to_ascii_uppercase();
        if upper.contains("NEEDS_WORK") {
            return Some(true);
        }
        if upper.contains("VERDICT") && upper.contains("PASS") {
            return Some(false);
        }
    }
    None
}

pub fn schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": TOOL_NAME,
            "description": "Run up to five independent tasks in parallel. Default mode 'read_only' runs read-only specialists; mode 'worktree_write' spawns isolated Git worktrees per worker where each subagent can edit files, apply patches, run optional verification commands, and report diffs back for merge. Pass the optional 'review' object to add a second-agent collaborative review: an independent reviewer agent audits the workers' combined output and appends its verdict — use it for high-stakes implementation slices where a fresh pair of eyes catches what the workers missed.",
            "parameters": {
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "Short workflow title"},
                    "mode": {
                        "type": "string",
                        "enum": ["read_only", "worktree_write"],
                        "description": "Execution isolation mode: read_only (default) or worktree_write (isolated Git worktree per worker)"
                    },
                    "review": {
                        "type": "object",
                        "description": "Optional second-agent collaborative review: after all workers finish, an independent reviewer agent audits their combined output and appends its verdict to the report.",
                        "properties": {
                            "model_tier": {"type": "string", "enum": ["inherit", "fast", "strong"], "description": "Model tier for the reviewer agent; 'strong' (default) gives an independent stronger second opinion"},
                            "prompt": {"type": "string", "description": "Optional extra review instructions (e.g. focus areas); the reviewer always receives the workers' reports"},
                            "max_rounds": {"type": "integer", "description": "Optional rework rounds when the reviewer verdict is NEEDS_WORK (default 1, max 2). Workers resume their persisted transcripts/worktrees with the review feedback and are re-reviewed."}
                        }
                    },
                    "tasks": {
                        "type": "array", "minItems": 1, "maxItems": 5,
                        "items": {"type": "object", "properties": {
                            "label": {"type": "string"},
                            "prompt": {"type": "string"},
                            "profile": {"type": "string", "description": "Optional discovered subagent profile name"},
                            "model_tier": {"type": "string", "enum": ["inherit", "fast", "strong"], "description": "Optional model tier routing: fast (lightweight/cheap), strong, or inherit (default)"},
                            "resume_worker_id": {"type": "string", "description": "Optional previous worker_id returned by an earlier delegate_agents call to resume conversation and worktree"},
                            "verify_cmd": {"type": "string", "description": "Optional shell verification command to run inside the worker worktree after completion (worktree_write mode only)"},
                            "stage": {"type": "integer", "minimum": 1, "maximum": 5, "description": "Optional sequential pipeline stage (1..=5, default 1). Tasks in stage N run in parallel and pass synthesized findings into stage N+1."},
                            "stage_label": {"type": "string", "description": "Optional column heading for this pipeline stage"},
                            "workspace_root": {"type": "string", "description": "Optional target repository root path (primary workspace or an attached multi-repo workspace) for this worker"}
                        }, "required": ["label", "prompt"]}
                    }
                },
                "required": ["tasks"]
            }
        }
    })
}

#[derive(Clone)]
struct TaskSpec {
    label: String,
    prompt: String,
    profile: Option<String>,
    model_tier: String,
    resume_worker_id: Option<String>,
    verify_cmd: Option<String>,
    stage: u32,
    stage_label: Option<String>,
    workspace_root: Option<String>,
}

fn policy_profile_strictness_rank(profile: crate::runtime::PolicyProfile) -> u8 {
    match profile {
        crate::runtime::PolicyProfile::PiUnrestricted => 0,
        crate::runtime::PolicyProfile::PiBalanced => 1,
        crate::runtime::PolicyProfile::CodexStrict => 2,
    }
}

fn sandbox_mode_permissiveness_rank(mode: crate::sandbox::SandboxMode) -> u8 {
    match mode {
        crate::sandbox::SandboxMode::ReadOnly => 0,
        crate::sandbox::SandboxMode::WorkspaceWrite => 1,
        crate::sandbox::SandboxMode::FullAccess => 2,
    }
}

/// Enforces a hard capability ceiling on delegated sub-agents so a child worker never
/// exceeds the parent session's effective sandbox mode, network gate, desktop control,
/// dangerous-command guard, or policy profile strictness.
fn clamp_child_capabilities_to_parent(parent: &PiAgent, child: &mut PiAgent, mode: DelegationMode) {
    child.plan_mode |= parent.plan_mode;
    if parent.plan_mode || mode == DelegationMode::ReadOnly {
        child.sandbox_config.mode = crate::sandbox::SandboxMode::ReadOnly;
    } else if sandbox_mode_permissiveness_rank(child.sandbox_config.mode)
        > sandbox_mode_permissiveness_rank(parent.sandbox_config.mode)
    {
        child.sandbox_config.mode = parent.sandbox_config.mode;
    }
    child.sandbox_config.allow_network &= parent.sandbox_config.allow_network;
    child.desktop_control_enabled &= parent.desktop_control_enabled;
    child.enforce_dangerous_command_guard |= parent.enforce_dangerous_command_guard;
    if policy_profile_strictness_rank(child.policy_profile)
        < policy_profile_strictness_rank(parent.policy_profile)
    {
        child.policy_profile = parent.policy_profile;
    }
}

fn resolve_worker_target_repo(parent: &PiAgent, requested: Option<&str>) -> PathBuf {
    let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return parent.workspace_dir.clone();
    };
    let candidate = PathBuf::from(raw);
    let resolved = if candidate.is_absolute() {
        candidate
    } else {
        parent.workspace_dir.join(candidate)
    };
    let canon_resolved = std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
    let mut allowed_roots = vec![parent.workspace_dir.clone()];
    allowed_roots.extend(parent.sandbox_config.writable_roots.iter().cloned());
    let permitted = allowed_roots.iter().any(|root| {
        let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        canon_resolved.starts_with(&canon_root)
    });
    if permitted && resolved.is_dir() {
        resolved
    } else {
        parent.workspace_dir.clone()
    }
}

fn wrap_worker_tool_approvals_with_provenance(
    parent_tx: Option<&mpsc::Sender<crate::agent::ToolApprovalRequest>>,
    stage_label: &str,
    worker_label: &str,
) -> Option<mpsc::Sender<crate::agent::ToolApprovalRequest>> {
    let target_tx = parent_tx?.clone();
    let badge = format!("[{} · {}]", stage_label.trim(), worker_label.trim());
    let (tx, mut rx) = mpsc::channel::<crate::agent::ToolApprovalRequest>(16);
    tokio::spawn(async move {
        while let Some(mut req) = rx.recv().await {
            if !req.reason.starts_with('[') {
                req.reason = if req.reason.trim().is_empty() {
                    badge.clone()
                } else {
                    format!("{badge} {}", req.reason)
                };
            }
            if target_tx.send(req).await.is_err() {
                break;
            }
        }
    });
    Some(tx)
}

fn build_live_stage_artifact(
    workflow_id: &str,
    stage_num: u32,
    worker_idx: usize,
    worker_label: &str,
    report_text: &str,
) -> cnx_protocol::workflow::WorkflowArtifact {
    let trimmed = report_text.trim();
    let is_json =
        trimmed.contains("```json") || (trimmed.starts_with('{') && trimmed.ends_with('}'));
    let kind = if is_json {
        cnx_protocol::workflow::WorkflowArtifactKind::Metrics
    } else {
        cnx_protocol::workflow::WorkflowArtifactKind::Markdown
    };
    let summary: String = trimmed
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("```") && !l.starts_with('#'))
        .unwrap_or("Stage synthesis published")
        .chars()
        .take(140)
        .collect();
    cnx_protocol::workflow::WorkflowArtifact {
        id: format!("{workflow_id}-s{stage_num}-a{worker_idx}"),
        kind,
        title: format!("Stage {stage_num} · {worker_label}"),
        summary,
        path: None,
        content: Some(trimmed.chars().take(4096).collect()),
        producer_node_id: Some(format!("agent-{worker_idx}")),
    }
}

fn snapshot_agent_node_mut(
    snapshot: &mut WorkflowSnapshot,
    global_index: usize,
) -> Option<(usize, String, &mut Node)> {
    let target_id = format!("agent-{global_index}");
    for (stage_idx, stage) in snapshot.stages.iter_mut().enumerate() {
        let stage_id = stage.id.clone();
        if let Some(pos) = stage.nodes.iter().position(|n| n.id == target_id) {
            return Some((stage_idx, stage_id, &mut stage.nodes[pos]));
        }
    }
    None
}

fn sync_snapshot_amendment_meta(parent: &PiAgent, snapshot: &mut WorkflowSnapshot) {
    if let Some(amendment) = parent.workflow_controls.amendment(&snapshot.id) {
        let meta = snapshot.meta.get_or_insert_with(WorkflowRunMeta::default);
        meta.max_concurrency = Some(amendment.max_concurrency);
        meta.model_tier_override = amendment.model_tier_override;
    }
}

fn build_initial_workflow_stages(
    parent: &PiAgent,
    workflow_id: &str,
    default_title: &str,
    task_data: &[TaskSpec],
) -> (Vec<Stage>, std::collections::BTreeMap<String, Vec<String>>) {
    let mut distinct_stages: Vec<u32> = task_data.iter().map(|t| t.stage).collect();
    distinct_stages.sort_unstable();
    distinct_stages.dedup();

    let make_node = |index: usize, spec: &TaskSpec, status: Status| Node {
        id: format!("agent-{index}"),
        label: spec.label.clone(),
        kind: NodeKind::Agent,
        avatar_index: Some(index as i32),
        status,
        detail: String::new(),
        worktree_path: None,
        branch_name: None,
        diff_stat: None,
        patch_preview: None,
        test_summary: None,
        model_id: Some(match spec.model_tier.as_str() {
            "fast" => parent
                .fast_model_config
                .as_ref()
                .map(|m| m.model.clone())
                .unwrap_or_else(|| parent.model_config.model.clone()),
            "strong" => parent
                .strong_model_config
                .as_ref()
                .map(|m| m.model.clone())
                .unwrap_or_else(|| parent.model_config.model.clone()),
            _ => parent.model_config.model.clone(),
        }),
        worker_id: Some(
            spec.resume_worker_id
                .clone()
                .unwrap_or_else(|| format!("{workflow_id}-w{index}")),
        ),
    };

    let mut waiting_on = std::collections::BTreeMap::new();
    if distinct_stages.len() <= 1 {
        let single_label = task_data
            .iter()
            .find_map(|t| t.stage_label.clone())
            .unwrap_or_else(|| default_title.to_string());
        let stage = Stage {
            id: "analysis".into(),
            label: single_label,
            status: Status::Running,
            progress: Some(StageProgress {
                settled: 0,
                observed: task_data.len() as u64,
            }),
            nodes: task_data
                .iter()
                .enumerate()
                .map(|(idx, spec)| make_node(idx, spec, Status::Running))
                .collect(),
        };
        return (vec![stage], waiting_on);
    }

    let mut stages = Vec::with_capacity(distinct_stages.len());
    let mut prev_labels: Vec<String> = Vec::new();
    for (stage_pos, &stage_num) in distinct_stages.iter().enumerate() {
        let stage_id = format!("stage-{stage_num}");
        let stage_tasks: Vec<(usize, &TaskSpec)> = task_data
            .iter()
            .enumerate()
            .filter(|(_, t)| t.stage == stage_num)
            .collect();
        let stage_label = stage_tasks
            .iter()
            .find_map(|(_, t)| t.stage_label.clone())
            .unwrap_or_else(|| format!("Stage {stage_num}"));
        let initial_status = if stage_pos == 0 {
            Status::Running
        } else {
            waiting_on.insert(stage_id.clone(), prev_labels.clone());
            Status::Waiting
        };
        let nodes: Vec<Node> = stage_tasks
            .iter()
            .map(|(idx, spec)| make_node(*idx, spec, initial_status))
            .collect();
        prev_labels = stage_tasks.iter().map(|(_, t)| t.label.clone()).collect();
        stages.push(Stage {
            id: stage_id,
            label: stage_label,
            status: initial_status,
            progress: Some(StageProgress {
                settled: 0,
                observed: nodes.len() as u64,
            }),
            nodes,
        });
    }
    (stages, waiting_on)
}

struct ReviewSpec {
    model_tier: String,
    prompt: Option<String>,
    max_rounds: u32,
}

fn parse_review_spec(raw: Option<&Value>) -> Result<Option<ReviewSpec>> {
    let Some(value) = raw else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let obj = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("delegate_agents review must be an object"))?;
    let model_tier = obj
        .get("model_tier")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("strong")
        .to_ascii_lowercase();
    if !matches!(model_tier.as_str(), "inherit" | "fast" | "strong") {
        bail!("delegate_agents review model_tier must be inherit, fast or strong");
    }
    let prompt = obj
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let max_rounds = match obj.get("max_rounds") {
        None | Some(Value::Null) => 1,
        Some(Value::Number(n)) => n
            .as_u64()
            .ok_or_else(|| {
                anyhow::anyhow!("delegate_agents review max_rounds must be a non-negative integer")
            })?
            .min(2) as u32,
        _ => bail!("delegate_agents review max_rounds must be a non-negative integer"),
    };
    Ok(Some(ReviewSpec {
        model_tier,
        prompt,
        max_rounds,
    }))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedSubagentRun {
    pub worker_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub profile_name: Option<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub parent_session_id: String,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub branch_name: Option<String>,
    pub messages: Vec<Message>,
}

fn sanitize_worker_id(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn subagent_runs_dir() -> PathBuf {
    crate::default_managed_data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("subagent_runs")
}

fn subagent_run_path(worker_id: &str) -> PathBuf {
    subagent_runs_dir().join(format!("{worker_id}.json"))
}

pub fn load_persisted_subagent_run(worker_id: &str) -> Option<PersistedSubagentRun> {
    load_subagent_run(worker_id)
}

const MAX_SUBAGENT_RUN_FILE_BYTES: u64 = 16 * 1024 * 1024;

fn list_persisted_subagent_runs_in_dir(dir: &Path, limit: usize) -> Vec<PersistedSubagentRun> {
    let cap = limit.max(1);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                return None;
            }
            let meta = e.metadata().ok()?;
            if !meta.is_file() || meta.len() > MAX_SUBAGENT_RUN_FILE_BYTES {
                return None;
            }
            let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            Some((mtime, path))
        })
        .collect();
    // Break equal mtime ties deterministically by descending path so bounded
    // scans select the same newest candidates on coarse-mtime filesystems.
    candidates.sort_by(|(mtime_a, path_a), (mtime_b, path_b)| {
        mtime_b.cmp(mtime_a).then_with(|| path_b.cmp(path_a))
    });
    let scan_budget = cap.saturating_mul(2).max(16);
    let mut runs: Vec<PersistedSubagentRun> = candidates
        .into_iter()
        .take(scan_budget)
        .filter_map(|(_, path)| {
            let raw = std::fs::read_to_string(path).ok()?;
            serde_json::from_str::<PersistedSubagentRun>(&raw).ok()
        })
        .collect();
    runs.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    runs.truncate(cap);
    runs
}

pub fn list_persisted_subagent_runs(limit: usize) -> Vec<PersistedSubagentRun> {
    list_persisted_subagent_runs_in_dir(&subagent_runs_dir(), limit)
}

fn load_subagent_run(worker_id: &str) -> Option<PersistedSubagentRun> {
    let clean = sanitize_worker_id(worker_id)?;
    let path = subagent_run_path(&clean);
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<PersistedSubagentRun>(&raw).ok()
}

fn save_subagent_run(run: &PersistedSubagentRun) {
    let Some(clean) = sanitize_worker_id(&run.worker_id) else {
        return;
    };
    let path = subagent_run_path(&clean);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string(run) {
        let _ = std::fs::write(path, json);
    }
}

struct WorkerOutcome {
    report: String,
    worktree_path: Option<String>,
    branch_name: Option<String>,
    diff_stat: Option<String>,
    patch_preview: Option<String>,
    test_summary: Option<String>,
    changes: Vec<FileChange>,
}

struct WorktreeCleanupGuard {
    repo_dir: PathBuf,
    worktree_path: PathBuf,
    branch: String,
    armed: bool,
}

impl Drop for WorktreeCleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let repo = self.repo_dir.clone();
        let wt = self.worktree_path.clone();
        let branch = self.branch.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                let _ = crate::worktree::remove_thread_worktree(&repo, &wt, Some(&branch), true);
            });
        } else {
            let _ = crate::worktree::remove_thread_worktree(&repo, &wt, Some(&branch), true);
        }
    }
}

struct WaveResult {
    reports: Vec<String>,
    failed: bool,
    interrupted: bool,
}

#[allow(clippy::too_many_arguments)]
async fn run_worker_wave(
    parent: &PiAgent,
    mode: DelegationMode,
    workflow_id: &str,
    task_data: &[TaskSpec],
    specs_with_prompts: Vec<(usize, TaskSpec, String)>,
    snapshot: &mut WorkflowSnapshot,
    journal: &mut Option<WorkflowRunJournal>,
    cancellation: &mut tokio::sync::watch::Receiver<bool>,
    discovered_profiles: &[crate::workspace_context::SubagentProfile],
    event_tx: &mpsc::Sender<AgentEvent>,
) -> WaveResult {
    let rework_only = !specs_with_prompts.is_empty();
    let prompt_overrides: std::collections::HashMap<usize, String> = specs_with_prompts
        .into_iter()
        .map(|(i, _spec, p)| (i, p))
        .collect();
    // Futures are owned by this invocation. Dropping the parent's run drops
    // every in-flight request; no detached worker or channel-drain survives it.
    type WorkerFutureOut = (usize, bool, Result<WorkerOutcome>);
    let mut children: FuturesUnordered<
        std::pin::Pin<Box<dyn std::future::Future<Output = WorkerFutureOut> + Send>>,
    > = FuturesUnordered::new();
    sync_snapshot_amendment_meta(parent, snapshot);
    let initial_amendment = parent
        .workflow_controls
        .amendment(workflow_id)
        .unwrap_or_default();
    let concurrency_sem = Arc::new(tokio::sync::Semaphore::new(
        initial_amendment
            .max_concurrency
            .clamp(1, crate::workflow_control::MAX_WORKFLOW_CONCURRENCY),
    ));
    let (updates_tx, mut updates_rx) = mpsc::channel(64);
    for (index, spec) in task_data.iter().enumerate() {
        if rework_only && !prompt_overrides.contains_key(&index) {
            continue;
        }
        let spec = spec.clone();
        let profile = spec.profile.as_deref().and_then(|target| {
            discovered_profiles
                .iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(target))
        });
        let mut child = parent.clone();
        child.tool_checkpoints = None;
        clamp_child_capabilities_to_parent(parent, &mut child, mode);
        child.steer_queue = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
        let stage_override = initial_amendment
            .stage_model_overrides
            .get(&spec.stage)
            .map(String::as_str);
        let effective_tier = stage_override
            .or(initial_amendment.model_tier_override.as_deref())
            .unwrap_or(spec.model_tier.as_str());
        child.model_config = match effective_tier {
            "fast" => parent
                .fast_model_config
                .clone()
                .unwrap_or_else(|| parent.model_config.clone()),
            "strong" => parent
                .strong_model_config
                .clone()
                .unwrap_or_else(|| parent.model_config.clone()),
            _ => parent.model_config.clone(),
        };
        if let Some(explicit_stage_model) =
            stage_override.filter(|m| !matches!(*m, "fast" | "strong" | "default"))
        {
            child.model_config.model = explicit_stage_model.to_string();
        } else if let Some(profile_model) = profile.and_then(|p| p.model.as_deref()) {
            child.model_config.model = profile_model.to_string();
        }
        let worker_id = spec
            .resume_worker_id
            .clone()
            .unwrap_or_else(|| format!("{workflow_id}-w{index}"));
        let resumed_state = match spec.resume_worker_id.clone() {
            Some(wid) => tokio::task::spawn_blocking(move || load_subagent_run(&wid))
                .await
                .unwrap_or(None),
            None => None,
        };
        let target_repo_dir = resolve_worker_target_repo(parent, spec.workspace_root.as_deref());
        let stage_badge_label = spec
            .stage_label
            .clone()
            .unwrap_or_else(|| format!("Stage {}", spec.stage));
        child.tool_approvals = wrap_worker_tool_approvals_with_provenance(
            parent.tool_approvals.as_ref(),
            &stage_badge_label,
            &spec.label,
        );
        let child_model_name = child.model_config.model.clone();
        if let Some((_, _, node)) = snapshot_agent_node_mut(snapshot, index) {
            node.model_id = Some(child_model_name.clone());
            node.worker_id = Some(worker_id.clone());
        }
        let parent_cap = if parent.max_iterations == 0 {
            usize::MAX
        } else {
            parent.max_iterations
        };
        let max_iters = profile
            .and_then(|p| p.max_turns)
            .map(|turns| parent_cap.min(turns.max(1)))
            .unwrap_or_else(|| {
                if mode == DelegationMode::WorktreeWrite {
                    parent_cap.min(24)
                } else {
                    parent_cap.min(12)
                }
            });
        child.max_iterations = max_iters;

        let mut wt_info: Option<crate::worktree::WorktreeInfo> = None;
        let mut wt_cleanup_guard: Option<WorktreeCleanupGuard> = None;
        if mode == DelegationMode::WorktreeWrite {
            let existing_wt = resumed_state
                .as_ref()
                .and_then(|s| s.worktree_path.as_deref())
                .map(PathBuf::from)
                .filter(|p| p.exists());
            let (info, newly_created) = if let Some(reused_path) = existing_wt {
                let branch = resumed_state
                    .as_ref()
                    .and_then(|s| s.branch_name.clone())
                    .unwrap_or_else(|| format!("resumed-{worker_id}"));
                let repo_for_branch = target_repo_dir.clone();
                let base_branch = tokio::task::spawn_blocking(move || {
                    crate::worktree::current_branch(&repo_for_branch)
                        .unwrap_or_else(|_| "main".into())
                })
                .await
                .unwrap_or_else(|_| "main".into());
                (
                    crate::worktree::WorktreeInfo {
                        path: reused_path,
                        branch,
                        base_branch,
                    },
                    false,
                )
            } else {
                let wt_slug = format!("swarm-{workflow_id}-w{index}");
                let repo_for_wt = target_repo_dir.clone();
                let created = match tokio::task::spawn_blocking(move || {
                    crate::worktree::create_thread_worktree(&repo_for_wt, &wt_slug)
                })
                .await
                .context("create_thread_worktree join error")
                .and_then(|r| r)
                {
                    Ok(info) => info,
                    Err(err) => {
                        if let Some((_, _, node)) = snapshot_agent_node_mut(snapshot, index) {
                            node.status = Status::Failed;
                            node.detail =
                                preview(&format!("Failed to create worker worktree: {err:#}"));
                        }
                        snapshot.revision += 1;
                        emit(event_tx, snapshot).await;
                        let fut = async move {
                            (
                                index,
                                false,
                                Err(anyhow::anyhow!("Failed to create worker worktree: {err:#}")),
                            )
                        };
                        children.push(Box::pin(fut));
                        continue;
                    }
                };
                (created, true)
            };
            if newly_created {
                wt_cleanup_guard = Some(WorktreeCleanupGuard {
                    repo_dir: target_repo_dir.clone(),
                    worktree_path: info.path.clone(),
                    branch: info.branch.clone(),
                    armed: true,
                });
            }
            if let Some((_, _, node)) = snapshot_agent_node_mut(snapshot, index) {
                node.worktree_path = Some(info.path.to_string_lossy().to_string());
                node.branch_name = Some(info.branch.clone());
            }
            child.workspace_dir = info.path.clone();
            child.tools = writable_tools_for_worktree(&info.path, parent, profile);
            wt_info = Some(info);
        } else {
            child.workspace_dir = target_repo_dir;
            child.tools = read_only_tools_for_profile(&child, profile);
        }

        let prompt = prompt_overrides
            .get(&index)
            .cloned()
            .unwrap_or_else(|| spec.prompt.clone());
        let verify_cmd = spec.verify_cmd.clone();
        let base_role_hint = match mode {
            DelegationMode::ReadOnly => {
                "You are a read-only specialist working for a parent coding agent. Inspect and reason about the workspace, but never edit files, run destructive commands, or delegate further. Return concise evidence and recommendations to the parent."
            }
            DelegationMode::WorktreeWrite => {
                "You are an autonomous implementation worker running inside your own isolated Git worktree. Edit only files relevant to your slice using apply_patch / edit_file / write_file, run focused tests with bash if helpful, never delegate further, and summarize the changes and verification status clearly."
            }
        };
        let mut system_prompt = match profile.filter(|p| !p.system_prompt.is_empty()) {
            Some(p) => format!("{}\n\n{base_role_hint}", p.system_prompt),
            None => base_role_hint.to_string(),
        };
        if !cnx_protocol::git_env::probe_host_git_status().is_installed() {
            system_prompt
                .push_str(&cnx_protocol::git_env::git_missing_agent_system_prompt_notice());
        }
        let sub_start_hooks = parent.effective_hooks();
        if !sub_start_hooks.is_empty() {
            let agent_type = profile
                .map(|p| p.name.as_str())
                .unwrap_or(spec.label.as_str());
            let start_payload = serde_json::json!({
                "hook_event_name": "SubagentStart",
                "agent_id": worker_id,
                "agent_type": agent_type,
                "cwd": child.workspace_dir.display().to_string(),
            })
            .to_string();
            let start_outcomes = crate::hooks::run_hooks_with_policy(
                &sub_start_hooks,
                crate::hooks::HookEvent::SubagentStart,
                Some(agent_type),
                &start_payload,
                &parent.workspace_dir,
                parent.mcp_manager.as_deref(),
                &parent.hook_policy,
            )
            .await;
            for out in start_outcomes {
                if let Some(extra) = out.additional_context.filter(|s| !s.trim().is_empty()) {
                    system_prompt.push_str(&format!("\n\n[SubagentStart Hook]:\n{extra}"));
                }
            }
        }
        let updates_tx = updates_tx.clone();
        let (node_reg, mut node_cancel, mut node_steer_rx) = parent
            .workflow_controls
            .register_node(snapshot.id.clone(), format!("agent-{index}"));
        let child_steer_queue = child.steer_queue.clone();
        let child_sandbox = child.sandbox_config.clone();
        let child_env_policy = child.shell_env_policy.clone();
        let child_policy_profile = child.policy_profile;
        let child_desktop_ctrl = child.desktop_control_enabled;
        let child_guard_enabled = child.enforce_dangerous_command_guard;
        let child_approval_rules = Arc::clone(&child.approval_rules);
        let child_mcp_manager = child.mcp_manager.clone();
        let child_tool_approvals = child.tool_approvals.clone();
        let resumed_history = resumed_state.map(|s| s.messages);
        let worker_id_clone = worker_id.clone();
        let worker_label_clone = spec.label.clone();
        let worker_profile_clone = profile.map(|p| p.name.clone());
        let parent_sess_id_clone = parent.audit_session_id.clone();
        let sem_for_worker = Arc::clone(&concurrency_sem);
        let wf_controls_for_worker = parent.workflow_controls.clone();
        let wf_id_for_worker = workflow_id.to_string();
        let parent_fast_cfg = parent.fast_model_config.clone();
        let parent_strong_cfg = parent.strong_model_config.clone();
        let has_explicit_profile_model = profile.and_then(|p| p.model.as_deref()).is_some();
        let worker_fut = async move {
            let _node_reg = node_reg;
            let mut wt_cleanup_guard = wt_cleanup_guard;
            let _worker_permit = tokio::select! {
                biased;
                _ = node_cancel.changed() => None,
                permit = sem_for_worker.acquire_owned() => permit.ok(),
            };
            if !has_explicit_profile_model {
                if let Some(override_tier) = wf_controls_for_worker
                    .amendment(&wf_id_for_worker)
                    .and_then(|a| a.model_tier_override)
                {
                    if override_tier == "fast" {
                        if let Some(cfg) = parent_fast_cfg {
                            child.model_config = cfg;
                        }
                    } else if override_tier == "strong" {
                        if let Some(cfg) = parent_strong_cfg {
                            child.model_config = cfg;
                        }
                    }
                }
            }
            let child_model_tag = child.model_config.model.clone();
            let mut child_messages = match resumed_history {
                Some(mut prev) if !prev.is_empty() => {
                    prev.push(Message::user(prompt));
                    prev
                }
                _ => vec![Message::system(system_prompt), Message::user(prompt)],
            };
            let init_run = PersistedSubagentRun {
                worker_id: worker_id_clone.clone(),
                label: worker_label_clone.clone(),
                profile_name: worker_profile_clone.clone(),
                model: child_model_tag.clone(),
                status: "running".into(),
                updated_at: cnx_protocol::unix_timestamp_now(),
                parent_session_id: parent_sess_id_clone.clone(),
                worktree_path: wt_info
                    .as_ref()
                    .map(|w| w.path.to_string_lossy().to_string()),
                branch_name: wt_info.as_ref().map(|w| w.branch.clone()),
                messages: child_messages.clone(),
            };
            let _ = tokio::task::spawn_blocking(move || save_subagent_run(&init_run)).await;
            let (child_tx, mut child_rx) = mpsc::channel(32);
            let mut node_interrupted = false;
            let run_result = if *node_cancel.borrow() {
                node_interrupted = true;
                Err(anyhow::anyhow!("Subagent stopped by user"))
            } else {
                let mut cancel_watch_active = true;
                let mut run = child.run_turn_inner(&mut child_messages, child_tx, false);
                let deadline = tokio::time::sleep(parent.delegation_timeout);
                tokio::pin!(deadline);
                loop {
                    tokio::select! {
                        result = &mut run => break result,
                        _ = &mut deadline => break Err(anyhow::anyhow!("specialist exceeded {:?}", parent.delegation_timeout)),
                        res = node_cancel.changed(), if cancel_watch_active => {
                            if *node_cancel.borrow() {
                                node_interrupted = true;
                                break Err(anyhow::anyhow!("Subagent stopped by user"));
                            }
                            if res.is_err() {
                                cancel_watch_active = false;
                            }
                        }
                        Some(steer_msg) = node_steer_rx.recv() => {
                            if let Ok(mut q) = child_steer_queue.lock() {
                                q.push_back(steer_msg.clone());
                            }
                            let _ = updates_tx
                                .send((index, AgentEvent::SteerInjected { content: steer_msg }))
                                .await;
                        }
                        Some(event) = child_rx.recv() => {
                            if matches!(
                                &event,
                                AgentEvent::TextDelta(_)
                                    | AgentEvent::ToolCallStarted { .. }
                                    | AgentEvent::ToolCallFinished { .. }
                            ) {
                                let _ = updates_tx.send((index, event)).await;
                            }
                        }
                    }
                }
            };
            let outcome = match run_result {
                Ok(()) => {
                    let mut reply = child_messages
                        .iter()
                        .rev()
                        .find(|message| message.role == crate::types::Role::Assistant)
                        .map(|message| message.content.clone())
                        .unwrap_or_else(|| "No conclusion returned.".into());
                    if let Some(info) = wt_info {
                        let test_summary = if let Some(cmd) = verify_cmd {
                            let summary = run_verify_command(
                                &info.path,
                                &cmd,
                                child_sandbox,
                                &child_env_policy,
                                child_policy_profile,
                                child_desktop_ctrl,
                                child_guard_enabled,
                                &child_approval_rules,
                                child_mcp_manager.as_ref(),
                                child_tool_approvals.as_ref(),
                            )
                            .await;
                            reply.push_str(&format!("\n\n[Verify: {cmd}]\n{summary}"));
                            Some(summary)
                        } else {
                            None
                        };
                        let (diff_stat, patch_preview, changes) =
                            collect_worktree_diff_summary(&info.path).await;
                        if let Some(stat) = &diff_stat {
                            reply.push_str(&format!(
                                "\n\n[Worktree Diff ({})]\n{stat}",
                                info.branch
                            ));
                        }
                        let wt_path_str = info.path.to_string_lossy().to_string();
                        if let Some(guard) = wt_cleanup_guard.as_mut() {
                            guard.armed = false;
                        }
                        let persist_run = PersistedSubagentRun {
                            worker_id: worker_id_clone.clone(),
                            label: worker_label_clone.clone(),
                            profile_name: worker_profile_clone.clone(),
                            model: child_model_tag.clone(),
                            status: "completed".into(),
                            updated_at: cnx_protocol::unix_timestamp_now(),
                            parent_session_id: parent_sess_id_clone.clone(),
                            worktree_path: Some(wt_path_str.clone()),
                            branch_name: Some(info.branch.clone()),
                            messages: child_messages,
                        };
                        let _ = tokio::task::spawn_blocking(move || {
                            save_subagent_run(&persist_run);
                        })
                        .await;
                        reply.push_str(&format!(
                            "\n\n[worker_id: {worker_id_clone} | model: {child_model_tag}]"
                        ));
                        Ok(WorkerOutcome {
                            report: reply,
                            worktree_path: Some(wt_path_str),
                            branch_name: Some(info.branch),
                            diff_stat,
                            patch_preview,
                            test_summary,
                            changes,
                        })
                    } else {
                        let persist_run = PersistedSubagentRun {
                            worker_id: worker_id_clone.clone(),
                            label: worker_label_clone.clone(),
                            profile_name: worker_profile_clone.clone(),
                            model: child_model_tag.clone(),
                            status: "completed".into(),
                            updated_at: cnx_protocol::unix_timestamp_now(),
                            parent_session_id: parent_sess_id_clone.clone(),
                            worktree_path: None,
                            branch_name: None,
                            messages: child_messages,
                        };
                        let _ = tokio::task::spawn_blocking(move || {
                            save_subagent_run(&persist_run);
                        })
                        .await;
                        reply.push_str(&format!(
                            "\n\n[worker_id: {worker_id_clone} | model: {child_model_tag}]"
                        ));
                        Ok(WorkerOutcome {
                            report: reply,
                            worktree_path: None,
                            branch_name: None,
                            diff_stat: None,
                            patch_preview: None,
                            test_summary: None,
                            changes: Vec::new(),
                        })
                    }
                }
                Err(err) => {
                    let fail_run = PersistedSubagentRun {
                        worker_id: worker_id_clone.clone(),
                        label: worker_label_clone,
                        profile_name: worker_profile_clone,
                        model: child_model_tag,
                        status: if node_interrupted {
                            "interrupted"
                        } else {
                            "failed"
                        }
                        .into(),
                        updated_at: cnx_protocol::unix_timestamp_now(),
                        parent_session_id: parent_sess_id_clone,
                        worktree_path: wt_info
                            .as_ref()
                            .map(|w| w.path.to_string_lossy().to_string()),
                        branch_name: wt_info.as_ref().map(|w| w.branch.clone()),
                        messages: child_messages,
                    };
                    let _ = tokio::task::spawn_blocking(move || save_subagent_run(&fail_run)).await;
                    Err(err)
                }
            };
            (index, node_interrupted, outcome)
        };
        children.push(Box::pin(worker_fut));
    }
    drop(updates_tx);

    struct ParentAbortReplyGuard<'a> {
        steer_queue: Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
        task_data: &'a [TaskSpec],
        completed: Vec<Option<String>>,
        armed: bool,
    }

    impl Drop for ParentAbortReplyGuard<'_> {
        fn drop(&mut self) {
            if !self.armed {
                return;
            }
            if let Ok(mut queue) = self.steer_queue.lock() {
                for (index, reply) in self.completed.iter().enumerate() {
                    if let Some(text) = reply.as_deref().filter(|s| !s.trim().is_empty()) {
                        queue.push_back(format!(
                            "[Preserved Subagent Reply — {}]:\n{}",
                            self.task_data[index].label, text
                        ));
                    }
                }
            }
        }
    }

    const SNAPSHOT_DELTA_THROTTLE: std::time::Duration = std::time::Duration::from_millis(80);
    let mut reports = vec![String::new(); task_data.len()];
    let mut abort_guard = ParentAbortReplyGuard {
        steer_queue: Arc::clone(&parent.steer_queue),
        task_data,
        completed: vec![None; task_data.len()],
        armed: true,
    };
    let mut failed = false;
    let mut interrupted = false;
    let mut last_delta_emit = std::time::Instant::now()
        .checked_sub(SNAPSHOT_DELTA_THROTTLE)
        .unwrap_or_else(std::time::Instant::now);
    let mut snapshot_dirty = false;
    while !children.is_empty() {
        let (index, node_interrupted, result) = tokio::select! {
            biased;
            _ = cancellation.changed() => {
                // Drop in-flight HTTP/tool futures before publishing interruption.
                // Completed sibling reports remain in `reports` and are returned
                // directly in `delegate_agents` tool output for parent synthesis.
                children.clear();
                snapshot.interrupt();
                for stage in &snapshot.stages {
                    for node in &stage.nodes {
                        if node.status == Status::Interrupted {
                            if let Some(idx) = node
                                .id
                                .strip_prefix("agent-")
                                .and_then(|s| s.parse::<usize>().ok())
                            {
                                if idx < reports.len() {
                                    reports[idx] =
                                        "Stopped by user; no final result was produced.".into();
                                }
                            }
                        }
                    }
                }
                interrupted = true;
                break;
            }
            Some(update) = children.next() => update,
            _ = tokio::time::sleep(SNAPSHOT_DELTA_THROTTLE), if snapshot_dirty => {
                sync_snapshot_amendment_meta(parent, snapshot);
                snapshot.revision += 1;
                emit(event_tx, snapshot).await;
                last_delta_emit = std::time::Instant::now();
                snapshot_dirty = false;
                continue;
            }
            Some((index, event)) = updates_rx.recv() => {
                let Some((_, stage_id_for_node, node)) = snapshot_agent_node_mut(snapshot, index)
                else {
                    continue;
                };
                if node.status == Status::Running {
                    let is_text_delta = matches!(event, AgentEvent::TextDelta(_));
                    match event {
                        AgentEvent::TextDelta(text) => {
                            node.detail.push_str(&text);
                            node.detail = preview(&node.detail);
                        }
                        AgentEvent::ToolCallStarted(ev) => {
                            let cnx_protocol::ToolCallStartedEvent {
                                name, arguments, ..
                            } = *ev;
                            let target_hint = ["command", "path", "file", "query", "pattern"]
                                .iter()
                                .find_map(|k| arguments.get(*k).and_then(|v| v.as_str()))
                                .map(|s| {
                                    let trimmed = s.trim();
                                    if trimmed.chars().count() > 48 {
                                        format!(" ({}...)", trimmed.chars().take(48).collect::<String>())
                                    } else if !trimmed.is_empty() {
                                        format!(" ({trimmed})")
                                    } else {
                                        String::new()
                                    }
                                })
                                .unwrap_or_default();
                            node.detail.push_str(&format!("\n[Running tool: {name}{target_hint}]\n"));
                            node.detail = preview(&node.detail);
                        }
                        AgentEvent::ToolCallFinished(ev) => {
                            let cnx_protocol::ToolCallFinishedEvent {
                                id,
                                name,
                                output,
                                is_error,
                                ..
                            } = *ev;
                            let status = if is_error { "error" } else { "ok" };
                            node.detail.push_str(&format!("\n[Tool done: {name} ({status})]\n"));
                            node.detail = preview(&node.detail);
                            if let Some(j) = journal.as_mut() {
                                let _ = j.append(WorkflowJournalPayload::ToolCallRecorded {
                                    trace: WorkflowToolTrace {
                                        stage_id: stage_id_for_node.clone(),
                                        node_id: node.id.clone(),
                                        call_id: id,
                                        tool_name: name,
                                        arguments: serde_json::Value::Null,
                                        output_preview: output.chars().take(512).collect(),
                                        is_error,
                                        duration_ms: 0,
                                    },
                                });
                            }
                        }
                        AgentEvent::SteerInjected { content } => {
                            node.detail.push_str(&format!("\n[Steered: {content}]\n"));
                            node.detail = preview(&node.detail);
                        }
                        _ => {}
                    }
                    if !is_text_delta || last_delta_emit.elapsed() >= SNAPSHOT_DELTA_THROTTLE {
                        sync_snapshot_amendment_meta(parent, snapshot);
                        snapshot.revision += 1;
                        emit(event_tx, snapshot).await;
                        last_delta_emit = std::time::Instant::now();
                        snapshot_dirty = false;
                    } else {
                        snapshot_dirty = true;
                    }
                }
                continue;
            }
        };
        let mut settled_stage_idx = 0usize;
        let mut settled_stage_id = String::from("analysis");
        let mut settled_node_clone: Option<Node> = None;
        match result {
            Ok(outcome) => {
                abort_guard.completed[index] = Some(outcome.report.clone());
                reports[index] = outcome.report.clone();
                if let Some((s_idx, s_id, node)) = snapshot_agent_node_mut(snapshot, index) {
                    settled_stage_idx = s_idx;
                    settled_stage_id = s_id;
                    node.status = Status::Completed;
                    node.detail = preview(&outcome.report);
                    if outcome.worktree_path.is_some() {
                        node.worktree_path = outcome.worktree_path;
                        node.branch_name = outcome.branch_name;
                    }
                    node.diff_stat = outcome.diff_stat;
                    node.patch_preview = outcome.patch_preview;
                    node.test_summary = outcome.test_summary;
                    settled_node_clone = Some(node.clone());
                }
                snapshot.changes.extend(outcome.changes);
            }
            Err(_) if node_interrupted => {
                reports[index] = "Stopped by user; no final result was produced.".into();
                if let Some((s_idx, s_id, node)) = snapshot_agent_node_mut(snapshot, index) {
                    settled_stage_idx = s_idx;
                    settled_stage_id = s_id;
                    node.status = Status::Interrupted;
                    node.detail = reports[index].clone();
                    settled_node_clone = Some(node.clone());
                }
            }
            Err(error) => {
                failed = true;
                reports[index] = format!("Worker failed: {error:#}");
                if let Some((s_idx, s_id, node)) = snapshot_agent_node_mut(snapshot, index) {
                    settled_stage_idx = s_idx;
                    settled_stage_id = s_id;
                    node.status = Status::Failed;
                    node.detail = preview(&reports[index]);
                    settled_node_clone = Some(node.clone());
                }
            }
        }
        if let (Some(j), Some(node_snapshot)) = (journal.as_mut(), settled_node_clone) {
            let _ = j.append(WorkflowJournalPayload::NodeUpdated {
                stage_id: settled_stage_id,
                node: Box::new(node_snapshot),
            });
        }
        if let Some(progress) = snapshot
            .stages
            .get_mut(settled_stage_idx)
            .and_then(|s| s.progress.as_mut())
        {
            progress.settled += 1;
        }
        sync_snapshot_amendment_meta(parent, snapshot);
        snapshot.revision += 1;
        emit(event_tx, snapshot).await;
        last_delta_emit = std::time::Instant::now();
        snapshot_dirty = false;
    }
    abort_guard.armed = false;

    WaveResult {
        reports,
        failed,
        interrupted,
    }
}

/// Run one independent review round: spawn a read-only reviewer agent that
/// audits the workers' combined output, stream its text into a dedicated
/// workflow node, and append the verdict to `report`. Returns the verdict
/// text and whether the reviewer requested rework (NEEDS_WORK).
async fn run_review(
    parent: &PiAgent,
    spec: &ReviewSpec,
    report: &mut String,
    snapshot: &mut WorkflowSnapshot,
    event_tx: &mpsc::Sender<AgentEvent>,
    round: u32,
) -> (String, bool) {
    let review_stage_idx = snapshot.stages.len().saturating_sub(1);
    let review_node_index = snapshot.stages[review_stage_idx].nodes.len();
    let reviewer_model = match spec.model_tier.as_str() {
        "fast" => parent
            .fast_model_config
            .clone()
            .unwrap_or_else(|| parent.model_config.clone()),
        "inherit" => parent.model_config.clone(),
        _ => parent
            .strong_model_config
            .clone()
            .unwrap_or_else(|| parent.model_config.clone()),
    };
    snapshot.stages[review_stage_idx].nodes.push(Node {
        id: format!("reviewer-{round}"),
        label: if round == 0 {
            "Review".into()
        } else {
            format!("Review round {}", round + 1)
        },
        kind: NodeKind::Agent,
        avatar_index: Some(review_node_index as i32),
        status: Status::Running,
        detail: String::new(),
        worktree_path: None,
        branch_name: None,
        diff_stat: None,
        patch_preview: None,
        test_summary: None,
        model_id: Some(reviewer_model.model.clone()),
        worker_id: None,
    });
    snapshot.revision += 1;
    emit(event_tx, snapshot).await;

    let mut reviewer = parent.clone();
    reviewer.tool_checkpoints = None;
    reviewer.steer_queue = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
    reviewer.model_config = reviewer_model;
    let parent_cap = if parent.max_iterations == 0 {
        usize::MAX
    } else {
        parent.max_iterations
    };
    reviewer.max_iterations = parent_cap.min(6);
    reviewer.tools = read_only_tools_for_profile(parent, None);

    let extra = spec
        .prompt
        .as_deref()
        .map(|p| format!("\n\nAdditional review instructions from the parent agent:\n{p}"))
        .unwrap_or_default();
    let review_prompt = format!(
        "You are an independent reviewer agent. A team of worker agents just completed the tasks below. Audit their combined output critically: identify correctness issues, missing verification, inconsistencies between workers, and risks the parent agent should know before acting on these results. Be concise and evidence-based; do not edit files or delegate further.\n\nIMPORTANT: start your response with exactly one verdict line: `VERDICT: PASS` if the work is acceptable as-is, or `VERDICT: NEEDS_WORK` if workers must rework specific issues. After the verdict line, give your detailed findings.\n\n## Worker reports\n{report}{extra}"
    );
    let reviewer_messages = vec![
        Message::system(
            "You are a meticulous read-only reviewer working for a parent coding agent. Never edit files, run destructive commands, or delegate further.",
        ),
        Message::user(review_prompt),
    ];
    let (reviewer_tx, mut reviewer_rx) = mpsc::channel(32);
    // The reviewer task owns its transcript; the final transcript is
    // returned alongside the outcome so the verdict can be extracted
    // without borrow conflicts.
    let review_task = tokio::spawn(async move {
        let mut msgs = reviewer_messages;
        let result = reviewer.run_turn_inner(&mut msgs, reviewer_tx, false).await;
        (result, msgs)
    });
    let deadline = tokio::time::sleep(parent.delegation_timeout);
    tokio::pin!(deadline);
    tokio::pin!(review_task);
    let mut review_result: Option<(Result<()>, Vec<Message>)> = None;
    let task_open = true;
    loop {
        tokio::select! {
            result = &mut review_task, if task_open => {
                match result {
                    Ok((outcome, msgs)) => {
                        review_result = Some((outcome, msgs));
                    }
                    Err(join_err) => {
                        review_result = Some((Err(anyhow::anyhow!("reviewer task join error: {join_err}")), Vec::new()));
                    }
                }
                break;
            }
            _ = &mut deadline => break,
            Some(event) = reviewer_rx.recv() => {
                if let AgentEvent::TextDelta(text) = event {
                    let node = &mut snapshot.stages[review_stage_idx].nodes[review_node_index];
                    node.detail.push_str(&text);
                    node.detail = preview(&node.detail);
                    snapshot.revision += 1;
                    emit(event_tx, snapshot).await;
                }
            }
        }
    }
    if review_result.is_none() {
        // Timed out: stop polling the reviewer and drop its in-flight work.
        review_task.abort();
    }
    let node = &mut snapshot.stages[review_stage_idx].nodes[review_node_index];
    let (verdict_out, needs_rework) = match review_result {
        Some((Ok(()), msgs)) => {
            let verdict = msgs
                .iter()
                .rev()
                .find(|message| message.role == crate::types::Role::Assistant)
                .map(|message| message.content.clone())
                .unwrap_or_else(|| "Reviewer returned no verdict.".into());
            let needs_work = parse_review_verdict(&verdict).unwrap_or(false);
            node.status = Status::Completed;
            node.detail = preview(&verdict);
            report.push_str(&format!("\n\n## Review\n{verdict}"));
            (verdict, needs_work)
        }
        Some((Err(err), _)) => {
            let msg = format!("Reviewer agent failed: {err:#}");
            node.status = Status::Failed;
            node.detail = preview(&format!("Reviewer failed: {err:#}"));
            report.push_str(&format!("\n\n## Review\n{msg}"));
            (msg, false)
        }
        None => {
            let msg = "Reviewer agent timed out; no verdict produced.".to_string();
            node.status = Status::Failed;
            node.detail = "Reviewer timed out.".into();
            report.push_str(&format!("\n\n## Review\n{msg}"));
            (msg, false)
        }
    };
    snapshot.revision += 1;
    emit(event_tx, snapshot).await;
    (verdict_out, needs_rework)
}

pub async fn execute(
    parent: &PiAgent,
    call: &ToolCall,
    messages: &[Message],
    event_tx: &mpsc::Sender<AgentEvent>,
) -> Result<String> {
    let mode = DelegationMode::from_raw(call.arguments.get("mode").and_then(Value::as_str))?;
    let tasks = call
        .arguments
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("delegate_agents requires a tasks array"))?;
    if tasks.is_empty() || tasks.len() > 5 {
        bail!("delegate_agents accepts between 1 and 5 tasks");
    }
    if mode == DelegationMode::WorktreeWrite
        && (parent.plan_mode || parent.sandbox_config.mode == crate::sandbox::SandboxMode::ReadOnly)
    {
        bail!("delegate_agents mode='worktree_write' is blocked in Plan Mode or ReadOnly sandbox");
    }
    if mode == DelegationMode::WorktreeWrite && !crate::worktree::is_git_repo(&parent.workspace_dir)
    {
        bail!("delegate_agents mode='worktree_write' requires a Git repository workspace");
    }

    let task_data: Vec<TaskSpec> = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| {
            let label = task
                .get("label")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(if index == 0 { "Analysis" } else { "Worker" })
                .trim()
                .chars()
                .take(80)
                .collect::<String>();
            let prompt = task
                .get("prompt")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("delegate_agents task {index} is missing prompt"))?
                .trim()
                .to_string();
            if prompt.is_empty() {
                bail!("delegate_agents task {index} has an empty prompt");
            }
            let profile = task
                .get("profile")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let model_tier = task
                .get("model_tier")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("inherit")
                .to_ascii_lowercase();
            let resume_worker_id = task
                .get("resume_worker_id")
                .and_then(Value::as_str)
                .and_then(sanitize_worker_id);
            let verify_cmd = task
                .get("verify_cmd")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let stage = task
                .get("stage")
                .and_then(Value::as_u64)
                .map(|n| (n as u32).clamp(1, 5))
                .unwrap_or(1);
            let stage_label = task
                .get("stage_label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let workspace_root = task
                .get("workspace_root")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            Ok(TaskSpec {
                label,
                prompt,
                profile,
                model_tier,
                resume_worker_id,
                verify_cmd,
                stage,
                stage_label,
                workspace_root,
            })
        })
        .collect::<Result<_>>()?;

    let review_spec = parse_review_spec(call.arguments.get("review"))?;

    let parent_message_id = messages
        .iter()
        .rev()
        .find(|message| message.role == crate::types::Role::User)
        .map(|message| message.id.clone())
        .ok_or_else(|| anyhow::anyhow!("delegate_agents requires a user message"))?;
    let workflow_id = format!("workflow-{}", unique_suffix());
    let default_title = match mode {
        DelegationMode::ReadOnly => "Parallel analysis",
        DelegationMode::WorktreeWrite => "Parallel worktree swarm",
    };
    let title = call
        .arguments
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(default_title)
        .trim()
        .chars()
        .take(120)
        .collect::<String>();
    let mode_str = match mode {
        DelegationMode::ReadOnly => "read_only",
        DelegationMode::WorktreeWrite => "worktree_write",
    };
    let resumed_from = call
        .arguments
        .get("resumed_from")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            task_data
                .iter()
                .find_map(|t| t.resume_worker_id.as_deref())
                .and_then(|wid| wid.rsplit_once("-w").map(|(prefix, _)| prefix.to_string()))
        });
    let has_multi_stage = {
        let first = task_data.first().map(|t| t.stage).unwrap_or(1);
        task_data.iter().any(|t| t.stage != first)
    };
    let saved_task_specs: Vec<SavedWorkflowTaskSpec> = task_data
        .iter()
        .map(|t| SavedWorkflowTaskSpec {
            label: t.label.clone(),
            prompt: t.prompt.clone(),
            profile: t.profile.clone(),
            model_tier: t.model_tier.clone(),
            verify_cmd: t.verify_cmd.clone(),
            resume_worker_id: t.resume_worker_id.clone(),
            stage_index: if has_multi_stage { Some(t.stage) } else { None },
            stage_label: t.stage_label.clone(),
            workspace_root: t.workspace_root.clone(),
        })
        .collect();
    let (initial_stages, mut waiting_on) =
        build_initial_workflow_stages(parent, &workflow_id, default_title, &task_data);
    if review_spec.is_some() {
        waiting_on.insert(
            "reviewer-0".to_string(),
            task_data.iter().map(|t| t.label.clone()).collect(),
        );
    }
    let mut snapshot = WorkflowSnapshot {
        id: workflow_id.clone(),
        revision: 1,
        parent_message_id,
        title,
        model: parent.model_config.model.clone(),
        status: Status::Running,
        stages: initial_stages,
        delivery: String::new(),
        changes: Vec::new(),
        meta: Some(WorkflowRunMeta {
            journal_id: Some(workflow_id.clone()),
            resumed_from: resumed_from.clone(),
            mode: Some(mode_str.to_string()),
            waiting_on: waiting_on.clone(),
            artifacts: Vec::new(),
            task_specs: saved_task_specs.clone(),
            ..Default::default()
        }),
    };
    let mut journal = WorkflowRunJournal::open_default(&workflow_id);
    if let Some(j) = journal.as_mut() {
        let _ = j.append(WorkflowJournalPayload::RunCreated {
            parent_message_id: snapshot.parent_message_id.clone(),
            title: snapshot.title.clone(),
            model: snapshot.model.clone(),
            mode: Some(mode_str.to_string()),
            resumed_from,
            stages: snapshot.stages.clone(),
            waiting_on,
            task_specs: saved_task_specs,
        });
    }
    let (_registration, mut cancellation) = parent.workflow_controls.register(snapshot.id.clone());
    emit(event_tx, &snapshot).await;

    let home_dir = crate::workspace_context::user_home_dir();
    let ws_for_profiles = parent.workspace_dir.clone();
    let extra_for_profiles = parent.extra_agent_dirs.clone();
    let (discovered_profiles, _) = tokio::task::spawn_blocking(move || {
        crate::workspace_context::discover_subagent_profiles_with_extra_dirs(
            &ws_for_profiles,
            home_dir.as_deref(),
            &extra_for_profiles,
        )
    })
    .await
    .context("discover_subagent_profiles join error")?;

    let mut reports = vec![String::new(); task_data.len()];
    let mut failed = false;
    let mut interrupted = false;

    if snapshot.stages.len() <= 1 {
        let wave = run_worker_wave(
            parent,
            mode,
            &workflow_id,
            &task_data,
            Vec::new(),
            &mut snapshot,
            &mut journal,
            &mut cancellation,
            &discovered_profiles,
            event_tx,
        )
        .await;
        reports = wave.reports;
        failed = wave.failed;
        interrupted = wave.interrupted;
        snapshot.stages[0].status = if interrupted {
            Status::Interrupted
        } else if failed {
            Status::Failed
        } else {
            Status::Completed
        };
    } else {
        let mut distinct_stages: Vec<u32> = task_data.iter().map(|t| t.stage).collect();
        distinct_stages.sort_unstable();
        distinct_stages.dedup();
        let mut upstream_sections: Vec<String> = Vec::new();

        for (stage_idx, &stage_num) in distinct_stages.iter().enumerate() {
            if stage_idx > 0 {
                snapshot.stages[stage_idx].status = Status::Running;
                for node in &mut snapshot.stages[stage_idx].nodes {
                    node.status = Status::Running;
                }
                let stage_id = snapshot.stages[stage_idx].id.clone();
                let progress = snapshot.stages[stage_idx].progress;
                if let Some(j) = journal.as_mut() {
                    let _ = j.append(WorkflowJournalPayload::StageStatusChanged {
                        stage_id,
                        status: Status::Running,
                        progress,
                    });
                }
                snapshot.revision += 1;
                emit(event_tx, &snapshot).await;
            }

            let upstream_block = if upstream_sections.is_empty() {
                String::new()
            } else {
                format!(
                    "\n\n## Upstream Stage Findings\n{}",
                    upstream_sections.join("\n\n")
                )
            };
            let stage_specs: Vec<(usize, TaskSpec, String)> = task_data
                .iter()
                .enumerate()
                .filter(|(_, spec)| spec.stage == stage_num)
                .map(|(idx, spec)| {
                    let prompt = if upstream_block.is_empty() {
                        spec.prompt.clone()
                    } else {
                        format!("{}{upstream_block}", spec.prompt)
                    };
                    (idx, spec.clone(), prompt)
                })
                .collect();

            let wave = run_worker_wave(
                parent,
                mode,
                &workflow_id,
                &task_data,
                stage_specs,
                &mut snapshot,
                &mut journal,
                &mut cancellation,
                &discovered_profiles,
                event_tx,
            )
            .await;

            for (idx, spec) in task_data.iter().enumerate() {
                if spec.stage == stage_num {
                    reports[idx] = wave.reports[idx].clone();
                    if !reports[idx].trim().is_empty() {
                        let live_artifact = build_live_stage_artifact(
                            &workflow_id,
                            stage_num,
                            idx,
                            &spec.label,
                            &reports[idx],
                        );
                        let meta = snapshot.meta.get_or_insert_with(WorkflowRunMeta::default);
                        meta.artifacts.push(live_artifact.clone());
                        if let Some(j) = journal.as_mut() {
                            let _ = j.append(WorkflowJournalPayload::ArtifactPublished {
                                artifact: live_artifact.clone(),
                            });
                        }
                        upstream_sections.push(format!(
                            "### {} [artifact: {}]\n{}",
                            spec.label, live_artifact.id, reports[idx]
                        ));
                    }
                }
            }
            failed = failed || wave.failed;
            interrupted = wave.interrupted;

            let stage_final_status = if wave.interrupted {
                Status::Interrupted
            } else if wave.failed {
                Status::Failed
            } else {
                Status::Completed
            };
            snapshot.stages[stage_idx].status = stage_final_status;
            if let Some(j) = journal.as_mut() {
                let _ = j.append(WorkflowJournalPayload::StageStatusChanged {
                    stage_id: snapshot.stages[stage_idx].id.clone(),
                    status: stage_final_status,
                    progress: snapshot.stages[stage_idx].progress,
                });
            }

            if interrupted || wave.failed {
                for rem_stage in snapshot.stages.iter_mut().skip(stage_idx + 1) {
                    rem_stage.status = Status::Interrupted;
                    for node in &mut rem_stage.nodes {
                        node.status = Status::Interrupted;
                        if let Some(idx) = node
                            .id
                            .strip_prefix("agent-")
                            .and_then(|s| s.parse::<usize>().ok())
                        {
                            if idx < reports.len() && reports[idx].is_empty() {
                                reports[idx] = if interrupted {
                                    "Skipped after workflow stop.".into()
                                } else {
                                    "Skipped due to upstream stage failure.".into()
                                };
                                node.detail = reports[idx].clone();
                            }
                        }
                    }
                }
                break;
            }
        }
    }

    snapshot.status = if interrupted {
        Status::Interrupted
    } else if failed {
        Status::Failed
    } else {
        Status::Completed
    };
    snapshot.revision += 1;
    let mut report = task_data
        .iter()
        .enumerate()
        .map(|(index, spec)| format!("## {}\n{}", spec.label, reports[index]))
        .collect::<Vec<_>>()
        .join("\n\n");

    // Second-agent collaborative review: an independent reviewer agent audits
    // the combined worker output once every worker has settled. When the
    // verdict is NEEDS_WORK and workers run in worktree_write mode, resume
    // the workers' persisted transcripts with the review feedback and
    // re-review, up to `review.max_rounds` rounds.
    if let Some(spec) = review_spec
        .as_ref()
        .filter(|_| !interrupted && reports.iter().any(|r| !r.trim().is_empty()))
    {
        let mut round = 0u32;
        loop {
            let (_verdict_text, needs_work) =
                run_review(parent, spec, &mut report, &mut snapshot, event_tx, round).await;
            round += 1;
            let can_rework = mode == DelegationMode::WorktreeWrite
                && needs_work
                && round <= spec.max_rounds
                && !interrupted;
            if !can_rework {
                break;
            }

            // Resume workers whose worker_ids were persisted, feeding the
            // review feedback back as the new prompt so they rework in place.
            let feedback = _verdict_text.clone();
            let mut rework_specs: Vec<(usize, TaskSpec, String)> = Vec::new();
            for (index, task) in task_data.iter().enumerate() {
                let wid = task
                    .resume_worker_id
                    .clone()
                    .unwrap_or_else(|| format!("{workflow_id}-w{index}"));
                let has_run = tokio::task::spawn_blocking({
                    let wid = wid.clone();
                    move || load_subagent_run(&wid).is_some()
                })
                .await
                .unwrap_or(false);
                if !has_run {
                    continue;
                }
                let mut spec_clone = task.clone();
                spec_clone.resume_worker_id = Some(wid);
                let rework_prompt = format!(
                    "The independent reviewer rejected the previous round of work. Rework your slice to address every finding below, then re-verify.\n\n## Review findings\n{feedback}\n\n## Original task\n{}",
                    task.prompt
                );
                rework_specs.push((index, spec_clone, rework_prompt));
            }
            if rework_specs.is_empty() {
                break;
            }

            report.push_str(&format!(
                "\n\n## Rework round {round}\nReviewer requested changes; resuming {} worker(s) with feedback.\n",
                rework_specs.len()
            ));

            // Reset node status for reworked workers so the wave can re-run them.
            for (index, _, _) in &rework_specs {
                if let Some((s_idx, _, node)) = snapshot_agent_node_mut(&mut snapshot, *index) {
                    node.status = Status::Running;
                    node.detail.push_str(&format!(
                        "\n[Rework round {round}: addressing review findings]\n"
                    ));
                    if let Some(progress) = snapshot
                        .stages
                        .get_mut(s_idx)
                        .and_then(|s| s.progress.as_mut())
                    {
                        progress.settled = progress.settled.saturating_sub(1);
                    }
                }
            }
            snapshot.revision += 1;
            emit(event_tx, &snapshot).await;

            let wave = run_worker_wave(
                parent,
                mode,
                &workflow_id,
                &task_data,
                rework_specs,
                &mut snapshot,
                &mut journal,
                &mut cancellation,
                &discovered_profiles,
                event_tx,
            )
            .await;
            for (i, r) in wave.reports.into_iter().enumerate() {
                if !r.is_empty() {
                    reports[i] = r;
                }
            }
            failed = failed || wave.failed;
            if wave.interrupted {
                break;
            }
            // Refresh the worker report sections before re-review.
            report = task_data
                .iter()
                .enumerate()
                .map(|(index, spec)| format!("## {}\n{}", spec.label, reports[index]))
                .collect::<Vec<_>>()
                .join("\n\n");
        }
    }

    let sub_hooks = parent.effective_hooks();
    if !sub_hooks.is_empty() {
        let payload = serde_json::json!({
            "event": "subagent_stop",
            "workflow_id": snapshot.id,
            "status": format!("{:?}", snapshot.status),
            "worker_count": task_data.len(),
        })
        .to_string();
        let outcomes = crate::hooks::run_hooks_with_policy(
            &sub_hooks,
            crate::hooks::HookEvent::SubagentStop,
            None,
            &payload,
            &parent.workspace_dir,
            parent.mcp_manager.as_deref(),
            &parent.hook_policy,
        )
        .await;
        for out in outcomes {
            let output = match out.decision_reason.filter(|s| !s.is_empty()) {
                Some(reason) => reason,
                None if out.stderr.is_empty() => out.stdout,
                None => out.stderr,
            };
            let _ = event_tx.try_send(AgentEvent::hook_executed(
                "subagent_stop",
                out.hook_name,
                !out.blocked && out.exit_code == 0,
                output,
            ));
        }
    }
    snapshot.delivery = preview(&report);
    if mode == DelegationMode::WorktreeWrite && !snapshot.changes.is_empty() {
        let mut wt_nodes: Vec<(String, PathBuf)> = Vec::new();
        for st in &snapshot.stages {
            for node in &st.nodes {
                if let Some(wt) = node
                    .worktree_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .filter(|p| p.exists())
                {
                    wt_nodes.push((node.id.clone(), wt));
                }
            }
        }
        if !wt_nodes.is_empty() {
            let matrix =
                precheck_swarm_worktree_merge_matrix(&parent.workspace_dir, &wt_nodes).await;
            let meta = snapshot.meta.get_or_insert_with(WorkflowRunMeta::default);
            meta.conflict_matrix = Some(matrix);
        }
    }
    let mut artifacts = snapshot
        .meta
        .as_ref()
        .map(|m| m.artifacts.clone())
        .unwrap_or_default();
    for final_art in build_workflow_artifacts_for_snapshot(&snapshot, &report) {
        if !artifacts.iter().any(|a| a.id == final_art.id) {
            artifacts.push(final_art);
        }
    }
    if let Some(meta) = snapshot.meta.as_mut() {
        meta.artifacts = artifacts.clone();
    }
    if let Some(j) = journal.as_mut() {
        if !snapshot.changes.is_empty() {
            let _ = j.append(WorkflowJournalPayload::ChangesRecorded {
                changes: snapshot.changes.clone(),
            });
        }
        for artifact in artifacts {
            let _ = j.append(WorkflowJournalPayload::ArtifactPublished { artifact });
        }
        let _ = j.append(WorkflowJournalPayload::RunSettled {
            status: snapshot.status,
            delivery: snapshot.delivery.clone(),
        });
    }
    snapshot.revision += 1;
    emit(event_tx, &snapshot).await;
    Ok(report)
}

fn writable_tools_for_worktree(
    wt_path: &Path,
    parent: &PiAgent,
    profile: Option<&crate::workspace_context::SubagentProfile>,
) -> crate::tools::ToolRegistry {
    let mut tools = crate::tools::ToolRegistry::new();
    let allow: Option<Vec<String>> = profile.and_then(|p| {
        p.tools
            .as_ref()
            .map(|list| list.iter().map(|s| s.trim().to_ascii_lowercase()).collect())
    });
    let deny: Vec<String> = profile
        .and_then(|p| p.disallowed_tools.as_ref())
        .map(|list| list.iter().map(|s| s.trim().to_ascii_lowercase()).collect())
        .unwrap_or_default();

    let mut register_if_allowed = |tool: Arc<dyn crate::tools::Tool>| {
        let name_lower = tool.name().to_ascii_lowercase();
        if deny.iter().any(|d| d == &name_lower) {
            return;
        }
        if let Some(allowed) = &allow {
            if !allowed.iter().any(|a| a == &name_lower) {
                return;
            }
        }
        tools.register(tool);
    };

    let lsp_mgr = Arc::new(crate::lsp::LspManager::new(wt_path));
    let read_tracker = Arc::new(crate::tools::file_guard::FileReadTracker::for_workspace(
        wt_path,
    ));
    register_if_allowed(Arc::new(
        crate::tools::fs::ReadFileTool::new(wt_path.to_path_buf())
            .with_read_tracker(Arc::clone(&read_tracker)),
    ));
    register_if_allowed(Arc::new(
        crate::tools::fs::WriteFileTool::new(wt_path.to_path_buf())
            .with_read_tracker(Arc::clone(&read_tracker))
            .with_lsp(Arc::clone(&lsp_mgr)),
    ));
    register_if_allowed(Arc::new(
        crate::tools::fs::EditFileTool::new(wt_path.to_path_buf())
            .with_read_tracker(Arc::clone(&read_tracker))
            .with_lsp(Arc::clone(&lsp_mgr)),
    ));
    register_if_allowed(Arc::new(
        crate::tools::apply_patch::ApplyPatchTool::new(wt_path)
            .with_read_tracker(read_tracker)
            .with_lsp(Arc::clone(&lsp_mgr)),
    ));
    register_if_allowed(Arc::new(crate::tools::search::GrepTool::new(
        wt_path.to_path_buf(),
    )));
    register_if_allowed(Arc::new(crate::tools::search::FindTool::new(
        wt_path.to_path_buf(),
    )));
    register_if_allowed(Arc::new(crate::tools::kb::tools::KbListSourcesTool::new(
        wt_path.to_path_buf(),
    )));
    register_if_allowed(Arc::new(crate::tools::kb::tools::KbSearchTool::new(
        wt_path.to_path_buf(),
    )));
    register_if_allowed(Arc::new(crate::tools::kb::tools::KbReadSectionTool::new(
        wt_path.to_path_buf(),
    )));
    register_if_allowed(Arc::new(
        crate::tools::bash::BashTool::with_sandbox_and_policy(
            wt_path.to_path_buf(),
            parent.sandbox_config.clone(),
            parent.shell_env_policy.clone(),
        ),
    ));
    register_if_allowed(Arc::new(crate::tools::lsp::LspDefinitionTool::new(
        Arc::clone(&lsp_mgr),
    )));
    register_if_allowed(Arc::new(crate::tools::lsp::LspReferencesTool::new(
        Arc::clone(&lsp_mgr),
    )));
    register_if_allowed(Arc::new(crate::tools::lsp::LspHoverTool::new(Arc::clone(
        &lsp_mgr,
    ))));
    register_if_allowed(Arc::new(crate::tools::lsp::LspDiagnosticsTool::new(
        lsp_mgr,
    )));
    attach_parent_mcp_tools(&mut tools, parent, profile, false);
    tools
}

async fn read_async_pipe_bounded<R: tokio::io::AsyncRead + Unpin>(
    mut pipe: R,
    max_bytes: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = pipe.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if out.len() < max_bytes {
            let keep = n.min(max_bytes - out.len());
            out.extend_from_slice(&buf[..keep]);
            if keep < n {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    Ok((out, truncated))
}

async fn run_tokio_command_bounded(
    cmd: &mut Command,
    label: &str,
    timeout: std::time::Duration,
    max_bytes: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>, bool)> {
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn {label}"))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let fut = async move {
        let out_fut = async move {
            match stdout_pipe {
                Some(p) => read_async_pipe_bounded(p, max_bytes).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let err_fut = async move {
            match stderr_pipe {
                Some(p) => read_async_pipe_bounded(p, max_bytes).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let (status, (stdout, out_trunc), (stderr, err_trunc)) =
            tokio::try_join!(child.wait(), out_fut, err_fut)?;
        Ok::<_, std::io::Error>((status, stdout, stderr, out_trunc || err_trunc))
    };
    tokio::time::timeout(timeout, fut)
        .await
        .with_context(|| format!("{label} timed out after {:.0}s", timeout.as_secs_f32()))?
        .with_context(|| format!("{label} execution failed"))
}

#[allow(clippy::too_many_arguments)]
async fn run_verify_command(
    wt_path: &Path,
    cmd_str: &str,
    sandbox_config: crate::sandbox::SandboxConfig,
    env_policy: &crate::codex_config::CodexShellEnvPolicy,
    policy_profile: crate::runtime::PolicyProfile,
    desktop_control_enabled: bool,
    enforce_dangerous_command_guard: bool,
    approval_rules: &Arc<std::sync::Mutex<Vec<crate::runtime::ApprovalRule>>>,
    mcp_manager: Option<&Arc<crate::mcp::McpManager>>,
    tool_approvals: Option<&tokio::sync::mpsc::Sender<ToolApprovalRequest>>,
) -> String {
    let verify_tc = ToolCall {
        id: format!("verify-{}", unique_suffix()),
        name: "bash".into(),
        arguments: json!({ "command": cmd_str }),
    };
    let mut approved_keys = std::collections::HashSet::new();
    if let Err(err) = super::middleware::policy::authorize_tool_call_with(
        &verify_tc,
        &mut approved_keys,
        false,
        sandbox_config.mode,
        policy_profile,
        desktop_control_enabled,
        enforce_dangerous_command_guard,
        approval_rules,
        mcp_manager,
        tool_approvals,
    )
    .await
    {
        return format!("BLOCKED: {err:#}");
    }

    let mut cmd = crate::sandbox::build_sandboxed_shell_command(wt_path, cmd_str, sandbox_config);
    if !env_policy.is_default() {
        if env_policy.inherit.is_none()
            && env_policy.include_only.is_empty()
            && env_policy.exclude.is_empty()
        {
            cmd.envs(&env_policy.set);
        } else {
            let resolved = env_policy.resolve_env(std::env::vars());
            cmd.env_clear();
            cmd.envs(&resolved);
        }
    }
    match run_tokio_command_bounded(
        &mut cmd,
        "verification",
        std::time::Duration::from_secs(60),
        256 * 1024,
    )
    .await
    {
        Ok((status, stdout, stderr, _)) => {
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&stderr)
            );
            let tail: Vec<&str> = combined.lines().rev().take(8).collect();
            let tail_str = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
            if status.success() {
                format!("PASS: {tail_str}")
            } else {
                format!("FAIL ({}): {tail_str}", status)
            }
        }
        Err(err) => format!("FAIL: {err}"),
    }
}

async fn collect_worktree_diff_summary(
    wt_path: &Path,
) -> (Option<String>, Option<String>, Vec<FileChange>) {
    let mut add_cmd = Command::new("git");
    add_cmd.args(["add", "-N", "."]).current_dir(wt_path);
    let _ = run_tokio_command_bounded(
        &mut add_cmd,
        "git add -N",
        std::time::Duration::from_secs(10),
        32 * 1024,
    )
    .await;

    let mut stat_cmd = Command::new("git");
    stat_cmd
        .args(["diff", "--stat", "HEAD"])
        .current_dir(wt_path);
    let mut diff_cmd = Command::new("git");
    diff_cmd.args(["diff", "HEAD"]).current_dir(wt_path);
    let mut numstat_cmd = Command::new("git");
    numstat_cmd
        .args(["diff", "--numstat", "HEAD"])
        .current_dir(wt_path);

    let (stat_res, diff_res, numstat_res) = tokio::join!(
        run_tokio_command_bounded(
            &mut stat_cmd,
            "git diff --stat",
            std::time::Duration::from_secs(10),
            256 * 1024,
        ),
        run_tokio_command_bounded(
            &mut diff_cmd,
            "git diff HEAD",
            std::time::Duration::from_secs(10),
            512 * 1024,
        ),
        run_tokio_command_bounded(
            &mut numstat_cmd,
            "git diff --numstat",
            std::time::Duration::from_secs(10),
            256 * 1024,
        ),
    );

    let stat_out = stat_res
        .ok()
        .map(|(_, o, _, _)| String::from_utf8_lossy(&o).trim().to_string())
        .filter(|s| !s.is_empty());

    let diff_out = diff_res
        .ok()
        .map(|(_, o, _, _)| {
            String::from_utf8_lossy(&o)
                .chars()
                .take(32_768)
                .collect::<String>()
        })
        .filter(|s| !s.trim().is_empty());

    let numstat_raw = numstat_res
        .ok()
        .map(|(_, o, _, _)| String::from_utf8_lossy(&o).into_owned())
        .unwrap_or_default();

    let mut changes = Vec::new();
    for line in numstat_raw.lines() {
        let mut parts = line.split('\t');
        let (Some(a), Some(r), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        changes.push(FileChange {
            path: path.trim().to_string(),
            added: a.trim().parse::<u64>().ok(),
            removed: r.trim().parse::<u64>().ok(),
        });
    }

    (stat_out, diff_out, changes)
}

pub async fn apply_swarm_worktree_patch(
    main_workspace: &Path,
    worker_worktree: &Path,
) -> Result<String> {
    if !worker_worktree.exists() {
        bail!(
            "Worker worktree directory does not exist: {}",
            worker_worktree.display()
        );
    }
    let mut add_cmd = Command::new("git");
    add_cmd
        .args(["add", "-N", "."])
        .current_dir(worker_worktree);
    let _ = run_tokio_command_bounded(
        &mut add_cmd,
        "git add -N",
        std::time::Duration::from_secs(10),
        32 * 1024,
    )
    .await;

    let mut diff_cmd = Command::new("git");
    diff_cmd
        .args(["diff", "--binary", "HEAD"])
        .current_dir(worker_worktree);
    let (diff_status, diff_stdout, diff_stderr, diff_trunc) = run_tokio_command_bounded(
        &mut diff_cmd,
        "git diff --binary",
        std::time::Duration::from_secs(15),
        16 * 1024 * 1024,
    )
    .await
    .context("Failed to extract worker worktree diff")?;
    if !diff_status.success() {
        bail!(
            "git diff in worker worktree failed: {}",
            String::from_utf8_lossy(&diff_stderr).trim()
        );
    }
    anyhow::ensure!(
        !diff_trunc,
        "Worker worktree patch exceeded 16 MiB limit; please split the change"
    );
    if diff_stdout.is_empty() {
        return Ok("No uncommitted changes in worker worktree to apply.".into());
    }

    let mut child = Command::new("git")
        .args(["apply", "--3way", "--whitespace=nowarn", "-"])
        .current_dir(main_workspace)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn git apply in main workspace")?;
    let child_stdin = child.stdin.take();
    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();
    let patch_bytes = diff_stdout.len();
    let io_and_wait = async move {
        let write_fut = async move {
            if let Some(mut pipe) = child_stdin {
                let _ = pipe.write_all(&diff_stdout).await;
                let _ = pipe.shutdown().await;
            }
        };
        let out_fut = async move {
            match child_stdout {
                Some(p) => read_async_pipe_bounded(p, 64 * 1024).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let err_fut = async move {
            match child_stderr {
                Some(p) => read_async_pipe_bounded(p, 128 * 1024).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let ((), out_res, err_res, wait_res) =
            tokio::join!(write_fut, out_fut, err_fut, child.wait());
        let status = wait_res?;
        let _ = out_res?;
        let (stderr_b, _) = err_res?;
        Ok::<_, std::io::Error>((status, stderr_b))
    };
    let (status, stderr_b) = tokio::time::timeout(std::time::Duration::from_secs(30), io_and_wait)
        .await
        .context("git apply timed out after 30s")?
        .context("git apply execution failed")?;
    if !status.success() {
        bail!(
            "Failed to apply swarm worker patch: {}",
            String::from_utf8_lossy(&stderr_b).trim()
        );
    }
    Ok(format!(
        "Applied {patch_bytes} bytes of worker patch cleanly to main workspace."
    ))
}

pub async fn reverse_patch_bytes_in_workspace(
    main_workspace: &Path,
    patch_bytes: &[u8],
) -> Result<String> {
    if patch_bytes.is_empty() {
        return Ok("No patch hunks to reverse.".into());
    }
    let payload = patch_bytes.to_vec();
    let total_bytes = payload.len();
    let mut child = Command::new("git")
        .args(["apply", "-R", "--3way", "--whitespace=nowarn", "-"])
        .current_dir(main_workspace)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn git apply -R in main workspace")?;
    let child_stdin = child.stdin.take();
    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();
    let io_and_wait = async move {
        let write_fut = async move {
            if let Some(mut pipe) = child_stdin {
                let _ = pipe.write_all(&payload).await;
                let _ = pipe.shutdown().await;
            }
        };
        let out_fut = async move {
            match child_stdout {
                Some(p) => read_async_pipe_bounded(p, 64 * 1024).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let err_fut = async move {
            match child_stderr {
                Some(p) => read_async_pipe_bounded(p, 128 * 1024).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let ((), out_res, err_res, wait_res) =
            tokio::join!(write_fut, out_fut, err_fut, child.wait());
        let status = wait_res?;
        let _ = out_res?;
        let (stderr_b, _) = err_res?;
        Ok::<_, std::io::Error>((status, stderr_b))
    };
    let (status, stderr_b) = tokio::time::timeout(std::time::Duration::from_secs(30), io_and_wait)
        .await
        .context("git apply -R timed out after 30s")?
        .context("git apply -R execution failed")?;
    if !status.success() {
        bail!(
            "Failed to reverse worker patch: {}",
            String::from_utf8_lossy(&stderr_b).trim()
        );
    }
    Ok(format!(
        "Reversed {total_bytes} bytes of worker patch cleanly from main workspace."
    ))
}

pub async fn reverse_swarm_worktree_patch(
    main_workspace: &Path,
    worker_worktree: &Path,
) -> Result<String> {
    let mut add_cmd = Command::new("git");
    add_cmd
        .args(["add", "-N", "."])
        .current_dir(worker_worktree);
    let _ = run_tokio_command_bounded(
        &mut add_cmd,
        "git add -N",
        std::time::Duration::from_secs(10),
        64 * 1024,
    )
    .await;

    let mut diff_cmd = Command::new("git");
    diff_cmd
        .args(["diff", "--binary", "HEAD"])
        .current_dir(worker_worktree);
    let (diff_status, diff_stdout, diff_stderr, diff_trunc) = run_tokio_command_bounded(
        &mut diff_cmd,
        "git diff --binary",
        std::time::Duration::from_secs(15),
        16 * 1024 * 1024,
    )
    .await
    .context("Failed to extract worker worktree diff for undo")?;
    if !diff_status.success() {
        bail!(
            "git diff in worker worktree failed: {}",
            String::from_utf8_lossy(&diff_stderr).trim()
        );
    }
    anyhow::ensure!(
        !diff_trunc,
        "Worker worktree patch exceeded 16 MiB limit; cannot auto-reverse"
    );
    if diff_stdout.is_empty() {
        return Ok("No uncommitted changes in worker worktree to reverse.".into());
    }
    reverse_patch_bytes_in_workspace(main_workspace, &diff_stdout).await
}

/// Inspects uncommitted `git diff` changes across multiple settled worker worktrees,
/// computes pairwise file overlap (`WorkflowConflictPair`), and runs a dry-run
/// `git apply --check --3way` of the combined patch stack against `main_workspace`
/// without mutating any file on disk.
pub async fn precheck_swarm_worktree_merge_matrix(
    main_workspace: &Path,
    worker_worktrees: &[(String, PathBuf)],
) -> cnx_protocol::workflow::WorkflowConflictMatrix {
    let mut per_worker_files: Vec<(String, Vec<String>)> = Vec::new();
    let mut combined_patch: Vec<u8> = Vec::new();

    for (node_id, wt_path) in worker_worktrees {
        let mut add_cmd = Command::new("git");
        add_cmd.args(["add", "-N", "."]).current_dir(wt_path);
        let _ = run_tokio_command_bounded(
            &mut add_cmd,
            "git add -N",
            std::time::Duration::from_secs(10),
            64 * 1024,
        )
        .await;

        let mut names_cmd = Command::new("git");
        names_cmd
            .args(["diff", "--name-only", "HEAD"])
            .current_dir(wt_path);
        let files: Vec<String> = match run_tokio_command_bounded(
            &mut names_cmd,
            "git diff --name-only",
            std::time::Duration::from_secs(10),
            256 * 1024,
        )
        .await
        {
            Ok((st, out, _, _)) if st.success() => String::from_utf8_lossy(&out)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };
        per_worker_files.push((node_id.clone(), files));

        let mut diff_cmd = Command::new("git");
        diff_cmd
            .args(["diff", "--binary", "HEAD"])
            .current_dir(wt_path);
        if let Ok((st, out, _, false)) = run_tokio_command_bounded(
            &mut diff_cmd,
            "git diff --binary",
            std::time::Duration::from_secs(15),
            16 * 1024 * 1024,
        )
        .await
        {
            if st.success() && !out.is_empty() {
                combined_patch.extend_from_slice(&out);
                if !combined_patch.ends_with(b"\n") {
                    combined_patch.push(b'\n');
                }
            }
        }
    }

    let mut pairs = Vec::new();
    let mut conflicting_set = std::collections::BTreeSet::new();
    for i in 0..per_worker_files.len() {
        for j in (i + 1)..per_worker_files.len() {
            let overlap: Vec<String> = per_worker_files[i]
                .1
                .iter()
                .filter(|f| per_worker_files[j].1.contains(*f))
                .cloned()
                .collect();
            if !overlap.is_empty() {
                for f in &overlap {
                    conflicting_set.insert(f.clone());
                }
                pairs.push(cnx_protocol::workflow::WorkflowConflictPair {
                    left_node_id: per_worker_files[i].0.clone(),
                    right_node_id: per_worker_files[j].0.clone(),
                    overlapping_files: overlap,
                });
            }
        }
    }

    let dry_run_clean = if combined_patch.is_empty() {
        true
    } else {
        check_patch_bytes_clean_in_workspace(main_workspace, &combined_patch)
            .await
            .is_ok()
    };
    let clean_atomic_apply = dry_run_clean && pairs.is_empty();
    cnx_protocol::workflow::WorkflowConflictMatrix {
        checked: true,
        clean_atomic_apply,
        conflicting_files: conflicting_set.into_iter().collect(),
        pairs,
    }
}

async fn check_patch_bytes_clean_in_workspace(
    main_workspace: &Path,
    patch_bytes: &[u8],
) -> Result<()> {
    let payload = patch_bytes.to_vec();
    let mut child = Command::new("git")
        .args(["apply", "--check", "--whitespace=nowarn", "-"])
        .current_dir(main_workspace)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn git apply --check")?;
    let child_stdin = child.stdin.take();
    let child_stderr = child.stderr.take();
    let io_fut = async move {
        let write_fut = async move {
            if let Some(mut pipe) = child_stdin {
                let _ = pipe.write_all(&payload).await;
                let _ = pipe.shutdown().await;
            }
        };
        let err_fut = async move {
            match child_stderr {
                Some(p) => read_async_pipe_bounded(p, 128 * 1024).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let ((), err_res, wait_res) = tokio::join!(write_fut, err_fut, child.wait());
        Ok::<_, std::io::Error>((wait_res?, err_res?.0))
    };
    let (status, stderr_b) = tokio::time::timeout(std::time::Duration::from_secs(20), io_fut)
        .await
        .context("git apply --check timed out")?
        .context("git apply --check IO error")?;
    if !status.success() {
        bail!(
            "Pre-merge check detected conflicts: {}",
            String::from_utf8_lossy(&stderr_b).trim()
        );
    }
    Ok(())
}

/// Atomically pre-checks and applies all uncommitted diffs from `worker_worktrees` into
/// `main_workspace`. If any slice conflicts, zero files in `main_workspace` are modified.
pub async fn apply_all_swarm_worktree_patches_atomic(
    main_workspace: &Path,
    worker_worktrees: &[PathBuf],
) -> Result<String> {
    let mut combined_patch: Vec<u8> = Vec::new();
    let mut slice_count = 0usize;
    let mut seen_files = std::collections::BTreeSet::new();
    for wt in worker_worktrees {
        if !wt.exists() {
            continue;
        }
        let mut add_cmd = Command::new("git");
        add_cmd.args(["add", "-N", "."]).current_dir(wt);
        let _ = run_tokio_command_bounded(
            &mut add_cmd,
            "git add -N",
            std::time::Duration::from_secs(10),
            64 * 1024,
        )
        .await;

        let mut names_cmd = Command::new("git");
        names_cmd
            .args(["diff", "--name-only", "HEAD"])
            .current_dir(wt);
        let (names_st, names_out, names_err, _) = run_tokio_command_bounded(
            &mut names_cmd,
            "git diff --name-only",
            std::time::Duration::from_secs(10),
            256 * 1024,
        )
        .await
        .context("Failed to inspect worker modified files for atomic apply")?;
        if !names_st.success() {
            bail!(
                "git diff --name-only failed in {}: {}",
                wt.display(),
                String::from_utf8_lossy(&names_err).trim()
            );
        }
        for file in String::from_utf8_lossy(&names_out)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !seen_files.insert(file.to_string()) {
                bail!(
                    "Cannot atomically merge overlapping worker file '{file}'; resolve conflicts first"
                );
            }
        }

        let mut diff_cmd = Command::new("git");
        diff_cmd.args(["diff", "--binary", "HEAD"]).current_dir(wt);
        let (st, out, err_b, trunc) = run_tokio_command_bounded(
            &mut diff_cmd,
            "git diff --binary",
            std::time::Duration::from_secs(15),
            16 * 1024 * 1024,
        )
        .await
        .context("Failed to extract worker diff for atomic apply")?;
        if !st.success() {
            bail!(
                "git diff failed in {}: {}",
                wt.display(),
                String::from_utf8_lossy(&err_b).trim()
            );
        }
        anyhow::ensure!(!trunc, "Worker diff exceeded 16 MiB cap");
        if !out.is_empty() {
            slice_count += 1;
            combined_patch.extend_from_slice(&out);
            if !combined_patch.ends_with(b"\n") {
                combined_patch.push(b'\n');
            }
        }
    }
    if combined_patch.is_empty() {
        return Ok("No uncommitted changes across worker worktrees to apply.".into());
    }
    check_patch_bytes_clean_in_workspace(main_workspace, &combined_patch).await?;

    let total_bytes = combined_patch.len();
    let mut child = Command::new("git")
        .args(["apply", "--whitespace=nowarn", "-"])
        .current_dir(main_workspace)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn atomic git apply in main workspace")?;
    let child_stdin = child.stdin.take();
    let child_stderr = child.stderr.take();
    let io_fut = async move {
        let write_fut = async move {
            if let Some(mut pipe) = child_stdin {
                let _ = pipe.write_all(&combined_patch).await;
                let _ = pipe.shutdown().await;
            }
        };
        let err_fut = async move {
            match child_stderr {
                Some(p) => read_async_pipe_bounded(p, 128 * 1024).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let ((), err_res, wait_res) = tokio::join!(write_fut, err_fut, child.wait());
        Ok::<_, std::io::Error>((wait_res?, err_res?.0))
    };
    let (status, stderr_b) = tokio::time::timeout(std::time::Duration::from_secs(30), io_fut)
        .await
        .context("atomic git apply timed out")?
        .context("atomic git apply IO failed")?;
    if !status.success() {
        bail!(
            "Atomic multi-worktree apply failed: {}",
            String::from_utf8_lossy(&stderr_b).trim()
        );
    }
    Ok(format!(
        "Atomically applied {slice_count} worker slice(s) ({total_bytes} bytes) cleanly to main workspace."
    ))
}

pub async fn cleanup_swarm_worktree(
    main_workspace: &Path,
    worker_worktree: &Path,
    branch_name: Option<&str>,
) -> Result<()> {
    let main = main_workspace.to_path_buf();
    let wt = worker_worktree.to_path_buf();
    let branch = branch_name.map(str::to_string);
    tokio::task::spawn_blocking(move || {
        crate::worktree::remove_thread_worktree(&main, &wt, branch.as_deref(), true)
    })
    .await
    .context("cleanup_swarm_worktree join error")??;
    Ok(())
}

fn normalize_read_only_tool_name(raw: &str) -> &str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read" | "read_file" => "read_file",
        "grep" => "grep",
        "glob" | "find" => "find",
        _ => raw.trim(),
    }
}

fn read_only_tools_for_profile(
    parent: &PiAgent,
    profile: Option<&crate::workspace_context::SubagentProfile>,
) -> crate::tools::ToolRegistry {
    let mut tools = crate::tools::ToolRegistry::new();
    let allow: Option<Vec<&str>> = profile.and_then(|p| {
        p.tools.as_ref().map(|list| {
            list.iter()
                .map(|s| normalize_read_only_tool_name(s))
                .collect()
        })
    });
    let deny: Vec<&str> = profile
        .and_then(|p| p.disallowed_tools.as_ref())
        .map(|list| {
            list.iter()
                .map(|s| normalize_read_only_tool_name(s))
                .collect()
        })
        .unwrap_or_default();

    // Preserve parent-owned wrappers and restrictions; never grant write/bash tools.
    for name in ["read_file", "grep", "find"] {
        if let Some(allowed) = &allow {
            if !allowed.contains(&name) {
                continue;
            }
        }
        if deny.contains(&name) {
            continue;
        }
        if let Some(tool) = parent.tools.get(name) {
            tools.register(tool);
        }
    }
    let has_kb_context = parent
        .local_memory_appendix
        .as_deref()
        .is_some_and(|s| s.contains("[Indexed Reference Docs & Repo Wiki"));
    let profile_requests_kb = allow.as_ref().is_some_and(|list| {
        list.iter()
            .any(|t| matches!(*t, "kb_list_sources" | "kb_search" | "kb_read_section"))
    });
    if has_kb_context || profile_requests_kb {
        for name in ["kb_list_sources", "kb_search", "kb_read_section"] {
            if let Some(allowed) = &allow {
                if !allowed.contains(&name) {
                    continue;
                }
            }
            if deny.contains(&name) {
                continue;
            }
            if let Some(tool) = parent.tools.get(name) {
                tools.register(tool);
            }
        }
    }
    attach_parent_mcp_tools(&mut tools, parent, profile, true);
    tools
}

fn mcp_rule_matches(pattern: &str, tool_name: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    let t = tool_name.to_ascii_lowercase();
    if p == "*" || p == "mcp" || p == "mcp_*" || p == "mcp__*" {
        return true;
    }
    if let Some(prefix) = p.strip_suffix('*') {
        return t.starts_with(prefix);
    }
    t == p
}

fn mcp_tool_tokens(tool_name: &str) -> Vec<String> {
    let raw_tool = tool_name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.rsplit_once("__").map(|(_, name)| name))
        .unwrap_or(tool_name);
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut prev_lower_or_digit = false;
    for ch in raw_tool.chars() {
        if matches!(ch, '_' | '-' | '.' | '/' | ' ' | ':') {
            if !cur.is_empty() {
                tokens.push(cur.to_ascii_lowercase());
                cur.clear();
            }
            prev_lower_or_digit = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower_or_digit && !cur.is_empty() {
            tokens.push(cur.to_ascii_lowercase());
            cur.clear();
        }
        cur.push(ch);
        prev_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
    }
    if !cur.is_empty() {
        tokens.push(cur.to_ascii_lowercase());
    }
    tokens
}

pub(crate) fn is_read_only_mcp_tool(tool_name: &str) -> bool {
    let lower = tool_name.to_ascii_lowercase();
    if lower == "mcp_read_resource" || lower == "mcp_get_prompt" {
        return true;
    }
    let tokens = mcp_tool_tokens(tool_name);
    const MUTATING_VERBS: &[&str] = &[
        "delete",
        "remove",
        "write",
        "create",
        "update",
        "set",
        "put",
        "post",
        "patch",
        "drop",
        "exec",
        "execute",
        "run",
        "kill",
        "send",
        "publish",
        "merge",
        "push",
        "reset",
        "destroy",
        "modify",
        "edit",
        "apply",
        "install",
        "uninstall",
        "start",
        "stop",
        "restart",
        "append",
        "insert",
        "upsert",
        "rename",
        "move",
        "copy",
        "chmod",
        "chown",
        "close",
        "cancel",
        "trigger",
        "approve",
        "reject",
        "revoke",
    ];
    if tokens.iter().any(|t| MUTATING_VERBS.contains(&t.as_str())) {
        return false;
    }
    const READONLY_VERBS: &[&str] = &[
        "get", "list", "read", "search", "query", "fetch", "describe", "inspect", "find", "show",
        "view", "count", "check", "stat", "status", "info", "lookup", "resolve", "whoami",
    ];
    tokens.iter().any(|t| READONLY_VERBS.contains(&t.as_str()))
}

fn attach_parent_mcp_tools(
    tools: &mut crate::tools::ToolRegistry,
    parent: &PiAgent,
    profile: Option<&crate::workspace_context::SubagentProfile>,
    read_only_mode: bool,
) {
    let allow: Option<&Vec<String>> = profile.and_then(|p| p.tools.as_ref());
    let deny: Option<&Vec<String>> = profile.and_then(|p| p.disallowed_tools.as_ref());

    for tool in parent.tools.iter_tools() {
        let name = tool.name();
        let is_mcp =
            name.starts_with("mcp__") || name == "mcp_read_resource" || name == "mcp_get_prompt";
        if !is_mcp {
            continue;
        }
        if deny.is_some_and(|list| list.iter().any(|pat| mcp_rule_matches(pat, name))) {
            continue;
        }
        let explicitly_allowed =
            allow.is_some_and(|list| list.iter().any(|pat| mcp_rule_matches(pat, name)));
        if let Some(allow_list) = allow {
            // If profile specifies an explicit allowlist containing MCP patterns or standard tools,
            // enforce it when any entry targets MCP or non-wildcard tools.
            let _ = allow_list;
            if !explicitly_allowed {
                continue;
            }
        } else if read_only_mode && !is_read_only_mcp_tool(name) {
            continue;
        }
        tools.register(Arc::clone(tool));
    }
}

async fn emit(tx: &mpsc::Sender<AgentEvent>, snapshot: &WorkflowSnapshot) {
    let _ = tx
        .send(AgentEvent::WorkflowUpdated(Box::new(snapshot.clone())))
        .await;
}

fn preview(value: &str) -> String {
    let mut chars = value.chars();
    let mut text: String = chars.by_ref().take(16_384).collect();
    if chars.next().is_some() {
        text.push_str("\n… [preview truncated]");
    }
    text
}

fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ModelConfig;

    #[test]
    fn subagent_capability_ceiling_never_exceeds_parent_sandbox_or_policy() {
        let mut parent = PiAgent::new(".", ModelConfig::default());
        parent.sandbox_config.mode = crate::sandbox::SandboxMode::WorkspaceWrite;
        parent.sandbox_config.allow_network = false;
        parent.desktop_control_enabled = false;
        parent.enforce_dangerous_command_guard = true;
        parent.policy_profile = crate::runtime::PolicyProfile::CodexStrict;

        let mut child = parent.clone();
        child.sandbox_config.mode = crate::sandbox::SandboxMode::FullAccess;
        child.sandbox_config.allow_network = true;
        child.desktop_control_enabled = true;
        child.enforce_dangerous_command_guard = false;
        child.policy_profile = crate::runtime::PolicyProfile::PiUnrestricted;

        clamp_child_capabilities_to_parent(&parent, &mut child, DelegationMode::WorktreeWrite);
        assert_eq!(
            child.sandbox_config.mode,
            crate::sandbox::SandboxMode::WorkspaceWrite
        );
        assert!(!child.sandbox_config.allow_network);
        assert!(!child.desktop_control_enabled);
        assert!(child.enforce_dangerous_command_guard);
        assert_eq!(
            child.policy_profile,
            crate::runtime::PolicyProfile::CodexStrict
        );

        clamp_child_capabilities_to_parent(&parent, &mut child, DelegationMode::ReadOnly);
        assert_eq!(
            child.sandbox_config.mode,
            crate::sandbox::SandboxMode::ReadOnly
        );
    }

    #[tokio::test]
    async fn plan_mode_and_readonly_sandbox_block_worktree_write_delegation() {
        let call = ToolCall {
            id: "del-1".into(),
            name: TOOL_NAME.into(),
            arguments: json!({
                "mode": "worktree_write",
                "tasks": [{ "label": "W", "prompt": "Edit file" }]
            }),
        };
        let msgs = vec![Message::user("do it")];
        let (tx, _rx) = mpsc::channel(4);

        let mut agent = PiAgent::new(".", ModelConfig::default());
        agent.plan_mode = true;
        let err_plan = execute(&agent, &call, &msgs, &tx).await.unwrap_err();
        assert!(err_plan.to_string().contains("blocked"));

        agent.plan_mode = false;
        agent.sandbox_config.mode = crate::sandbox::SandboxMode::ReadOnly;
        let err_ro = execute(&agent, &call, &msgs, &tx).await.unwrap_err();
        assert!(err_ro.to_string().contains("blocked"));
    }

    #[test]
    fn parse_review_verdict_reads_verdict_line() {
        assert_eq!(
            parse_review_verdict("VERDICT: PASS\nLooks good."),
            Some(false)
        );
        assert_eq!(
            parse_review_verdict("VERDICT: NEEDS_WORK\nMissing tests."),
            Some(true)
        );
        assert_eq!(
            parse_review_verdict("\n\nVERDICT: NEEDS_WORK extra words"),
            Some(true)
        );
        assert_eq!(parse_review_verdict("no verdict here"), None);
        assert_eq!(parse_review_verdict(""), None);
    }

    #[test]
    fn parse_review_spec_max_rounds_defaults_one_and_caps_two() {
        let default = parse_review_spec(Some(&json!({}))).unwrap().unwrap();
        assert_eq!(default.max_rounds, 1);

        let two = parse_review_spec(Some(&json!({ "max_rounds": 2 })))
            .unwrap()
            .unwrap();
        assert_eq!(two.max_rounds, 2);

        let capped = parse_review_spec(Some(&json!({ "max_rounds": 99 })))
            .unwrap()
            .unwrap();
        assert_eq!(capped.max_rounds, 2);

        let zero = parse_review_spec(Some(&json!({ "max_rounds": 0 })))
            .unwrap()
            .unwrap();
        assert_eq!(zero.max_rounds, 0);

        assert!(parse_review_spec(Some(&json!({ "max_rounds": "2" }))).is_err());
    }

    #[test]
    fn parse_review_spec_defaults_strong_tier_and_validates_input() {
        assert!(parse_review_spec(None).unwrap().is_none());
        assert!(parse_review_spec(Some(&Value::Null)).unwrap().is_none());

        let bare = parse_review_spec(Some(&json!({})))
            .unwrap()
            .expect("present");
        assert_eq!(bare.model_tier, "strong");
        assert!(bare.prompt.is_none());
        assert_eq!(bare.max_rounds, 1);

        let full = parse_review_spec(Some(&json!({
            "model_tier": "fast",
            "prompt": "focus on unsafe code"
        })))
        .unwrap()
        .expect("present");
        assert_eq!(full.model_tier, "fast");
        assert_eq!(full.prompt.as_deref(), Some("focus on unsafe code"));

        assert!(parse_review_spec(Some(&json!({"model_tier": "bogus"}))).is_err());
        assert!(parse_review_spec(Some(&json!("not-an-object"))).is_err());
    }

    #[test]
    fn is_read_only_mcp_tool_uses_word_boundaries_and_rejects_mutating_verbs() {
        assert!(!is_read_only_mcp_tool("mcp__srv__delete_target"));
        assert!(!is_read_only_mcp_tool("mcp__srv__delete_thread"));
        assert!(!is_read_only_mcp_tool("mcp__readwise__delete_note"));
        assert!(!is_read_only_mcp_tool("mcp__srv__update_list"));
        assert!(!is_read_only_mcp_tool("mcp__srv__createQuery"));
        assert!(is_read_only_mcp_tool("mcp__srv__get_issue"));
        assert!(is_read_only_mcp_tool("mcp__srv__list_prs"));
        assert!(is_read_only_mcp_tool("mcp__srv__searchCode"));
        assert!(is_read_only_mcp_tool("mcp_read_resource"));
    }

    #[test]
    fn list_persisted_subagent_runs_bounds_deserialization_and_sorts_latest_first() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..24u64 {
            let run = PersistedSubagentRun {
                worker_id: format!("w-{i}"),
                label: format!("Worker {i}"),
                profile_name: None,
                model: "gpt-5.4".into(),
                status: "completed".into(),
                updated_at: 1000 + i,
                parent_session_id: "sess-1".into(),
                worktree_path: None,
                branch_name: None,
                messages: vec![Message::user("check")],
            };
            std::fs::write(
                dir.path().join(format!("w-{i:02}.json")),
                serde_json::to_vec(&run).unwrap(),
            )
            .unwrap();
        }
        let top = list_persisted_subagent_runs_in_dir(dir.path(), 4);
        assert_eq!(top.len(), 4);
        assert_eq!(top[0].updated_at, 1023);
        assert_eq!(top[3].updated_at, 1020);
    }

    #[test]
    fn build_initial_workflow_stages_creates_ordered_pipeline_with_waiting_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let agent =
            crate::agent::AgentBuilder::new(dir.path().to_path_buf(), ModelConfig::default())
                .build();
        let tasks = vec![
            TaskSpec {
                label: "Audit schema".into(),
                prompt: "Inspect schema".into(),
                profile: None,
                model_tier: "fast".into(),
                resume_worker_id: None,
                verify_cmd: None,
                stage: 1,
                stage_label: Some("Discovery".into()),
                workspace_root: None,
            },
            TaskSpec {
                label: "Patch handler".into(),
                prompt: "Implement fix".into(),
                profile: None,
                model_tier: "strong".into(),
                resume_worker_id: None,
                verify_cmd: None,
                stage: 2,
                stage_label: Some("Implementation".into()),
                workspace_root: None,
            },
        ];
        let (stages, waiting_on) =
            build_initial_workflow_stages(&agent, "wf-multi", "Parallel analysis", &tasks);
        assert_eq!(stages.len(), 2);
        assert_eq!(stages[0].id, "stage-1");
        assert_eq!(stages[0].label, "Discovery");
        assert_eq!(stages[0].status, Status::Running);
        assert_eq!(stages[1].id, "stage-2");
        assert_eq!(stages[1].label, "Implementation");
        assert_eq!(stages[1].status, Status::Waiting);
        assert_eq!(stages[1].nodes[0].status, Status::Waiting);
        assert_eq!(
            waiting_on.get("stage-2"),
            Some(&vec!["Audit schema".to_string()])
        );
    }

    #[tokio::test]
    async fn apply_and_reverse_swarm_worktree_patch_restores_workspace_bytes() {
        let main_dir = tempfile::tempdir().unwrap();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@example.com"][..],
            &["config", "user.name", "Test"][..],
        ] {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(main_dir.path())
                .status()
                .unwrap();
            assert!(status.success());
        }
        let target = main_dir.path().join("lib.rs");
        std::fs::write(
            &target,
            "pub fn value() -> i32 { 1 }
",
        )
        .unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(main_dir.path())
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(main_dir.path())
            .status()
            .unwrap()
            .success());

        let wt =
            crate::worktree::create_thread_worktree(main_dir.path(), "undo-roundtrip").unwrap();
        std::fs::write(
            wt.path.join("lib.rs"),
            "pub fn value() -> i32 { 42 }
",
        )
        .unwrap();

        apply_swarm_worktree_patch(main_dir.path(), &wt.path)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "pub fn value() -> i32 { 42 }
"
        );

        reverse_swarm_worktree_patch(main_dir.path(), &wt.path)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "pub fn value() -> i32 { 1 }
"
        );
        let _ = cleanup_swarm_worktree(main_dir.path(), &wt.path, Some(&wt.branch)).await;
    }
    #[tokio::test]
    async fn conflict_matrix_and_atomic_apply_detect_overlap_and_merge_disjoint_slices() {
        let main_dir = tempfile::tempdir().unwrap();
        for args in [
            &["init"][..],
            &["config", "user.email", "test@local.dev"][..],
            &["config", "user.name", "Test"][..],
        ] {
            assert!(std::process::Command::new("git")
                .args(args)
                .current_dir(main_dir.path())
                .status()
                .unwrap()
                .success());
        }
        std::fs::write(main_dir.path().join("a.rs"), "pub fn a() -> i32 { 1 }\n").unwrap();
        std::fs::write(main_dir.path().join("b.rs"), "pub fn b() -> i32 { 2 }\n").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(main_dir.path())
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-m", "base"])
            .current_dir(main_dir.path())
            .status()
            .unwrap()
            .success());

        let wt1 = crate::worktree::create_thread_worktree(main_dir.path(), "slice-a").unwrap();
        let wt2 = crate::worktree::create_thread_worktree(main_dir.path(), "slice-b").unwrap();
        std::fs::write(wt1.path.join("a.rs"), "pub fn a() -> i32 { 10 }\n").unwrap();
        std::fs::write(wt2.path.join("b.rs"), "pub fn b() -> i32 { 20 }\n").unwrap();

        let matrix = precheck_swarm_worktree_merge_matrix(
            main_dir.path(),
            &[
                ("agent-0".into(), wt1.path.clone()),
                ("agent-1".into(), wt2.path.clone()),
            ],
        )
        .await;
        assert!(matrix.checked);
        assert!(matrix.clean_atomic_apply);
        assert!(matrix.pairs.is_empty());

        std::fs::write(wt2.path.join("a.rs"), "pub fn a() -> i32 { 99 }\n").unwrap();
        let conflict_matrix = precheck_swarm_worktree_merge_matrix(
            main_dir.path(),
            &[
                ("agent-0".into(), wt1.path.clone()),
                ("agent-1".into(), wt2.path.clone()),
            ],
        )
        .await;
        assert!(!conflict_matrix.clean_atomic_apply);
        assert_eq!(conflict_matrix.conflicting_files, vec!["a.rs".to_string()]);
        assert!(apply_all_swarm_worktree_patches_atomic(
            main_dir.path(),
            &[wt1.path.clone(), wt2.path.clone()]
        )
        .await
        .is_err());
        assert_eq!(
            std::fs::read_to_string(main_dir.path().join("a.rs")).unwrap(),
            "pub fn a() -> i32 { 1 }\n"
        );
        assert_eq!(
            std::fs::read_to_string(main_dir.path().join("b.rs")).unwrap(),
            "pub fn b() -> i32 { 2 }\n"
        );

        std::fs::write(wt2.path.join("a.rs"), "pub fn a() -> i32 { 1 }\n").unwrap();
        apply_all_swarm_worktree_patches_atomic(
            main_dir.path(),
            &[wt1.path.clone(), wt2.path.clone()],
        )
        .await
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(main_dir.path().join("a.rs")).unwrap(),
            "pub fn a() -> i32 { 10 }\n"
        );
        assert_eq!(
            std::fs::read_to_string(main_dir.path().join("b.rs")).unwrap(),
            "pub fn b() -> i32 { 20 }\n"
        );
        let _ = cleanup_swarm_worktree(main_dir.path(), &wt1.path, Some(&wt1.branch)).await;
        let _ = cleanup_swarm_worktree(main_dir.path(), &wt2.path, Some(&wt2.branch)).await;
    }

    #[tokio::test]
    async fn approval_provenance_wrapper_stamps_stage_and_worker_badge() {
        let (parent_tx, mut parent_rx) = mpsc::channel(4);
        let wrapped =
            wrap_worker_tool_approvals_with_provenance(Some(&parent_tx), "Stage 2", "Patch API")
                .unwrap();
        let (dec_tx, _dec_rx) = tokio::sync::oneshot::channel();
        wrapped
            .send(crate::agent::ToolApprovalRequest {
                call: crate::types::ToolCall {
                    id: "c1".into(),
                    name: "bash".into(),
                    arguments: serde_json::json!({"command": "cargo test"}),
                },
                reason: "Needs approval".into(),
                approval_key: "bash:cargo test".into(),
                decision: dec_tx,
            })
            .await
            .unwrap();
        let received = parent_rx.recv().await.unwrap();
        assert_eq!(received.reason, "[Stage 2 · Patch API] Needs approval");
    }
}
