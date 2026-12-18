//! UI-facing snapshots emitted by a workflow executor, never inferred from tool names.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Waiting,
    Running,
    Completed,
    Failed,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Agent,
    Script,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowArtifactKind {
    File,
    Markdown,
    Metrics,
    TestReport,
    ReplayFixture,
}

impl WorkflowArtifactKind {
    pub fn badge_label(self) -> &'static str {
        match self {
            Self::File => "FILE",
            Self::Markdown => "MD",
            Self::Metrics => "METRICS",
            Self::TestReport => "TEST",
            Self::ReplayFixture => "FIXTURE",
        }
    }

    pub fn inspector_kind(self) -> &'static str {
        match self {
            Self::File => "code",
            Self::Markdown => "markdown",
            Self::Metrics => "json",
            Self::TestReport => "markdown",
            Self::ReplayFixture => "replay_fixture",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowArtifact {
    pub id: String,
    pub kind: WorkflowArtifactKind,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producer_node_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWorkflowTaskSpec {
    pub label: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default = "default_inherit_tier")]
    pub model_tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_worker_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowConflictPair {
    pub left_node_id: String,
    pub right_node_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlapping_files: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowConflictMatrix {
    pub checked: bool,
    pub clean_atomic_apply: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicting_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<WorkflowConflictPair>,
}

fn default_inherit_tier() -> String {
    "inherit".to_string()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWorkflowSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_readonly_mode")]
    pub mode: String,
    #[serde(default)]
    pub review_enabled: bool,
    pub tasks: Vec<SavedWorkflowTaskSpec>,
}

fn default_readonly_mode() -> String {
    "read_only".to_string()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRunMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Maps waiting stage_id or node_id -> upstream dependency labels/IDs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub waiting_on: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<WorkflowArtifact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_specs: Vec<SavedWorkflowTaskSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_tier_override: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changes_undone: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changes_applied_all: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_matrix: Option<WorkflowConflictMatrix>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub label: String,
    pub kind: NodeKind,
    /// Stable executor-assigned avatar identity; absent in legacy snapshots.
    #[serde(default)]
    pub avatar_index: Option<i32>,
    pub status: Status,
    #[serde(default)]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_stat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stage {
    pub id: String,
    pub label: String,
    pub status: Status,
    pub nodes: Vec<Node>,
    /// Executor-observed executions, including failed settlements and repeated runs.
    /// Planned node rows alone cannot supply this counter.
    #[serde(default)]
    pub progress: Option<StageProgress>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct StageProgress {
    pub settled: u64,
    pub observed: u64,
}

impl Stage {
    pub fn visible_progress(&self) -> Option<StageProgress> {
        self.progress
            .filter(|p| p.observed > 0 && p.settled <= p.observed)
    }
}

/// Changes attributed by the executor to this workflow, not a workspace-wide Git scan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    /// None denotes a binary or otherwise uncounted change.
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkflowSnapshot {
    pub id: String,
    pub revision: u64,
    pub parent_message_id: String,
    pub title: String,
    pub model: String,
    pub status: Status,
    pub stages: Vec<Stage>,
    #[serde(default)]
    pub delivery: String,
    #[serde(default)]
    pub changes: Vec<FileChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<WorkflowRunMeta>,
}

impl WorkflowSnapshot {
    pub fn change_totals(&self) -> (u64, u64, usize) {
        self.changes.iter().fold(
            (0u64, 0u64, 0usize),
            |(added, removed, uncounted), file| match (file.added, file.removed) {
                (Some(a), Some(r)) => (
                    added.saturating_add(a),
                    removed.saturating_add(r),
                    uncounted,
                ),
                _ => (added, removed, uncounted + 1),
            },
        )
    }

    pub fn running_agents(&self) -> usize {
        self.stages
            .iter()
            .flat_map(|s| &s.nodes)
            .filter(|n| n.kind == NodeKind::Agent && n.status == Status::Running)
            .count()
    }

    pub fn artifacts(&self) -> &[WorkflowArtifact] {
        self.meta
            .as_ref()
            .map(|m| m.artifacts.as_slice())
            .unwrap_or(&[])
    }

    pub fn resumed_from(&self) -> Option<&str> {
        self.meta.as_ref().and_then(|m| m.resumed_from.as_deref())
    }

    /// Returns explicit or stage-derived upstream dependencies blocking `target_id`.
    pub fn waiting_dependencies_for(&self, target_id: &str) -> Vec<String> {
        if let Some(explicit) = self
            .meta
            .as_ref()
            .and_then(|m| m.waiting_on.get(target_id))
            .filter(|deps| !deps.is_empty())
        {
            return explicit.clone();
        }
        // Fallback: if a stage is Waiting, infer unfinished preceding stages/nodes.
        for (stage_idx, stage) in self.stages.iter().enumerate() {
            let matches_stage = stage.id == target_id;
            let matches_node = stage
                .nodes
                .iter()
                .any(|n| n.id == target_id && n.status == Status::Waiting);
            if ((matches_stage && stage.status == Status::Waiting) || matches_node) && stage_idx > 0
            {
                let blockers: Vec<String> = self.stages[..stage_idx]
                    .iter()
                    .filter(|prev| prev.status != Status::Completed)
                    .flat_map(|prev| {
                        let active_nodes: Vec<String> = prev
                            .nodes
                            .iter()
                            .filter(|n| n.status != Status::Completed)
                            .map(|n| n.label.clone())
                            .collect();
                        if active_nodes.is_empty() {
                            vec![prev.label.clone()]
                        } else {
                            active_nodes
                        }
                    })
                    .collect();
                if !blockers.is_empty() {
                    return blockers;
                }
            }
        }
        Vec::new()
    }

    pub fn interrupt(&mut self) {
        if self.status == Status::Running {
            self.status = Status::Interrupted;
        }
        for stage in &mut self.stages {
            if stage.status == Status::Running {
                stage.status = Status::Interrupted;
            }
            for node in &mut stage.nodes {
                if node.status == Status::Running {
                    node.status = Status::Interrupted;
                }
            }
        }
    }
}
