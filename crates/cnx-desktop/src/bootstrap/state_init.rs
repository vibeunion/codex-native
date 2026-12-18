use super::*;

fn new_input<V: 'static>(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

fn new_masked_input<V: 'static>(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder(placeholder)
    })
}

fn new_prefilled_input<V: 'static>(
    placeholder: impl Into<SharedString>,
    initial: Option<String>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder);
        if let Some(val) = initial {
            s.set_value(val, window, cx);
        }
        s
    })
}

fn non_empty(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_string())
}

pub(super) fn init_settings_ui_state(
    preferences: &desktop_state::Preferences,
    api_base: &str,
    model_identifier: &str,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> ui_state::SettingsUiState {
    let language = preferences.language;
    let settings_general_language = cx.new(|cx| {
        SelectState::new(
            settings::settings_choices(vec!["中文".into(), "English".into()]),
            Some(IndexPath::new(if language == Language::Chinese {
                0
            } else {
                1
            })),
            window,
            cx,
        )
    });
    let settings_appearance_theme = cx.new(|cx| {
        SelectState::new(
            settings::settings_choices(settings::theme_labels(language)),
            Some(IndexPath::new(settings::theme_index(preferences.theme))),
            window,
            cx,
        )
    });
    let settings_engine = cx.new(|cx| {
        SelectState::new(
            settings::settings_choices(settings::engine_labels(language)),
            Some(IndexPath::new(settings::engine_index(preferences.engine))),
            window,
            cx,
        )
    });
    let settings_auth_provider = cx.new(|cx| {
        SelectState::new(
            settings::settings_choices(settings::auth_provider_labels(language)),
            Some(IndexPath::new(settings::auth_provider_index(
                preferences.auth_provider,
            ))),
            window,
            cx,
        )
    });
    let settings_footer_language = cx.new(|cx| {
        SelectState::new(
            settings::settings_choices(vec!["中文".into(), "English".into()]),
            Some(IndexPath::new(if language == Language::Chinese {
                0
            } else {
                1
            })),
            window,
            cx,
        )
    });
    let settings_footer_theme = cx.new(|cx| {
        SelectState::new(
            settings::settings_choices(settings::theme_labels(language)),
            Some(IndexPath::new(settings::theme_index(preferences.theme))),
            window,
            cx,
        )
    });
    let settings_search_ph = match language {
        Language::Chinese => "搜索所有设置项...",
        Language::English => "Search settings...",
    };
    let settings_search_input = new_input(settings_search_ph, window, cx);
    let settings_base_input = new_prefilled_input(
        "https://api.example.com/v1",
        Some(api_base.to_string()),
        window,
        cx,
    );
    let settings_key_input = new_masked_input(language.text().api_key_placeholder, window, cx);
    let settings_model_input =
        new_prefilled_input("", Some(model_identifier.to_string()), window, cx);
    let font_val = desktop_state::commit_ui_font_size(&preferences.ui_font_size_px.to_string(), 14)
        .to_string();
    let settings_font_input = new_prefilled_input("", Some(font_val), window, cx);
    let code_font_val =
        desktop_state::commit_code_font_size(&preferences.code_font_size_px.to_string(), 13)
            .to_string();
    let settings_code_font_input = new_prefilled_input("", Some(code_font_val), window, cx);
    let term_font_val = desktop_state::commit_terminal_font_size(
        &preferences.terminal_font_size_px.to_string(),
        13,
    )
    .to_string();
    let settings_terminal_font_input = new_prefilled_input("", Some(term_font_val), window, cx);

    ui_state::SettingsUiState {
        settings_general_language,
        settings_engine,
        settings_auth_provider,
        settings_appearance_theme,
        settings_footer_language,
        settings_footer_theme,
        settings_search_input,
        settings_base_input,
        settings_key_input,
        settings_model_input,
        settings_font_input,
        settings_code_font_input,
        settings_terminal_font_input,
        usage_activity_mode: crate::usage_stats_model::UsageActivityMode::Daily,
        usage_trend_range: crate::usage_stats_model::UsageTrendRange::Days30,
        usage_hovered_cell: None,
        usage_hovered_trend_day: None,
        show_settings: false,
        settings_section: settings::section_from_key(preferences.settings_section.as_deref()),
        settings_expanded_cards: HashSet::new(),
        settings_saved: false,
        settings_error: String::new(),
        extensions_tab: 0,
        usage_tab: 0,
        subagent_form_open: false,
        custom_prompt_form_open: false,
        rule_form_open: false,
        hook_form_open: false,
        shortcut_editor_open: false,
        update_repo_editor_open: false,
    }
}

pub(super) fn init_provider_ui_state(
    language: Language,
    provider_registry_store: cnx_runtime::provider_registry::ProviderRegistryStore,
    provider_registry: cnx_runtime::provider_registry::ProviderRegistry,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> ui_state::ProviderUiState {
    let t = language.text();
    let selected_node = provider_registry
        .active_model()
        .and_then(|m| match &m.source {
            cnx_runtime::provider_registry::ModelSource::Channel { channel_id } => {
                Some(settings::ProviderNavSelection::Channel(channel_id.clone()))
            }
            cnx_runtime::provider_registry::ModelSource::Account { account_id } => {
                provider_registry
                    .accounts
                    .iter()
                    .find(|a| a.id == *account_id)
                    .map(|a| settings::ProviderNavSelection::OAuthPool(a.provider))
            }
            cnx_runtime::provider_registry::ModelSource::ProviderPool { provider } => {
                Some(settings::ProviderNavSelection::OAuthPool(*provider))
            }
        })
        .or_else(|| {
            provider_registry
                .channels
                .first()
                .map(|c| settings::ProviderNavSelection::Channel(c.id.clone()))
        })
        .or_else(|| {
            provider_registry
                .accounts
                .first()
                .map(|a| settings::ProviderNavSelection::OAuthPool(a.provider))
        })
        .unwrap_or(settings::ProviderNavSelection::AddTemplatePicker);

    let (loaded_channel_id, init_name, init_base, init_wire, init_key) =
        if let settings::ProviderNavSelection::Channel(ref ch_id) = selected_node {
            if let Some(ch) = provider_registry.channels.iter().find(|c| c.id == *ch_id) {
                let creds = CredentialStore::new(CredentialStore::default_path());
                let saved_key = creds
                    .get_channel_key(&ch.id)
                    .ok()
                    .flatten()
                    .map(|k| k.api_key);
                (
                    Some(ch.id.clone()),
                    Some(ch.name.clone()),
                    Some(ch.base_url.clone()),
                    ch.wire_api,
                    saved_key,
                )
            } else {
                (
                    None,
                    None,
                    None,
                    cnx_runtime::provider_registry::WireApi::ChatCompletions,
                    None,
                )
            }
        } else {
            (
                None,
                None,
                None,
                cnx_runtime::provider_registry::WireApi::ChatCompletions,
                None,
            )
        };

    let channel_name_input = new_prefilled_input(t.ph_channel_name, init_name, window, cx);
    let channel_base_input =
        new_prefilled_input("https://api.example.com/v1", init_base, window, cx);
    let channel_key_input = new_masked_input(t.api_key_placeholder, window, cx);
    if let Some(secret) = init_key.filter(|s| !s.trim().is_empty()) {
        channel_key_input.update(cx, |inp, cx| inp.set_value(secret, window, cx));
    }

    let account_oauth_provider = cx.new(|cx| {
        SelectState::new(
            settings::settings_choices(settings::oauth_only_provider_labels(language)),
            Some(IndexPath::new(0)),
            window,
            cx,
        )
    });
    let discovery_search_ph = match language {
        Language::Chinese => "搜索远程模型 ID / 厂商（如 claude、gpt-5、deepseek）...",
        Language::English => "Filter remote models by ID or vendor...",
    };
    ui_state::ProviderUiState {
        provider_registry_store,
        provider_registry,
        selected_node,
        loaded_channel_id,
        account_label_input: new_input(t.ph_account_label, window, cx),
        account_oauth_provider,
        channel_name_input,
        channel_base_input,
        channel_key_input,
        channel_wire_api: init_wire,
        channel_fetching_id: None,
        model_search_input: new_input(t.ph_model_search, window, cx),
        model_status_filter: settings::ModelStatusFilter::All,
        custom_model_input: new_input(t.ph_custom_model, window, cx),
        discovery_open: false,
        discovery_channel_id: None,
        discovered_models: Vec::new(),
        discovery_selected_ids: HashSet::new(),
        discovery_search_input: new_input(discovery_search_ph, window, cx),
        discovery_vendor_filter: None,
        discovery_unadded_only: false,
        probing_model_key: None,
        model_probe_results: HashMap::new(),
        editing_metadata_model_key: None,
        meta_display_name_input: new_input("Display Name", window, cx),
        meta_context_window_input: new_input("128000", window, cx),
        meta_max_output_input: new_input("16384", window, cx),
        meta_vision_override: None,
        ccswitch_link_input: new_masked_input(
            "ccswitch://v1/import?resource=provider&app=codex&...",
            window,
            cx,
        ),
        ccswitch_preview: None,
        ccswitch_activate: false,
        ccswitch_error: String::new(),
    }
}

pub(super) fn init_sidebar_state(
    t: &'static I18nText,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> ui_state::SidebarState {
    ui_state::SidebarState {
        sidebar_visible: true,
        search_open: false,
        search_input: new_input(t.ph_search_tasks, window, cx),
        task_filter: workbench::TaskFilter::All,
        sidebar_status_filter: SidebarStatusFilter::All,
        sidebar_tag_filter: None,
        tag_editor_session_id: None,
        tag_input: new_input(t.ph_tag_name, window, cx),
        sidebar_batch_mode: false,
        sidebar_selected_ids: HashSet::new(),
        show_archived_sessions: false,
        show_all_project_threads: false,
        renaming_session_id: None,
        rename_session_input: cx.new(|cx| InputState::new(window, cx)),
        selected_nav: "chat",
    }
}

pub(super) fn init_project_nav_state(
    workspace_dir: &std::path::Path,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> ui_state::ProjectNavState {
    let project_menu = cx.new(|cx| {
        gpui_kit::component::list::ListState::new(
            projects::ProjectList::new(
                vec![workspace_dir.to_path_buf()],
                workspace_dir.to_path_buf(),
            ),
            window,
            cx,
        )
        .searchable(true)
    });
    ui_state::ProjectNavState {
        project_menu,
        project_menu_open: false,
        project_selecting: false,
        project_navigation_generation: 0,
        project_error: String::new(),
        project_trigger_focus: cx.focus_handle(),
        project_selection: None,
        project_tree_groups: Vec::new(),
        collapsed_projects: HashSet::new(),
        standalone_threads: Vec::new(),
        recents_collapsed: false,
        draft_execution_target: ui_state::DraftExecutionTarget::Local,
        draft_execution_preparing: false,
    }
}

pub(super) fn init_github_state(workspace_dir: &std::path::Path) -> app_state::GitHubState {
    let detected_host = github::detect_code_review_host_opt(workspace_dir);
    app_state::GitHubState {
        gh_prs: Vec::new(),
        gh_issues: Vec::new(),
        gh_loading: false,
        gh_error: String::new(),
        gh_selected_pr_comments: Vec::new(),
        pr_reply_target: None,
        gh_workflow_runs: Vec::new(),
        gh_actions_notice: String::new(),
        gh_review_event: github::PrReviewEvent::Comment,
        gh_pr_annotations: HashMap::new(),
        gh_issue_comments_open: None,
        gh_issue_comments: HashMap::new(),
        gh_releases: Vec::new(),
        gh_release_draft: true,
        gh_local_workflows: Vec::new(),
        pr_create_open: false,
        pr_draft_mode: false,
        pr_include_template: true,
        pr_merge_strategy: github::PrMergeStrategy::default(),
        active_pr_diff_number: None,
        active_pr_diff_files: Vec::new(),
        active_pr_diff_selected: None,
        active_pr_diff_revision: None,
        gh_pr_meta_target: None,
        gh_security_open: false,
        gh_security_alerts: Vec::new(),
        gh_security_notice: String::new(),
        gh_inbox_open: false,
        gh_review_requested_prs: Vec::new(),
        gh_notifications: Vec::new(),
        gh_inbox_notice: String::new(),
        gh_wf_jobs_target: None,
        gh_wf_jobs: Vec::new(),
        gh_issue_meta_target: None,
        inputs: None,
        gh_wf_artifacts_target: None,
        gh_wf_artifacts: Vec::new(),
        gh_wf_artifacts_busy: false,
        gh_ci_env_open: false,
        gh_ci_env_busy: false,
        gh_repo_variables: Vec::new(),
        gh_repo_secrets: Vec::new(),
        gh_repo_environments: Vec::new(),
        gh_var_name_input: None,
        gh_var_value_input: None,
        gh_issue_templates: Vec::new(),
        gh_gists_open: false,
        gh_gists_busy: false,
        gh_gists: Vec::new(),
        gh_gist_preview: None,
        gh_gist_confirm_delete: None,
        gh_pr_commits_target: None,
        gh_pr_commits: Vec::new(),
        gh_branch_protection: None,
        gh_branch_protection_notice: String::new(),
        gh_milestones_open: false,
        gh_milestones_busy: false,
        gh_milestones: Vec::new(),
        gh_milestone_title_input: None,
        gh_milestone_due_input: None,
        gh_workflow_audit_open: false,
        gh_workflow_audit_findings: Vec::new(),
        gh_labels_open: false,
        gh_labels_busy: false,
        gh_labels: Vec::new(),
        gh_label_name_input: None,
        gh_label_color_input: None,
        gh_label_desc_input: None,
        gh_label_confirm_delete: None,
        gh_discussions_open: false,
        gh_discussions_busy: false,
        gh_discussions: Vec::new(),
        gh_discussion_selected: None,
        gh_discussion_reply_input: None,
        gh_discussions_notice: String::new(),
        gh_search_open: false,
        gh_search_busy: false,
        gh_search_kind: github::GhSearchKind::Code,
        gh_search_repo_only: true,
        gh_search_input: None,
        gh_search_hits: Vec::new(),
        gh_caches_open: false,
        gh_caches_busy: false,
        gh_caches: Vec::new(),
        gh_cache_confirm_delete: None,
        gh_release_assets_tag: None,
        gh_release_assets_busy: false,
        gh_release_assets: Vec::new(),
        gh_release_upload_path_input: None,
        gh_more_tools_open: false,
        gh_stack_tree_open: false,
        gh_stack_busy: false,
        gh_deployments_open: false,
        gh_deployments_busy: false,
        gh_deployments: Vec::new(),
        gh_rulesets_open: false,
        gh_rulesets_busy: false,
        gh_rulesets: Vec::new(),
        gh_insights_open: false,
        gh_insights_busy: false,
        gh_repo_insights: None,
        gh_timeline_target: None,
        gh_timeline_busy: false,
        gh_timeline_events: Vec::new(),
        gh_recents_open: true,
        code_review_host: detected_host.unwrap_or_default(),
        code_review_remote_available: detected_host.is_some(),
        code_review_inbox_section: github::PrInboxSection::Assigned,
        gitlab_mrs: Vec::new(),
        code_review_selected_pr: None,
        code_review_right_tab: 0,
        cr_inline_comment_target: None,
        cr_inline_comment_input: None,
        cr_label_filter_input: None,
        cr_label_popover_open: false,
        cr_show_collapsed_tests: false,
        cr_more_popover_open: false,
        cr_inbox_more_open: false,
        cr_ai_loading: false,
    }
}

pub(super) fn init_git_tools_state(
    t: &'static I18nText,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> app_state::GitToolsState {
    app_state::GitToolsState {
        git_hook_status: cnx_runtime::git_hooks::LocalGitHookStatus::default(),
        git_hook_cmd_input: new_input(t.ph_git_hook_cmd, window, cx),
        git_hook_secrets: true,
        git_hook_notice: String::new(),
        blame_visible: false,
        blame_lines: Vec::new(),
        blame_ownership: Vec::new(),
        git_graph_entries: Vec::new(),
        git_reflog_entries: Vec::new(),
        git_history_subtab: 0,
        commit_diff_preview: None,
        commit_diff_loading: false,
        file_history_visible: false,
        file_history_loading: false,
        file_history_entries: Vec::new(),
        file_history_diff_preview: None,
        git_remotes: Vec::new(),
        git_remote_name_input: None,
        git_remote_url_input: None,
        git_squash_count_input: None,
        git_squash_msg_input: None,
        git_log_search_input: None,
        git_log_search_mode: review::GitLogSearchMode::MessageGrep,
        git_log_search_hits: Vec::new(),
        git_log_search_busy: false,
        worktree_compare_report: None,
        worktree_compare_busy: false,
        staged_secret_findings: Vec::new(),
        staged_secret_scan_done: false,
        staged_secret_scan_busy: false,
        git_compare_base_input: None,
        git_compare_head_input: None,
        git_compare_report: None,
        git_compare_busy: false,
        git_ignore_explanation: None,
        git_ignore_source_jump: None,
        git_identity_open: false,
        git_identity_config: None,
        git_identity_name_input: None,
        git_identity_email_input: None,
        git_identity_gpgsign: false,
        git_identity_busy: false,
        codeowners_suggested: Vec::new(),
        codeowners_source: None,
        confirm_force_lease_push: false,
        projects_status_open: false,
        projects_status_busy: false,
        projects_status_rows: Vec::new(),
        git_bisect_state: review::GitBisectState::default(),
        git_bisect_bad_input: None,
        git_bisect_good_input: None,
        git_bisect_cmd_input: None,
        git_bisect_busy: false,
        git_autosquash_base_input: None,
        confirm_restore_file_ref: None,
        git_bloat_open: false,
        git_bloat_busy: false,
        git_large_blobs: Vec::new(),
        git_staged_large_files: Vec::new(),
    }
}

pub(super) fn init_dev_tools_state(
    preferences: &desktop_state::Preferences,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> app_state::FileDevToolsState {
    app_state::FileDevToolsState {
        env_editor_open: false,
        env_selected_file: ".env".to_string(),
        env_snapshot: None,
        env_revealed_keys: HashSet::new(),
        env_new_key_input: new_input("KEY (e.g. OPENAI_API_KEY)", window, cx),
        env_new_val_input: new_input("VALUE...", window, cx),
        env_notice: String::new(),
        local_dev_ports: Vec::new(),
        local_dev_ports_loading: false,
        local_dev_ports_notice: String::new(),
        containers_open: false,
        containers_loading: false,
        containers_runtime: String::new(),
        local_containers: Vec::new(),
        container_logs_preview: None,
        containers_notice: String::new(),
        workspace_stats_open: false,
        workspace_stats: None,
        workspace_stats_loading: false,
        workspace_stats_notice: String::new(),
        http_scratchpad_open: false,
        http_scratchpad_busy: false,
        http_scratchpad_method: "GET".to_string(),
        http_scratchpad_url_input: new_prefilled_input(
            "http://127.0.0.1:3000/api/health",
            Some("http://127.0.0.1:3000/api/health".to_string()),
            window,
            cx,
        ),
        http_scratchpad_headers_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 4)
                .placeholder("Content-Type: application/json")
        }),
        http_scratchpad_body_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("{\"key\": \"value\"}")
        }),
        http_scratchpad_response: None,
        http_scratchpad_error: String::new(),
        ws_todos_open: false,
        ws_todos_busy: false,
        ws_todos_filter: "ALL".to_string(),
        ws_todos_report: None,
        ws_deps_open: false,
        ws_deps_busy: false,
        ws_deps_report: None,
        ws_deps_notice: String::new(),
        ws_caches_open: false,
        ws_caches_busy: false,
        ws_caches: Vec::new(),
        ws_cache_confirm_path: None,
        ws_caches_notice: String::new(),
        file_outline_open: false,
        file_more_tools_open: false,
        file_preview_sqlite: None,
        sqlite_sql_input: new_prefilled_input(
            "SELECT * FROM table LIMIT 25",
            Some("SELECT name, type FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'".to_string()),
            window,
            cx,
        ),
        sqlite_query_error: String::new(),
        sqlite_busy: false,
        quality_tools: Vec::new(),
        quality_run_busy: false,
        quality_last_result: None,
        quality_last_refs: Vec::new(),
        quality_last_output: SharedString::default(),
        file_tests_open: false,
        file_test_busy: false,
        file_test_last_result: None,
        file_preview_tabular: None,
        file_tabular_raw_mode: preferences.preferred_tabular_raw_mode,
        file_tabular_filter_input: new_input("Filter rows / 搜索单元格...", window, cx),
        file_preview_image: None,
        file_preview_image_meta: None,
        file_preview_image_bytes: None,
        flaky_runner_open: false,
        flaky_cmd_input: None,
        flaky_busy: false,
        flaky_report: None,
        flaky_failure_refs: Vec::new(),
        flaky_failure_output: SharedString::default(),
        workspace_tasks_open: false,
        workspace_tasks: Vec::new(),
        workspace_task_filter_input: None,
        workspace_task_busy: false,
        workspace_task_last_result: None,
        workspace_task_last_refs: Vec::new(),
        workspace_task_last_output: SharedString::default(),
        file_preview_markdown: None,
        file_markdown_raw_mode: preferences.preferred_markdown_raw_mode,
        file_preview_json: None,
        file_diff_base: None,
        file_local_diff: None,
        file_binary_inspect: None,
        file_hex_mode: false,
        file_config_inspect: None,
        file_preview_pptx: None,
        pptx_slide_idx: 0,
        pptx_zoom_pct: 100,
        file_preview_docx_blocks: None,
        file_preview_xlsx: None,
        pdf_raster_page: None,
        pdf_page_idx: 1,
        pdf_zoom_pct: 100,
        pdf_page_image: None,
        pdf_search_input: new_input("在 PDF 中搜索文本 / Search in PDF...", window, cx),
        pdf_pins: Vec::new(),
        tabular_sort_col: None,
        tabular_sort_order: file_browser::TabularSortOrder::Asc,
        archive_entries: None,
        archive_selected_path: None,
        archive_selected_member: None,
        archive_member_image: None,
        latex_compile_preview: None,
        html_svg_preview: None,
        html_svg_raster_image: None,
        html_svg_raw_mode: false,
    }
}

