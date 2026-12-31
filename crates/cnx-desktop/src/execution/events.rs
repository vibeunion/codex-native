use super::*;

fn now_epoch_ms_u64() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn is_verification_command(command: &str) -> bool {
    let lower = command.to_ascii_lowercase();
    const NEEDLES: &[&str] = &[
        "cargo test",
        "cargo check",
        "cargo clippy",
        "cargo build",
        "cargo nextest",
        "npm test",
        "npm run test",
        "npm run lint",
        "npm run build",
        "pnpm test",
        "pnpm lint",
        "pnpm build",
        "yarn test",
        "yarn lint",
        "yarn build",
        "bun test",
        "pytest",
        "go test",
        "vitest",
        "jest",
        "tsc",
        "typecheck",
        "make test",
        "make check",
        "just test",
    ];
    NEEDLES.iter().any(|needle| lower.contains(needle))
}

/// Separates execution completion from verification evidence by inspecting
/// tool calls/results in the latest user turn.
fn evaluate_turn_verification(messages: &[cnx_runtime::Message]) -> (String, Option<String>) {
    let Some(last_user_idx) = messages
        .iter()
        .rposition(|m| m.role == cnx_runtime::Role::User)
    else {
        return ("not_applicable".into(), None);
    };
    let turn = &messages[last_user_idx..];
    let mut modified = false;
    let mut verification_calls: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for msg in turn {
        if let Some(calls) = msg.tool_calls.as_ref() {
            for call in calls {
                if matches!(
                    call.name.as_str(),
                    "write_file" | "edit_file" | "apply_patch" | "multi_edit" | "office"
                ) {
                    modified = true;
                }
                if matches!(
                    call.name.as_str(),
                    "bash" | "shell" | "exec_command" | "execute" | "terminal"
                ) {
                    if let Some(cmd) = call
                        .arguments
                        .get("command")
                        .or_else(|| call.arguments.get("cmd"))
                        .and_then(|v| v.as_str())
                    {
                        if is_verification_command(cmd) {
                            verification_calls.insert(call.id.clone(), cmd.to_string());
                        }
                    }
                }
            }
        }
    }
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut first_failure: Option<String> = None;
    for msg in turn {
        if let Some(result) = msg.tool_result.as_ref() {
            if let Some(cmd) = verification_calls.get(&result.tool_call_id) {
                if result.is_error {
                    failed += 1;
                    if first_failure.is_none() {
                        first_failure = Some(cmd.chars().take(120).collect());
                    }
                } else {
                    passed += 1;
                }
            }
        }
    }
    if failed > 0 {
        (
            "failed".into(),
            Some(format!(
                "{} verification command(s) failed{}",
                failed,
                first_failure
                    .map(|cmd| format!("; first: {cmd}"))
                    .unwrap_or_default()
            )),
        )
    } else if passed > 0 {
        (
            "passed".into(),
            Some(format!("{passed} verification command(s) passed")),
        )
    } else if modified {
        (
            "not_run".into(),
            Some("Files changed without a recognized verification command".into()),
        )
    } else if !verification_calls.is_empty() {
        (
            "running".into(),
            Some("Verification command did not produce a final result".into()),
        )
    } else {
        ("not_applicable".into(), None)
    }
}

impl PiDesktopApp {
    pub(super) fn apply_agent_event_batch_for_session(
        &mut self,
        session_id: &str,
        events: Vec<AgentEvent>,
        cx: &mut Context<Self>,
    ) {
        if events.is_empty() {
            return;
        }
        let transcript_only_delta = self.session.id == session_id
            && self.aux_ui.split_session_id.as_deref() != Some(session_id)
            && self.session.messages.len() >= 2
            && events.iter().all(|e| {
                matches!(
                    e,
                    AgentEvent::TextDelta(_)
                        | AgentEvent::Thought(_)
                        | AgentEvent::WorkflowUpdated(_)
                )
            });
        let turn_had_tools = self.session_ref(session_id).is_some_and(|s| {
            s.messages
                .iter()
                .rev()
                .take_while(|m| m.role != cnx_runtime::Role::User)
                .any(|m| {
                    m.role == cnx_runtime::Role::Tool
                        || m.tool_calls.as_ref().is_some_and(|tc| !tc.is_empty())
                })
        });
        let prev_msg_count = self.session_ref(session_id).map_or(0, |s| s.messages.len());
        let mut touches_review_or_terminal = false;
        let mut immediate_session_checkpoint = false;
        for event in events {
            match &event {
                AgentEvent::ToolCallStarted(_)
                | AgentEvent::SteerInjected { .. }
                | AgentEvent::LoopGuardTriggered(_)
                | AgentEvent::BudgetLimitReached { .. }
                | AgentEvent::Error(_) => {
                    immediate_session_checkpoint = true;
                }
                AgentEvent::ToolCallFinished(_) => {
                    touches_review_or_terminal = true;
                    immediate_session_checkpoint = true;
                }
                AgentEvent::Completed { .. } => {
                    immediate_session_checkpoint = true;
                    if turn_had_tools {
                        touches_review_or_terminal = true;
                    }
                }
                _ => {}
            }
            self.apply_agent_event_for_session_inner(session_id, event, cx);
        }
        let post_msg_count = self.session_ref(session_id).map_or(0, |s| s.messages.len());
        if immediate_session_checkpoint || post_msg_count > prev_msg_count {
            self.persist_session_deltas_only();
        }
        if transcript_only_delta {
            self.publish_remote_host_snapshot_throttled(std::time::Duration::from_millis(120));
        } else {
            self.publish_remote_host_snapshot();
        }
        if self.session.id == session_id && self.scroll_ui.scroll_pinned {
            self.scroll_ui
                .transcript_list
                .set_follow_mode(gpui::FollowMode::Tail);
            self.scroll_ui.transcript_list.scroll_to_end();
        }
        if transcript_only_delta {
            self.schedule_save_throttled(std::time::Duration::from_millis(900), cx);
            self.notify_transcript(cx);
        } else if !touches_review_or_terminal && !self.settings_ui.show_settings {
            self.schedule_save(cx);
            self.notify_domains(
                crate::ui_state::DOMAIN_TRANSCRIPT
                    | crate::ui_state::DOMAIN_SIDEBAR
                    | crate::ui_state::DOMAIN_COMPOSER,
                cx,
            );
        } else {
            self.schedule_save(cx);
            cx.notify();
        }
    }

