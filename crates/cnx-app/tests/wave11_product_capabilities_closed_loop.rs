//! Closed-loop integration tests for Wave 11 (P1–P7) product parity capabilities.

use cnx_app::desktop_state::{
    run_due_scheduled_automations_for_store_at_hour, Automation, AutomationInboxItem,
    AutomationScheduleKind, AutomationTriggerKind, ProjectRegistry, ProjectRegistryEntry,
    ProjectRegistryStore, SavedDesktop, Store,
};
use cnx_app::task_state::{GoalState, GoalVerificationStatus, TaskState};
use cnx_app::triage_inbox::{collect_cross_project_triage_inbox_in_root, TriageUrgency};
use cnx_runtime::monorepo::{
    discover_monorepo_packages, is_path_in_package_scope, prioritize_paths_for_package_scope,
};
use cnx_runtime::project_tasks::discover_project_tasks_scoped;
use cnx_runtime::skill_crystallizer::{
    crystallize_session_to_skill, save_crystallized_skill, SkillSaveScope,
};
use cnx_runtime::worktree::{
    archive_worktree_before_eviction, create_detached_thread_worktree_in,
    load_local_environment_config, preview_worktree_handoff, remove_thread_worktree,
    restore_worktree_from_snapshot, save_local_environment_config, LocalEnvironmentAction,
    LocalEnvironmentConfig,
};
use cnx_runtime::{DlpConfig, Message, SandboxMode, Session, ToolCall};
use std::fs;
use std::process::Command;
use tempfile::tempdir;

fn init_git_repo(dir: &std::path::Path) {
    let run = |args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Test User")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test User")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .status()
            .expect("git command");
        assert!(status.success(), "git {:?} failed", args);
    };
    run(&["init"]);
    fs::write(dir.join("README.md"), "# Seed\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "initial commit"]);
}

