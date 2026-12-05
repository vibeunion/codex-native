use super::*;
use anyhow::{bail, Context as _, Result};
use gpui_kit::component::notification::Notification;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) struct PendingApproval {
    pub call: pi_agent_core::ToolCall,
    pub reason: String,
    pub approval_key: String,
    pub responder: Option<tokio::sync::oneshot::Sender<pi_agent_core::ToolApprovalDecision>>,
}

pub(crate) struct ActiveRun {
    pub generation: u64,
    pub abort_handle: Option<tokio::task::AbortHandle>,
    pub stopped: bool,
    pub status_message: String,
    pub workflow_controls: pi_agent_core::workflow_control::WorkflowControls,
    pub pending_approval: Option<PendingApproval>,
}

struct HtmlPreviewNotice;

fn launch_in_default_browser(target: &OsStr) -> Result<()> {
    #[cfg(target_os = "macos")]
    const OPENER: &str = "open";
    #[cfg(target_os = "windows")]
    const OPENER: &str = "explorer.exe";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    const OPENER: &str = "xdg-open";
    std::process::Command::new(OPENER)
        .arg(target)
        .spawn()
        .context("无法启动默认浏览器")?;
    Ok(())
}

fn external_http_url(url: &str) -> Result<reqwest::Url> {
    let parsed = reqwest::Url::parse(url).context("链接格式无效")?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        bail!("只允许打开不含凭据的 HTTP(S) 链接");
    }
    Ok(parsed)
}

pub fn open_external_url(url: &str) -> Result<()> {
    let parsed = external_http_url(url)?;
    launch_in_default_browser(OsStr::new(parsed.as_str()))
}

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
    let file_path =
        std::env::temp_dir().join(format!("app_web_{}.html", crate::desktop_state::new_id()));
    write_artifact_file(&file_path, &themed_html)?;
    if let Err(error) = launch_in_default_browser(file_path.as_os_str()) {
        let _ = std::fs::remove_file(&file_path);
        return Err(error);
    }
    Ok(file_path)
}

fn local_command(prompt: &str) -> Option<String> {
    let trimmed = prompt.trim();
    if let Some(command) = trimmed.strip_prefix('$') {
        return Some(command.trim().to_string());
    }
    if ["cargo ", "git ", "cat ", "ls "]
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
    {
        return Some(trimmed.to_string());
    }
    match trimmed.to_lowercase().as_str() {
        "test" | "测试" => Some("cargo test -p pi-agent-core".into()),
        "lint" | "clippy" => Some("cargo clippy -p pi-agent-core".into()),
        "build" => Some("cargo check -p pi-desktop".into()),
        _ => None,
    }
}

pub fn reconcile_interrupted_tools(messages: &mut Vec<Message>) {
    let mut remaining = std::mem::take(messages).into_iter().peekable();
    messages.reserve(remaining.len());
    while let Some(message) = remaining.next() {
        // Provider IDs can be reused by later assistant messages.
        let mut following_results = Vec::new();
        while remaining
            .peek()
            .is_some_and(|next| next.role == pi_agent_core::Role::Tool)
        {
            following_results.push(remaining.next().expect("peeked tool result"));
        }
        let interrupted = interrupted_tool_results(&message, &following_results);
        messages.push(message);
        messages.extend(interrupted);
        messages.extend(following_results);
    }
}

fn interrupted_tool_results(message: &Message, following_results: &[Message]) -> Vec<Message> {
    let completed: std::collections::HashSet<&str> = following_results
        .iter()
        .filter_map(|message| message.tool_result.as_ref())
        .map(|result| result.tool_call_id.as_str())
        .collect();
    message
        .tool_calls
        .iter()
        .flatten()
        .filter(|call| !completed.contains(call.id.as_str()))
        .map(|call| {
            Message::tool_result(
                call.id.clone(),
                call.name.clone(),
                "Execution interrupted; outcome unknown. Check workspace before retrying.",
                true,
            )
        })
        .collect()
}
impl PiDesktopApp {
    pub fn open_html_preview(&self, content: &str, window: &mut Window, cx: &mut Context<Self>) {
        let is_dark = self.theme_preference == ThemePreference::Dark;
        let colors = if is_dark {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        match open_html_artifact(content, is_dark, &colors) {
            Ok(_) => window.remove_notification::<HtmlPreviewNotice>(cx),
            Err(error) => window.push_notification(
                Notification::error(format!(
                    "{}: {error}",
                    self.tr("产物打开失败", "Could not open artifact")
                ))
                .id::<HtmlPreviewNotice>()
                .autohide(false),
                cx,
            ),
        }
    }

    pub fn handle_generative_ui_action(
        &mut self,
        action: &crate::generative_ui::UiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 1. If copy_text is present, copy directly to system clipboard
        if let Some(text) = &action.copy_text {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
            self.status_message = format!("已复制【{}】到剪贴板", action.label);
            cx.notify();
            return;
        }

        // 2. If url is present, open in default browser
        if let Some(url) = &action.url {
            if let Err(error) = open_external_url(url) {
                self.run_error = Some(error.to_string());
                self.status_message = self.tr("链接打开失败", "Could not open link").into();
                cx.notify();
            }
            return;
        }

        // 3. Artifact sidebar or web window actions
        if let Some(payload) = &action.payload {
            if let Some(act) = payload.get("action").and_then(|v| v.as_str()) {
                if act == "open_sidebar" {
                    let id = payload
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&action.id);
                    let title = payload
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&action.label);
                    let kind = payload
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("code");
                    let content = payload
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    self.artifact_pane = Some(crate::ArtifactPaneState {
                        id: id.to_string(),
                        title: title.to_string(),
                        kind: kind.to_string(),
                        content: content.to_string(),
                    });
                    self.artifact_visible = true;
                    self.status_message = format!("已在侧边栏打开产物【{}】", title);
                    cx.notify();
                    return;
                } else if act == "open_web_window" {
                    let content = payload
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    self.open_html_preview(content, window, cx);
                    return;
                }
            }
        }

