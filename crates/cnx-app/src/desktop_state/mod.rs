mod automations;
mod headless_runner;
pub mod migrations;
mod preferences;
pub mod project_cleanup;
mod storage;
mod usage;
mod worker;

pub use headless_runner::{
    run_due_scheduled_automations_for_state_root, run_due_scheduled_automations_for_store,
    run_due_scheduled_automations_for_store_at_hour, run_due_scheduled_automations_headless,
};

#[cfg(test)]
use crate::ThemePreference;
#[cfg(test)]
use automations::next_cron_match_after;
pub use automations::{
    export_automations_json, merge_imported_automations, ArenaCandidate, ArenaRun, Automation,
    AutomationInboxItem, AutomationRunRecord, AutomationSandboxPreflight, AutomationScheduleKind,
    AutomationTriggerKind, QueuedPromptItem, QueuedPromptMode,
};
#[cfg(test)]
use cnx_runtime::Session;
pub use migrations::{
    migrate_desktop_meta_in_place, migrate_saved_desktop_in_place, migrate_session_in_place,
    StateMigrationReport, CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
};
#[cfg(test)]
pub use preferences::check_budget_status;
pub use preferences::{
    apply_safe_settings_bundle_json, check_budget_status_localized,
    check_budget_threshold_warning_localized, commit_code_font_size, commit_terminal_font_size,
    commit_ui_font_size, current_local_hour, default_prompt_presets,
    export_safe_settings_bundle_json, is_in_quiet_hours, record_recent_reviewed_pr,
    toggle_pinned_message_id, ui_text_px, BudgetConfig, DesktopSettingsBundle, ModelRoutingConfig,
    NavNumberShortcutTarget, PersistedPinnedInspectorTab, PersistedPinnedInspectorTarget,
    PersistedSplitAxis, PersistedTerminalSplitLayout, PersistedTerminalWorkspaceLayout,
    PersistedWorkspaceWorkbenchLayout, Preferences, ProjectOverrides, PromptPresetSlot,
    RecentReviewedPr, SavedTerminalAction, SideChatThread, SidebarSortMode,
    WindowCaptureDestination,
};
pub use project_cleanup::{
    cleanup_projects_data_in_root, BulkProjectCleanupOptions, BulkProjectCleanupReport,
};
#[cfg(test)]
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::fs;
pub use storage::{
    deserialize_session_compact, normalize_workspace_identity_path, same_workspace_identity,
    serialize_session_compact, state_root, validate_endpoint, workspace_identity_key,
    ProjectRegistry, ProjectRegistryEntry, ProjectRegistryStore, SavedDesktop, SavedDesktopMeta,
    SessionSaveOp, SessionSummary, Store,
};
#[cfg(test)]
use storage::{resolve_state_root, StateRevision};
pub use usage::{
    record_usage_entry, summarize_usage_by_day, summarize_usage_by_model,
    summarize_usage_by_project, today_utc_date, UsageBucketSummary, UsageLedgerEntry,
};
pub use worker::SaveWorker;

pub fn now() -> u64 {
    cnx_protocol::util::unix_timestamp_now()
}

pub fn new_id() -> String {
    cnx_protocol::util::new_task_id()
}

#[cfg(test)]
mod tests {
    #[test]
    fn agentconfig_credential_isolation_survives_serialization() {
        let preferences = super::Preferences {
            api_base: Some("https://imported.example/v1".into()),
            allow_environment_credentials: false,
            ..Default::default()
        };
        let restored: super::Preferences =
            serde_json::from_str(&serde_json::to_string(&preferences).unwrap()).unwrap();
        assert!(restored
            .startup_api_key(Some("synthetic-env-key".into()))
            .is_empty());
        assert_eq!(
            super::Preferences::default().startup_api_key(Some("synthetic-env-key".into())),
            "synthetic-env-key"
        );
    }

    #[test]
    fn interface_text_tokens_keep_the_reference_pixel_offsets() {
        for size in 12..=20 {
            for base in [9., 10., 11., 12., 13., 14., 16., 18., 24., 30.] {
                assert_eq!(super::ui_text_px(base, size) - f32::from(size), base - 14.);
                assert_eq!(super::ui_text_px(base, 14), base);
            }
        }
    }

    #[test]
    fn interface_text_tokens_clamp_the_preference_not_the_offset() {
        for base in [9., 10., 12., 13., 14., 24., 30.] {
            assert_eq!(super::ui_text_px(base, 0), base - 2.);
            assert_eq!(super::ui_text_px(base, 255), base + 6.);
        }
    }