pub(super) fn init_agentconfig_state(
    agentconfig_configurations: Vec<agentconfig_sources::Configuration>,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> app_state::AgentConfigState {
    app_state::AgentConfigState {
        agentconfig_password_input: cx.new(|cx| InputState::new(window, cx).masked(true)),
        agentconfig_backup_password_input: cx.new(|cx| InputState::new(window, cx).masked(true)),
        agentconfig_url_input: new_input("https://example.com/team.acfg", window, cx),
        agentconfig_model_select: cx
            .new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx)),
        agentconfig_pending_raw: None,
        agentconfig_pending_preview: None,
        agentconfig_resolved_import: None,
        agentconfig_status: String::new(),
        agentconfig_utility_status: String::new(),
        agentconfig_backup_expanded: false,
        agentconfig_configurations,
        agentconfig_pending_source: None,
        agentconfig_source_checked_at: None,
        agentconfig_pending_target: None,
        agentconfig_pending_original: None,
        agentconfig_fetch_generation: 0,
        agentconfig_fetching: false,
        agentconfig_fetch_abort: None,
        agentconfig_remove_target: None,
    }
}

pub(super) fn init_codex_import_state() -> app_state::CodexImportState {
    app_state::CodexImportState {
        codex_import_discovery: None,
        codex_import_selected_projects: HashSet::new(),
        codex_import_relocations: HashMap::new(),
        codex_import_include_archived: false,
        codex_import_include_exec: false,
        codex_import_update_existing: false,
        codex_import_full_migration: true,
        codex_import_scanning: false,
        codex_import_running: false,
        codex_import_status: String::new(),
        codex_import_error: String::new(),
        codex_import_candidate: None,
    }
}

