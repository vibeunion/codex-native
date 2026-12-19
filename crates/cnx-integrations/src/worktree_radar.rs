//! Parallel worktree conflict radar for detecting overlapping file edits and dev-server ports.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeSnapshot {
    pub worktree_id: String,
    pub branch: String,
    pub modified_files: Vec<String>,
    pub active_ports: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileConflictEntry {
    pub rel_path: String,
    pub worktree_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortConflictEntry {
    pub port: u16,
    pub worktree_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeConflictReport {
    pub file_conflicts: Vec<FileConflictEntry>,
    pub port_conflicts: Vec<PortConflictEntry>,
}

impl WorktreeConflictReport {
    pub fn has_conflicts(&self) -> bool {
        !self.file_conflicts.is_empty() || !self.port_conflicts.is_empty()
    }

    pub fn total_conflicts(&self) -> usize {
        self.file_conflicts.len() + self.port_conflicts.len()
    }
}

/// Scans active worktree snapshots and reports files or ports touched by two or more branches.
pub fn detect_worktree_conflicts(snapshots: &[WorktreeSnapshot]) -> WorktreeConflictReport {
    let mut file_owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut port_owners: BTreeMap<u16, BTreeSet<String>> = BTreeMap::new();

    for snap in snapshots {
        for raw in &snap.modified_files {
            let norm = raw.trim().replace('\\', "/");
            if !norm.is_empty() {
                file_owners
                    .entry(norm)
                    .or_default()
                    .insert(snap.worktree_id.clone());
            }
        }
        for &port in &snap.active_ports {
            if port > 0 {
                port_owners
                    .entry(port)
                    .or_default()
                    .insert(snap.worktree_id.clone());
            }
        }
    }

    let file_conflicts = file_owners
        .into_iter()
        .filter(|(_, owners)| owners.len() >= 2)
        .map(|(rel_path, owners)| FileConflictEntry {
            rel_path,
            worktree_ids: owners.into_iter().collect(),
        })
        .collect();

    let port_conflicts = port_owners
        .into_iter()
        .filter(|(_, owners)| owners.len() >= 2)
        .map(|(port, owners)| PortConflictEntry {
            port,
            worktree_ids: owners.into_iter().collect(),
        })
        .collect();

    WorktreeConflictReport {
        file_conflicts,
        port_conflicts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_overlapping_files_and_ports() {
        let snaps = vec![
            WorktreeSnapshot {
                worktree_id: "wt-auth".into(),
                branch: "feat/auth".into(),
                modified_files: vec!["src/auth.rs".into(), "src/router.rs".into()],
                active_ports: vec![3000, 8080],
            },
            WorktreeSnapshot {
                worktree_id: "wt-rate".into(),
                branch: "feat/rate-limit".into(),
                modified_files: vec!["src\\router.rs".into(), "src/limit.rs".into()],
                active_ports: vec![8080, 9090],
            },
        ];
        let report = detect_worktree_conflicts(&snaps);
        assert!(report.has_conflicts());
        assert_eq!(report.total_conflicts(), 2);
        assert_eq!(report.file_conflicts[0].rel_path, "src/router.rs");
        assert_eq!(
            report.file_conflicts[0].worktree_ids,
            vec!["wt-auth".to_string(), "wt-rate".to_string()]
        );
        assert_eq!(report.port_conflicts[0].port, 8080);
    }

    #[test]
    fn returns_empty_report_for_disjoint_worktrees() {
        let snaps = vec![
            WorktreeSnapshot {
                worktree_id: "wt-a".into(),
                branch: "a".into(),
                modified_files: vec!["a.rs".into()],
                active_ports: vec![3001],
            },
            WorktreeSnapshot {
                worktree_id: "wt-b".into(),
                branch: "b".into(),
                modified_files: vec!["b.rs".into()],
                active_ports: vec![3002],
            },
        ];
        let report = detect_worktree_conflicts(&snaps);
        assert!(!report.has_conflicts());
        assert_eq!(report.total_conflicts(), 0);
    }
}
