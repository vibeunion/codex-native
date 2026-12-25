use super::*;

pub(crate) fn parse_session_sandbox_mode_override(
    raw: Option<&str>,
) -> Option<cnx_runtime::SandboxMode> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "read_only" | "read-only" | "readonly" => Some(cnx_runtime::SandboxMode::ReadOnly),
        "workspace_write" | "workspace-write" => Some(cnx_runtime::SandboxMode::WorkspaceWrite),
        "full_access" | "full-access" | "danger-full-access" | "full" => {
            Some(cnx_runtime::SandboxMode::FullAccess)
        }
        _ => None,
    }
}

pub(crate) fn format_session_sandbox_mode_override(mode: cnx_runtime::SandboxMode) -> String {
    match mode {
        cnx_runtime::SandboxMode::ReadOnly => "read_only".into(),
        cnx_runtime::SandboxMode::WorkspaceWrite => "workspace_write".into(),
        cnx_runtime::SandboxMode::FullAccess => "full_access".into(),
    }
}

pub(crate) fn parse_session_policy_profile_override(
    raw: Option<&str>,
) -> Option<cnx_runtime::PolicyProfile> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "codex_strict" | "strict" | "untrusted" => Some(cnx_runtime::PolicyProfile::CodexStrict),
        "pi_balanced" | "balanced" | "on-request" => Some(cnx_runtime::PolicyProfile::PiBalanced),
        "pi_unrestricted" | "unrestricted" | "yolo" | "never" => {
            Some(cnx_runtime::PolicyProfile::PiUnrestricted)
        }
        _ => None,
    }
}

pub(crate) fn resolve_effective_sandbox_mode(
    plan_mode: bool,
    session_override: Option<cnx_runtime::SandboxMode>,
    project_override: Option<cnx_runtime::SandboxMode>,
    preferences_mode: cnx_runtime::SandboxMode,
    effective_profile: cnx_runtime::PolicyProfile,
) -> cnx_runtime::SandboxMode {
    if plan_mode {
        return cnx_runtime::SandboxMode::ReadOnly;
    }
    if let Some(mode) = session_override {
        return mode;
    }
    if let Some(mode) = project_override {
        return mode;
    }
    if effective_profile == cnx_runtime::PolicyProfile::PiUnrestricted {
        // YOLO/full-access policy must not silently keep a global read-only/workspace-write
        // sandbox that blocks the agent's write tools on Windows.
        return cnx_runtime::SandboxMode::FullAccess;
    }
    preferences_mode
}

pub(crate) fn resolve_effective_policy_profile(
    session_override: Option<cnx_runtime::PolicyProfile>,
    project_override: Option<cnx_runtime::PolicyProfile>,
    preferences_profile: cnx_runtime::PolicyProfile,
    preferences_engine: cnx_runtime::EngineKind,
    session_engine: Option<cnx_runtime::EngineKind>,
) -> cnx_runtime::PolicyProfile {
    if let Some(profile) = session_override {
        return profile;
    }
    if let Some(profile) = project_override {
        return profile;
    }
    if let Some(engine) = session_engine {
        if engine != preferences_engine {
            return cnx_runtime::PolicyProfile::default_for_engine(engine);
        }
    }
    preferences_profile
}

pub(crate) fn resolve_session_turn_target(
    registry: &cnx_runtime::provider_registry::ProviderRegistry,
    creds: &CredentialStore,
    env_fallback: Option<&cnx_runtime::auth::StoredApiKey>,
    session_sticky_provider: Option<&str>,
    session_model_override: Option<&str>,
    project_model_override: Option<&str>,
    preferred_model: &str,
) -> Option<cnx_runtime::provider_registry::ResolvedModelTarget> {
    let has_sensenova_channel =
        crate::bootstrap::provider_init::registry_has_configured_sensenova_channel(registry);
    let clean_session_override = session_model_override
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .filter(|m| {
            has_sensenova_channel || !crate::bootstrap::provider_init::is_sensenova_model_ref(m)
        });
    let clean_project_override = project_model_override
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .filter(|m| {
            has_sensenova_channel || !crate::bootstrap::provider_init::is_sensenova_model_ref(m)
        });
    let clean_sticky_provider = session_sticky_provider
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .filter(|p| {
            has_sensenova_channel || !crate::bootstrap::provider_init::is_sensenova_model_ref(p)
        });

    // 1. Explicit per-thread model override (`/model try <id>` or thread-only model picker):
    // use sticky provider source prefix only to disambiguate which channel serves this override.
    if let Some(m_override) = clean_session_override {
        if let Some(sticky_key) = clean_sticky_provider {
            let sticky_query = if m_override.contains("::") {
                m_override.to_string()
            } else if let Some((chan, _)) = sticky_key.split_once("::") {
                format!("{chan}::{m_override}")
            } else {
                format!("{sticky_key}::{m_override}")
            };
            if let Some(resolved) = registry.resolve_target(&sticky_query, creds, env_fallback) {
                return Some(resolved);
            }
        }
        return registry.resolve_target(m_override, creds, env_fallback);
    }

    // 2. Explicit per-project model override:
    if let Some(p_override) = clean_project_override {
        return registry.resolve_target(p_override, creds, env_fallback);
    }

    // 3. Global active model (shown in the composer bottom bar pill):
    // must always take precedence over any prior turn's `session.model_provider` key so switching
    // the model picker immediately takes effect on the current conversation's next turn / retry.
    registry
        .active_model()
        .and_then(|active| registry.resolve_target(&active.key, creds, env_fallback))
        .or_else(|| {
            if !has_sensenova_channel
                && crate::bootstrap::provider_init::is_sensenova_model_ref(preferred_model)
            {
                None
            } else {
                registry.resolve_target(preferred_model, creds, env_fallback)
            }
        })
}

enum TurnLoopAction {
    Batch(Vec<AgentEvent>),
    Checkpoint(Vec<AgentEvent>, cnx_runtime::agent::ToolCheckpoint),
    Approval(Vec<AgentEvent>, cnx_runtime::ToolApprovalRequest),
    Question(Vec<AgentEvent>, cnx_runtime::UserQuestionRequest),
}

