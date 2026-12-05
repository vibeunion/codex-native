use crate::desktop_state::{SavedDesktop, Store};
use pi_agent_core::{
    codex_import::{load_codex_batch, normalize_project_key, CodexDiscovery, CodexImportOptions},
    EngineKind, Session,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPolicy {
    SkipExisting,
    UpdateIfNewer,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct MergeStats {
    pub imported: usize,
    pub updated: usize,
    pub skipped: usize,
}

#[derive(Default, Clone, Debug)]
pub struct CodexImportSummary {
    pub projects_registered: usize,
    pub imported_sessions: usize,
    pub updated_sessions: usize,
    pub skipped_sessions: usize,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    pub imported_roots: Vec<PathBuf>,
}

pub struct BackgroundImportOutcome {
    pub summary: CodexImportSummary,
    pub current_workspace_sessions: Vec<Session>,
    pub registry_entries: Vec<(PathBuf, Option<String>, Option<String>)>,
}

pub fn merge_sessions_into_map(
    sessions: &mut HashMap<String, Session>,
    incoming: Vec<Session>,
    policy: ConflictPolicy,
) -> MergeStats {
    let mut stats = MergeStats::default();
    let mut key_by_codex_id: HashMap<String, String> = HashMap::new();
    for (key, existing) in sessions.iter() {
        if let Some(ref tid) = existing.codex_thread_id {
            key_by_codex_id.insert(tid.clone(), key.clone());
        }
        key_by_codex_id
            .entry(existing.id.clone())
            .or_insert_with(|| key.clone());
    }

    for mut session in incoming {
        if !session.engine.is_compiled() {
            session.set_engine(EngineKind::default());
        }
        crate::execution::reconcile_interrupted_tools(&mut session.messages);

        let match_key = session
            .codex_thread_id
            .as_ref()
            .and_then(|tid| key_by_codex_id.get(tid))
            .or_else(|| key_by_codex_id.get(&session.id))
            .cloned()
            .or_else(|| {
                sessions
                    .contains_key(&session.id)
                    .then(|| session.id.clone())
            });

        if let Some(existing_key) = match_key {
            match policy {
                ConflictPolicy::SkipExisting => {
                    stats.skipped += 1;
                }
                ConflictPolicy::UpdateIfNewer => {
                    let existing_updated_at = sessions
                        .get(&existing_key)
                        .map(|s| s.updated_at)
                        .unwrap_or(0);
                    if session.updated_at > existing_updated_at {
                        session.id = existing_key.clone();
                        sessions.insert(existing_key, session);
                        stats.updated += 1;
                    } else {
                        stats.skipped += 1;
                    }
                }
            }
            continue;
        }

        let new_key = session.id.clone();
        if let Some(ref tid) = session.codex_thread_id {
            key_by_codex_id.insert(tid.clone(), new_key.clone());
        }
        key_by_codex_id.insert(new_key.clone(), new_key.clone());
        sessions.insert(new_key, session);
        stats.imported += 1;
    }

    stats
}

pub fn merge_sessions_into_desktop(
    desktop: &mut SavedDesktop,
    incoming: Vec<Session>,
    policy: ConflictPolicy,
) -> MergeStats {
    merge_sessions_into_map(&mut desktop.sessions, incoming, policy)
}

pub(crate) fn merge_into_store(
    store: &Store,
    sessions: Vec<Session>,
    policy: ConflictPolicy,
) -> anyhow::Result<MergeStats> {
    let mut saved = store.load()?;
    let stats = merge_sessions_into_desktop(&mut saved, sessions, policy);
    if stats.imported > 0 || stats.updated > 0 {
        store.save(&saved)?;
    }
    Ok(stats)
}

pub fn run_codex_import_background(
    discovery: CodexDiscovery,
    selected_roots: HashSet<PathBuf>,
    options: CodexImportOptions,
    policy: ConflictPolicy,
    current_workspace: PathBuf,
) -> BackgroundImportOutcome {
    let batch = load_codex_batch(&discovery, &selected_roots, &options);
    let current_key = normalize_project_key(&current_workspace);

    let mut summary = CodexImportSummary {
        warnings: batch.warnings,
        ..Default::default()
    };
    for (thread_id, err) in batch.failed_threads {
        summary.errors.push(format!("Thread {thread_id}: {err}"));
    }

    let mut grouped: HashMap<PathBuf, (PathBuf, Vec<Session>)> = HashMap::new();
    for item in batch.sessions {
        let key = normalize_project_key(&item.project_root);
        grouped
            .entry(key)
            .or_insert_with(|| (item.project_root, Vec::new()))
            .1
            .push(item.session);
    }

    let mut current_workspace_sessions = Vec::new();
    let mut imported_roots = Vec::new();

    for (key, (project_root, sessions)) in grouped {
        if key == current_key {
            current_workspace_sessions = sessions;
            imported_roots.push(project_root);
            continue;
        }
        if !project_root.is_dir() {
            summary.warnings.push(format!(
                "Skipped sessions for missing project directory: {}",
                project_root.display()
            ));
            continue;
        }
        let store = Store::for_workspace(&project_root);
        match merge_into_store(&store, sessions, policy) {
            Ok(stats) => {
                summary.imported_sessions += stats.imported;
                summary.updated_sessions += stats.updated;
                summary.skipped_sessions += stats.skipped;
                imported_roots.push(project_root);
            }
            Err(error) => {
                summary
                    .errors
                    .push(format!("{}: {error}", project_root.display()));
            }
        }
    }

    let mut registry_entries = Vec::new();
    for (root, name, codex_project_id) in batch.project_roots {
        if root.is_dir() {
            registry_entries.push((root, Some(name), codex_project_id));
        }
    }
    summary.projects_registered = registry_entries.len();
    summary.imported_roots = imported_roots;

    BackgroundImportOutcome {
        summary,
        current_workspace_sessions,
        registry_entries,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_agent_core::{Message, SessionSource};

    fn make_codex_session(id: &str, title: &str, updated_at: i64, text: &str) -> Session {
        let mut session = Session::new(id, title);
        session.engine = EngineKind::CodexCompatible;
        session.source = SessionSource::CodexDesktop;
        session.codex_thread_id = Some(id.to_string());
        session.updated_at = updated_at;
        session.messages.push(Message::user(text));
        session
    }

    #[test]
    fn merge_is_idempotent_with_skip_existing_and_updates_when_newer() {
        let mut desktop = SavedDesktop::default();
        let local = Session::new("local-1", "Local task");
        desktop.sessions.insert(local.id.clone(), local);
        desktop
            .drafts
            .insert("codex-t1".into(), "keep draft".into());

        let first = vec![
            make_codex_session("codex-t1", "Initial Title", 1000, "v1"),
            make_codex_session("codex-t2", "Second Task", 2000, "s2"),
        ];
        let stats1 =
            merge_sessions_into_desktop(&mut desktop, first.clone(), ConflictPolicy::SkipExisting);
        assert_eq!(
            stats1,
            MergeStats {
                imported: 2,
                updated: 0,
                skipped: 0,
            }
        );
        assert_eq!(desktop.sessions.len(), 3);

        // Re-importing with SkipExisting skips both
        let stats2 = merge_sessions_into_desktop(&mut desktop, first, ConflictPolicy::SkipExisting);
        assert_eq!(
            stats2,
            MergeStats {
                imported: 0,
                updated: 0,
                skipped: 2,
            }
        );

        // UpdateIfNewer updates only the newer one and preserves drafts/local sessions
        let updated_batch = vec![
            make_codex_session("codex-t1", "Updated Title", 1500, "v2"),
            make_codex_session("codex-t2", "Older Duplicate", 1900, "old"),
        ];
        let stats3 =
            merge_sessions_into_desktop(&mut desktop, updated_batch, ConflictPolicy::UpdateIfNewer);
        assert_eq!(
            stats3,
            MergeStats {
                imported: 0,
                updated: 1,
                skipped: 1,
            }
        );
        assert_eq!(desktop.sessions["codex-t1"].title, "Updated Title");
        assert_eq!(desktop.sessions["codex-t1"].messages[0].content, "v2");
        assert_eq!(desktop.sessions["codex-t2"].title, "Second Task");
        assert_eq!(desktop.drafts["codex-t1"], "keep draft");
        assert!(desktop.sessions.contains_key("local-1"));
    }

    #[test]
    fn merge_into_store_isolates_workspaces_and_avoids_rewrite_when_skipped() {
        let temp = tempfile::tempdir().unwrap();
        let store_a = Store::for_path(temp.path().join("a/desktop.json"));
        let store_b = Store::for_path(temp.path().join("b/desktop.json"));

        let mut existing_a = SavedDesktop::default();
        let local_a = Session::new("local-a", "Existing A");
        existing_a.sessions.insert(local_a.id.clone(), local_a);
        store_a.save(&existing_a).unwrap();

        let stats_a = merge_into_store(
            &store_a,
            vec![make_codex_session("t-a", "Imported A", 500, "hi a")],
            ConflictPolicy::SkipExisting,
        )
        .unwrap();
        assert_eq!(stats_a.imported, 1);

        let stats_b = merge_into_store(
            &store_b,
            vec![make_codex_session("t-b", "Imported B", 600, "hi b")],
            ConflictPolicy::SkipExisting,
        )
        .unwrap();
        assert_eq!(stats_b.imported, 1);

        let loaded_a = store_a.load().unwrap();
        assert!(loaded_a.sessions.contains_key("local-a"));
        assert!(loaded_a.sessions.contains_key("t-a"));
        assert!(!loaded_a.sessions.contains_key("t-b"));

        let loaded_b = store_b.load().unwrap();
        assert!(loaded_b.sessions.contains_key("t-b"));
        assert!(!loaded_b.sessions.contains_key("t-a"));

        // Second run should skip without error
        let repeat_a = merge_into_store(
            &store_a,
            vec![make_codex_session("t-a", "Imported A", 500, "hi a")],
            ConflictPolicy::SkipExisting,
        )
        .unwrap();
        assert_eq!(repeat_a.skipped, 1);
        assert_eq!(repeat_a.imported, 0);
    }
}
