use crate::desktop_state::{SavedDesktop, SessionSummary, Store};
use pi_agent_core::{
    codex_import::{load_codex_batch, normalize_project_key, CodexDiscovery, CodexImportOptions},
    EngineKind, Session, SessionSource,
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
    pub registry_entries: Vec<(PathBuf, Option<String>, Option<String>, bool)>,
    pub current_workspace_aliases: Vec<PathBuf>,
}

fn backfill_codex_metadata(existing: &mut Session, incoming: &Session) -> bool {
    let mut changed = false;
    if existing.cwd.is_none() && incoming.cwd.is_some() {
        existing.cwd = incoming.cwd.clone();
        changed = true;
    }
    if existing.git_branch.is_none() && incoming.git_branch.is_some() {
        existing.git_branch = incoming.git_branch.clone();
        changed = true;
    }
    if existing.model.is_none() && incoming.model.is_some() {
        existing.model = incoming.model.clone();
        changed = true;
    }
    if existing.model_provider.is_none() && incoming.model_provider.is_some() {
        existing.model_provider = incoming.model_provider.clone();
        changed = true;
    }
    if existing.codex_project_id.is_none() && incoming.codex_project_id.is_some() {
        existing.codex_project_id = incoming.codex_project_id.clone();
        changed = true;
    }
    changed
}

fn preserve_local_session_metadata(existing: &Session, incoming: &mut Session) {
    incoming.pinned |= existing.pinned;
    for tag in &existing.tags {
        if !incoming.tags.contains(tag) {
            incoming.tags.push(tag.clone());
        }
    }
    if incoming.worktree_path.is_none() && existing.worktree_path.is_some() {
        incoming.worktree_path = existing.worktree_path.clone();
    }
    if incoming.worktree_branch.is_none() && existing.worktree_branch.is_some() {
        incoming.worktree_branch = existing.worktree_branch.clone();
    }
    if incoming.base_branch.is_none() && existing.base_branch.is_some() {
        incoming.base_branch = existing.base_branch.clone();
    }
    if incoming.remote_sandbox_id.is_none() && existing.remote_sandbox_id.is_some() {
        incoming.remote_sandbox_id = existing.remote_sandbox_id.clone();
    }
    if incoming.remote_sandbox_endpoint.is_none() && existing.remote_sandbox_endpoint.is_some() {
        incoming.remote_sandbox_endpoint = existing.remote_sandbox_endpoint.clone();
    }
    if incoming.parent_session_id.is_none() && existing.parent_session_id.is_some() {
        incoming.parent_session_id = existing.parent_session_id.clone();
    }
    if incoming.cwd.is_none() && existing.cwd.is_some() {
        incoming.cwd = existing.cwd.clone();
    }
    if incoming.git_branch.is_none() && existing.git_branch.is_some() {
        incoming.git_branch = existing.git_branch.clone();
    }
    if incoming.model.is_none() && existing.model.is_some() {
        incoming.model = existing.model.clone();
    }
    if incoming.model_provider.is_none() && existing.model_provider.is_some() {
        incoming.model_provider = existing.model_provider.clone();
    }
    if incoming.codex_project_id.is_none() && existing.codex_project_id.is_some() {
        incoming.codex_project_id = existing.codex_project_id.clone();
    }
    if incoming.branch_points.is_empty() && !existing.branch_points.is_empty() {
        incoming.branch_points = existing.branch_points.clone();
    }
    if existing.messages.iter().any(|m| m.pinned) {
        let pinned_ids: HashSet<&str> = existing
            .messages
            .iter()
            .filter(|m| m.pinned)
            .map(|m| m.id.as_str())
            .collect();
        for msg in &mut incoming.messages {
            if pinned_ids.contains(msg.id.as_str()) {
                msg.pinned = true;
            }
        }
    }
}

enum ExistingMergeOutcome {
    ReplaceWith(Box<Session>),
    ModifiedInPlace,
    Unchanged,
}