pub(super) fn init_sync_remote_state() -> app_state::SyncRemoteState {
    app_state::SyncRemoteState {
        inputs: None,
        proxy_notice: String::new(),
        proxy_probing: false,
        gist_sync_busy: false,
        gist_sync_status: String::new(),
        gist_poll_task: None,
        gist_sync_dirty_at: None,
        remote_sandboxes: Vec::new(),
        remote_busy: false,
        remote_notice: String::new(),
        remote_files_cache: Vec::new(),
        remote_full_diff_cache: String::new(),
        remote_file_preview_loading: false,
        direct_remote_busy: false,
        direct_remote_notice: String::new(),
        update_checking: false,
        update_downloading: false,
        update_info: None,
        update_notice: String::new(),
        update_downloaded_path: None,
        multi_root_statuses: Vec::new(),
        multi_root_busy: bool::default(),
        multi_root_notice: String::new(),
        cached_docs: Vec::new(),
        doc_cache_busy: false,
        doc_scope_workspace: true,
        doc_cache_notice: String::new(),
        marketplace_kind_filter: None,
        marketplace_index: None,
        marketplace_loading: false,
        marketplace_notice: String::new(),
        marketplace_installing_id: None,
        mcp_catalog_category: "All".into(),
        mcp_registry_results: Vec::new(),
        mcp_registry_loading: false,
        mcp_registry_notice: String::new(),
        browser_cdp_probe: None,
        browser_cdp_notice: String::new(),
        browser_bridge_status: None,
        browser_native_debug: None,
        browser_bridge_busy: false,
        local_memories: Vec::new(),
        memory_editing_id: None,
        memory_scope_workspace: true,
        memory_notice: String::new(),
        memory_consolidating: false,
        remote_ctrl_notice: String::new(),
        ssh_discovered_hosts: Vec::new(),
    }
}

