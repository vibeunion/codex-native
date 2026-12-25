//! Regression suite for deterministic v0/v1 -> v2 dirty customer state upgrades.
//!
//! Simulates real OEM customer upgrades from historical unversioned `desktop.json` files
//! polluted with:
//! - `sensenova-6.8-flash-lite` / `https://token.sensenova.cn/v1` in preferences, routing,
//!   project overrides, and persisted session files
//! - Multiple accumulated 0-message, 0-draft `"新建任务"` / `"New Task"` blank skeletons
//! - Legacy `[Auto] `, `[Arena #1/2]`, and `codex_desktop` sessions lacking `initiator`
//! - Legacy `[Steer]:` and `[Doom-Loop Guard]` messages lacking typed `semantic_kind`

use cnx_app::desktop_state::{Store, CURRENT_DESKTOP_STATE_SCHEMA_VERSION};
use cnx_runtime::{MessageSemanticKind, SessionInitiator, SessionLifecycleState, SystemGuardKind};
use tempfile::tempdir;

#[test]
fn dirty_v0_customer_state_upgrades_idempotently_to_v2_and_persists_cleanly() {
    let dir = tempdir().unwrap();
    let ws = dir.path().join("oem-anyong-customer-ws");
    let store = Store::for_workspace_in_root(dir.path(), &ws);
    std::fs::create_dir_all(store.sessions_dir()).unwrap();

    let real_id = "sess-real-user";
    let auto_id = "sess-legacy-auto";
    let arena_id = "sess-legacy-arena";
    let draft_id = "sess-unsent-draft";
    let blank_a = "sess-blank-1";
    let blank_b = "sess-blank-2";

    let real_file = Store::session_filename(real_id);
    let auto_file = Store::session_filename(auto_id);
    let arena_file = Store::session_filename(arena_id);
    let draft_file = Store::session_filename(draft_id);
    let blank_a_file = Store::session_filename(blank_a);
    let blank_b_file = Store::session_filename(blank_b);

    std::fs::write(
        store.sessions_dir().join(&real_file),
        r#"{
            "id":"sess-real-user",
            "title":"修复内网构建报错",
            "created_at":1700000001000,
            "updated_at":1700000005000,
            "model":"sensenova-6.8-flash-lite",
            "model_provider":"ch:legacy::sensenova-6.8-flash-lite",
            "messages":[
                {"id":"m1","role":"user","content":"[Steer]: 先检查日志输出","timestamp":1700000002000},
                {"id":"m2","role":"assistant","content":"[Doom-Loop Guard] Tool `bash` failed 3 consecutive times and paused: exit 1","timestamp":1700000003000}
            ]
        }"#,
    )
    .unwrap();
    std::fs::write(
        store.sessions_dir().join(&auto_file),
        r#"{"id":"sess-legacy-auto","title":"[Auto] 每日巡检","created_at":1700000001000,"updated_at":1700000004000,"messages":[{"id":"m3","role":"user","content":"run","timestamp":1700000004000}]}"#,
    )
    .unwrap();
    std::fs::write(
        store.sessions_dir().join(&arena_file),
        r#"{"id":"sess-legacy-arena","title":"[Arena #1/2] 对比方案","created_at":1700000001000,"updated_at":1700000003000,"messages":[{"id":"m4","role":"user","content":"compare","timestamp":1700000003000}]}"#,
    )
    .unwrap();
    std::fs::write(
        store.sessions_dir().join(&draft_file),
        r#"{"id":"sess-unsent-draft","title":"新建任务","created_at":1700000001000,"updated_at":1700000002000,"messages":[]}"#,
    )
    .unwrap();
    for (bid, bfile, btitle) in [
        (blank_a, &blank_a_file, "新建任务"),
        (blank_b, &blank_b_file, "New Task"),
    ] {
        std::fs::write(
            store.sessions_dir().join(bfile),
            format!(r#"{{"id":"{bid}","title":"{btitle}","created_at":1700000001000,"updated_at":1700000001500,"messages":[]}}"#),
        )
        .unwrap();
    }

    let dirty_desktop_json = serde_json::json!({
        "store_revision": 7,
        "active_id": real_id,
        "preferences": {
            "model": "sensenova-6.8-flash-lite",
            "api_base": "https://token.sensenova.cn/v1",
            "model_routing": {
                "subagent_model": "sensenova-6.8-flash-lite",
                "compact_model": "ch:old::sensenova-6.8-flash",
                "fallback_models": ["sensenova-6.8-flash-lite", "deepseek-v4-flash"]
            }
        },
        "project_overrides": {
            "model": "sensenova-6.8-flash-lite"
        },
        "drafts": {
            draft_id: "尚未发送的半截提示词"
        },
        "session_files": {
            real_id: real_file,
            auto_id: auto_file,
            arena_id: arena_file,
            draft_id: draft_file,
            blank_a: blank_a_file,
            blank_b: blank_b_file
        },
        "session_summaries": {
            real_id: {"id": real_id, "title": "修复内网构建报错", "message_count": 2, "model": "sensenova-6.8-flash-lite", "updated_at": 1700000005000i64},
            auto_id: {"id": auto_id, "title": "[Auto] 每日巡检", "message_count": 1, "updated_at": 1700000004000i64},
            arena_id: {"id": arena_id, "title": "[Arena #1/2] 对比方案", "message_count": 1, "updated_at": 1700000003000i64},
            draft_id: {"id": draft_id, "title": "新建任务", "message_count": 0, "updated_at": 1700000002000i64},
            blank_a: {"id": blank_a, "title": "新建任务", "message_count": 0, "updated_at": 1700000001500i64},
            blank_b: {"id": blank_b, "title": "New Task", "message_count": 0, "updated_at": 1700000001500i64}
        }
    });
    std::fs::write(
        store.path(),
        serde_json::to_vec_pretty(&dirty_desktop_json).unwrap(),
    )
    .unwrap();

    let (meta, active_opt, _, _) = store.load_metadata_and_active().unwrap();
    assert_eq!(
        meta.state_schema_version,
        CURRENT_DESKTOP_STATE_SCHEMA_VERSION
    );
    assert!(!meta.preferences.model.contains("sensenova"));
    assert!(meta
        .preferences
        .api_base
        .as_deref()
        .is_none_or(|u| !u.contains("sensenova")));
    assert!(meta.preferences.model_routing.subagent_model.is_empty());
    assert!(meta.preferences.model_routing.compact_model.is_empty());
    assert_eq!(
        meta.preferences.model_routing.fallback_models,
        vec!["deepseek-v4-flash".to_string()]
    );
    assert_eq!(meta.project_overrides.model, None);

    // Blank skeletons pruned; draft-holding and committed sessions preserved with provenance!
    assert!(!meta.session_summaries.contains_key(blank_a));
    assert!(!meta.session_summaries.contains_key(blank_b));
    assert!(meta.session_summaries.contains_key(draft_id));
    assert!(meta.session_summaries[draft_id].has_draft);
    assert_eq!(meta.session_summaries[real_id].model, None);
    assert_eq!(
        meta.session_summaries[auto_id].initiator,
        SessionInitiator::Automation
    );
    assert_eq!(
        meta.session_summaries[auto_id].initiator_label.as_deref(),
        Some("每日巡检")
    );
    assert_eq!(
        meta.session_summaries[arena_id].initiator,
        SessionInitiator::AgentDelegated
    );
    assert_eq!(
        meta.session_summaries[arena_id].initiator_label.as_deref(),
        Some("Arena")
    );

    // Active session healed + legacy message prefixes upgraded to typed semantic kinds!
    let active = active_opt.expect("active session loaded");
    assert_eq!(active.model, None);
    assert_eq!(active.model_provider, None);
    assert_eq!(
        active.lifecycle_state(false),
        SessionLifecycleState::Committed
    );
    assert_eq!(
        active.messages[0].semantic_kind,
        MessageSemanticKind::SteerInstruction
    );
    assert_eq!(
        active.messages[0].split_steer_body(),
        (true, "先检查日志输出")
    );
    assert_eq!(
        active.messages[1].semantic_kind,
        MessageSemanticKind::SystemGuard(SystemGuardKind::DoomLoop)
    );
}
