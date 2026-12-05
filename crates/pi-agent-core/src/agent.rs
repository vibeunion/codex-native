use anyhow::{Context as _, Result};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tracing::{error, info};

use crate::provider::LlmClient;
use crate::runtime::{PolicyProfile, ToolApprovalDecision, ToolPolicyVerdict};
use crate::skills::SkillRegistry;
use crate::tools::ToolRegistry;
use crate::types::{AgentEvent, Message, ModelConfig, ToolCall};
use crate::AppIdentity;

pub struct ToolCheckpoint {
    pub call: ToolCall,
    pub acknowledgement: oneshot::Sender<Result<()>>,
}

pub struct ToolApprovalRequest {
    pub call: ToolCall,
    pub reason: String,
    pub approval_key: String,
    pub decision: oneshot::Sender<ToolApprovalDecision>,
}

#[derive(Clone)]
pub struct PiAgent {
    pub workspace_dir: PathBuf,
    pub model_config: ModelConfig,
    pub tools: ToolRegistry,
    pub skills: SkillRegistry,
    pub client: LlmClient,
    pub max_iterations: usize,
    /// Upper bound for one delegated specialist, including provider and tools.
    pub delegation_timeout: Duration,
    pub workflow_controls: crate::workflow_control::WorkflowControls,
    /// Desktop hosts acknowledge durable history before a parent tool starts.
    pub tool_checkpoints: Option<mpsc::Sender<ToolCheckpoint>>,
    /// Desktop hosts can pause policy-gated tool calls for interactive user approval.
    pub tool_approvals: Option<mpsc::Sender<ToolApprovalRequest>>,
    /// Pre-approved keys granted for the lifetime of a host session.
    pub preapproved_keys: HashSet<String>,
    /// Master switch controlling whether desktop write actions (`click`, `type_text`, `hotkey`, `focus_app`, `launch_app`) are allowed.
    pub desktop_control_enabled: bool,
    pub policy_profile: PolicyProfile,
}

impl PiAgent {
    pub fn new(workspace_dir: impl Into<PathBuf>, model_config: ModelConfig) -> Self {
        Self::with_profile(workspace_dir, model_config, PolicyProfile::PiBalanced)
    }

    pub fn with_profile(
        workspace_dir: impl Into<PathBuf>,
        model_config: ModelConfig,
        policy_profile: PolicyProfile,
    ) -> Self {
        let ws = workspace_dir.into();
        let tools = ToolRegistry::with_standard_tools(ws.clone());
        let skills = SkillRegistry::with_workspace_skills(&ws);
        Self {
            workspace_dir: ws,
            model_config,
            tools,
            skills,
            client: LlmClient::new(),
            max_iterations: 15,
            delegation_timeout: Duration::from_secs(90),
            workflow_controls: Default::default(),
            tool_checkpoints: None,
            tool_approvals: None,
            preapproved_keys: HashSet::new(),
            desktop_control_enabled: true,
            policy_profile,
        }
    }

    pub fn default_system_prompt(&self) -> String {
        let identity = AppIdentity::from_environment();
        let skills_appendix = self.skills.build_system_prompt_appendix();
        let workspace_instructions = crate::workspace_context::format_instructions_appendix(
            &crate::workspace_context::discover_instructions(&self.workspace_dir),
        );
        let profile_rules = match self.policy_profile {
            PolicyProfile::CodexStrict => {
                "9. Follow structured turn/tool/approval semantics. Never hide a tool action from the host.\n\
                 10. Treat the workspace and approval policy supplied by the host as authoritative."
            }
            PolicyProfile::PiBalanced => {
                "9. Prefer direct progress while keeping destructive actions visible and reviewable."
            }
            PolicyProfile::PiUnrestricted => {
                "9. The user has selected a permissive native profile; still report every tool action and error."
            }
        };
        format!(
            "You are {} ({}), a high-performance, autonomous native AI coding and office assistant.\n\
            Current workspace directory: {}\n\n\
            You have access to native tools for inspecting files, editing code, searching patterns, executing shell commands, high-performance office table/document processing (`office`), scientific computing (`calc`), CDP browser automation (`browser`), and native macOS/Windows desktop & application automation (`desktop`).\n\
            Rules:\n\
            1. Analyze the context before editing. Use read_file to inspect target files.\n\
            2. When modifying files, prefer edit_file for surgical edits, or write_file for new files.\n\
            3. Run shell commands using bash when necessary to build, test, or verify your changes.\n\
            4. For table queries, CSV/TSV processing, Markdown tables, docx extraction, slide generation, and reports, use the native `office` tool.\n\
            5. For mathematical expressions, statistical analysis, linear regression, matrix operations, loan PMT, CAGR, unit conversions, and dates, use the native `calc` tool.\n\
            6. For browser tasks, prefer `browser` (`open` -> `navigate`/`snapshot` -> `click`/`type`) using compact `[e1]` element refs; pass `annotate=true` to `screenshot` when visual Set-of-Mark grounding is needed.\n\
            7. For desktop apps, inspect `list_windows` and `ui_tree` (returns compact `[u1]` IDs) and prefer `click` with `node_id=\"u1\"`, or use `screenshot` with `annotate=true` before falling back to raw coordinates.\n\
            8. Use `todo` to track multi-step plans when executing complex tasks.\n\
            9. Keep responses concise, accurate, and focused on the solution.\n\
            10. Proceed step-by-step until the task is completely finished.\n\
            11. For rich interactive interfaces, approval cards, forms, metrics, charts, or HTML artifacts, output structured ```json-ui code blocks (or <agent-embed>). The desktop host renders them with native GPU acceleration.\n\
            {}\n\
            {}{}",
            identity.agent_name,
            identity.brand_name,
            self.workspace_dir.display(),
            profile_rules,
            skills_appendix,
            workspace_instructions
        )
    }