async fn drive_turn_event_loop<FSchedule, FAction>(
    mut rx: tokio::sync::mpsc::Receiver<AgentEvent>,
    mut checkpoints: tokio::sync::mpsc::Receiver<cnx_runtime::agent::ToolCheckpoint>,
    mut approvals: tokio::sync::mpsc::Receiver<cnx_runtime::ToolApprovalRequest>,
    mut questions: tokio::sync::mpsc::UnboundedReceiver<cnx_runtime::UserQuestionRequest>,
    mut schedule_flush: FSchedule,
    mut on_action: FAction,
) -> bool
where
    FSchedule: FnMut() -> tokio::sync::oneshot::Receiver<()>,
    FAction: FnMut(TurnLoopAction) -> bool,
{
    let mut pending_deltas: Vec<AgentEvent> = Vec::with_capacity(32);
    let mut flush_rx: Option<tokio::sync::oneshot::Receiver<()>> = None;
    let mut rx_open = true;
    let mut checkpoints_open = true;
    let mut approvals_open = true;
    let mut questions_open = true;

    while rx_open || checkpoints_open || approvals_open || questions_open {
        tokio::select! {
            maybe_event = rx.recv(), if rx_open => {
                let Some(event) = maybe_event else {
                    rx_open = false;
                    continue;
                };
                let start_len = pending_deltas.len();
                pending_deltas.push(event);
                let mut pulled = 1usize;
                while pulled < 64 {
                    match rx.try_recv() {
                        Ok(ev) => {
                            pending_deltas.push(ev);
                            pulled += 1;
                        }
                        Err(_) => break,
                    }
                }
                let all_deltas = pending_deltas[start_len..]
                    .iter()
                    .all(|e| matches!(e, AgentEvent::TextDelta(_) | AgentEvent::Thought(_)));
                if all_deltas && pending_deltas.len() < 128 {
                    if flush_rx.is_none() {
                        flush_rx = Some(schedule_flush());
                    }
                } else {
                    flush_rx = None;
                    let batch = std::mem::take(&mut pending_deltas);
                    if !on_action(TurnLoopAction::Batch(batch)) {
                        return false;
                    }
                }
            }
            _ = async {
                if let Some(frx) = flush_rx.as_mut() {
                    let _ = frx.await;
                }
            }, if flush_rx.is_some() => {
                flush_rx = None;
                if !pending_deltas.is_empty() {
                    let batch = std::mem::take(&mut pending_deltas);
                    if !on_action(TurnLoopAction::Batch(batch)) {
                        return false;
                    }
                }
            }
            maybe_checkpoint = checkpoints.recv(), if checkpoints_open => {
                let Some(checkpoint) = maybe_checkpoint else {
                    checkpoints_open = false;
                    continue;
                };
                flush_rx = None;
                let mut pending_events = std::mem::take(&mut pending_deltas);
                while let Ok(event) = rx.try_recv() {
                    pending_events.push(event);
                }
                let _ = on_action(TurnLoopAction::Checkpoint(pending_events, checkpoint));
            }
            maybe_request = approvals.recv(), if approvals_open => {
                let Some(request) = maybe_request else {
                    approvals_open = false;
                    continue;
                };
                flush_rx = None;
                let mut pending_events = std::mem::take(&mut pending_deltas);
                while let Ok(event) = rx.try_recv() {
                    pending_events.push(event);
                }
                let _ = on_action(TurnLoopAction::Approval(pending_events, request));
            }
            maybe_q_req = questions.recv(), if questions_open => {
                let Some(q_req) = maybe_q_req else {
                    questions_open = false;
                    continue;
                };
                flush_rx = None;
                let mut pending_events = std::mem::take(&mut pending_deltas);
                while let Ok(event) = rx.try_recv() {
                    pending_events.push(event);
                }
                let _ = on_action(TurnLoopAction::Question(pending_events, q_req));
            }
        }
    }

    if !pending_deltas.is_empty() {
        let batch = std::mem::take(&mut pending_deltas);
        let _ = on_action(TurnLoopAction::Batch(batch));
    }
    true
}

impl PiDesktopApp {
    pub(super) fn record_turn_started_diagnostics(
        &self,
        session_id: &str,
        needs_async_mentions: bool,
    ) {
        if let Some(target_ref) = self.session_ref(session_id) {
            cnx_app::crash_sentinel::update_active_context_in_root(
                &desktop_state::state_root(),
                Some(&self.workspace_dir),
                Some(&target_ref.id),
                Some(&target_ref.title),
                true,
                desktop_state::now(),
            );
            tracing::info!(
                session_id = %target_ref.id,
                session_title = %target_ref.title,
                workspace = %self.workspace_dir.display(),
                model = %self.effective_model_id(),
                needs_async_mentions,
                "Conversation turn started"
            );
        }
    }

