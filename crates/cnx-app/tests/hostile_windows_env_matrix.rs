//! Windows 11 & Enterprise Hostile Environment Chaos Matrix Test Suite.
//!
//! Exercises the exact combination of hostile conditions encountered on OEM customer laptops:
//! 1. Non-ASCII Chinese + whitespace + parentheses `%USERPROFILE%` & non-Git plain folders.
//! 2. Poisoned primary `desktop.lock` / Low-IL multi-tier fallback migration & highest-revision pick.
//! 3. Unclean-exit mid-turn `.jsonl` streaming journal with truncated trailing bytes + blank scratchpads.
//! 4. Ephemeral scratchpads strictly excluded from persisted `session_summaries` on `Store::save`.
//! 5. External companion subprocess Windows NTSTATUS crash codes (`0xC0000135`, `0xC0000409`, `0xC000007B`).

use cnx_app::desktop_state::{
    ProjectRegistry, ProjectRegistryStore, SavedDesktop, SessionSaveOp, Store,
};
use cnx_runtime::{
    classify_subprocess_exit_code, format_subprocess_exit_diagnostic, Message, Session,
    SessionInitiator, SessionLifecycleState, SubprocessCrashKind,
};
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use tempfile::tempdir;

#[test]
fn chinese_whitespace_profile_and_non_git_plain_folder_roundtrip_and_recover_unclean_journal() {
    let root = tempdir().unwrap();
    let unicode_state_root = root
        .path()
        .join("Users")
        .join("西谷 用户 (暗涌 Win11)")
        .join("AppData")
        .join("Local")
        .join("anyong");
    let non_git_workspace = root
        .path()
        .join("桌面 (Desktop)")
        .join("芯片规格书 审阅项目 - 非Git目录");
    std::fs::create_dir_all(&non_git_workspace).unwrap();
    assert!(!non_git_workspace.join(".git").exists());

    // 1. ProjectRegistry handles Unicode + spaces + parentheses without `.git`
    let reg_store = ProjectRegistryStore::for_root(unicode_state_root.clone());
    let mut reg = ProjectRegistry::default();
    reg.upsert(
        non_git_workspace.clone(),
        Some("芯片规格书审阅".into()),
        None,
        1_700_000_100,
    );
    reg_store.save(&reg).unwrap();
    let loaded_reg = reg_store.load().unwrap();
    assert_eq!(loaded_reg.roots().len(), 1);
    assert_eq!(
        loaded_reg.display_name(&non_git_workspace),
        Some("芯片规格书审阅")
    );

    // 2. Store saves initial ephemeral scratchpad as active_id: base file exists for crash journal,
    //    but persisted `session_summaries` must stay 100% free of blank scratchpads!
    let store = Store::for_workspace_in_root(&unicode_state_root, &non_git_workspace);
    let scratch = Session::new("sess-active-scratch", "新建任务");
    assert_eq!(
        scratch.lifecycle_state(false),
        SessionLifecycleState::EphemeralScratchpad
    );
    let mut state = SavedDesktop {
        active_id: scratch.id.clone(),
        ..Default::default()
    };
    state.sessions.insert(scratch.id.clone(), scratch.clone());
    store.save(&state).unwrap();

    // Immediately reopening before any user input yields 0 sidebar summaries!
    let pre_input_summaries = Store::for_workspace_in_root(&unicode_state_root, &non_git_workspace)
        .load_session_summaries()
        .unwrap();
    assert!(
        pre_input_summaries.is_empty(),
        "ephemeral scratchpad must never pollute sidebar summaries: {pre_input_summaries:?}"
    );

    // 3. Simulate mid-turn streaming TailDelta + sudden power cut leaving a truncated trailing line
    let streaming = Store::for_workspace_in_root(&unicode_state_root, &non_git_workspace);
    let mut ops = HashMap::new();
    ops.insert(
        "sess-active-scratch".to_string(),
        SessionSaveOp::TailDelta {
            title: "解析 TPS5430 数据手册".to_string(),
            updated_at: 1_700_000_500_000,
            tail_messages: vec![
                (0, Message::user("帮我核对引脚耐压极限")),
                (1, Message::assistant("VIN 最大额定耐压为 40V")),
            ],
        },
    );
    streaming
        .save_session_ops_only(&ops, &HashSet::new())
        .unwrap();

    let journal_path = store
        .sessions_dir()
        .join(Store::session_journal_filename("sess-active-scratch"));
    let mut jf = std::fs::OpenOptions::new()
        .append(true)
        .open(&journal_path)
        .unwrap();
    jf.write_all(br#"{"seq_index":2,"updated_at":1700000501000,"truncated_power_loss"#)
        .unwrap();
    drop(jf);

    // 4. Restart recovers all 2 valid messages, promotes session to Committed, and ignores truncated tail!
    let reopened = Store::for_workspace_in_root(&unicode_state_root, &non_git_workspace);
    let summaries = reopened.load_session_summaries().unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].title, "解析 TPS5430 数据手册");
    assert_eq!(summaries[0].message_count, 2);

    let (_, active_opt, _, _) = reopened.load_metadata_and_active().unwrap();
    let recovered = active_opt.expect("active session recovered");
    assert_eq!(recovered.messages.len(), 2);
    assert_eq!(recovered.messages[1].content, "VIN 最大额定耐压为 40V");
    assert_eq!(
        recovered.lifecycle_state(false),
        SessionLifecycleState::Committed
    );
}