    pub async fn run_turn(
        &self,
        messages: &mut Vec<Message>,
        event_tx: mpsc::Sender<AgentEvent>,
    ) -> Result<()> {
        self.run_turn_inner(messages, event_tx, true).await
    }

    async fn checkpoint_tool(&self, call: &ToolCall) -> Result<()> {
        let Some(checkpoints) = &self.tool_checkpoints else {
            return Ok(());
        };
        let (acknowledgement, saved) = oneshot::channel();
        checkpoints
            .send(ToolCheckpoint {
                call: call.clone(),
                acknowledgement,
            })
            .await
            .context("Tool was not started: history checkpoint receiver closed")?;
        tokio::time::timeout(Duration::from_secs(30), saved)
            .await
            .context("Tool was not started: history checkpoint timed out")?
            .context("Tool was not started: history checkpoint acknowledgement closed")?
            .context("Tool was not started: history checkpoint failed")
    }

    async fn authorize_tool_call(
        &self,
        tc: &ToolCall,
        session_approved_keys: &mut HashSet<String>,
    ) -> Result<()> {
        let Some(approvals_tx) = &self.tool_approvals else {
            if tc.name == "desktop"
                && !self.desktop_control_enabled
                && crate::runtime::is_desktop_write_action(&tc.arguments)
            {
                return Err(anyhow::anyhow!(
                    "桌面控制写操作已关闭。请在设置中开启「允许桌面控制」。 / Desktop control writes are disabled."
                ));
            }
            return crate::runtime::check_tool_policy(self.policy_profile, &tc.name, &tc.arguments)
                .map_err(|policy_error| anyhow::anyhow!(policy_error));
        };

        match crate::runtime::evaluate_tool_policy_with_options(
            self.policy_profile,
            &tc.name,
            &tc.arguments,
            self.desktop_control_enabled,
        ) {
            ToolPolicyVerdict::Allow => Ok(()),
            ToolPolicyVerdict::Deny { reason } => Err(anyhow::anyhow!(reason)),
            ToolPolicyVerdict::RequireApproval {
                reason,
                approval_key,
            } => {
                if session_approved_keys.contains(&approval_key) {
                    return Ok(());
                }
                let (decision_tx, decision_rx) = oneshot::channel();
                approvals_tx
                    .send(ToolApprovalRequest {
                        call: tc.clone(),
                        reason,
                        approval_key: approval_key.clone(),
                        decision: decision_tx,
                    })
                    .await
                    .map_err(|_| anyhow::anyhow!("Tool approval channel closed"))?;
                match decision_rx.await {
                    Ok(ToolApprovalDecision::AllowOnce) => Ok(()),
                    Ok(ToolApprovalDecision::AllowForSession) => {
                        session_approved_keys.insert(approval_key);
                        Ok(())
                    }
                    Ok(ToolApprovalDecision::Deny { reason }) => {
                        let suffix = reason
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|r| format!(": {r}"))
                            .unwrap_or_default();
                        Err(anyhow::anyhow!("Tool execution denied by user{suffix}"))
                    }
                    Err(_) => Err(anyhow::anyhow!("Tool approval cancelled")),
                }
            }
        }
    }

    // Boxing gives the parent/child call graph a finite future type. Children
    // receive a restricted registry and cannot recursively delegate.
    pub(crate) fn run_turn_inner<'a>(
        &'a self,
        messages: &'a mut Vec<Message>,
        event_tx: mpsc::Sender<AgentEvent>,
        allow_delegation: bool,
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if messages.is_empty() || messages[0].role != crate::types::Role::System {
                messages.insert(0, Message::system(self.default_system_prompt()));
            }

            let mut tools_schema = self.tools.to_schema_json();
            if allow_delegation {
                tools_schema
                    .as_array_mut()
                    .expect("tool schema array")
                    .push(crate::delegation::schema());
            }

            let mut session_approved_keys = self.preapproved_keys.clone();

            for iter in 0..self.max_iterations {
                info!("Agent iteration {}/{}", iter + 1, self.max_iterations);
                crate::compact::microcompact_messages(
                    messages,
                    &crate::compact::MicrocompactConfig::default(),
                );

                let llm_messages = self.expand_messages_with_skills(messages);
                let llm_messages = crate::compact::prune_historical_tool_images(
                    &llm_messages,
                    crate::compact::DEFAULT_KEEP_RECENT_IMAGE_MESSAGES,
                );
                let assistant_msg = self
                    .client
                    .stream_chat(
                        &self.model_config,
                        &llm_messages,
                        Some(tools_schema.clone()),
                        event_tx.clone(),
                    )
                    .await?;

                messages.push(assistant_msg.clone());

                let tool_calls = match &assistant_msg.tool_calls {
                    Some(calls) if !calls.is_empty() => calls.clone(),
                    _ => {
                        // No more tool calls; agent has completed its turn
                        info!("Agent completed turn without pending tool calls");
                        return Ok(());
                    }
                };

                for tc in tool_calls {
                    event_tx
                        .send(AgentEvent::ToolCallStarted {
                            id: tc.id.clone(),
                            name: tc.name.clone(),
                            arguments: tc.arguments.clone(),
                        })
                        .await
                        .map_err(|_| {
                            anyhow::anyhow!("Tool was not started: event receiver closed")
                        })?;

                    if let Err(error) = self.checkpoint_tool(&tc).await {
                        let output = format!("{error:#}");
                        let _ = event_tx
                            .send(AgentEvent::ToolCallFinished {
                                id: tc.id.clone(),
                                name: tc.name.clone(),
                                output: output.clone(),
                                is_error: true,
                                images: Vec::new(),
                            })
                            .await;
                        messages.push(Message::tool_result(tc.id, tc.name, output, true));
                        return Err(error);
                    }

                    let output_res = if let Err(policy_error) = self
                        .authorize_tool_call(&tc, &mut session_approved_keys)
                        .await
                    {
                        Err(policy_error)
                    } else if allow_delegation && tc.name == crate::delegation::TOOL_NAME {
                        crate::delegation::execute(self, &tc, messages, &event_tx)
                            .await
                            .map(crate::tools::ToolExecutionOutput::text)
                    } else if let Some(tool) = self.tools.get(&tc.name) {
                        tool.execute_rich(tc.arguments.clone()).await
                    } else {
                        Err(anyhow::anyhow!("Unknown tool: {}", tc.name))
                    };

                    let (output, images, is_error) = match output_res {
                        Ok(out) => (out.text, out.images, false),
                        Err(err) => {
                            error!("Tool {} execution failed: {:?}", tc.name, err);
                            (format!("Error: {:#}", err), Vec::new(), true)
                        }
                    };

                    let _ = event_tx
                        .send(AgentEvent::ToolCallFinished {
                            id: tc.id.clone(),
                            name: tc.name.clone(),
                            output: output.clone(),
                            is_error,
                            images: images.clone(),
                        })
                        .await;

                    let tool_msg =
                        Message::tool_result_with_images(tc.id, tc.name, output, images, is_error);
                    messages.push(tool_msg);
                }
            }

            anyhow::bail!("Reached maximum iteration limit of {}", self.max_iterations);
        })
    }

    /// Expands attached skill IDs and referenced workspace files on user messages
    /// into full instructions/context for LLM requests without mutating the canonical
    /// persisted message history.
    pub fn expand_messages_with_skills(&self, messages: &[Message]) -> Vec<Message> {
        const MAX_FILE_BYTES: usize = 24 * 1024;
        let canonical_ws = std::fs::canonicalize(&self.workspace_dir).ok();

        messages
            .iter()
            .map(|msg| {
                let mut cloned = msg.clone();
                if cloned.role == crate::types::Role::User {
                    let mut sections = Vec::new();
                    if let Some(skill_ids) = cloned.skills.as_ref().filter(|s| !s.is_empty()) {
                        let snippets: Vec<String> = skill_ids
                            .iter()
                            .map(|id| match self.skills.get(id) {
                                Some(skill) => skill.system_prompt_snippet.clone(),
                                None => format!("- Skill: {id}"),
                            })
                            .collect();
                        sections.push(format!(
                            "[Active Skills — prioritize following these skill instructions for this request:]\n{}",
                            snippets.join("\n\n")
                        ));
                    }

                    if let Some(file_paths) = cloned.files.as_ref().filter(|f| !f.is_empty()) {
                        let file_blocks: Vec<String> = file_paths
                            .iter()
                            .map(|rel_path| {
                                let body = read_workspace_file_snippet(
                                    canonical_ws.as_deref(),
                                    &self.workspace_dir,
                                    rel_path,
                                    MAX_FILE_BYTES,
                                );
                                format!("### File: {rel_path}\n```\n{body}\n```")
                            })
                            .collect();
                        sections.push(format!(
                            "[Referenced Workspace Files:]\n{}",
                            file_blocks.join("\n\n")
                        ));
                    }

                    if !sections.is_empty() {
                        cloned.content = format!(
                            "{}\n\n---\nUser Request:\n{}",
                            sections.join("\n\n"),
                            cloned.content
                        );
                    }
                }
                cloned
            })
            .collect()
    }
}

