use cnx_app::crash_sentinel::{
    acknowledge_safe_mode_recovery_in_root, enter_safe_mode_in_root, mark_clean_shutdown_in_root,
    mark_startup_begin_in_root,
};
use cnx_app::desktop_state::{
    cleanup_projects_data_in_root, BulkProjectCleanupOptions, Preferences, ProjectRegistry,
    ProjectRegistryStore, SavedDesktopMeta, SessionSummary,
};
use cnx_app::review::{self, ReviewMode};
use cnx_app::task_state::{QueuedPromptItem, QueuedPromptMode, TaskState};
use cnx_runtime::agent::middleware::doom_loop::{DoomLoopTracker, LoopStagnationSignal};
use cnx_runtime::mcp::{rank_tool_catalog_bm25, UnifiedToolCatalogEntry, UnifiedToolSearchTool};
use cnx_runtime::{
    build_quota_pause_schedule, clear_session_virtual_cursor, design_audit,
    evaluate_auto_approval_review, inspect_session_virtual_cursor, next_numbered_fork_title,
    validate_subagent_profile_inline, wrap_tool_approvals_with_auto_reviewer,
    ApprovalsReviewerMode, AutoReviewVerdict, ReplyLanguage, Tool, ToolApprovalRequest, ToolCall,
    WorkbenchMode,
};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::sync::{Arc, Mutex};

#[test]
fn q1_q2_quota_pause_stagnation_breaker_and_auto_reviewer_closed_loop() {
    // Q1-A: Zero-progress read-only repetition, ping-pong edit loop, and policy fast-fail
    let mut tracker = DoomLoopTracker::default();
    let ro_args = json!({"path": "src/service.rs"});
    assert_eq!(
        tracker.record_detailed("read_file", &ro_args, false, "pub struct Service;"),
        LoopStagnationSignal::None
    );
    assert_eq!(
        tracker.record_detailed("read_file", &ro_args, false, "pub struct Service;"),
        LoopStagnationSignal::None
    );
    assert_eq!(
        tracker.record_detailed("read_file", &ro_args, false, "pub struct Service;"),
        LoopStagnationSignal::WarnReadonlyNoProgress(3)
    );
    assert_eq!(
        tracker.record_detailed("read_file", &ro_args, false, "pub struct Service;"),
        LoopStagnationSignal::StopReadonlyNoProgress(4)
    );

    let mut policy_tracker = DoomLoopTracker::default();
    let deny_out = "Blocked by CodexStrict policy: mutating action denied";
    assert_eq!(
        policy_tracker.record_detailed("bash", &json!({"command": "rm file"}), true, deny_out),
        LoopStagnationSignal::None
    );
    assert_eq!(
        policy_tracker.record_detailed("bash", &json!({"command": "rm file"}), true, deny_out),
        LoopStagnationSignal::StopExplicitPolicyBlock(2)
    );

    // Q1-B: 429 quota window schedule pause countdown and auto-resume lifecycle
    let mut task = TaskState::default();
    task.set_goal_at("Complete multi-module migration".into(), 10_000);
    let schedule = build_quota_pause_schedule(
        "HTTP 429: usage_limit_reached: 5-hour rolling window exhausted. Try again in 2m 30s.",
        20_000,
    )
    .expect("quota schedule");
    assert_eq!(schedule.delay_secs, 150);
    assert!(schedule.auto_resumable);

    task.pause_for_quota_limit(&schedule, true, 20_000);
    assert_eq!(task.goal.as_ref().unwrap().status, "paused_quota_limit");
    assert!(task.goal.as_ref().unwrap().is_paused());
    assert_eq!(
        task.quota_pause.as_ref().unwrap().remaining_secs(50_000),
        120
    );
    assert!(!task.should_auto_resume_quota_pause(169_000));
    assert!(task.should_auto_resume_quota_pause(170_000));
    assert!(task.clear_quota_pause_and_resume(170_000));
    assert_eq!(task.goal.as_ref().unwrap().status, "running");
    assert!(!task.queue_paused);

    // Q2: Opt-in approval risk auto-reviewer & profile validation
    let ws = tempfile::tempdir().unwrap();
    let protected = vec!["config/production.toml".to_string()];
    let safe_verdict = evaluate_auto_approval_review(
        "bash",
        &json!({"command": "cargo test --workspace"}),
        ws.path(),
        &protected,
        Some("Verify test suite"),
    );
    assert!(matches!(
        safe_verdict,
        AutoReviewVerdict::AutoApproveLowRisk { .. }
    ));

    let escalated = evaluate_auto_approval_review(
        "edit_file",
        &json!({"path": "config/production.toml"}),
        ws.path(),
        &protected,
        Some("Verify test suite"),
    );
    assert!(matches!(
        escalated,
        AutoReviewVerdict::EscalateToUser { .. }
    ));

    assert!(validate_subagent_profile_inline(
        "security_auditor",
        &[
            "read_file".into(),
            "grep".into(),
            "mcp__gh__list_prs".into()
        ]
    )
    .is_empty());
    assert!(
        !validate_subagent_profile_inline("bad name!", &["nonexistent_tool".into()]).is_empty()
    );
}

