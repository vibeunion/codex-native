//! Structured Workflow Run Journaling, deterministic snapshot reduction,
//! `ImportedRunCache` checkpoint resumption, Saved Workflows, and offline
//! JSON Replay Fixtures (`WorkflowReplayFixture`).

use anyhow::{bail, Context, Result};
use cnx_policy::hook_trust::sha256_hex;
use cnx_protocol::workflow::{
    FileChange, Node, SavedWorkflowSpec, SavedWorkflowTaskSpec, Stage, StageProgress, Status,
    WorkflowArtifact, WorkflowArtifactKind, WorkflowRunMeta, WorkflowSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn sanitize_run_id(raw: &str) -> Option<String> {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(96)
        .collect();
    (!clean.is_empty() && clean != "." && clean != "..").then_some(clean)
}

pub fn default_workflow_journals_dir() -> PathBuf {
    crate::default_managed_data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("workflow_journals")
}

pub fn default_saved_workflows_dir() -> PathBuf {
    crate::default_managed_data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("workflows")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowToolTrace {
    pub stage_id: String,
    pub node_id: String,
    pub call_id: String,
    pub tool_name: String,
    pub arguments: Value,
    #[serde(default)]
    pub output_preview: String,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkflowJournalPayload {
    RunCreated {
        parent_message_id: String,
        title: String,
        model: String,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        resumed_from: Option<String>,
        stages: Vec<Stage>,
        #[serde(default)]
        waiting_on: BTreeMap<String, Vec<String>>,
        #[serde(default)]
        task_specs: Vec<SavedWorkflowTaskSpec>,
    },
    StageStatusChanged {
        stage_id: String,
        status: Status,
        #[serde(default)]
        progress: Option<StageProgress>,
    },
    NodeUpdated {
        stage_id: String,
        node: Box<Node>,
    },
    ToolCallRecorded {
        trace: WorkflowToolTrace,
    },
    ArtifactPublished {
        artifact: WorkflowArtifact,
    },
    ChangesRecorded {
        changes: Vec<FileChange>,
    },
    RunSettled {
        status: Status,
        #[serde(default)]
        delivery: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkflowJournalEvent {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub run_id: String,
    pub payload: WorkflowJournalPayload,
}

struct WorkflowJournalWriterState {
    writer: std::io::BufWriter<std::fs::File>,
    next_seq: u64,
    unflushed_events: usize,
}

impl Drop for WorkflowJournalWriterState {
    fn drop(&mut self) {
        let _ = self.writer.flush();
    }
}

fn count_non_empty_lines_streaming(path: &Path) -> u64 {
    use std::io::BufRead as _;
    let Ok(file) = std::fs::File::open(path) else {
        return 0;
    };
    let mut reader = std::io::BufReader::with_capacity(8 * 1024, file);
    let mut line = String::new();
    let mut count = 0u64;
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if !line.trim().is_empty() {
            count += 1;
        }
        line.clear();
    }
    count
}

fn payload_requires_immediate_flush(payload: &WorkflowJournalPayload) -> bool {
    matches!(
        payload,
        WorkflowJournalPayload::RunCreated { .. }
            | WorkflowJournalPayload::StageStatusChanged { .. }
            | WorkflowJournalPayload::ArtifactPublished { .. }
            | WorkflowJournalPayload::ChangesRecorded { .. }
            | WorkflowJournalPayload::RunSettled { .. }
    )
}

/// Append-only per-run journal handle holding a persistent buffered file descriptor
/// to eliminate per-event `open()` + `flush()` syscall amplification under high-concurrency swarms.
#[derive(Clone)]
pub struct WorkflowRunJournal {
    run_id: String,
    journal_path: PathBuf,
    state: std::sync::Arc<std::sync::Mutex<WorkflowJournalWriterState>>,
}

impl std::fmt::Debug for WorkflowRunJournal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowRunJournal")
            .field("run_id", &self.run_id)
            .field("journal_path", &self.journal_path)
            .finish()
    }
}

impl WorkflowRunJournal {
    pub fn open_default(run_id: &str) -> Option<Self> {
        Self::open_in_dir(&default_workflow_journals_dir(), run_id)
    }

    pub fn open_in_dir(dir: &Path, run_id: &str) -> Option<Self> {
        let clean = sanitize_run_id(run_id)?;
        let _ = std::fs::create_dir_all(dir);
        let journal_path = dir.join(format!("{clean}.jsonl"));
        let existing_count = count_non_empty_lines_streaming(&journal_path);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&journal_path)
            .ok()?;
        let state = WorkflowJournalWriterState {
            writer: std::io::BufWriter::with_capacity(16 * 1024, file),
            next_seq: existing_count + 1,
            unflushed_events: 0,
        };
        Some(Self {
            run_id: clean,
            journal_path,
            state: std::sync::Arc::new(std::sync::Mutex::new(state)),
        })
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn path(&self) -> &Path {
        &self.journal_path
    }

    pub fn flush(&self) {
        if let Ok(mut guard) = self.state.lock() {
            let _ = guard.writer.flush();
            guard.unflushed_events = 0;
        }
    }

    pub fn append(&mut self, payload: WorkflowJournalPayload) -> Option<WorkflowJournalEvent> {
        let force_flush = payload_requires_immediate_flush(&payload);
        let mut guard = self.state.lock().ok()?;
        let ev = WorkflowJournalEvent {
            seq: guard.next_seq,
            timestamp_ms: now_epoch_ms(),
            run_id: self.run_id.clone(),
            payload,
        };
        let line = serde_json::to_string(&ev).ok()?;
        writeln!(guard.writer, "{line}").ok()?;
        guard.next_seq += 1;
        guard.unflushed_events += 1;
        if force_flush || guard.unflushed_events >= 8 {
            let _ = guard.writer.flush();
            guard.unflushed_events = 0;
        }
        Some(ev)
    }
}

pub fn load_workflow_journal_in_dir(dir: &Path, run_id: &str) -> Result<Vec<WorkflowJournalEvent>> {
    let clean =
        sanitize_run_id(run_id).with_context(|| format!("Invalid workflow run_id `{run_id}`"))?;
    let path = dir.join(format!("{clean}.jsonl"));
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("Workflow journal not found at {}", path.display()))?;
    let mut events = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let ev: WorkflowJournalEvent = serde_json::from_str(trimmed)
            .with_context(|| format!("Corrupt journal event at line {}", idx + 1))?;
        events.push(ev);
    }
    events.sort_by_key(|e| e.seq);
    Ok(events)
}

