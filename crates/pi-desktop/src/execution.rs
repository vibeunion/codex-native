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

pub(crate) struct PendingUserQuestion {
    pub id: String,
    pub questions: Vec<pi_agent_core::UserQuestionItem>,
    pub selections: Vec<HashSet<String>>,
    pub responder: Option<tokio::sync::oneshot::Sender<pi_agent_core::UserQuestionResponse>>,
}

pub(crate) struct ActiveRun {
    pub generation: u64,
    pub abort_handle: Option<tokio::task::AbortHandle>,
    pub stopped: bool,
    pub status_message: String,
    pub workflow_controls: pi_agent_core::workflow_control::WorkflowControls,
    pub pending_approval: Option<PendingApproval>,
    pub pending_question: Option<PendingUserQuestion>,
    pub steer_queue: Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    pub automation_source: Option<(String, String)>,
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

async fn expand_mcp_resource_refs(
    mgr: &pi_agent_core::mcp::McpManager,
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
                } else if act == "mermaid_export_svg" {
                    let raw_id = payload
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("diagram");
                    let svg = payload
                        .get("svg")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if !svg.is_empty() {
                        let safe_id: String = raw_id
                            .chars()
                            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                            .collect();
                        let dir = self.active_workspace_dir().join(".codex").join("diagrams");
                        let target = dir.join(format!("{safe_id}.svg"));
                        match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&target, svg)) {
                            Ok(()) => {
                                self.status_message = format!("Exported SVG: {}", target.display());
                            }
                            Err(err) => {
                                self.run_error = Some(format!("SVG export failed: {err}"));
                            }
                        }
                        cx.notify();
                    }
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

    #[cfg(feature = "nsh-ui")]
    pub fn start_nsh_submission_poller(&mut self, window: &Window, cx: &mut Context<Self>) {
        self._nsh_submission_poll = Some(cx.spawn_in(window, async move |this, cx| {
            let mut last_seq = pi_agent_core::tools::nsh_ui::submission_seq();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(120))
                    .await;
                let cur_seq = pi_agent_core::tools::nsh_ui::submission_seq();
                if cur_seq == last_seq {
                    continue;
                }
                last_seq = cur_seq;
                let submissions = pi_agent_core::tools::nsh_ui::drain_submissions();
                if submissions.is_empty() {
                    continue;
                }
                if this
                    .update_in(cx, |this, _window, cx| {
                        for sub in submissions {
                            this.handle_nsh_ui_submission(sub, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    #[cfg(feature = "nsh-ui")]
    pub fn handle_nsh_ui_submission(
        &mut self,
        submission: pi_agent_core::tools::nsh_ui::NshAgentSubmission,
        cx: &mut Context<Self>,
    ) {
        let prompt = format!(
            "[NSH UI 操作回调] action={} payload={}",
            submission.action_id, submission.payload_json
        );
        if self.is_session_executing(&self.session.id) {
            self.task_states
                .entry(self.session.id.clone())
                .or_default()
                .enqueue(prompt);
            self.status_message = format!("已排队 NSH UI 回调【{}】", submission.action_id);
            self.persist_active_session();
            cx.notify();
            return;
        }
        self.status_message = format!("已派发 NSH UI 回调【{}】", submission.action_id);
        self.submit_prompt(prompt, cx);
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
        let routed = self.preferences.model_routing.compact_model.trim();
        let mut status = if report.compacted_turns == 0 && report.cleared_tool_results == 0 {
            self.tr(
                "上下文已足够精简，无需压缩。",
                "Context is already compact; no changes made.",
            )
            .to_string()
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
        if !routed.is_empty() {
            status.push_str(&format!(" · route: {routed}"));
        }
        self.status_message = status;
        self.capture_task_state();
        self.persist_active_session();
        cx.notify();
    }

    pub fn trigger_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut prompt = self.input_state.read(cx).value().to_string();
        if prompt.trim().is_empty() && self.active_draft_images().is_empty() {
            return;
        }
        self.input_state
            .update(cx, |input, cx| input.clean(window, cx));
        self.drafts.remove(&self.session.id);

        let trimmed_prompt = prompt.trim();
        if !trimmed_prompt.is_empty()
            && self
                .preferences
                .prompt_history
                .last()
                .is_none_or(|last| last != trimmed_prompt)
        {
            self.preferences
                .prompt_history
                .push(trimmed_prompt.to_string());
            if self.preferences.prompt_history.len() > 100 {
                let excess = self.preferences.prompt_history.len() - 100;
                self.preferences.prompt_history.drain(..excess);
            }
        }
        self.prompt_history_cursor = None;
        self.prompt_history_stashed_draft.clear();

        if trimmed_prompt == "/side" || trimmed_prompt.starts_with("/side ") {
            let question = trimmed_prompt
                .strip_prefix("/side")
                .unwrap_or("")
                .trim()
                .to_string();
            self.side_chat_open = true;
            if !question.is_empty() {
                self.side_chat_input
                    .update(cx, |i, cx| i.set_value(question, window, cx));
            }
            cx.notify();
            return;
        }
        if trimmed_prompt == "/personality" || trimmed_prompt.starts_with("/personality ") {
            let arg = trimmed_prompt
                .strip_prefix("/personality")
                .unwrap_or("")
                .trim();
            if arg.is_empty() || arg.eq_ignore_ascii_case("list") {
                let is_zh = self.language == Language::Chinese;
                let opts = pi_agent_core::AgentPersonality::ALL
                    .into_iter()
                    .map(|p| {
                        let mark = if p == self.preferences.personality { "✓ " } else { "" };
                        let label = if is_zh { p.label_zh() } else { p.label_en() };
                        format!("- {mark}`{}` ({label})", p.label_en().to_lowercase())
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let cur = if is_zh {
                    self.preferences.personality.label_zh()
                } else {
                    self.preferences.personality.label_en()
                };
                self.session.messages.push(Message::assistant(format!(
                    "**Personality**: {cur}\n\n{opts}\n\nUse `/personality <pragmatic|friendly|concise|detailed|none>`."
                )));
                self.persist_active_session();
            } else if let Some(next) = pi_agent_core::AgentPersonality::from_str_loose(arg) {
                self.set_personality(next, cx);
                let label = if self.language == Language::Chinese {
                    next.label_zh()
                } else {
                    next.label_en()
                };
                self.status_message = format!("Personality: {label}");
            } else {
                self.run_error = Some(format!(
                    "Unknown personality `{arg}` (choose pragmatic, friendly, concise, detailed, none)"
                ));
            }
            cx.notify();
            return;
        }
        if trimmed_prompt == "/memory" || trimmed_prompt == "/memory distill" {
            self.distill_active_session_memories(cx);
            return;
        }
        if let Some(rest) = trimmed_prompt.strip_prefix("/mcp:") {
            let (cmd_part, args_part) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            if let Some((srv_id, prompt_name)) = cmd_part.split_once(':') {
                let server_id = srv_id.trim().to_string();
                let prompt_name = prompt_name.trim().to_string();
                let extra_args = args_part.trim().to_string();
                let mgr = self.mcp_manager.clone();
                let worker = self.runtime.spawn(async move {
                    let mut arg_map = std::collections::HashMap::new();
                    if !extra_args.is_empty() {
                        arg_map.insert("input".to_string(), extra_args);
                    }
                    mgr.get_prompt(&server_id, &prompt_name, arg_map).await
                });
                cx.spawn(async move |this, cx| {
                    let res = worker.await;
                    let _ = this.update(cx, |this, cx| {
                        match res {
                            Ok(Ok((_desc, msgs))) => {
                                let expanded = msgs
                                    .into_iter()
                                    .map(|m| format!("[{}] {}", m.role, m.text))
                                    .collect::<Vec<_>>()
                                    .join("\n\n");
                                if !expanded.trim().is_empty() {
                                    this.submit_prompt(expanded, cx);
                                }
                            }
                            Ok(Err(err)) => this.run_error = Some(err.to_string()),
                            Err(err) => this.run_error = Some(err.to_string()),
                        }
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
        }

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
                            let enabled = self.provider_registry.enabled_models();
                            let list = if enabled.is_empty() {
                                MODELS
                                    .iter()
                                    .map(|(name, id)| format!("- `{id}` ({name})"))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            } else {
                                enabled
                                    .iter()
                                    .map(|m| {
                                        let src = self.provider_registry.source_label(&m.source);
                                        format!("- `{}` ({} · {src})", m.model_id, m.display_name)
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            };
                            let msg = if self.language == Language::Chinese {
                                format!(
                                    "当前模型：`{}`\n\n已开启模型：\n{list}",
                                    self.model_identifier
                                )
                            } else {
                                format!(
                                    "Current model: `{}`\n\nEnabled models:\n{list}",
                                    self.model_identifier
                                )
                            };
                            self.session.messages.push(Message::assistant(msg));
                            self.persist_active_session();
                        }
                        Some(query) => {
                            let q_lower = query.to_ascii_lowercase();
                            let matched_key = self
                                .provider_registry
                                .enabled_models()
                                .into_iter()
                                .find(|m| {
                                    m.key == query
                                        || m.model_id.eq_ignore_ascii_case(query)
                                        || m.display_name.eq_ignore_ascii_case(query)
                                })
                                .or_else(|| {
                                    self.provider_registry.enabled_models().into_iter().find(|m| {
                                        m.model_id.to_ascii_lowercase().contains(&q_lower)
                                            || m.display_name.to_ascii_lowercase().contains(&q_lower)
                                    })
                                })
                                .map(|m| m.key.clone());

                            if let Some(key) = matched_key {
                                self.select_managed_model(&key, window, cx);
                                self.status_message = if self.language == Language::Chinese {
                                    format!("已切换模型：{}", self.model_identifier)
                                } else {
                                    format!("Switched model: {}", self.model_identifier)
                                };
                            } else {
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
                    }
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ToggleReview => {
                    self.toggle_review(window, cx);
                    return;
                }
                crate::workbench::SlashCommand::RunAiReview => {
                    self.run_structured_ai_review(cx);
                    return;
                }
                crate::workbench::SlashCommand::ImportExternal => {
                    self.import_claude_code_and_cursor_action(cx);
                    return;
                }
                crate::workbench::SlashCommand::TogglePlanMode { enabled } => {
                    let next = enabled.unwrap_or_else(|| !self.is_plan_mode_active());
                    self.set_plan_mode(next, cx);
                    self.status_message = if next {
                        self.tr("已进入只读计划模式 (/plan)", "Plan Mode enabled (read-only)")
                    } else {
                        self.tr("已退出计划模式", "Plan Mode disabled")
                    }
                    .into();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::Worktree { action } => {
                    match action.as_deref().map(str::to_lowercase).as_deref() {
                        Some("apply") => self.apply_active_worktree(cx),
                        Some("clean") | Some("remove") => self.cleanup_active_worktree(cx),
                        _ => self.new_worktree_conversation(window, cx),
                    }
                    return;
                }
                crate::workbench::SlashCommand::Bisect { args } => {
                    let mut parts = args.trim().splitn(2, char::is_whitespace);
                    let good_ref = parts.next().unwrap_or("");
                    let test_cmd = parts.next().unwrap_or("");
                    let prompt = crate::review::build_ai_bisect_prompt(good_ref, test_cmd);
                    self.submit_prompt(prompt, cx);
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
                    let images = self
                        .draft_images
                        .remove(&self.session.id)
                        .unwrap_or_default();
                    self.submit_prompt_with_attachments(objective, skills, files, images, cx);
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
                crate::workbench::SlashCommand::ShowStatus => {
                    let sb_cfg = self.effective_sandbox_config();
                    let sb_summary = pi_agent_core::sandbox_status_summary(
                        sb_cfg.clone(),
                        self.language == Language::Chinese,
                    );
                    let xray = self.compute_context_xray_breakdown(cx);
                    let mcp_list = self.mcp_manager.server_summaries();
                    let mcp_connected = mcp_list.iter().filter(|s| s.3).count();
                    let branch = if self.review.active_branch.trim().is_empty() {
                        "HEAD".to_string()
                    } else {
                        self.review.active_branch.clone()
                    };
                    let domains_str = if sb_cfg.allowed_domains.is_empty() {
                        "*".to_string()
                    } else {
                        sb_cfg.allowed_domains.join(", ")
                    };
                    let summary = format!(
                        "**Session Status**\n\
                         - Model: `{}` (Auth: `{:?}`)\n\
                         - Sandbox: `{}` (Mode: `{}`, Net: `{}`, Domains: `{}`)\n\
                         - Workspace: `{}` (Branch: `{}`)\n\
                         - MCP Connected: {}/{}\n\
                         - Context X-Ray: ~{} tok (System {}, History {}, Tools {})",
                        self.effective_model_id(),
                        self.preferences.auth_provider,
                        sb_summary,
                        sb_cfg.mode.as_str(),
                        sb_cfg.allow_network,
                        domains_str,
                        self.active_workspace_dir().display(),
                        branch,
                        mcp_connected,
                        mcp_list.len(),
                        xray.total_tokens,
                        xray.system_tokens,
                        xray.history_tokens,
                        xray.tools_tokens,
                    );
                    self.session.messages.push(Message::assistant(summary));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::ExportSession { format } => {
                    let wants_json = format
                        .as_deref()
                        .is_some_and(|f| f.trim().eq_ignore_ascii_case("json"));
                    if wants_json {
                        self.export_active_session_json(cx);
                    } else {
                        self.export_active_session_markdown(cx);
                    }
                    self.session
                        .messages
                        .push(Message::assistant(self.export_notice.clone()));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::McpStatus => {
                    let servers = self.mcp_manager.server_summaries();
                    let deferred = self.mcp_manager.deferred_stats_preview(
                        self.preferences
                            .mcp_deferred_loading
                            .then_some(pi_agent_core::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD),
                    );
                    let mut lines = Vec::new();
                    if servers.is_empty() {
                        lines.push("- No MCP servers configured/connected.".to_string());
                    } else {
                        for (id, name, tool_cnt, connected) in servers {
                            lines.push(format!(
                                "- **{}** (`{}`): {} · {} tool(s)",
                                name,
                                id,
                                if connected { "connected" } else { "disconnected" },
                                tool_cnt
                            ));
                        }
                    }
                    if deferred.deferred_tools > 0 {
                        lines.push(format!(
                            "\nDeferred discovery active (`mcp_search_tools`): {} tool(s) deferred (~{} tokens saved).",
                            deferred.deferred_tools, deferred.estimated_tokens_saved
                        ));
                    }
                    self.session.messages.push(Message::assistant(format!(
                        "**MCP Servers Status**\n{}",
                        lines.join("\n")
                    )));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
                crate::workbench::SlashCommand::CleanWorktrees => {
                    self.prune_stale_worktrees_action(cx);
                    self.session.messages.push(Message::assistant(
                        self.tr(
                            "正在后台清理已合并或超过 7 天未更新的 Git Worktree...",
                            "Pruning merged and stale (7d+) Git worktrees in the background...",
                        )
                        .to_string(),
                    ));
                    self.persist_active_session();
                    cx.notify();
                    return;
                }
            }
        } else if let Some(rest_cmd) = prompt.trim_start().strip_prefix('/') {
            let (name_tok, args) = rest_cmd
                .split_once(char::is_whitespace)
                .unwrap_or((rest_cmd, ""));
            if let Some(tmpl) = self
                .custom_prompts
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(name_tok.trim()))
            {
                prompt = pi_agent_core::custom_prompts::expand_prompt_template(&tmpl.body, args);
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
        let images = self
            .draft_images
            .remove(&self.session.id)
            .unwrap_or_default();

        if prompt.trim_start().starts_with("/mcp:") {
            let all_prompts = self.mcp_manager.all_prompts();
            let raw_cmd = prompt
                .trim_start()
                .strip_prefix("/mcp:")
                .and_then(|s| s.split_whitespace().next())
                .unwrap_or("");
            let declared_args = raw_cmd
                .split_once(':')
                .and_then(|(srv, pname)| {
                    all_prompts
                        .iter()
                        .find(|(sid, sname, desc)| {
                            (sid == srv || sname == srv) && desc.name == pname
                        })
                        .map(|(_, _, desc)| desc.arguments.clone())
                })
                .unwrap_or_default();
            if let Some(inv) = pi_agent_core::mcp::parse_mcp_slash_invocation(&prompt, &declared_args)
            {
                let mgr = self.mcp_manager.clone();
                let worker = self.runtime.spawn(async move {
                    let (desc, msgs) = mgr
                        .get_prompt(&inv.server, &inv.prompt_name, inv.arguments)
                        .await?;
                    let mut parts = Vec::new();
                    if let Some(d) = desc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        parts.push(format!("[MCP Prompt Description: {d}]"));
                    }
                    for m in msgs {
                        if !m.text.trim().is_empty() {
                            parts.push(m.text);
                        }
                    }
                    if !inv.trailing_text.is_empty() {
                        parts.push(inv.trailing_text);
                    }
                    let expanded = parts.join("\n\n");
                    Ok::<String, anyhow::Error>(expand_mcp_resource_refs(&mgr, expanded).await)
                });
                cx.spawn(async move |this, cx| {
                    let outcome = worker.await;
                    let _ = this.update(cx, |this, cx| match outcome {
                        Ok(Ok(enriched)) => {
                            this.submit_prompt_with_attachments(enriched, skills, files, images, cx);
                        }
                        Ok(Err(err)) => {
                            this.run_error = Some(format!(
                                "{}: {err:#}",
                                this.tr("MCP Prompt 调用失败", "MCP Prompt failed")
                            ));
                            cx.notify();
                        }
                        Err(err) => {
                            this.run_error = Some(format!("MCP Prompt task error: {err}"));
                            cx.notify();
                        }
                    });
                })
                .detach();
                return;
            }
        }

        if prompt.contains("@mcp:") {
            let mgr = self.mcp_manager.clone();
            let base_prompt = prompt;
            let worker = self
                .runtime
                .spawn(async move { expand_mcp_resource_refs(&mgr, base_prompt).await });
            cx.spawn(async move |this, cx| {
                if let Ok(enriched) = worker.await {
                    let _ = this.update(cx, |this, cx| {
                        this.submit_prompt_with_attachments(enriched, skills, files, images, cx);
                    });
                }
            })
            .detach();
            return;
        }
        if self.best_of_n > 1 && self.editing_message_id.is_none() {
            self.launch_best_of_n_arena(prompt, cx);
            return;
        }
        self.submit_prompt_with_attachments(prompt, skills, files, images, cx);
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
    pub fn submit_prompt_with_skills(
        &mut self,
        prompt: String,
        skills: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.submit_prompt_with_attachments(prompt, skills, Vec::new(), Vec::new(), cx);
    }
    pub fn submit_prompt_with_context(
        &mut self,
        prompt: String,
        skills: Vec<String>,
        files: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.submit_prompt_with_attachments(prompt, skills, files, Vec::new(), cx);
    }

    pub fn effective_model_id(&self) -> String {
        self.project_overrides
            .model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| self.model_identifier.clone())
    }

    pub fn effective_reasoning_effort(&self) -> pi_agent_core::ReasoningEffort {
        self.project_overrides
            .reasoning_effort
            .unwrap_or(self.preferences.reasoning_effort)
    }

    pub fn effective_policy_profile(&self) -> pi_agent_core::PolicyProfile {
        self.project_overrides
            .policy_profile
            .unwrap_or(self.preferences.policy_profile)
    }

    pub fn effective_sandbox_config(&self) -> pi_agent_core::SandboxConfig {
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
        pi_agent_core::SandboxConfig {
            mode: self
                .project_overrides
                .sandbox_mode
                .unwrap_or(self.preferences.sandbox_mode),
            allow_network: self.preferences.sandbox_allow_network,
            backend: self.preferences.sandbox_backend,
            container_image: (!img.is_empty()).then(|| img.to_string()),
            writable_roots,
            allowed_domains: self.preferences.sandbox_allowed_domains.clone(),
        }
    }

    pub fn resolve_basic_model_config(
        &self,
    ) -> Option<(ModelConfig, Vec<(String, String)>)> {
        let creds = CredentialStore::new(CredentialStore::default_path());
        let env_fallback = (!self.api_key.trim().is_empty()).then_some(self.api_key.as_str());
        let preferred_model = self.effective_model_id();
        let target = if self.project_overrides.model.is_some() {
            self.provider_registry
                .resolve_target(&preferred_model, &creds, env_fallback)
        } else {
            self.provider_registry
                .active_model()
                .and_then(|active| {
                    self.provider_registry
                        .resolve_target(&active.key, &creds, env_fallback)
                })
                .or_else(|| {
                    self.provider_registry
                        .resolve_target(&preferred_model, &creds, env_fallback)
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
                api_key: resolved
                    .bearer_token
                    .or_else(|| (!self.api_key.trim().is_empty()).then(|| self.api_key.clone())),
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
            return;
        }
        let Some(run) = self.active_runs.get(&self.session.id) else {
            return;
        };
        if let Ok(mut q) = run.steer_queue.lock() {
            q.push_back(instruction);
        }
        self.input_state
            .update(cx, |input, cx| input.clean(window, cx));
        self.drafts.remove(&self.session.id);
        self.status_message = self
            .tr(
                "已发送纠偏指令，将在当前步骤完成后注入",
                "Steer queued for the next agent step",
            )
            .into();
        cx.notify();
    }

    pub fn submit_prompt_with_attachments(
        &mut self,
        prompt: String,
        skills: Vec<String>,
        files: Vec<String>,
        images: Vec<pi_agent_core::ImageAttachment>,
        cx: &mut Context<Self>,
    ) {
        if let Some(editing_id) = self.editing_message_id.take() {
            if !self.is_session_executing(&self.session.id) {
                if let Some(pos) = self
                    .session
                    .messages
                    .iter()
                    .position(|m| m.id == editing_id)
                {
                    if self.editing_rewind_files {
                        self.rewind_turn_files(&editing_id, cx);
                        self.editing_rewind_files = false;
                    }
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
        images: Vec<pi_agent_core::ImageAttachment>,
        cx: &mut Context<Self>,
    ) {
        if self.is_session_executing(&session_id)
            || (prompt.trim().is_empty() && images.is_empty())
        {
            return;
        }
        self.ensure_session_loaded(&session_id);
        let Some(existing_session) = self.session_ref(&session_id).cloned() else {
            return;
        };
        let is_active = self.session.id == session_id;
        let today = desktop_state::today_utc_date();
        let today_usd: f64 = self
            .usage_ledger
            .iter()
            .filter(|e| e.date == today)
            .map(|e| e.cost_usd)
            .sum();
        let session_stats = pi_agent_core::compact::estimate_context_usage(
            &existing_session.messages,
            &self.effective_model_id(),
        );
        let is_auto = self.automation_run_starts.contains_key(&session_id);
        if let Some(reason) = desktop_state::check_budget_status_localized(
            &self.preferences.budget,
            today_usd,
            session_stats.estimated_cost_usd,
            is_auto,
            self.language == Language::Chinese,
        ) {
            self.budget_notice = reason.clone();
            if is_active {
                self.run_error = Some(reason);
            }
            cx.notify();
            return;
        }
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
                pending_question: None,
                steer_queue: Arc::default(),
                automation_source: None,
            },
        );
        self.unread_completed_sessions.remove(&session_id);

        let needs_title = !existing_session
            .messages
            .iter()
            .any(|m| m.role == pi_agent_core::Role::User);
        let new_title: Option<String> = needs_title.then(|| {
            let trimmed = prompt.trim();
            if trimmed.is_empty() && !images.is_empty() {
                self.tr("图片分析", "Image analysis").to_string()
            } else {
                trimmed.chars().take(48).collect()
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
        let prompt = self.expand_virtual_mentions_in_prompt(&session_id, prompt.trim());
        let prompt = if is_active && self.ide_context_attached {
            if let Some(ref ide_ctx) = self.ide_context {
                let ws_dir = self.session_workspace_dir(&session_id);
                if let Some(block) = pi_agent_core::format_ide_context_prompt(ide_ctx, &ws_dir) {
                    format!("{block}\n\n{prompt}")
                } else {
                    prompt
                }
            } else {
                prompt
            }
        } else {
            prompt
        };
        if let Some(target) = self.session_mut(&session_id) {
            if let Some(title) = new_title {
                target.title = title;
            }
            target.messages.push(Message::user_with_attachments(
                prompt.trim(),
                skills,
                files,
                images,
            ));
            target.updated_at = desktop_state::now() as i64 * 1000;
        }
        if is_active {
            self.show_settings = false;
            self.selected_nav = "chat";
        }
        self.sync_active_run_view();
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        if !self.storage_error.is_empty() {
            self.fail_unsaved_run_for_session(&session_id, cx);
            return;
        }
        if is_active {
            self.scroll_pinned = true;
            self.transcript_list.set_follow_mode(gpui::FollowMode::Tail);
            self.transcript_list.scroll_to_end();
        }
        cx.notify();
        if let Some(command) = local_command(&prompt) {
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
        let run_workspace = self.session_workspace_dir(&session_id);
        let agent = PiAgent::with_profile(
            run_workspace,
            self.agent.model_config.clone(),
            self.preferences.policy_profile,
        );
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
                workflow_controls: Default::default(),
                pending_approval: None,
                pending_question: None,
                steer_queue: Arc::default(),
                automation_source: None,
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
        let (question_tx, mut questions) =
            tokio::sync::mpsc::unbounded_channel::<pi_agent_core::UserQuestionRequest>();

        let creds = CredentialStore::new(CredentialStore::default_path());
        let env_fallback = (!self.api_key.trim().is_empty()).then_some(self.api_key.as_str());
        let preferred_model = self.effective_model_id();
        let target = if self.project_overrides.model.is_some() {
            self.provider_registry
                .resolve_target(&preferred_model, &creds, env_fallback)
        } else {
            self.provider_registry
                .active_model()
                .and_then(|active| {
                    self.provider_registry
                        .resolve_target(&active.key, &creds, env_fallback)
                })
                .or_else(|| {
                    self.provider_registry
                        .resolve_target(&preferred_model, &creds, env_fallback)
                })
        };

        let (model, extra_headers, active_account_id, fallback_accounts) = match target {
            Some(resolved) => {
                let mut headers = Vec::new();
                if let Some(acct_hdr) = resolved.account_id_header {
                    headers.push(("chatgpt-account-id".to_string(), acct_hdr));
                }
                let cfg = ModelConfig {
                    provider: resolved.wire_api.as_provider_tag().into(),
                    model: resolved.model_id,
                    api_base: Some(resolved.base_url),
                    api_key: resolved.bearer_token.or_else(|| {
                        (!self.api_key.trim().is_empty()).then(|| self.api_key.clone())
                    }),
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

        let profile = self.effective_policy_profile();
        let run_workspace = self.session_workspace_dir(&session_id);
        let reasoning_effort = self.effective_reasoning_effort();
        let web_search_enabled = self.preferences.web_search_enabled;
        let sandbox_cfg = self.effective_sandbox_config();
        let sandbox_mode = sandbox_cfg.mode;
        let image_api_base = model.api_base.clone().unwrap_or_default();
        let image_api_key = model.api_key.clone().unwrap_or_default();
        let mut agent = PiAgent::with_profile(run_workspace.clone(), model.clone(), profile);
        agent.personality = self.preferences.personality;
        let mut custom_note = self.preferences.custom_personality_note.trim().to_string();
        if !self.preferences.model_routing.subagent_model.trim().is_empty() {
            if !custom_note.is_empty() {
                custom_note.push('\n');
            }
            custom_note.push_str(&format!(
                "Preferred subagent model tier: {}.",
                self.preferences.model_routing.subagent_model.trim()
            ));
        }
        agent.custom_personality_note = (!custom_note.is_empty()).then_some(custom_note);
        let mut active_ctx_paths: Vec<PathBuf> = self
            .active_draft_files()
            .iter()
            .map(|f| run_workspace.join(f))
            .collect();
        if let Some(ide_file) = self
            .ide_context
            .as_ref()
            .and_then(|ctx| ctx.active_file.as_deref())
        {
            active_ctx_paths.push(PathBuf::from(ide_file));
        }
        agent.active_context_paths = active_ctx_paths;
        agent.disabled_instruction_labels = self.disabled_instruction_labels.clone();
        agent.include_skills_in_prompt = self.context_include_skills;
        if self.preferences.use_local_memories && self.context_include_memories {
            let ws_key = run_workspace.display().to_string();
            let app_mem =
                pi_agent_core::format_memories_appendix(&self.local_memories, &ws_key, 4000);
            if !app_mem.is_empty() {
                agent.local_memory_appendix = Some(app_mem);
            }
        }
        agent.set_process_manager(self.agent_process_manager.clone());
        agent.set_sandbox_config(sandbox_cfg);
        let cdp_override = self.preferences.browser_cdp_url.trim().to_string();
        if !cdp_override.is_empty() {
            agent.tools.register(Arc::new(
                pi_agent_core::tools::browser::BrowserTool::with_default_cdp_url(
                    run_workspace.clone(),
                    Some(cdp_override),
                ),
            ));
        }
        if !image_api_key.trim().is_empty()
            && sandbox_mode != pi_agent_core::SandboxMode::ReadOnly
        {
            agent.tools.register(Arc::new(pi_agent_core::GenerateImageTool::new(
                run_workspace,
                image_api_base,
                image_api_key,
                self.preferences.proxy.clone(),
            )));
        }
        let cache_retention = (!self.preferences.prompt_cache_retention.trim().is_empty())
            .then(|| self.preferences.prompt_cache_retention.clone());
        agent.tools.register(Arc::new(pi_agent_core::WebSearchTool::with_config(
            self.preferences.web_search_config.clone(),
        )));
        agent.auto_compact_threshold_pct = self.preferences.auto_compact_enabled.then_some(80);
        agent.client = pi_agent_core::LlmClient::new()
            .with_extra_headers(extra_headers)
            .with_reasoning_effort(reasoning_effort)
            .with_web_search(web_search_enabled)
            .with_prompt_cache_retention(cache_retention.clone())
            .with_prompt_cache_key(Some(session_id.clone()));
        agent.plan_mode = self.plan_mode_sessions.contains(&session_id);
        agent.tool_checkpoints = Some(checkpoint_tx);
        agent.tool_approvals = Some(approval_tx);
        agent.set_question_handler(question_tx);
        let mut combined_rules = self.project_approval_rules.clone();
        combined_rules.extend(self.approval_rules.iter().cloned());
        if self.preferences.codex_rules_enabled && self.preferences.codex_auto_sync_enabled {
            let _ = pi_agent_core::merge_codex_approval_rules(
                &mut combined_rules,
                self.codex_approval_rules.clone(),
            );
        }
        agent.set_approval_rules(combined_rules);
        let mut combined_hooks = self.lifecycle_hooks.clone();
        if let Some(ref snap) = self.codex_plugins {
            for hook in snap.active_hooks(&self.preferences.codex_plugin_overrides) {
                if !combined_hooks.iter().any(|h| h.id == hook.id) {
                    combined_hooks.push(hook);
                }
            }
        }
        agent.set_hooks(combined_hooks);
        agent.set_skills(self.skill_registry.clone());
        agent.set_extra_agent_dirs(self.active_plugin_agent_dirs());
        agent.mcp_manager = Some(self.mcp_manager.clone());
        if (self.codex_shell_env_from_managed || self.preferences.codex_auto_sync_enabled)
            && !self.codex_shell_env_policy.is_default()
        {
            agent.set_shell_env_policy(self.codex_shell_env_policy.clone());
        }
        if self.preferences.codex_memories_enabled {
            if let Some(ref mem) = self.codex_memory_overview {
                agent.set_codex_memories(
                    mem.codex_home.clone(),
                    (!mem.summary_excerpt.is_empty()).then(|| mem.summary_excerpt.clone()),
                );
            }
        }
        agent.disabled_skills = self.disabled_skills.clone();
        agent.additional_workspaces = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        agent.desktop_control_enabled = self.preferences.desktop_control_enabled;
        let deferred_threshold = self
            .preferences
            .mcp_deferred_loading
            .then_some(pi_agent_core::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD);
        let mcp_stats = self
            .mcp_manager
            .register_tools_into_with_deferred(&mut agent.tools, deferred_threshold);
        agent.deferred_mcp_active_tools = mcp_stats.deferred_active_set;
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
                if let Ok(client) =
                    pi_agent_core::RemoteSandboxClient::new(&endpoint, &token, &self.preferences.proxy)
                {
                    pi_agent_core::remote_sandbox::register_remote_sandbox_tools(
                        &mut agent.tools,
                        Arc::new(client),
                        sandbox_id,
                    );
                    used_daemon_remote = true;
                }
            }
        }
        if !used_daemon_remote
            && self.preferences.direct_remote.enabled
            && !self.preferences.direct_remote.target.trim().is_empty()
        {
            pi_agent_core::ssh_bridge::register_direct_remote_tools(
                &mut agent.tools,
                self.preferences.direct_remote.clone(),
            );
        }
        let fallback_targets: Vec<(ModelConfig, Vec<(String, String)>)> = self
            .preferences
            .model_routing
            .fallback_models
            .iter()
            .filter(|slug| !slug.trim().is_empty() && slug.trim() != model.model.as_str())
            .filter_map(|slug| {
                self.provider_registry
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
                            api_key: resolved.bearer_token.or_else(|| {
                                (!self.api_key.trim().is_empty()).then(|| self.api_key.clone())
                            }),
                            temperature: 0.2,
                            max_tokens: Some(8192),
                        };
                        (cfg, headers)
                    })
            })
            .collect();

        agent.dlp_config.enabled = self.preferences.dlp_guard_enabled;
        agent.enforce_dangerous_command_guard = self.preferences.enforce_dangerous_command_guard;
        agent.audit_log_path = Some(pi_agent_core::default_audit_log_path());
        agent.audit_session_id = session_id.clone();
        agent.preapproved_keys = self
            .session_always_approved_tools
            .get(&session_id)
            .cloned()
            .unwrap_or_default();
        if let Some(run) = self.active_runs.get_mut(&session_id) {
            if run.generation == generation {
                run.workflow_controls = agent.workflow_controls.clone();
                agent.steer_queue = run.steer_queue.clone();
            }
        }
        self.sync_active_run_view();
        let cache_session_id = session_id.clone();
        let worker = self.runtime.spawn(async move {
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            if let Some(ref acct_id) = active_account_id {
                if let Ok(Some(cred)) = creds.get_account_token(acct_id) {
                    if cred.is_expired(now_secs) {
                        if let Some(ref refresh_tok) = cred.refresh_token {
                            if let Ok(cfg) =
                                pi_agent_core::auth::OAuthProviderConfig::from_environment(
                                    cred.provider,
                                )
                            {
                                if let Ok(new_tok) = pi_agent_core::auth::refresh_access_token(
                                    &reqwest::Client::new(),
                                    &cfg,
                                    refresh_tok,
                                )
                                .await
                                {
                                    let updated =
                                        pi_agent_core::auth::AccountCredential::from_oauth_token(
                                            acct_id.clone(),
                                            new_tok,
                                        );
                                    agent.model_config.api_key = Some(updated.access_token.clone());
                                    let _ = creds.save_account_token(updated);
                                }
                            }
                        }
                    }
                }
            }

            let initial_len = messages.len();
            let mut outcome = agent.run_turn(&mut messages, tx.clone()).await;
            if let Err(ref err) = outcome {
                let err_str = err.to_string();
                let is_retryable_auth_or_limit = (err_str.contains("401")
                    || err_str.contains("403")
                    || err_str.contains("429"))
                    && messages.len() == initial_len;
                if is_retryable_auth_or_limit && !fallback_accounts.is_empty() {
                    for candidate in fallback_accounts {
                        let mut retry_headers = Vec::new();
                        if let Some(hdr) = candidate.account_id_header {
                            retry_headers.push(("chatgpt-account-id".to_string(), hdr));
                        }
                        agent.model_config.api_key = Some(candidate.bearer_token);
                        agent.client = pi_agent_core::LlmClient::new()
                            .with_extra_headers(retry_headers)
                            .with_reasoning_effort(reasoning_effort)
                            .with_web_search(web_search_enabled)
                            .with_prompt_cache_retention(cache_retention.clone())
                            .with_prompt_cache_key(Some(cache_session_id.clone()));
                        let retry_outcome = agent.run_turn(&mut messages, tx.clone()).await;
                        if retry_outcome.is_ok() {
                            outcome = retry_outcome;
                            break;
                        }
                        outcome = retry_outcome;
                    }
                }
            }
            if let Err(ref err) = outcome {
                let err_str = err.to_string().to_ascii_lowercase();
                let is_failover_err = (err_str.contains("429")
                    || err_str.contains("500")
                    || err_str.contains("502")
                    || err_str.contains("503")
                    || err_str.contains("504")
                    || err_str.contains("529")
                    || err_str.contains("overloaded")
                    || err_str.contains("timed out")
                    || err_str.contains("rate"))
                    && messages.len() == initial_len;
                if is_failover_err && !fallback_targets.is_empty() {
                    for (idx, (fb_model, fb_headers)) in fallback_targets.into_iter().enumerate() {
                        let _ = tx.try_send(AgentEvent::ProviderRetry {
                            attempt: idx + 1,
                            max_retries: 1,
                            delay_ms: 0,
                            reason: format!("Failover -> {}", fb_model.model),
                        });
                        agent.model_config = fb_model;
                        agent.client = pi_agent_core::LlmClient::new()
                            .with_extra_headers(fb_headers)
                            .with_reasoning_effort(reasoning_effort)
                            .with_web_search(web_search_enabled)
                            .with_prompt_cache_retention(cache_retention.clone())
                            .with_prompt_cache_key(Some(cache_session_id.clone()));
                        let fb_outcome = agent.run_turn(&mut messages, tx.clone()).await;
                        if fb_outcome.is_ok() {
                            outcome = fb_outcome;
                            break;
                        }
                        outcome = fb_outcome;
                    }
                }
            }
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
                        let mut batch = Vec::with_capacity(16);
                        batch.push(event);
                        while batch.len() < 64 {
                            match rx.try_recv() {
                                Ok(ev) => batch.push(ev),
                                Err(_) => break,
                            }
                        }
                        if this.update(cx, |this, cx| {
                            if this.active_runs.get(&session_id).is_some_and(|r| r.generation == generation) {
                                this.apply_agent_event_batch_for_session(&session_id, batch, cx);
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
                            this.apply_agent_event_batch_for_session(&session_id, pending_events, cx);
                            if stopped {
                                anyhow::bail!("Run was stopped");
                            }
                            this.capture_tool_baseline_for_session(&session_id, &checkpoint.call);
                            this.persist_active_session_sync();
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
                            this.apply_agent_event_batch_for_session(&session_id, pending_events, cx);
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
                                        crate::notifications::send_desktop_notification(title, &body);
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
                                        this.automation_inbox
                                            .iter()
                                            .filter(|i| i.unread && i.status == "failed")
                                            .count(),
                                        this.update_info
                                            .as_ref()
                                            .filter(|u| u.has_update)
                                            .map(|u| u.latest_version.as_str()),
                                    );
                                    this.native_tray.update_status(
                                        this.active_runs.len(),
                                        this.active_runs
                                            .values()
                                            .filter(|r| r.pending_approval.is_some())
                                            .count(),
                                    );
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
                    Some(q_req) = questions.recv() => {
                        let waiting_q_label: String = this.update(cx, |this, _| {
                            this.tr("等待选择回答", "Awaiting answer").to_string()
                        }).unwrap_or_else(|_| "Awaiting answer".to_string());
                        let mut answer_opt = Some(q_req.answer_tx);
                        let req_id = q_req.id;
                        let q_items = q_req.questions;
                        let accepted = this.update(cx, |this, cx| {
                            let is_current = this
                                .active_runs
                                .get(&session_id)
                                .is_some_and(|r| r.generation == generation && !r.stopped);
                            if !is_current {
                                return false;
                            }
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
                                    crate::notifications::send_desktop_notification(title, body);
                                }
                                this.sync_active_run_view();
                                cx.notify();
                                return true;
                            }
                            false
                        }).unwrap_or(false);
                        if !accepted {
                            if let Some(ans_tx) = answer_opt.take() {
                                let _ = ans_tx.send(pi_agent_core::UserQuestionResponse {
                                    answers: Vec::new(),
                                    cancelled: true,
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
    fn apply_agent_event_batch_for_session(
        &mut self,
        session_id: &str,
        events: Vec<AgentEvent>,
        cx: &mut Context<Self>,
    ) {
        if events.is_empty() {
            return;
        }
        let pure_stream_delta = self.session.id == session_id
            && self.split_session_id.as_deref() != Some(session_id)
            && self.session.messages.len() >= 2
            && events
                .iter()
                .all(|e| matches!(e, AgentEvent::TextDelta(_) | AgentEvent::Thought(_)));
        for event in events {
            self.apply_agent_event_for_session_inner(session_id, event, cx);
        }
        if self.session.id == session_id && self.scroll_pinned {
            self.transcript_list.set_follow_mode(gpui::FollowMode::Tail);
            self.transcript_list.scroll_to_end();
        }
        self.schedule_save(cx);
        if pure_stream_delta {
            self.notify_transcript(cx);
        } else {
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
                    #[cfg(feature = "nsh-ui")]
                    if name == "render_nsh_ui" {
                        if let Some(ui) = pi_agent_core::tools::nsh_ui::parse_nsh_ui_tool_output(&output)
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
                    target.messages.push(Message::user(format!("[Steer]: {content}")));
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
            AgentEvent::HookExecuted { event, name, ok, output } => {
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
                    let entry = self.last_provider_telemetry.get_or_insert_with(Default::default);
                    if info.requests_limit.is_some() { entry.requests_limit = info.requests_limit; }
                    if info.requests_remaining.is_some() { entry.requests_remaining = info.requests_remaining; }
                    if info.requests_reset.is_some() { entry.requests_reset = info.requests_reset; }
                    if info.tokens_limit.is_some() { entry.tokens_limit = info.tokens_limit; }
                    if info.tokens_remaining.is_some() { entry.tokens_remaining = info.tokens_remaining; }
                    if info.tokens_reset.is_some() { entry.tokens_reset = info.tokens_reset; }
                    if info.input_tokens.is_some() { entry.input_tokens = info.input_tokens; }
                    if info.cached_input_tokens.is_some() { entry.cached_input_tokens = info.cached_input_tokens; }
                    if info.output_tokens.is_some() { entry.output_tokens = info.output_tokens; }
                }
            }
            AgentEvent::ProviderRetry {
                attempt,
                max_retries,
                delay_ms,
                reason,
            } => {
                if self.session.id == session_id {
                    self.status_message = if self.language == Language::Chinese {
                        format!("连接重试 ({attempt}/{max_retries}, {delay_ms}ms): {reason}")
                    } else {
                        format!("Retrying LLM ({attempt}/{max_retries}, {delay_ms}ms): {reason}")
                    };
                }
            }
            AgentEvent::DlpRedacted { count, categories } => {
                self.dlp_redacted_count = self.dlp_redacted_count.saturating_add(count);
                if self.session.id == session_id {
                    let cats = categories.join(", ");
                    self.status_message = if self.language == Language::Chinese {
                        format!("🛡 DLP 已自动脱敏 {count} 处敏感信息 ({cats})")
                    } else {
                        format!("🛡 DLP redacted {count} secret(s): {cats}")
                    };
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
                    let model_id = self.effective_model_id();
                    let pricing = pi_agent_core::compact::model_pricing(&model_id);
                    let in_tok = (tokens * 7) / 10;
                    let out_tok = tokens.saturating_sub(in_tok);
                    let cost = (in_tok as f64 / 1_000_000.0) * pricing.input_per_1m
                        + (out_tok as f64 / 1_000_000.0) * pricing.output_per_1m;
                    let proj = self.workspace_name();
                    desktop_state::record_usage_entry(
                        &mut self.usage_ledger,
                        &proj,
                        &model_id,
                        in_tok,
                        out_tok,
                        cost,
                    );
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
    }
    fn finish_run_for_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let finished_run = self.active_runs.remove(session_id);
        let was_stopped = finished_run.as_ref().is_some_and(|r| r.stopped);
        let automation_source = finished_run.and_then(|r| r.automation_source);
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

        if !was_stopped && existing_error.is_none() && self.preferences.generate_local_memories {
            let ws_key = self.session_workspace_dir(session_id).display().to_string();
            if let Some(target_session) = self.session_ref(session_id) {
                let incoming = pi_agent_core::distill_session_memories(target_session, &ws_key);
                if !incoming.is_empty()
                    && pi_agent_core::merge_memories(&mut self.local_memories, incoming) > 0
                {
                    let _ = pi_agent_core::save_memories(
                        &pi_agent_core::default_memory_store_path(),
                        &self.local_memories,
                    );
                }
            }
        }

        if self.session.id == session_id {
            self.status_message = status_text.clone();
            self.run_error = self
                .task_states
                .get(session_id)
                .and_then(|s| s.error.clone());
        } else {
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
        if self.ai_review_session_id.as_deref() == Some(session_id) {
            self.ai_review_session_id = None;
            if !was_stopped && existing_error.is_none() {
                if let Some(target_session) = self.session_ref(session_id) {
                    let reply = target_session
                        .messages
                        .iter()
                        .rev()
                        .find(|m| m.role == pi_agent_core::Role::Assistant && !m.content.trim().is_empty())
                        .map(|m| m.content.as_str())
                        .unwrap_or("");
                    let findings = pi_agent_core::parse_ai_review_findings(reply);
                    self.ai_review_notice = if self.language == Language::Chinese {
                        format!("AI 结构化审查完成，发现 {} 条问题", findings.len())
                    } else {
                        format!("Structured AI review complete: {} finding(s)", findings.len())
                    };
                    self.ai_review_findings = findings;
                    self.right_panel_tab = RightPanelTab::Diff;
                    self.review_visible = true;
                }
            }
        }

        if let Some((auto_id, auto_name)) = automation_source {
            let now_secs = desktop_state::now();
            let started_at = self
                .automation_run_starts
                .remove(session_id)
                .unwrap_or(now_secs);
            let duration_secs = now_secs.saturating_sub(started_at);
            if let Some(job) = self.automations.iter_mut().find(|a| a.id == auto_id) {
                job.last_run_at = Some(now_secs);
                job.last_status = Some(status_text.clone());
            }
            if let Some(session_snap) = self.session_ref(session_id).cloned() {
                let summary = session_snap
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.role == pi_agent_core::Role::Assistant && !m.content.trim().is_empty())
                    .map(|m| m.content.chars().take(180).collect::<String>())
                    .unwrap_or_else(|| status_text.clone());
                let run_status = if existing_error.is_some() {
                    "failed".to_string()
                } else if was_stopped {
                    "stopped".to_string()
                } else {
                    "completed".to_string()
                };
                let usage_est = pi_agent_core::compact::estimate_context_usage(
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
                    .filter(|m| m.role != pi_agent_core::Role::Assistant)
                    .map(|m| m.content.chars().count() as u64 / 4)
                    .sum::<u64>();
                let output_tokens = (usage_est.estimated_tokens as u64).saturating_sub(input_tokens);
                self.automation_runs.insert(
                    0,
                    desktop_state::AutomationRunRecord {
                        id: desktop_state::new_id(),
                        automation_id: auto_id.clone(),
                        automation_name: auto_name.clone(),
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
                    },
                );
                if self.automation_runs.len() > 100 {
                    self.automation_runs.truncate(100);
                }
                self.automation_inbox.insert(
                    0,
                    desktop_state::AutomationInboxItem {
                        id: desktop_state::new_id(),
                        automation_id: auto_id,
                        automation_name: auto_name,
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
                if self.automation_inbox.len() > 100 {
                    self.automation_inbox.truncate(100);
                }
            }
        }

        self.sync_active_run_view();
        if let Some(s) = self.session_ref(session_id) {
            let _ = pi_agent_core::save_shared_session(
                &pi_agent_core::default_shared_sessions_dir(),
                s,
            );
        }
        self.audit_entries =
            pi_agent_core::read_audit_entries(&pi_agent_core::default_audit_log_path(), 120);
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
        if let Some(ref mut arena) = self.active_arena {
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
                    cand.diff_summary = session_diff_summary.clone();
                }
            }
        }
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        if self
            .task_states
            .get(session_id)
            .is_some_and(|s| s.error.is_none())
        {
            let next_follow_up = self
                .follow_up_queues
                .get_mut(session_id)
                .and_then(|q| {
                    q.iter()
                        .position(|item| item.mode == desktop_state::QueuedPromptMode::AfterTurn)
                        .map(|idx| q.remove(idx).text)
                });
            if let Some(prompt) = next_follow_up.or_else(|| {
                self.task_states
                    .entry(session_id.to_string())
                    .or_default()
                    .next_prompt()
            }) {
                self.submit_prompt_for_session(
                    session_id.to_string(),
                    prompt,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    cx,
                );
            }
        }
        if self.review_visible && self.session.id == session_id {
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
            self.automation_inbox
                .iter()
                .filter(|i| i.unread && i.status == "failed")
                .count(),
            self.update_info
                .as_ref()
                .filter(|u| u.has_update)
                .map(|u| u.latest_version.as_str()),
        );
        self.native_tray.update_status(
            self.active_runs.len(),
            self.active_runs
                .values()
                .filter(|r| r.pending_approval.is_some())
                .count(),
        );
        if self.preferences.tts_on_completion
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
            crate::notifications::speak_completion_summary(&format!(
                "Completed: {title}"
            ));
        }
        if self.preferences.gist_sync.enabled && self.preferences.gist_sync.auto_sync {
            self.gist_sync_dirty_at = Some(desktop_state::now());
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
        run.status_message = working_label;
        let mut should_persist = false;
        if decision == pi_agent_core::ToolApprovalDecision::AllowForSession {
            self.session_always_approved_tools
                .entry(session_id.to_string())
                .or_default()
                .insert(pending.approval_key.clone());
        } else if let pi_agent_core::ToolApprovalDecision::AllowWithRule { ref pattern, scope } =
            decision
        {
            let new_rule = pi_agent_core::ApprovalRule {
                id: desktop_state::new_id(),
                tool: pending.call.name.clone(),
                pattern: pattern.clone(),
                action: pi_agent_core::ApprovalRuleAction::Allow,
                scope,
                enabled: true,
                source: pi_agent_core::ApprovalRuleSource::Local,
            };
            match scope {
                pi_agent_core::ApprovalRuleScope::Global => self.approval_rules.push(new_rule),
                pi_agent_core::ApprovalRuleScope::Project => {
                    self.project_approval_rules.push(new_rule)
                }
            }
            should_persist = true;
        }
        if let Some(tx) = pending.responder.take() {
            let _ = tx.send(decision);
        }
        if should_persist {
            self.persist_active_session();
        }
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
                let multi = pending
                    .questions
                    .get(q_idx)
                    .is_some_and(|q| q.multi_select);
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
        let custom_note = self.user_question_input.read(cx).value().trim().to_string();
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
            let _ = tx.send(pi_agent_core::UserQuestionResponse {
                answers,
                cancelled: false,
            });
        }
        self.user_question_input
            .update(cx, |input, cx| input.clean(window, cx));
        self.sync_active_run_view();
        cx.notify();
    }

    pub(crate) fn cancel_user_question(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let working_label: String = self.tr("正在执行", "Working").into();
        if let Some(run) = self.active_runs.get_mut(session_id) {
            if let Some(mut pending) = run.pending_question.take() {
                if let Some(tx) = pending.responder.take() {
                    let _ = tx.send(pi_agent_core::UserQuestionResponse {
                        answers: Vec::new(),
                        cancelled: true,
                    });
                }
            }
            run.status_message = working_label;
        }
        self.sync_active_run_view();
        cx.notify();
    }

    fn expand_virtual_mentions_in_prompt(&self, session_id: &str, prompt: &str) -> String {
        let ws = self.session_workspace_dir(session_id);
        let mut blocks = Vec::new();

        // 1. Always include Pinned Workspace Context Files when configured.
        if !self.project_overrides.pinned_files.is_empty() {
            let mut pin_parts = Vec::new();
            for rel in self.project_overrides.pinned_files.iter().take(6) {
                if let Some(safe) = crate::review::workspace_relative_path(&ws, rel) {
                    if let Ok(content) = crate::file_browser::read_preview_file(&ws, &safe, 16_384) {
                        let snippet: String = content.chars().take(4000).collect();
                        pin_parts.push(format!("#### `{safe}`\n```\n{}\n```", snippet.trim()));
                    }
                }
            }
            if !pin_parts.is_empty() {
                blocks.push(format!(
                    "[Pinned Context Files]:\n{}",
                    pin_parts.join("\n\n")
                ));
            }
        }

        // 2. Scan for `@doc:<slug>` and `@agent:<name>` references.
        let docs_dir = pi_agent_core::default_docs_cache_dir();
        let home = pi_agent_core::workspace_context::user_home_dir();
        let extra_agent_dirs = self.active_plugin_agent_dirs();
        let (subagents, _) =
            pi_agent_core::workspace_context::discover_subagent_profiles_with_extra_dirs(
                &ws,
                home.as_deref(),
                &extra_agent_dirs,
            );
        for tok in prompt.split_whitespace() {
            let clean_tok = tok.trim_end_matches([',', '.', ':', ';']);
            if let Some(slug) = clean_tok.strip_prefix("@doc:") {
                if !slug.trim().is_empty() {
                    match pi_agent_core::doc_cache::load_cached_doc_text(&docs_dir, slug, 8000) {
                        Ok(doc_text) => blocks.push(format!(
                            "[@doc:{slug} — Cached Web Documentation]:\n```text\n{}\n```",
                            doc_text.trim()
                        )),
                        Err(err) => blocks.push(format!("[@doc:{slug} unavailable: {err}]")),
                    }
                }
            } else if let Some(sym_spec) = clean_tok.strip_prefix("@sym:") {
                let mut parts = sym_spec.splitn(3, ':');
                if let (Some(fpath), Some(line_str)) = (parts.next(), parts.next()) {
                    if let Ok(line_num) = line_str.parse::<usize>() {
                        if let Some(snippet) =
                            crate::workbench::mentions::resolve_symbol_mention_snippet(
                                &ws, fpath, line_num,
                            )
                        {
                            blocks.push(snippet);
                        }
                    }
                }
            } else if let Some(agent_name) = clean_tok.strip_prefix("@agent:") {
                if let Some(profile) = subagents
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(agent_name.trim()))
                {
                    let tools_line = profile
                        .tools
                        .as_ref()
                        .map(|t| format!("\nAllowed tools: {}", t.join(", ")))
                        .unwrap_or_default();
                    blocks.push(format!(
                        "[@agent:{} — Subagent Profile Instructions]:{}\n{}",
                        profile.name, tools_line, profile.system_prompt
                    ));
                }
            }
        }

        let found = crate::workbench::mentions::extract_virtual_mentions_from_prompt(prompt);
        for tok in found {
            match tok {
                "@diff" => {
                    let diff_out = std::process::Command::new("git")
                        .args(["diff", "HEAD"])
                        .current_dir(&ws)
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                        .unwrap_or_default();
                    let snippet: String = diff_out.chars().take(8000).collect();
                    blocks.push(format!(
                        "[@diff — Workspace Git Diff]:\n```diff\n{}\n```",
                        if snippet.trim().is_empty() {
                            "(working tree clean)"
                        } else {
                            snippet.trim()
                        }
                    ));
                }
                "@commit" => {
                    let log_out = std::process::Command::new("git")
                        .args(["log", "-n", "8", "--stat"])
                        .current_dir(&ws)
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                        .unwrap_or_default();
                    let snippet: String = log_out.chars().take(6000).collect();
                    blocks.push(format!("[@commit — Recent Commits]:\n```text\n{}\n```", snippet.trim()));
                }
                "@pr" => {
                    let summary = crate::github::list_open_prs(&ws, &self.preferences.proxy)
                        .map(|prs| {
                            prs.into_iter()
                                .take(5)
                                .map(|p| {
                                    format!(
                                        "- #{} {} ({} -> {}, {})",
                                        p.number, p.title, p.head_ref, p.base_ref, p.checks_summary
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_else(|e| format!("(gh pr unavailable: {e})"));
                    blocks.push(format!("[@pr — Open GitHub PRs]:\n{summary}"));
                }
                "@issue" => {
                    let summary = crate::github::list_open_issues(&ws, &self.preferences.proxy)
                        .map(|issues| {
                            issues
                                .into_iter()
                                .take(5)
                                .map(|i| format!("- #{} {} ({})", i.number, i.title, i.author))
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_else(|e| format!("(gh issue unavailable: {e})"));
                    blocks.push(format!("[@issue — Open GitHub Issues]:\n{summary}"));
                }
                "@terminal" => {
                    let term_text = self
                        .pty_manager
                        .active_tab()
                        .map(|tab| tab.tail_plain_text(80))
                        .unwrap_or_else(|| "(no active PTY terminal output)".into());
                    blocks.push(format!("[@terminal — Recent PTY Output]:\n```text\n{term_text}\n```"));
                }
                "@docs" => {
                    let entries = pi_agent_core::doc_cache::list_cached_docs(&docs_dir);
                    if entries.is_empty() {
                        blocks.push("[@docs — No cached web docs yet; add URLs in Settings -> Agent Capabilities]".into());
                    } else {
                        let mut parts = Vec::new();
                        for entry in entries.into_iter().take(4) {
                            let excerpt = pi_agent_core::doc_cache::load_cached_doc_text(
                                &docs_dir,
                                &entry.slug,
                                2500,
                            )
                            .unwrap_or_default();
                            parts.push(format!(
                                "#### @doc:{} ({})\nSource: {}\n```text\n{}\n```",
                                entry.slug,
                                entry.title,
                                entry.url,
                                excerpt.trim()
                            ));
                        }
                        blocks.push(format!("[@docs — Cached Web Documentation]:\n{}", parts.join("\n\n")));
                    }
                }
                "@problems" => {
                    let diags = self
                        .lsp_manager
                        .as_ref()
                        .map(|m| m.cached_diagnostics_snapshot())
                        .unwrap_or_default();
                    if diags.is_empty() {
                        blocks.push("[@problems — Cached LSP Diagnostics]: (no active errors/warnings cached)".into());
                    } else {
                        let summary: Vec<String> = diags
                            .into_iter()
                            .take(40)
                            .map(|d| {
                                format!(
                                    "- [{}] {}:{}:{}: {}",
                                    d.severity, d.file, d.line, d.col, d.message
                                )
                            })
                            .collect();
                        blocks.push(format!(
                            "[@problems — Cached LSP Diagnostics ({} shown)]:\n{}",
                            summary.len(),
                            summary.join("\n")
                        ));
                    }
                }
                _ => {}
            }
        }

        // 4. Scan for `@folder:<rel_path>` mentions safely inside the workspace.
        for raw_folder in crate::workbench::mentions::extract_prefixed_mentions(prompt, "@folder:")
            .into_iter()
            .take(4)
        {
            if let Some(rel) = crate::review::workspace_relative_path(&ws, &raw_folder) {
                let target_dir = ws.join(&rel);
                if target_dir.is_dir() {
                    let listing = collect_bounded_folder_listing(&target_dir, &ws, 120);
                    blocks.push(format!(
                        "[@folder:{} — Workspace Directory Listing ({} item(s))]:\n```text\n{}\n```",
                        rel,
                        listing.len(),
                        if listing.is_empty() {
                            "(empty directory)".to_string()
                        } else {
                            listing.join("\n")
                        }
                    ));
                }
            }
        }

        // 5. Scan for `@url:<http(s)://...>` mentions and fetch clean text on the Tokio runtime.
        let url_targets: Vec<String> =
            crate::workbench::mentions::extract_prefixed_mentions(prompt, "@url:")
                .into_iter()
                .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                .take(3)
                .collect();
        for url in url_targets {
            let proxy_cfg = self.preferences.proxy.clone();
            let cache_dir = docs_dir.clone();
            let url_clone = url.clone();
            let fetched = self.runtime.block_on(async move {
                tokio::time::timeout(
                    std::time::Duration::from_secs(6),
                    pi_agent_core::doc_cache::fetch_and_cache_doc(
                        &url_clone,
                        None,
                        &cache_dir,
                        &proxy_cfg,
                    ),
                )
                .await
            });
            match fetched {
                Ok(Ok(entry)) => {
                    let excerpt = pi_agent_core::doc_cache::load_cached_doc_text(
                        &docs_dir,
                        &entry.slug,
                        6000,
                    )
                    .unwrap_or_default();
                    blocks.push(format!(
                        "[@url:{} — {}]:\n```text\n{}\n```",
                        url,
                        entry.title,
                        excerpt.trim()
                    ));
                }
                Ok(Err(err)) => {
                    blocks.push(format!("[@url:{} — Fetch failed: {}]", url, err));
                }
                Err(_) => {
                    blocks.push(format!("[@url:{} — Fetch timed out after 6s]", url));
                }
            }
        }
        if blocks.is_empty() {
            prompt.to_string()
        } else {
            format!("{prompt}\n\n---\n{}", blocks.join("\n\n"))
        }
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
            if let Some(mut pending_q) = run.pending_question.take() {
                if let Some(tx) = pending_q.responder.take() {
                    let _ = tx.send(pi_agent_core::UserQuestionResponse {
                        answers: Vec::new(),
                        cancelled: true,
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
            let images = self.session.messages[last]
                .images
                .clone()
                .unwrap_or_default();
            self.submit_prompt_with_attachments(prompt, skills, files, images, cx);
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
        if !matches!(call.name.as_str(), "write_file" | "edit_file" | "apply_patch") {
            return;
        }
        let paths: Vec<String> = if call.name == "apply_patch" {
            call.arguments
                .get("patch")
                .or_else(|| call.arguments.get("input"))
                .and_then(|v| v.as_str())
                .map(pi_agent_core::extract_patch_paths)
                .unwrap_or_default()
        } else {
            call.arguments
                .get("path")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .into_iter()
                .collect()
        };
        if paths.is_empty() {
            return;
        }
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
        for path in paths {
            if !record.files.iter().any(|existing| existing.path == path) {
                if let Ok(baseline) =
                    pi_agent_core::rewind::capture_file_baseline(&self.workspace_dir, &path)
                {
                    record.files.push(baseline);
                }
            }
        }
    }

    fn record_tool_diff_for_session(&mut self, session_id: &str, call_id: &str, name: &str) {
        if !matches!(name, "write_file" | "edit_file" | "apply_patch") {
            return;
        }
        let paths: Vec<String> = self
            .session_ref(session_id)
            .and_then(|session| {
                session.messages.iter().rev().find_map(|msg| {
                    let call = msg.tool_calls.as_ref()?.iter().find(|c| c.id == call_id)?;
                    if name == "apply_patch" {
                        call.arguments
                            .get("patch")
                            .or_else(|| call.arguments.get("input"))
                            .and_then(|v| v.as_str())
                            .map(pi_agent_core::extract_patch_paths)
                    } else {
                        call.arguments
                            .get("path")
                            .and_then(|v| v.as_str())
                            .map(|s| vec![s.trim().to_string()])
                    }
                })
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if paths.is_empty() {
            return;
        }
        let Some(turn_id) = self.active_user_turn_id_for_session(session_id) else {
            return;
        };
        let state = self.task_states.entry(session_id.to_string()).or_default();
        for path in paths {
            let counts = state
                .rewind_records
                .get_mut(&turn_id)
                .and_then(|record| record.files.iter_mut().find(|f| f.path == path))
                .and_then(|baseline| {
                    pi_agent_core::rewind::record_after_state(&self.workspace_dir, baseline)
                        .ok()
                        .flatten()
                });
            let changes = state.file_changes.entry(turn_id.clone()).or_default();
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

        let rewind_root = self.active_workspace_dir();
        match pi_agent_core::rewind::rewind_turn(&rewind_root, &record, false) {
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

fn collect_bounded_folder_listing(
    target_dir: &std::path::Path,
    workspace_root: &std::path::Path,
    max_entries: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![target_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).collect();
        children.sort();
        for p in children {
            if out.len() >= max_entries {
                return out;
            }
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(name, ".git" | "target" | "node_modules" | ".next" | "dist") {
                continue;
            }
            let rel = p
                .strip_prefix(workspace_root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if p.is_dir() {
                out.push(format!("{rel}/"));
                stack.push(p);
            } else {
                let bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                out.push(format!("{rel} ({bytes} B)"));
            }
        }
    }
    out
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