        // 3. Prompt dispatch to Agent
        let prompt = if let Some(p) = &action.prompt {
            p.clone()
        } else if let Some(payload) = &action.payload {
            format!("已执行操作【{}】(参数: {})", action.label, payload)
        } else {
            format!("已执行操作【{}】(ID: {})", action.label, action.id)
        };

        self.input_state.update(cx, |input, cx| {
            input.set_value(prompt, window, cx);
        });
        self.trigger_send(window, cx);
    }

    pub fn compact_active_session(&mut self, instructions: Option<String>, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let report = pi_agent_core::compact::compact_conversation(
            &mut self.session.messages,
            &pi_agent_core::compact::ManualCompactOptions {
                instructions,
                ..Default::default()
            },
        );
        self.tokens_used = report.post_tokens;
        self.status_message = if report.compacted_turns == 0 && report.cleared_tool_results == 0 {
            self.tr(
                "上下文已足够精简，无需压缩。",
                "Context is already compact; no changes made.",
            )
            .into()
        } else if self.language == Language::Chinese {
            format!(
                "已压缩上下文：{} → {} tokens（折叠 {} 轮，清理 {} 条工具输出）",
                report.pre_tokens,
                report.post_tokens,
                report.compacted_turns,
                report.cleared_tool_results
            )
        } else {
            format!(
                "Compacted context: {} → {} tokens ({} turns folded, {} tool outputs cleared)",
                report.pre_tokens,
                report.post_tokens,
                report.compacted_turns,
                report.cleared_tool_results
            )
        };
        self.capture_task_state();
        self.persist_active_session();
        cx.notify();
    }

    pub fn trigger_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.input_state.read(cx).value().to_string();
        if prompt.trim().is_empty() {
            return;
        }
        self.input_state
            .update(cx, |input, cx| input.clean(window, cx));
        self.drafts.remove(&self.session.id);

        if let Some(cmd) = crate::workbench::parse_slash_command(&prompt) {
            match cmd {
                crate::workbench::SlashCommand::Compact => {
                    self.compact_active_session(None, cx);
                    return;
                }
                crate::workbench::SlashCommand::CompactWithInstructions { instructions } => {
                    self.compact_active_session(Some(instructions), cx);
                    return;
                }
                crate::workbench::SlashCommand::Help { topic } => {
                    let help_text = crate::workbench::format_slash_help(
                        topic.as_deref(),
                        self.language == Language::Chinese,
                    );
                    self.session.messages.push(Message::assistant(help_text));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::NewSession => {
                    self.new_conversation(window, cx);
                    return;
                }
                crate::workbench::SlashCommand::ForkSession => {
                    self.fork_active_conversation(window, cx);
                    return;
                }
                crate::workbench::SlashCommand::SwitchMode { mode } => {
                    match mode.as_deref().map(|s| s.to_ascii_lowercase()).as_deref() {
                        None => {
                            let label = crate::workbench::policy_mode_label(
                                self.preferences.policy_profile,
                                self.language == Language::Chinese,
                            );
                            self.status_message = if self.language == Language::Chinese {
                                format!("当前策略：{label}（可选 strict / balanced / yolo）")
                            } else {
                                format!(
                                    "Current policy: {label} (options: strict / balanced / yolo)"
                                )
                            };
                        }
                        Some("strict" | "codex" | "confirm") => {
                            self.set_policy_profile(pi_agent_core::PolicyProfile::CodexStrict, cx);
                        }
                        Some("balanced" | "edit" | "auto") => {
                            self.set_policy_profile(pi_agent_core::PolicyProfile::PiBalanced, cx);
                        }
                        Some("yolo" | "unrestricted") => {
                            self.set_policy_profile(
                                pi_agent_core::PolicyProfile::PiUnrestricted,
                                cx,
                            );
                        }
                        Some(other) => {
                            self.run_error = Some(if self.language == Language::Chinese {
                                format!("未知策略 `{other}`，可选 strict / balanced / yolo")
                            } else {
                                format!("Unknown mode `{other}`; choose strict, balanced, or yolo")
                            });
                        }
                    }
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::SwitchModel { model } => {
                    match model.as_deref().map(str::trim) {
                        None | Some("") | Some("list") => {
                            let list = MODELS
                                .iter()
                                .map(|(name, id)| format!("- `{id}` ({name})"))
                                .collect::<Vec<_>>()
                                .join("\n");
                            let msg = if self.language == Language::Chinese {
                                format!(
                                    "当前模型：`{}`\n\n内置模型：\n{list}",
                                    self.model_identifier
                                )
                            } else {
                                format!(
                                    "Current model: `{}`\n\nBuilt-in models:\n{list}",
                                    self.model_identifier
                                )
                            };
                            self.session.messages.push(Message::assistant(msg));
                            self.persist_active_session();
                        }
                        Some(query) => {
                            let q_lower = query.to_ascii_lowercase();
                            let matched_id = MODELS
                                .iter()
                                .find(|(_, id)| id.eq_ignore_ascii_case(query))
                                .or_else(|| {
                                    MODELS.iter().find(|(name, id)| {
                                        name.to_ascii_lowercase().contains(&q_lower)
                                            || id.to_ascii_lowercase().contains(&q_lower)
                                    })
                                })
                                .map(|(_, id)| (*id).to_string())
                                .unwrap_or_else(|| query.to_string());
                            self.model_identifier = matched_id.clone();
                            self.preferences.model = matched_id.clone();
                            self.settings_saved = false;
                            self.settings_model_input.update(cx, |input, cx| {
                                input.set_value(matched_id.clone(), window, cx);
                            });
                            self.persist_active_session();
                            self.status_message = if self.language == Language::Chinese {
                                format!("已切换模型：{matched_id}")
                            } else {
                                format!("Switched model: {matched_id}")
                            };
                        }
                    }
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ToggleReview => {
                    self.toggle_review(window, cx);
                    return;
                }
                crate::workbench::SlashCommand::OpenSettings { section } => {
                    self.show_settings = true;
                    if let Some(key) = section {
                        self.settings_section = settings::section_from_key(Some(&key));
                    }
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::InitWorkspace { notes } => {
                    let init_prompt = match notes {
                        Some(extra) => format!(
                            "Inspect this workspace repository and create or update the root AGENTS.md file (edit existing AGENTS.md carefully rather than blindly overwriting). Additional guidance: {extra}"
                        ),
                        None => "Inspect this workspace repository and create or update the root AGENTS.md file (edit existing AGENTS.md carefully rather than blindly overwriting) documenting key commands, architecture, and verification rules.".into(),
                    };
                    self.submit_prompt(init_prompt, cx);
                    return;
                }
                crate::workbench::SlashCommand::RewindLatest => {
                    let turn_id = self.task_states.get(&self.session.id).and_then(|state| {
                        self.session
                            .messages
                            .iter()
                            .rev()
                            .filter(|m| m.role == pi_agent_core::Role::User)
                            .find(|m| state.can_rewind_turn(&m.id))
                            .map(|m| m.id.clone())
                    });
                    if let Some(id) = turn_id {
                        self.rewind_turn_files(&id, cx);
                    } else {
                        self.run_error = Some(
                            self.tr(
                                "当前会话没有可撤销的文件变更快照。",
                                "No rewindable file snapshot found in this conversation.",
                            )
                            .into(),
                        );
                        cx.notify();
                    }
                    return;
                }
                crate::workbench::SlashCommand::SendGoal { objective } => {
                    self.task_states
                        .entry(self.session.id.clone())
                        .or_default()
                        .set_goal(objective.clone());
                    let skills = self
                        .draft_skills
                        .remove(&self.session.id)
                        .unwrap_or_default();
                    let files = self
                        .draft_files
                        .remove(&self.session.id)
                        .unwrap_or_default();
                    self.submit_prompt_with_context(objective, skills, files, cx);
                    return;
                }
                crate::workbench::SlashCommand::ResumeGoal => {
                    let objective = self.task_states.get_mut(&self.session.id).and_then(|s| {
                        if s.resume_goal() {
                            s.goal.as_ref().map(|g| g.objective.clone())
                        } else {
                            None
                        }
                    });
                    if let Some(obj) = objective {
                        self.submit_prompt(obj, cx);
                    } else {
                        self.run_error = Some(
                            self.tr(
                                "当前没有可恢复的目标，请先使用 /goal 设定目标。",
                                "No goal to resume. Set a goal first using /goal.",
                            )
                            .into(),
                        );
                        cx.notify();
                    }
                    return;
                }
                crate::workbench::SlashCommand::ClearGoal => {
                    self.task_states
                        .entry(self.session.id.clone())
                        .or_default()
                        .clear_goal();
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::EmptyGoal => {
                    self.run_error = Some(
                        self.tr(
                            "请输入目标内容，例如: /goal 实现用户登录",
                            "Please provide a goal objective, e.g.: /goal implement user login",
                        )
                        .into(),
                    );
                    cx.notify();
                    return;
                }
            }
        }

        if self.is_session_executing(&self.session.id) {
            self.task_states
                .entry(self.session.id.clone())
                .or_default()
                .enqueue(prompt);
            self.persist_active_session();
            cx.notify();
            return;
        }
        let skills = self
            .draft_skills
            .remove(&self.session.id)
            .unwrap_or_default();
        let files = self
            .draft_files
            .remove(&self.session.id)
            .unwrap_or_default();
        self.submit_prompt_with_context(prompt, skills, files, cx);
    }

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

    fn session_ref(&self, session_id: &str) -> Option<&Session> {
        if self.session.id == session_id {
            Some(&self.session)
        } else {
            self.session_history.get(session_id)
        }
    }

    fn session_mut(&mut self, session_id: &str) -> Option<&mut Session> {
        if self.session.id == session_id {
            Some(&mut self.session)
        } else {
            self.session_history.get_mut(session_id)
        }
    }

    pub fn submit_prompt(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.submit_prompt_with_context(prompt, Vec::new(), Vec::new(), cx);
    }
    pub fn submit_prompt_with_skills(
        &mut self,
        prompt: String,
        skills: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.submit_prompt_with_context(prompt, skills, Vec::new(), cx);
    }
    pub fn submit_prompt_with_context(
        &mut self,
        prompt: String,
        skills: Vec<String>,
        files: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let session_id = self.session.id.clone();
        self.submit_prompt_for_session(session_id, prompt, skills, files, cx);
    }

    pub(crate) fn submit_prompt_for_session(
        &mut self,
        session_id: String,
        prompt: String,
        skills: Vec<String>,
        files: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if self.is_session_executing(&session_id) || prompt.trim().is_empty() {
            return;
        }
        let Some(existing_session) = self.session_ref(&session_id).cloned() else {
            return;
        };
        let is_active = self.session.id == session_id;
        if is_active {
            self.run_error = None;
            self.run_stopped = false;
        }
        self.task_states
            .entry(session_id.clone())
            .or_default()
            .begin();
        if let Some(goal) = self
            .task_states
            .get_mut(&session_id)
            .and_then(|s| s.goal.as_mut())
        {
            goal.status = "running".into();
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
                workflow_controls: Default::default(),
                pending_approval: None,
            },
        );
        self.unread_completed_sessions.remove(&session_id);

        let needs_title = !existing_session
            .messages
            .iter()
            .any(|m| m.role == pi_agent_core::Role::User);
        let new_title: Option<String> =
            needs_title.then(|| prompt.trim().chars().take(48).collect());
        if let Some(title) = &new_title {
            if let Some(entry) = self
                .conversations
                .iter_mut()
                .find(|entry| entry.id == session_id)
            {
                entry.title = title.clone();
            }
        }
        if let Some(target) = self.session_mut(&session_id) {
            if let Some(title) = new_title {
                target.title = title;
            }
            target
                .messages
                .push(Message::user_with_context(prompt.trim(), skills, files));
            target.updated_at = desktop_state::now() as i64 * 1000;
        }
        if is_active {
            self.show_settings = false;
            self.selected_nav = "chat";
        }
        self.sync_active_run_view();
        self.persist_active_session();
        if !self.storage_error.is_empty() {
            self.fail_unsaved_run_for_session(&session_id, cx);
            return;
        }
        if is_active {
            self.scroll_pinned = true;
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
        if let Some(command) = local_command(&prompt) {
            self.start_local_command_for_session(session_id, generation, command, cx);
        } else if !self.api_key.trim().is_empty() {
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
    }
    fn fail_unsaved_run_for_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let err = self.storage_error.clone();
        self.task_states
            .entry(session_id.to_string())
            .or_default()
            .error = Some(err.clone());
        if self.session.id == session_id {
            self.run_error = Some(err);
        }
        self.finish_run_for_session(session_id, cx);
    }

    fn start_local_command_for_session(
        &mut self,
        session_id: String,
        generation: u64,
        command: String,
        cx: &mut Context<Self>,
    ) {
        let agent = self.agent.clone();
        let id = desktop_state::new_id();
        let mut call = Message::assistant("");
        call.tool_calls = Some(vec![pi_agent_core::ToolCall {
            id: id.clone(),
            name: "bash".into(),
            arguments: serde_json::json!({"command":command}),
        }]);
        if let Some(target) = self.session_mut(&session_id) {
            target.messages.push(call);
        }
        self.persist_active_session();
        if !self.storage_error.is_empty() {
            let err_msg = self
                .tr(
                    "历史记录无法保存，命令未启动。",
                    "History could not be saved. The command was not started.",
                )
                .to_string();
            if let Some(target) = self.session_mut(&session_id) {
                target
                    .messages
                    .push(Message::tool_result(id, "bash", err_msg, true));
            }
            self.fail_unsaved_run_for_session(&session_id, cx);
            return;
        }
        let worker = self.runtime.spawn(async move {
            let start = std::time::Instant::now();
            let result = match agent.tools.get("bash") {
                Some(tool) => tool.execute(serde_json::json!({"command":command})).await,
                None => Err(anyhow::anyhow!("bash is unavailable")),
            };
            (result, start.elapsed())
        });
        if let Some(run) = self.active_runs.get_mut(&session_id) {
            if run.generation == generation {
                run.abort_handle = Some(worker.abort_handle());
            }
        }
        cx.spawn(async move |this, cx| {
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
                let (output, is_error) = match outcome {
                    Ok((Ok(output), elapsed)) => {
                        (format!("{output}\n\n{:.2}s", elapsed.as_secs_f32()), false)
                    }
                    Ok((Err(error), _)) => (error.to_string(), true),
                    Err(error) => (error.to_string(), true),
                };
                if is_error && !run_stopped {
                    this.task_states
                        .entry(session_id.clone())
                        .or_default()
                        .error = Some(output.clone());
                    if this.session.id == session_id {
                        this.run_error = Some(output.clone());
                    }
                }
                if let Some(target) = this.session_mut(&session_id) {
                    target.messages.push(Message::tool_result(
                        id.clone(),
                        "bash",
                        output,
                        is_error,
                    ));
                }
                if is_error {
                    this.expanded_tools.insert(id);
                }
                this.finish_run_for_session(&session_id, cx);
            });
        })
        .detach();
    }
    fn start_agent_turn_for_session(
        &mut self,
        session_id: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let mut messages = self
            .session_ref(&session_id)
            .map(|s| s.messages.clone())
            .unwrap_or_default();
        let (tx, mut rx) = tokio::sync::mpsc::channel(100);
        let (checkpoint_tx, mut checkpoints) = tokio::sync::mpsc::channel(1);
        let (approval_tx, mut approvals) = tokio::sync::mpsc::channel(1);
        let model = ModelConfig {
            provider: "openai-compatible".into(),
            model: self.model_identifier.clone(),
            api_base: Some(self.api_base.clone()),
            api_key: Some(self.api_key.clone()),
            temperature: 0.2,
            max_tokens: Some(8192),
        };
        let profile = self.preferences.policy_profile;
        let mut agent = PiAgent::with_profile(self.workspace_dir.clone(), model, profile);
        agent.tool_checkpoints = Some(checkpoint_tx);
        agent.tool_approvals = Some(approval_tx);
        agent.desktop_control_enabled = self.preferences.desktop_control_enabled;
        self.mcp_manager.register_tools_into(&mut agent.tools);
        agent.preapproved_keys = self
            .session_always_approved_tools
            .get(&session_id)
            .cloned()
            .unwrap_or_default();
        if let Some(run) = self.active_runs.get_mut(&session_id) {
            if run.generation == generation {
                run.workflow_controls = agent.workflow_controls.clone();
            }
        }
        self.sync_active_run_view();
        let worker = self.runtime.spawn(async move {
            let outcome = agent.run_turn(&mut messages, tx).await;
            (outcome, messages)
        });
        if let Some(run) = self.active_runs.get_mut(&session_id) {
            if run.generation == generation {
                run.abort_handle = Some(worker.abort_handle());
            }
        }
        cx.spawn(async move |this, cx| {
            loop {
                tokio::select! {
                    Some(event) = rx.recv() => {
                        if this.update(cx, |this, cx| {
                            if this.active_runs.get(&session_id).is_some_and(|r| r.generation == generation) {
                                this.apply_agent_event_for_session(&session_id, event, cx);
                            }
                        }).is_err() {
                            worker.abort();
                            break;
                        }
                    }
                    Some(checkpoint) = checkpoints.recv() => {
                        // The start event precedes this request; drain it and earlier results
                        // so the saved history preserves their execution order.
                        let mut pending_events = Vec::new();
                        while let Ok(event) = rx.try_recv() {
                            pending_events.push(event);
                        }
                        let saved = this.update(cx, |this, cx| {
                            let Some(stopped) = this
                                .active_runs
                                .get(&session_id)
                                .filter(|r| r.generation == generation)
                                .map(|r| r.stopped)
                            else {
                                anyhow::bail!("Run is no longer active");
                            };
                            for event in pending_events {
                                this.apply_agent_event_for_session(&session_id, event, cx);
                            }
                            if stopped {
                                anyhow::bail!("Run was stopped");
                            }
                            this.capture_tool_baseline_for_session(&session_id, &checkpoint.call);
                            this.persist_active_session();
                            if !this.storage_error.is_empty() {
                                anyhow::bail!("{}", this.storage_error);
                            }
                            Ok(())
                        }).unwrap_or_else(Err);
                        let _ = checkpoint.acknowledgement.send(saved);
                    }
                    Some(request) = approvals.recv() => {
                        let mut pending_events = Vec::new();
                        while let Ok(event) = rx.try_recv() {
                            pending_events.push(event);
                        }
                        let waiting_label: String = this.update(cx, |this, _| {
                            this.tr("等待审批", "Awaiting approval").to_string()
                        }).unwrap_or_else(|_| "Awaiting approval".to_string());
                        let mut decision_opt = Some(request.decision);
                        let call = request.call;
                        let reason = request.reason;
                        let approval_key = request.approval_key;
                        let accepted = this.update(cx, |this, cx| {
                            let is_current = this
                                .active_runs
                                .get(&session_id)
                                .is_some_and(|r| r.generation == generation && !r.stopped);
                            if !is_current {
                                return false;
                            }
                            for event in pending_events {
                                this.apply_agent_event_for_session(&session_id, event, cx);
                            }
                            if let Some(run) = this.active_runs.get_mut(&session_id) {
                                if run.generation == generation && !run.stopped {
                                    run.status_message = waiting_label;
                                    run.pending_approval = Some(PendingApproval {
                                        call: call.clone(),
                                        reason: reason.clone(),
                                        approval_key: approval_key.clone(),
                                        responder: decision_opt.take(),
                                    });
                                    this.sync_active_run_view();
                                    cx.notify();
                                    return true;
                                }
                            }
                            false
                        }).unwrap_or(false);
                        if !accepted {
                            if let Some(decision_tx) = decision_opt.take() {
                                let _ = decision_tx.send(pi_agent_core::ToolApprovalDecision::Deny {
                                    reason: Some("Run is no longer active".into()),
                                });
                            }
                        }
                    }
                    else => break,
                }
            }
            drop(approvals);
            drop(checkpoints);
            drop(rx);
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
                    Ok((Ok(()), messages)) => {
                        let filtered: Vec<Message> = messages
                            .into_iter()
                            .filter(|m| m.role != pi_agent_core::Role::System)
                            .collect();
                        if let Some(target) = this.session_mut(&session_id) {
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
    fn apply_agent_event_for_session(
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
                            && message.role == pi_agent_core::Role::User
                    })
                }) {
                    self.task_states
                        .entry(session_id.to_string())
                        .or_default()
                        .update_workflow(snapshot);
                }
            }
            AgentEvent::TextDelta(text) => {
                if let Some(target) = self.session_mut(session_id) {
                    if target.messages.last().is_none_or(|m| {
                        m.role != pi_agent_core::Role::Assistant || m.tool_calls.is_some()
                    }) {
                        target.messages.push(Message::assistant(""));
                    }
                    target.messages.last_mut().unwrap().content.push_str(&text);
                }
            }
            AgentEvent::Thought(text) => {
                if let Some(target) = self.session_mut(session_id) {
                    if target.messages.last().is_none_or(|m| {
                        m.role != pi_agent_core::Role::Assistant || m.tool_calls.is_some()
                    }) {
                        target.messages.push(Message::assistant(""));
                    }
                    target
                        .messages
                        .last_mut()
                        .unwrap()
                        .reasoning
                        .get_or_insert_default()
                        .push_str(&text);
                }
            }
            AgentEvent::ToolCallStarted {
                id,
                name,
                arguments,
            } => {
                let status = format!("{}: {name}", self.tr("运行工具", "Running tool"));
                if let Some(run) = self.active_runs.get_mut(session_id) {
                    run.status_message = status.clone();
                }
                if self.session.id == session_id {
                    self.status_message = status;
                    self.active_automation_tool = crate::automation_ui::extract_automation_action(
                        &name, &arguments,
                    )
                    .map(|action| crate::automation_ui::ActiveAutomationTool {
                        tool_name: name.clone(),
                        action,
                        started_at: std::time::Instant::now(),
                    });
                    self.sync_floating_hud(cx);
                    if name == "desktop"
                        && arguments.get("action").and_then(|v| v.as_str()) == Some("click")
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
                message.tool_calls = Some(vec![pi_agent_core::ToolCall {
                    id,
                    name,
                    arguments,
                }]);
                if let Some(target) = self.session_mut(session_id) {
                    target.messages.push(message);
                }
            }
            AgentEvent::ToolCallFinished {
                id,
                name,
                output,
                is_error,
                images,
            } => {
                if self.session.id == session_id
                    && self
                        .active_automation_tool
                        .as_ref()
                        .is_some_and(|active| active.tool_name == name)
                {
                    self.active_automation_tool = None;
                    self.close_floating_hud(cx);
                }
                if is_error {
                    self.expanded_tools.insert(id.clone());
                    if name == "desktop" {
                        self.permissions_report =
                            pi_agent_core::tools::desktop::check_permissions();
                    }
                } else {
                    self.record_tool_diff_for_session(session_id, &id, &name);
                }
                if let Some(target) = self.session_mut(session_id) {
                    target.messages.push(Message::tool_result_with_images(
                        id, name, output, images, is_error,
                    ));
                }
            }
            AgentEvent::Completed { total_tokens } => {
                if let Some(tokens) = total_tokens {
                    self.task_states
                        .entry(session_id.to_string())
                        .or_default()
                        .tokens = tokens as usize;
                    if self.session.id == session_id {
                        self.tokens_used = tokens as usize;
                    }
                }
            }
            AgentEvent::Error(error) => {
                let stopped = self.active_runs.get(session_id).is_some_and(|r| r.stopped);
                if !stopped {
                    self.task_states
                        .entry(session_id.to_string())
                        .or_default()
                        .error = Some(error.clone());
                    if self.session.id == session_id {
                        self.run_error = Some(error);
                    }
                }
            }
        }
        if self.session.id == session_id && self.scroll_pinned {
            self.scroll.scroll_to_bottom();
        }
        self.schedule_save(cx);
        cx.notify();
    }
    fn finish_run_for_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let finished_run = self.active_runs.remove(session_id);
        let was_stopped = finished_run.as_ref().is_some_and(|r| r.stopped);
        if self.session.id == session_id {
            self.active_automation_tool = None;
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
        let status_text: String = if was_stopped {
            self.tr("已停止", "Stopped").into()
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
            self.tr("已完成", "Completed").into()
        };

        if let Some(state) = self.task_states.get_mut(session_id) {
            if let Some(goal) = &mut state.goal {
                if was_stopped {
                    goal.status = "paused".into();
                } else if state.error.is_some() {
                    goal.status = "failed".into();
                } else {
                    goal.iteration += 1;
                    goal.status = "completed".into();
                }
            }
        }

        if self.session.id == session_id {
            self.status_message = status_text;
            self.run_error = self
                .task_states
                .get(session_id)
                .and_then(|s| s.error.clone());
        } else {
            self.unread_completed_sessions
                .insert(session_id.to_string());
        }

        self.sync_active_run_view();
        self.persist_active_session();
        if self
            .task_states
            .get(session_id)
            .is_some_and(|s| s.error.is_none())
        {
            if let Some(prompt) = self
                .task_states
                .entry(session_id.to_string())
                .or_default()
                .next_prompt()
            {
                self.submit_prompt_for_session(
                    session_id.to_string(),
                    prompt,
                    Vec::new(),
                    Vec::new(),
                    cx,
                );
            }
        }
        if self.review_visible && self.session.id == session_id {
            self.refresh_review(cx);
        }
        cx.notify();
    }

    pub(crate) fn resolve_tool_approval(
        &mut self,
        session_id: &str,
        decision: pi_agent_core::ToolApprovalDecision,
        cx: &mut Context<Self>,
    ) {
        let working_label: String = self.tr("正在执行", "Working").into();
        let Some(run) = self.active_runs.get_mut(session_id) else {
            return;
        };
        let Some(mut pending) = run.pending_approval.take() else {
            return;
        };
        if decision == pi_agent_core::ToolApprovalDecision::AllowForSession {
            self.session_always_approved_tools
                .entry(session_id.to_string())
                .or_default()
                .insert(pending.approval_key.clone());
        }
        if let Some(tx) = pending.responder.take() {
            let _ = tx.send(decision);
        }
        run.status_message = working_label;
        self.sync_active_run_view();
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
            pi_agent_core::tools::desktop::abort_hotkey_label()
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

    pub(crate) fn stop_session_run(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let stopping_label: String = self.tr("正在停止", "Stopping").into();
        let reason: String = self
            .tr(
                "任务已停止；请检查已执行的工具结果。",
                "Stopped. Review any tool actions already performed.",
            )
            .into();
        if let Some(run) = self.active_runs.get_mut(session_id) {
            if let Some(task) = run.abort_handle.take() {
                task.abort();
            }
            if let Some(mut pending) = run.pending_approval.take() {
                if let Some(tx) = pending.responder.take() {
                    let _ = tx.send(pi_agent_core::ToolApprovalDecision::Deny {
                        reason: Some("Stopped by user".into()),
                    });
                }
            }
            run.stopped = true;
            run.status_message = stopping_label;
        }
        if self.session.id == session_id {
            self.active_automation_tool = None;
            self.close_floating_hud(cx);
            self.run_error = Some(reason.clone());
        }
        self.task_states
            .entry(session_id.to_string())
            .or_default()
            .interrupted(reason);
        self.sync_active_run_view();
        self.persist_active_session();
        cx.notify();
    }

    pub fn stop_workflow(&mut self, workflow_id: String, cx: &mut Context<Self>) {
        if self.workflow_controls.stop(&workflow_id) {
            // The card owns its pending-stop label. The parent turn continues.
            cx.notify();
        }
    }
    pub fn retry_run(&mut self, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        if let Some(last) = self
            .session
            .messages
            .iter()
            .rposition(|m| m.role == pi_agent_core::Role::User)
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
            self.submit_prompt_with_context(prompt, skills, files, cx);
        }
    }

    fn active_user_turn_id_for_session(&self, session_id: &str) -> Option<String> {
        self.session_ref(session_id)?
            .messages
            .iter()
            .rev()
            .find(|m| m.role == pi_agent_core::Role::User)
            .map(|m| m.id.clone())
    }

    fn capture_tool_baseline_for_session(
        &mut self,
        session_id: &str,
        call: &pi_agent_core::ToolCall,
    ) {
        if !matches!(call.name.as_str(), "write_file" | "edit_file") {
            return;
        }
        let Some(path) = call
            .arguments
            .get("path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let Some(turn_id) = self.active_user_turn_id_for_session(session_id) else {
            return;
        };
        let state = self.task_states.entry(session_id.to_string()).or_default();
        let record = state
            .rewind_records
            .entry(turn_id.clone())
            .or_insert_with(|| pi_agent_core::rewind::TurnRewindRecord {
                turn_id,
                files: Vec::new(),
                rewound: false,
            });
        if !record.files.iter().any(|existing| existing.path == path) {
            if let Ok(baseline) =
                pi_agent_core::rewind::capture_file_baseline(&self.workspace_dir, path)
            {
                record.files.push(baseline);
            }
        }
    }

    fn record_tool_diff_for_session(&mut self, session_id: &str, call_id: &str, name: &str) {
        if !matches!(name, "write_file" | "edit_file") {
            return;
        }
        let path = self.session_ref(session_id).and_then(|session| {
            session
                .messages
                .iter()
                .rev()
                .find_map(|msg| {
                    msg.tool_calls
                        .as_ref()?
                        .iter()
                        .find(|call| call.id == call_id)
                        .and_then(|call| call.arguments.get("path"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                })
                .filter(|s| !s.is_empty())
        });
        let Some(path) = path else {
            return;
        };
        let Some(turn_id) = self.active_user_turn_id_for_session(session_id) else {
            return;
        };
        let state = self.task_states.entry(session_id.to_string()).or_default();
        let counts = state
            .rewind_records
            .get_mut(&turn_id)
            .and_then(|record| record.files.iter_mut().find(|f| f.path == path))
            .and_then(|baseline| {
                pi_agent_core::rewind::record_after_state(&self.workspace_dir, baseline)
                    .ok()
                    .flatten()
            });
        let changes = state.file_changes.entry(turn_id).or_default();
        let (additions, deletions) = counts
            .map(|c| (Some(c.additions), Some(c.deletions)))
            .unwrap_or((None, None));
        if let Some(existing) = changes.items.iter_mut().find(|item| item.path == path) {
            existing.additions = additions;
            existing.deletions = deletions;
        } else {
            changes.items.push(crate::task_state::FileChangeItem {
                path,
                additions,
                deletions,
            });
        }
    }

    pub fn rewind_turn_files(&mut self, turn_id: &str, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(record) = self
            .task_states
            .get(&self.session.id)
            .and_then(|state| state.rewind_records.get(turn_id))
            .cloned()
        else {
            self.run_error = Some(
                self.tr(
                    "该轮次没有可撤销的文件快照。",
                    "No file snapshot is available to rewind for this turn.",
                )
                .into(),
            );
            cx.notify();
            return;
        };
        if record.rewound {
            return;
        }

        match pi_agent_core::rewind::rewind_turn(&self.workspace_dir, &record, false) {
            Ok(pi_agent_core::rewind::RewindOutcome::Restored {
                restored_files,
                removed_files,
            }) => {
                if let Some(saved_record) = self
                    .task_states
                    .get_mut(&self.session.id)
                    .and_then(|state| state.rewind_records.get_mut(turn_id))
                {
                    saved_record.rewound = true;
                }
                self.run_error = None;
                let total = restored_files.len() + removed_files.len();
                self.status_message = if self.language == Language::Chinese {
                    format!("已撤销本轮变更（恢复/清理 {total} 个文件）")
                } else {
                    format!("Rewound turn changes ({total} file(s) restored/removed)")
                };
                self.capture_task_state();
                self.persist_active_session();
                if self.review_visible {
                    self.refresh_review(cx);
                }
            }
            Ok(pi_agent_core::rewind::RewindOutcome::Conflict {
                modified_externally,
            }) => {
                self.run_error = Some(if self.language == Language::Chinese {
                    format!(
                        "无法自动撤销，以下文件在轮次后被外部修改：{}",
                        modified_externally.join(", ")
                    )
                } else {
                    format!(
                        "Cannot safely rewind because files changed externally: {}",
                        modified_externally.join(", ")
                    )
                });
            }
            Ok(pi_agent_core::rewind::RewindOutcome::Unrewoundable { reasons }) => {
                self.run_error = Some(reasons.join("; "));
            }
            Err(error) => {
                self.run_error = Some(error.to_string());
            }
        }
        cx.notify();
    }

    pub fn set_policy_profile(
        &mut self,
        profile: pi_agent_core::PolicyProfile,
        cx: &mut Context<Self>,
    ) {
        self.preferences.policy_profile = profile;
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

    fn pending_bash_call(id: &str) -> pi_agent_core::Message {
        let mut message = pi_agent_core::Message::assistant("partial");
        message.tool_calls = Some(vec![pi_agent_core::ToolCall {
            id: id.into(),
            name: "bash".into(),
            arguments: serde_json::json!({}),
        }]);
        message
    }

    #[test]
    fn local_command_dispatch_preserves_existing_routes() {
        assert_eq!(local_command("$ git status").as_deref(), Some("git status"));
        assert_eq!(local_command("cargo test").as_deref(), Some("cargo test"));
        assert_eq!(
            local_command("测试").as_deref(),
            Some("cargo test -p pi-agent-core")
        );
        assert_eq!(
            local_command("lint").as_deref(),
            Some("cargo clippy -p pi-agent-core")
        );
        assert_eq!(
            local_command("build").as_deref(),
            Some("cargo check -p pi-desktop")
        );
        assert_eq!(local_command("hello"), None);
    }

    #[test]
    fn interrupted_tools_are_reconciled_without_losing_completed_results() {
        use super::*;
        let mut assistant = Message::assistant("partial");
        assistant.tool_calls = Some(vec![
            pi_agent_core::ToolCall {
                id: "done".into(),
                name: "bash".into(),
                arguments: serde_json::json!({}),
            },
            pi_agent_core::ToolCall {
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
            let mut session = pi_agent_core::Session::new("reused-id", "Recovery fixture");
            session.messages = messages;
            session.save_to_file(&path).unwrap();
            let mut restored = pi_agent_core::Session::load_from_file(&path).unwrap();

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
                .map(|id| pi_agent_core::ToolCall {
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
    fn browser_links_only_allow_http_without_credentials() {
        for url in [
            "javascript:alert(1)",
            "file:///tmp/widget.html",
            "data:text/html,test",
            "https://user:pass@example.com",
            "https://user@example.com",
            "--help",
        ] {
            assert!(super::external_http_url(url).is_err(), "{url}");
        }
        let parsed = super::external_http_url("HTTPS://EXAMPLE.COM/hello world?q=a&b=c").unwrap();
        assert_eq!(parsed.as_str(), "https://example.com/hello%20world?q=a&b=c");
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
}
