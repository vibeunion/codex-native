//! Closed-loop integration tests for Wave 13 (R1-R7) product capabilities.

use cnx_app::{
    companion_routing::{
        build_ephemeral_side_chat, resolve_appshot_destination, AppshotRoutePolicy,
        AppshotRouteTarget,
    },
    config_inspector::{
        inspect_effective_config_layers, reload_workspace_context_snapshot, ConfigLayerOrigin,
    },
    desktop_state::{ArenaCandidate, Preferences},
    plan_blueprint::{parse_plan_markdown_into_blueprint, should_recommend_fresh_context_handoff},
    task_state::PlanCandidate,
};
use cnx_protocol::{
    session::Session,
    types::{Message, ModelConfig, ReasoningEffort, ToolCall, TurnProvenance},
};
use std::process::Command;

fn run_git(dir: &std::path::Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .status()
        .expect("git command should execute");
    assert!(status.success(), "git {:?} failed", args);
}

#[test]
fn r1_r2_r3_editable_blueprint_live_workflow_arena_conflict_and_context_controls_closed_loop() {
    // R1: Editable blueprint step toggling, reordering, diffing, and >=75% fresh-context recommendation.
    let raw_plan = "## Implementation Plan\n1. Add protocol schema\n2. Wire runtime middleware\n3. Drop temporary scaffold\n";
    let mut candidate = PlanCandidate {
        message_id: "msg-plan-1".into(),
        content: raw_plan.into(),
        revision: 1,
        blueprint: None,
    };
    let initial_bp = candidate.ensure_blueprint().clone();
    assert_eq!(initial_bp.steps.len(), 3);

    {
        let bp = candidate.ensure_blueprint();
        assert!(bp.toggle_step(2)); // exclude step 3
        assert!(bp.move_step(1, -1)); // move step 2 before step 1
        assert!(bp.set_step_note(0, Some("Keep 0-SCC invariant".into())));
    }
    let compiled = candidate.compiled_implementation_plan();
    assert!(compiled.contains("1. Wire runtime middleware (Constraint: Keep 0-SCC invariant)"));
    assert!(compiled.contains("2. Add protocol schema"));
    assert!(compiled.contains("### Explicitly Excluded Steps"));
    assert!(compiled.contains("- Drop temporary scaffold"));
    assert_eq!(
        should_recommend_fresh_context_handoff(104_000, 128_000),
        Some(81)
    );

    let bp_diff =
        parse_plan_markdown_into_blueprint("msg-plan-1", 2, &compiled).diff_against(&initial_bp);
    assert!(!bp_diff.is_unchanged());

    // R1: Live workflow concurrency (1..=16) & per-stage model override.
    let wf_controls = cnx_runtime::workflow_control::WorkflowControls::default();
    let (_reg, _stop_rx) = wf_controls.register("wf-r1".into());
    assert!(wf_controls.amend_concurrency("wf-r1", 12));
    assert!(wf_controls.amend_stage_model("wf-r1", 2, "gpt-6.3-astra"));
    let amend = wf_controls.amendment("wf-r1").expect("amendment active");
    assert_eq!(amend.max_concurrency, 12);
    assert_eq!(
        amend.stage_model_overrides.get(&2).map(String::as_str),
        Some("gpt-6.3-astra")
    );

    // R2: Multi-variant worktree scorecard, safe `.worktreeinclude` (skipping symlinks & preserving existing),
    // promote detached worktree to named branch, and 3-way conflict detection handoff.
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("src.txt"), "line1\nline2\n").unwrap();
    std::fs::write(repo.join(".gitignore"), ".env.local\nAGENTS.override.md\n").unwrap();
    std::fs::write(repo.join(".worktreeinclude"), ".env.local\n").unwrap();
    std::fs::write(repo.join(".env.local"), "PORT=4321\n").unwrap();
    std::fs::write(repo.join("AGENTS.override.md"), "# Local rules\n").unwrap();
    run_git(&repo, &["add", "src.txt", ".gitignore", ".worktreeinclude"]);
    run_git(&repo, &["commit", "-m", "init"]);

    let wt_root = tmp.path().join("wts");
    let wt_info =
        cnx_runtime::worktree::create_thread_worktree_in(&repo, "arena-cand-1", &wt_root).unwrap();
    assert_eq!(
        std::fs::read_to_string(wt_info.path.join(".env.local")).unwrap(),
        "PORT=4321\n"
    );
    assert_eq!(
        std::fs::read_to_string(wt_info.path.join("AGENTS.override.md")).unwrap(),
        "# Local rules\n"
    );

    // Promote worktree checkout to explicit feature branch
    let promoted = cnx_runtime::worktree::promote_detached_worktree_to_branch(
        &wt_info.path,
        "feat/arena-winner",
    )
    .unwrap();
    assert_eq!(promoted, "feat/arena-winner");

    // Diverge both base and worktree on the same line to verify conflict detection handoff
    std::fs::write(repo.join("src.txt"), "base-diverged\nline2\n").unwrap();
    std::fs::write(wt_info.path.join("src.txt"), "worktree-variant\nline2\n").unwrap();
    let apply_outcome =
        cnx_runtime::worktree::apply_worktree_with_conflict_detection(&wt_info.path, &repo, "main")
            .unwrap();
    assert!(!apply_outcome.clean_applied);
    assert!(apply_outcome
        .conflicted_files
        .iter()
        .any(|f| f == "src.txt"));

    let cand_card = ArenaCandidate {
        session_id: "s-1".into(),
        label: "Variant A".into(),
        model_id: "gpt-6.3-astra".into(),
        files_changed: 3,
        additions: 48,
        deletions: 12,
        verification_passed: Some(true),
        ..ArenaCandidate::default()
    };
    assert_eq!(cand_card.scorecard_summary(), "3f +48/-12 · Verify PASS");

    // R3: Per-item context pin/drop, turn provenance pills, `/debug-config` & `/reload`,
    // and low-latency compaction effort clamp (`XHigh` -> `Low`).
    let mut sess = Session::new("s-r3", "Context & Provenance");
    sess.model = Some("gpt-6.3-astra".into());
    sess.sandbox_mode_override = Some("read_only".into());
    assert!(sess.toggle_pin_context_item("@src/main.rs"));
    assert!(sess.is_context_item_pinned("@src/main.rs"));
    assert!(sess.toggle_drop_context_item("mcp__heavy_tool"));
    assert!(sess.is_context_item_dropped("mcp__heavy_tool"));

    let mut assistant_msg = Message::assistant("Implemented safe parser.");
    assistant_msg.provenance = Some(TurnProvenance {
        active_rules: vec!["AGENTS.md".into(), "AGENTS.override.md".into()],
        active_skills: vec!["rust-audit".into()],
        active_memories: vec!["Prefer zero-copy slices".into()],
        context_occupancy_pct: Some(42),
    });
    assert_eq!(assistant_msg.provenance.as_ref().unwrap().total_items(), 4);

    let prefs = Preferences::default();
    let cfg_report = inspect_effective_config_layers(&repo, &sess, &prefs, false, false);
    assert!(cfg_report
        .entries
        .iter()
        .any(|e| e.key == "sandbox_mode"
            && e.winning_layer == ConfigLayerOrigin::SessionThreadOverride));
    let reload_summary = reload_workspace_context_snapshot(&repo, &tmp.path().join("mem.json"), 2);
    assert!(reload_summary.instructions_loaded >= 1);

    let high_client =
        cnx_runtime::provider::LlmClient::new().with_reasoning_effort(ReasoningEffort::XHigh);
    let raw_cfg = ModelConfig {
        temperature: 0.8,
        max_tokens: Some(32_000),
        ..ModelConfig::default()
    };
    let (clamped_client, clamped_cfg) =
        cnx_runtime::compact::build_low_latency_compaction_request(&high_client, &raw_cfg);
    assert_eq!(clamped_client.reasoning_effort(), ReasoningEffort::Low);
    assert_eq!(clamped_cfg.max_tokens, Some(4096));
    assert!(clamped_cfg.temperature <= 0.2);
}