pub fn load_workflow_journal(run_id: &str) -> Result<Vec<WorkflowJournalEvent>> {
    load_workflow_journal_in_dir(&default_workflow_journals_dir(), run_id)
}

/// Deterministically reduces an ordered `WorkflowJournalEvent` stream back into
/// a canonical `WorkflowSnapshot` and extracted `WorkflowToolTrace` list.
pub fn reduce_workflow_journal(
    events: &[WorkflowJournalEvent],
) -> Option<(WorkflowSnapshot, Vec<WorkflowToolTrace>)> {
    let mut snapshot: Option<WorkflowSnapshot> = None;
    let mut traces: Vec<WorkflowToolTrace> = Vec::new();

    for ev in events {
        match &ev.payload {
            WorkflowJournalPayload::RunCreated {
                parent_message_id,
                title,
                model,
                mode,
                resumed_from,
                stages,
                waiting_on,
                task_specs,
            } => {
                snapshot = Some(WorkflowSnapshot {
                    id: ev.run_id.clone(),
                    revision: ev.seq,
                    parent_message_id: parent_message_id.clone(),
                    title: title.clone(),
                    model: model.clone(),
                    status: Status::Running,
                    stages: stages.clone(),
                    delivery: String::new(),
                    changes: Vec::new(),
                    meta: Some(WorkflowRunMeta {
                        journal_id: Some(ev.run_id.clone()),
                        resumed_from: resumed_from.clone(),
                        mode: mode.clone(),
                        waiting_on: waiting_on.clone(),
                        artifacts: Vec::new(),
                        task_specs: task_specs.clone(),
                        ..Default::default()
                    }),
                });
            }
            WorkflowJournalPayload::StageStatusChanged {
                stage_id,
                status,
                progress,
            } => {
                if let Some(snap) = snapshot.as_mut() {
                    snap.revision = ev.seq;
                    if let Some(stage) = snap.stages.iter_mut().find(|s| s.id == *stage_id) {
                        stage.status = *status;
                        if progress.is_some() {
                            stage.progress = *progress;
                        }
                    }
                }
            }
            WorkflowJournalPayload::NodeUpdated { stage_id, node } => {
                if let Some(snap) = snapshot.as_mut() {
                    snap.revision = ev.seq;
                    if let Some(stage) = snap.stages.iter_mut().find(|s| s.id == *stage_id) {
                        if let Some(existing) = stage.nodes.iter_mut().find(|n| n.id == node.id) {
                            *existing = (**node).clone();
                        } else {
                            stage.nodes.push((**node).clone());
                        }
                    }
                }
            }
            WorkflowJournalPayload::ToolCallRecorded { trace } => {
                traces.push(trace.clone());
                if let Some(snap) = snapshot.as_mut() {
                    snap.revision = ev.seq;
                }
            }
            WorkflowJournalPayload::ArtifactPublished { artifact } => {
                if let Some(snap) = snapshot.as_mut() {
                    snap.revision = ev.seq;
                    let meta = snap.meta.get_or_insert_with(WorkflowRunMeta::default);
                    if let Some(existing) = meta.artifacts.iter_mut().find(|a| a.id == artifact.id)
                    {
                        *existing = artifact.clone();
                    } else {
                        meta.artifacts.push(artifact.clone());
                    }
                }
            }
            WorkflowJournalPayload::ChangesRecorded { changes } => {
                if let Some(snap) = snapshot.as_mut() {
                    snap.revision = ev.seq;
                    for ch in changes {
                        if let Some(existing) = snap.changes.iter_mut().find(|c| c.path == ch.path)
                        {
                            *existing = ch.clone();
                        } else {
                            snap.changes.push(ch.clone());
                        }
                    }
                }
            }
            WorkflowJournalPayload::RunSettled { status, delivery } => {
                if let Some(snap) = snapshot.as_mut() {
                    snap.revision = ev.seq;
                    snap.status = *status;
                    if !delivery.is_empty() {
                        snap.delivery = delivery.clone();
                    }
                    if matches!(status, Status::Interrupted) {
                        snap.interrupt();
                    }
                }
            }
        }
    }

    snapshot.map(|s| (s, traces))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedWorkerCheckpoint {
    pub index: usize,
    pub node_id: String,
    pub label: String,
    pub status: Status,
    pub worker_id: Option<String>,
    pub worktree_path: Option<String>,
    pub branch_name: Option<String>,
    pub completed: bool,
    pub summary_excerpt: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedRunCache {
    pub source_run_id: String,
    pub title: String,
    pub mode: String,
    pub completed_workers: usize,
    pub pending_or_failed_workers: usize,
    pub workers: Vec<ImportedWorkerCheckpoint>,
}

/// Extracts an `ImportedRunCache` checkpoint from an interrupted, failed, or
/// completed `WorkflowSnapshot` so users can amend and resume without re-running
/// already settled worktrees from scratch.
pub fn build_imported_run_cache(snapshot: &WorkflowSnapshot) -> ImportedRunCache {
    let mode = snapshot
        .meta
        .as_ref()
        .and_then(|m| m.mode.clone())
        .unwrap_or_else(|| {
            let has_wt = snapshot
                .stages
                .iter()
                .flat_map(|s| &s.nodes)
                .any(|n| n.worktree_path.is_some());
            if has_wt {
                "worktree_write".into()
            } else {
                "read_only".into()
            }
        });

    let mut workers = Vec::new();
    if let Some(first_stage) = snapshot.stages.first() {
        for (index, node) in first_stage
            .nodes
            .iter()
            .filter(|n| !n.id.starts_with("reviewer-"))
            .enumerate()
        {
            let completed = node.status == Status::Completed;
            let excerpt: String = node.detail.chars().take(280).collect();
            workers.push(ImportedWorkerCheckpoint {
                index,
                node_id: node.id.clone(),
                label: node.label.clone(),
                status: node.status,
                worker_id: node.worker_id.clone(),
                worktree_path: node.worktree_path.clone(),
                branch_name: node.branch_name.clone(),
                completed,
                summary_excerpt: excerpt,
            });
        }
    }
    let completed_workers = workers.iter().filter(|w| w.completed).count();
    let pending_or_failed_workers = workers.len().saturating_sub(completed_workers);
    ImportedRunCache {
        source_run_id: snapshot.id.clone(),
        title: snapshot.title.clone(),
        mode,
        completed_workers,
        pending_or_failed_workers,
        workers,
    }
}

/// Builds a `delegate_agents` invocation spec (JSON arguments + user steering prompt)
pub fn build_amended_delegate_arguments(
    snapshot: &WorkflowSnapshot,
    amendment_note: Option<&str>,
) -> Value {
    let cache = build_imported_run_cache(snapshot);
    let note = amendment_note
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Continue from checkpoint, complete unfinished/failed slices, and verify.");
    let saved_specs = snapshot
        .meta
        .as_ref()
        .map(|m| m.task_specs.as_slice())
        .unwrap_or(&[]);

    let tasks: Vec<Value> = cache
        .workers
        .iter()
        .map(|w| {
            let orig = saved_specs.get(w.index);
            let prompt = if w.completed {
                format!(
                    "Checkpoint already completed in `{}`. Verify compatibility with amendment and report concise summary:\n{note}",
                    cache.source_run_id
                )
            } else {
                match orig {
                    Some(spec) => format!("{}\n\n[Amended Checkpoint Instruction]:\n{note}", spec.prompt),
                    None => format!(
                        "Resume worker `{}` from workflow `{}` and complete remaining task:\n{note}",
                        w.label, cache.source_run_id
                    ),
                }
            };
            let mut item = json!({
                "label": w.label,
                "prompt": prompt,
                "model_tier": orig.map(|s| s.model_tier.as_str()).unwrap_or("inherit"),
            });
            if let Some(obj) = item.as_object_mut() {
                if let Some(wid) = &w.worker_id {
                    obj.insert("resume_worker_id".into(), Value::String(wid.clone()));
                }
                if let Some(prof) = orig.and_then(|s| s.profile.as_ref()) {
                    obj.insert("profile".into(), Value::String(prof.clone()));
                }
                if let Some(vcmd) = orig.and_then(|s| s.verify_cmd.as_ref()) {
                    obj.insert("verify_cmd".into(), Value::String(vcmd.clone()));
                }
            }
            item
        })
        .collect();

    json!({
        "title": format!("{} (续跑)", cache.title),
        "mode": cache.mode,
        "resumed_from": cache.source_run_id,
        "tasks": tasks,
    })
}

/// Self-contained offline replay fixture encoding journal events, tool traces,
/// and deterministic assertions for regression verification.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkflowReplayFixture {
    pub schema_version: u32,
    pub fixture_id: String,
    pub created_at_ms: u64,
    pub source_run_id: String,
    pub title: String,
    pub events: Vec<WorkflowJournalEvent>,
    pub tool_traces: Vec<WorkflowToolTrace>,
    pub expected_final_status: Status,
    pub expected_settled_nodes: usize,
    pub expected_artifact_count: usize,
    pub expected_delivery_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowReplayReport {
    pub ok: bool,
    pub fixture_id: String,
    pub source_run_id: String,
    pub replayed_events: usize,
    pub replayed_tool_traces: usize,
    pub final_status: Status,
    pub settled_nodes: usize,
    pub artifact_count: usize,
    pub delivery_sha256: String,
    pub mismatches: Vec<String>,
}

pub fn export_workflow_replay_fixture(
    events: &[WorkflowJournalEvent],
) -> Result<WorkflowReplayFixture> {
    let (snapshot, traces) = reduce_workflow_journal(events)
        .context("Cannot export replay fixture from empty or headerless workflow journal")?;
    let settled_nodes = snapshot
        .stages
        .iter()
        .flat_map(|s| &s.nodes)
        .filter(|n| {
            matches!(
                n.status,
                Status::Completed | Status::Failed | Status::Interrupted
            )
        })
        .count();
    let delivery_hash = sha256_hex(snapshot.delivery.as_bytes());
    Ok(WorkflowReplayFixture {
        schema_version: 1,
        fixture_id: format!("replay-{}", snapshot.id),
        created_at_ms: now_epoch_ms(),
        source_run_id: snapshot.id.clone(),
        title: snapshot.title.clone(),
        events: events.to_vec(),
        tool_traces: traces,
        expected_final_status: snapshot.status,
        expected_settled_nodes: settled_nodes,
        expected_artifact_count: snapshot.artifacts().len(),
        expected_delivery_sha256: delivery_hash,
    })
}

/// Exports a replay fixture from either the persisted journal on disk or, if
/// the snapshot came from an external/visual session without a local JSONL file,
/// synthesizes canonical journal events directly from `snapshot`.
pub fn export_snapshot_replay_fixture(
    snapshot: &WorkflowSnapshot,
    journals_dir: Option<&Path>,
) -> WorkflowReplayFixture {
    let dir = journals_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(default_workflow_journals_dir);
    let journal_key = snapshot
        .meta
        .as_ref()
        .and_then(|m| m.journal_id.as_deref())
        .unwrap_or(&snapshot.id);
    if let Ok(events) = load_workflow_journal_in_dir(&dir, journal_key) {
        if let Ok(fixture) = export_workflow_replay_fixture(&events) {
            return fixture;
        }
    }

    // Synthesize deterministic event sequence from snapshot
    let now = now_epoch_ms();
    let mut seq = 1u64;
    let mut events = vec![WorkflowJournalEvent {
        seq,
        timestamp_ms: now,
        run_id: snapshot.id.clone(),
        payload: WorkflowJournalPayload::RunCreated {
            parent_message_id: snapshot.parent_message_id.clone(),
            title: snapshot.title.clone(),
            model: snapshot.model.clone(),
            mode: snapshot.meta.as_ref().and_then(|m| m.mode.clone()),
            resumed_from: snapshot.resumed_from().map(str::to_string),
            stages: snapshot.stages.clone(),
            waiting_on: snapshot
                .meta
                .as_ref()
                .map(|m| m.waiting_on.clone())
                .unwrap_or_default(),
            task_specs: snapshot
                .meta
                .as_ref()
                .map(|m| m.task_specs.clone())
                .unwrap_or_default(),
        },
    }];
    for art in snapshot.artifacts() {
        seq += 1;
        events.push(WorkflowJournalEvent {
            seq,
            timestamp_ms: now,
            run_id: snapshot.id.clone(),
            payload: WorkflowJournalPayload::ArtifactPublished {
                artifact: art.clone(),
            },
        });
    }
    if !snapshot.changes.is_empty() {
        seq += 1;
        events.push(WorkflowJournalEvent {
            seq,
            timestamp_ms: now,
            run_id: snapshot.id.clone(),
            payload: WorkflowJournalPayload::ChangesRecorded {
                changes: snapshot.changes.clone(),
            },
        });
    }
    seq += 1;
    events.push(WorkflowJournalEvent {
        seq,
        timestamp_ms: now,
        run_id: snapshot.id.clone(),
        payload: WorkflowJournalPayload::RunSettled {
            status: snapshot.status,
            delivery: snapshot.delivery.clone(),
        },
    });
    export_workflow_replay_fixture(&events).expect("synthesized journal has RunCreated")
}

pub fn verify_workflow_replay_fixture(
    fixture: &WorkflowReplayFixture,
) -> Result<WorkflowReplayReport> {
    if fixture.schema_version != 1 {
        bail!(
            "Unsupported WorkflowReplayFixture schema_version {} (expected 1)",
            fixture.schema_version
        );
    }
    let (replayed, traces) = reduce_workflow_journal(&fixture.events)
        .context("Replay fixture contains no RunCreated event")?;
    let settled_nodes = replayed
        .stages
        .iter()
        .flat_map(|s| &s.nodes)
        .filter(|n| {
            matches!(
                n.status,
                Status::Completed | Status::Failed | Status::Interrupted
            )
        })
        .count();
    let artifact_count = replayed.artifacts().len();
    let delivery_sha256 = sha256_hex(replayed.delivery.as_bytes());

    let mut mismatches = Vec::new();
    if replayed.status != fixture.expected_final_status {
        mismatches.push(format!(
            "final status mismatch: expected {:?}, got {:?}",
            fixture.expected_final_status, replayed.status
        ));
    }
    if settled_nodes != fixture.expected_settled_nodes {
        mismatches.push(format!(
            "settled node count mismatch: expected {}, got {}",
            fixture.expected_settled_nodes, settled_nodes
        ));
    }
    if artifact_count != fixture.expected_artifact_count {
        mismatches.push(format!(
            "artifact count mismatch: expected {}, got {}",
            fixture.expected_artifact_count, artifact_count
        ));
    }
    if delivery_sha256 != fixture.expected_delivery_sha256 {
        mismatches.push(format!(
            "delivery sha256 mismatch: expected {}, got {}",
            fixture.expected_delivery_sha256, delivery_sha256
        ));
    }
    if traces.len() != fixture.tool_traces.len() {
        mismatches.push(format!(
            "tool trace count mismatch: expected {}, got {}",
            fixture.tool_traces.len(),
            traces.len()
        ));
    }

    Ok(WorkflowReplayReport {
        ok: mismatches.is_empty(),
        fixture_id: fixture.fixture_id.clone(),
        source_run_id: fixture.source_run_id.clone(),
        replayed_events: fixture.events.len(),
        replayed_tool_traces: traces.len(),
        final_status: replayed.status,
        settled_nodes,
        artifact_count,
        delivery_sha256,
        mismatches,
    })
}

pub fn save_replay_fixture_to_workspace(
    workspace_dir: &Path,
    fixture: &WorkflowReplayFixture,
) -> Result<PathBuf> {
    let clean = sanitize_run_id(&fixture.source_run_id).unwrap_or_else(|| "workflow".into());
    let fixtures_dir = workspace_dir.join(".codex").join("fixtures");
    std::fs::create_dir_all(&fixtures_dir)?;
    let path = fixtures_dir.join(format!("{clean}.replay.json"));
    let encoded = serde_json::to_string_pretty(fixture)?;
    std::fs::write(&path, encoded)?;
    Ok(path)
}

pub fn builtin_saved_workflows() -> Vec<SavedWorkflowSpec> {
    vec![
        SavedWorkflowSpec {
            id: "parallel-review-audit".into(),
            title: "并行代码审查与回归审计".into(),
            description: "双路只读审查逻辑缺陷、边界条件与安全隐患，适合合入前体检".into(),
            mode: "read_only".into(),
            review_enabled: true,
            tasks: vec![
                SavedWorkflowTaskSpec {
                    label: "正确性与回归审查".into(),
                    prompt: "检查当前变更中的状态机边界、错误处理、并发竞争与潜在回归风险，给出具体文件与行号证据。".into(),
                    profile: None,
                    model_tier: "strong".into(),
                    verify_cmd: None,
                    resume_worker_id: None,
                    stage_index: None,
                    stage_label: None,
                    workspace_root: None,
                },
                SavedWorkflowTaskSpec {
                    label: "架构边界与安全审计".into(),
                    prompt: "检查是否存在跨层依赖违例、命令注入、路径穿越或硬编码凭据泄露风险。".into(),
                    profile: None,
                    model_tier: "fast".into(),
                    verify_cmd: None,
                    resume_worker_id: None,
                    stage_index: None,
                    stage_label: None,
                    workspace_root: None,
                },
            ],
        },
        SavedWorkflowSpec {
            id: "worktree-swarm-verify".into(),
            title: "Worktree 并行实现 + 独立复核".into(),
            description: "隔离 Git Worktree 并行编码并自动执行验证测试，完成后触发独立 Reviewer 复核".into(),
            mode: "worktree_write".into(),
            review_enabled: true,
            tasks: vec![
                SavedWorkflowTaskSpec {
                    label: "核心逻辑实现与单测".into(),
                    prompt: "在独立 Worktree 中完成核心模块改动并补充对应单元测试。".into(),
                    profile: None,
                    model_tier: "strong".into(),
                    verify_cmd: Some("cargo test --offline".into()),
                    resume_worker_id: None,
                    stage_index: None,
                    stage_label: None,
                    workspace_root: None,
                },
                SavedWorkflowTaskSpec {
                    label: "调用方适配与静态检查".into(),
                    prompt: "在独立 Worktree 中完成上层适配并通过 Clippy 检查。".into(),
                    profile: None,
                    model_tier: "inherit".into(),
                    verify_cmd: Some("cargo check --offline".into()),
                    resume_worker_id: None,
                    stage_index: None,
                    stage_label: None,
                    workspace_root: None,
                },
            ],
        },
        SavedWorkflowSpec {
            id: "root-cause-triage".into(),
            title: "多假设故障根因并行排查".into(),
            description: "同时从调用链日志、最近提交变更与配置契约三个维度定位疑难故障".into(),
            mode: "read_only".into(),
            review_enabled: false,
            tasks: vec![
                SavedWorkflowTaskSpec {
                    label: "代码调用链追踪".into(),
                    prompt: "追踪故障症状对应的完整调用路径与状态变更点，定位触发条件。".into(),
                    profile: None,
                    model_tier: "strong".into(),
                    verify_cmd: None,
                    resume_worker_id: None,
                    stage_index: None,
                    stage_label: None,
                    workspace_root: None,
                },
                SavedWorkflowTaskSpec {
                    label: "近期变更与配置比对".into(),
                    prompt: "排查近期相关文件改动、环境配置与字段契约不一致之处。".into(),
                    profile: None,
                    model_tier: "fast".into(),
                    verify_cmd: None,
                    resume_worker_id: None,
                    stage_index: None,
                    stage_label: None,
                    workspace_root: None,
                },
            ],
        },
    ]
}

fn load_saved_workflows_from_dir(dir: &Path) -> Vec<SavedWorkflowSpec> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut specs = Vec::new();
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(spec) = serde_json::from_str::<SavedWorkflowSpec>(&raw) {
                specs.push(spec);
            }
        }
    }
    specs.sort_by(|a, b| a.id.cmp(&b.id));
    specs
}