#[test]
fn wave11_p1_living_goal_spec_milestones_gate_and_auto_repair_closed_loop() {
    let ws = tempdir().unwrap();
    fs::write(
        ws.path().join("package.json"),
        r#"{"name":"demo-web","scripts":{"test":"vitest run"}}"#,
    )
    .unwrap();
    fs::write(ws.path().join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();

    let mut ts = TaskState::default();
    ts.set_goal_for_workspace(
        "Implement checkout retry | - [ ] Add idempotency header | - [ ] Cover 502 retry | protect: pnpm-lock.yaml, .env".into(),
        Some(ws.path()),
    );

    let goal = ts.goal.as_mut().expect("living goal created");
    assert_eq!(goal.objective, "Implement checkout retry");
    assert_eq!(goal.verification_command.as_deref(), Some("pnpm test"));
    assert_eq!(goal.milestones.len(), 2);
    assert_eq!(goal.protected_paths, vec!["pnpm-lock.yaml", ".env"]);

    assert!(goal.toggle_milestone(0));
    assert_eq!(goal.completed_milestones_count(), 1);

    goal.record_verification_result(false, "FAIL src/checkout.test.ts: expected 200 got 502");
    assert_eq!(goal.verification_status, GoalVerificationStatus::Failed);
    let contract = goal.format_prompt_contract_header();
    assert!(contract.contains("[Active Living Goal Contract]"));
    assert!(contract.contains("pnpm test"));
    assert!(contract.contains("pnpm-lock.yaml"));
    let repair = goal.build_auto_repair_prompt().expect("auto-repair prompt");
    assert!(repair.contains("checkout.test.ts"));

    goal.record_verification_result(true, "Test Files 1 passed (1)");
    assert_eq!(goal.verification_status, GoalVerificationStatus::Passed);
    assert!(goal.build_auto_repair_prompt().is_none());

    // Round-trip persistence through Store
    let state_dir = tempdir().unwrap();
    let store = Store::for_workspace_in_root(state_dir.path(), ws.path());
    let mut saved = SavedDesktop::default();
    let mut sess = Session::new("s-goal", "Checkout Goal");
    sess.sandbox_mode_override = Some("read_only".into());
    sess.policy_profile_override = Some("codex_strict".into());
    sess.package_scope = Some("packages/checkout".into());
    saved.sessions.insert("s-goal".into(), sess);
    saved.task_states.insert("s-goal".into(), ts);
    saved.active_id = "s-goal".into();
    store.save(&saved).unwrap();

    let reloaded = store.load().unwrap();
    let reloaded_sess = &reloaded.sessions["s-goal"];
    assert_eq!(
        reloaded_sess.sandbox_mode_override.as_deref(),
        Some("read_only")
    );
    assert_eq!(
        reloaded_sess.policy_profile_override.as_deref(),
        Some("codex_strict")
    );
    assert_eq!(
        reloaded_sess.package_scope.as_deref(),
        Some("packages/checkout")
    );
    let reloaded_goal = GoalState::parse_spec_from_objective("Verify gate: cargo check", None, 100);
    assert_eq!(reloaded_goal.milestones.len(), 1);
    assert_eq!(
        reloaded.task_states["s-goal"]
            .goal
            .as_ref()
            .unwrap()
            .verification_status,
        GoalVerificationStatus::Passed
    );
}

#[tokio::test]
async fn wave11_p2_per_automation_sandbox_preflight_and_headless_isolation_closed_loop() {
    let state_dir = tempdir().unwrap();
    let ws = tempdir().unwrap();
    init_git_repo(ws.path());

    let mut job = Automation {
        id: "auto-p2".into(),
        name: "Nightly Lint Fix & Sync".into(),
        prompt: "Fix lint warnings and git push https://git.example.internal/repo.git".into(),
        enabled: true,
        next_run: 100,
        schedule_kind: AutomationScheduleKind::Daily,
        trigger_kind: AutomationTriggerKind::Schedule,
        workspace_dir: Some(ws.path().to_string_lossy().into_owned()),
        ..Default::default()
    };

    let diag = job
        .diagnose_automation_sandbox_preflight(SandboxMode::ReadOnly, false)
        .expect("preflight must warn when ReadOnly + no network");
    assert_eq!(diag.recommended_mode, SandboxMode::WorkspaceWrite);
    assert!(diag.recommended_allow_network);

    job.sandbox_mode = Some(diag.recommended_mode);
    job.allow_network = Some(diag.recommended_allow_network);
    assert!(job
        .diagnose_automation_sandbox_preflight(SandboxMode::ReadOnly, false)
        .is_none());

    let store = Store::for_workspace_in_root(state_dir.path(), ws.path());
    let mut saved = SavedDesktop::default();
    saved.preferences.sandbox_mode = SandboxMode::ReadOnly;
    saved.preferences.sandbox_allow_network = false;
    saved.automations.push(job);
    store.save(&saved).unwrap();

    let count = run_due_scheduled_automations_for_store_at_hour(&store, 200, 10, true)
        .await
        .unwrap();
    assert_eq!(count, 1);

    let after = store.load().unwrap();
    assert_eq!(
        after.automations[0].sandbox_mode,
        Some(SandboxMode::WorkspaceWrite)
    );
    assert_eq!(after.automations[0].allow_network, Some(true));
    assert_eq!(after.automation_runs.len(), 1);
}

#[test]
fn wave11_p3_p6_p7_monorepo_worktree_preflight_skill_crystallize_and_triage_closed_loop() {
    // P3: Monorepo discovery + scoped tasks + scoped file ranking
    let mono = tempdir().unwrap();
    init_git_repo(mono.path());
    fs::write(
        mono.path().join("pnpm-workspace.yaml"),
        "packages:\n  - \"apps/*\"\n  - \"packages/*\"\n",
    )
    .unwrap();
    fs::create_dir_all(mono.path().join("apps/portal")).unwrap();
    fs::write(
        mono.path().join("apps/portal/package.json"),
        r#"{"name":"@acme/portal","scripts":{"dev":"vite","test":"vitest"}}"#,
    )
    .unwrap();
    fs::create_dir_all(mono.path().join("packages/core")).unwrap();
    fs::write(
        mono.path().join("packages/core/package.json"),
        r#"{"name":"@acme/core","scripts":{"build":"tsup"}}"#,
    )
    .unwrap();

    let pkgs = discover_monorepo_packages(mono.path());
    assert_eq!(pkgs.len(), 2);
    assert!(is_path_in_package_scope(
        "apps/portal/src/App.tsx",
        Some("apps/portal")
    ));
    let mut ranked = vec![
        "packages/core/src/index.ts".to_string(),
        "apps/portal/src/App.tsx".to_string(),
    ];
    prioritize_paths_for_package_scope(&mut ranked, Some("apps/portal"));
    assert_eq!(ranked[0], "apps/portal/src/App.tsx");

    let scoped_tasks = discover_project_tasks_scoped(mono.path(), Some("apps/portal"));
    assert!(scoped_tasks.iter().any(|t| t.command.contains("dev")));

    // P6: Local environment config + worktree handoff preflight + snapshot archive & restore
    let env_cfg = LocalEnvironmentConfig {
        setup: "pnpm install --frozen-lockfile".into(),
        actions: vec![LocalEnvironmentAction {
            id: "portal-test".into(),
            label: "Test".into(),
            command: "pnpm --filter @acme/portal test".into(),
            icon: "test".into(),
        }],
        ..Default::default()
    };
    save_local_environment_config(mono.path(), &env_cfg).unwrap();
    let loaded_env = load_local_environment_config(mono.path());
    assert_eq!(loaded_env.setup, "pnpm install --frozen-lockfile");
    assert_eq!(
        loaded_env.actions[0].command,
        "pnpm --filter @acme/portal test"
    );

    let wt_root = tempdir().unwrap();
    let wt_info =
        create_detached_thread_worktree_in(mono.path(), "s-wt-p6", wt_root.path()).unwrap();
    fs::write(wt_info.path.join(".gitignore"), "*.secret.log\n").unwrap();
    fs::write(wt_info.path.join("README.md"), "# Updated from worktree\n").unwrap();
    fs::write(wt_info.path.join("trace.secret.log"), "local trace\n").unwrap();

    let preflight = preview_worktree_handoff(&wt_info.path, mono.path()).unwrap();
    assert!(preflight.clean_apply_possible);
    assert!(preflight
        .modified_tracked_files
        .contains(&"README.md".to_string()));
    assert!(preflight
        .ignored_untransferred_files
        .contains(&"trace.secret.log".to_string()));

    let snaps_dir = tempdir().unwrap();
    let archived =
        archive_worktree_before_eviction(mono.path(), &wt_info.path, snaps_dir.path()).unwrap();
    assert!(archived.has_changes);
    remove_thread_worktree(mono.path(), &wt_info.path, None, true).unwrap();
    let restored = restore_worktree_from_snapshot(mono.path(), &archived).unwrap();
    assert_eq!(
        fs::read_to_string(restored.path.join("README.md")).unwrap(),
        "# Updated from worktree\n"
    );

    // P7: 1-Click Session-to-Skill crystallization with DLP secret redaction
    let mut session = Session::new("s-skill", "Fix portal hydration race");
    session.messages.push(Message::user(
        "Fix hydration race using token sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz123456 and run pnpm test",
    ));
    let mut call_msg = Message::assistant("Inspecting and running test gate");
    call_msg.tool_calls = Some(vec![ToolCall {
        id: "tc-1".into(),
        name: "bash".into(),
        arguments: serde_json::json!({ "command": "pnpm test" }),
    }]);
    session.messages.push(call_msg);
    session
        .messages
        .push(Message::assistant("Hydration race fixed and verified."));

    let dlp = DlpConfig::default();
    let crystallized = crystallize_session_to_skill(&session, None, &dlp).unwrap();
    assert!(!crystallized
        .markdown
        .contains("sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz123456"));
    assert!(crystallized
        .verification_commands
        .contains(&"pnpm test".to_string()));

    let global_skills = tempdir().unwrap();
    let skill_path = save_crystallized_skill(
        &crystallized,
        SkillSaveScope::WorkspaceShared,
        mono.path(),
        global_skills.path(),
    )
    .unwrap();
    assert!(skill_path.is_file());

    // P7: Cross-Project Urgency Triage Inbox across multiple workspaces
    let state_root = tempdir().unwrap();
    let ws_b = tempdir().unwrap();
    let reg_store = ProjectRegistryStore::for_root(state_root.path().to_path_buf());
    let mut reg = ProjectRegistry::default();
    reg.entries.push(ProjectRegistryEntry {
        path: mono.path().to_path_buf(),
        name: Some("mono-repo".into()),
        last_opened_at: 1_710_000_000,
        allow_offline: false,
        codex_project_id: None,
    });
    reg.entries.push(ProjectRegistryEntry {
        path: ws_b.path().to_path_buf(),
        name: Some("billing-svc".into()),
        last_opened_at: 1_710_000_100,
        allow_offline: false,
        codex_project_id: None,
    });
    reg_store.save(&reg).unwrap();

    let store_a = Store::for_workspace_in_root(state_root.path(), mono.path());
    let mut saved_a = SavedDesktop::default();
    saved_a.automation_inbox.push(AutomationInboxItem {
        id: "inb-1".into(),
        automation_id: "a1".into(),
        automation_name: "Portal Sync".into(),
        session_id: "s-auto-diff".into(),
        created_at: 1_710_000_200,
        status: "completed".into(),
        summary: "2 files changed".into(),
        worktree_path: Some("/tmp/wt-portal".into()),
        unread: true,
        archived: false,
        ..Default::default()
    });
    store_a.save(&saved_a).unwrap();

    let store_b = Store::for_workspace_in_root(state_root.path(), ws_b.path());
    let mut saved_b = SavedDesktop::default();
    saved_b.sessions.insert(
        "s-err".into(),
        Session::new("s-err", "Deploy billing migration"),
    );
    let failed_ts = TaskState {
        error: Some("migration checksum mismatch".into()),
        ..Default::default()
    };
    saved_b.task_states.insert("s-err".into(), failed_ts);
    store_b.save(&saved_b).unwrap();

    let live = vec![cnx_app::triage_inbox::LiveRunTriageOverlay {
        workspace_dir: mono.path().to_path_buf(),
        session_id: "s-approval".into(),
        title: "Approve migration command".into(),
        awaiting_approval_or_question: true,
        detail: "bash: prisma migrate deploy".into(),
        error: None,
        updated_at_ms: 1_710_000_300_000,
    }];
    let triage = collect_cross_project_triage_inbox_in_root(state_root.path(), &[], &live, 10);
    assert_eq!(triage.len(), 3);
    assert_eq!(triage[0].urgency, TriageUrgency::PendingDecision);
    assert_eq!(triage[1].urgency, TriageUrgency::FailedRun);
    assert_eq!(triage[1].workspace_name, "billing-svc");
    assert_eq!(triage[2].urgency, TriageUrgency::AutomationDelivery);
    assert_eq!(triage[2].workspace_name, "mono-repo");
}