#[tokio::test]
async fn q2_q3_q4_auto_reviewer_channel_dual_mode_and_unified_tool_search_closed_loop() {
    // Q2 async channel auto-approval vs human escalation
    let ws = tempfile::tempdir().unwrap();
    let (human_tx, mut human_rx) = tokio::sync::mpsc::channel::<ToolApprovalRequest>(8);
    let wrapped = wrap_tool_approvals_with_auto_reviewer(
        Some(human_tx),
        ApprovalsReviewerMode::AutoReview,
        ws.path().to_path_buf(),
        vec!["secrets/keys.json".into()],
        Some("Run tests".into()),
    )
    .unwrap();

    // Low-risk cargo test is auto-approved without hitting human_rx
    let (dec_tx1, dec_rx1) = tokio::sync::oneshot::channel();
    wrapped
        .send(ToolApprovalRequest {
            call: ToolCall {
                id: "tc-safe".into(),
                name: "bash".into(),
                arguments: json!({"command": "cargo test --lib"}),
            },
            reason: "Execute command".into(),
            approval_key: "bash:cargo test".into(),
            decision: dec_tx1,
        })
        .await
        .unwrap();
    let auto_decision = dec_rx1.await.unwrap();
    assert_eq!(
        auto_decision,
        cnx_policy::runtime::ToolApprovalDecision::AllowOnce
    );
    assert!(human_rx.try_recv().is_err());

    // Protected path write is escalated to human_rx
    let (dec_tx2, _dec_rx2) = tokio::sync::oneshot::channel();
    wrapped
        .send(ToolApprovalRequest {
            call: ToolCall {
                id: "tc-prot".into(),
                name: "write_file".into(),
                arguments: json!({"path": "secrets/keys.json"}),
            },
            reason: "Write file".into(),
            approval_key: "write:secrets/keys.json".into(),
            decision: dec_tx2,
        })
        .await
        .unwrap();
    let escalated_req = human_rx.recv().await.expect("escalated to human channel");
    assert!(escalated_req.reason.contains("[Auto-Review Escalated:"));

    // Q3: WorkbenchMode & decoupled ReplyLanguage directives
    let mut prefs = Preferences::default();
    assert_eq!(prefs.workbench_mode, WorkbenchMode::Coding);
    assert_eq!(prefs.reply_language, ReplyLanguage::FollowUi);
    prefs.workbench_mode = WorkbenchMode::OfficeResearch;
    prefs.reply_language = ReplyLanguage::Chinese;
    assert!(prefs
        .workbench_mode
        .system_prompt_directive()
        .unwrap()
        .contains("OFFICE & RESEARCH"));
    assert!(prefs
        .reply_language
        .system_prompt_directive(false)
        .unwrap()
        .contains("Simplified Chinese"));

    // Q4: Unified BM25 ranked tool_search across MCP, plugin, and builtin tools
    let catalog = vec![
        UnifiedToolCatalogEntry {
            name: "mcp__db__run_sql_query".into(),
            source_group: "Database Server".into(),
            category: "mcp".into(),
            description: "Execute read-only SQL select query".into(),
            schema_json: json!({"type": "object", "properties": {"sql_statement": {"type": "string"}}}),
        },
        UnifiedToolCatalogEntry {
            name: "plugin__analytics__export_chart".into(),
            source_group: "Analytics Plugin".into(),
            category: "plugin".into(),
            description: "Render metric chart from dataset".into(),
            schema_json: json!({"type": "object", "properties": {"dataset_id": {"type": "string"}}}),
        },
    ];
    let ranked = rank_tool_catalog_bm25(&catalog, "sql_statement select", 5);
    assert_eq!(ranked[0].1.name, "mcp__db__run_sql_query");

    let active_set = Arc::new(Mutex::new(HashSet::new()));
    let search_tool = UnifiedToolSearchTool::new(
        catalog,
        Arc::clone(&active_set),
        "Database Server, Analytics Plugin".into(),
    );
    let out = search_tool
        .execute(json!({"query": "export chart dataset_id", "category": "plugin"}))
        .await
        .unwrap();
    assert!(out.contains("plugin__analytics__export_chart"));
    assert!(active_set
        .lock()
        .unwrap()
        .contains("plugin__analytics__export_chart"));
}