fn read_workspace_file_snippet(
    canonical_ws: Option<&std::path::Path>,
    workspace_dir: &std::path::Path,
    rel_path: &str,
    max_bytes: usize,
) -> String {
    let rel = std::path::Path::new(rel_path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return "[path outside workspace rejected]".into();
    }
    let Some(ws_root) = canonical_ws else {
        return "[workspace directory unavailable]".into();
    };
    let candidate = workspace_dir.join(rel);
    let Ok(canonical_target) = std::fs::canonicalize(&candidate) else {
        return "[file not found or unreadable — use read_file if needed]".into();
    };
    if !canonical_target.starts_with(ws_root) {
        return "[path outside workspace rejected]".into();
    }
    let Ok(bytes) = std::fs::read(&canonical_target) else {
        return "[binary or unreadable file — use read_file if needed]".into();
    };
    let truncated = bytes.len() > max_bytes;
    let slice = if truncated {
        &bytes[..max_bytes]
    } else {
        &bytes[..]
    };
    match std::str::from_utf8(slice) {
        Ok(text) => {
            if truncated {
                format!("{text}\n[... truncated to 24 KiB — use read_file for remaining content]")
            } else {
                text.to_string()
            }
        }
        Err(err) if truncated && err.valid_up_to() > 0 => {
            let valid = std::str::from_utf8(&slice[..err.valid_up_to()]).unwrap_or("");
            format!("{valid}\n[... truncated to 24 KiB — use read_file for remaining content]")
        }
        Err(_) => "[binary or unreadable file — use read_file if needed]".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_skills_serde_is_backward_compatible() {
        let legacy_json = r#"{"id":"m1","role":"user","content":"hello","timestamp":123}"#;
        let legacy: Message = serde_json::from_str(legacy_json).expect("deserialize legacy");
        assert_eq!(legacy.skills, None);

        let serialized_plain = serde_json::to_string(&Message::user("hi")).expect("serialize");
        assert!(!serialized_plain.contains("\"skills\""));

        let with_skills = Message::user_with_skills(
            "analyze csv",
            vec![
                "office-table-analytics".into(),
                "".into(),
                "office-table-analytics".into(),
                "scientific-stats".into(),
            ],
        );
        assert_eq!(
            with_skills.skills.as_deref(),
            Some(
                &[
                    "office-table-analytics".to_string(),
                    "scientific-stats".to_string()
                ][..]
            )
        );
        let round_trip_json = serde_json::to_string(&with_skills).expect("serialize with skills");
        let restored: Message =
            serde_json::from_str(&round_trip_json).expect("deserialize with skills");
        assert_eq!(restored.skills, with_skills.skills);
        assert_eq!(restored.content, "analyze csv");
    }

    #[test]
    fn expand_messages_with_skills_injects_snippets_only_on_cloned_request() {
        let agent = PiAgent::new(".", ModelConfig::default());
        let plain = Message::user("plain question");
        let skilled = Message::user_with_skills(
            "summarize sales.csv",
            vec!["office-table-analytics".into(), "unknown-skill".into()],
        );
        let history = vec![plain, skilled];

        let expanded = agent.expand_messages_with_skills(&history);

        assert_eq!(history[0].content, "plain question");
        assert_eq!(history[1].content, "summarize sales.csv");
        assert_eq!(expanded[0].content, "plain question");

        let expected_snippet = &agent
            .skills
            .get("office-table-analytics")
            .expect("builtin skill")
            .system_prompt_snippet;
        assert!(expanded[1].content.contains(expected_snippet));
        assert!(expanded[1].content.contains("- Skill: unknown-skill"));
        assert!(expanded[1]
            .content
            .ends_with("User Request:\nsummarize sales.csv"));
    }

    #[test]
    fn expand_messages_with_files_injects_safe_contents_and_rejects_escapes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside_dir = tempfile::tempdir().expect("outside tempdir");
        let outside_file = outside_dir.path().join("secret.txt");
        std::fs::write(&outside_file, "TOP_SECRET").expect("write outside");

        let inside_file = dir.path().join("notes.txt");
        std::fs::write(&inside_file, "hello workspace").expect("write inside");

        let large_file = dir.path().join("large.txt");
        std::fs::write(&large_file, "a".repeat(30 * 1024)).expect("write large");

        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_file, dir.path().join("escape.txt"))
            .expect("create symlink");

        let agent = PiAgent::new(dir.path(), ModelConfig::default());
        let msg = Message::user_with_context(
            "inspect files",
            vec!["office-table-analytics".into()],
            vec![
                "notes.txt".into(),
                "large.txt".into(),
                "../secret.txt".into(),
                "escape.txt".into(),
                "missing.txt".into(),
            ],
        );
        let history = vec![msg];
        let expanded = agent.expand_messages_with_skills(&history);

        assert_eq!(history[0].content, "inspect files");
        let body = &expanded[0].content;
        assert!(body.contains("[Active Skills"));
        assert!(body.contains("[Referenced Workspace Files:]"));
        assert!(body.contains("### File: notes.txt\n```\nhello workspace\n```"));
        assert!(body.contains("truncated to 24 KiB"));
        assert!(
            body.contains("### File: ../secret.txt\n```\n[path outside workspace rejected]\n```")
        );
        #[cfg(unix)]
        assert!(body.contains("### File: escape.txt\n```\n[path outside workspace rejected]\n```"));
        assert!(body.contains("### File: missing.txt"));
        assert!(!body.contains("TOP_SECRET"));
        assert!(body.ends_with("User Request:\ninspect files"));
    }

    #[tokio::test]
    async fn authorize_tool_call_handles_allow_once_session_and_deny() {
        let (tx, mut rx) = mpsc::channel(4);
        let mut agent = PiAgent::new(".", ModelConfig::default());
        agent.policy_profile = PolicyProfile::CodexStrict;
        agent.tool_approvals = Some(tx);
        let mut session_approved = HashSet::new();

        let write_call = ToolCall {
            id: "1".into(),
            name: "write_file".into(),
            arguments: serde_json::json!({"path": "a.txt", "content": "hi"}),
        };
        let bash_call = ToolCall {
            id: "2".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "touch a.txt"}),
        };

        let responder = tokio::spawn(async move {
            let req1 = rx.recv().await.expect("req1");
            assert_eq!(req1.approval_key, "tool:write_file");
            let _ = req1.decision.send(ToolApprovalDecision::AllowOnce);

            let req2 = rx.recv().await.expect("req2");
            assert_eq!(req2.approval_key, "tool:write_file");
            let _ = req2.decision.send(ToolApprovalDecision::AllowForSession);

            let req3 = rx.recv().await.expect("req3");
            assert_eq!(req3.approval_key, "bash:touch");
            let _ = req3.decision.send(ToolApprovalDecision::Deny {
                reason: Some("not needed".into()),
            });
        });

        assert!(agent
            .authorize_tool_call(&write_call, &mut session_approved)
            .await
            .is_ok());
        assert!(agent
            .authorize_tool_call(&write_call, &mut session_approved)
            .await
            .is_ok());
        assert!(agent
            .authorize_tool_call(&write_call, &mut session_approved)
            .await
            .is_ok());
        let err = agent
            .authorize_tool_call(&bash_call, &mut session_approved)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not needed"));
        responder.await.unwrap();
    }
}