pub(super) fn init_review_ui_state(
    t: &'static I18nText,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> app_state::ReviewUiState {
    app_state::ReviewUiState {
        review_visible: false,
        review_search: new_input(t.ph_review_search, window, cx),
        review_files_scroll: ScrollHandle::new(),
        review_comment_target: None,
        review_comment_input: new_input(t.ph_review_comment, window, cx),
        review_commit_input: new_input(t.ph_review_commit, window, cx),
        review_pr_title_input: new_input(t.ph_review_pr_title, window, cx),
        review_action_busy: false,
        review_action_notice: String::new(),
        ai_commit_busy: false,
        review_all_files_mode: false,
        review_collapsed_files: HashSet::new(),
        review_manually_expanded_files: HashSet::new(),
        review_all_diffs: HashMap::new(),
        review_patch_path_input: new_input(".codex-review.patch", window, cx),
        review_image_path: None,
        review_image_before: None,
        review_image_after: None,
        ai_review_findings: Vec::new(),
        ai_review_session_id: None,
        ai_review_notice: String::new(),
        review_highlight_line: None,
        review_turn_id: None,
        stash_msg_input: new_input(t.ph_stash_msg, window, cx),
        stash_diff_preview: String::new(),
        review_custom_base_ref: None,
        review_inline_edit_open: false,
        review_inline_editor_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 18)
                .placeholder("编辑当前 Review 文件内容并保存...")
        }),
        review_new_branch_input: new_input("feat/my-branch", window, cx),
        review_new_tag_input: None,
        review_diff_search_input: new_input("Find in diff...", window, cx),
        review_file_filter_input: new_input("过滤变更文件 / Filter changed files...", window, cx),
        review_rebase_in_progress: false,
        review_rename_branch_input: new_input("重命名当前分支 / Rename branch...", window, cx),
        review_advanced_git_open: false,
        side_pane_detached: false,
        side_pane_focus: cx.focus_handle(),
    }
}

pub(super) fn init_terminal_ui_state(
    t: &'static I18nText,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> app_state::TerminalUiState {
    app_state::TerminalUiState {
        terminal_visible: false,
        terminal_detached: false,
        terminal_tools_drawer_open: false,
        terminal_workspaces: Vec::new(),
        active_workspace_group_id: None,
        next_terminal_seq: 1,
        terminal_input: new_input(t.ph_terminal_cmd, window, cx),
        terminal_output_scroll: ScrollHandle::new(),
        pty_poll_task: None,
        terminal_action_editor_open: false,
        terminal_action_label_input: new_input(t.ph_terminal_action_label, window, cx),
        terminal_action_cmd_input: new_input(t.ph_terminal_action_cmd, window, cx),
        terminal_search_input: new_input("搜索终端输出...", window, cx),
        terminal_pty_focus: cx.focus_handle(),
        pty_rename_input: new_input("Tab name...", window, cx),
        terminal_broadcast_open: false,
        terminal_broadcast_input: new_input("向全部 PTY 标签广播命令...", window, cx),
        pty_snippets_open: false,
        pty_snippet_store: file_browser::TerminalSnippetStore::default(),
        pty_snippet_input: None,
        pty_snippet_filter_input: None,
        terminal_pty_scroll: gpui::UniformListScrollHandle::new(),
        terminal_last_ver: std::cell::Cell::new((0, 0)),
    }
}

pub(super) fn init_automation_state(
    automations: Vec<desktop_state::Automation>,
    automation_inbox: Vec<desktop_state::AutomationInboxItem>,
    automation_runs: Vec<desktop_state::AutomationRunRecord>,
) -> app_state::AutomationState {
    app_state::AutomationState {
        automation_inbox,
        automations_tab: 0,
        automation_schedule_kind: desktop_state::AutomationScheduleKind::Interval,
        automation_use_worktree: true,
        automation_gh_notice: String::new(),
        automation_runs,
        automation_run_starts: HashMap::new(),
        automation_trigger_kind: desktop_state::AutomationTriggerKind::Schedule,
        automation_reuse_thread: false,
        automation_watch_fingerprint: 0,
        automation_git_head: String::new(),
        automations,
        automation_form: false,
        automation_editing: None,
        automation_form_workspace: None,
        automation_form_model: None,
        automation_form_effort: None,
        automation_error: String::new(),
        inbox_apply_confirm: None,
        timer: None,
        inputs: None,
    }
}

pub(super) fn init_mcp_ui_state() -> app_state::McpUiState {
    app_state::McpUiState {
        selected_mcp_nav: String::new(),
        mcp_form_open: false,
        mcp_transport: cnx_runtime::mcp::McpTransport::StreamableHttp,
        mcp_notice: String::new(),
        mcp_inspector_server_id: None,
        mcp_inspector_output: String::new(),
        mcp_resource_preview: None,
        mcp_logs_expanded: HashSet::new(),
        mcp_logs_snapshot: HashMap::new(),
        inputs: None,
    }
}

pub(super) fn init_skill_prompt_state(
    disabled_skills: HashSet<String>,
    skill_eval_target_id: String,
) -> app_state::SkillPromptState {
    app_state::SkillPromptState {
        skills_tab: 0,
        skill_add_drawer_open: false,
        disabled_skills,
        skill_editor_open: false,
        skill_editing_path: None,
        skill_status_notice: String::new(),
        skill_translate_busy: false,
        skill_translate_task: None,
        skill_record_open: false,
        skill_record_notice: String::new(),
        github_skill_results: Vec::new(),
        github_skill_busy: false,
        github_skill_notice: String::new(),
        skill_eval_target_id,
        skill_eval_report: None,
        custom_prompts: Vec::new(),
        prompt_library_open: false,
        prompt_selected_idx: None,
        prompt_var_inputs: Vec::new(),
        prompt_notice: String::new(),
        prompt_history_cursor: None,
        prompt_history_stashed_draft: String::new(),
        prompt_history_search_open: false,
        inputs: None,
    }
}

pub(super) fn init_policy_hooks_state(
    approval_rules: Vec<cnx_runtime::ApprovalRule>,
    project_approval_rules: Vec<cnx_runtime::ApprovalRule>,
    lifecycle_hooks: Vec<cnx_runtime::HookConfig>,
) -> app_state::PolicyHooksState {
    app_state::PolicyHooksState {
        approval_rules,
        project_approval_rules,
        rule_action: cnx_runtime::ApprovalRuleAction::Allow,
        rule_scope: cnx_runtime::ApprovalRuleScope::Project,
        lifecycle_hooks,
        hook_event: cnx_runtime::HookEvent::Stop,
        hook_block_on_failure: false,
        codex_approval_rules: Vec::new(),
        rule_sim_result: String::new(),
        rule_add_decision: cnx_runtime::codex_rules::CodexRuleDecision::Allow,
        dlp_redacted_count: 0,
        budget_notice: String::new(),
        audit_entries: Vec::new(),
        audit_notice: String::new(),
        dlp_test_result: String::new(),
        inputs: None,
    }
}