fn evaluate_update_if_newer(
    existing: &mut Session,
    mut incoming: Session,
    existing_key: &str,
) -> ExistingMergeOutcome {
    let incoming_newer_content = incoming.updated_at > existing.updated_at
        || incoming.messages.len() > existing.messages.len();
    let incoming_better_title = incoming.updated_at >= existing.updated_at
        && !incoming.title.trim().is_empty()
        && incoming.title != "Imported Codex session"
        && incoming.title != existing.title;

    if incoming_newer_content && incoming.messages.len() >= existing.messages.len() {
        incoming.id = existing_key.to_string();
        preserve_local_session_metadata(existing, &mut incoming);
        ExistingMergeOutcome::ReplaceWith(Box::new(incoming))
    } else if existing.source == SessionSource::CodexDesktop {
        let mut changed = false;
        if incoming_better_title {
            existing.title = incoming.title.clone();
            existing.updated_at = existing.updated_at.max(incoming.updated_at);
            changed = true;
        }
        if backfill_codex_metadata(existing, &incoming) {
            changed = true;
        }
        if changed {
            ExistingMergeOutcome::ModifiedInPlace
        } else {
            ExistingMergeOutcome::Unchanged
        }
    } else {
        ExistingMergeOutcome::Unchanged
    }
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
        crate::task_state::reconcile_interrupted_tools(&mut session.messages);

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
                    let outcome = match sessions.get_mut(&existing_key) {
                        Some(existing) => {
                            evaluate_update_if_newer(existing, session, &existing_key)
                        }
                        None => ExistingMergeOutcome::Unchanged,
                    };
                    match outcome {
                        ExistingMergeOutcome::ReplaceWith(replacement) => {
                            sessions.insert(existing_key, *replacement);
                            stats.updated += 1;
                        }
                        ExistingMergeOutcome::ModifiedInPlace => {
                            stats.updated += 1;
                        }
                        ExistingMergeOutcome::Unchanged => {
                            stats.skipped += 1;
                        }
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

pub fn merge_into_store_with_aliases(
    store: &Store,
    sessions: Vec<Session>,
    extra_aliases: &[PathBuf],
    policy: ConflictPolicy,
) -> anyhow::Result<MergeStats> {
    let (mut meta, active_session, mut legacy_inline, _externalized) =
        store.load_metadata_and_active()?;
    let (stats, dirty_sessions) = if !legacy_inline.is_empty() {
        let stats = merge_sessions_into_map(&mut legacy_inline, sessions, policy);
        for (id, sess) in &legacy_inline {
            meta.session_summaries
                .insert(id.clone(), SessionSummary::from_session(sess));
            meta.session_files
                .entry(id.clone())
                .or_insert_with(|| Store::session_filename(id));
        }
        (stats, legacy_inline)
    } else {
        let mut stats = MergeStats::default();
        let mut key_by_codex_id: HashMap<String, String> = HashMap::new();
        for (key, summary) in &meta.session_summaries {
            if let Some(ref tid) = summary.codex_thread_id {
                key_by_codex_id.insert(tid.clone(), key.clone());
            }
            key_by_codex_id
                .entry(summary.id.clone())
                .or_insert_with(|| key.clone());
        }
        let mut loaded_cache: HashMap<String, Session> = HashMap::new();
        if let Some(active) = active_session {
            loaded_cache.insert(active.id.clone(), active);
        }
        let mut dirty_sessions: HashMap<String, Session> = HashMap::new();

        for mut session in sessions {
            if !session.engine.is_compiled() {
                session.set_engine(EngineKind::default());
            }
            crate::task_state::reconcile_interrupted_tools(&mut session.messages);

            let match_key = session
                .codex_thread_id
                .as_ref()
                .and_then(|tid| key_by_codex_id.get(tid))
                .or_else(|| key_by_codex_id.get(&session.id))
                .cloned()
                .or_else(|| {
                    meta.session_summaries
                        .contains_key(&session.id)
                        .then(|| session.id.clone())
                });

            if let Some(existing_key) = match_key {
                match policy {
                    ConflictPolicy::SkipExisting => {
                        stats.skipped += 1;
                    }
                    ConflictPolicy::UpdateIfNewer => {
                        let existing_opt = dirty_sessions
                            .remove(&existing_key)
                            .or_else(|| loaded_cache.remove(&existing_key))
                            .or_else(|| store.load_session(&existing_key).ok().flatten());
                        if let Some(mut existing) = existing_opt {
                            match evaluate_update_if_newer(&mut existing, session, &existing_key) {
                                ExistingMergeOutcome::ReplaceWith(replacement) => {
                                    meta.session_summaries.insert(
                                        existing_key.clone(),
                                        SessionSummary::from_session(&replacement),
                                    );
                                    meta.session_files
                                        .entry(existing_key.clone())
                                        .or_insert_with(|| Store::session_filename(&existing_key));
                                    dirty_sessions.insert(existing_key, *replacement);
                                    stats.updated += 1;
                                }
                                ExistingMergeOutcome::ModifiedInPlace => {
                                    meta.session_summaries.insert(
                                        existing_key.clone(),
                                        SessionSummary::from_session(&existing),
                                    );
                                    meta.session_files
                                        .entry(existing_key.clone())
                                        .or_insert_with(|| Store::session_filename(&existing_key));
                                    dirty_sessions.insert(existing_key, existing);
                                    stats.updated += 1;
                                }
                                ExistingMergeOutcome::Unchanged => {
                                    loaded_cache.insert(existing_key, existing);
                                    stats.skipped += 1;
                                }
                            }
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
            meta.session_summaries
                .insert(new_key.clone(), SessionSummary::from_session(&session));
            meta.session_files
                .entry(new_key.clone())
                .or_insert_with(|| Store::session_filename(&new_key));
            dirty_sessions.insert(new_key, session);
            stats.imported += 1;
        }
        (stats, dirty_sessions)
    };

    let mut alias_changed = false;
    for alias in extra_aliases {
        let alias_key = normalize_project_key(alias);
        let present = meta
            .project_overrides
            .codex_source_roots
            .iter()
            .any(|p| normalize_project_key(std::path::Path::new(p)) == alias_key);
        if !present {
            meta.project_overrides
                .codex_source_roots
                .push(alias.to_string_lossy().into_owned());
            alias_changed = true;
        }
    }
    if stats.imported > 0 || stats.updated > 0 || alias_changed {
        store.save_delta(&meta, &dirty_sessions, &HashSet::new())?;
    }
    Ok(stats)
}

#[cfg(test)]
pub fn merge_into_store(
    store: &Store,
    sessions: Vec<Session>,
    policy: ConflictPolicy,
) -> anyhow::Result<MergeStats> {
    merge_into_store_with_aliases(store, sessions, &[], policy)
}

#[allow(dead_code)]
pub fn run_codex_import_background(
    discovery: CodexDiscovery,
    selected_roots: HashSet<PathBuf>,
    options: CodexImportOptions,
    policy: ConflictPolicy,
    current_workspace: PathBuf,
) -> BackgroundImportOutcome {
    run_codex_import_background_with_aliases(
        discovery,
        selected_roots,
        HashSet::new(),
        options,
        policy,
        current_workspace,
    )
}

pub fn run_codex_import_background_with_aliases(
    discovery: CodexDiscovery,
    selected_roots: HashSet<PathBuf>,
    workspace_alias_roots: HashSet<PathBuf>,
    options: CodexImportOptions,
    policy: ConflictPolicy,
    current_workspace: PathBuf,
) -> BackgroundImportOutcome {
    run_codex_import_background_with_relocations(
        discovery,
        selected_roots,
        workspace_alias_roots,
        HashMap::new(),
        options,
        policy,
        current_workspace,
    )
}

pub fn run_codex_import_background_with_relocations(
    discovery: CodexDiscovery,
    selected_roots: HashSet<PathBuf>,
    workspace_alias_roots: HashSet<PathBuf>,
    relocations: HashMap<PathBuf, PathBuf>,
    options: CodexImportOptions,
    policy: ConflictPolicy,
    current_workspace: PathBuf,
) -> BackgroundImportOutcome {
    let batch = load_codex_batch(&discovery, &selected_roots, &options);
    let current_key = normalize_project_key(&current_workspace);
    let alias_keys: HashSet<PathBuf> = workspace_alias_roots
        .iter()
        .map(|p| normalize_project_key(p))
        .collect();
    let relocated_by_key: HashMap<PathBuf, PathBuf> = relocations
        .into_iter()
        .map(|(old_root, target_root)| (normalize_project_key(&old_root), target_root))
        .collect();

    let mut summary = CodexImportSummary {
        warnings: batch.warnings,
        ..Default::default()
    };
    for (thread_id, err) in batch.failed_threads {
        summary.errors.push(format!("Thread {thread_id}: {err}"));
    }

    let mut grouped: HashMap<PathBuf, (PathBuf, Vec<Session>, Vec<PathBuf>)> = HashMap::new();
    for item in batch.sessions {
        let orig_key = normalize_project_key(&item.project_root);
        let (target_key, target_root, relocated_from) =
            if let Some(relocated) = relocated_by_key.get(&orig_key) {
                (
                    normalize_project_key(relocated),
                    relocated.clone(),
                    Some(item.project_root.clone()),
                )
            } else if alias_keys.contains(&orig_key) {
                (
                    current_key.clone(),
                    current_workspace.clone(),
                    Some(item.project_root.clone()),
                )
            } else {
                (orig_key, item.project_root.clone(), None)
            };
        let entry = grouped
            .entry(target_key)
            .or_insert_with(|| (target_root, Vec::new(), Vec::new()));
        entry.1.push(item.session);
        if let Some(old_root) = relocated_from {
            let old_key = normalize_project_key(&old_root);
            if !entry
                .2
                .iter()
                .any(|existing| normalize_project_key(existing) == old_key)
            {
                entry.2.push(old_root);
            }
        }
    }

    let mut current_workspace_sessions = Vec::new();
    let mut current_workspace_aliases = Vec::new();
    let mut imported_roots = Vec::new();

    for (key, (project_root, sessions, extra_aliases)) in grouped {
        if key == current_key {
            current_workspace_sessions = sessions;
            current_workspace_aliases = extra_aliases;
            imported_roots.push(current_workspace.clone());
            continue;
        }
        let store = Store::for_workspace(&project_root);
        match merge_into_store_with_aliases(&store, sessions, &extra_aliases, policy) {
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
        let orig_key = normalize_project_key(&root);
        if let Some(relocated) = relocated_by_key.get(&orig_key) {
            let allow_offline = !relocated.is_dir();
            registry_entries.push((
                relocated.clone(),
                Some(name),
                codex_project_id,
                allow_offline,
            ));
        } else {
            let allow_offline = !root.is_dir();
            registry_entries.push((root, Some(name), codex_project_id, allow_offline));
        }
    }
    summary.projects_registered = registry_entries.len();
    summary.imported_roots = imported_roots;

    BackgroundImportOutcome {
        summary,
        current_workspace_sessions,
        registry_entries,
        current_workspace_aliases,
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

    #[test]
    fn update_if_newer_refreshes_titles_without_clobbering_local_messages() {
        let mut sessions = HashMap::new();
        let mut local_edited = make_codex_session("codex-rename", "Old Raw Title", 1000, "u1");
        local_edited
            .messages
            .push(Message::assistant("local reply"));
        sessions.insert(local_edited.id.clone(), local_edited);

        // Same timestamp & fewer incoming messages, but cleaner/renamed title
        let incoming_rename = vec![make_codex_session(
            "codex-rename",
            "Renamed Clean Title",
            1000,
            "u1",
        )];
        let stats = merge_sessions_into_map(
            &mut sessions,
            incoming_rename,
            ConflictPolicy::UpdateIfNewer,
        );
        assert_eq!(stats.updated, 1);
        assert_eq!(sessions["codex-rename"].title, "Renamed Clean Title");
        assert_eq!(sessions["codex-rename"].messages.len(), 2);

        // Message count grew even at same timestamp -> full update
        let mut grown = make_codex_session("codex-rename", "Renamed Clean Title", 1000, "u1");
        grown.messages.push(Message::assistant("codex a1"));
        grown.messages.push(Message::user("codex u2"));
        let stats2 =
            merge_sessions_into_map(&mut sessions, vec![grown], ConflictPolicy::UpdateIfNewer);
        assert_eq!(stats2.updated, 1);
        assert_eq!(sessions["codex-rename"].messages.len(), 3);
    }

    #[test]
    fn offline_and_relocated_stores_preserve_alias_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let relocated = temp.path().join("relocated-ws");
        std::fs::create_dir_all(&relocated).unwrap();
        let store = Store::for_path(temp.path().join("desktop.json"));
        let old_alias = PathBuf::from("/Volumes/OldDisk/Workspace/demo");

        let mut sess = make_codex_session("codex-reloc", "Relocated Task", 1000, "hi");
        sess.cwd = Some(old_alias.to_string_lossy().into_owned());
        sess.git_branch = Some("main".into());
        sess.model = Some("gpt-5.4".into());

        let stats = merge_into_store_with_aliases(
            &store,
            vec![sess],
            std::slice::from_ref(&old_alias),
            ConflictPolicy::UpdateIfNewer,
        )
        .unwrap();
        assert_eq!(stats.imported, 1);

        let loaded = store.load().unwrap();
        assert_eq!(
            loaded.project_overrides.codex_source_roots,
            vec![old_alias.to_string_lossy().into_owned()]
        );
        assert_eq!(
            loaded.sessions["codex-reloc"].git_branch.as_deref(),
            Some("main")
        );
    }

    #[test]
    fn update_if_newer_preserves_local_metadata_and_incremental_store_merge_skips_untouched() {
        let mut sessions = HashMap::new();
        let mut existing = make_codex_session("codex-meta", "Meta", 1000, "u1");
        existing.pinned = true;
        existing.tags = vec!["local-tag".into()];
        existing.worktree_branch = Some("feat/wt".into());
        existing.messages[0].id = "m-pin".into();
        existing.messages[0].pinned = true;
        sessions.insert(existing.id.clone(), existing);

        let mut incoming = make_codex_session("codex-meta", "Meta New", 2000, "u1");
        incoming.messages[0].id = "m-pin".into();
        incoming.messages.push(Message::assistant("a1"));
        let stats =
            merge_sessions_into_map(&mut sessions, vec![incoming], ConflictPolicy::UpdateIfNewer);
        assert_eq!(stats.updated, 1);
        let merged = &sessions["codex-meta"];
        assert!(merged.pinned);
        assert_eq!(merged.tags, vec!["local-tag"]);
        assert_eq!(merged.worktree_branch.as_deref(), Some("feat/wt"));
        assert!(merged.messages[0].pinned);

        // Incremental store merge writes only new session and preserves untouched existing session file
        let temp = tempfile::tempdir().unwrap();
        let store = Store::for_path(temp.path().join("desktop.json"));
        let mut init = SavedDesktop::default();
        init.sessions.insert(
            "keep-1".into(),
            make_codex_session("keep-1", "Untouched", 500, "stay"),
        );
        store.save(&init).unwrap();

        let kept_file = store.sessions_dir().join(Store::session_filename("keep-1"));
        // Remove kept session file intentionally to prove incremental import of new-2 does NOT rewrite keep-1
        std::fs::remove_file(&kept_file).unwrap();
        let fresh_store = Store::for_path(temp.path().join("desktop.json"));
        let res = merge_into_store_with_aliases(
            &fresh_store,
            vec![make_codex_session("new-2", "Brand New", 800, "hello")],
            &[],
            ConflictPolicy::UpdateIfNewer,
        )
        .unwrap();
        assert_eq!(res.imported, 1);
        assert!(!kept_file.exists());
        assert!(store
            .sessions_dir()
            .join(Store::session_filename("new-2"))
            .exists());
    }
}
