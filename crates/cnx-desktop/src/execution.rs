use super::*;
use anyhow::{bail, Context as _, Result};
use gpui_kit::component::notification::Notification;
use std::io::Write;
use std::path::{Path, PathBuf};

mod dispatch;
mod events;
mod local_command;
mod mentions;
mod rewind;
mod turn;
use mentions::{expand_virtual_mentions_async, prompt_needs_async_mention_expansion};
pub(crate) use turn::{
    format_session_sandbox_mode_override, parse_session_policy_profile_override,
    parse_session_sandbox_mode_override, resolve_effective_policy_profile,
    resolve_effective_sandbox_mode,
};

pub(crate) struct PendingApproval {
    pub call: cnx_runtime::ToolCall,
    pub reason: String,
    pub approval_key: String,
    pub responder: Option<tokio::sync::oneshot::Sender<cnx_runtime::ToolApprovalDecision>>,
}

pub(crate) struct PendingUserQuestion {
    pub id: String,
    pub questions: Vec<cnx_runtime::UserQuestionItem>,
    pub selections: Vec<HashSet<String>>,
    pub responder: Option<tokio::sync::oneshot::Sender<cnx_runtime::UserQuestionResponse>>,
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveRetryStatus {
    pub attempt: usize,
    pub max_retries: usize,
    pub delay_ms: u64,
    pub reason: String,
}

pub(crate) struct ActiveRun {
    pub generation: u64,
    pub abort_handle: Option<tokio::task::AbortHandle>,
    pub stopped: bool,
    pub status_message: String,
    pub active_retry: Option<ActiveRetryStatus>,
    pub workflow_controls: cnx_runtime::workflow_control::WorkflowControls,
    pub pending_approval: Option<PendingApproval>,
    pub pending_question: Option<PendingUserQuestion>,
    pub steer_queue: Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    pub codex_interrupt: Arc<std::sync::atomic::AtomicBool>,
    pub automation_source: Option<(String, String)>,
    pub live_tool_outputs: HashMap<String, String>,
    pub reasoning_started_at: HashMap<String, std::time::Instant>,
    pub llm_step_started_at: std::time::Instant,
    pub started_at: std::time::Instant,
    pub call_input_tokens: u64,
    pub call_cached_input_tokens: u64,
    pub call_output_tokens: u64,
}

pub(super) struct HtmlPreviewNotice;

fn write_artifact_file(file_path: &Path, content: &str) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(file_path).context("无法创建 HTML 产物")?;
    file.write_all(content.as_bytes())
        .context("无法写入 HTML 产物")
}

pub(crate) fn read_file_bytes_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("Failed to open file {}", path.display()))?;
    let mut buf = Vec::with_capacity(64 * 1024);
    (&mut file)
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut buf)
        .with_context(|| format!("Failed to read file {}", path.display()))?;
    if buf.len() > max_bytes {
        bail!(
            "File {} exceeds maximum {} bytes read limit",
            path.display(),
            max_bytes
        );
    }
    Ok(buf)
}

pub(crate) fn read_file_utf8_bounded(path: &Path, max_bytes: usize) -> Result<String> {
    let bytes = read_file_bytes_bounded(path, max_bytes)?;
    String::from_utf8(bytes).with_context(|| format!("File {} is not valid UTF-8", path.display()))
}

fn prune_old_html_artifacts(dir: &Path, max_keep: usize, max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !name.starts_with("app_web_") || !name.ends_with(".html") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        if now.duration_since(mtime).unwrap_or_default() > max_age {
            let _ = std::fs::remove_file(&path);
        } else {
            files.push((mtime, path));
        }
    }
    if files.len() > max_keep {
        files.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_, old_path) in files.into_iter().skip(max_keep) {
            let _ = std::fs::remove_file(old_path);
        }
    }
}

pub fn open_html_artifact(
    content: &str,
    is_dark: bool,
    colors: &crate::theme::ThemeColors,
) -> Result<PathBuf> {
    if content.len() > crate::generative_ui::MAX_ARTIFACT_BYTES {
        bail!(
            "HTML 产物超过 {} 字节限制",
            crate::generative_ui::MAX_ARTIFACT_BYTES
        );
    }
    let themed_html =
        crate::generative_ui::inject_theme_variables_to_html(content, is_dark, colors);
    let artifacts_dir = crate::desktop_state::state_root().join("artifacts");
    std::fs::create_dir_all(&artifacts_dir).context("无法创建 HTML 产物目录")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&artifacts_dir, std::fs::Permissions::from_mode(0o700));
    }
    prune_old_html_artifacts(
        &artifacts_dir,
        20,
        std::time::Duration::from_secs(24 * 3600),
    );
    let file_path = artifacts_dir.join(format!("app_web_{}.html", crate::desktop_state::new_id()));
    write_artifact_file(&file_path, &themed_html)?;
    if let Err(error) = crate::open_external::launch_in_default_browser(file_path.as_os_str()) {
        let _ = std::fs::remove_file(&file_path);
        return Err(error);
    }
    Ok(file_path)
}

pub(super) async fn expand_mcp_resource_refs(
    mgr: &cnx_runtime::mcp::McpManager,
    base_prompt: String,
) -> String {
    if !base_prompt.contains("@mcp:") {
        return base_prompt;
    }
    let mut mcp_refs = Vec::new();
    for tok in base_prompt.split_whitespace() {
        let clean = tok.trim_end_matches([',', '.', ';', ')']);
        if let Some(after) = clean.strip_prefix("@mcp:") {
            if let Some((srv, uri)) = after.split_once(':') {
                mcp_refs.push((srv.to_string(), uri.to_string()));
            }
        }
    }
    if mcp_refs.is_empty() {
        return base_prompt;
    }
    let mut appendix = String::new();
    for (srv, uri) in mcp_refs {
        if let Ok(contents) = mgr.read_resource(&srv, &uri).await {
            for c in contents {
                if let Some(txt) = c.text {
                    let clamped: String = txt.chars().take(12_000).collect();
                    appendix.push_str(&format!(
                        "\n\n<mcp-resource server=\"{srv}\" uri=\"{}\">\n{clamped}\n</mcp-resource>",
                        c.uri
                    ));
                }
            }
        }
    }
    format!("{base_prompt}{appendix}")
}

/// Only explicit `$command` input is routed to the local shell directly.
/// Natural language and bare command prefixes always go through the AI agent.
pub(super) fn local_command(prompt: &str) -> Option<String> {
    let command = prompt.trim().strip_prefix('$')?.trim();
    (!command.is_empty()).then(|| command.to_string())
}