pub(super) fn init_workspace_ops_state(
    t: &'static I18nText,
    workspace_dir: &std::path::Path,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> app_state::WorkspaceOpsState {
    app_state::WorkspaceOpsState {
        open_file_tabs: Vec::new(),
        file_tabs_scroll: ScrollHandle::new(),
        worktree_entries: Vec::new(),
        worktree_health: Vec::new(),
        worktree_loading: false,
        worktree_notice: String::new(),
        wt_setup_editor_open: false,
        worktree_advanced_open: false,
        wt_setup_script_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 14)
                .placeholder("#!/bin/sh\n...")
        }),
        wt_setup_notice: String::new(),
        wt_hydrate_json_input: cx.new(|cx| {
            TextareaState::new(window, cx).auto_grow(4, 10).placeholder(
                "{\n  \"copy_default_env\": true,\n  \"copy_files\": [\".env.local\"]\n}",
            )
        }),
        wt_hydrate_json_notice: String::new(),
        ws_search_query_input: new_input(t.ph_ws_search_query, window, cx),
        ws_search_path_input: new_input(t.ph_ws_search_path, window, cx),
        ws_search_regex: false,
        ws_search_case: false,
        ws_search_hybrid: false,
        ws_index_stats: None,
        ws_hybrid_results: Vec::new(),
        ws_search_results: Arc::new(Vec::new()),
        ws_search_busy: false,
        ws_search_notice: String::new(),
        ws_replace_open: false,
        ws_replace_input: new_input("替换为 / Replace with (支持 Regex $1)...", window, cx),
        ws_replace_preview: None,
        ws_replace_busy: false,
        file_tree_expanded: HashSet::new(),
        selected_preview_file: None,
        preview_file_content: String::new(),
        preview_line_start: None,
        preview_line_end: None,
        preview_edit_mode: false,
        preview_edit_baseline: None,
        pending_dirty_close_tab: None,
        preview_edit_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 20)
                .placeholder(t.ph_preview_edit)
        }),
        preview_save_notice: String::new(),
        file_preview_pdf: None,
        pdf_find_input: new_input("在 PDF 中搜索 / Find in PDF...", window, cx),
        file_preview_generation: 0,
        file_tree_show_dotfiles: false,
        file_tree_filter_input: new_input("Filter files...", window, cx),
        file_tree_new_path_input: new_input("path/to/new_file.rs", window, cx),
        file_tree_rename_input: new_input("path/to/renamed.rs", window, cx),
        file_tree_notice: String::new(),
        selected_checkpoint_turn: None,
        selected_checkpoint_file: None,
        checkpoint_diff_preview: String::new(),
        lsp_manager: Some(Arc::new(cnx_runtime::lsp::LspManager::new(
            workspace_dir.to_path_buf(),
        ))),
        lsp_servers: Vec::new(),
        lsp_diagnostics: Vec::new(),
        lsp_loading: false,
        problems_diagnostics: Vec::new(),
        problems_loading: false,
        problems_severity_filter: 0,
        problems_notice: String::new(),
        problems_more_tools_open: false,
        detected_devcontainer: None,
        devcontainer_busy: false,
        clone_repo_input: new_input(t.ph_clone_repo, window, cx),
        clone_repo_open: false,
        clone_repo_busy: false,
        clone_repo_notice: String::new(),
        clone_repo_dest_parent: workspace_dir
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| workspace_dir.to_path_buf()),
        clone_repo_selecting_dir: false,
        clone_repo_dir_task: None,
        clone_repo_prefilled_from_clipboard: false,
        clone_repo_error: false,
    }
}

pub(super) fn init_dev_preview_state(cx: &mut Context<PiDesktopApp>) -> app_state::DevPreviewState {
    app_state::DevPreviewState {
        dev_server: Arc::new(cnx_runtime::DevServerManager::new()),
        agent_process_manager: Arc::new(cnx_runtime::ProcessManager::new()),
        dev_server_presets: Vec::new(),
        project_tasks: Vec::new(),
        dev_server_poll_task: None,
        dev_server_notice: String::new(),
        preview_snapshot_bytes: None,
        preview_snapshot_image: None,
        preview_pins: Vec::new(),
        preview_pending_pin: None,
        preview_viewport: cnx_runtime::PreviewViewport::default(),
        preview_console_errors: Vec::new(),
        preview_failed_requests: Vec::new(),
        preview_last_dom_hit: None,
        preview_tabs: Vec::new(),
        preview_last_style_patch: None,
        preview_canvas_bounds: Arc::new(std::sync::Mutex::new(None)),
        preview_cdp_busy: false,
        preview_live_auto_refresh: false,
        preview_canvas_expanded: false,
        preview_tools_open: false,
        preview_canvas_focus: Some(cx.focus_handle().tab_stop(true)),
        preview_last_hover_at: None,
        agent_proc_expanded_id: None,
        agent_proc_show_exited: false,
        inputs: None,
    }
}