    pub(super) fn start_agent_turn_for_session(
        &mut self,
        session_id: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let messages = self
            .session_ref(&session_id)
            .map(|s| s.messages.clone())
            .unwrap_or_default();
        let (tx, rx) = tokio::sync::mpsc::channel(100);
        let (checkpoint_tx, checkpoints) = tokio::sync::mpsc::channel(1);
        let (approval_tx, approvals) = tokio::sync::mpsc::channel(1);
        let (question_tx, questions) =
            tokio::sync::mpsc::unbounded_channel::<cnx_runtime::UserQuestionRequest>();

        let has_sensenova_channel =
            crate::bootstrap::provider_init::registry_has_configured_sensenova_channel(
                &self.provider_ui.provider_registry,
            );
        if !has_sensenova_channel {
            let active_key_for_heal = self
                .provider_ui
                .provider_registry
                .active_model()
                .map(|m| m.key.clone());
            let mut healed_turn_state = false;
            if self.session.id == session_id {
                healed_turn_state |=
                    crate::bootstrap::provider_init::sanitize_foreign_sensenova_session_fields(
                        &mut self.session,
                        false,
                        active_key_for_heal.as_deref(),
                    );
            }
            if let Some(hist) = self.session_history.get_mut(&session_id) {
                healed_turn_state |=
                    crate::bootstrap::provider_init::sanitize_foreign_sensenova_session_fields(
                        hist,
                        false,
                        active_key_for_heal.as_deref(),
                    );
            }
            if self
                .project_overrides
                .model
                .as_deref()
                .is_some_and(crate::bootstrap::provider_init::is_sensenova_model_ref)
            {
                self.project_overrides.model = None;
                healed_turn_state = true;
            }
            if healed_turn_state {
                self.persist_active_session();
            }
        }
        let creds = CredentialStore::new(CredentialStore::default_path());
        let env_fallback = self.legacy_fallback.as_ref();
        let session_sticky_provider = self
            .session_ref(&session_id)
            .and_then(|s| s.model_provider.as_deref())
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string);
        let session_model_override = self
            .session_ref(&session_id)
            .and_then(|s| s.model.as_deref())
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string);
        let preferred_model = session_model_override
            .clone()
            .unwrap_or_else(|| self.effective_model_id());
        let target = resolve_session_turn_target(
            &self.provider_ui.provider_registry,
            &creds,
            env_fallback,
            session_sticky_provider.as_deref(),
            session_model_override.as_deref(),
            self.project_overrides.model.as_deref(),
            &preferred_model,
        );

        let (mut model, extra_headers, active_account_id, fallback_accounts) = match target {
            Some(resolved) => {
                if session_model_override.is_none() || session_sticky_provider.is_none() {
                    if self.session.id == session_id {
                        self.session.model_provider = Some(resolved.model_key.clone());
                    }
                    if let Some(hist) = self.session_history.get_mut(&session_id) {
                        hist.model_provider = Some(resolved.model_key.clone());
                    }
                }
                let mut headers = Vec::new();
                if let Some(acct_hdr) = resolved.account_id_header {
                    headers.push(("chatgpt-account-id".to_string(), acct_hdr));
                }
                let cfg = ModelConfig {
                    provider: resolved.wire_api.as_provider_tag().into(),
                    model: resolved.model_id,
                    api_base: Some(resolved.base_url),
                    api_key: resolved.bearer_token,
                    temperature: 0.2,
                    max_tokens: Some(8192),
                };
                (
                    cfg,
                    headers,
                    resolved.active_account_id,
                    resolved.fallback_accounts,
                )
            }
            None => (
                ModelConfig {
                    provider: "openai-compatible".into(),
                    model: preferred_model,
                    api_base: Some(self.api_base.clone()),
                    api_key: Some(self.api_key.clone()),
                    temperature: 0.2,
                    max_tokens: Some(8192),
                },
                Vec::new(),
                None,
                Vec::new(),
            ),
        };

        let mut profile = self.effective_policy_profile_for_session(&session_id);
        let run_workspace = self.session_workspace_dir(&session_id);
        let run_workspace_trusted = self.is_workspace_trusted(&run_workspace);
        let mut reasoning_effort = self.effective_reasoning_effort();
        let reasoning_summary = self.preferences.reasoning_summary;
        let web_search_enabled = self.preferences.web_search_enabled;
        let mut sandbox_cfg = self.effective_sandbox_config_for_session(&session_id);
        let mut project_service_tier: Option<String> = None;
        if run_workspace_trusted {
            if let Some(proj_cfg) =
                cnx_runtime::codex_config::load_project_codex_config(&run_workspace)
            {
                if session_model_override.is_none() {
                    if let Some(m) = proj_cfg.model.filter(|m| {
                        has_sensenova_channel
                            || !crate::bootstrap::provider_init::is_sensenova_model_ref(m)
                    }) {
                        model.model = m;
                    }
                }
                if let Some(eff) = proj_cfg.reasoning_effort.as_deref() {
                    if let Some(parsed) = cnx_runtime::parse_reasoning_effort_token(eff) {
                        reasoning_effort = parsed;
                    }
                }
                let has_session_sb = self
                    .session_ref(&session_id)
                    .and_then(|s| {
                        parse_session_sandbox_mode_override(s.sandbox_mode_override.as_deref())
                    })
                    .is_some();
                if !has_session_sb {
                    if let Some(sb) = proj_cfg.sandbox_mode.as_deref() {
                        sandbox_cfg.mode = match sb.trim().to_ascii_lowercase().as_str() {
                            "read-only" | "read_only" | "readonly" => {
                                cnx_runtime::SandboxMode::ReadOnly
                            }
                            "danger-full-access" | "full_access" | "full" => {
                                cnx_runtime::SandboxMode::FullAccess
                            }
                            _ => cnx_runtime::SandboxMode::WorkspaceWrite,
                        };
                    }
                }
                if let Some(pol) = proj_cfg.approval_policy.as_deref() {
                    profile = match pol.trim().to_ascii_lowercase().as_str() {
                        "untrusted" | "strict" => cnx_runtime::PolicyProfile::CodexStrict,
                        "never" | "unrestricted" | "yolo" => {
                            cnx_runtime::PolicyProfile::PiUnrestricted
                        }
                        "on-request" | "balanced" => cnx_runtime::PolicyProfile::PiBalanced,
                        _ => profile,
                    };
                }
                if let Some(tier) = proj_cfg.service_tier {
                    project_service_tier = Some(tier);
                }
            }
        }
        if let Some(auto_eff) = self
            .active_runs
            .get(&session_id)
            .and_then(|r| r.automation_source.as_ref())
            .and_then(|(aid, _)| self.auto_state.automations.iter().find(|a| &a.id == aid))
            .and_then(|a| a.reasoning_effort.as_deref())
            .and_then(cnx_runtime::parse_reasoning_effort_token)
        {
            reasoning_effort = auto_eff;
        }
        if let Some(auto_job) = self
            .active_runs
            .get(&session_id)
            .and_then(|r| r.automation_source.as_ref())
            .and_then(|(aid, _)| self.auto_state.automations.iter().find(|a| &a.id == aid))
        {
            if let Some(sb) = auto_job.sandbox_mode {
                sandbox_cfg.mode = sb;
            }
            if let Some(net) = auto_job.allow_network {
                sandbox_cfg.allow_network = net;
            }
        }
        let is_dry_run_session = self
            .session_ref(&session_id)
            .is_some_and(|s| s.dry_run || s.title.starts_with("[Dry-Run] "));
        if is_dry_run_session {
            sandbox_cfg.mode = cnx_runtime::SandboxMode::ReadOnly;
            sandbox_cfg.allow_network = false;
        }
        let sandbox_mode = sandbox_cfg.mode;
        let image_api_base = model.api_base.clone().unwrap_or_default();
        let image_api_key = model.api_key.clone().unwrap_or_default();
        let cache_retention = (!self.preferences.prompt_cache_retention.trim().is_empty())
            .then(|| self.preferences.prompt_cache_retention.clone());
        let service_tier = project_service_tier.or_else(|| {
            (!self.preferences.service_tier.trim().is_empty())
                .then(|| self.preferences.service_tier.clone())
        });

        let mut custom_note = self.preferences.custom_personality_note.trim().to_string();
        if !self
            .preferences
            .model_routing
            .subagent_model
            .trim()
            .is_empty()
        {
            if !custom_note.is_empty() {
                custom_note.push('\n');
            }
            custom_note.push_str(&format!(
                "Preferred subagent model tier: {}.",
                self.preferences.model_routing.subagent_model.trim()
            ));
        }

        if let Some(goal) = self
            .task_states
            .get(&session_id)
            .and_then(|st| st.goal.as_ref())
            .filter(|g| !g.is_completed() && !g.is_paused())
        {
            if !custom_note.is_empty() {
                custom_note.push_str("\n\n");
            }
            custom_note.push_str(&goal.format_prompt_contract_header());
        }
        if let Some(wb_dir) = self.preferences.workbench_mode.system_prompt_directive() {
            if !custom_note.is_empty() {
                custom_note.push_str("\n\n");
            }
            custom_note.push_str(wb_dir);
        }
        if let Some(lang_dir) = self
            .preferences
            .reply_language
            .system_prompt_directive(self.language == Language::Chinese)
        {
            if !custom_note.is_empty() {
                custom_note.push_str("\n\n");
            }
            custom_note.push_str(lang_dir);
        }
        if let Some(profile_dir) = cnx_runtime::prompt_profile::prompt_profile_directive(
            &model.model,
            cnx_runtime::prompt_profile::PromptProfileConfig {
                enabled: self.preferences.model_prompt_profile_enabled,
            },
        ) {
            if !custom_note.is_empty() {
                custom_note.push_str("\n\n");
            }
            custom_note.push_str(profile_dir);
        }
        let session_pkg_scope = self
            .session_ref(&session_id)
            .and_then(|s| s.package_scope.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(ref pkg_rel) = session_pkg_scope {
            if !custom_note.is_empty() {
                custom_note.push_str("\n\n");
            }
            custom_note.push_str(&format!(
                "[Active Monorepo Package Focus]: Prioritize file search, edits, and verification commands inside sub-package `{pkg_rel}` unless cross-package changes are required."
            ));
        }

        let mut active_ctx_paths: Vec<PathBuf> = self
            .active_draft_files()
            .iter()
            .map(|f| run_workspace.join(f))
            .collect();
        if let Some(ref pkg_rel) = session_pkg_scope {
            let scoped_agents = run_workspace.join(pkg_rel).join("AGENTS.md");
            if scoped_agents.is_file() {
                active_ctx_paths.push(scoped_agents);
            }
        }
        if let Some(ide_file) = self
            .codex_eco
            .ide_context
            .as_ref()
            .and_then(|ctx| ctx.active_file.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            active_ctx_paths.push(PathBuf::from(ide_file));
        }

        let session_allows_mem_read = self
            .session_ref(&session_id)
            .and_then(|s| s.memory_read_enabled)
            .unwrap_or(self.preferences.use_local_memories);
        let local_memory_appendix =
            if session_allows_mem_read && self.aux_ui.context_include_memories {
                let ws_key = run_workspace.display().to_string();
                let app_mem = cnx_runtime::format_memories_appendix(
                    &self.sync_remote.local_memories,
                    &ws_key,
                    4000,
                );
                (!app_mem.is_empty()).then_some(app_mem)
            } else {
                None
            };
        let knowledge_appendix = if self.aux_ui.context_include_docs {
            cnx_runtime::format_knowledge_catalog_appendix(&self.sync_remote.cached_docs, 700)
        } else {
            None
        };

        let last_user_prompt = self
            .session_ref(&session_id)
            .and_then(|s| {
                s.messages
                    .iter()
                    .rev()
                    .find(|m| m.role == cnx_runtime::Role::User)
            })
            .map(|m| m.content.clone())
            .unwrap_or_default();
        let has_computer_mention =
            crate::workbench::mentions::prompt_requests_computer_use(&last_user_prompt);
        let has_chrome_mention =
            crate::workbench::mentions::prompt_requests_chrome_bridge(&last_user_prompt);
        let mentioned_apps =
            crate::workbench::mentions::extract_targeted_desktop_apps(&last_user_prompt);
        let codex_cu = cnx_runtime::load_default_codex_computer_use_config();
        let enterprise_cu_disabled = codex_cu.requirements_computer_use_enabled == Some(false);
        let enterprise_full_cdp_disabled =
            codex_cu.requirements_browser_full_cdp_enabled == Some(false);
        let effective_full_cdp =
            !enterprise_full_cdp_disabled && self.preferences.browser_full_cdp_enabled;

        let mut combined_rules = if run_workspace_trusted {
            self.policy_hooks.project_approval_rules.clone()
        } else {
            Vec::new()
        };
        combined_rules.extend(self.policy_hooks.approval_rules.iter().cloned());
        if self.preferences.codex_rules_enabled && self.preferences.codex_auto_sync_enabled {
            let _ = cnx_runtime::merge_codex_approval_rules(
                &mut combined_rules,
                self.policy_hooks.codex_approval_rules.clone(),
            );
        }
        // Auto-trust apps listed in Preferences, $CODEX_HOME/config.toml [computer_use], or explicitly @mentioned by the user.
        for trusted_app in self
            .preferences
            .desktop_always_allowed_apps
            .iter()
            .chain(codex_cu.always_allowed_app_ids.iter())
            .chain(mentioned_apps.iter())
        {
            let norm = cnx_runtime::normalize_desktop_app_id(trusted_app);
            if norm.is_empty() {
                continue;
            }
            let pat = format!("app:{norm}");
            if !combined_rules
                .iter()
                .any(|r| r.enabled && r.tool == "desktop" && r.pattern == pat)
            {
                combined_rules.push(cnx_runtime::ApprovalRule {
                    id: format!("auto-trust-app-{norm}"),
                    tool: "desktop".into(),
                    pattern: pat,
                    action: cnx_runtime::ApprovalRuleAction::Allow,
                    scope: cnx_runtime::ApprovalRuleScope::Global,
                    enabled: true,
                    source: cnx_runtime::ApprovalRuleSource::Local,
                });
            }
        }

        let mut combined_hooks = self.policy_hooks.lifecycle_hooks.clone();
        if let Some(ref snap) = self.codex_eco.codex_plugins {
            for hook in snap.active_hooks(&self.preferences.codex_plugin_overrides) {
                if !combined_hooks.iter().any(|h| h.id == hook.id) {
                    combined_hooks.push(hook);
                }
            }
        }

        let mut extra_tools: Vec<Arc<dyn cnx_runtime::Tool>> = Vec::new();
        let mut cdp_override = self.preferences.browser_cdp_url.trim().to_string();
        if cdp_override.is_empty() && has_chrome_mention {
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 9222));
            if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(80))
                .is_ok()
            {
                cdp_override = "http://127.0.0.1:9222".to_string();
            }
        }
        if !cdp_override.is_empty() || !effective_full_cdp {
            extra_tools.push(Arc::new(
                cnx_runtime::tools::browser::BrowserTool::with_options(
                    run_workspace.clone(),
                    (!cdp_override.is_empty()).then_some(cdp_override),
                    effective_full_cdp,
                ),
            ));
        }
        if !image_api_key.trim().is_empty() && sandbox_mode != cnx_runtime::SandboxMode::ReadOnly {
            extra_tools.push(Arc::new(cnx_runtime::GenerateImageTool::new(
                run_workspace.clone(),
                image_api_base,
                image_api_key,
                self.preferences.proxy.clone(),
            )));
        }
        extra_tools.push(Arc::new(cnx_runtime::WebSearchTool::with_config(
            self.preferences.web_search_config.clone(),
        )));

        let deferred_threshold = self
            .preferences
            .mcp_deferred_loading
            .then_some(cnx_runtime::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD);

        let mut spec = cnx_runtime::AgentAssemblySpec::new(run_workspace, model.clone());
        let managed_for_vision = self
            .provider_ui
            .provider_registry
            .active_model()
            .filter(|m| m.model_id.eq_ignore_ascii_case(model.model.trim()));
        spec.vision_capability = Some(
            self.model_capabilities_for(&model.model, managed_for_vision)
                .vision,
        );
        spec.extra_headers = extra_headers;
        spec.reasoning_effort = Some(reasoning_effort);
        spec.reasoning_summary = Some(reasoning_summary);
        spec.web_search_enabled = web_search_enabled;
        spec.prompt_cache_retention = cache_retention.clone();
        spec.prompt_cache_key = Some(session_id.clone());
        spec.service_tier = service_tier.clone();
        let configured_iters = self.preferences.max_agent_iterations;
        spec.max_iterations = Some(if configured_iters == 0 {
            0
        } else {
            configured_iters.clamp(5, 500)
        });

        spec.prompt_options.personality = self.preferences.personality;
        spec.prompt_options.custom_personality_note =
            (!custom_note.is_empty()).then_some(custom_note);
        spec.prompt_options.local_memory_appendix = local_memory_appendix;
        spec.prompt_options.knowledge_appendix = knowledge_appendix;
        spec.prompt_options.include_skills_in_prompt = Some(self.aux_ui.context_include_skills);
        spec.prompt_options.disabled_skills = self.skill_prompt.disabled_skills.clone();
        let mut merged_disabled_labels = self.aux_ui.disabled_instruction_labels.clone();
        if let Some(sess_dropped) = self
            .session_ref(&session_id)
            .map(|s| s.dropped_context_items.clone())
        {
            for dropped in sess_dropped {
                merged_disabled_labels.insert(dropped);
            }
        }
        spec.prompt_options.disabled_instruction_labels = merged_disabled_labels;
        spec.prompt_options.additional_workspaces = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        spec.prompt_options.active_context_paths = active_ctx_paths;
        spec.prompt_options.extra_agent_dirs = self.active_plugin_agent_dirs();

        spec.policy_options.profile = profile;
        spec.policy_options.plan_mode = self.plan_mode_sessions.contains(&session_id);
        spec.policy_options.desktop_control_enabled = !enterprise_cu_disabled
            && (self.preferences.desktop_control_enabled || has_computer_mention);
        spec.policy_options.enforce_dangerous_command_guard =
            self.preferences.enforce_dangerous_command_guard;
        spec.policy_options.workspace_trusted = run_workspace_trusted;
        spec.policy_options.sandbox_config = sandbox_cfg;
        let deployment_policy = cnx_app::global_deployment_store().policy();
        spec.policy_options.dlp_config.enabled = self.preferences.dlp_guard_enabled
            || (deployment_policy.managed && deployment_policy.security.force_dlp);
        spec.policy_options.dlp_config.custom_patterns =
            self.preferences.dlp_custom_patterns.clone();
        spec.policy_options.approval_rules = combined_rules;
        spec.policy_options.preapproved_keys = self
            .session_always_approved_tools
            .get(&session_id)
            .cloned()
            .unwrap_or_default();
        spec.policy_options.auto_compact_threshold_pct =
            self.preferences.auto_compact_enabled.then_some(80);
        spec.policy_options.session_budget_usd = self.preferences.session_budget_usd;
        spec.policy_options.rollout_token_budget = (self.preferences.rollout_token_budget > 0)
            .then(|| {
                Arc::new(cnx_runtime::RolloutTokenBudget::new(
                    self.preferences.rollout_token_budget,
                ))
            });
        spec.policy_options.hook_policy = self.current_hook_execution_policy(&session_id);
        spec.policy_options.audit_log_path = Some(cnx_runtime::default_audit_log_path());
        spec.policy_options.audit_session_id = session_id.clone();

        spec.model_tiers.summary = self
            .resolve_routed_model_target(&self.preferences.model_routing.compact_model)
            .map(|(cfg, _)| cfg);
        spec.model_tiers.fast = self
            .resolve_routed_model_target(&self.preferences.model_routing.subagent_model)
            .map(|(cfg, _)| cfg);

        spec.process_manager = Some(self.dev_preview.agent_process_manager.clone());
        spec.skills = Some(self.skill_registry.clone());
        spec.hooks = combined_hooks;
        spec.mcp_manager = Some(self.mcp_manager.clone());
        spec.register_mcp_deferred_threshold = Some(deferred_threshold);
        spec.extra_tools = extra_tools;
        if (self.codex_eco.codex_shell_env_from_managed || self.preferences.codex_auto_sync_enabled)
            && !self.codex_eco.codex_shell_env_policy.is_default()
        {
            spec.shell_env_policy = Some(self.codex_eco.codex_shell_env_policy.clone());
        }
        if self.preferences.codex_memories_enabled {
            if let Some(ref mem) = self.codex_eco.codex_memory_overview {
                spec.codex_memories = Some((
                    mem.codex_home.clone(),
                    (!mem.summary_excerpt.is_empty()).then(|| mem.summary_excerpt.clone()),
                ));
            }
        }
        #[cfg(feature = "codex-harness")]
        let codex_workspace_dir = spec.workspace_dir.clone();
        #[cfg(feature = "codex-harness")]
        let codex_plan_mode = spec.policy_options.plan_mode;
        #[cfg(feature = "codex-harness")]
        let codex_preapproved = spec.policy_options.preapproved_keys.clone();
        #[cfg(feature = "codex-harness")]
        let codex_approval_tx = approval_tx.clone();
        #[cfg(feature = "codex-harness")]
        let codex_question_tx = question_tx.clone();

        let effective_approvals_reviewer = self
            .session_ref(&session_id)
            .and_then(|s| s.approvals_reviewer_override.as_deref())
            .and_then(cnx_runtime::ApprovalsReviewerMode::parse_slug)
            .unwrap_or(self.preferences.approvals_reviewer);
        let goal_protected_for_reviewer = self
            .task_states
            .get(&session_id)
            .and_then(|st| st.goal.as_ref())
            .map(|g| g.protected_paths.clone())
            .unwrap_or_default();
        let goal_obj_for_reviewer = self
            .task_states
            .get(&session_id)
            .and_then(|st| st.goal.as_ref())
            .map(|g| g.objective.clone());
        let wrapped_approval_tx = cnx_runtime::wrap_tool_approvals_with_auto_reviewer(
            Some(approval_tx),
            effective_approvals_reviewer,
            spec.workspace_dir.clone(),
            goal_protected_for_reviewer,
            goal_obj_for_reviewer,
        );
        spec.tool_checkpoints = Some(checkpoint_tx);
        spec.tool_approvals = wrapped_approval_tx;
        spec.question_handler = Some(question_tx);

        let mut agent = cnx_runtime::AgentAssembler::assemble(spec);
        let turn_proxy =
            (!self.preferences.proxy.is_empty()).then(|| self.preferences.proxy.clone());
        agent.client = agent.client.with_proxy_config(turn_proxy.clone());

        let mut used_daemon_remote = false;
        if self.remote_sandbox_plugin_enabled() {
            let (remote_id, remote_ep) = if self.session.id == session_id {
                (
                    self.session.remote_sandbox_id.clone(),
                    self.session.remote_sandbox_endpoint.clone(),
                )
            } else if let Some(hist) = self.session_history.get(&session_id) {
                (
                    hist.remote_sandbox_id.clone(),
                    hist.remote_sandbox_endpoint.clone(),
                )
            } else {
                (None, None)
            };
            if let Some(sandbox_id) = remote_id.filter(|s| !s.trim().is_empty()) {
                let endpoint = remote_ep
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| self.preferences.remote_sandbox.endpoint_url.clone());
                let token = CredentialStore::new(CredentialStore::default_path())
                    .get_named_secret("remote_sandbox_token")
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                if let Ok(client) = cnx_runtime::RemoteSandboxClient::new(
                    &endpoint,
                    &token,
                    &self.preferences.proxy,
                ) {
                    cnx_runtime::remote_sandbox::register_remote_sandbox_tools(
                        &mut agent.tools,
                        Arc::new(client),
                        sandbox_id,
                    );
                    used_daemon_remote = true;
                }
            }
        }
        let mut used_direct_remote = false;
        let eff_direct_remote = self.effective_direct_remote().clone();
        if !used_daemon_remote
            && eff_direct_remote.enabled
            && !eff_direct_remote.target.trim().is_empty()
        {
            cnx_runtime::ssh_bridge::register_direct_remote_tools(
                &mut agent.tools,
                eff_direct_remote,
            );
            used_direct_remote = true;
        }
        let fallback_targets: Vec<(ModelConfig, Vec<(String, String)>)> = self
            .preferences
            .model_routing
            .fallback_models
            .iter()
            .filter(|slug| {
                !slug.trim().is_empty()
                    && slug.trim() != model.model.as_str()
                    && (has_sensenova_channel
                        || !crate::bootstrap::provider_init::is_sensenova_model_ref(slug))
            })
            .filter_map(|slug| {
                self.provider_ui
                    .provider_registry
                    .resolve_target(slug.trim(), &creds, env_fallback)
                    .map(|resolved| {
                        let mut headers = Vec::new();
                        if let Some(acct_hdr) = resolved.account_id_header {
                            headers.push(("chatgpt-account-id".to_string(), acct_hdr));
                        }
                        let cfg = ModelConfig {
                            provider: resolved.wire_api.as_provider_tag().into(),
                            model: resolved.model_id,
                            api_base: Some(resolved.base_url),
                            api_key: resolved.bearer_token,
                            temperature: 0.2,
                            max_tokens: Some(8192),
                        };
                        (cfg, headers)
                    })
            })
            .collect();

        let session_engine = self
            .session_ref(&session_id)
            .map(|s| s.engine)
            .unwrap_or(self.preferences.engine);
        #[cfg(feature = "codex-harness")]
        let existing_codex_thread_id = self
            .session_ref(&session_id)
            .and_then(|s| s.codex_thread_id.clone());
        #[cfg(feature = "codex-harness")]
        let pending_codex_rollback_turns = self
            .aux_ui
            .pending_codex_rollbacks
            .remove(&session_id)
            .unwrap_or(0);
        #[cfg(feature = "codex-harness")]
        let codex_mcp_elicitations = self.mcp_manager.elicitation_sender();
        #[cfg(feature = "codex-harness")]
        let requires_pi_exclusive = has_computer_mention
            || crate::workbench::mentions::prompt_requests_browser_focus(&last_user_prompt)
            || crate::workbench::mentions::prompt_requests_native_gui_automation(&last_user_prompt)
            || crate::workbench::mentions::session_uses_native_gui_tools(&messages)
            || self.native_ui.browser_canvas.is_open()
            || cnx_runtime::tools::browser::has_active_live_cdp_session()
            || used_daemon_remote
            || used_direct_remote
            || is_dry_run_session;
        #[cfg(not(feature = "codex-harness"))]
        let _ = (session_engine, used_direct_remote);

        if let Some(run) = self.active_runs.get_mut(&session_id) {
            if run.generation == generation {
                run.workflow_controls = agent.workflow_controls.clone();
                agent.steer_queue = run.steer_queue.clone();
            }
        }
        #[cfg(feature = "codex-harness")]
        let codex_primary_spec = if cnx_runtime::should_route_turn_to_codex_app_server(
            session_engine,
            &self.native_ui.codex_engine_status,
            &model,
            requires_pi_exclusive,
        ) {
            self.native_ui
                .codex_engine_status
                .binary_path
                .clone()
                .map(|binary_path| cnx_runtime::CodexAppServerTurnSpec {
                    binary_path,
                    workspace_dir: codex_workspace_dir,
                    model_config: model.clone(),
                    reasoning_effort,
                    sandbox_mode,
                    policy_profile: profile,
                    plan_mode: codex_plan_mode,
                    existing_codex_thread_id,
                    rollback_turns: pending_codex_rollback_turns,
                    preapproved_keys: codex_preapproved,
                    steer_queue: agent.steer_queue.clone(),
                    interrupt_flag: self
                        .active_runs
                        .get(&session_id)
                        .map(|r| Arc::clone(&r.codex_interrupt))
                        .unwrap_or_default(),
                    personality: Some(self.preferences.personality),
                    tool_approvals: Some(codex_approval_tx),
                    question_handler: Some(codex_question_tx),
                    mcp_elicitations: codex_mcp_elicitations,
                })
        } else {
            None
        };
        #[cfg(feature = "codex-harness")]
        {
            let engine_run_status = if codex_primary_spec.is_some() {
                self.tr(
                    "正在执行 · desktop app-Server",
                    "Running · desktop app-Server",
                )
                .to_string()
            } else if session_engine == cnx_runtime::EngineKind::CodexCompatible {
                self.tr(
                    "正在执行 · 内置运行时 (自动回退)",
                    "Running · Built-in Pi Runtime",
                )
                .to_string()
            } else {
                self.tr("正在执行 · Pi 原生内核", "Running · Pi Native")
                    .to_string()
            };
            if let Some(run) = self.active_runs.get_mut(&session_id) {
                if run.generation == generation {
                    run.status_message = engine_run_status;
                }
            }
        }
        self.sync_active_run_view();
        let cache_session_id = session_id.clone();
        let worker = self.runtime.spawn(async move {
            let failover_opts = cnx_app::turn_runner::TurnFailoverOptions {
                active_account_id,
                fallback_accounts,
                fallback_targets,
                client_settings: cnx_app::turn_runner::TurnClientSettings {
                    reasoning_effort,
                    reasoning_summary,
                    web_search_enabled,
                    prompt_cache_retention: cache_retention,
                    prompt_cache_key: Some(cache_session_id),
                    service_tier,
                    proxy_config: turn_proxy,
                },
            };
            #[cfg(feature = "codex-harness")]
            if let Some(cspec) = codex_primary_spec {
                return cnx_runtime::run_turn_with_codex_primary_and_fallback(
                    cspec,
                    agent,
                    messages,
                    tx,
                    creds,
                    failover_opts,
                )
                .await;
            }
            let (res, msgs) = cnx_app::turn_runner::run_turn_with_failover(
                agent,
                messages,
                tx,
                creds,
                failover_opts,
            )
            .await;
            (res.map(|()| None), msgs)
        });
        if let Some(run) = self.active_runs.get_mut(&session_id) {
            if run.generation == generation {
                run.abort_handle = Some(worker.abort_handle());
            }
        }
        cx.spawn(async move |this, cx| {
            let bg = cx.background_executor().clone();
            let completed = drive_turn_event_loop(
                rx,
                checkpoints,
                approvals,
                questions,
                move || {
                    let (ftx, frx) = tokio::sync::oneshot::channel::<()>();
                    let bg_timer = bg.clone();
                    bg.spawn(async move {
                        bg_timer
                            .timer(std::time::Duration::from_millis(24))
                            .await;
                        let _ = ftx.send(());
                    })
                    .detach();
                    frx
                },
                |action| match action {
                    TurnLoopAction::Batch(batch) => this
                        .update(cx, |this, cx| {
                            if this
                                .active_runs
                                .get(&session_id)
                                .is_some_and(|r| r.generation == generation)
                            {
                                this.apply_agent_event_batch_for_session(&session_id, batch, cx);
                            }
                        })
                        .is_ok(),
                    TurnLoopAction::Checkpoint(pending_events, checkpoint) => {
                        let saved = this
                            .update(cx, |this, cx| {
                                let Some(stopped) = this
                                    .active_runs
                                    .get(&session_id)
                                    .filter(|r| r.generation == generation)
                                    .map(|r| r.stopped)
                                else {
                                    anyhow::bail!("Run is no longer active");
                                };
                                this.apply_agent_event_batch_for_session(
                                    &session_id,
                                    pending_events,
                                    cx,
                                );
                                if stopped {
                                    anyhow::bail!("Run was stopped");
                                }
                                this.capture_tool_baseline_for_session(&session_id, &checkpoint.call);
                                this.persist_active_session_sync();
                                if this.persistence.storage_read_failed {
                                    anyhow::bail!("{}", this.persistence.storage_error);
                                }
                                Ok(())
                            })
                            .unwrap_or_else(Err);
                        let _ = checkpoint.acknowledgement.send(saved);
                        true
                    }
                    TurnLoopAction::Approval(pending_events, request) => {
                        let waiting_label: String = this
                            .update(cx, |this, _| {
                                this.tr("等待审批", "Awaiting approval").to_string()
                            })
                            .unwrap_or_else(|_| "Awaiting approval".to_string());
                        let mut decision_opt = Some(request.decision);
                        let call = request.call;
                        let reason = request.reason;
                        let approval_key = request.approval_key;
                        let accepted = this
                            .update(cx, |this, cx| {
                                let is_current = this
                                    .active_runs
                                    .get(&session_id)
                                    .is_some_and(|r| r.generation == generation && !r.stopped);
                                if !is_current {
                                    return false;
                                }
                                this.apply_agent_event_batch_for_session(
                                    &session_id,
                                    pending_events,
                                    cx,
                                );
                                if let Some(run) = this.active_runs.get_mut(&session_id) {
                                    if run.generation == generation && !run.stopped {
                                        run.status_message = waiting_label;
                                        run.pending_approval = Some(PendingApproval {
                                            call: call.clone(),
                                            reason: reason.clone(),
                                            approval_key: approval_key.clone(),
                                            responder: decision_opt.take(),
                                        });
                                        if this.preferences.desktop_notifications_enabled {
                                            let title = this.tr("需要工具审批", "Approval required");
                                            let body = format!("{}: {}", call.name, reason);
                                            crate::notifications::send_desktop_notification(
                                                title, &body,
                                            );
                                        }
                                        if this.preferences.sound_chime_enabled {
                                            crate::notifications::play_notification_chime(
                                                crate::notifications::NotificationSoundKind::NeedsApproval,
                                            );
                                        }
                                        crate::notifications::write_tray_status_snapshot(
                                            this.active_runs.len(),
                                            this.active_runs
                                                .values()
                                                .filter(|r| r.pending_approval.is_some())
                                                .count(),
                                            this.auto_state
                                                .automation_inbox
                                                .iter()
                                                .filter(|i| i.unread && i.status == "failed")
                                                .count(),
                                            this.sync_remote
                                                .update_info
                                                .as_ref()
                                                .filter(|u| u.has_update)
                                                .map(|u| u.latest_version.as_str()),
                                        );
                                        this.native_ui.native_tray.update_status(
                                            this.active_runs.len(),
                                            this.active_runs
                                                .values()
                                                .filter(|r| r.pending_approval.is_some())
                                                .count(),
                                        );
                                        this.sync_active_run_view();
                                        this.publish_remote_host_snapshot();
                                        let alert_title = this.tr("需要工具审批", "Approval required").to_string();
                                        this.notify_remote_alert_if_configured(
                                            true,
                                            "approval_required",
                                            alert_title,
                                            format!("{}: {}", call.name, reason),
                                        );
                                        cx.notify();
                                        return true;
                                    }
                                }
                                false
                            })
                            .unwrap_or(false);
                        if !accepted {
                            if let Some(decision_tx) = decision_opt.take() {
                                let _ = decision_tx.send(cnx_runtime::ToolApprovalDecision::Deny {
                                    reason: Some("Run is no longer active".into()),
                                });
                            }
                        }
                        true
                    }
                    TurnLoopAction::Question(pending_events, q_req) => {
                        if q_req.is_non_blocking() {
                            let q_items = q_req.questions;
                            let _ = this.update(cx, |this, cx| {
                                let is_current = this
                                    .active_runs
                                    .get(&session_id)
                                    .is_some_and(|r| r.generation == generation && !r.stopped);
                                if !is_current {
                                    return;
                                }
                                this.apply_agent_event_batch_for_session(
                                    &session_id,
                                    pending_events,
                                    cx,
                                );
                                let entry = this
                                    .overlay_ui
                                    .pending_inline_clarifications
                                    .entry(session_id.clone())
                                    .or_default();
                                entry.extend(q_items);
                                this.notify_domains(
                                    crate::ui_state::DOMAIN_COMPOSER
                                        | crate::ui_state::DOMAIN_TRANSCRIPT,
                                    cx,
                                );
                            });
                            return true;
                        }
                        let waiting_q_label: String = this
                            .update(cx, |this, _| {
                                this.tr("等待选择回答", "Awaiting answer").to_string()
                            })
                            .unwrap_or_else(|_| "Awaiting answer".to_string());
                        let mut answer_opt = Some(q_req.answer_tx);
                        let req_id = q_req.id;
                        let q_items = q_req.questions;
                        let accepted = this
                            .update(cx, |this, cx| {
                                let is_current = this
                                    .active_runs
                                    .get(&session_id)
                                    .is_some_and(|r| r.generation == generation && !r.stopped);
                                if !is_current {
                                    return false;
                                }
                                this.apply_agent_event_batch_for_session(
                                    &session_id,
                                    pending_events,
                                    cx,
                                );
                                if let Some(run) = this.active_runs.get_mut(&session_id) {
                                    run.status_message = waiting_q_label;
                                    let selections = vec![HashSet::new(); q_items.len()];
                                    run.pending_question = Some(PendingUserQuestion {
                                        id: req_id,
                                        questions: q_items.clone(),
                                        selections,
                                        responder: answer_opt.take(),
                                    });
                                    if this.preferences.desktop_notifications_enabled {
                                        let title = this.tr("需要确认选择", "Clarification needed");
                                        let body = q_items
                                            .first()
                                            .map(|q| q.question.as_str())
                                            .unwrap_or("");
                                        crate::notifications::send_desktop_notification(
                                            title, body,
                                        );
                                    }
                                    this.sync_active_run_view();
                                    this.publish_remote_host_snapshot();
                                    let q_title = this.tr("需要确认选择", "Clarification needed").to_string();
                                    let q_body = q_items
                                        .first()
                                        .map(|q| q.question.clone())
                                        .unwrap_or_default();
                                    this.notify_remote_alert_if_configured(
                                        true,
                                        "question_required",
                                        q_title,
                                        q_body,
                                    );
                                    cx.notify();
                                    return true;
                                }
                                false
                            })
                            .unwrap_or(false);
                        if !accepted {
                            if let Some(ans_tx) = answer_opt.take() {
                                let _ = ans_tx.send(cnx_runtime::UserQuestionResponse {
                                    answers: Vec::new(),
                                    cancelled: true,
                                });
                            }
                        }
                        true
                    }
                },
            )
            .await;
            if !completed {
                worker.abort();
                return;
            }
            let outcome = worker.await;
            let _ = this.update(cx, |this, cx| {
                let Some(run_stopped) = this
                    .active_runs
                    .get(&session_id)
                    .filter(|r| r.generation == generation)
                    .map(|r| r.stopped)
                else {
                    return;
                };
                match outcome {
                    Ok((Ok(codex_tid_opt), messages)) => {
                        let filtered: Vec<Message> = messages
                            .into_iter()
                            .filter(|m| m.role != cnx_runtime::Role::System)
                            .collect();
                        if let Some(target) = this.session_mut(&session_id) {
                            if let Some(tid) = codex_tid_opt {
                                target.codex_thread_id = Some(tid);
                            }
                            target.messages = filtered;
                        }
                    }
                    Ok((Err(error), _)) if !run_stopped => {
                        let err = error.to_string();
                        this.task_states
                            .entry(session_id.clone())
                            .or_default()
                            .error = Some(err.clone());
                        if this.session.id == session_id {
                            this.run_error = Some(err);
                        }
                    }
                    Err(error) if !run_stopped => {
                        let err = error.to_string();
                        this.task_states
                            .entry(session_id.clone())
                            .or_default()
                            .error = Some(err.clone());
                        if this.session.id == session_id {
                            this.run_error = Some(err);
                        }
                    }
                    _ => {}
                }
                this.finish_run_for_session(&session_id, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[std::prelude::v1::test]
    fn resolve_session_turn_target_follows_global_active_model_over_stale_sticky_provider() {
        let temp = tempfile::tempdir().unwrap();
        let creds = CredentialStore::new(temp.path().join("credentials.json"));
        let mut reg = cnx_runtime::provider_registry::ProviderRegistry::default();
        let ch_id = reg.add_channel(
            cnx_runtime::provider_registry::ChannelProfile {
                id: "ch-oem".into(),
                name: "西谷模型网关".into(),
                base_url: "https://api.deepseek.com/v1".into(),
                wire_api: cnx_runtime::provider_registry::WireApi::ChatCompletions,
                enabled: true,
                source: cnx_runtime::provider_registry::ChannelSource::Legacy,
                created_at: 1,
            },
            &[
                ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
                ("DeepSeek V4.1 Flash", "deepseek-v4.1-flash"),
            ],
        );
        let deepseek_key = cnx_runtime::provider_registry::model_key_for(
            &cnx_runtime::provider_registry::ModelSource::Channel {
                channel_id: ch_id.clone(),
            },
            "deepseek-v4.1-flash",
        );
        assert!(reg.set_active_model_by_key(&deepseek_key));

        // Even if the session previously recorded `chan:ch-oem::sensenova-6.8-flash-lite` in
        // `session.model_provider`, switching the global active model (with `session.model == None`)
        // must immediately resolve to `deepseek-v4.1-flash`.
        let resolved = resolve_session_turn_target(
            &reg,
            &creds,
            None,
            Some(&format!("ch:{ch_id}::sensenova-6.8-flash-lite")),
            None,
            None,
            "deepseek-v4.1-flash",
        )
        .expect("resolved active target");
        assert_eq!(resolved.model_id, "deepseek-v4.1-flash");
        assert_eq!(resolved.model_key, deepseek_key);

        // Stale foreign `sensenova*` thread/project overrides on a non-SenseNova registry must
        // never override the active gateway model.
        let healed_resolved = resolve_session_turn_target(
            &reg,
            &creds,
            None,
            Some(&format!("ch:{ch_id}::sensenova-6.8-flash-lite")),
            Some("sensenova-6.8-flash-lite"),
            Some("sensenova-6.8-flash"),
            "sensenova-6.8-flash-lite",
        )
        .expect("resolved active target ignoring foreign sensenova residuals");
        assert_eq!(healed_resolved.model_id, "deepseek-v4.1-flash");
        assert_eq!(healed_resolved.model_key, deepseek_key);

        // When an explicit thread override (`session.model = Some(...)`) IS set, sticky channel
        // disambiguation still works cleanly.
        let ch2_id = reg.add_channel(
            cnx_runtime::provider_registry::ChannelProfile {
                id: "ch-alt".into(),
                name: "Alt Gateway".into(),
                base_url: "https://api.openai.com/v1".into(),
                wire_api: cnx_runtime::provider_registry::WireApi::ChatCompletions,
                enabled: true,
                source: cnx_runtime::provider_registry::ChannelSource::Manual,
                created_at: 2,
            },
            &[("DeepSeek V4.1 Flash", "deepseek-v4.1-flash")],
        );
        let alt_resolved = resolve_session_turn_target(
            &reg,
            &creds,
            None,
            Some(&format!("ch:{ch2_id}::deepseek-v4.1-flash")),
            Some("deepseek-v4.1-flash"),
            None,
            "deepseek-v4.1-flash",
        )
        .expect("resolved thread override on sticky channel");
        assert_eq!(alt_resolved.base_url, "https://api.openai.com/v1");
    }

    #[tokio::test]
    async fn turn_event_loop_exits_when_worker_channels_close_after_non_delta_event() {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (checkpoint_tx, checkpoints) = tokio::sync::mpsc::channel(1);
        let (approval_tx, approvals) = tokio::sync::mpsc::channel(1);
        let (question_tx, questions) = tokio::sync::mpsc::unbounded_channel();

        tx.send(AgentEvent::tool_call_started(
            "tc-1",
            "read_file",
            serde_json::json!({"path": "C:\\Users\\27852\\Desktop\\test.md"}),
        ))
        .await
        .unwrap();
        tx.send(AgentEvent::tool_call_finished(
            "tc-1",
            "read_file",
            "Error: Path escapes the workspace",
            true,
            Vec::new(),
        ))
        .await
        .unwrap();

        drop(tx);
        drop(checkpoint_tx);
        drop(approval_tx);
        drop(question_tx);

        let mut recorded_events = Vec::new();
        let completed = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            drive_turn_event_loop(
                rx,
                checkpoints,
                approvals,
                questions,
                || {
                    let (_ftx, frx) = tokio::sync::oneshot::channel();
                    frx
                },
                |action| {
                    if let TurnLoopAction::Batch(batch) = action {
                        recorded_events.extend(batch);
                    }
                    true
                },
            ),
        )
        .await
        .expect("event loop should exit cleanly instead of deadlocking on flush_rx");

        assert!(completed);
        assert_eq!(recorded_events.len(), 2);
        assert!(matches!(
            &recorded_events[0],
            AgentEvent::ToolCallStarted(ev) if ev.name == "read_file"
        ));
        assert!(matches!(
            &recorded_events[1],
            AgentEvent::ToolCallFinished(ev) if ev.is_error
        ));
    }

    #[tokio::test]
    async fn turn_event_loop_exits_and_flushes_pending_deltas_even_with_pending_flush_timer() {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (checkpoint_tx, checkpoints) = tokio::sync::mpsc::channel(1);
        let (approval_tx, approvals) = tokio::sync::mpsc::channel(1);
        let (question_tx, questions) = tokio::sync::mpsc::unbounded_channel();

        tx.send(AgentEvent::TextDelta("partial ".into()))
            .await
            .unwrap();
        tx.send(AgentEvent::TextDelta("reply".into()))
            .await
            .unwrap();

        drop(tx);
        drop(checkpoint_tx);
        drop(approval_tx);
        drop(question_tx);

        // Hold the flush sender without firing so the timer remains pending when worker drops.
        let mut held_flush_senders = Vec::new();
        let mut flushed_batches = Vec::new();

        let completed = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            drive_turn_event_loop(
                rx,
                checkpoints,
                approvals,
                questions,
                || {
                    let (ftx, frx) = tokio::sync::oneshot::channel();
                    held_flush_senders.push(ftx);
                    frx
                },
                |action| {
                    if let TurnLoopAction::Batch(batch) = action {
                        flushed_batches.push(batch);
                    }
                    true
                },
            ),
        )
        .await
        .expect("event loop must exit immediately when worker channels close");

        assert!(completed);
        let combined: String = flushed_batches
            .into_iter()
            .flatten()
            .filter_map(|e| match e {
                AgentEvent::TextDelta(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(combined, "partial reply");
    }

    #[tokio::test]
    async fn turn_event_loop_coalesces_deltas_and_preserves_order_before_checkpoint() {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (checkpoint_tx, checkpoints) = tokio::sync::mpsc::channel(1);
        let (approval_tx, approvals) = tokio::sync::mpsc::channel(1);
        let (question_tx, questions) = tokio::sync::mpsc::unbounded_channel();

        let worker = tokio::spawn(async move {
            let _keep_approval = approval_tx;
            let _keep_question = question_tx;
            tx.send(AgentEvent::Thought("thinking...".into()))
                .await
                .unwrap();
            tx.send(AgentEvent::tool_call_started(
                "tc-2",
                "bash",
                serde_json::json!({"command": "echo hi"}),
            ))
            .await
            .unwrap();
            let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
            checkpoint_tx
                .send(cnx_runtime::agent::ToolCheckpoint {
                    call: cnx_runtime::ToolCall {
                        id: "tc-2".into(),
                        name: "bash".into(),
                        arguments: serde_json::json!({"command": "echo hi"}),
                    },
                    acknowledgement: ack_tx,
                })
                .await
                .unwrap();
            ack_rx.await.unwrap().unwrap();
        });

        let mut seen = Vec::new();
        let completed = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            drive_turn_event_loop(
                rx,
                checkpoints,
                approvals,
                questions,
                || {
                    let (_ftx, frx) = tokio::sync::oneshot::channel();
                    frx
                },
                |action| {
                    match action {
                        TurnLoopAction::Batch(batch) => {
                            for ev in batch {
                                seen.push(format!("batch:{ev:?}"));
                            }
                        }
                        TurnLoopAction::Checkpoint(pending, cp) => {
                            for ev in pending {
                                seen.push(format!("cp-pending:{ev:?}"));
                            }
                            seen.push(format!("checkpoint:{}", cp.call.id));
                            let _ = cp.acknowledgement.send(Ok(()));
                        }
                        TurnLoopAction::Approval(_, _) | TurnLoopAction::Question(_, _) => {}
                    }
                    true
                },
            ),
        )
        .await
        .expect("event loop should exit cleanly after checkpoint");

        worker.await.unwrap();
        assert!(completed);
        let cp_pos = seen
            .iter()
            .position(|entry| entry == "checkpoint:tc-2")
            .expect("checkpoint recorded");
        assert!(seen[..cp_pos].iter().any(|e| e.contains("Thought")));
        assert!(seen[..cp_pos].iter().any(|e| e.contains("ToolCallStarted")));
    }
}