pub use cnx_app::task_state::reconcile_interrupted_tools;
impl PiDesktopApp {
    pub(crate) fn is_session_executing(&self, session_id: &str) -> bool {
        self.active_runs.contains_key(session_id)
    }

    pub(crate) fn any_session_executing(&self) -> bool {
        !self.active_runs.is_empty()
    }

    pub(crate) fn session_needs_approval(&self, session_id: &str) -> bool {
        self.active_runs
            .get(session_id)
            .is_some_and(|run| run.pending_approval.is_some())
    }

    pub(crate) fn active_pending_approval(&self) -> Option<&PendingApproval> {
        self.active_runs
            .get(&self.session.id)
            .and_then(|run| run.pending_approval.as_ref())
    }

    pub(crate) fn sync_active_run_view(&mut self) {
        if let Some(run) = self.active_runs.get(&self.session.id) {
            self.is_executing = true;
            self.run_stopped = run.stopped;
            self.status_message = run.status_message.clone();
            self.workflow_controls = run.workflow_controls.clone();
        } else {
            self.is_executing = false;
            self.run_stopped = false;
        }
    }

    pub(crate) fn session_ref(&self, session_id: &str) -> Option<&Session> {
        if self.session.id == session_id {
            Some(&self.session)
        } else {
            self.session_history.get(session_id)
        }
    }

    pub(crate) fn session_mut(&mut self, session_id: &str) -> Option<&mut Session> {
        if self.session.id == session_id {
            Some(&mut self.session)
        } else {
            self.session_history.get_mut(session_id)
        }
    }

    pub fn submit_prompt(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.submit_prompt_with_attachments(prompt, Vec::new(), Vec::new(), Vec::new(), cx);
    }

    pub fn effective_model_id(&self) -> String {
        self.provider_ui
            .provider_registry
            .resolve_effective_model_id(
                self.session.model.as_deref(),
                self.project_overrides.model.as_deref(),
                &self.model_identifier,
                cnx_app::DEFAULT_MODELS[0].1,
            )
    }

    pub fn effective_reasoning_effort(&self) -> cnx_runtime::ReasoningEffort {
        let raw = self
            .project_overrides
            .reasoning_effort
            .unwrap_or(self.preferences.reasoning_effort);
        self.active_model_capabilities().clamp_effort(raw)
    }

    pub fn effective_policy_profile_for_session(
        &self,
        session_id: &str,
    ) -> cnx_runtime::PolicyProfile {
        let sess_override = self.session_ref(session_id).and_then(|s| {
            parse_session_policy_profile_override(s.policy_profile_override.as_deref())
        });
        resolve_effective_policy_profile(
            sess_override,
            self.project_overrides.policy_profile,
            self.preferences.policy_profile,
            self.preferences.engine,
            self.session_ref(session_id).map(|session| session.engine),
        )
    }

    pub fn effective_sandbox_config(&self) -> cnx_runtime::SandboxConfig {
        self.effective_sandbox_config_for_session(&self.session.id)
    }

    pub fn effective_sandbox_config_for_session(
        &self,
        session_id: &str,
    ) -> cnx_runtime::SandboxConfig {
        let img = self.preferences.sandbox_container_image.trim();
        let writable_roots: Vec<std::path::PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .filter_map(|p| {
                let t = p.trim();
                (!t.is_empty()).then(|| std::path::PathBuf::from(t))
            })
            .collect();
        let plan_mode = self.plan_mode_sessions.contains(session_id);
        let effective_profile = self.effective_policy_profile_for_session(session_id);
        let sess_sb = self
            .session_ref(session_id)
            .and_then(|s| parse_session_sandbox_mode_override(s.sandbox_mode_override.as_deref()));
        let mode = resolve_effective_sandbox_mode(
            plan_mode,
            sess_sb,
            self.project_overrides.sandbox_mode,
            self.preferences.sandbox_mode,
            effective_profile,
        );
        let store = cnx_app::global_deployment_store();
        let policy = store.policy();
        let managed = policy.managed;
        let allow_network = self.preferences.sandbox_allow_network
            && !(managed && policy.network.mode == cnx_protocol::NetworkMode::AirGapped)
            && !(managed && store.fatal_error().is_some());
        let allowed_domains = if managed && policy.network.restrict_to_allow_hosts {
            policy.network.allow_hosts.clone()
        } else {
            self.preferences.sandbox_allowed_domains.clone()
        };
        cnx_runtime::SandboxConfig {
            mode,
            allow_network,
            backend: self.preferences.sandbox_backend,
            container_image: (!img.is_empty()).then(|| img.to_string()),
            writable_roots,
            allowed_domains,
        }
    }

    pub fn resolve_routed_model_target(
        &self,
        slug: &str,
    ) -> Option<(ModelConfig, Vec<(String, String)>)> {
        let trimmed = crate::bootstrap::provider_init::filter_valid_model_ref(
            Some(slug),
            &self.provider_ui.provider_registry,
        )?;
        let trimmed = trimmed.as_str();
        let creds = CredentialStore::new(CredentialStore::default_path());
        let env_fallback = self.legacy_fallback.as_ref();
        let resolved =
            self.provider_ui
                .provider_registry
                .resolve_target(trimmed, &creds, env_fallback)?;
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
        Some((cfg, headers))
    }

    pub fn resolve_basic_model_config(&self) -> Option<(ModelConfig, Vec<(String, String)>)> {
        let creds = CredentialStore::new(CredentialStore::default_path());
        let env_fallback = self.legacy_fallback.as_ref();
        let preferred_model = self.effective_model_id();
        let reg = &self.provider_ui.provider_registry;
        let has_override = crate::bootstrap::provider_init::filter_valid_model_ref(
            self.session.model.as_deref(),
            reg,
        )
        .is_some()
            || crate::bootstrap::provider_init::filter_valid_model_ref(
                self.project_overrides.model.as_deref(),
                reg,
            )
            .is_some();
        let target = if has_override {
            self.provider_ui.provider_registry.resolve_target(
                &preferred_model,
                &creds,
                env_fallback,
            )
        } else {
            self.provider_ui
                .provider_registry
                .active_model()
                .and_then(|active| {
                    self.provider_ui.provider_registry.resolve_target(
                        &active.key,
                        &creds,
                        env_fallback,
                    )
                })
                .or_else(|| {
                    self.provider_ui.provider_registry.resolve_target(
                        &preferred_model,
                        &creds,
                        env_fallback,
                    )
                })
        };
        if let Some(resolved) = target {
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
            return Some((cfg, headers));
        }
        if !self.api_key.trim().is_empty() {
            return Some((
                ModelConfig {
                    provider: "openai-compatible".into(),
                    model: preferred_model,
                    api_base: Some(self.api_base.clone()),
                    api_key: Some(self.api_key.clone()),
                    temperature: 0.2,
                    max_tokens: Some(8192),
                },
                Vec::new(),
            ));
        }
        None
    }