impl PiDesktopApp {
    pub(crate) fn ensure_sync_remote_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sync_remote.inputs.is_some() {
            return;
        }
        let t = self.t();
        let preferences = &self.preferences;
        let gist_passphrase_input = new_masked_input(t.ph_gist_passphrase, window, cx);
        let gist_token_input = new_masked_input(t.ph_gist_token, window, cx);
        let remote_token_input = new_masked_input("SANDBOX_BEARER_TOKEN", window, cx);
        let remote_ctrl_relay_key_input = new_masked_input("cnxp_<key_id>_<secret>", window, cx);
        self.sync_remote.inputs = Some(app_state::SyncRemoteInputs {
            proxy_http_input: new_prefilled_input(
                "http://127.0.0.1:7890",
                Some(preferences.proxy.http_proxy.clone()),
                window,
                cx,
            ),
            proxy_https_input: new_prefilled_input(
                "http://127.0.0.1:7890",
                Some(preferences.proxy.https_proxy.clone()),
                window,
                cx,
            ),
            proxy_all_input: new_prefilled_input(
                "socks5://127.0.0.1:1080",
                Some(preferences.proxy.all_proxy.clone()),
                window,
                cx,
            ),
            proxy_gh_clone_input: new_prefilled_input(
                "https://gh-proxy.com/",
                Some(preferences.proxy.gh_clone_proxy.clone()),
                window,
                cx,
            ),
            proxy_gh_api_input: new_prefilled_input(
                "https://api.github.com",
                Some(preferences.proxy.github_api_proxy.clone()),
                window,
                cx,
            ),
            gist_id_input: new_prefilled_input(
                t.ph_gist_id,
                Some(preferences.gist_sync.gist_id.clone()),
                window,
                cx,
            ),
            gist_passphrase_input: gist_passphrase_input.clone(),
            gist_token_input: gist_token_input.clone(),
            remote_endpoint_input: new_prefilled_input(
                "http://127.0.0.1:7433",
                Some(preferences.remote_sandbox.endpoint_url.clone()),
                window,
                cx,
            ),
            remote_token_input: remote_token_input.clone(),
            remote_image_input: new_prefilled_input(
                "ubuntu:24.04",
                Some(preferences.remote_sandbox.default_image.clone()),
                window,
                cx,
            ),
            remote_repo_input: new_input(t.ph_remote_repo, window, cx),
            direct_remote_target_input: new_prefilled_input(
                t.ph_direct_remote_target,
                non_empty(&preferences.direct_remote.target),
                window,
                cx,
            ),
            direct_remote_dir_input: new_prefilled_input(
                "/workspace",
                Some(preferences.direct_remote.remote_workdir.clone()),
                window,
                cx,
            ),
            direct_remote_port_input: new_prefilled_input(
                "22",
                Some(preferences.direct_remote.ssh_port.to_string()),
                window,
                cx,
            ),
            direct_remote_key_input: new_prefilled_input(
                t.ph_direct_remote_key,
                non_empty(&preferences.direct_remote.identity_file),
                window,
                cx,
            ),
            update_repo_input: new_prefilled_input(
                t.ph_update_repo,
                non_empty(&preferences.update_repo),
                window,
                cx,
            ),
            extra_repo_input: new_input(t.ph_extra_repo, window, cx),
            doc_url_input: new_input("https://docs.example.com/guide", window, cx),
            doc_slug_input: new_input(t.ph_doc_slug, window, cx),
            marketplace_repo_input: new_prefilled_input(
                t.market_repo_placeholder,
                non_empty(&preferences.marketplace_repo),
                window,
                cx,
            ),
            marketplace_search_input: new_input(t.market_search_placeholder, window, cx),
            mcp_registry_search_input: new_input(t.ph_mcp_registry_search, window, cx),
            browser_cdp_url_input: new_prefilled_input(
                "http://127.0.0.1:9222",
                non_empty(&preferences.browser_cdp_url),
                window,
                cx,
            ),
            memory_title_input: new_input(t.ph_memory_title, window, cx),
            memory_content_input: new_input(t.ph_memory_content, window, cx),
            memory_search_input: new_input("Filter memories...", window, cx),
            memory_edit_title_input: new_input(t.ph_memory_title, window, cx),
            memory_edit_content_input: new_input(t.ph_memory_content, window, cx),
            remote_ctrl_port_input: new_prefilled_input(
                "8788",
                Some(preferences.remote_control.bind_port.to_string()),
                window,
                cx,
            ),
            remote_ctrl_host_input: new_prefilled_input(
                "Optional LAN / Mesh Hostname",
                non_empty(&preferences.remote_control.advertise_host),
                window,
                cx,
            ),
            remote_ctrl_webhook_input: new_prefilled_input(
                "Optional Notification Endpoint",
                non_empty(&preferences.remote_control.push_webhook_url),
                window,
                cx,
            ),
            remote_ctrl_relay_url_input: new_prefilled_input(
                "wss://<your-relay-node>:8790",
                non_empty(&preferences.remote_control.relay_endpoint),
                window,
                cx,
            ),
            remote_ctrl_relay_key_input: remote_ctrl_relay_key_input.clone(),
            remote_ctrl_relay_upgrade_input: new_prefilled_input(
                "Optional Renewal / Billing Page URL",
                non_empty(&preferences.remote_control.relay_upgrade_url),
                window,
                cx,
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let secrets = cx
                .background_executor()
                .spawn(async move {
                    let store = CredentialStore::new(CredentialStore::default_path());
                    (
                        store
                            .get_named_secret("gist_sync_passphrase")
                            .ok()
                            .flatten(),
                        store.get_named_secret("gist_sync_token").ok().flatten(),
                        store
                            .get_named_secret("remote_sandbox_token")
                            .ok()
                            .flatten(),
                        store
                            .get_named_secret("remote_relay_license_key")
                            .ok()
                            .flatten(),
                    )
                })
                .await;
            let _ = this.update_in(cx, |_, window, cx| {
                if let Some(val) = secrets.0 {
                    if gist_passphrase_input.read(cx).value().is_empty() {
                        gist_passphrase_input.update(cx, |s, cx| s.set_value(val, window, cx));
                    }
                }
                if let Some(val) = secrets.1 {
                    if gist_token_input.read(cx).value().is_empty() {
                        gist_token_input.update(cx, |s, cx| s.set_value(val, window, cx));
                    }
                }
                if let Some(val) = secrets.2 {
                    if remote_token_input.read(cx).value().is_empty() {
                        remote_token_input.update(cx, |s, cx| s.set_value(val, window, cx));
                    }
                }
                if let Some(val) = secrets.3 {
                    if remote_ctrl_relay_key_input.read(cx).value().is_empty() {
                        remote_ctrl_relay_key_input
                            .update(cx, |s, cx| s.set_value(val, window, cx));
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn ensure_policy_hooks_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.policy_hooks.inputs.is_some() {
            return;
        }
        let t = self.t();
        let preferences = &self.preferences;
        let domains_val = (!preferences.sandbox_allowed_domains.is_empty())
            .then(|| preferences.sandbox_allowed_domains.join(", "));
        let session_budget_val = preferences
            .session_budget_usd
            .filter(|v| *v > 0.0)
            .map(|limit| format!("{limit:.2}"));
        let budget_fmt = |limit: f64| (limit > 0.0).then(|| format!("{limit:.2}"));
        let fallback_val = (!preferences.model_routing.fallback_models.is_empty())
            .then(|| preferences.model_routing.fallback_models.join(", "));

        self.policy_hooks.inputs = Some(app_state::PolicyHooksInputs {
            rule_tool_input: new_input("bash / *", window, cx),
            rule_pattern_input: new_input("cargo test * / re:...", window, cx),
            hook_name_input: new_input(t.ph_hook_name, window, cx),
            hook_command_input: new_input("cargo check --quiet", window, cx),
            hook_matcher_input: new_input("write_file|edit_file / *", window, cx),
            sandbox_domains_input: new_prefilled_input(
                "github.com, *.npmjs.org, crates.io",
                domains_val,
                window,
                cx,
            ),
            session_budget_input: new_prefilled_input(
                "e.g. 0.50 (empty = unlimited)",
                session_budget_val,
                window,
                cx,
            ),
            rule_sim_input: new_input("e.g. git push --force", window, cx),
            rule_add_pattern_input: new_input("e.g. cargo test", window, cx),
            budget_daily_input: new_prefilled_input(
                t.ph_budget_unlimited,
                budget_fmt(preferences.budget.daily_usd_limit),
                window,
                cx,
            ),
            budget_session_input: new_prefilled_input(
                t.ph_budget_unlimited,
                budget_fmt(preferences.budget.session_usd_limit),
                window,
                cx,
            ),
            budget_auto_input: new_prefilled_input(
                t.ph_budget_unlimited,
                budget_fmt(preferences.budget.automation_usd_limit),
                window,
                cx,
            ),
            route_subagent_input: new_prefilled_input(
                t.ph_route_subagent,
                non_empty(&preferences.model_routing.subagent_model),
                window,
                cx,
            ),
            route_compact_input: new_prefilled_input(
                t.ph_route_compact,
                non_empty(&preferences.model_routing.compact_model),
                window,
                cx,
            ),
            route_summary_input: new_prefilled_input(
                t.ph_route_summary,
                non_empty(&preferences.model_routing.summary_model),
                window,
                cx,
            ),
            route_review_input: new_prefilled_input(
                "留空跟随主模型 / Leave blank for active model",
                non_empty(&preferences.model_routing.review_model),
                window,
                cx,
            ),
            route_fallback_input: new_prefilled_input(
                "gpt-5,claude-sonnet-4-5,deepseek-chat",
                fallback_val,
                window,
                cx,
            ),
            audit_filter_input: new_input("搜索工具名 / 命令 / 决策...", window, cx),
            dlp_pattern_input: new_input("Custom secret regex / literal...", window, cx),
            dlp_test_input: new_input("Paste sample text to test DLP...", window, cx),
        });
    }

    pub(crate) fn ensure_github_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gh.inputs.is_some() {
            return;
        }
        let t = self.t();
        self.gh.inputs = Some(app_state::GitHubInputs {
            pr_reply_input: new_input("Reply to review thread...", window, cx),
            gh_review_body_input: new_input(t.ph_gh_review_body, window, cx),
            gh_new_issue_title_input: new_input("Issue title...", window, cx),
            gh_new_issue_body_input: new_input("Issue body (optional)...", window, cx),
            gh_new_issue_labels_input: new_input("Labels (comma-separated)...", window, cx),
            gh_issue_reply_input: new_input("Reply to issue...", window, cx),
            gh_release_tag_input: new_input("v0.1.0", window, cx),
            gh_release_title_input: new_input("Release title...", window, cx),
            gh_release_notes_input: new_input("Release notes (optional)...", window, cx),
            gh_wf_inputs_input: new_input("key=value, env=staging", window, cx),
            pr_title_input: new_input(t.ph_pr_title, window, cx),
            pr_body_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .placeholder(t.ph_pr_body)
            }),
            pr_base_input: new_prefilled_input("main", Some("main".to_string()), window, cx),
            gh_pr_labels_input: new_input("Labels: bug, high-priority", window, cx),
            gh_pr_reviewers_input: new_input("Reviewers: @alice, @bob", window, cx),
            gh_filter_input: new_input("过滤 PR / Issue / 分支 / 作者...", window, cx),
            gh_issue_labels_input: new_input("Issue labels: bug, docs", window, cx),
            gh_issue_assignees_input: new_input("Assignees: @alice, @bob", window, cx),
        });
    }

    pub(crate) fn ensure_mcp_ui_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mcp_ui.inputs.is_some() {
            return;
        }
        let t = self.t();
        self.mcp_ui.inputs = Some(app_state::McpUiInputs {
            mcp_name_input: new_input("GitHub MCP", window, cx),
            mcp_command_or_url_input: new_input(t.ph_mcp_command_or_url, window, cx),
            mcp_args_input: new_input("-y @modelcontextprotocol/...", window, cx),
            mcp_header_input: new_input("Authorization=Bearer ...", window, cx),
            mcp_inspector_tool_input: new_input(t.ph_mcp_inspector_tool, window, cx),
            mcp_inspector_args_input: cx.new(|cx| {
                let mut s = TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder("{\"key\": \"value\"}");
                s.set_value("{}", window, cx);
                s
            }),
            mcp_secret_env_key_input: new_input(t.ph_mcp_secret_env, window, cx),
            mcp_secret_name_input: new_input(t.ph_mcp_secret_name, window, cx),
            mcp_elicitation_input: new_input(
                "输入参数 JSON 或纯文本响应 / JSON or text response...",
                window,
                cx,
            ),
        });
    }

    pub(crate) fn ensure_skill_prompt_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.skill_prompt.inputs.is_some() {
            return;
        }
        let t = self.t();
        let skill_search_input = new_input(t.skills_search_placeholder, window, cx);
        self._subscriptions.push(cx.subscribe(
            &skill_search_input,
            |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        self.skill_prompt.inputs = Some(app_state::SkillPromptInputs {
            skill_slug_input: new_input(t.skills_editor_slug_placeholder, window, cx),
            skill_name_input: new_input(t.skills_editor_name_placeholder, window, cx),
            skill_name_en_input: new_input(t.skills_editor_name_en_placeholder, window, cx),
            skill_desc_input: new_input(t.skills_editor_desc_placeholder, window, cx),
            skill_desc_en_input: new_input(t.skills_editor_desc_en_placeholder, window, cx),
            skill_body_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(6, 12)
                    .submit_on_enter(false)
            }),
            skill_github_input: new_input(t.skills_github_placeholder, window, cx),
            skill_record_name_input: new_input(t.skills_record_name_placeholder, window, cx),
            skill_record_desc_input: new_input(t.skills_record_desc_placeholder, window, cx),
            github_skill_repo_input: new_prefilled_input(
                "owner/repo 或 GitHub URL (如 anthropics/skills)",
                Some("anthropics/skills".to_string()),
                window,
                cx,
            ),
            skill_eval_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 6)
                    .placeholder("+ positive test prompt\n- negative non-matching prompt")
            }),
            skill_search_input,
            prompt_name_input: new_input(t.ph_prompt_name, window, cx),
            prompt_desc_input: new_input(t.ph_prompt_desc, window, cx),
            prompt_body_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .placeholder(t.ph_prompt_body)
            }),
            prompt_new_name_input: new_input("team-review", window, cx),
            prompt_new_desc_input: new_input("Short description (optional)", window, cx),
            prompt_history_query_input: new_input("Search prompt history...", window, cx),
        });
    }

    pub(crate) fn ensure_dev_preview_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dev_preview.inputs.is_some() {
            return;
        }
        let t = self.t();
        let initial_dev_cmd = self
            .dev_preview
            .dev_server_presets
            .first()
            .map(|p| p.command.clone());
        self.dev_preview.inputs = Some(app_state::DevPreviewInputs {
            dev_server_cmd_input: new_prefilled_input(
                "npm run dev / cargo run",
                initial_dev_cmd,
                window,
                cx,
            ),
            preview_pin_note_input: new_input(t.ph_preview_pin_note, window, cx),
            preview_pin_x_input: new_prefilled_input(
                "X (0-100%)",
                Some("50".to_string()),
                window,
                cx,
            ),
            preview_pin_y_input: new_prefilled_input(
                "Y (0-100%)",
                Some("50".to_string()),
                window,
                cx,
            ),
            preview_url_input: new_prefilled_input(
                "http://localhost:3000",
                Some("http://localhost:3000".to_string()),
                window,
                cx,
            ),
            preview_type_input: new_input(
                "在预览页面输入文本后点发送 / Type into preview...",
                window,
                cx,
            ),
            agent_proc_stdin_input: new_input(
                "输入 stdin 发送给后台进程 / Send stdin...",
                window,
                cx,
            ),
            style_text_input: new_input("文本 / textContent", window, cx),
            style_font_input: new_input("14px", window, cx),
            style_color_input: new_input("#111827", window, cx),
            style_bg_input: new_input("#ffffff", window, cx),
            style_padding_input: new_input("8px 12px", window, cx),
        });
    }

    pub(crate) fn ensure_automation_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auto_state.inputs.is_some() {
            return;
        }
        self.auto_state.inputs = Some(app_state::AutomationInputs {
            automation_cron_input: new_input("0 9 * * *", window, cx),
            automation_trigger_filter_input: new_input(
                "可选过滤词 / glob / label (e.g. bug)",
                window,
                cx,
            ),
            automation_name: cx.new(|cx| InputState::new(window, cx)),
            automation_prompt: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(5, 7)
                    .submit_on_enter(false)
            }),
            automation_minutes: new_input("60", window, cx),
        });
    }
}