    #[test]
    fn theme_defaults_to_light_and_preserves_saved_choices() {
        use super::{Preferences, SavedDesktop, ThemePreference};
        assert_eq!(Preferences::default().theme, ThemePreference::Light);
        assert_eq!(Preferences::default().ui_font_size_px, 14);
        assert_eq!(
            Preferences::default().engine,
            cnx_runtime::EngineKind::default()
        );
        assert_eq!(
            Preferences::default().policy_profile,
            cnx_runtime::PolicyProfile::PiUnrestricted
        );
        for json in ["{}", r#"{"preferences":{}}"#] {
            let saved: SavedDesktop = serde_json::from_str(json).unwrap();
            assert_eq!(saved.preferences.theme, ThemePreference::Light);
            assert_eq!(saved.preferences.ui_font_size_px, 14);
        }
        assert_eq!(super::commit_ui_font_size("", 16), 16);
        assert_eq!(super::commit_ui_font_size("11", 14), 12);
        assert_eq!(super::commit_ui_font_size("20.4", 14), 20);
        assert_eq!(super::commit_ui_font_size("99", 14), 20);
        assert_eq!(super::ui_text_px(14., 14), 14.);
        assert_eq!(super::ui_text_px(14., 20), 20.);
        for theme in [
            ThemePreference::Light,
            ThemePreference::Dark,
            ThemePreference::Auto,
        ] {
            let mut saved = SavedDesktop::default();
            saved.preferences.theme = theme;
            let restored: SavedDesktop =
                serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            assert_eq!(restored.preferences.theme, theme);
        }
    }
    use super::*;
    #[test]
    fn round_trip_history_preferences_drafts() {
        let root = std::env::temp_dir().join(format!("history-roundtrip-{}", new_id()));
        let store = Store::for_path(root.join("desktop.json"));
        let mut state = SavedDesktop::default();
        let mut session = Session::new("a", "中文会话");
        session
            .messages
            .push(cnx_runtime::Message::user("draft survives"));
        state.sessions.insert("a".into(), session);
        state.active_id = "a".into();
        state.drafts.insert("a".into(), "未发送".into());
        state
            .draft_skills
            .insert("a".into(), vec!["office-table-analytics".into()]);
        state
            .draft_files
            .insert("a".into(), vec!["src/main.rs".into()]);
        state.draft_images.insert(
            "a".into(),
            vec![cnx_runtime::ImageAttachment {
                mime_type: "image/jpeg".into(),
                data_base64: "AAAA".into(),
                width: Some(100),
                height: Some(100),
            }],
        );
        state.plan_mode_sessions.insert("a".into());
        state.preferences.reasoning_effort = cnx_runtime::ReasoningEffort::High;
        state.preferences.desktop_notifications_enabled = false;
        store.save(&state).unwrap();
        store.save(&state).unwrap();
        let restored = store.load().unwrap();
        assert_eq!(restored.sessions["a"].messages[0].content, "draft survives");
        assert_eq!(restored.drafts["a"], "未发送");
        assert_eq!(
            restored.draft_skills.get("a").map(Vec::as_slice),
            Some(&["office-table-analytics".to_string()][..])
        );
        assert_eq!(
            restored.draft_files.get("a").map(Vec::as_slice),
            Some(&["src/main.rs".to_string()][..])
        );
        assert_eq!(restored.draft_images.get("a").map(Vec::len), Some(1));
        assert!(restored.plan_mode_sessions.contains("a"));
        assert_eq!(
            restored.preferences.reasoning_effort,
            cnx_runtime::ReasoningEffort::High
        );
        assert!(!restored.preferences.desktop_notifications_enabled);
        let legacy_json = r#"{"sessions":{},"active_id":"a","drafts":{}}"#;
        let legacy: SavedDesktop = serde_json::from_str(legacy_json).unwrap();
        assert!(legacy.draft_skills.is_empty());
        assert!(legacy.draft_files.is_empty());
        assert!(legacy.draft_images.is_empty());
        assert!(legacy.plan_mode_sessions.is_empty());
        assert!(legacy.preferences.desktop_notifications_enabled);
        assert_eq!(
            legacy.preferences.reasoning_effort,
            cnx_runtime::ReasoningEffort::Default
        );
        assert!(!fs::read_to_string(&store.path).unwrap().contains("api_key"));
        fs::write(&store.path, "broken").unwrap();
        assert!(store.load().is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agentconfig_sources_survive_restart_without_decrypted_credentials() {
        let model = cnx_runtime::ModelConfig {
            provider: "example".into(),
            model: "test-model".into(),
            api_base: Some("https://example.com/v1".into()),
            api_key: Some("synthetic-test-key".into()),
            ..Default::default()
        };
        let (bundle, _) = cnx_runtime::agent_config::export_bundle(
            &model,
            &[],
            cnx_runtime::agent_config::ExportOptions {
                trust: cnx_runtime::agent_config::TrustMode::Self_,
                password: Some("synthetic-test-password".into()),
                include_credentials: true,
                label: None,
            },
        )
        .unwrap();
        let root = std::env::temp_dir().join(format!("agentconfig-roundtrip-{}", new_id()));
        let store = Store::for_path(root.join("desktop.json"));
        let mut state = SavedDesktop::default();
        state
            .agentconfig_configurations
            .push(crate::agentconfig_sources::Configuration {
                id: "source".into(),
                source_url: Some("https://example.com/team.acfg".into()),
                bundle: bundle.clone(),
                imported_at: 1,
                checked_at: Some(2),
            });
        store.save(&state).unwrap();
        let disk = fs::read_to_string(&store.path).unwrap();
        assert!(!disk.contains("synthetic-test-key"));
        assert!(!disk.contains("synthetic-test-password"));
        let restored = store.load().unwrap();
        assert_eq!(restored.agentconfig_configurations[0].bundle, bundle);
        assert_eq!(restored.agentconfig_configurations[0].checked_at, Some(2));
        assert!(SavedDesktop::default()
            .agentconfig_configurations
            .is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agentconfig_state_rejects_stale_instances_and_concurrent_writers() {
        let root = std::env::temp_dir().join(format!("agentconfig-conflict-{}", new_id()));
        let first = Store::for_path(root.join("desktop.json"));
        let second = Store::for_path(first.path.clone());
        let mut first_state = first.load().unwrap();
        let mut second_state = second.load().unwrap();
        first_state.preferences.model = "first".into();
        first.save(&first_state).unwrap();
        second_state.preferences.model = "stale".into();
        assert!(second.save(&second_state).is_err());
        assert_eq!(first.load().unwrap().preferences.model, "first");
        second_state = second.load().unwrap();
        second_state.preferences.model = "second".into();
        let lock = first.lock_state().unwrap();
        assert!(second.save(&second_state).is_err());
        drop(lock);
        second.save(&second_state).unwrap();
        assert!(first.save(&first_state).is_err());
        assert_eq!(second.load().unwrap().preferences.model, "second");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agentconfig_state_upgrades_legacy_revision_without_overwriting_unreadable_data() {
        let root = std::env::temp_dir().join(format!("agentconfig-legacy-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));
        fs::write(&store.path, r#"{"preferences":{"model":"legacy"}}"#).unwrap();
        let saved = store.load().unwrap();
        assert_eq!(saved.preferences.model, "legacy");
        store.save(&saved).unwrap();
        let revision: StateRevision =
            serde_json::from_slice(&fs::read(&store.path).unwrap()).unwrap();
        assert_eq!(revision.store_revision, 1);
        fs::write(&store.path, "broken").unwrap();
        assert!(store.save(&saved).is_err());
        assert_eq!(fs::read_to_string(&store.path).unwrap(), "broken");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agentconfig_repeated_saves_release_locks_while_children_spawn() {
        let root = std::env::temp_dir().join(format!("save-stress-{}", new_id()));
        let store = Store::for_path(root.join("desktop.json"));
        let saved = store.load().unwrap();
        let children = std::thread::spawn(|| {
            for _ in 0..25 {
                assert!(std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("--list")
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap()
                    .success());
            }
        });
        for _ in 0..100 {
            store.save(&saved).unwrap();
        }
        children.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn endpoints_reject_credentials_and_non_http() {
        for value in [
            "file:///tmp",
            "https://user:secret@example.com",
            "https://a?key=x",
            "broken",
        ] {
            assert!(!validate_endpoint(value));
        }
        assert!(validate_endpoint("http://localhost:11434/v1"));
    }
    #[test]
    fn reopening_skips_missed_runs_and_preserves_future_runs() {
        let mut state = SavedDesktop::default();
        for (id, next_run) in [("past", 50), ("future", 500)] {
            state.automations.push(Automation {
                id: id.into(),
                name: id.into(),
                prompt: "test".into(),
                minutes: 1,
                enabled: true,
                next_run,
                ..Automation::default()
            });
        }
        state.skip_missed_automations(100);
        assert_eq!(state.automations[0].next_run, 160);
        assert_eq!(state.automations[1].next_run, 500);
    }

    #[test]
    fn automation_validation() {
        assert!(Automation::validate("", "hello", "60").is_err());
        assert!(Automation::validate("Test", "hello", "0").is_err());
        assert_eq!(Automation::validate("Test", "hello", "60").unwrap(), 60);
    }

    #[test]
    fn state_root_uses_codex_native_and_explicit_override() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let explicit = home.join("custom-state");

        assert_eq!(
            resolve_state_root(None, Some(home.clone())),
            home.join(".local/share/codex-native")
        );
        assert_eq!(
            resolve_state_root(Some(explicit.clone()), Some(home)),
            explicit
        );
    }

    #[test]
    fn project_registry_round_trip_deduplicates_aliases_and_sorts_by_recency() {
        let temp = tempfile::tempdir().unwrap();
        let state_dir = temp.path().join("state");
        let proj_a = temp.path().join("alpha");
        let proj_b = temp.path().join("beta");
        fs::create_dir_all(&proj_a).unwrap();
        fs::create_dir_all(&proj_b).unwrap();

        let store = ProjectRegistryStore::for_root(state_dir);
        let mut reg = store.load().unwrap();
        assert!(reg.entries.is_empty());

        let stored_a = reg.upsert(proj_a.clone(), Some("Alpha".into()), Some("p-a".into()), 10);
        let stored_b = reg.upsert(proj_b.clone(), None, None, 20);
        assert_eq!(reg.roots(), vec![stored_b.clone(), stored_a.clone()]);

        #[cfg(unix)]
        {
            let alias_a = temp.path().join("alpha-link");
            std::os::unix::fs::symlink(&proj_a, &alias_a).unwrap();
            let resolved = reg.upsert(alias_a, Some("Alpha Renamed".into()), None, 30);
            assert_eq!(resolved, stored_a);
            assert_eq!(reg.entries.len(), 2);
            assert_eq!(reg.roots(), vec![stored_a.clone(), stored_b.clone()]);
        }

        store.save(&reg).unwrap();
        let reloaded = store.load().unwrap();
        assert_eq!(reloaded, reg);
    }

    #[test]
    fn codex_import_prompt_dismissed_defaults_false_and_roundtrips() {
        let legacy: super::Preferences = serde_json::from_str("{}").unwrap();
        assert!(!legacy.codex_import_prompt_dismissed);

        let updated = super::Preferences {
            codex_import_prompt_dismissed: true,
            ..Default::default()
        };
        let encoded = serde_json::to_string(&updated).unwrap();
        let decoded: super::Preferences = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.codex_import_prompt_dismissed);
    }

    #[test]
    fn desktop_control_and_mcp_servers_default_safely_and_roundtrip() {
        let legacy: super::Preferences = serde_json::from_str("{}").unwrap();
        assert!(legacy.desktop_control_enabled);
        assert!(legacy.browser_full_cdp_enabled);
        assert!(legacy.desktop_always_allowed_apps.is_empty());
        assert!(legacy.mcp_servers.is_empty());

        let updated = super::Preferences {
            desktop_control_enabled: false,
            browser_full_cdp_enabled: false,
            desktop_always_allowed_apps: vec!["google_chrome".into(), "notes".into()],
            mcp_servers: cnx_runtime::mcp::builtin_presets(),
            ..Default::default()
        };
        let encoded = serde_json::to_string(&updated).unwrap();
        let decoded: super::Preferences = serde_json::from_str(&encoded).unwrap();
        assert!(!decoded.desktop_control_enabled);
        assert!(!decoded.browser_full_cdp_enabled);
        assert_eq!(
            decoded.desktop_always_allowed_apps,
            vec!["google_chrome", "notes"]
        );
        assert_eq!(decoded.mcp_servers.len(), updated.mcp_servers.len());
        assert!(!decoded.mcp_servers.is_empty());
    }

    #[test]
    fn schedule_cron_and_project_overrides_roundtrip() {
        let now_secs = 1_700_000_000u64;
        let next = super::next_cron_match_after("*/15 * * * *", now_secs).unwrap();
        assert!(next > now_secs);
        assert_eq!((next / 60) % 15, 0);

        let mut saved = super::SavedDesktop::default();
        saved.preferences.sandbox_mode = cnx_runtime::SandboxMode::ReadOnly;
        saved.preferences.sandbox_allow_network = false;
        saved.preferences.web_search_enabled = true;
        saved.preferences.auto_compact_enabled = false;
        saved.project_overrides.model = Some("gpt-5.4".into());
        saved.project_overrides.sandbox_mode = Some(cnx_runtime::SandboxMode::FullAccess);
        saved.automation_inbox.push(super::AutomationInboxItem {
            id: "i1".into(),
            automation_id: "a1".into(),
            automation_name: "Nightly".into(),
            session_id: "s1".into(),
            created_at: 100,
            status: "completed".into(),
            summary: "ok".into(),
            worktree_path: None,
            worktree_branch: Some("codex/auto-1".into()),
            base_branch: Some("main".into()),
            unread: true,
            archived: false,
        });
        let raw = serde_json::to_string(&saved).unwrap();
        assert!(!raw.contains("api_key"));
        let dec: super::SavedDesktop = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            dec.preferences.sandbox_mode,
            cnx_runtime::SandboxMode::ReadOnly
        );
        assert!(!dec.preferences.sandbox_allow_network);
        assert!(dec.preferences.web_search_enabled);
        assert!(!dec.preferences.auto_compact_enabled);
        assert_eq!(dec.project_overrides.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(dec.automation_inbox.len(), 1);
    }

    #[test]
    fn approval_rules_hooks_and_usage_ledger_roundtrip_and_summarize() {
        let mut saved = super::SavedDesktop::default();
        saved.approval_rules.push(cnx_runtime::ApprovalRule {
            id: "r1".into(),
            tool: "bash".into(),
            pattern: "cargo test *".into(),
            action: cnx_runtime::ApprovalRuleAction::Allow,
            scope: cnx_runtime::ApprovalRuleScope::Global,
            enabled: true,
            source: cnx_runtime::ApprovalRuleSource::Local,
        });
        saved.lifecycle_hooks.push(cnx_runtime::HookConfig {
            id: "h1".into(),
            name: "Verify".into(),
            event: cnx_runtime::HookEvent::Stop,
            tool_matcher: None,
            command: "cargo check".into(),
            timeout_secs: 30,
            block_on_failure: true,
            enabled: true,
            ..Default::default()
        });
        saved.disabled_skills.insert("office-slides".into());
        super::record_usage_entry(
            &mut saved.usage_ledger,
            "codex-native",
            "gpt-5.4",
            1000,
            500,
            0.01,
        );
        super::record_usage_entry(
            &mut saved.usage_ledger,
            "codex-native",
            "gpt-5.4",
            2000,
            1000,
            0.02,
        );

        let by_model = super::summarize_usage_by_model(&saved.usage_ledger);
        assert_eq!(by_model.len(), 1);
        assert_eq!(by_model[0].input_tokens, 3000);
        assert!((by_model[0].cost_usd - 0.03).abs() < 1e-9);

        let raw = serde_json::to_string(&saved).unwrap();
        assert!(!raw.contains("api_key"));
        let decoded: super::SavedDesktop = serde_json::from_str(&raw).unwrap();
        assert_eq!(decoded.approval_rules.len(), 1);
        assert_eq!(decoded.lifecycle_hooks.len(), 1);
        assert!(decoded.disabled_skills.contains("office-slides"));
    }

    #[test]
    fn proxy_gist_sync_and_plugin_preferences_roundtrip_without_secrets() {
        let mut saved = super::SavedDesktop::default();
        saved.preferences.proxy.https_proxy = "http://127.0.0.1:7890".into();
        saved.preferences.proxy.gh_clone_proxy = "https://gh-proxy.com/".into();
        saved.preferences.gist_sync.enabled = true;
        saved.preferences.gist_sync.gist_id = "abc123def".into();
        saved
            .preferences
            .installed_plugins
            .push(cnx_runtime::InstalledPluginState {
                id: cnx_runtime::REMOTE_SANDBOX_PLUGIN_ID.into(),
                version: "0.2.0".into(),
                enabled: true,
                installed_at: 100,
                install_dir: "/tmp/plugins".into(),
            });
        saved.preferences.remote_sandbox.endpoint_url = "https://sandbox.example.com".into();

        let raw = serde_json::to_string(&saved).unwrap();
        assert!(!raw.contains("api_key"));
        let mut decoded: super::SavedDesktop = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            decoded.preferences.proxy.https_proxy,
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            decoded.preferences.proxy.gh_clone_proxy,
            "https://gh-proxy.com/"
        );
        assert!(decoded.preferences.gist_sync.enabled);
        assert_eq!(decoded.preferences.gist_sync.gist_id, "abc123def");
        assert_eq!(decoded.preferences.installed_plugins.len(), 1);
        assert_eq!(
            decoded.preferences.remote_sandbox.endpoint_url,
            "https://sandbox.example.com"
        );

        decoded.preferences.saved_terminal_actions.insert(
            "/repo".into(),
            vec![super::SavedTerminalAction {
                id: "act-1".into(),
                label: "Test".into(),
                command: "cargo test".into(),
            }],
        );
        decoded
            .preferences
            .prompt_history
            .push("fix warnings".into());
        decoded.preferences.browser_cdp_url = "http://127.0.0.1:9222".into();
        decoded.preferences.vim_composer_mode = true;
        decoded.preferences.codex_auto_sync_enabled = false;
        decoded
            .preferences
            .codex_plugin_overrides
            .insert("pdf@openai-primary-runtime".into(), true);
        decoded.preferences.codex_rules_enabled = false;
        decoded.preferences.codex_memories_enabled = false;
        decoded.preferences.use_local_memories = false;
        decoded.preferences.personality = cnx_runtime::AgentPersonality::Concise;
        decoded.preferences.custom_personality_note = "Prefer early returns".into();
        decoded
            .preferences
            .session_tags
            .insert("s1".into(), vec!["backend".into(), "auth".into()]);
        let raw2 = serde_json::to_string(&decoded).unwrap();
        let decoded2: super::SavedDesktop = serde_json::from_str(&raw2).unwrap();
        assert_eq!(
            decoded2.preferences.saved_terminal_actions["/repo"][0].command,
            "cargo test"
        );
        assert_eq!(decoded2.preferences.prompt_history, vec!["fix warnings"]);
        assert_eq!(
            decoded2.preferences.browser_cdp_url,
            "http://127.0.0.1:9222"
        );
        assert!(decoded2.preferences.vim_composer_mode);
        assert!(!decoded2.preferences.codex_auto_sync_enabled);
        assert!(!decoded2.preferences.codex_rules_enabled);
        assert!(!decoded2.preferences.codex_memories_enabled);
        assert!(!decoded2.preferences.use_local_memories);
        assert_eq!(
            decoded2.preferences.personality,
            cnx_runtime::AgentPersonality::Concise
        );
        assert_eq!(
            decoded2.preferences.session_tags["s1"],
            vec!["backend", "auth"]
        );
        assert_eq!(
            decoded2
                .preferences
                .codex_plugin_overrides
                .get("pdf@openai-primary-runtime"),
            Some(&true)
        );

        let budget = super::BudgetConfig {
            daily_usd_limit: 5.0,
            monthly_usd_limit: 20.0,
            session_usd_limit: 1.5,
            automation_usd_limit: 0.5,
            pause_automations_on_limit: true,
        };
        assert!(super::check_budget_status(&budget, 1.0, 0.2, false).is_none());
        assert!(super::check_budget_status(&budget, 5.1, 0.2, false).is_some());
        assert!(super::check_budget_status(&budget, 1.0, 0.6, true).is_some());
        assert!(super::check_budget_threshold_warning_localized(
            &budget, 13.0, 1.0, 0.1, None, false
        )
        .is_none());
        let warn_70 =
            super::check_budget_threshold_warning_localized(&budget, 14.2, 1.0, 0.1, None, false)
                .expect("70% threshold warning");
        assert!(warn_70.contains("70%"));
        let warn_85 =
            super::check_budget_threshold_warning_localized(&budget, 17.5, 1.0, 0.1, None, true)
                .expect("85% threshold warning");
        assert!(warn_85.contains("85%"));
        assert!(!super::is_in_quiet_hours(14, Some((23, 8))));
        assert!(super::is_in_quiet_hours(23, Some((23, 8))));
        assert!(super::is_in_quiet_hours(3, Some((23, 8))));
        assert!(super::is_in_quiet_hours(10, Some((9, 12))));
        assert!(!super::is_in_quiet_hours(12, Some((9, 12))));

        let mut pinned: HashMap<String, Vec<String>> = HashMap::new();
        assert!(super::toggle_pinned_message_id(&mut pinned, "s1", "m1"));
        assert!(super::toggle_pinned_message_id(&mut pinned, "s1", "m2"));
        assert!(!super::toggle_pinned_message_id(&mut pinned, "s1", "m1"));
        assert_eq!(pinned.get("s1").unwrap(), &vec!["m2".to_string()]);
        assert!(!super::toggle_pinned_message_id(&mut pinned, "s1", "m2"));
        assert!(!pinned.contains_key("s1"));

        let mut managed_saved = super::SavedDesktop::default();
        managed_saved
            .approval_rules
            .push(cnx_runtime::ApprovalRule {
                id: "codex-imported-1".into(),
                tool: "bash".into(),
                pattern: "git status *".into(),
                action: cnx_runtime::ApprovalRuleAction::Allow,
                scope: cnx_runtime::ApprovalRuleScope::Global,
                enabled: true,
                source: cnx_runtime::ApprovalRuleSource::CodexImported,
            });
        let mut env_set = std::collections::HashMap::new();
        env_set.insert("RUST_LOG".into(), "info".into());
        managed_saved.preferences.managed_shell_env_policy =
            Some(cnx_runtime::CodexShellEnvPolicy {
                inherit: Some("core".into()),
                set: env_set,
                include_only: vec![],
                exclude: vec!["SECRET_*".into()],
            });
        managed_saved
            .preferences
            .managed_model_catalog
            .push(cnx_runtime::CodexModelCatalogEntry {
                slug: "gpt-5.4".into(),
                display_name: "GPT 5.4".into(),
                description: "Managed snapshot".into(),
                context_window: Some(200_000),
                max_context_window: None,
                default_reasoning_level: None,
                supported_reasoning_levels: vec![],
                visibility: None,
                priority: Some(10),
                input_modalities: Vec::new(),
                supports_vision: None,
            });
        let raw3 = serde_json::to_string(&managed_saved).unwrap();
        let decoded3: super::SavedDesktop = serde_json::from_str(&raw3).unwrap();
        assert_eq!(
            decoded3.approval_rules[0].source,
            cnx_runtime::ApprovalRuleSource::CodexImported
        );
        assert_eq!(
            decoded3
                .preferences
                .managed_shell_env_policy
                .as_ref()
                .and_then(|p| p.set.get("RUST_LOG"))
                .map(String::as_str),
            Some("info")
        );
        assert_eq!(decoded3.preferences.managed_model_catalog.len(), 1);
        assert_eq!(
            decoded3.preferences.managed_model_catalog[0].slug,
            "gpt-5.4"
        );
    }

    #[test]
    fn split_session_storage_migrates_legacy_and_writes_deltas() {
        let root = std::env::temp_dir().join(format!("split-store-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));

        let mut s1 = Session::new("s1", "First");
        s1.messages
            .push(cnx_runtime::Message::user("legacy message one payload"));
        let mut s2 = Session::new("s2", "Second");
        s2.messages
            .push(cnx_runtime::Message::user("legacy message two payload"));

        let mut legacy = SavedDesktop {
            active_id: "s1".into(),
            ..Default::default()
        };
        legacy.sessions.insert("s1".into(), s1.clone());
        legacy.sessions.insert("s2".into(), s2.clone());
        fs::write(&store.path, serde_json::to_vec(&legacy).unwrap()).unwrap();

        let (loaded, externalized) = store.load_with_externalized().unwrap();
        assert!(externalized.is_empty());
        assert_eq!(loaded.sessions.len(), 2);

        store.save(&loaded).unwrap();
        let meta_raw = fs::read_to_string(&store.path).unwrap();
        assert!(!meta_raw.contains("legacy message one payload"));
        assert!(!meta_raw.contains("legacy message two payload"));

        let summaries = store.load_session_summaries().unwrap();
        assert_eq!(summaries.len(), 2);

        let (reloaded, ext2) = store.load_with_externalized().unwrap();
        assert_eq!(ext2.len(), 2);
        assert_eq!(
            reloaded.sessions["s1"].messages[0].content,
            "legacy message one payload"
        );
        assert_eq!(
            reloaded.sessions["s2"].messages[0].content,
            "legacy message two payload"
        );

        let s2_file = store.sessions_dir().join(Store::session_filename("s2"));
        let s2_before = fs::read(&s2_file).unwrap();

        // Update only s1 via save_delta; s2 file must stay untouched.
        let mut s1_updated = s1.clone();
        s1_updated
            .messages
            .push(cnx_runtime::Message::assistant("delta reply"));
        let mut dirty = HashMap::new();
        dirty.insert("s1".into(), s1_updated);
        let mut meta = SavedDesktopMeta {
            active_id: "s1".into(),
            ..Default::default()
        };
        meta.session_files
            .insert("s1".into(), Store::session_filename("s1"));
        meta.session_files
            .insert("s2".into(), Store::session_filename("s2"));
        meta.session_summaries.insert(
            "s1".into(),
            SessionSummary::from_session(dirty.get("s1").unwrap()),
        );
        meta.session_summaries
            .insert("s2".into(), SessionSummary::from_session(&s2));
        store.save_delta(&meta, &dirty, &HashSet::new()).unwrap();

        assert_eq!(fs::read(&s2_file).unwrap(), s2_before);
        let after = store.load().unwrap();
        assert_eq!(after.sessions["s1"].messages.len(), 2);
        assert_eq!(after.sessions["s2"].messages.len(), 1);

        // Remove s2 via save_delta.
        meta.session_files.remove("s2");
        meta.session_summaries.remove("s2");
        let mut removed = HashSet::new();
        removed.insert("s2".into());
        store.save_delta(&meta, &HashMap::new(), &removed).unwrap();
        assert!(!s2_file.exists());
        assert_eq!(store.load().unwrap().sessions.len(), 1);

        let a: Automation = serde_json::from_str(r#"{"id":"a1","name":"n"}"#).unwrap();
        assert_eq!(a.trigger_kind, AutomationTriggerKind::Schedule);
        assert!(!a.reuse_thread);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn compact_tool_result_deduplicates_on_disk_and_lazy_loads_active_only() {
        let root = std::env::temp_dir().join(format!("lazy-compact-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));

        let payload = "TOOL_OUTPUT_PAYLOAD_REPEAT_CHECK_1234567890".repeat(20);
        let mut s_active = Session::new("active-1", "Active Session");
        s_active.updated_at = 200;
        s_active.messages.push(cnx_runtime::Message::tool_result(
            "c1",
            "bash",
            payload.clone(),
            false,
        ));

        let mut s_cold = Session::new("cold-2", "Cold Session");
        s_cold.updated_at = 100;
        s_cold
            .messages
            .push(cnx_runtime::Message::user("cold user msg"));

        let mut saved = SavedDesktop {
            active_id: "active-1".into(),
            ..Default::default()
        };
        saved.sessions.insert("active-1".into(), s_active);
        saved.sessions.insert("cold-2".into(), s_cold);
        store.save(&saved).unwrap();

        let active_raw = fs::read_to_string(
            store
                .sessions_dir()
                .join(Store::session_filename("active-1")),
        )
        .unwrap();
        // Payload appears once in tool_result.output and is not duplicated in message.content.
        assert_eq!(active_raw.matches(&payload).count(), 1);

        let (meta, active, legacy, externalized) = store.load_metadata_and_active().unwrap();
        assert!(legacy.is_empty());
        assert_eq!(meta.session_summaries.len(), 2);
        assert_eq!(externalized.len(), 2);
        let active_loaded = active.expect("active session loaded");
        assert_eq!(active_loaded.id, "active-1");
        assert_eq!(active_loaded.messages[0].content, payload);

        let cold_loaded = store.load_session("cold-2").unwrap().expect("cold session");
        assert_eq!(cold_loaded.messages[0].content, "cold user msg");
        assert!(store.load_session("nonexistent").unwrap().is_none());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn append_only_jsonl_journal_replays_compacts_and_recovers_truncated_tail() {
        let root = std::env::temp_dir().join(format!("jsonl-journal-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));

        let mut s1 = Session::new("s-journal", "Initial Title");
        s1.updated_at = 100;
        let mut u0 = cnx_runtime::Message::user("hello");
        u0.id = "u0".into();
        s1.messages.push(u0);

        let mut meta = SavedDesktopMeta {
            active_id: "s-journal".into(),
            ..Default::default()
        };
        meta.session_summaries
            .insert("s-journal".into(), SessionSummary::from_session(&s1));
        meta.session_files
            .insert("s-journal".into(), Store::session_filename("s-journal"));

        let mut full_ops = HashMap::new();
        full_ops.insert("s-journal".into(), SessionSaveOp::Full(s1.clone()));
        store
            .save_delta_ops(&meta, &full_ops, &HashSet::new())
            .unwrap();

        let base_path = store
            .sessions_dir()
            .join(Store::session_filename("s-journal"));
        let journal_path = store
            .sessions_dir()
            .join(Store::session_journal_filename("s-journal"));
        assert!(base_path.exists());
        assert!(!journal_path.exists());

        // Stream append + in-place update on message index 1 via TailDelta
        let mut a1 = cnx_runtime::Message::assistant("partial");
        a1.id = "a1".into();
        let mut tail_ops = HashMap::new();
        tail_ops.insert(
            "s-journal".into(),
            SessionSaveOp::TailDelta {
                title: "Auto Titled".into(),
                updated_at: 200,
                tail_messages: vec![(1, a1.clone())],
            },
        );
        store
            .save_delta_ops(&meta, &tail_ops, &HashSet::new())
            .unwrap();
        assert!(journal_path.exists());

        a1.content = "partial + completed!".into();
        let mut tail_ops2 = HashMap::new();
        tail_ops2.insert(
            "s-journal".into(),
            SessionSaveOp::TailDelta {
                title: "Auto Titled".into(),
                updated_at: 300,
                tail_messages: vec![(1, a1.clone())],
            },
        );
        store
            .save_delta_ops(&meta, &tail_ops2, &HashSet::new())
            .unwrap();

        // Append truncated partial line to simulate abrupt crash mid-write
        use std::io::Write as _;
        let mut jf = fs::OpenOptions::new()
            .append(true)
            .open(&journal_path)
            .unwrap();
        writeln!(jf, "{{\"seq_index\":2,\"broken_truncated").unwrap();
        drop(jf);

        let loaded = store
            .load_session("s-journal")
            .unwrap()
            .expect("session loads");
        assert_eq!(loaded.title, "Auto Titled");
        assert_eq!(loaded.updated_at, 300);
        assert_eq!(loaded.messages.len(), 2);
        assert_eq!(loaded.messages[0].content, "hello");
        assert_eq!(loaded.messages[1].content, "partial + completed!");

        // Compaction via Full clears .jsonl
        let mut compact_ops = HashMap::new();
        compact_ops.insert("s-journal".into(), SessionSaveOp::Full(loaded));
        store
            .save_delta_ops(&meta, &compact_ops, &HashSet::new())
            .unwrap();
        assert!(!journal_path.exists());
        assert_eq!(
            store
                .load_session("s-journal")
                .unwrap()
                .unwrap()
                .messages
                .len(),
            2
        );

        // Removing session deletes both .json and .jsonl
        let mut tail_again = HashMap::new();
        tail_again.insert(
            "s-journal".into(),
            SessionSaveOp::TailDelta {
                title: "Auto Titled".into(),
                updated_at: 350,
                tail_messages: vec![(1, a1)],
            },
        );
        store
            .save_delta_ops(&meta, &tail_again, &HashSet::new())
            .unwrap();
        assert!(journal_path.exists());
        let mut removed = HashSet::new();
        removed.insert("s-journal".into());
        store
            .save_delta_ops(&meta, &HashMap::new(), &removed)
            .unwrap();
        assert!(!base_path.exists());
        assert!(!journal_path.exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pure_tail_deltas_with_unchanged_meta_skip_desktop_json_rewrite() {
        let root = std::env::temp_dir().join(format!("tail-skip-meta-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));

        let mut s1 = Session::new("s-skip", "Title");
        let u0 = cnx_runtime::Message::user("hi");
        s1.messages.push(u0);
        let mut meta = SavedDesktopMeta {
            active_id: "s-skip".into(),
            ..Default::default()
        };
        meta.session_summaries
            .insert("s-skip".into(), SessionSummary::from_session(&s1));
        meta.session_files
            .insert("s-skip".into(), Store::session_filename("s-skip"));

        let mut full_ops = HashMap::new();
        full_ops.insert("s-skip".into(), SessionSaveOp::Full(s1));
        store
            .save_delta_ops(&meta, &full_ops, &HashSet::new())
            .unwrap();
        let rev_after_full = *store.observed_revision.lock().unwrap();
        assert_eq!(rev_after_full, Some(1));

        // Pure TailDelta with identical meta must not bump desktop.json revision
        let a1 = cnx_runtime::Message::assistant("streaming delta");
        let mut tail_ops = HashMap::new();
        tail_ops.insert(
            "s-skip".into(),
            SessionSaveOp::TailDelta {
                title: "Title".into(),
                updated_at: 200,
                tail_messages: vec![(1, a1)],
            },
        );
        store
            .save_delta_ops(&meta, &tail_ops, &HashSet::new())
            .unwrap();
        assert_eq!(*store.observed_revision.lock().unwrap(), Some(1));
        assert_eq!(
            store
                .load_session("s-skip")
                .unwrap()
                .unwrap()
                .messages
                .len(),
            2
        );

        // Changing meta triggers normal desktop.json atomic write and bumps revision
        meta.active_id = "s-skip-updated".into();
        store
            .save_delta_ops(&meta, &tail_ops, &HashSet::new())
            .unwrap();
        assert_eq!(*store.observed_revision.lock().unwrap(), Some(2));

        let autos = vec![Automation {
            id: "auto-bundle-1".into(),
            name: "Daily Lint".into(),
            prompt: "Run clippy".into(),
            minutes: 60,
            enabled: true,
            trigger_kind: AutomationTriggerKind::Schedule,
            ..Automation::default()
        }];
        let json = super::export_automations_json(&autos).unwrap();
        let mut target_list = Vec::new();
        assert_eq!(
            super::merge_imported_automations(&mut target_list, &json).unwrap(),
            1
        );
        assert_eq!(
            super::merge_imported_automations(&mut target_list, &json).unwrap(),
            0
        );
        assert_eq!(target_list.len(), 1);
        assert_eq!(target_list[0].name, "Daily Lint");

        // Wave 14 backward compatibility + roundtrip
        let legacy_prefs: Preferences = serde_json::from_str(r#"{"language":"English"}"#).unwrap();
        assert!(!legacy_prefs.diff_word_wrap);
        assert!(legacy_prefs.thread_notes.is_empty());
        assert_eq!(legacy_prefs.sidebar_sort_mode, SidebarSortMode::Recent);

        let mut wave14_prefs = legacy_prefs;
        wave14_prefs.diff_word_wrap = true;
        wave14_prefs
            .thread_notes
            .insert("s1".into(), "- verify port 3000\n- rerun clippy".into());
        wave14_prefs.sidebar_sort_mode = SidebarSortMode::Title;
        assert_eq!(SidebarSortMode::Recent.next(), SidebarSortMode::Created);
        assert_eq!(SidebarSortMode::Title.next(), SidebarSortMode::Recent);
        let raw_w14 = serde_json::to_string(&wave14_prefs).unwrap();
        let dec_w14: Preferences = serde_json::from_str(&raw_w14).unwrap();
        assert!(dec_w14.diff_word_wrap);
        assert_eq!(
            dec_w14.thread_notes.get("s1").map(String::as_str),
            Some("- verify port 3000\n- rerun clippy")
        );
        assert_eq!(dec_w14.sidebar_sort_mode, SidebarSortMode::Title);

        // Wave 15 safe settings bundle (strip secrets, round-trip prefs + automations + rules)
        let mut src_prefs = dec_w14;
        src_prefs.proxy.http_proxy = "http://user:super-secret-proxy-pass@proxy:8080".into();
        src_prefs.web_search_config.tavily_api_key = Some("tvly-secret-123".into());
        src_prefs.dlp_custom_patterns = vec!["CUSTOM_TOK_[0-9]+".into()];
        let bundle_json =
            super::export_safe_settings_bundle_json(&src_prefs, &target_list, &[]).unwrap();
        assert!(!bundle_json.contains("super-secret-proxy-pass"));
        assert!(!bundle_json.contains("tvly-secret-123"));
        let mut dst_prefs = Preferences::default();
        let mut dst_autos = Vec::new();
        let mut dst_rules = Vec::new();
        let count = super::apply_safe_settings_bundle_json(
            &bundle_json,
            &mut dst_prefs,
            &mut dst_autos,
            &mut dst_rules,
        )
        .unwrap();
        assert_eq!(count, 1);
        assert!(dst_prefs.diff_word_wrap);
        assert_eq!(dst_prefs.sidebar_sort_mode, SidebarSortMode::Title);
        assert_eq!(
            dst_prefs.dlp_custom_patterns,
            vec!["CUSTOM_TOK_[0-9]+".to_string()]
        );
        assert_eq!(dst_autos.len(), 1);

        let mut msg = cnx_runtime::Message::assistant("ok");
        msg.pinned = true;
        msg.reasoning_signature = Some("sig-abc".into());
        let enc_items =
            vec![serde_json::json!({"type": "reasoning", "encrypted_content": "enc-xyz"})];
        msg.encrypted_reasoning = Some(enc_items.clone());
        let mut s_tags = Session::new("s-fields", "Tags");
        s_tags.tags = vec!["security".into(), "p0".into()];
        s_tags.messages.push(msg);
        let bytes = super::storage::serialize_session_compact(&s_tags).unwrap();
        let reloaded = super::storage::deserialize_session_compact(&bytes).unwrap();
        assert_eq!(reloaded.tags, vec!["security", "p0"]);
        assert!(reloaded.messages[0].pinned);
        assert_eq!(
            reloaded.messages[0].reasoning_signature.as_deref(),
            Some("sig-abc")
        );
        assert_eq!(
            reloaded.messages[0].encrypted_reasoning.as_ref(),
            Some(&enc_items)
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_base_tail_delta_auto_compacts_and_save_prunes_orphan_journals() {
        let root = std::env::temp_dir().join(format!("tail-recover-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));

        // 1. Missing base file + TailDelta recovers to a full base file instead of dropping data
        let mut meta = SavedDesktopMeta {
            active_id: "s-missing".into(),
            ..Default::default()
        };
        meta.session_summaries.insert(
            "s-missing".into(),
            SessionSummary {
                id: "s-missing".into(),
                title: "Recovered Title".into(),
                created_at: 42,
                updated_at: 100,
                pinned: true,
                ..Default::default()
            },
        );
        meta.session_files
            .insert("s-missing".into(), Store::session_filename("s-missing"));
        let mut tail_ops = HashMap::new();
        tail_ops.insert(
            "s-missing".into(),
            SessionSaveOp::TailDelta {
                title: "Recovered Title".into(),
                updated_at: 150,
                tail_messages: vec![(0, cnx_runtime::Message::user("hello recovered"))],
            },
        );
        store
            .save_delta_ops(&meta, &tail_ops, &HashSet::new())
            .unwrap();
        let base_path = store
            .sessions_dir()
            .join(Store::session_filename("s-missing"));
        assert!(base_path.exists());
        let recovered = store.load_session("s-missing").unwrap().unwrap();
        assert_eq!(recovered.created_at, 42);
        assert!(recovered.pinned);
        assert_eq!(recovered.messages.len(), 1);
        assert_eq!(recovered.messages[0].content, "hello recovered");

        // 2. Writing >= JOURNAL_COMPACT_MAX_LINES deltas auto-compacts the journal into base file
        let journal_path = store
            .sessions_dir()
            .join(Store::session_journal_filename("s-missing"));
        for idx in 1..=storage::JOURNAL_COMPACT_MAX_LINES {
            let mut single = HashMap::new();
            single.insert(
                "s-missing".into(),
                SessionSaveOp::TailDelta {
                    title: "Recovered Title".into(),
                    updated_at: 200 + idx as i64,
                    tail_messages: vec![(
                        idx,
                        cnx_runtime::Message::assistant(format!("msg-{idx}")),
                    )],
                },
            );
            store
                .save_delta_ops(&meta, &single, &HashSet::new())
                .unwrap();
        }
        assert!(!journal_path.exists());
        let compacted = store.load_session("s-missing").unwrap().unwrap();
        assert_eq!(
            compacted.messages.len(),
            1 + storage::JOURNAL_COMPACT_MAX_LINES
        );

        // 3. Store::save removes orphan .json and .jsonl inside the state lock
        let orphan_json = store.sessions_dir().join("deadbeefdeadbeef.json");
        let orphan_jsonl = store.sessions_dir().join("deadbeefdeadbeef.jsonl");
        fs::write(&orphan_json, b"{}").unwrap();
        fs::write(&orphan_jsonl, b"{}\n").unwrap();
        let mut full = SavedDesktop::default();
        full.sessions.insert("s-missing".into(), compacted);
        full.active_id = "s-missing".into();
        let fresh_store = Store::for_path(root.join("desktop.json"));
        let _ = fresh_store.load().unwrap();
        fresh_store.save(&full).unwrap();
        assert!(!orphan_json.exists());
        assert!(!orphan_jsonl.exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn queued_prompt_item_deserializes_legacy_json_and_formats_preview() {
        let legacy: QueuedPromptItem =
            serde_json::from_str(r#"{"id":"q1","text":"  run tests  ","mode":"after_turn"}"#)
                .expect("legacy queue item should deserialize");
        assert!(!legacy.has_attachments());
        assert_eq!(legacy.display_preview(), "run tests");

        let img_only = QueuedPromptItem {
            id: "q2".into(),
            text: String::new(),
            mode: QueuedPromptMode::AfterTurn,
            skills: vec![],
            files: vec!["a.rs".into()],
            images: vec![cnx_runtime::ImageAttachment {
                mime_type: "image/png".into(),
                data_base64: "AAAA".into(),
                width: None,
                height: None,
            }],
            enqueued_after_message_id: None,
        };
        assert!(img_only.has_attachments());
        assert_eq!(img_only.display_preview(), "[1 image(s)]");
    }

    #[test]
    fn store_save_recovers_from_readonly_target_and_readonly_lock_files() {
        let root = std::env::temp_dir().join(format!("readonly-recover-{}", new_id()));
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_path(root.join("desktop.json"));
        let mut saved = SavedDesktop::default();
        saved.preferences.model = "initial-model".into();
        store.save(&saved).unwrap();

        let lock_path = root.join("desktop.lock");
        for path in [&store.path, &lock_path] {
            let mut perms = fs::metadata(path).unwrap().permissions();
            perms.set_readonly(true);
            fs::set_permissions(path, perms).unwrap();
        }

        saved.preferences.model = "updated-after-readonly".into();
        store.save(&saved).unwrap();
        assert_eq!(
            store.load().unwrap().preferences.model,
            "updated-after-readonly"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