#[tokio::test]
async fn q5_q6_q7_safe_git_hunk_rewind_design_audit_virtual_cursor_and_lifecycle_closed_loop() {
    // Q5-A: Zero-filter safe Git review + staged single-hunk discard
    let repo = tempfile::tempdir().unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "test@local.dev"][..],
        &["config", "user.name", "Tester"][..],
    ] {
        assert!(std::process::Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success());
    }
    let marker = repo.path().join("filter_triggered.txt");
    let evil_cmd = format!("sh -c 'echo HIT > {}'", marker.display());
    assert!(std::process::Command::new("git")
        .args(["config", "diff.custom.textconv", &evil_cmd])
        .current_dir(repo.path())
        .status()
        .unwrap()
        .success());
    fs::write(repo.path().join(".gitattributes"), "*.rs diff=custom\n").unwrap();
    fs::write(
        repo.path().join("lib.rs"),
        "fn alpha() -> i32 {\n    1\n}\n\nfn beta() -> i32 {\n    2\n}\n",
    )
    .unwrap();
    assert!(std::process::Command::new("git")
        .args(["add", "."])
        .current_dir(repo.path())
        .status()
        .unwrap()
        .success());
    assert!(std::process::Command::new("git")
        .args(["commit", "-qm", "init"])
        .current_dir(repo.path())
        .status()
        .unwrap()
        .success());

    fs::write(
        repo.path().join("lib.rs"),
        "fn alpha() -> i32 {\n    10\n}\n\nfn beta() -> i32 {\n    2\n}\n",
    )
    .unwrap();
    let snap = review::snapshot(repo.path(), ReviewMode::Unstaged, Some("lib.rs".into()))
        .await
        .unwrap();
    assert!(!marker.exists(), "gitattributes textconv must never run");
    let hunks = review::parse_unified_diff(&snap.diff);
    assert_eq!(hunks.len(), 1);
    let patch = review::build_hunk_patch("lib.rs", &hunks[0]);

    // Stage the hunk, then 1-click discard_staged_hunk from both index and working tree
    review::apply_hunk_patch(repo.path(), &patch, true, false)
        .await
        .unwrap();
    let staged_snap = review::snapshot(repo.path(), ReviewMode::Staged, Some("lib.rs".into()))
        .await
        .unwrap();
    assert!(staged_snap.diff.contains("+    10"));

    review::discard_staged_hunk(repo.path(), &patch)
        .await
        .unwrap();
    let after_staged = review::snapshot(repo.path(), ReviewMode::Staged, None)
        .await
        .unwrap();
    let after_unstaged = review::snapshot(repo.path(), ReviewMode::Unstaged, None)
        .await
        .unwrap();
    assert!(after_staged.files.is_empty());
    assert!(after_unstaged.files.is_empty());

    // Q5-B: Rewind queue trimming & auto-numbered fork titles
    let mut ts = TaskState::default();
    ts.queued_prompts.push(QueuedPromptItem {
        id: "q-keep".into(),
        text: "Follow up on m1".into(),
        mode: QueuedPromptMode::AfterTurn,
        skills: vec![],
        files: vec![],
        images: vec![],
        enqueued_after_message_id: Some("m1".into()),
    });
    ts.queued_prompts.push(QueuedPromptItem {
        id: "q-drop".into(),
        text: "Follow up after rewound m3".into(),
        mode: QueuedPromptMode::AfterTurn,
        skills: vec![],
        files: vec![],
        images: vec![],
        enqueued_after_message_id: Some("m3".into()),
    });
    let surviving: HashSet<String> = ["m1".to_string(), "m2".to_string()].into_iter().collect();
    let pruned = ts.prune_queued_prompts_after_rewind(&surviving);
    assert_eq!(pruned, 1);
    assert_eq!(ts.queued_prompts.len(), 1);
    assert_eq!(ts.queued_prompts[0].id, "q-keep");

    let f1 = next_numbered_fork_title("Build pipeline", &["Build pipeline"], false);
    let f2 = next_numbered_fork_title(&f1, &["Build pipeline", &f1], false);
    assert_eq!(f1, "Build pipeline (Fork)");
    assert_eq!(f2, "Build pipeline (Fork #2)");

    // Q6: Design-system & accessibility audit + per-session virtual cursor isolation
    fs::write(
        repo.path().join("Widget.tsx"),
        "<div style=\"color: #aaaaaa; background-color: #ffffff; margin: 13px;\"><img src=\"a.png\" /></div>\n",
    )
    .unwrap();
    let audit =
        design_audit::audit_workspace_design_system(repo.path(), &["Widget.tsx".to_string()], &[]);
    assert!(audit.findings.len() >= 3);
    assert!(design_audit::build_design_fix_prompt(&audit).contains("Widget.tsx"));

    let tool_a = cnx_runtime::tools::desktop::DesktopTool::for_session(repo.path(), "sess-alpha");
    let tool_b = cnx_runtime::tools::desktop::DesktopTool::for_session(repo.path(), "sess-beta");
    tool_a.record_virtual_cursor(
        None,
        120.0,
        240.0,
        cnx_runtime::tools::desktop::MouseButton::Left,
        Some("Simulator".into()),
        true,
    );
    tool_b.record_virtual_cursor(
        None,
        640.0,
        480.0,
        cnx_runtime::tools::desktop::MouseButton::Right,
        Some("Terminal".into()),
        true,
    );
    assert_eq!(
        inspect_session_virtual_cursor("sess-alpha").unwrap().x,
        120.0
    );
    assert_eq!(
        inspect_session_virtual_cursor("sess-beta").unwrap().x,
        640.0
    );
    clear_session_virtual_cursor("sess-alpha");
    clear_session_virtual_cursor("sess-beta");

    // Q7: Crash-loop Safe-Mode sentinel & bulk project data cleanup
    let state_dir = tempfile::tempdir().unwrap();
    let _ = mark_startup_begin_in_root(state_dir.path(), 10);
    let second = mark_startup_begin_in_root(state_dir.path(), 20);
    assert!(second.safe_mode_recommended);
    let safe = enter_safe_mode_in_root(state_dir.path());
    assert!(safe.safe_mode_active);
    let ack = acknowledge_safe_mode_recovery_in_root(state_dir.path());
    assert!(!ack.safe_mode_active);
    let clean = mark_clean_shutdown_in_root(state_dir.path(), 30);
    assert_eq!(clean.consecutive_unclean_starts, 0);

    let proj_del = state_dir.path().join("old-proj");
    fs::create_dir_all(&proj_del).unwrap();
    let reg_store = ProjectRegistryStore::for_root(state_dir.path().to_path_buf());
    let mut reg = ProjectRegistry::default();
    reg.upsert(proj_del.clone(), Some("Old Proj".into()), None, 100);
    reg_store.save(&reg).unwrap();
    let mut meta = SavedDesktopMeta::default();
    meta.session_summaries.insert(
        "s-old".into(),
        SessionSummary {
            id: "s-old".into(),
            title: "Old Thread".into(),
            cwd: Some(proj_del.to_string_lossy().to_string()),
            ..Default::default()
        },
    );
    fs::write(
        state_dir.path().join("desktop-state.json"),
        serde_json::to_vec(&meta).unwrap(),
    )
    .unwrap();
    let cleanup = cleanup_projects_data_in_root(
        state_dir.path(),
        std::slice::from_ref(&proj_del),
        BulkProjectCleanupOptions {
            remove_sessions: true,
            remove_managed_worktrees: false,
            remove_caches: true,
        },
    )
    .unwrap();
    assert_eq!(cleanup.removed_projects, 1);
    assert_eq!(cleanup.removed_sessions, 1);
}
