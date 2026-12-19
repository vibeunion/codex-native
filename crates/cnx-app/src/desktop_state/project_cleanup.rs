use super::storage::{ProjectRegistryStore, SavedDesktopMeta};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkProjectCleanupOptions {
    pub remove_sessions: bool,
    pub remove_managed_worktrees: bool,
    pub remove_caches: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkProjectCleanupReport {
    pub removed_projects: usize,
    pub removed_sessions: usize,
    pub removed_worktrees: usize,
    pub removed_cache_entries: usize,
}

fn normalize_project_key(p: &Path) -> String {
    fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

fn path_belongs_to_any_target(candidate_raw: &str, targets: &HashSet<String>) -> bool {
    let trimmed = candidate_raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let norm = normalize_project_key(Path::new(trimmed));
    targets
        .iter()
        .any(|t| norm == *t || norm.starts_with(&format!("{t}/")))
}

/// Bulk-removes one or more registered projects from `projects.json` inside `state_root` and
/// optionally purges associated persisted sessions, managed Git worktrees, and workspace caches.
pub fn cleanup_projects_data_in_root(
    state_root: &Path,
    project_paths: &[PathBuf],
    options: BulkProjectCleanupOptions,
) -> anyhow::Result<BulkProjectCleanupReport> {
    let mut report = BulkProjectCleanupReport::default();
    let targets: HashSet<String> = project_paths
        .iter()
        .map(|p| normalize_project_key(p))
        .filter(|s| !s.is_empty())
        .collect();
    if targets.is_empty() {
        return Ok(report);
    }

    // 1. Prune matching entries from `projects.json`
    let reg_path = state_root.join("projects.json");
    if reg_path.is_file() {
        let store = ProjectRegistryStore::for_root(state_root.to_path_buf());
        if let Ok(mut reg) = store.load() {
            let before = reg.entries.len();
            reg.entries.retain(|entry| {
                let norm = normalize_project_key(&entry.path);
                !targets.contains(&norm)
            });
            report.removed_projects = before.saturating_sub(reg.entries.len());
            let _ = store.save(&reg);
        }
    }

    // 2. Optionally purge matching sessions across workspace state directories or root meta
    if options.remove_sessions {
        let mut meta_files = Vec::new();
        let root_meta = state_root.join("desktop-state.json");
        if root_meta.is_file() {
            meta_files.push(root_meta);
        }
        let ws_states_dir = state_root.join("workspaces");
        if let Ok(entries) = fs::read_dir(&ws_states_dir) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("desktop-state.json");
                if candidate.is_file() {
                    meta_files.push(candidate);
                }
            }
        }
        for meta_path in meta_files {
            let Ok(raw) = fs::read_to_string(&meta_path) else {
                continue;
            };
            let Ok(mut meta) = serde_json::from_str::<SavedDesktopMeta>(&raw) else {
                continue;
            };
            let parent_dir = meta_path.parent().unwrap_or(state_root);
            let sessions_dir = parent_dir.join("sessions");
            let mut doomed_ids = Vec::new();
            for (sid, summary) in &meta.session_summaries {
                if let Some(ref cwd) = summary.cwd {
                    if path_belongs_to_any_target(cwd, &targets) {
                        doomed_ids.push(sid.clone());
                    }
                }
            }
            if !doomed_ids.is_empty() {
                for sid in &doomed_ids {
                    meta.session_summaries.remove(sid);
                    if let Some(rel_file) = meta.session_files.remove(sid) {
                        let _ = fs::remove_file(parent_dir.join(rel_file));
                    }
                    let _ = fs::remove_file(sessions_dir.join(format!("{sid}.json")));
                    let _ = fs::remove_file(sessions_dir.join(format!("{sid}.jsonl")));
                    meta.task_states.remove(sid);
                    meta.drafts.remove(sid);
                    meta.draft_files.remove(sid);
                    meta.draft_images.remove(sid);
                    meta.draft_skills.remove(sid);
                    report.removed_sessions += 1;
                }
                if let Ok(updated) = serde_json::to_vec_pretty(&meta) {
                    let _ = fs::write(&meta_path, updated);
                }
            }
        }
    }

    // 3. Optionally prune secondary managed Git worktrees belonging to target repositories
    if options.remove_managed_worktrees {
        for proj in project_paths {
            if !proj.exists() {
                continue;
            }
            if let Ok(worktrees) = cnx_runtime::worktree::list_worktree_entries(proj) {
                for wt in worktrees.into_iter().filter(|w| !w.is_main) {
                    let branch_opt = (!wt.branch.is_empty()).then_some(wt.branch.as_str());
                    if cnx_runtime::worktree::remove_thread_worktree(
                        proj, &wt.path, branch_opt, true,
                    )
                    .is_ok()
                    {
                        report.removed_worktrees += 1;
                    }
                }
            }
        }
    }

    // 4. Optionally clean FTS / doc / index cache files under `state_root/caches` or `fts`
    if options.remove_caches {
        for sub in ["caches", "fts", "codebase_index"] {
            let dir = state_root.join(sub);
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() && fs::remove_file(&p).is_ok() {
                        report.removed_cache_entries += 1;
                    }
                }
            }
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::storage::{ProjectRegistry, SessionSummary};

    #[test]
    fn bulk_project_cleanup_purges_registry_sessions_and_caches() {
        let dir = tempfile::tempdir().unwrap();
        let proj_a = dir.path().join("repo-a");
        let proj_b = dir.path().join("repo-b");
        fs::create_dir_all(&proj_a).unwrap();
        fs::create_dir_all(&proj_b).unwrap();

        let reg_store = ProjectRegistryStore::for_root(dir.path().to_path_buf());
        let mut reg = ProjectRegistry::default();
        reg.upsert(proj_a.clone(), Some("Repo A".into()), None, 10);
        reg.upsert(proj_b.clone(), Some("Repo B".into()), None, 20);
        reg_store.save(&reg).unwrap();

        let mut meta = SavedDesktopMeta::default();
        meta.session_summaries.insert(
            "s-a".into(),
            SessionSummary {
                id: "s-a".into(),
                title: "Task A".into(),
                cwd: Some(proj_a.to_string_lossy().to_string()),
                ..Default::default()
            },
        );
        meta.session_summaries.insert(
            "s-b".into(),
            SessionSummary {
                id: "s-b".into(),
                title: "Task B".into(),
                cwd: Some(proj_b.to_string_lossy().to_string()),
                ..Default::default()
            },
        );
        fs::create_dir_all(dir.path().join("sessions")).unwrap();
        fs::write(dir.path().join("sessions/s-a.json"), b"{}").unwrap();
        fs::write(
            dir.path().join("desktop-state.json"),
            serde_json::to_vec(&meta).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("caches")).unwrap();
        fs::write(dir.path().join("caches/idx.bin"), b"123").unwrap();

        let report = cleanup_projects_data_in_root(
            dir.path(),
            std::slice::from_ref(&proj_a),
            BulkProjectCleanupOptions {
                remove_sessions: true,
                remove_managed_worktrees: false,
                remove_caches: true,
            },
        )
        .unwrap();
        assert_eq!(report.removed_projects, 1);
        assert_eq!(report.removed_sessions, 1);
        assert_eq!(report.removed_cache_entries, 1);
        assert!(!dir.path().join("sessions/s-a.json").exists());

        let after_reg = reg_store.load().unwrap();
        assert_eq!(after_reg.entries.len(), 1);
        assert_eq!(after_reg.entries[0].name.as_deref(), Some("Repo B"));
    }
}