pub fn list_saved_workflows(workspace_dir: Option<&Path>) -> Vec<SavedWorkflowSpec> {
    let mut merged: Vec<SavedWorkflowSpec> = Vec::new();
    if let Some(ws) = workspace_dir {
        for item in load_saved_workflows_from_dir(&ws.join(".codex").join("workflows")) {
            if !merged.iter().any(|existing| existing.id == item.id) {
                merged.push(item);
            }
        }
    }
    for item in load_saved_workflows_from_dir(&default_saved_workflows_dir()) {
        if !merged.iter().any(|existing| existing.id == item.id) {
            merged.push(item);
        }
    }
    for builtin in builtin_saved_workflows() {
        if !merged.iter().any(|existing| existing.id == builtin.id) {
            merged.push(builtin);
        }
    }
    merged
}

pub fn save_workflow_spec_to_dir(dir: &Path, spec: &SavedWorkflowSpec) -> Result<PathBuf> {
    let clean = sanitize_run_id(&spec.id).unwrap_or_else(|| "custom-workflow".into());
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{clean}.json"));
    std::fs::write(&path, serde_json::to_string_pretty(spec)?)?;
    Ok(path)
}

pub fn snapshot_to_saved_workflow(snapshot: &WorkflowSnapshot) -> SavedWorkflowSpec {
    let mode = snapshot
        .meta
        .as_ref()
        .and_then(|m| m.mode.clone())
        .unwrap_or_else(|| "read_only".into());
    let review_enabled = snapshot
        .stages
        .iter()
        .flat_map(|s| &s.nodes)
        .any(|n| n.id.starts_with("reviewer-"));
    let tasks = snapshot
        .meta
        .as_ref()
        .filter(|m| !m.task_specs.is_empty())
        .map(|m| m.task_specs.clone())
        .unwrap_or_else(|| {
            snapshot
                .stages
                .first()
                .map(|s| {
                    s.nodes
                        .iter()
                        .filter(|n| !n.id.starts_with("reviewer-"))
                        .map(|n| SavedWorkflowTaskSpec {
                            label: n.label.clone(),
                            prompt: format!("Execute specialist slice `{}`", n.label),
                            profile: None,
                            model_tier: "inherit".into(),
                            verify_cmd: None,
                            resume_worker_id: None,
                            stage_index: None,
                            stage_label: None,
                            workspace_root: None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        });
    SavedWorkflowSpec {
        id: format!("saved-{}", snapshot.id),
        title: snapshot.title.clone(),
        description: format!(
            "Saved from workflow {} ({} tasks, mode={mode})",
            snapshot.id,
            tasks.len()
        ),
        mode,
        review_enabled,
        tasks,
    }
}

/// Synthesizes typed `WorkflowArtifact` entries for a settled or running `WorkflowSnapshot`.
pub fn build_workflow_artifacts_for_snapshot(
    snapshot: &WorkflowSnapshot,
    full_report: &str,
) -> Vec<WorkflowArtifact> {
    let mut artifacts = Vec::new();
    if !full_report.trim().is_empty() {
        let lines = full_report.lines().count();
        artifacts.push(WorkflowArtifact {
            id: format!("{}-report", snapshot.id),
            kind: WorkflowArtifactKind::Markdown,
            title: format!("{} · 汇总报告", snapshot.title),
            summary: format!("{lines} 行 Markdown 综合报告"),
            path: None,
            content: Some(full_report.to_string()),
            producer_node_id: None,
        });
    }

    for stage in &snapshot.stages {
        for node in &stage.nodes {
            if let Some(ref test_sum) = node.test_summary.as_ref().filter(|s| !s.trim().is_empty())
            {
                let first_line = test_sum.lines().next().unwrap_or("Test output");
                artifacts.push(WorkflowArtifact {
                    id: format!("{}-{}-test", snapshot.id, node.id),
                    kind: WorkflowArtifactKind::TestReport,
                    title: format!("{} · 验证报告", node.label),
                    summary: first_line.chars().take(72).collect(),
                    path: node.worktree_path.clone(),
                    content: Some(test_sum.to_string()),
                    producer_node_id: Some(node.id.clone()),
                });
            }
        }
    }

    if !snapshot.changes.is_empty() {
        let (added, removed, binary) = snapshot.change_totals();
        let manifest = snapshot
            .changes
            .iter()
            .map(|c| match (c.added, c.removed) {
                (Some(a), Some(r)) => format!("{} (+{a} -{r})", c.path),
                _ => format!("{} (binary)", c.path),
            })
            .collect::<Vec<_>>()
            .join("\n");
        artifacts.push(WorkflowArtifact {
            id: format!("{}-changes", snapshot.id),
            kind: WorkflowArtifactKind::File,
            title: format!("变更清单 ({} 个文件)", snapshot.changes.len()),
            summary: if binary > 0 {
                format!("+{added} -{removed} · {binary} 个二进制文件")
            } else {
                format!("+{added} -{removed}")
            },
            path: snapshot.changes.first().map(|c| c.path.clone()),
            content: Some(manifest),
            producer_node_id: None,
        });
    }

    let total_nodes: usize = snapshot.stages.iter().map(|s| s.nodes.len()).sum();
    let completed_nodes: usize = snapshot
        .stages
        .iter()
        .flat_map(|s| &s.nodes)
        .filter(|n| n.status == Status::Completed)
        .count();
    let failed_nodes: usize = snapshot
        .stages
        .iter()
        .flat_map(|s| &s.nodes)
        .filter(|n| n.status == Status::Failed)
        .count();
    let metrics_json = serde_json::to_string_pretty(&json!({
        "workflow_id": snapshot.id,
        "status": snapshot.status,
        "model": snapshot.model,
        "resumed_from": snapshot.resumed_from(),
        "total_nodes": total_nodes,
        "completed_nodes": completed_nodes,
        "failed_nodes": failed_nodes,
        "changed_files": snapshot.changes.len(),
    }))
    .unwrap_or_default();
    artifacts.push(WorkflowArtifact {
        id: format!("{}-metrics", snapshot.id),
        kind: WorkflowArtifactKind::Metrics,
        title: "运行指标快照".into(),
        summary: format!(
            "节点 {completed_nodes}/{total_nodes} 完成 · 失败 {failed_nodes} · 变更 {} 处",
            snapshot.changes.len()
        ),
        path: None,
        content: Some(metrics_json),
        producer_node_id: None,
    });

    artifacts
}

/// Scans persisted `*.jsonl` workflow journals in `dir` and self-heals any abandoned
/// `Running` or `Waiting` workflows older than `stale_grace` (e.g. after an unexpected
/// host exit) by appending an idempotent `RunSettled(Interrupted)` event and returning
/// the recovered `WorkflowSnapshot`s ready for 1-click `Amend & Resume`.
pub fn reconcile_crashed_workflow_journals_in_dir(
    dir: &Path,
    stale_grace: std::time::Duration,
) -> Vec<WorkflowSnapshot> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let now = std::time::SystemTime::now();
    let mut recovered = Vec::new();
    for entry in entries.flatten().take(128) {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        if !stale_grace.is_zero() {
            if let Ok(meta) = std::fs::metadata(&path) {
                if let Ok(modified) = meta.modified() {
                    if now.duration_since(modified).unwrap_or_default() < stale_grace {
                        continue;
                    }
                }
            }
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(events) = load_workflow_journal_in_dir(dir, stem) else {
            continue;
        };
        let already_settled = events
            .iter()
            .any(|e| matches!(e.payload, WorkflowJournalPayload::RunSettled { .. }));
        if already_settled {
            continue;
        }
        let Some((mut snap, _)) = reduce_workflow_journal(&events) else {
            continue;
        };
        if !matches!(snap.status, Status::Running | Status::Waiting) {
            continue;
        }
        snap.interrupt();
        if snap.delivery.trim().is_empty() {
            snap.delivery =
                "Recovered interrupted workflow after host restart; ready to Amend & Resume."
                    .into();
        }
        let next_seq = events.last().map(|e| e.seq + 1).unwrap_or(1);
        let settle_ev = WorkflowJournalEvent {
            seq: next_seq,
            timestamp_ms: now_epoch_ms(),
            run_id: snap.id.clone(),
            payload: WorkflowJournalPayload::RunSettled {
                status: Status::Interrupted,
                delivery: snap.delivery.clone(),
            },
        };
        if let Ok(line) = serde_json::to_string(&settle_ev) {
            if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(&path) {
                let _ = writeln!(file, "{line}");
                let _ = file.flush();
            }
        }
        snap.revision = next_seq;
        recovered.push(snap);
    }
    recovered
}

pub fn reconcile_crashed_workflow_journals() -> Vec<WorkflowSnapshot> {
    reconcile_crashed_workflow_journals_in_dir(
        &default_workflow_journals_dir(),
        std::time::Duration::from_secs(5),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::workflow::NodeKind;

    #[test]
    fn journal_append_reduce_and_replay_fixture_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut journal = WorkflowRunJournal::open_in_dir(dir.path(), "workflow-test-1").unwrap();

        let initial_node = Node {
            id: "agent-0".into(),
            label: "Security Slice".into(),
            kind: NodeKind::Agent,
            avatar_index: Some(0),
            status: Status::Running,
            detail: String::new(),
            worktree_path: Some("/tmp/wt-0".into()),
            branch_name: Some("swarm-w0".into()),
            diff_stat: None,
            patch_preview: None,
            test_summary: None,
            model_id: Some("gpt-5.4".into()),
            worker_id: Some("workflow-test-1-w0".into()),
        };
        let review_waiting = Node {
            id: "reviewer-0".into(),
            label: "Review".into(),
            kind: NodeKind::Agent,
            avatar_index: Some(1),
            status: Status::Waiting,
            detail: String::new(),
            worktree_path: None,
            branch_name: None,
            diff_stat: None,
            patch_preview: None,
            test_summary: None,
            model_id: Some("gpt-5.4".into()),
            worker_id: None,
        };
        let mut waiting_on = BTreeMap::new();
        waiting_on.insert("reviewer-0".to_string(), vec!["Security Slice".to_string()]);

        journal
            .append(WorkflowJournalPayload::RunCreated {
                parent_message_id: "msg-u1".into(),
                title: "Audit & Fix".into(),
                model: "gpt-5.4".into(),
                mode: Some("worktree_write".into()),
                resumed_from: None,
                stages: vec![Stage {
                    id: "analysis".into(),
                    label: "Parallel worktree swarm".into(),
                    status: Status::Running,
                    progress: Some(StageProgress {
                        settled: 0,
                        observed: 1,
                    }),
                    nodes: vec![initial_node.clone(), review_waiting],
                }],
                waiting_on,
                task_specs: vec![SavedWorkflowTaskSpec {
                    label: "Security Slice".into(),
                    prompt: "Audit MCP strict parser".into(),
                    profile: None,
                    model_tier: "strong".into(),
                    verify_cmd: Some("cargo test -p cnx-mcp".into()),
                    resume_worker_id: None,
                    stage_index: None,
                    stage_label: None,
                    workspace_root: None,
                }],
            })
            .unwrap();

        journal
            .append(WorkflowJournalPayload::ToolCallRecorded {
                trace: WorkflowToolTrace {
                    stage_id: "analysis".into(),
                    node_id: "agent-0".into(),
                    call_id: "tc-1".into(),
                    tool_name: "grep".into(),
                    arguments: json!({"pattern": "McpServerConfig"}),
                    output_preview: "protocol.rs:42".into(),
                    is_error: false,
                    duration_ms: 14,
                },
            })
            .unwrap();

        let mut settled_node = initial_node;
        settled_node.status = Status::Completed;
        settled_node.detail = "Implemented strict validation.".into();
        settled_node.test_summary = Some("PASS: 12 passed; 0 failed".into());
        journal
            .append(WorkflowJournalPayload::NodeUpdated {
                stage_id: "analysis".into(),
                node: Box::new(settled_node),
            })
            .unwrap();

        journal
            .append(WorkflowJournalPayload::ChangesRecorded {
                changes: vec![FileChange {
                    path: "crates/cnx-mcp/src/discovery.rs".into(),
                    added: Some(48),
                    removed: Some(6),
                }],
            })
            .unwrap();

        journal
            .append(WorkflowJournalPayload::ArtifactPublished {
                artifact: WorkflowArtifact {
                    id: "art-1".into(),
                    kind: WorkflowArtifactKind::TestReport,
                    title: "cnx-mcp test report".into(),
                    summary: "PASS: 12 passed".into(),
                    path: Some("crates/cnx-mcp".into()),
                    content: Some("PASS: 12 passed; 0 failed".into()),
                    producer_node_id: Some("agent-0".into()),
                },
            })
            .unwrap();

        journal
            .append(WorkflowJournalPayload::RunSettled {
                status: Status::Completed,
                delivery: "## Security Slice\nImplemented strict validation.".into(),
            })
            .unwrap();

        let loaded = load_workflow_journal_in_dir(dir.path(), "workflow-test-1").unwrap();
        assert_eq!(loaded.len(), 6);

        let (reduced, traces) = reduce_workflow_journal(&loaded).unwrap();
        assert_eq!(reduced.status, Status::Completed);
        assert_eq!(traces.len(), 1);
        assert_eq!(reduced.artifacts().len(), 1);
        assert_eq!(
            reduced.waiting_dependencies_for("reviewer-0"),
            vec!["Security Slice".to_string()]
        );

        // Verify ImportedRunCache & Amend payload
        let cache = build_imported_run_cache(&reduced);
        assert_eq!(cache.completed_workers, 1);
        assert_eq!(cache.pending_or_failed_workers, 0);
        let amended = build_amended_delegate_arguments(&reduced, Some("Also check JSON discovery"));
        assert_eq!(amended["resumed_from"], "workflow-test-1");
        assert_eq!(
            amended["tasks"][0]["resume_worker_id"],
            "workflow-test-1-w0"
        );

        // Export & verify deterministic replay fixture
        let fixture = export_workflow_replay_fixture(&loaded).unwrap();
        let report = verify_workflow_replay_fixture(&fixture).unwrap();
        assert!(report.ok, "replay mismatches: {:?}", report.mismatches);
        assert_eq!(report.replayed_tool_traces, 1);
        assert_eq!(report.artifact_count, 1);

        // Tamper with expected digest -> replay verifier catches regression
        let mut tampered = fixture.clone();
        tampered.expected_delivery_sha256 = "0".repeat(64);
        let tampered_report = verify_workflow_replay_fixture(&tampered).unwrap();
        assert!(!tampered_report.ok);
        assert!(!tampered_report.mismatches.is_empty());
    }
    #[test]
    fn reconcile_crashed_workflow_journals_marks_unfinished_runs_interrupted_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let mut journal = WorkflowRunJournal::open_in_dir(dir.path(), "wf-crashed-1").unwrap();
        journal.append(WorkflowJournalPayload::RunCreated {
            parent_message_id: "msg-u1".into(),
            title: "Crashed swarm".into(),
            model: "test-model".into(),
            mode: Some("worktree_write".into()),
            resumed_from: None,
            stages: vec![Stage {
                id: "analysis".into(),
                label: "Swarm".into(),
                status: Status::Running,
                progress: Some(StageProgress {
                    settled: 0,
                    observed: 1,
                }),
                nodes: vec![Node {
                    id: "agent-0".into(),
                    label: "Slice A".into(),
                    kind: cnx_protocol::workflow::NodeKind::Agent,
                    avatar_index: Some(0),
                    status: Status::Running,
                    detail: "working...".into(),
                    worktree_path: Some("/tmp/wt-0".into()),
                    branch_name: Some("swarm-0".into()),
                    diff_stat: None,
                    patch_preview: None,
                    test_summary: None,
                    model_id: None,
                    worker_id: Some("wf-crashed-1-w0".into()),
                }],
            }],
            waiting_on: BTreeMap::new(),
            task_specs: Vec::new(),
        });

        let first =
            reconcile_crashed_workflow_journals_in_dir(dir.path(), std::time::Duration::ZERO);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].status, Status::Interrupted);
        assert_eq!(first[0].stages[0].nodes[0].status, Status::Interrupted);

        // Second pass must be a no-op because RunSettled is now persisted.
        let second =
            reconcile_crashed_workflow_journals_in_dir(dir.path(), std::time::Duration::ZERO);
        assert!(second.is_empty());
    }

    #[test]
    fn buffered_journal_handles_high_frequency_appends_without_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let mut journal = WorkflowRunJournal::open_in_dir(dir.path(), "wf-burst-500").unwrap();
        journal
            .append(WorkflowJournalPayload::RunCreated {
                parent_message_id: "u1".into(),
                title: "Burst".into(),
                model: "m".into(),
                mode: Some("read_only".into()),
                resumed_from: None,
                stages: Vec::new(),
                waiting_on: BTreeMap::new(),
                task_specs: Vec::new(),
            })
            .unwrap();
        let mut cloned_handle = journal.clone();
        for idx in 0..250u64 {
            journal
                .append(WorkflowJournalPayload::ToolCallRecorded {
                    trace: WorkflowToolTrace {
                        stage_id: "s1".into(),
                        node_id: "agent-0".into(),
                        call_id: format!("c-{idx}"),
                        tool_name: "read_file".into(),
                        arguments: Value::Null,
                        output_preview: "ok".into(),
                        is_error: false,
                        duration_ms: 1,
                    },
                })
                .unwrap();
            cloned_handle
                .append(WorkflowJournalPayload::ToolCallRecorded {
                    trace: WorkflowToolTrace {
                        stage_id: "s1".into(),
                        node_id: "agent-1".into(),
                        call_id: format!("d-{idx}"),
                        tool_name: "grep".into(),
                        arguments: Value::Null,
                        output_preview: "ok".into(),
                        is_error: false,
                        duration_ms: 1,
                    },
                })
                .unwrap();
        }
        journal
            .append(WorkflowJournalPayload::RunSettled {
                status: Status::Completed,
                delivery: "done".into(),
            })
            .unwrap();

        let loaded = load_workflow_journal_in_dir(dir.path(), "wf-burst-500").unwrap();
        assert_eq!(loaded.len(), 502);
        assert_eq!(loaded.first().map(|e| e.seq), Some(1));
        assert_eq!(loaded.last().map(|e| e.seq), Some(502));
    }
}