pub(super) fn init_codex_ecosystem_state(
    t: &'static I18nText,
    preferences: &desktop_state::Preferences,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> app_state::CodexEcosystemState {
    let (codex_shell_env_policy, codex_shell_env_from_managed) =
        match preferences.managed_shell_env_policy.as_ref() {
            Some(managed_policy) if !managed_policy.is_default() => (managed_policy.clone(), true),
            _ => (cnx_runtime::CodexShellEnvPolicy::default(), false),
        };
    let (codex_model_catalog, codex_model_catalog_from_managed) =
        if !preferences.managed_model_catalog.is_empty() {
            (preferences.managed_model_catalog.clone(), true)
        } else {
            (Vec::new(), false)
        };
    let context_overrides: Vec<(String, usize)> = codex_model_catalog
        .iter()
        .filter_map(|m| m.context_window.map(|w| (m.slug.clone(), w)))
        .collect();
    if !context_overrides.is_empty() {
        cnx_runtime::compact::register_model_context_windows(&context_overrides);
    }

    app_state::CodexEcosystemState {
        codex_plugins: None,
        codex_plugin_notice: String::new(),
        codex_plugin_busy: false,
        codex_ecosystem_refreshing: false,
        has_external_codex_dir: false,
        codex_marketplace_url_input: new_input(t.ph_codex_marketplace_url, window, cx),
        codex_shell_env_policy,
        codex_shell_env_from_managed,
        codex_model_catalog,
        codex_model_catalog_from_managed,
        codex_memory_overview: None,
        codex_candidate_homes: Vec::new(),
        codex_profiles: Vec::new(),
        active_codex_profile: None,
        codex_workspace_unimported: 0,
        codex_auto_sync_dismissed: false,
        codex_last_fingerprint: 0,
        codex_last_sync_at: None,
        _codex_sync_watcher: None,
        project_codex_toml_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 14)
                .placeholder("model = \"...\"\nreasoning_effort = \"high\"\n")
        }),
        project_codex_toml_notice: String::new(),
        agents_md_override_mode: false,
        agents_md_editor_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 14)
                .placeholder("# AGENTS.md\n...")
        }),
        agents_md_notice: String::new(),
        team_config_notice: String::new(),
        personality_note_input: new_prefilled_input(
            t.ph_personality_note,
            non_empty(&preferences.custom_personality_note),
            window,
            cx,
        ),
        local_llm_providers: Vec::new(),
        local_llm_scanning: false,
        local_llm_notice: String::new(),
        cross_import_notice: String::new(),
        cross_import_busy: false,
        ide_context: None,
        ide_context_attached: false,
        ide_bridge_notice: String::new(),
        ide_ext_statuses: Vec::new(),
        cli_handoff_notice: String::new(),
    }
}