    fn apply_agent_event_for_session_inner(
        &mut self,
        session_id: &str,
        event: AgentEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            AgentEvent::WorkflowUpdated(snapshot) => {
                if self.session_ref(session_id).is_some_and(|session| {
                    session.messages.iter().any(|message| {
                        message.id == snapshot.parent_message_id
                            && message.role == cnx_runtime::Role::User
                    })
                }) {
                    self.task_states
                        .entry(session_id.to_string())
                        .or_default()
                        .update_workflow(*snapshot);
                }
            }
            AgentEvent::TextDelta(text) => {
                if let Some(run) = self.active_runs.get_mut(session_id) {
                    run.active_retry = None;
                }
                self.finalize_active_reasoning_durations(session_id);
                if let Some(target) = self.session_mut(session_id) {
                    if target.messages.last().is_none_or(|m| {
                        m.role != cnx_runtime::Role::Assistant || m.tool_calls.is_some()
                    }) {
                        target.messages.push(Message::assistant(""));
                    }
                    target.messages.last_mut().unwrap().content.push_str(&text);
                }
            }
            AgentEvent::Thought(text) => {
                if let Some(run) = self.active_runs.get_mut(session_id) {
                    run.active_retry = None;
                }
                let mut msg_id = None;
                if let Some(target) = self.session_mut(session_id) {
                    if target.messages.last().is_none_or(|m| {
                        m.role != cnx_runtime::Role::Assistant || m.tool_calls.is_some()
                    }) {
                        target.messages.push(Message::assistant(""));
                    }
                    let last = target.messages.last_mut().unwrap();
                    last.reasoning.get_or_insert_default().push_str(&text);
                    msg_id = Some(last.id.clone());
                }
                if let Some(id) = msg_id {
                    if let Some(run) = self.active_runs.get_mut(session_id) {
                        let step_started = run.llm_step_started_at;
                        run.reasoning_started_at.entry(id).or_insert(step_started);
                    }
                }
            }
            AgentEvent::ToolCallStarted(ev) => {
                let cnx_protocol::ToolCallStartedEvent {
                    id,
                    name,
                    arguments,
                } = *ev;
                self.finalize_active_reasoning_durations(session_id);
                let status = format!("{}: {name}", self.tr("运行工具", "Running tool"));
                if let Some(run) = self.active_runs.get_mut(session_id) {
                    run.active_retry = None;
                    run.status_message = status.clone();
                }
                if self.session.id == session_id {
                    self.status_message = status;
                    self.native_ui.active_automation_tool =
                        crate::automation_ui::extract_automation_action(&name, &arguments).map(
                            |action| crate::automation_ui::ActiveAutomationTool {
                                tool_name: name.clone(),
                                action,
                                target_detail:
                                    crate::automation_ui::extract_automation_target_detail(
                                        &name, &arguments,
                                    ),
                                started_at: std::time::Instant::now(),
                            },
                        );
                    self.sync_floating_hud(cx);
                    if name == "desktop"
                        && arguments.get("action").and_then(|v| v.as_str()) == Some("click")
                        && !arguments
                            .get("background")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false)
                    {
                        if let (Some(hx), Some(hy)) = (
                            arguments.get("x").and_then(|v| v.as_f64()),
                            arguments.get("y").and_then(|v| v.as_f64()),
                        ) {
                            let label = arguments
                                .get("node_id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("click")
                                .to_string();
                            cx.defer(move |app| {
                                crate::floating_hud::show_click_highlight(
                                    hx as f32, hy as f32, label, app,
                                );
                            });
                        }
                    }
                }
                let mut message = Message::assistant("");
                message.tool_calls = Some(vec![cnx_runtime::ToolCall {
                    id,
                    name,
                    arguments,
                }]);
                if let Some(target) = self.session_mut(session_id) {
                    target.messages.push(message);
                }
            }
            AgentEvent::ToolOutputDelta(ev) => {
                let cnx_protocol::ToolOutputDeltaEvent { id, chunk, .. } = *ev;
                const MAX_LIVE_TOOL_OUTPUT_BYTES: usize = 16 * 1024;
                if let Some(run) = self.active_runs.get_mut(session_id) {
                    let entry = run.live_tool_outputs.entry(id).or_default();
                    entry.push_str(&chunk);
                    if entry.len() > MAX_LIVE_TOOL_OUTPUT_BYTES {
                        let target_start = entry.len() - MAX_LIVE_TOOL_OUTPUT_BYTES;
                        let cut = entry
                            .char_indices()
                            .map(|(idx, _)| idx)
                            .find(|&idx| idx >= target_start)
                            .unwrap_or(entry.len());
                        entry.drain(..cut);
                    }
                }
            }
            AgentEvent::ToolCallFinished(ev) => {
                let cnx_protocol::ToolCallFinishedEvent {
                    id,
                    name,
                    output,
                    is_error,
                    images,
                } = *ev;
                if let Some(run) = self.active_runs.get_mut(session_id) {
                    run.live_tool_outputs.remove(&id);
                    run.llm_step_started_at = std::time::Instant::now();
                }
                if self.session.id == session_id
                    && self
                        .native_ui
                        .active_automation_tool
                        .as_ref()
                        .is_some_and(|active| active.tool_name == name)
                {
                    self.native_ui.active_automation_tool = None;
                    self.close_floating_hud(cx);
                }
                if is_error {
                    if name == "desktop" {
                        self.aux_ui.permissions_report =
                            cnx_runtime::tools::desktop::check_permissions();
                    }
                    let out_lc = output.to_ascii_lowercase();
                    if self.session.id == session_id
                        && (out_lc.contains("blocked by")
                            || out_lc.contains("permission denied")
                            || out_lc.contains("operation not permitted")
                            || out_lc.contains("read-only")
                            || out_lc.contains("approval denied"))
                    {
                        let first_line: String = output
                            .lines()
                            .find(|l| !l.trim().is_empty())
                            .unwrap_or("Blocked by sandbox or policy")
                            .chars()
                            .take(120)
                            .collect();
                        self.aux_ui.last_blocked_action =
                            Some(crate::app_state::BlockedActionNotice {
                                tool_name: name.clone(),
                                action_preview: name.clone(),
                                reason: first_line,
                            });
                    }
                } else {
                    self.record_tool_diff_for_session(session_id, &id, &name);
                    #[cfg(feature = "nsh-ui")]
                    if name == "render_nsh_ui" {
                        if let Some(ui) =
                            cnx_runtime::tools::nsh_ui::parse_nsh_ui_tool_output(&output)
                        {
                            self.nsh_surfaces
                                .borrow_mut()
                                .remember_sidebar_bundle(&ui.id, &ui.compiled_js);
                            if ui.placement == "sidebar" && self.session.id == session_id {
                                self.artifact_pane = Some(crate::ArtifactPaneState {
                                    id: ui.id,
                                    title: ui.title,
                                    kind: "nsh_ui".to_string(),
                                    content: ui.tsx,
                                });
                                self.artifact_visible = true;
                                self.artifact_view_mode = crate::ArtifactViewMode::Preview;
                                self.review_ui.review_visible = true;
                                self.overlay_ui.right_panel_tab = RightPanelTab::Summary;
                                self.overlay_ui.summary_section_filter = 3;
                            }
                        }
                    }
                }
                if let Some(target) = self.session_mut(session_id) {
                    target.messages.push(Message::tool_result_with_images(
                        id, name, output, images, is_error,
                    ));
                }
            }
            AgentEvent::SteerInjected { content } => {
                if let Some(target) = self.session_mut(session_id) {
                    target.messages.push(Message::steer_user(content));
                }
            }
            AgentEvent::AutoCompacted {
                pre_tokens,
                post_tokens,
            } => {
                if self.session.id == session_id {
                    self.tokens_used = post_tokens;
                    self.status_message = if self.language == Language::Chinese {
                        format!("上下文已自动压缩：{pre_tokens} -> {post_tokens} tokens")
                    } else {
                        format!("Auto-compacted context: {pre_tokens} -> {post_tokens} tokens")
                    };
                }
            }
            AgentEvent::HookExecuted(ev) => {
                let cnx_protocol::HookExecutedEvent {
                    event,
                    name,
                    ok,
                    output,
                } = *ev;
                if self.session.id == session_id {
                    let preview: String = output.chars().take(60).collect();
                    self.status_message = if ok {
                        format!("Hook [{event}] {name}: ok {preview}")
                    } else {
                        format!("Hook [{event}] {name}: failed {preview}")
                    };
                }
            }
            AgentEvent::ProviderTelemetry(info) => {
                if info.has_any() {
                    let entry = self
                        .aux_ui
                        .last_provider_telemetry
                        .get_or_insert_with(Default::default);
                    if info.requests_limit.is_some() {
                        entry.requests_limit = info.requests_limit;
                    }
                    if info.requests_remaining.is_some() {
                        entry.requests_remaining = info.requests_remaining;
                    }
                    if info.requests_reset.is_some() {
                        entry.requests_reset = info.requests_reset;
                    }
                    if info.tokens_limit.is_some() {
                        entry.tokens_limit = info.tokens_limit;
                    }
                    if info.tokens_remaining.is_some() {
                        entry.tokens_remaining = info.tokens_remaining;
                    }
                    if info.tokens_reset.is_some() {
                        entry.tokens_reset = info.tokens_reset;
                    }
                    if info.input_tokens.is_some() {
                        entry.input_tokens = info.input_tokens;
                    }
                    if info.cached_input_tokens.is_some() {
                        entry.cached_input_tokens = info.cached_input_tokens;
                    }
                    if info.output_tokens.is_some() {
                        entry.output_tokens = info.output_tokens;
                    }
                }
                if let Some(run) = self.active_runs.get_mut(session_id) {
                    if let Some(v) = info.input_tokens {
                        run.call_input_tokens = run.call_input_tokens.max(v);
                    }
                    if let Some(v) = info.cached_input_tokens {
                        run.call_cached_input_tokens = run.call_cached_input_tokens.max(v);
                    }
                    if let Some(v) = info.output_tokens {
                        run.call_output_tokens = run.call_output_tokens.max(v);
                    }
                }
            }
            AgentEvent::ProviderRetry(ev) => {
                let cnx_protocol::ProviderRetryEvent {
                    attempt,
                    max_retries,
                    delay_ms,
                    reason,
                } = *ev;
                let localized_status = if self.language == Language::Chinese {
                    format!("连接波动，正在自动重连（第 {attempt}/{max_retries} 次）…")
                } else {
                    format!("Connection unstable, auto-retrying ({attempt}/{max_retries})…")
                };
                if let Some(run) = self.active_runs.get_mut(session_id) {
                    run.active_retry = Some(super::ActiveRetryStatus {
                        attempt,
                        max_retries,
                        delay_ms,
                        reason: reason.clone(),
                    });
                    run.status_message = localized_status.clone();
                }
                if self.session.id == session_id {
                    self.status_message = localized_status;
                    self.sync_active_run_view();
                }
            }
            AgentEvent::DlpRedacted(ev) => {
                let cnx_protocol::DlpRedactedEvent { count, categories } = *ev;
                self.policy_hooks.dlp_redacted_count =
                    self.policy_hooks.dlp_redacted_count.saturating_add(count);
                if self.session.id == session_id {
                    let cats = categories.join(", ");
                    self.status_message = if self.language == Language::Chinese {
                        format!("DLP 已自动脱敏 {count} 处敏感信息 ({cats})")
                    } else {
                        format!("DLP redacted {count} secret(s): {cats}")
                    };
                }
            }
            AgentEvent::LoopGuardTriggered(ev) => {
                let cnx_protocol::LoopGuardTriggeredEvent {
                    tool_name,
                    repeat_count,
                    summary,
                } = *ev;
                let msg = if self.language == Language::Chinese {
                    format!(
                        "[Doom-Loop 熔断] 工具 `{tool_name}` 连续失败 {repeat_count} 次，已自动暂停执行：{summary}"
                    )
                } else {
                    format!(
                        "[Doom-Loop Guard] Tool `{tool_name}` failed {repeat_count} consecutive times and paused: {summary}"
                    )
                };
                if let Some(target) = self.session_mut(session_id) {
                    target.messages.push(Message::system_guard(
                        cnx_runtime::SystemGuardKind::DoomLoop,
                        msg.clone(),
                    ));
                }
                if self.session.id == session_id {
                    self.status_message = msg;
                }
            }
            AgentEvent::BudgetLimitReached {
                spent_usd,
                limit_usd,
            } => {
                let msg = if self.language == Language::Chinese {
                    format!(
                        "[会话预算上限] 本轮预估消耗 ${spent_usd:.4} 已达到上限 ${limit_usd:.2}，已暂停等待确认（可在 Settings 中提高或清空预算上限）。"
                    )
                } else {
                    format!(
                        "[Budget Cap Reached] Estimated turn cost ${spent_usd:.4} reached the ${limit_usd:.2} limit (raise or clear budget in Settings to continue)."
                    )
                };
                if let Some(target) = self.session_mut(session_id) {
                    target.messages.push(Message::system_guard(
                        cnx_runtime::SystemGuardKind::BudgetCap,
                        msg.clone(),
                    ));
                }
                if self.session.id == session_id {
                    self.status_message = msg;
                }
            }
            AgentEvent::Completed { total_tokens } => {
                let (call_in, call_cached, call_out, duration_ms) =
                    if let Some(run) = self.active_runs.get_mut(session_id) {
                        (
                            std::mem::take(&mut run.call_input_tokens),
                            std::mem::take(&mut run.call_cached_input_tokens),
                            std::mem::take(&mut run.call_output_tokens),
                            run.started_at.elapsed().as_millis() as u64,
                        )
                    } else {
                        (0, 0, 0, 0)
                    };
                let (in_tok, cached_tok, out_tok) = if call_in > 0 || call_out > 0 {
                    (call_in, call_cached.min(call_in), call_out)
                } else if let Some(tokens) = total_tokens {
                    let est_in = (tokens * 7) / 10;
                    let est_out = tokens.saturating_sub(est_in);
                    let est_cached = self
                        .aux_ui
                        .last_provider_telemetry
                        .as_ref()
                        .and_then(|t| t.cached_input_tokens)
                        .unwrap_or(0)
                        .min(est_in);
                    (est_in, est_cached, est_out)
                } else {
                    (0, 0, 0)
                };
                let effective_total =
                    total_tokens.unwrap_or_else(|| in_tok.saturating_add(out_tok));
                if effective_total > 0 {
                    self.task_states
                        .entry(session_id.to_string())
                        .or_default()
                        .tokens = effective_total as usize;
                    if self.session.id == session_id {
                        self.tokens_used = effective_total as usize;
                    }
                    let model_id = self.effective_model_id();
                    let pricing = cnx_runtime::compact::model_pricing(&model_id);
                    let uncached_in = in_tok.saturating_sub(cached_tok);
                    let cost = (uncached_in as f64 / 1_000_000.0) * pricing.input_per_1m
                        + (cached_tok as f64 / 1_000_000.0) * pricing.input_per_1m * 0.25
                        + (out_tok as f64 / 1_000_000.0) * pricing.output_per_1m;
                    let proj = self.workspace_name();
                    desktop_state::record_usage_entry(
                        &mut self.aux_ui.usage_ledger,
                        &proj,
                        &model_id,
                        in_tok,
                        out_tok,
                        cost,
                    );
                    let provider_name = self
                        .session_ref(session_id)
                        .and_then(|s| s.model_provider.clone())
                        .or_else(|| {
                            self.preferences
                                .auth_provider
                                .map(|p| p.as_str().to_string())
                        })
                        .unwrap_or_else(|| "default".to_string());
                    let analytics_rec = cnx_runtime::usage_analytics::UsageEventRecord {
                        timestamp: cnx_runtime::usage_analytics::now_unix_secs(),
                        session_id: session_id.to_string(),
                        workspace: proj,
                        provider: provider_name,
                        model: model_id,
                        input_tokens: in_tok,
                        cached_input_tokens: cached_tok,
                        output_tokens: out_tok,
                        cost_usd: cost,
                        service_tier: self.preferences.service_tier.clone(),
                        duration_ms,
                    };
                    self.runtime.spawn_blocking(move || {
                        let _ = cnx_runtime::usage_analytics::append_usage_event(
                            &cnx_runtime::usage_analytics::default_usage_log_path(),
                            &analytics_rec,
                        );
                    });
                }
            }
            AgentEvent::Error(error) => {
                let stopped = self.active_runs.get(session_id).is_some_and(|r| r.stopped);
                if !stopped {
                    let now_ms = desktop_state::now().saturating_mul(1000);
                    let auto_resume_pref = self.preferences.auto_resume_on_quota_reset;
                    let st = self.task_states.entry(session_id.to_string()).or_default();
                    if let Some(schedule) = cnx_runtime::build_quota_pause_schedule(&error, now_ms)
                    {
                        st.pause_for_quota_limit(&schedule, auto_resume_pref, now_ms);
                    }
                    st.error = Some(error.clone());
                    if self.session.id == session_id {
                        self.run_error = Some(error);
                    }
                }
            }
        }
    }
    fn finalize_active_reasoning_durations(&mut self, session_id: &str) {
        let drained: Vec<(String, std::time::Instant)> = self
            .active_runs
            .get_mut(session_id)
            .map(|run| run.reasoning_started_at.drain().collect())
            .unwrap_or_default();
        if drained.is_empty() {
            return;
        }
        if let Some(target) = self.session_mut(session_id) {
            for (msg_id, started_at) in drained {
                if let Some(msg) = target.messages.iter_mut().rev().find(|m| m.id == msg_id) {
                    if msg.reasoning_duration_ms.is_none() {
                        msg.reasoning_duration_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                }
            }
        }
    }

    pub(super) fn finish_run_for_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.finalize_active_reasoning_durations(session_id);
        let finished_run = self.active_runs.remove(session_id);
        let unconsumed_steers: Vec<String> = finished_run
            .as_ref()
            .and_then(|r| {
                r.steer_queue
                    .lock()
                    .ok()
                    .map(|mut q| q.drain(..).filter(|s| !s.trim().is_empty()).collect())
            })
            .unwrap_or_default();
        let was_stopped = finished_run.as_ref().is_some_and(|r| r.stopped);
        let automation_source = finished_run.and_then(|r| r.automation_source);
        if self.session.id == session_id {
            self.native_ui.active_automation_tool = None;
            self.close_floating_hud(cx);
        }
        if let Some(state) = self.task_states.get_mut(session_id) {
            for workflow in &mut state.workflows {
                workflow.interrupt();
            }
        }
        if let Some(target) = self.session_mut(session_id) {
            reconcile_interrupted_tools(&mut target.messages);
        }

        let existing_error = self
            .task_states
            .get(session_id)
            .and_then(|s| s.error.clone());
        let otlp_start_secs = self
            .auto_state
            .automation_run_starts
            .get(session_id)
            .copied()
            .unwrap_or_else(desktop_state::now);
        self.maybe_export_otlp_turn_span_on_completion(
            session_id,
            otlp_start_secs,
            existing_error.clone(),
        );
        if !unconsumed_steers.is_empty() {
            let steer_anchor_id = self
                .session_ref(session_id)
                .and_then(|s| s.messages.last().map(|m| m.id.clone()));
            let queue = self
                .follow_up_queues
                .entry(session_id.to_string())
                .or_default();
            for (idx, text) in unconsumed_steers.into_iter().enumerate() {
                queue.insert(
                    idx.min(queue.len()),
                    desktop_state::QueuedPromptItem {
                        id: desktop_state::new_id(),
                        text,
                        mode: desktop_state::QueuedPromptMode::AfterTurn,
                        skills: Vec::new(),
                        files: Vec::new(),
                        images: Vec::new(),
                        enqueued_after_message_id: steer_anchor_id.clone(),
                    },
                );
            }
            if was_stopped || existing_error.is_some() {
                self.task_states
                    .entry(session_id.to_string())
                    .or_default()
                    .queue_paused = true;
            }
        }
        let has_pending_queue = self
            .follow_up_queues
            .get(session_id)
            .is_some_and(|q| !q.is_empty())
            || self
                .task_states
                .get(session_id)
                .is_some_and(|s| !s.queue.is_empty());
        let verification = self
            .session_ref(session_id)
            .map(|s| evaluate_turn_verification(&s.messages))
            .unwrap_or_else(|| ("not_applicable".into(), None));
        let verification_status = verification.0.clone();
        let verification_summary = verification.1.clone();
        if let Some(state) = self.task_states.get_mut(session_id) {
            state.verification_status = verification_status.clone();
            state.verification_summary = verification_summary.clone();
        }
        if !was_stopped && existing_error.is_none() && self.plan_mode_sessions.contains(session_id)
        {
            if let Some((msg_id, content)) = self.session_ref(session_id).and_then(|s| {
                let msg = s.messages.iter().rev().find(|m| {
                    m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty()
                })?;
                let trimmed = msg.content.trim();
                if trimmed.ends_with('?') || trimmed.ends_with('？') {
                    return None;
                }
                Some((msg.id.clone(), trimmed.to_string()))
            }) {
                if let Some(state) = self.task_states.get_mut(session_id) {
                    let revision = state
                        .plan_candidate
                        .as_ref()
                        .map(|p| p.revision.saturating_add(1))
                        .unwrap_or(1);
                    let bp = cnx_app::plan_blueprint::parse_plan_markdown_into_blueprint(
                        &msg_id, revision, &content,
                    );
                    state.plan_candidate = Some(crate::task_state::PlanCandidate {
                        message_id: msg_id,
                        content,
                        revision,
                        blueprint: Some(bp),
                    });
                    state.approved_plan = None;
                }
            }
        }
        let status_text: String = if was_stopped {
            if has_pending_queue {
                self.task_states
                    .entry(session_id.to_string())
                    .or_default()
                    .queue_paused = true;
                self.tr("已停止（队列已自动暂停）", "Stopped (queue paused)")
                    .into()
            } else {
                self.tr("已停止", "Stopped").into()
            }
        } else if let Some(error) = existing_error.clone() {
            self.task_states
                .entry(session_id.to_string())
                .or_default()
                .interrupted(error);
            self.tr("执行失败", "Failed").into()
        } else {
            self.task_states
                .entry(session_id.to_string())
                .or_default()
                .error = None;
            match verification_status.as_str() {
                "failed" => self
                    .tr("回合结束（验证失败）", "Finished (verification failed)")
                    .into(),
                "not_run" => self
                    .tr("回合结束（尚未验证）", "Finished (verification not run)")
                    .into(),
                "passed" => self
                    .tr("已完成（验证通过）", "Completed (verification passed)")
                    .into(),
                _ => self.tr("已完成", "Completed").into(),
            }
        };

        let is_persistent = self.aux_ui.persistent_goal_sessions.contains(session_id);
        let mut persistent_continue_objective: Option<String> = None;
        if let Some(state) = self.task_states.get_mut(session_id) {
            let already_paused = state.goal.as_ref().is_some_and(|g| g.is_paused());
            if already_paused || was_stopped {
                state.pause_goal();
            } else if state.error.is_some() {
                state.pause_goal();
                if let Some(goal) = &mut state.goal {
                    goal.status = "failed".into();
                }
            } else if let Some(goal) = &mut state.goal {
                goal.iteration += 1;
                if is_persistent {
                    if goal.iteration < 8 {
                        goal.status = "running".into();
                        persistent_continue_objective = Some(goal.objective.clone());
                    } else {
                        // Reaching an iteration cap is not evidence that the goal is complete.
                        if goal.started_at_ms > 0 {
                            goal.accumulated_ms = goal.accumulated_ms.saturating_add(
                                now_epoch_ms_u64().saturating_sub(goal.started_at_ms),
                            );
                        }
                        goal.started_at_ms = 0;
                        goal.status = "needs_continuation".into();
                    }
                } else if verification_status == "passed" {
                    // Completion is tied to observed verification evidence, never
                    // to model phrasing or an iteration counter.
                    let _ = state.complete_goal();
                } else {
                    goal.status = "needs_continuation".into();
                }
            }
        }
        if let Some(obj) = persistent_continue_objective {
            let queue_empty = self
                .follow_up_queues
                .get(session_id)
                .is_none_or(Vec::is_empty);
            if queue_empty {
                let cont_text = format!(
                    "[Persistent Goal Mode] Active objective: {obj}\nVerify whether every part of the objective is genuinely complete and tested. If work remains, continue executing the next concrete step; if fully verified, summarize the result for user acceptance."
                );
                let persist_anchor_id = self
                    .session_ref(session_id)
                    .and_then(|s| s.messages.last().map(|m| m.id.clone()));
                self.follow_up_queues
                    .entry(session_id.to_string())
                    .or_default()
                    .push(desktop_state::QueuedPromptItem {
                        id: desktop_state::new_id(),
                        text: cont_text,
                        mode: desktop_state::QueuedPromptMode::AfterTurn,
                        skills: Vec::new(),
                        files: Vec::new(),
                        images: Vec::new(),
                        enqueued_after_message_id: persist_anchor_id,
                    });
            }
        }

        if !was_stopped && existing_error.is_none() {
            let today = desktop_state::today_utc_date();
            let month_prefix = today.get(..7).unwrap_or(today.as_str());
            let today_usd: f64 = self
                .aux_ui
                .usage_ledger
                .iter()
                .filter(|e| e.date == today)
                .map(|e| e.cost_usd)
                .sum();
            let month_usd: f64 = self
                .aux_ui
                .usage_ledger
                .iter()
                .filter(|e| e.date.starts_with(month_prefix))
                .map(|e| e.cost_usd)
                .sum();
            let sess_usd = self
                .session_ref(session_id)
                .map(|s| {
                    cnx_runtime::compact::estimate_context_usage(
                        &s.messages,
                        &self.effective_model_id(),
                    )
                    .estimated_cost_usd
                })
                .unwrap_or(0.0);
            if let Some(warn_msg) = desktop_state::check_budget_threshold_warning_localized(
                &self.preferences.budget,
                month_usd,
                today_usd,
                sess_usd,
                self.preferences.session_budget_usd,
                self.language == Language::Chinese,
            ) {
                let level: u8 = if warn_msg.contains("85%") { 85 } else { 70 };
                let prev_level = self
                    .aux_ui
                    .budget_toast_alerted_level
                    .get(session_id)
                    .copied()
                    .unwrap_or(0);
                if level > prev_level {
                    self.aux_ui
                        .budget_toast_alerted_level
                        .insert(session_id.to_string(), level);
                    self.push_toast(
                        crate::toast_stack::ToastKind::Warning,
                        warn_msg.clone(),
                        None,
                        cx,
                    );
                }
                self.policy_hooks.budget_notice = warn_msg;
            }
        }

        if !was_stopped && existing_error.is_none() && self.preferences.generate_local_memories {
            let ws_key = self.session_workspace_dir(session_id).display().to_string();
            let mut should_consolidate_llm = false;
            if let Some(target_session) = self.session_ref(session_id) {
                let user_turns = target_session
                    .messages
                    .iter()
                    .filter(|m| m.role == cnx_runtime::Role::User)
                    .count();
                should_consolidate_llm = user_turns >= 2 && user_turns % 2 == 0;
                let incoming = cnx_runtime::distill_session_memories(target_session, &ws_key);
                if !incoming.is_empty()
                    && cnx_runtime::merge_memories(&mut self.sync_remote.local_memories, incoming)
                        > 0
                {
                    let _ = cnx_runtime::save_memories(
                        &cnx_runtime::default_memory_store_path(),
                        &self.sync_remote.local_memories,
                    );
                }
            }
            if should_consolidate_llm {
                self.consolidate_session_memories_llm_action(session_id, true, cx);
            }
        }

        if self.session.id == session_id {
            self.status_message = status_text.clone();
            self.run_error = self
                .task_states
                .get(session_id)
                .and_then(|s| s.error.clone());
        } else if automation_source.is_none() {
            self.unread_completed_sessions
                .insert(session_id.to_string());
        }
        if !was_stopped && self.preferences.desktop_notifications_enabled {
            let thread_title = self
                .session_ref(session_id)
                .map(|s| s.title.as_str())
                .unwrap_or("Codex");
            crate::notifications::send_desktop_notification(&status_text, thread_title);
        }
        if self.review_ui.ai_review_session_id.as_deref() == Some(session_id) {
            self.review_ui.ai_review_session_id = None;
            if !was_stopped && existing_error.is_none() {
                if let Some(target_session) = self.session_ref(session_id) {
                    let reply = target_session
                        .messages
                        .iter()
                        .rev()
                        .find(|m| {
                            m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty()
                        })
                        .map(|m| m.content.as_str())
                        .unwrap_or("");
                    let findings = crate::review::parse_ai_review_findings(reply);
                    self.review_ui.ai_review_notice = if self.language == Language::Chinese {
                        format!("AI 结构化审查完成，发现 {} 条问题", findings.len())
                    } else {
                        format!(
                            "Structured AI review complete: {} finding(s)",
                            findings.len()
                        )
                    };
                    self.review_ui.ai_review_findings = findings;
                    self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                    self.review_ui.review_visible = true;
                }
            }
        }

        if let Some((auto_id, auto_name)) = automation_source {
            let now_secs = desktop_state::now();
            let started_at = self
                .auto_state
                .automation_run_starts
                .remove(session_id)
                .unwrap_or(now_secs);
            let duration_secs = now_secs.saturating_sub(started_at);
            let is_dry_run = self
                .session_ref(session_id)
                .is_some_and(|s| s.dry_run || s.title.starts_with("[Dry-Run] "));
            let display_name = if is_dry_run {
                format!("[Dry-Run] {auto_name}")
            } else {
                auto_name
            };
            if let Some(session_snap) = self.session_ref(session_id).cloned() {
                let summary = session_snap
                    .messages
                    .iter()
                    .rev()
                    .find(|m| {
                        m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty()
                    })
                    .map(|m| m.content.chars().take(180).collect::<String>())
                    .unwrap_or_else(|| status_text.clone());
                let run_status = if existing_error.is_some() {
                    "failed".to_string()
                } else if was_stopped {
                    "stopped".to_string()
                } else {
                    "completed".to_string()
                };
                if !is_dry_run {
                    if let Some(job) = self
                        .auto_state
                        .automations
                        .iter_mut()
                        .find(|a| a.id == auto_id)
                    {
                        job.last_run_at = Some(now_secs);
                        job.last_status = Some(status_text.clone());
                        job.record_run_memory_entry(now_secs, &run_status, &summary);
                    }
                }
                let usage_est = cnx_runtime::compact::estimate_context_usage(
                    &session_snap.messages,
                    &self.effective_model_id(),
                );
                let diff_summary = session_snap
                    .worktree_branch
                    .clone()
                    .unwrap_or_else(|| "workspace".into());
                let input_tokens = session_snap
                    .messages
                    .iter()
                    .filter(|m| m.role != cnx_runtime::Role::Assistant)
                    .map(|m| m.content.chars().count() as u64 / 4)
                    .sum::<u64>();
                let output_tokens =
                    (usage_est.estimated_tokens as u64).saturating_sub(input_tokens);
                self.auto_state.automation_runs.insert(
                    0,
                    desktop_state::AutomationRunRecord {
                        id: desktop_state::new_id(),
                        automation_id: auto_id.clone(),
                        automation_name: display_name.clone(),
                        session_id: session_id.to_string(),
                        started_at,
                        finished_at: now_secs,
                        duration_secs,
                        status: run_status.clone(),
                        input_tokens,
                        output_tokens,
                        cost_usd: format!("${:.4}", usage_est.estimated_cost_usd),
                        diff_summary,
                        summary: summary.clone(),
                        dry_run: is_dry_run,
                    },
                );
                if self.auto_state.automation_runs.len() > 100 {
                    self.auto_state.automation_runs.truncate(100);
                }
                self.auto_state.automation_inbox.insert(
                    0,
                    desktop_state::AutomationInboxItem {
                        id: desktop_state::new_id(),
                        automation_id: auto_id,
                        automation_name: display_name,
                        session_id: session_id.to_string(),
                        created_at: now_secs,
                        status: run_status,
                        summary,
                        worktree_path: session_snap.worktree_path,
                        worktree_branch: session_snap.worktree_branch,
                        base_branch: session_snap.base_branch,
                        unread: true,
                        archived: false,
                    },
                );
                if self.auto_state.automation_inbox.len() > 100 {
                    self.auto_state.automation_inbox.truncate(100);
                }
            }
        }

        let allow_auto_title = !was_stopped
            && (existing_error.is_none()
                || existing_error
                    .as_deref()
                    .and_then(crate::workbench::run_notice::parse_iteration_limit_error)
                    .is_some());
        if allow_auto_title && self.preferences.auto_title_sessions {
            self.maybe_spawn_auto_title_task(session_id, cx);
        }

        self.sync_active_run_view();
        let shared_session_snap = self.session_ref(session_id).cloned();
        cx.spawn(async move |this, cx| {
            let entries = cx
                .background_executor()
                .spawn(async move {
                    if let Some(ref s) = shared_session_snap {
                        let _ = cnx_runtime::save_shared_session(
                            &cnx_runtime::default_shared_sessions_dir(),
                            s,
                        );
                    }
                    cnx_runtime::read_audit_entries(&cnx_runtime::default_audit_log_path(), 120)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.policy_hooks.audit_entries = entries;
                cx.notify();
            });
        })
        .detach();
        let arena_done = !self
            .task_states
            .get(session_id)
            .is_some_and(|s| s.error.is_some());
        let session_tokens = self
            .task_states
            .get(session_id)
            .map(|s| s.tokens)
            .unwrap_or(0);
        let session_diff_summary = self
            .session_ref(session_id)
            .and_then(|s| s.worktree_branch.clone())
            .unwrap_or_else(|| "worktree".into());
        let now_s = desktop_state::now();
        if let Some(ref mut arena) = self.aux_ui.active_arena {
            let started = arena.started_at;
            for cand in &mut arena.candidates {
                if cand.session_id == session_id {
                    cand.status = if was_stopped {
                        "stopped".into()
                    } else if arena_done {
                        "completed".into()
                    } else {
                        "failed".into()
                    };
                    cand.tokens = session_tokens;
                    cand.elapsed_secs = now_s.saturating_sub(started);
                    if let Some(fc) = self
                        .task_states
                        .get(session_id)
                        .and_then(|ts| ts.file_changes.values().last())
                    {
                        cand.files_changed = fc.items.len();
                        cand.additions = fc.total_additions().unwrap_or(0);
                        cand.deletions = fc.total_deletions().unwrap_or(0);
                    }
                    cand.diff_summary = session_diff_summary.clone();
                }
            }
        }
        if session_id == self.session.id {
            let ws = self.active_workspace_dir();
            let active_rules: Vec<String> =
                cnx_runtime::workspace_context::discover_instructions_for_paths(&ws, None, &[])
                    .into_iter()
                    .map(|i| i.label)
                    .filter(|l| !self.aux_ui.disabled_instruction_labels.contains(l))
                    .collect();
            let active_memories: Vec<String> = if self
                .session
                .memory_read_enabled
                .unwrap_or(self.preferences.use_local_memories)
                && self.aux_ui.context_include_memories
            {
                self.sync_remote
                    .local_memories
                    .iter()
                    .take(4)
                    .map(|m| m.title.clone())
                    .collect()
            } else {
                Vec::new()
            };
            let active_skills: Vec<String> = self
                .session
                .messages
                .iter()
                .rev()
                .find(|m| m.role == cnx_runtime::Role::User)
                .and_then(|m| m.skills.clone())
                .unwrap_or_default();
            let occ_pct = ((session_tokens as u128 * 100) / 128_000u128).min(100) as u8;
            if let Some(last_asst) =
                self.session.messages.iter_mut().rev().find(|m| {
                    m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty()
                })
            {
                let prov = cnx_protocol::TurnProvenance {
                    active_rules,
                    active_skills,
                    active_memories,
                    context_occupancy_pct: Some(occ_pct),
                };
                if !prov.is_empty() {
                    last_asst.provenance = Some(prov);
                }
            }
        }
        self.persist_active_session();
        cnx_app::crash_sentinel::update_active_context_in_root(
            &desktop_state::state_root(),
            Some(&self.workspace_dir),
            Some(&self.session.id),
            Some(&self.session.title),
            self.any_session_executing(),
            desktop_state::now(),
        );
        if let Some(ref err) = existing_error {
            tracing::warn!(
                session_id = %session_id,
                was_stopped,
                tokens = session_tokens,
                error = %err,
                "Conversation turn finished with error"
            );
        } else {
            tracing::info!(
                session_id = %session_id,
                was_stopped,
                verification = %verification_status,
                tokens = session_tokens,
                "Conversation turn finished"
            );
        }
        cx.emit(projects::ProjectEvent::RefreshTree);
        if !was_stopped
            && self
                .task_states
                .get(session_id)
                .is_some_and(|s| s.error.is_none() && !s.queue_paused)
        {
            self.drain_next_queued_prompt(session_id, cx);
        }
        if self.review_ui.review_visible && self.session.id == session_id {
            self.refresh_review(cx);
        }
        if self.preferences.sound_chime_enabled && !was_stopped {
            let had_error = self
                .task_states
                .get(session_id)
                .is_some_and(|s| s.error.is_some());
            crate::notifications::play_notification_chime(if had_error {
                crate::notifications::NotificationSoundKind::Error
            } else {
                crate::notifications::NotificationSoundKind::Completed
            });
        }
        crate::notifications::write_tray_status_snapshot(
            self.active_runs.len(),
            self.active_runs
                .values()
                .filter(|r| r.pending_approval.is_some())
                .count(),
            self.auto_state
                .automation_inbox
                .iter()
                .filter(|i| i.unread && i.status == "failed")
                .count(),
            self.sync_remote
                .update_info
                .as_ref()
                .filter(|u| u.has_update)
                .map(|u| u.latest_version.as_str()),
        );
        self.native_ui.native_tray.update_status(
            self.active_runs.len(),
            self.active_runs
                .values()
                .filter(|r| r.pending_approval.is_some())
                .count(),
        );
        if self.preferences.tts_on_completion
            && !self.preferences.voice_muted
            && self
                .task_states
                .get(session_id)
                .is_some_and(|s| s.error.is_none())
        {
            let title = if self.session.id == session_id {
                self.session.title.as_str()
            } else {
                self.session_history
                    .get(session_id)
                    .map(|s| s.title.as_str())
                    .unwrap_or("Task")
            };
            crate::notifications::speak_completion_summary(&format!("Completed: {title}"));
        }
        if self.preferences.otlp_gateway_export_enabled {
            let (base_opt, model_slug) = {
                let m = self
                    .session_ref(session_id)
                    .and_then(|s| s.model.clone())
                    .unwrap_or_else(|| self.effective_model_id());
                let ep = if !self.preferences.otlp_endpoint_override.trim().is_empty() {
                    Some(self.preferences.otlp_endpoint_override.trim().to_string())
                } else if !self.api_base.trim().is_empty() {
                    Some(self.api_base.clone())
                } else {
                    None
                };
                (ep, m)
            };
            if let Some(otlp_base) = base_opt {
                let bearer = (!self.api_key.trim().is_empty()).then(|| self.api_key.clone());
                let sid_owned = session_id.to_string();
                let err_owned = existing_error.clone();
                let end_ns = desktop_state::now().saturating_mul(1_000_000_000);
                let span = cnx_runtime::quota_otel::OtlpTurnSpan {
                    session_id: sid_owned,
                    model: model_slug,
                    provider: "codex-gateway".into(),
                    start_unix_nano: end_ns.saturating_sub(1_000_000_000),
                    end_unix_nano: end_ns,
                    input_tokens: 0,
                    output_tokens: 0,
                    tool_calls: 0,
                    ok: err_owned.is_none(),
                    error_message: err_owned,
                };
                self.runtime.spawn(async move {
                    let _ = cnx_runtime::quota_otel::export_otlp_turn_telemetry(
                        &otlp_base,
                        bearer.as_deref(),
                        &span,
                    )
                    .await;
                });
            }
        }
        if self.preferences.gist_sync.enabled && self.preferences.gist_sync.auto_sync {
            self.sync_remote.gist_sync_dirty_at = Some(desktop_state::now());
        }
        self.ingest_agent_scheduled_followups(cx);
        if !was_stopped && existing_error.is_none() {
            self.refresh_post_turn_composer_prediction(session_id);
        }
        self.sync_keep_awake_state();
        self.publish_remote_host_snapshot();
        if !was_stopped {
            let thread_title = self
                .session_ref(session_id)
                .map(|s| s.title.clone())
                .unwrap_or_else(|| "Codex Native".into());
            self.notify_remote_alert_if_configured(
                false,
                "turn_completed",
                status_text,
                thread_title,
            );
        }
        cx.notify();
    }

    fn maybe_spawn_auto_title_task(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(target) = self.session_ref(session_id) else {
            return;
        };
        let user_turns = target
            .messages
            .iter()
            .filter(|m| m.role == cnx_runtime::Role::User)
            .count();
        if !(1..=2).contains(&user_turns) || target.messages.len() < 2 {
            return;
        }
        let cur_title = target.title.as_str();
        let looks_raw = cur_title.chars().count() > 22
            || cur_title.contains('\n')
            || cur_title.contains('`')
            || cur_title.contains(":\\")
            || cur_title.contains(":/")
            || cur_title.starts_with('/')
            || cur_title.starts_with("~/");
        if !looks_raw || cur_title.starts_with("[Auto]") || cur_title.starts_with("[Dry-Run]") {
            return;
        }
        let Some(first_user) = target
            .messages
            .iter()
            .find(|m| m.role == cnx_runtime::Role::User && !m.content.trim().is_empty())
            .map(|m| m.content.chars().take(400).collect::<String>())
        else {
            return;
        };
        let auto_expected = cnx_protocol::clean_session_title_text(first_user.trim(), 48);
        let raw_prefix: String = first_user.trim().chars().take(48).collect();
        if !cnx_protocol::is_default_new_task_title(cur_title)
            && cur_title != auto_expected
            && cur_title != raw_prefix
        {
            return;
        }
        let last_assistant = target
            .messages
            .iter()
            .rev()
            .find(|m| m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty())
            .map(|m| m.content.chars().take(400).collect::<String>())
            .unwrap_or_default();
        let Some((mut cfg, headers)) = self
            .resolve_routed_model_target(&self.preferences.model_routing.summary_model)
            .or_else(|| self.resolve_basic_model_config())
        else {
            return;
        };
        if cfg
            .api_key
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            return;
        }
        cfg.max_tokens = Some(48);
        cfg.temperature = 0.2;

        let is_zh = self.language == Language::Chinese;
        let sys_prompt = if is_zh {
            "请为以下对话生成一个极简语义标题（4-10个汉字或3-6个英文单词），不要加引号、句号或前缀。"
        } else {
            "Generate a concise 3-6 word semantic title for this conversation. Output only the title, no quotes or punctuation."
        };
        let user_prompt = format!("User:\n{first_user}\n\nAssistant:\n{last_assistant}");
        let sid = session_id.to_string();

        let worker = self.runtime.spawn(async move {
            let client = cnx_runtime::LlmClient::new().with_extra_headers(headers);
            let (tx, _rx) = tokio::sync::mpsc::channel(32);
            let msgs = vec![
                cnx_runtime::Message::system(sys_prompt),
                cnx_runtime::Message::user(user_prompt),
            ];
            let res = tokio::time::timeout(
                std::time::Duration::from_secs(8),
                client.stream_chat(&cfg, &msgs, None, tx),
            )
            .await
            .ok()?
            .ok()?;
            let clean = res
                .content
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '“' | '”' | '.' | '。'))
                .trim();
            if clean.is_empty() {
                None
            } else {
                let normalized = cnx_protocol::clean_session_title_text(clean, 48);
                Some(if normalized.is_empty() {
                    clean.chars().take(48).collect::<String>()
                } else {
                    normalized
                })
            }
        });

        cx.spawn(async move |this, cx| {
            let Ok(Some(new_title)) = worker.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(target) = this.session_mut(&sid) {
                    target.title = new_title.clone();
                }
                if let Some(sum) = this.session_summaries.get_mut(&sid) {
                    sum.title = new_title.clone();
                }
                if let Some(conv) = this.conversations.iter_mut().find(|c| c.id == sid) {
                    conv.title = new_title;
                }
                this.persist_active_session();
                this.notify_sidebar(cx);
                cx.notify();
            });
        })
        .detach();
    }
}
