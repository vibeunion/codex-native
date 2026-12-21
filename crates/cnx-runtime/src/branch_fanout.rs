//! Batch task fan-out matrix and conversation branch tracking from a shared parent turn.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchStatus {
    #[default]
    Pending,
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationBranch {
    pub branch_id: String,
    pub parent_turn_index: usize,
    pub label: String,
    pub status: BranchStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanoutSummary {
    pub total: usize,
    pub pending: usize,
    pub running: usize,
    pub completed: usize,
    pub failed: usize,
}

/// Spawns deterministic parallel branch entries rooted at `parent_turn_index`.
pub fn spawn_fanout_branches(parent_turn_index: usize, labels: &[&str]) -> Vec<ConversationBranch> {
    labels
        .iter()
        .enumerate()
        .filter_map(|(idx, raw)| {
            let clean = raw.trim();
            if clean.is_empty() {
                None
            } else {
                Some(ConversationBranch {
                    branch_id: format!("br-t{parent_turn_index}-{}", idx + 1),
                    parent_turn_index,
                    label: clean.to_string(),
                    status: BranchStatus::Pending,
                })
            }
        })
        .collect()
}

/// Summarizes branch lifecycle counts for a parallel exploration matrix.
pub fn summarize_fanout(branches: &[ConversationBranch]) -> FanoutSummary {
    let mut sum = FanoutSummary {
        total: branches.len(),
        ..FanoutSummary::default()
    };
    for b in branches {
        match b.status {
            BranchStatus::Pending => sum.pending += 1,
            BranchStatus::Running => sum.running += 1,
            BranchStatus::Completed => sum.completed += 1,
            BranchStatus::Failed => sum.failed += 1,
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawns_and_summarizes_fanout_branches() {
        let mut branches = spawn_fanout_branches(4, &["Approach A", "Approach B", "  "]);
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].branch_id, "br-t4-1");
        assert_eq!(branches[1].parent_turn_index, 4);

        branches[0].status = BranchStatus::Completed;
        branches[1].status = BranchStatus::Running;
        let sum = summarize_fanout(&branches);
        assert_eq!(sum.total, 2);
        assert_eq!(sum.completed, 1);
        assert_eq!(sum.running, 1);
        assert_eq!(sum.pending, 0);
        assert_eq!(sum.failed, 0);
    }
}