pub(super) fn init_aux_ui_state(
    t: &'static I18nText,
    preferences: &desktop_state::Preferences,
    session_id: &str,
    usage_ledger: Vec<desktop_state::UsageLedgerEntry>,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> app_state::AuxUiState {
    let thread_notes_input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(3, 8)
            .placeholder("记录此线程的复现步骤、环境约束或验证清单 (Markdown)...")
    });
    if let Some(note) = preferences.thread_notes.get(session_id).cloned() {
        if !note.is_empty() {
            thread_notes_input.update(cx, |inp, cx| {
                inp.set_value(note, window, cx);
            });
        }
    }

    app_state::AuxUiState {
        subagent_name_input: new_input(t.ph_subagent_name, window, cx),
        subagent_desc_input: new_input(t.ph_subagent_desc, window, cx),
        subagent_tools_input: new_input(t.ph_subagent_tools, window, cx),
        subagent_prompt_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(t.ph_subagent_prompt)
        }),
        subagent_notice: String::new(),
        subagent_steer_target: None,
        subagent_steer_input: new_input("向运行中 Subagent 发送纠偏指令...", window, cx),
        voice_cli_input: new_prefilled_input(
            "whisper-cli",
            non_empty(&preferences.voice_cli_path),
            window,
            cx,
        ),
        voice_model_input: new_prefilled_input(
            "~/.codex-native/models/whisper/ggml-base-q5_1.bin",
            non_empty(&preferences.voice_model_path),
            window,
            cx,
        ),
        voice_lang_input: new_prefilled_input(
            "auto / zh / en",
            Some(preferences.voice_language.clone()),
            window,
            cx,
        ),
        voice_download_busy: false,
        voice_notice: String::new(),
        voice_prefix: None,
        audio_transcribing: false,
        side_chat_open: false,
        side_chat_messages: Vec::new(),
        side_chat_input: new_input(t.ph_side_chat, window, cx),
        side_chat_busy: false,
        side_chat_error: None,
        side_chat_task: None,
        active_side_chat_id: None,
        dismissed_interrupted_sessions: HashSet::new(),
        last_blocked_action: None,
        worktree_checkout_warning: None,
        open_file_disk_stamp: None,
        browser_dirty_nav_confirm: None,
        status_popover_tab: 0,
        vim_pending_count: None,
        vim_pending_d: false,
        composer_redo_stack: Vec::new(),
        history_workbench_filter: 0,
        browser_dom_audit_summary: None,
        hooks_inspector_open: false,
        presets_popover_open: false,
        subagent_inspector_open: false,
        selected_subagent_worker_id: None,
        pending_destructive_confirm: None,
        split_session_id: None,
        split_thread_list: gpui::ListState::new(0, gpui::ListAlignment::Bottom, px(240.)),
        split_thread_sig: std::cell::Cell::new((0, 0)),
        split_composer_input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .placeholder(t.ph_split_composer)
        }),
        best_of_n: 1,
        arena_models_input: new_input("可选多模型逗号分隔，如 gpt-5.4,claude-sonnet-4", window, cx),
        active_arena: None,
        shortcut_action_selected: "new_task".into(),
        shortcut_key_input: new_input(t.ph_shortcut_key, window, cx),
        shortcut_notice: String::new(),
        shortcuts_modal_open: false,
        shortcuts_filter_input: new_input("Filter shortcuts...", window, cx),
        shortcut_search_input: new_input(t.ph_search_shortcuts, window, cx),
        web_search_searxng_input: new_prefilled_input(
            "https://searxng.local",
            non_empty(&preferences.web_search_config.searxng_url),
            window,
            cx,
        ),
        web_search_brave_input: {
            let s = new_masked_input("BRAVE_API_KEY", window, cx);
            if let Some(ref k) = preferences.web_search_config.brave_api_key {
                s.update(cx, |i, cx| i.set_value(k.clone(), window, cx));
            }
            s
        },
        web_search_tavily_input: {
            let s = new_masked_input("TAVILY_API_KEY", window, cx);
            if let Some(ref k) = preferences.web_search_config.tavily_api_key {
                s.update(cx, |i, cx| i.set_value(k.clone(), window, cx));
            }
            s
        },
        usage_ledger,
        usage_analytics_window_days: Some(7),
        usage_analytics_events: Vec::new(),
        usage_analytics_notice: String::new(),
        export_notice: String::new(),
        settings_bundle_path_input: new_prefilled_input(
            ".codex/desktop-settings-bundle.json",
            Some(".codex/desktop-settings-bundle.json".to_string()),
            window,
            cx,
        ),
        settings_bundle_notice: String::new(),
        session_archive_path_input: new_prefilled_input(
            ".codex/all-sessions-backup.json",
            Some(".codex/all-sessions-backup.json".to_string()),
            window,
            cx,
        ),
        session_archive_notice: String::new(),
        session_archive_busy: false,
        session_import_path_input: new_input("/path/to/session.json", window, cx),
        session_import_notice: String::new(),
        thread_outline_open: false,
        thread_find_open: false,
        thread_find_input: new_input(t.ph_thread_find, window, cx),
        thread_find_cursor: 0,
        thread_notes_open: false,
        thread_notes_input,
        context_xray_open: false,
        disabled_instruction_labels: HashSet::new(),
        context_include_skills: true,
        context_include_memories: true,
        context_include_docs: true,
        xray_breakdown_open: false,
        last_doctor_report: None,
        last_cache_cleanup: None,
        last_provider_telemetry: None,
        permissions_report: cnx_runtime::tools::desktop::DesktopPermissionsReport {
            platform: std::env::consts::OS.to_string(),
            abort_hotkey: cnx_runtime::tools::desktop::abort_hotkey_label().to_string(),
            items: Vec::new(),
        },
        permissions_notice: String::new(),
        permissions_poll_task: None,
        pending_code_apply_preview: None,
        session_linked_issues: HashMap::new(),
        editing_rewind_files: false,
        tool_errors_only_filter: false,
        vim_normal_mode: false,
        composer_undo_stack: Vec::new(),
        restoring_composer_undo: false,
        armed_goal_sessions: HashSet::new(),
        persistent_goal_sessions: HashSet::new(),
        model_picker_try_in_thread: false,
        widget_states: crate::widget_state_model::SessionWidgetStateStore::default(),
        draft_quote_chips: HashMap::new(),
        quote_chip_seq: 0,
        last_thread_interaction_at: Some(std::time::Instant::now()),
        review_repo_scope_filter: None,
        conversation_only_saved_chrome: None,
        budget_toast_alerted_level: HashMap::new(),
        extension_slots: Vec::new(),
        composer_ext_status_collapsed: false,
        stopped_extension_ids: HashSet::new(),
        pending_codex_rollbacks: HashMap::new(),
    }
}

pub(super) fn init_overlay_ui_state(
    t: &'static I18nText,
    preferences: &desktop_state::Preferences,
    session_id: &str,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> ui_state::OverlayUiState {
    let palette_query = new_input(t.ph_palette_query, window, cx);
    let user_question_input = new_input(t.ph_user_question, window, cx);
    let summary_draft_input =
        new_input("记录待评审草稿 / Auto-saved review draft...", window, cx);
    if let Some(saved_draft) = preferences.summary_comment_drafts.get(session_id).cloned() {
        if !saved_draft.is_empty() {
            summary_draft_input.update(cx, |inp, cx| inp.set_value(saved_draft, window, cx));
        }
    }
    let annotation_comment_input = new_input(
        "输入针对此段落 / 代码块的修改或追问意见（回车加入 ①②③ 批注队列）...",
        window,
        cx,
    );
    ui_state::OverlayUiState {
        palette_open: false,
        palette_query,
        palette_selected: 0,
        editing_message_id: None,
        user_question_input,
        pending_mcp_elicitation: None,
        pending_mcp_sampling: None,
        nav_back_stack: Vec::new(),
        nav_forward_stack: Vec::new(),
        right_panel_tab: RightPanelTab::Diff,
        preview_mode: PreviewInteractionMode::default(),
        active_splitter_drag: None,
        ephemeral_slash_card: None,
        composer_prediction: None,
        summary_section_filter: 0,
        summary_draft_input,
        trajectory_search_input: new_input(
            "搜索轨迹节点或工具参数 / Filter trajectory...",
            window,
            cx,
        ),
        trajectory_role_filter: 0,
        expanded_trajectory_keys: HashSet::new(),
        terminal_more_open: false,
        review_toolbar_more_open: false,
        pinned_inspector_tabs: Vec::new(),
        active_pinned_tab_id: None,
        focused_island_index: 0,
        toast_stack: crate::toast_stack::ToastStack::new(),
        toast_expiry_task: None,
        admission_popover_open: false,
        read_admission_digests: HashSet::new(),
        ignored_admission_digests: HashSet::new(),
        ext_logs_source_filter: "all".to_string(),
        ext_logs_level_filter: 0,
        ext_logs_auto_scroll: true,
        ext_logs_cleared_at_ms: 0,
        file_tree_create_open: false,
        side_pane_full_view: false,
        side_pane_float_minimized: false,
        side_pane_float_answer_dismissed_id: None,
        expanded_plugin_config_id: None,
        annotation_comment_input,
        pending_inline_clarifications: HashMap::new(),
        dismissed_worktree_bootstrap: HashSet::new(),
        share_selected_turns: HashSet::new(),
        share_last_notice: String::new(),
        automation_form_sandbox_mode: None,
        automation_form_allow_network: None,
        local_env_editor_open: false,
        local_env_setup_input: new_input("setup 命令 (如 pnpm install / cargo fetch)...", window, cx),
        local_env_run_input: new_input("Run 动作命令 (如 cargo run / pnpm dev)...", window, cx),
        local_env_test_input: new_input("Test 动作命令 (如 cargo test / pnpm test)...", window, cx),
        handoff_preflight_notice: None,
    }
}