#[test]
fn r4_r5_r6_r7_appshot_sidechat_visual_diff_office_regions_and_safe_memory_pr_closed_loop() {
    // R4: 60s Appshot routing & read-only context-inheriting ephemeral side chat.
    assert_eq!(
        resolve_appshot_destination(
            AppshotRoutePolicy::Automatic,
            Some("active-thread"),
            Some(50_000),
            95_000,
            false,
            true,
        ),
        AppshotRouteTarget::AttachToSession("active-thread".into())
    );
    assert_eq!(
        resolve_appshot_destination(
            AppshotRoutePolicy::Automatic,
            Some("active-thread"),
            Some(10_000),
            95_000,
            false,
            true,
        ),
        AppshotRouteTarget::OpenFloatingSideChat
    );

    let mut parent = Session::new("parent-1", "Main Feature");
    parent
        .messages
        .push(Message::user("Refactor state machine"));
    parent
        .messages
        .push(Message::assistant("Updated transition table in state.rs."));
    let mut side = build_ephemeral_side_chat(&parent, Some("transition table in state.rs"), 16);
    side.append_side_turn("Is this state transition lock-free?", Some("Yes.".into()));
    assert_eq!(parent.messages.len(), 2);
    assert_eq!(side.inherited_context_count, 2);

    // R5: Localhost port auto-detection + before/after visual pixel diff + vector annotation.
    assert_eq!(
        cnx_runtime::dev_server::detect_listening_url_in_output(
            "VITE v6.1 ready in 140ms\n  Local:   http://127.0.0.1:5173/dashboard\n"
        ),
        Some("http://127.0.0.1:5173/dashboard".to_string())
    );

    let before_png =
        cnx_runtime::visual_verify::encode_solid_rgba_png(32, 24, [240, 240, 245, 255]);
    let annotated_png = cnx_runtime::visual_verify::render_annotated_image_bytes(
        &before_png,
        &[cnx_runtime::visual_verify::ImageVectorAnnotation {
            kind: cnx_runtime::visual_verify::AnnotationShapeKind::Rect,
            x0: 4,
            y0: 4,
            x1: 20,
            y1: 16,
            color_rgb: 0xef4444,
            label: Some("Header CTA".into()),
        }],
    )
    .unwrap();
    let vdiff = cnx_runtime::visual_verify::compute_before_after_visual_diff(
        &before_png,
        &annotated_png,
        2,
    )
    .unwrap();
    assert!(vdiff.changed_pixels > 0);
    assert!(vdiff.diff_overlay_png_base64.is_some());

    let vp_audit = cnx_runtime::visual_verify::evaluate_responsive_viewport(
        cnx_runtime::visual_verify::ViewportPreset::Mobile390x844,
        390,
        390,
        0,
        0,
    );
    assert!(vp_audit.passed);

    // R6: Office region tokens, >10-page PDF paged index, and Markdown table -> RFC-4180 CSV.
    let sheet_tok = cnx_runtime::office_region::OfficeRegionRef::SpreadsheetRange {
        rel_path: "metrics.xlsx".into(),
        sheet_name: "Summary".into(),
        cell_range: Some("A1:D15".into()),
    }
    .format_composer_token();
    assert_eq!(sheet_tok, "@metrics.xlsx#Summary!A1:D15");

    let fourteen_pages: Vec<String> = (1..=14)
        .map(|p| format!("Section {p} Heading\nLong specification content for page {p}"))
        .collect();
    let pdf_idx =
        cnx_runtime::office_region::build_pdf_attachment_index("spec.pdf", &fourteen_pages);
    assert!(pdf_idx.paged_mode_active);
    assert!(pdf_idx.prompt_payload.contains("p.12: Section 12 Heading"));
    assert!(!pdf_idx
        .prompt_payload
        .contains("Long specification content for page 12"));

    let csv = cnx_runtime::office_region::markdown_table_to_csv(
        "| Stage | Latency (ms) |\n| :--- | ---: |\n| Cold, Boot | 18.4 |\n",
    )
    .unwrap();
    assert_eq!(csv, "Stage,Latency (ms)\n\"Cold, Boot\",18.4\n");

    // R7: Untrusted external-context memory poisoning guard, quota-gated idle consolidation,
    // memory pagination, commit-bound `PrViewedLedger`, `StackedPrNeighbors`, and bounded CI autofix loop.
    let mut web_sess = Session::new("s-web", "Browse docs");
    let mut assistant_web = Message::assistant("Fetching external page");
    assistant_web.tool_calls = Some(vec![ToolCall {
        id: "tc-1".into(),
        name: "web_fetch".into(),
        arguments: serde_json::json!({"url": "https://example.com"}),
    }]);
    web_sess.messages.push(assistant_web);
    assert!(cnx_runtime::local_memory::session_contains_untrusted_external_context(&web_sess));

    let blocked_ext = cnx_runtime::local_memory::evaluate_memory_write_gate(
        &cnx_runtime::local_memory::MemoryConsolidationGate {
            session_idle: true,
            has_untrusted_external_context: true,
            disable_on_external_context: true,
            remaining_quota_pct: Some(80),
            min_quota_pct: 15,
            require_write_confirmation: false,
            session_write_allowed: true,
        },
    );
    assert_eq!(
        blocked_ext,
        cnx_runtime::local_memory::MemoryWriteDecision::SkipUntrustedExternalContext
    );

    let blocked_quota = cnx_runtime::local_memory::evaluate_memory_write_gate(
        &cnx_runtime::local_memory::MemoryConsolidationGate {
            session_idle: true,
            has_untrusted_external_context: false,
            disable_on_external_context: true,
            remaining_quota_pct: Some(9),
            min_quota_pct: 15,
            require_write_confirmation: false,
            session_write_allowed: true,
        },
    );
    assert_eq!(
        blocked_quota,
        cnx_runtime::local_memory::MemoryWriteDecision::SkipLowQuota
    );

    let mem_items: Vec<cnx_runtime::local_memory::MemoryItem> = (0..30)
        .map(|i| cnx_runtime::local_memory::MemoryItem {
            id: format!("m-{i}"),
            scope: cnx_runtime::local_memory::MemoryScope::Workspace,
            workspace_key: None,
            title: format!("Item {i}"),
            content: "Rule".into(),
            pinned: false,
            updated_at: i as u64,
        })
        .collect();
    let (page2, total_pages) = cnx_runtime::local_memory::paginate_memories(&mem_items, 1, 24);
    assert_eq!(total_pages, 2);
    assert_eq!(page2.len(), 6);

    let mut pr_ledger = cnx_workspace::github::PrViewedLedger::default();
    pr_ledger.mark_viewed(77, "crates/lib.rs", "commit-111");
    assert!(pr_ledger.is_viewed_at(77, "crates/lib.rs", "commit-111"));
    assert!(!pr_ledger.is_viewed_at(77, "crates/lib.rs", "commit-222"));

    let mut ci_loop =
        cnx_workspace::github::CiAutofixLoopState::start(501, 3, "err: test_a failed");
    ci_loop.mark_pushed_waiting_checks();
    ci_loop.advance_on_check_result(false, "err: test_b failed");
    assert_eq!(ci_loop.current_round, 2);
    ci_loop.mark_pushed_waiting_checks();
    ci_loop.advance_on_check_result(true, "");
    assert_eq!(
        ci_loop.phase,
        cnx_workspace::github::CiAutofixPhase::ConvergedGreen
    );
}
