//! Headless due-automation executor invoked by OS background schedulers (`--run-due-automations`).

use super::{
    current_local_hour, is_in_quiet_hours, new_id, now, state_root, AutomationInboxItem,
    AutomationRunRecord, AutomationTriggerKind, ProjectRegistryStore, Store,
};
use anyhow::Result;
use cnx_runtime::auth::CredentialStore;
use cnx_runtime::{
    resolve_runtime_target_with_profile, run_turn_with_failover, AgentAssembler, AgentAssemblySpec,
    AgentEvent, Message, PolicyProfile, SandboxConfig, Session, SkillRegistry,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Evaluates all enabled `Schedule`-triggered automations in `store` as of `now_secs`
/// (using `current_local_hour()` for quiet-hour evaluation).
pub async fn run_due_scheduled_automations_for_store(
    store: &Store,
    now_secs: u64,
    dry_run: bool,
) -> Result<usize> {
    run_due_scheduled_automations_for_store_at_hour(store, now_secs, current_local_hour(), dry_run)
        .await
}

/// Evaluates all enabled `Schedule`-triggered automations in `store` as of `now_secs`
/// and `local_hour`, executing any due jobs headlessly (using an isolated detached Git
/// worktree when `use_worktree` is enabled and the workspace is a Git repository) and
/// persisting `AutomationRunRecord` + unread `AutomationInboxItem` entries atomically.
pub async fn run_due_scheduled_automations_for_store_at_hour(
    store: &Store,
    now_secs: u64,
    local_hour: u8,
    dry_run: bool,
) -> Result<usize> {
    let mut state = store.load()?;
    if state.preferences.automations_paused_all {
        return Ok(0);
    }
    if is_in_quiet_hours(local_hour, state.preferences.automation_quiet_hours) {
        return Ok(0);
    }

    let due_indices: Vec<usize> = state
        .automations
        .iter()
        .enumerate()
        .filter(|(_, job)| {
            job.enabled
                && job.trigger_kind == AutomationTriggerKind::Schedule
                && (job.next_run == 0 || job.next_run <= now_secs)
                && !job.prompt.trim().is_empty()
        })
        .map(|(idx, _)| idx)
        .collect();

    if due_indices.is_empty() {
        return Ok(0);
    }

    let default_ws = std::env::current_dir().unwrap_or_else(|_| {
        cnx_runtime::scratchpad::ensure_default_scratchpad_workspace()
            .unwrap_or_else(|_| std::env::temp_dir())
    });

    let mut executed = 0usize;
    for idx in due_indices {
        let job = state.automations[idx].clone();
        let started_at = now();
        let base_ws = job
            .workspace_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .unwrap_or_else(|| default_ws.clone());

        let session_id = format!("bg-auto-{}-{}", job.id, started_at);
        let mut wt_info = None;
        let exec_cwd =
            if !dry_run && job.use_worktree && cnx_runtime::worktree::is_git_repo(&base_ws) {
                match cnx_runtime::worktree::create_detached_thread_worktree(&base_ws, &session_id)
                {
                    Ok(info) => {
                        let path = info.path.clone();
                        wt_info = Some(info);
                        path
                    }
                    Err(_) => base_ws.clone(),
                }
            } else {
                base_ws.clone()
            };

        let (status, summary) = if dry_run {
            (
                "dry_run".to_string(),
                format!(
                    "Dry-run scheduled check for `{}` in `{}`",
                    job.name,
                    exec_cwd.display()
                ),
            )
        } else {
            let model_override = job
                .model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .or_else(|| Some(state.preferences.model.clone()));
            let api_base = state.preferences.api_base.clone();
            let resolved =
                resolve_runtime_target_with_profile(model_override, api_base, None, None);
            let mut spec = AgentAssemblySpec::new(&exec_cwd, resolved.model_config.clone());
            spec.extra_headers = resolved.extra_headers.clone();
            spec.policy_options.profile = PolicyProfile::CodexStrict;
            spec.policy_options.workspace_trusted = state
                .preferences
                .trusted_workspaces
                .contains(&base_ws.to_string_lossy().into_owned());
            let effective_mode = job.effective_sandbox_mode(state.preferences.sandbox_mode);
            let effective_net =
                job.effective_allow_network(state.preferences.sandbox_allow_network);
            spec.policy_options.sandbox_config = SandboxConfig {
                mode: effective_mode,
                allow_network: effective_net,
                ..Default::default()
            };
            spec.skills = Some(SkillRegistry::with_workspace_skills(&exec_cwd));
            let agent = AgentAssembler::assemble(spec);
            let prompt = job.effective_prompt_with_memory();
            let initial_messages = vec![Message::user(prompt.clone())];
            let (tx, mut rx) = tokio::sync::mpsc::channel::<AgentEvent>(128);
            let collector = tokio::spawn(async move {
                let mut text = String::new();
                while let Some(ev) = rx.recv().await {
                    if let AgentEvent::TextDelta(delta) = ev {
                        text.push_str(&delta);
                    }
                }
                text
            });
            let failover = resolved.failover_options_for_client(&agent.client);
            let creds = CredentialStore::new(CredentialStore::default_path());
            let (turn_res, updated_msgs) =
                run_turn_with_failover(agent, initial_messages, tx, creds, failover).await;
            let collected = collector.await.unwrap_or_default();

            let mut persisted_session =
                Session::new(session_id.clone(), format!("[Auto] {}", job.name));
            persisted_session.initiator = cnx_runtime::SessionInitiator::Automation;
            persisted_session.initiator_label = Some(job.name.clone());
            persisted_session.messages = updated_msgs;
            persisted_session.cwd = Some(exec_cwd.to_string_lossy().into_owned());
            if let Some(ref wt) = wt_info {
                persisted_session.worktree_path = Some(wt.path.to_string_lossy().into_owned());
                persisted_session.worktree_branch =
                    (!wt.branch.is_empty()).then(|| wt.branch.clone());
                persisted_session.base_branch = Some(wt.base_branch.clone());
            }
            state.sessions.insert(session_id.clone(), persisted_session);

            match turn_res {
                Ok(()) => {
                    let brief: String = collected.trim().chars().take(240).collect();
                    (
                        "completed".to_string(),
                        if brief.is_empty() {
                            "Background automation turn completed.".into()
                        } else {
                            brief
                        },
                    )
                }
                Err(err) => ("failed".to_string(), format!("{err:#}")),
            }
        };

        let finished_at = now();
        let next_due = state.automations[idx].next_run_after(finished_at.max(now_secs));
        {
            let target = &mut state.automations[idx];
            target.last_run_at = Some(finished_at);
            target.last_status = Some(status.clone());
            target.next_run = next_due;
            target.record_run_memory_entry(finished_at, &status, &summary);
        }

        state.automation_runs.insert(
            0,
            AutomationRunRecord {
                id: new_id(),
                automation_id: job.id.clone(),
                automation_name: job.name.clone(),
                session_id: session_id.clone(),
                started_at,
                finished_at,
                duration_secs: finished_at.saturating_sub(started_at),
                status: status.clone(),
                input_tokens: 0,
                output_tokens: 0,
                cost_usd: "0.0000".into(),
                diff_summary: String::new(),
                summary: summary.clone(),
                dry_run,
            },
        );
        if state.automation_runs.len() > 200 {
            state.automation_runs.truncate(200);
        }

        state.automation_inbox.insert(
            0,
            AutomationInboxItem {
                id: new_id(),
                automation_id: job.id.clone(),
                automation_name: job.name.clone(),
                session_id,
                created_at: finished_at,
                status,
                summary,
                worktree_path: wt_info
                    .as_ref()
                    .map(|w| w.path.to_string_lossy().into_owned()),
                worktree_branch: wt_info
                    .as_ref()
                    .and_then(|w| (!w.branch.is_empty()).then(|| w.branch.clone())),
                base_branch: wt_info.as_ref().map(|w| w.base_branch.clone()),
                unread: true,
                archived: false,
            },
        );
        executed += 1;
    }

    store.save(&state)?;
    Ok(executed)
}

/// Runs due scheduled automations across all registered project stores under `state_root_dir`
/// plus any `extra_workspaces`, deduplicating by resolved workspace `state_dir`.
pub async fn run_due_scheduled_automations_for_state_root(
    state_root_dir: &Path,
    extra_workspaces: &[PathBuf],
    now_secs: u64,
    dry_run: bool,
) -> Result<usize> {
    let mut visited_state_dirs: HashSet<PathBuf> = HashSet::new();
    let mut candidate_roots: Vec<PathBuf> = Vec::new();
    if let Ok(registry) = ProjectRegistryStore::for_root(state_root_dir.to_path_buf()).load() {
        for entry in registry.entries {
            if entry.path.exists() {
                candidate_roots.push(entry.path);
            }
        }
    }
    for ws in extra_workspaces {
        if ws.exists() {
            candidate_roots.push(ws.clone());
        }
    }
    let mut total_ran = 0usize;
    for ws in candidate_roots {
        let store = Store::for_workspace_in_root(state_root_dir, &ws);
        if !visited_state_dirs.insert(store.state_dir()) {
            continue;
        }
        if let Ok(n) = run_due_scheduled_automations_for_store(&store, now_secs, dry_run).await {
            total_ran += n;
        }
    }
    Ok(total_ran)
}

/// Runs due scheduled automations across all registered project stores (plus current working directory).
pub async fn run_due_scheduled_automations_headless(dry_run: bool) -> Result<usize> {
    let extra: Vec<PathBuf> = std::env::current_dir().into_iter().collect();
    run_due_scheduled_automations_for_state_root(&state_root(), &extra, now(), dry_run).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::{Automation, AutomationScheduleKind, SavedDesktop};

    #[tokio::test]
    async fn headless_automation_runner_executes_due_jobs_and_advances_next_run() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::for_path(dir.path().join("desktop.json"));
        let mut state = SavedDesktop::default();
        state.automations.push(Automation {
            id: "auto-due".into(),
            name: "Morning Audit".into(),
            prompt: "Run cargo check".into(),
            minutes: 30,
            enabled: true,
            next_run: 100,
            schedule_kind: AutomationScheduleKind::Interval,
            trigger_kind: AutomationTriggerKind::Schedule,
            workspace_dir: Some(dir.path().to_string_lossy().into_owned()),
            ..Automation::default()
        });
        state.automations.push(Automation {
            id: "auto-future".into(),
            name: "Future Check".into(),
            prompt: "Later".into(),
            minutes: 60,
            enabled: true,
            next_run: 9_999_999_999,
            schedule_kind: AutomationScheduleKind::Interval,
            trigger_kind: AutomationTriggerKind::Schedule,
            ..Automation::default()
        });
        store.save(&state).unwrap();

        let ran = run_due_scheduled_automations_for_store_at_hour(&store, 500, 10, true)
            .await
            .unwrap();
        assert_eq!(ran, 1);

        let after = store.load().unwrap();
        assert!(after.automations[0].next_run > 500);
        assert_eq!(after.automations[0].last_status.as_deref(), Some("dry_run"));
        assert_eq!(after.automation_runs.len(), 1);
        assert_eq!(after.automation_inbox.len(), 1);
        assert!(after.automation_inbox[0].unread);
    }
}