#[test]
fn poisoned_primary_state_dir_migrates_to_low_il_fallback_and_preserves_provenance() {
    let root = tempdir().unwrap();
    let primary = root.path().join("Roaming-Poisoned");
    let local_fb = root.path().join("Local-Poisoned");
    let locallow_fb = root.path().join("LocalLow-Writable");
    let ws = root.path().join("Enterprise-Repo");
    let hash = Store::workspace_hash_hex(&ws);

    // Poison both primary and first fallback by placing directories where `desktop.lock` must be a file
    for poisoned_root in [&primary, &local_fb] {
        let ws_dir = poisoned_root.join(&hash);
        std::fs::create_dir_all(ws_dir.join("desktop.lock")).unwrap();
    }
    std::fs::write(
        primary.join(&hash).join("desktop.json"),
        r#"{"store_revision":3,"active_id":"auto-1","session_summaries":{"auto-1":{"id":"auto-1","title":"[Auto] 夜间构建检查","message_count":1}}}"#,
    )
    .unwrap();

    let store = Store::for_workspace_with_fallbacks(
        &primary,
        &[local_fb.as_path(), locallow_fb.as_path()],
        &ws,
    );
    assert!(
        store.path().starts_with(&locallow_fb),
        "must cascade through poisoned tiers to LocalLow: {}",
        store.path().display()
    );
    let summaries = store.load_session_summaries().unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].initiator, SessionInitiator::Automation);
    assert_eq!(
        summaries[0].initiator_label.as_deref(),
        Some("夜间构建检查")
    );
}

#[test]
fn windows_ntstatus_companion_crash_codes_map_to_actionable_chinese_diagnostics() {
    for (ntstatus, expected_kind, expected_kw) in [
        (
            0xC000_0135u32,
            SubprocessCrashKind::MissingDll,
            "0xC0000135",
        ),
        (
            0xC000_007Bu32,
            SubprocessCrashKind::ArchMismatch,
            "0xC000007B",
        ),
        (
            0xC000_0409u32,
            SubprocessCrashKind::FastFailStackAbort,
            "0xC0000409",
        ),
        (
            0xC000_0005u32,
            SubprocessCrashKind::AccessViolation,
            "0xC0000005",
        ),
    ] {
        let code = Some(ntstatus as i32);
        assert_eq!(classify_subprocess_exit_code(code), Some(expected_kind));
        let msg = format_subprocess_exit_diagnostic("whisper-cli.exe", code, "", true);
        assert!(
            msg.contains(expected_kw),
            "missing `{expected_kw}` in diagnostic: {msg}"
        );
    }
}