    pub fn steer_active_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let instruction = self.input_state.read(cx).value().trim().to_string();
        if instruction.is_empty() {
            let hint = self
                .tr(
                    "请先在输入框输入纠偏内容，再点击纠偏或按 Tab",
                    "Type the correction in the composer first, then click Steer or press Tab",
                )
                .to_string();
            self.push_toast(crate::toast_stack::ToastKind::Info, hint, None, cx);
            return;
        }
        if !self.active_runs.contains_key(&self.session.id) {
            let hint = self
                .tr(
                    "当前没有正在运行的回合，无法纠偏；请直接发送消息",
                    "No active turn to steer; send the message instead",
                )
                .to_string();
            self.push_toast(crate::toast_stack::ToastKind::Warning, hint, None, cx);
            return;
        }
        let confirmation = self.tr(
            "已发送纠偏指令，将在当前步骤完成后注入",
            "Steer queued for the next agent step",
        );
        if let Some(run) = self.active_runs.get_mut(&self.session.id) {
            if let Ok(mut q) = run.steer_queue.lock() {
                q.push_back(instruction);
            }
            run.status_message = confirmation.to_string();
        }
        self.input_state
            .update(cx, |input, cx| input.clean(window, cx));
        self.draft_state.drafts.remove(&self.session.id);
        self.status_message = confirmation.into();
        self.push_toast(crate::toast_stack::ToastKind::Info, confirmation, None, cx);
        cx.notify();
    }

    pub fn submit_prompt_with_attachments(
        &mut self,
        prompt: String,
        skills: Vec<String>,
        files: Vec<String>,
        images: Vec<cnx_runtime::ImageAttachment>,
        cx: &mut Context<Self>,
    ) {
        if let Some(editing_id) = self.overlay_ui.editing_message_id.take() {
            if !self.is_session_executing(&self.session.id) {
                if let Some(pos) = self
                    .session
                    .messages
                    .iter()
                    .position(|m| m.id == editing_id)
                {
                    if self.aux_ui.editing_rewind_files {
                        self.rewind_turn_files(&editing_id, cx);
                        self.aux_ui.editing_rewind_files = false;
                    }
                    self.record_codex_thread_rollback_before_cut(pos);
                    self.session.fork_branch_at(pos, Vec::new());
                }
            }
        }
        let session_id = self.session.id.clone();
        self.submit_prompt_for_session(session_id, prompt, skills, files, images, cx);
    }

    pub(crate) fn submit_prompt_for_session(
        &mut self,
        session_id: String,
        prompt: String,
        skills: Vec<String>,
        files: Vec<String>,
        images: Vec<cnx_runtime::ImageAttachment>,
        cx: &mut Context<Self>,
    ) {
        if self.is_session_executing(&session_id) || (prompt.trim().is_empty() && images.is_empty())
        {
            return;
        }
        self.ensure_session_loaded(&session_id);
        let Some(existing_session) = self.session_ref(&session_id).cloned() else {
            return;
        };
        let is_active = self.session.id == session_id;
        if is_active && self.project_nav.draft_execution_preparing {
            self.run_error = Some(
                self.tr(
                    "执行环境正在准备中，请等待准备完成后再发送。",
                    "Execution environment is still preparing; wait until it is ready before sending.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        if let Some(wt) = existing_session
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            if !std::path::Path::new(wt).is_dir() {
                let msg = self
                    .tr(
                        "隔离 Worktree 已失效，已阻止启动（不会静默回退到本地工作区）。请切换执行环境或重新创建 Worktree。",
                        "The isolated Worktree is missing; execution was blocked instead of silently falling back to Local. Switch targets or recreate the Worktree.",
                    )
                    .to_string();
                self.run_error = Some(msg.clone());
                if let Some(state) = self.task_states.get_mut(&session_id) {
                    state.error = Some(msg);
                }
                cx.notify();
                return;
            }
        }
        if is_active {
            let target = self.effective_draft_execution_target();
            if target == crate::ui_state::DraftExecutionTarget::Worktree
                && existing_session
                    .worktree_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .is_none()
            {
                self.run_error = Some(
                    self.tr(
                        "隔离 Worktree 尚未就绪，已阻止发送；请等待创建成功或切换到本地工作区。",
                        "Isolated Worktree is not ready; sending was blocked until creation succeeds or you switch to Local.",
                    )
                    .into(),
                );
                cx.notify();
                return;
            }
        }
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
        let session_stats = cnx_runtime::compact::estimate_context_usage(
            &existing_session.messages,
            &self.effective_model_id(),
        );
        let is_auto = self
            .auto_state
            .automation_run_starts
            .contains_key(&session_id);
        if let Some(reason) = desktop_state::check_budget_status_localized(
            &self.preferences.budget,
            today_usd,
            session_stats.estimated_cost_usd,
            is_auto,
            self.language == Language::Chinese,
        ) {
            self.policy_hooks.budget_notice = reason.clone();
            if is_active {
                self.run_error = Some(reason);
            }
            cx.notify();
            return;
        }
        if let Some(warn_msg) = desktop_state::check_budget_threshold_warning_localized(
            &self.preferences.budget,
            month_usd,
            today_usd,
            session_stats.estimated_cost_usd,
            self.preferences.session_budget_usd,
            self.language == Language::Chinese,
        ) {
            self.policy_hooks.budget_notice = warn_msg;
        }
        if is_active {
            self.run_error = None;
            self.run_stopped = false;
        }
        if self.aux_ui.armed_goal_sessions.remove(&session_id) {
            let obj = prompt.trim().to_string();
            if !obj.is_empty() {
                let goal_ws = self.session_workspace_dir(&session_id);
                self.task_states
                    .entry(session_id.clone())
                    .or_default()
                    .set_goal_for_workspace(obj, Some(&goal_ws));
            }
        }
        {
            let state = self.task_states.entry(session_id.clone()).or_default();
            state.begin();
            state.plan_candidate = None;
            state.approved_plan = None;
            if state.goal.as_ref().is_some_and(|g| !g.is_paused()) {
                state.resume_goal();
            }
        }
        self.run_generation += 1;
        let generation = self.run_generation;
        let working_label: String = self.tr("正在执行", "Working").into();
        self.active_runs.insert(
            session_id.clone(),
            ActiveRun {
                generation,
                abort_handle: None,
                stopped: false,
                status_message: working_label,
                active_retry: None,
                workflow_controls: Default::default(),
                pending_approval: None,
                pending_question: None,
                steer_queue: Arc::default(),
                codex_interrupt: Arc::default(),
                automation_source: None,
                live_tool_outputs: HashMap::new(),
                reasoning_started_at: HashMap::new(),
                llm_step_started_at: std::time::Instant::now(),
                started_at: std::time::Instant::now(),
                call_input_tokens: 0,
                call_cached_input_tokens: 0,
                call_output_tokens: 0,
            },
        );
        self.unread_completed_sessions.remove(&session_id);
        self.sync_keep_awake_state();
        self.publish_remote_host_snapshot();
        let needs_title = !existing_session
            .messages
            .iter()
            .any(|m| m.role == cnx_runtime::Role::User)
            && cnx_protocol::is_default_new_task_title(&existing_session.title);
        let new_title: Option<String> = needs_title.then(|| {
            let trimmed = prompt.trim();
            if trimmed.is_empty() && !images.is_empty() {
                self.tr("图片分析", "Image analysis").to_string()
            } else {
                let cleaned = cnx_protocol::clean_session_title_text(trimmed, 48);
                if cleaned.is_empty() {
                    trimmed.chars().take(48).collect()
                } else {
                    cleaned
                }
            }
        });
        if let Some(title) = &new_title {
            if let Some(entry) = self
                .conversations
                .iter_mut()
                .find(|entry| entry.id == session_id)
            {
                entry.title = title.clone();
            }
        }
        let raw_trimmed = prompt.trim().to_string();
        let mut prompt_with_ide = if is_active && self.codex_eco.ide_context_attached {
            if let Some(ref ide_ctx) = self.codex_eco.ide_context {
                let ws_dir = self.session_workspace_dir(&session_id);
                if let Some(block) = cnx_runtime::format_ide_context_prompt(ide_ctx, &ws_dir) {
                    format!("{block}\n\n{raw_trimmed}")
                } else {
                    raw_trimmed.clone()
                }
            } else {
                raw_trimmed.clone()
            }
        } else {
            raw_trimmed.clone()
        };
        if let Some(ann_queue) = self.draft_state.inline_annotations.remove(&session_id) {
            if let Some(ann_appendix) =
                ann_queue.format_prompt_appendix(self.language == Language::Chinese)
            {
                prompt_with_ide = format!("{prompt_with_ide}\n\n{ann_appendix}");
            }
        }
        self.draft_state.active_annotation_target = None;
        let needs_async_mentions = prompt_needs_async_mention_expansion(
            &raw_trimmed,
            &self.project_overrides.pinned_files,
        );
        if needs_async_mentions {
            let resolving_label: String = self
                .tr("正在解析上下文引用…", "Resolving context mentions...")
                .into();
            if let Some(run) = self.active_runs.get_mut(&session_id) {
                run.status_message = resolving_label;
            }
        }
        let (files, extra_folder_block) = self.expand_additional_workspace_attached_files(files);
        let final_prompt = if let Some(extra_blk) = extra_folder_block {
            format!("{extra_blk}\n\n{}", prompt_with_ide.trim())
        } else {
            prompt_with_ide.trim().to_string()
        };
        let mut inserted_msg_id = String::new();
        if let Some(target) = self.session_mut(&session_id) {
            if let Some(title) = new_title {
                target.title = title;
            }
            let msg = Message::user_with_attachments(&final_prompt, skills, files, images);
            inserted_msg_id = msg.id.clone();
            target.messages.push(msg);
            target.updated_at = desktop_state::now() as i64 * 1000;
        }
        let switched_surface =
            is_active && (self.settings_ui.show_settings || self.sidebar.selected_nav != "chat");
        if is_active {
            self.settings_ui.show_settings = false;
            self.sidebar.selected_nav = "chat";
        }
        self.sync_active_run_view();
        self.record_turn_started_diagnostics(&session_id, needs_async_mentions);
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        if self.persistence.storage_read_failed {
            self.fail_unsaved_run_for_session(&session_id, cx);
            return;
        }
        if !needs_async_mentions {
            if is_active {
                self.scroll_ui.scroll_pinned = true;
                self.scroll_ui
                    .transcript_list
                    .set_follow_mode(gpui::FollowMode::Tail);
                self.scroll_ui.transcript_list.scroll_to_end();
            }
            if switched_surface {
                cx.notify();
            } else {
                self.notify_domains(
                    crate::ui_state::DOMAIN_TRANSCRIPT
                        | crate::ui_state::DOMAIN_COMPOSER
                        | crate::ui_state::DOMAIN_SIDEBAR,
                    cx,
                );
            }
            if let Some(command) = local_command(&prompt_with_ide) {
                self.start_local_command_for_session(session_id, generation, command, cx);
            } else if self.has_active_model_credential() || !self.api_key.trim().is_empty() {
                self.start_agent_turn_for_session(session_id, generation, cx);
            } else {
                self.active_runs.remove(&session_id);
                let err: String = self
                    .tr(
                        "请在设置中配置 API Key 后重试。",
                        "Configure an API key in Settings, then retry.",
                    )
                    .into();
                if self.session.id == session_id {
                    self.run_error = Some(err.clone());
                }
                self.task_states
                    .entry(session_id)
                    .or_default()
                    .interrupted(err);
                self.sync_active_run_view();
                self.persist_active_session();
                cx.notify();
            }
            return;
        }

        if is_active {
            self.scroll_ui.scroll_pinned = true;
            self.scroll_ui
                .transcript_list
                .set_follow_mode(gpui::FollowMode::Tail);
            self.scroll_ui.transcript_list.scroll_to_end();
        }
        cx.notify();
        let mention_input = self.prepare_mention_expansion_input(&session_id, cx);
        let worker = self.runtime.spawn(expand_virtual_mentions_async(
            mention_input,
            raw_trimmed.clone(),
        ));
        cx.spawn(async move |this, cx| {
            let expanded_res = worker.await;
            let _ = this.update(cx, |this, cx| {
                let still_valid = this
                    .active_runs
                    .get(&session_id)
                    .is_some_and(|r| r.generation == generation && !r.stopped);
                if !still_valid {
                    return;
                }
                let working_label: String = this.tr("正在执行", "Working").into();
                if let Some(run) = this.active_runs.get_mut(&session_id) {
                    run.status_message = working_label;
                }
                let expanded_body = expanded_res.unwrap_or_else(|_| raw_trimmed.clone());
                let final_prompt = if prompt_with_ide == raw_trimmed {
                    expanded_body
                } else {
                    let prefix_len = prompt_with_ide.len().saturating_sub(raw_trimmed.len());
                    format!("{}{}", &prompt_with_ide[..prefix_len], expanded_body)
                };
                if let Some(target) = this.session_mut(&session_id) {
                    if let Some(msg) = target
                        .messages
                        .iter_mut()
                        .rev()
                        .find(|m| m.id == inserted_msg_id)
                    {
                        msg.content = final_prompt.trim().to_string();
                    }
                    target.updated_at = desktop_state::now() as i64 * 1000;
                }
                this.sync_active_run_view();
                this.persist_active_session();
                if this.persistence.storage_read_failed {
                    this.fail_unsaved_run_for_session(&session_id, cx);
                    return;
                }
                cx.notify();
                if let Some(command) = local_command(&final_prompt) {
                    this.start_local_command_for_session(session_id, generation, command, cx);
                } else if this.has_active_model_credential() || !this.api_key.trim().is_empty() {
                    this.start_agent_turn_for_session(session_id, generation, cx);
                } else {
                    this.active_runs.remove(&session_id);
                    let err: String = this
                        .tr(
                            "请在设置中配置 API Key 后重试。",
                            "Configure an API key in Settings, then retry.",
                        )
                        .into();
                    if this.session.id == session_id {
                        this.run_error = Some(err.clone());
                    }
                    this.task_states
                        .entry(session_id)
                        .or_default()
                        .interrupted(err);
                    this.sync_active_run_view();
                    this.persist_active_session();
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn fail_unsaved_run_for_session(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let err = self.persistence.storage_error.clone();
        self.task_states
            .entry(session_id.to_string())
            .or_default()
            .error = Some(err.clone());
        if self.session.id == session_id {
            self.run_error = Some(err);
        }
        self.finish_run_for_session(session_id, cx);
    }

    pub(crate) fn restart_active_turn_for_regenerate(
        &mut self,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.active_runs.contains_key(&session_id) {
            return;
        }
        let is_active = self.session.id == session_id;
        if is_active {
            self.run_error = None;
            self.run_stopped = false;
        }
        self.task_states
            .entry(session_id.clone())
            .or_default()
            .begin();
        self.run_generation += 1;
        let generation = self.run_generation;
        let working_label: String = self.tr("正在重新生成", "Regenerating").into();
        self.active_runs.insert(
            session_id.clone(),
            ActiveRun {
                generation,
                abort_handle: None,
                stopped: false,
                status_message: working_label,
                active_retry: None,
                workflow_controls: Default::default(),
                pending_approval: None,
                pending_question: None,
                steer_queue: Arc::default(),
                codex_interrupt: Arc::default(),
                automation_source: None,
                live_tool_outputs: HashMap::new(),
                reasoning_started_at: HashMap::new(),
                llm_step_started_at: std::time::Instant::now(),
                started_at: std::time::Instant::now(),
                call_input_tokens: 0,
                call_cached_input_tokens: 0,
                call_output_tokens: 0,
            },
        );
        self.sync_active_run_view();
        self.persist_active_session();
        if self.has_active_model_credential() || !self.api_key.trim().is_empty() {
            self.start_agent_turn_for_session(session_id, generation, cx);
        } else {
            self.active_runs.remove(&session_id);
            if is_active {
                self.run_error = Some(
                    self.tr(
                        "请在设置中配置 API Key 后重试。",
                        "Configure an API key in Settings, then retry.",
                    )
                    .into(),
                );
            }
            self.sync_active_run_view();
        }
        cx.notify();
    }
    pub(crate) fn resolve_tool_approval(
        &mut self,
        session_id: &str,
        decision: cnx_runtime::ToolApprovalDecision,
        cx: &mut Context<Self>,
    ) {
        let working_label: String = self.tr("正在执行", "Working").into();
        let Some(run) = self.active_runs.get_mut(session_id) else {
            return;
        };
        let Some(mut pending) = run.pending_approval.take() else {
            return;
        };
        run.status_message = working_label;
        let mut should_persist = false;
        let cache_key = !pending.approval_key.starts_with("outbound:");
        match decision {
            cnx_runtime::ToolApprovalDecision::AllowForSession if cache_key => {
                self.session_always_approved_tools
                    .entry(session_id.to_string())
                    .or_default()
                    .insert(pending.approval_key.clone());
            }
            cnx_runtime::ToolApprovalDecision::AllowForSession => {}
            cnx_runtime::ToolApprovalDecision::AllowAllForSession => {
                let entry = self
                    .session_always_approved_tools
                    .entry(session_id.to_string())
                    .or_default();
                entry.insert("*".to_string());
                if cache_key {
                    entry.insert(pending.approval_key.clone());
                }
            }
            cnx_runtime::ToolApprovalDecision::AllowWithRule { ref pattern, scope } => {
                if cache_key {
                    self.session_always_approved_tools
                        .entry(session_id.to_string())
                        .or_default()
                        .insert(pending.approval_key.clone());
                }
                let target_list = match scope {
                    cnx_runtime::ApprovalRuleScope::Global => &mut self.policy_hooks.approval_rules,
                    cnx_runtime::ApprovalRuleScope::Project => {
                        &mut self.policy_hooks.project_approval_rules
                    }
                };
                let exists = target_list.iter().any(|r| {
                    r.enabled
                        && r.action == cnx_runtime::ApprovalRuleAction::Allow
                        && r.tool == pending.call.name
                        && r.pattern == *pattern
                });
                if !exists {
                    target_list.push(cnx_runtime::ApprovalRule {
                        id: desktop_state::new_id(),
                        tool: pending.call.name.clone(),
                        pattern: pattern.clone(),
                        action: cnx_runtime::ApprovalRuleAction::Allow,
                        scope,
                        enabled: true,
                        source: cnx_runtime::ApprovalRuleSource::Local,
                    });
                    should_persist = true;
                }
                if pending.call.name == "desktop" {
                    if let Some(raw_app) = pending
                        .call
                        .arguments
                        .get("app")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let norm = cnx_runtime::normalize_desktop_app_id(raw_app);
                        if !norm.is_empty()
                            && !self
                                .preferences
                                .desktop_always_allowed_apps
                                .iter()
                                .any(|a| cnx_runtime::normalize_desktop_app_id(a) == norm)
                        {
                            self.preferences
                                .desktop_always_allowed_apps
                                .push(raw_app.to_string());
                            should_persist = true;
                        }
                        if self.preferences.codex_auto_sync_enabled {
                            if let Some(codex_dir) = cnx_runtime::codex_config::default_codex_dir()
                            {
                                let app_for_codex = raw_app.to_string();
                                self.runtime.spawn_blocking(move || {
                                    let _ = cnx_runtime::append_codex_always_allowed_app(
                                        &codex_dir,
                                        &app_for_codex,
                                    );
                                });
                            }
                        }
                    }
                }
            }
            cnx_runtime::ToolApprovalDecision::AllowOnce => {
                self.aux_ui.last_blocked_action = None;
            }
            cnx_runtime::ToolApprovalDecision::Deny { ref reason } => {
                let preview: String = pending
                    .call
                    .arguments
                    .get("command")
                    .or_else(|| pending.call.arguments.get("path"))
                    .or_else(|| pending.call.arguments.get("url"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.chars().take(80).collect())
                    .unwrap_or_else(|| pending.approval_key.chars().take(80).collect());
                let why = reason
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        self.tr(
                            "审批已拒绝（沙盒或权限限制生效）",
                            "Tool approval denied by user or sandbox policy",
                        )
                        .into()
                    });
                self.aux_ui.last_blocked_action = Some(crate::app_state::BlockedActionNotice {
                    tool_name: pending.call.name.clone(),
                    action_preview: preview,
                    reason: why,
                });
            }
        }
        if let Some(tx) = pending.responder.take() {
            let _ = tx.send(decision);
        }
        if should_persist {
            self.persist_active_session();
        }
        self.sync_active_run_view();
        self.publish_remote_host_snapshot();
        cx.notify();
    }

    pub fn stop_run(&mut self, cx: &mut Context<Self>) {
        let session_id = self.session.id.clone();
        self.stop_session_run(&session_id, cx);
    }

    pub fn stop_all_executing_runs(&mut self, cx: &mut Context<Self>) {
        let running_ids: Vec<String> = self.active_runs.keys().cloned().collect();
        if running_ids.is_empty() {
            return;
        }
        let msg = format!(
            "{} ({})",
            self.tr("已通过全局热键停止", "Stopped by global hotkey"),
            cnx_runtime::tools::desktop::abort_hotkey_label()
        );
        for sid in running_ids {
            self.stop_session_run(&sid, cx);
            if let Some(run) = self.active_runs.get_mut(&sid) {
                run.status_message = msg.clone();
            }
        }
        self.status_message = msg;
        cx.notify();
    }

    pub(crate) fn active_pending_question(&self) -> Option<&PendingUserQuestion> {
        self.active_runs
            .get(&self.session.id)
            .and_then(|run| run.pending_question.as_ref())
    }

    pub(crate) fn toggle_user_question_option(
        &mut self,
        session_id: &str,
        q_idx: usize,
        label: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(run) = self.active_runs.get_mut(session_id) {
            if let Some(pending) = run.pending_question.as_mut() {
                let multi = pending.questions.get(q_idx).is_some_and(|q| q.multi_select);
                if let Some(set) = pending.selections.get_mut(q_idx) {
                    if multi {
                        if !set.remove(&label) {
                            set.insert(label);
                        }
                    } else {
                        set.clear();
                        set.insert(label);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn submit_user_question_response(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let custom_note = self
            .overlay_ui
            .user_question_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let working_label: String = self.tr("正在执行", "Working").into();
        let Some(run) = self.active_runs.get_mut(session_id) else {
            return;
        };
        let Some(mut pending) = run.pending_question.take() else {
            return;
        };
        run.status_message = working_label;
        let mut answers: Vec<Vec<String>> = pending
            .selections
            .iter()
            .map(|set| {
                let mut items: Vec<String> = set.iter().cloned().collect();
                items.sort();
                items
            })
            .collect();
        if !custom_note.is_empty() {
            if let Some(last) = answers.last_mut() {
                last.push(custom_note);
            } else {
                answers.push(vec![custom_note]);
            }
        }
        if let Some(tx) = pending.responder.take() {
            let _ = tx.send(cnx_runtime::UserQuestionResponse {
                answers,
                cancelled: false,
            });
        }
        self.overlay_ui
            .user_question_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.sync_active_run_view();
        self.publish_remote_host_snapshot();
        cx.notify();
    }

    pub(crate) fn cancel_user_question(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let working_label: String = self.tr("正在执行", "Working").into();
        if let Some(run) = self.active_runs.get_mut(session_id) {
            if let Some(mut pending) = run.pending_question.take() {
                if let Some(tx) = pending.responder.take() {
                    let _ = tx.send(cnx_runtime::UserQuestionResponse {
                        answers: Vec::new(),
                        cancelled: true,
                    });
                }
            }
            run.status_message = working_label;
        }
        self.sync_active_run_view();
        self.publish_remote_host_snapshot();
        cx.notify();
    }
    pub(crate) fn stop_session_run(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let stopping_label: String = self.tr("正在停止", "Stopping").into();
        let reason: String = self
            .tr(
                "任务已停止；请检查已执行的工具结果。",
                "Stopped. Review any tool actions already performed.",
            )
            .into();
        if let Some(run) = self.active_runs.get_mut(session_id) {
            run.codex_interrupt
                .store(true, std::sync::atomic::Ordering::Release);
            if let Some(task) = run.abort_handle.take() {
                self.runtime.spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(280)).await;
                    task.abort();
                });
            }
            if let Some(mut pending) = run.pending_approval.take() {
                if let Some(tx) = pending.responder.take() {
                    let _ = tx.send(cnx_runtime::ToolApprovalDecision::Deny {
                        reason: Some("Stopped by user".into()),
                    });
                }
            }
            if let Some(mut pending_q) = run.pending_question.take() {
                if let Some(tx) = pending_q.responder.take() {
                    let _ = tx.send(cnx_runtime::UserQuestionResponse {
                        answers: Vec::new(),
                        cancelled: true,
                    });
                }
            }
            run.stopped = true;
            run.status_message = stopping_label;
        }
        if self.session.id == session_id {
            self.native_ui.active_automation_tool = None;
            self.close_floating_hud(cx);
            self.run_error = Some(reason.clone());
        }
        self.task_states
            .entry(session_id.to_string())
            .or_default()
            .interrupted(reason);
        self.sync_active_run_view();
        self.persist_active_session();
        self.sync_keep_awake_state();
        self.publish_remote_host_snapshot();
        cx.notify();
    }

    pub fn stop_workflow(&mut self, workflow_id: String, cx: &mut Context<Self>) {
        if self.workflow_controls.stop(&workflow_id) {
            cx.notify();
        }
    }
    pub fn retry_run(&mut self, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        if self.run_error.as_deref().is_some_and(|err| {
            crate::workbench::run_notice::parse_iteration_limit_error(err).is_some()
                || crate::workbench::run_notice::is_output_length_limit_error(err)
        }) {
            let cont = self
                .tr(
                    "请接着刚才已完成的操作进度继续执行并完成剩余任务，无需重复已经完成的步骤。",
                    "Continue from the current progress and finish the remaining work without repeating completed steps.",
                )
                .to_string();
            self.submit_prompt_with_attachments(cont, Vec::new(), Vec::new(), Vec::new(), cx);
            return;
        }
        if let Some(last) = self
            .session
            .messages
            .iter()
            .rposition(|m| m.role == cnx_runtime::Role::User)
        {
            let prompt = self.session.messages[last].content.clone();
            let skills = self.session.messages[last]
                .skills
                .clone()
                .unwrap_or_default();
            let files = self.session.messages[last]
                .files
                .clone()
                .unwrap_or_default();
            let images = self.session.messages[last]
                .images
                .clone()
                .unwrap_or_default();
            let has_reply_after_user = self.session.messages[last + 1..]
                .iter()
                .any(|m| m.role != cnx_runtime::Role::System);
            if !has_reply_after_user {
                self.session.messages.remove(last);
            }
            self.submit_prompt_with_attachments(prompt, skills, files, images, cx);
        }
    }
    pub fn set_policy_profile(
        &mut self,
        profile: cnx_runtime::PolicyProfile,
        cx: &mut Context<Self>,
    ) {
        self.preferences.policy_profile = profile;
        if self.session.policy_profile_override.is_some() {
            self.session.policy_profile_override = None;
        }
        if self.project_overrides.policy_profile.is_some() {
            self.project_overrides.policy_profile = None;
        }
        if profile == cnx_runtime::PolicyProfile::PiUnrestricted {
            self.plan_mode_sessions.remove(&self.session.id);
            if crate::execution::parse_session_sandbox_mode_override(
                self.session.sandbox_mode_override.as_deref(),
            ) == Some(cnx_runtime::SandboxMode::ReadOnly)
            {
                self.session.sandbox_mode_override = None;
            }
            if self.project_overrides.sandbox_mode == Some(cnx_runtime::SandboxMode::ReadOnly) {
                self.project_overrides.sandbox_mode = None;
            }
            if self.preferences.sandbox_mode == cnx_runtime::SandboxMode::ReadOnly {
                self.preferences.sandbox_mode = cnx_runtime::SandboxMode::FullAccess;
            }
        }
        self.persist_active_session();
        let label =
            crate::workbench::policy_mode_label(profile, self.language == Language::Chinese);
        self.status_message = if self.language == Language::Chinese {
            format!("执行策略已切换为：{label}")
        } else {
            format!("Execution policy set to: {label}")
        };
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{local_command, mask_api_key, Language};

    fn pending_bash_call(id: &str) -> cnx_runtime::Message {
        let mut message = cnx_runtime::Message::assistant("partial");
        message.tool_calls = Some(vec![cnx_runtime::ToolCall {
            id: id.into(),
            name: "bash".into(),
            arguments: serde_json::json!({}),
        }]);
        message
    }

    #[test]
    fn local_command_dispatch_preserves_existing_routes() {
        assert_eq!(local_command("$ git status").as_deref(), Some("git status"));
        assert_eq!(local_command("$ cargo test").as_deref(), Some("cargo test"));
        assert_eq!(
            local_command("$ cargo test -p cnx-runtime").as_deref(),
            Some("cargo test -p cnx-runtime")
        );
        assert_eq!(
            local_command("$ cargo clippy -p cnx-runtime").as_deref(),
            Some("cargo clippy -p cnx-runtime")
        );
        assert_eq!(
            local_command("$ cargo check -p cnx-desktop").as_deref(),
            Some("cargo check -p cnx-desktop")
        );
        assert_eq!(local_command("hello"), None);
    }

    #[test]
    fn interrupted_tools_are_reconciled_without_losing_completed_results() {
        use super::*;
        let mut assistant = Message::assistant("partial");
        assistant.tool_calls = Some(vec![
            cnx_runtime::ToolCall {
                id: "done".into(),
                name: "bash".into(),
                arguments: serde_json::json!({}),
            },
            cnx_runtime::ToolCall {
                id: "pending".into(),
                name: "bash".into(),
                arguments: serde_json::json!({}),
            },
        ]);
        let mut messages = vec![
            assistant,
            Message::tool_result("done", "bash", "actual output", false),
        ];
        reconcile_interrupted_tools(&mut messages);
        assert_eq!(messages.len(), 3);
        assert!(messages[1].tool_result.as_ref().unwrap().is_error);
        assert_eq!(messages[2].content, "actual output");
        reconcile_interrupted_tools(&mut messages);
        assert_eq!(messages.len(), 3);
    }

    #[test]
    fn recovery_reused_tool_ids_do_not_hide_another_messages_pending_call() {
        use super::*;
        for (messages, missing_index, completed_index) in [
            (
                vec![
                    pending_bash_call("reused"),
                    Message::tool_result("reused", "bash", "actual output", false),
                    pending_bash_call("reused"),
                ],
                3,
                1,
            ),
            (
                vec![
                    pending_bash_call("reused"),
                    pending_bash_call("reused"),
                    Message::tool_result("reused", "bash", "actual output", false),
                ],
                1,
                3,
            ),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("session.json");
            let mut session = cnx_runtime::Session::new("reused-id", "Recovery fixture");
            session.messages = messages;
            session.save_to_file(&path).unwrap();
            let mut restored = cnx_runtime::Session::load_from_file(&path).unwrap();

            reconcile_interrupted_tools(&mut restored.messages);
            assert_eq!(restored.messages.len(), 4);
            let missing = restored.messages[missing_index]
                .tool_result
                .as_ref()
                .unwrap();
            assert_eq!(missing.tool_call_id, "reused");
            assert!(missing.is_error);
            assert!(missing.output.contains("outcome unknown"));
            let completed = &restored.messages[completed_index];
            assert_eq!(completed.content, "actual output");
            assert!(!completed.tool_result.as_ref().unwrap().is_error);

            let recovered = serde_json::to_value(&restored.messages).unwrap();
            reconcile_interrupted_tools(&mut restored.messages);
            assert_eq!(serde_json::to_value(&restored.messages).unwrap(), recovered);
        }
    }

    #[test]
    fn recovery_tool_results_do_not_cross_user_or_assistant_boundaries() {
        use super::*;
        for boundary in [
            Message::user("next turn"),
            Message::assistant("next response"),
            Message::system("new context"),
        ] {
            let mut messages = vec![
                pending_bash_call("reused"),
                boundary,
                Message::tool_result("reused", "bash", "later output", false),
            ];
            reconcile_interrupted_tools(&mut messages);
            assert_eq!(messages.len(), 4);
            assert!(messages[1].tool_result.as_ref().unwrap().is_error);
            assert_eq!(messages[3].content, "later output");
        }
    }

    #[test]
    fn recovery_preserves_out_of_order_results_and_missing_call_order() {
        use super::*;
        let mut assistant = pending_bash_call("a");
        assistant.tool_calls = Some(
            ["a", "b", "c", "d"]
                .into_iter()
                .map(|id| cnx_runtime::ToolCall {
                    id: id.into(),
                    name: "bash".into(),
                    arguments: serde_json::json!({}),
                })
                .collect(),
        );
        let mut messages = vec![
            assistant,
            Message::tool_result("b", "bash", "output b", false),
            Message::tool_result("a", "bash", "output a", false),
        ];
        reconcile_interrupted_tools(&mut messages);
        let results: Vec<_> = messages
            .iter()
            .filter_map(|message| message.tool_result.as_ref())
            .map(|result| (result.tool_call_id.as_str(), result.is_error))
            .collect();
        assert_eq!(
            results,
            [("c", true), ("d", true), ("b", false), ("a", false)]
        );
        assert_eq!(messages[3].content, "output b");
        assert_eq!(messages[4].content, "output a");
    }

    #[test]
    fn recovery_preserves_empty_history_and_unpaired_tool_records() {
        use super::*;
        let mut empty = Vec::new();
        reconcile_interrupted_tools(&mut empty);
        assert!(empty.is_empty());

        let orphan = Message::tool_result("reused", "bash", "earlier output", false);
        let mut incomplete = Message::tool_result("incomplete", "bash", "partial output", false);
        incomplete.tool_result = None;
        let expected_orphan = serde_json::to_value(&orphan).unwrap();
        let expected_incomplete = serde_json::to_value(&incomplete).unwrap();
        let mut messages = vec![
            orphan,
            Message::system("restored context"),
            pending_bash_call("reused"),
            incomplete,
        ];
        reconcile_interrupted_tools(&mut messages);
        assert_eq!(messages.len(), 5);
        assert_eq!(serde_json::to_value(&messages[0]).unwrap(), expected_orphan);
        assert!(messages[3].tool_result.as_ref().unwrap().is_error);
        assert_eq!(
            serde_json::to_value(&messages[4]).unwrap(),
            expected_incomplete
        );
        let recovered = serde_json::to_value(&messages).unwrap();
        reconcile_interrupted_tools(&mut messages);
        assert_eq!(serde_json::to_value(&messages).unwrap(), recovered);
    }

    #[test]
    fn masks_long_short_and_unicode_credentials() {
        for key in [
            "dummy-test-credential",
            "短密钥",
            "12345678",
            "测试用的长字符串凭证",
        ] {
            let masked = mask_api_key(key, Language::English);
            assert!(!masked.contains(key));
            assert!(masked.contains("••••"));
        }
        assert_eq!(mask_api_key("", Language::English), "Not configured");
    }

    #[test]
    fn artifact_creation_never_overwrites_existing_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("widget.html");
        super::write_artifact_file(&path, "original").unwrap();
        assert!(super::write_artifact_file(&path, "replacement").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn artifact_creation_rejects_existing_symlinks() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("original.html");
        let link = directory.path().join("widget.html");
        std::fs::write(&destination, "original").unwrap();
        std::os::unix::fs::symlink(&destination, &link).unwrap();
        assert!(super::write_artifact_file(&link, "replacement").is_err());
        assert_eq!(std::fs::read_to_string(destination).unwrap(), "original");
    }

    #[test]
    fn effective_sandbox_mode_aligns_yolo_plan_and_project_overrides() {
        use cnx_runtime::{PolicyProfile, SandboxMode};

        // eliminating false sandbox degradation banners when running unrestricted.
        assert_eq!(
            super::resolve_effective_sandbox_mode(
                false,
                None,
                None,
                SandboxMode::WorkspaceWrite,
                PolicyProfile::PiUnrestricted,
            ),
            SandboxMode::FullAccess
        );
        // YOLO overrides the global persisted sandbox mode (including ReadOnly).
        assert_eq!(
            super::resolve_effective_sandbox_mode(
                false,
                None,
                None,
                SandboxMode::ReadOnly,
                PolicyProfile::PiUnrestricted,
            ),
            SandboxMode::FullAccess
        );
        assert_eq!(
            super::resolve_effective_sandbox_mode(
                false,
                None,
                Some(SandboxMode::WorkspaceWrite),
                SandboxMode::WorkspaceWrite,
                PolicyProfile::PiUnrestricted,
            ),
            SandboxMode::WorkspaceWrite
        );
        // Plan mode always forces ReadOnly.
        assert_eq!(
            super::resolve_effective_sandbox_mode(
                true,
                Some(SandboxMode::FullAccess),
                Some(SandboxMode::FullAccess),
                SandboxMode::FullAccess,
                PolicyProfile::PiUnrestricted,
            ),
            SandboxMode::ReadOnly
        );
    }

    #[test]
    fn effective_policy_profile_respects_project_override_and_cross_engine_sessions() {
        use cnx_runtime::{EngineKind, PolicyProfile};

        assert_eq!(
            super::resolve_effective_policy_profile(
                None,
                Some(PolicyProfile::PiUnrestricted),
                PolicyProfile::CodexStrict,
                EngineKind::CodexCompatible,
                Some(EngineKind::CodexCompatible),
            ),
            PolicyProfile::PiUnrestricted
        );
        assert_eq!(
            super::resolve_effective_policy_profile(
                None,
                None,
                PolicyProfile::PiUnrestricted,
                EngineKind::PiNative,
                Some(EngineKind::PiNative),
            ),
            PolicyProfile::PiUnrestricted
        );
        assert_eq!(
            super::resolve_effective_policy_profile(
                None,
                None,
                PolicyProfile::CodexStrict,
                EngineKind::CodexCompatible,
                Some(EngineKind::PiNative),
            ),
            PolicyProfile::PiBalanced
        );
        assert_eq!(
            super::resolve_effective_policy_profile(
                None,
                None,
                PolicyProfile::PiUnrestricted,
                EngineKind::PiNative,
                Some(EngineKind::CodexCompatible),
            ),
            PolicyProfile::CodexStrict
        );
    }
}
