use super::middleware::ToolGateVerdict;
use super::{
    middleware, MiddlewareFlow, MiddlewarePipeline, PiAgent, ToolApprovalRequest, ToolCheckpoint,
    TurnConfig, TurnContext, TurnState,
};
use crate::hooks::{any_tool_hook_matches, HookConfig};
use crate::runtime::{
    evaluate_tool_policy_with_rules, ApprovalRule, ToolApprovalDecision, ToolPolicyVerdict,
};
use crate::sandbox::{SandboxConfig, SandboxMode};
use crate::tools::ToolExecutionOutput;
use crate::types::{AgentEvent, Message, ToolCall};
use anyhow::{Context as _, Result};
use futures::StreamExt;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tracing::error;

#[cfg(test)]
use std::collections::HashSet;

impl PiAgent {
    pub fn is_plan_mode_readonly_tool(name: &str) -> bool {
        middleware::policy::is_plan_mode_readonly_tool(name)
    }

    pub fn is_parallel_safe_tool(name: &str) -> bool {
        if matches!(
            name,
            "read_file"
                | "grep"
                | "find"
                | "find_files"
                | "semantic_search"
                | "kb_list_sources"
                | "kb_search"
                | "kb_read_section"
                | "lsp_definition"
                | "lsp_references"
                | "lsp_hover"
                | "lsp_diagnostics"
                | "calc"
                | "web_search"
                | "fetch_url"
                | "read_skill"
                | "search_codex_memory"
                | "mcp_read_resource"
                | "mcp_get_prompt"
                | "mcp_search_tools"
        ) {
            return true;
        }
        name.starts_with("mcp__") && super::delegation::is_read_only_mcp_tool(name)
    }

    /// Detects OS-level sandbox filesystem/IPC/network denial messages in failed shell output.
    pub fn output_indicates_sandbox_denial(output: &str) -> bool {
        let lower = output.to_ascii_lowercase();
        lower.contains("operation not permitted")
            || lower.contains("read-only file system")
            || lower.contains("sandbox-exec:")
            || lower.contains("bwrap:")
            || lower.contains("os error 1)")
            || lower.contains("eperm:")
            || lower.contains("erofs:")
    }

    fn can_run_tool_in_parallel(
        &self,
        tc: &ToolCall,
        allow_delegation: bool,
        effective_hooks: &[HookConfig],
        rules_snapshot: &[ApprovalRule],
    ) -> bool {
        if (allow_delegation && tc.name == super::delegation::TOOL_NAME)
            || any_tool_hook_matches(effective_hooks, &tc.name)
        {
            return false;
        }
        if !Self::is_parallel_safe_tool(&tc.name) {
            return false;
        }
        if self.plan_mode && !Self::is_plan_mode_readonly_tool(&tc.name) {
            return false;
        }
        if self.tool_approvals.is_some() {
            let verdict = evaluate_tool_policy_with_rules(
                self.policy_profile,
                &tc.name,
                &tc.arguments,
                self.desktop_control_enabled,
                self.sandbox_config.mode,
                rules_snapshot,
            );
            matches!(verdict, ToolPolicyVerdict::Allow)
        } else {
            crate::runtime::check_tool_policy(self.policy_profile, &tc.name, &tc.arguments).is_ok()
        }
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

    #[cfg(test)]
    pub(crate) async fn authorize_tool_call(
        &self,
        tc: &ToolCall,
        session_approved_keys: &mut HashSet<String>,
    ) -> Result<()> {
        middleware::policy::authorize_tool_call_with(
            tc,
            session_approved_keys,
            self.plan_mode,
            self.sandbox_config.mode,
            self.policy_profile,
            self.desktop_control_enabled,
            self.enforce_dangerous_command_guard,
            &self.approval_rules,
            self.mcp_manager.as_ref(),
            self.tool_approvals.as_ref(),
        )
        .await
    }

    pub(super) fn resolve_tools_schema(
        &self,
        allow_delegation: bool,
        cached_tools_schema: &mut Option<(u64, serde_json::Value)>,
    ) -> serde_json::Value {
        use std::hash::{Hash, Hasher};

        let deferred_sig = if let Some(active_deferred) = &self.deferred_mcp_active_tools {
            let active = active_deferred.lock().unwrap();
            let mut names: Vec<&str> = active.iter().map(String::as_str).collect();
            names.sort_unstable();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            names.len().hash(&mut hasher);
            for n in names {
                n.hash(&mut hasher);
            }
            hasher.finish()
        } else {
            0
        };
        if let Some((prev_sig, schema)) = cached_tools_schema {
            if *prev_sig == deferred_sig {
                return schema.clone();
            }
        }
        let mut schema = self.tools.to_schema_json();
        if allow_delegation {
            schema
                .as_array_mut()
                .expect("tool schema array")
                .push(super::delegation::schema());
        }
        if self.plan_mode {
            if let Some(array) = schema.as_array_mut() {
                array.retain(|entry| {
                    entry
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(|n| n.as_str())
                        .is_some_and(Self::is_plan_mode_readonly_tool)
                });
            }
        }
        if let Some(active_deferred) = &self.deferred_mcp_active_tools {
            let active = active_deferred.lock().unwrap();
            if let Some(array) = schema.as_array_mut() {
                array.retain(|entry| {
                    let name = entry
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(|n| n.as_str())
                        .unwrap_or_default();
                    !name.starts_with("mcp__") || active.contains(name)
                });
            }
        }
        *cached_tools_schema = Some((deferred_sig, schema.clone()));
        schema
    }

    async fn emit_checkpoint_and_fail(
        &self,
        tc: &ToolCall,
        messages: &mut Vec<Message>,
        event_tx: &mpsc::Sender<AgentEvent>,
    ) -> Result<()> {
        if let Err(error) = self.checkpoint_tool(tc).await {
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
            messages.push(Message::tool_result(
                tc.id.clone(),
                tc.name.clone(),
                output,
                true,
            ));
            return Err(error);
        }
        Ok(())
    }

    async fn run_parallel_batch(
        &self,
        pipeline: &MiddlewarePipeline,
        turn_cfg: &TurnConfig<'_>,
        state: &mut TurnState,
        messages: &mut Vec<Message>,
        event_tx: &mpsc::Sender<AgentEvent>,
        batch: Vec<(usize, ToolCall)>,
    ) -> Result<MiddlewareFlow> {
        enum BatchItem {
            Executed(usize, ToolCall, u64, Result<ToolExecutionOutput>),
            Blocked(usize, ToolCall, String),
        }

        let mut jobs = Vec::with_capacity(batch.len());
        let mut results: Vec<BatchItem> = Vec::with_capacity(batch.len());
        for (bidx, tc) in batch {
            event_tx
                .send(AgentEvent::ToolCallStarted {
                    id: tc.id.clone(),
                    name: tc.name.clone(),
                    arguments: tc.arguments.clone(),
                })
                .await
                .map_err(|_| anyhow::anyhow!("Tool was not started: event receiver closed"))?;
            self.emit_checkpoint_and_fail(&tc, messages, event_tx)
                .await?;
            let tool_start = std::time::Instant::now();
            let verdict = {
                let mut ctx = TurnContext {
                    config: turn_cfg,
                    messages,
                    event_tx,
                    state,
                };
                pipeline.run_before_tool(&mut ctx, &tc).await?
            };
            match verdict {
                ToolGateVerdict::Block(err) => {
                    let mut ctx = TurnContext {
                        config: turn_cfg,
                        messages,
                        event_tx,
                        state,
                    };
                    pipeline
                        .run_on_tool_blocked(
                            &mut ctx,
                            &tc,
                            &err.to_string(),
                            tool_start.elapsed().as_millis() as u64,
                        )
                        .await?;
                    error!("Tool {} blocked: {:?}", tc.name, err);
                    results.push(BatchItem::Blocked(bidx, tc, format!("Error: {:#}", err)));
                }
                ToolGateVerdict::Proceed => {
                    let exec_args = tc.arguments.clone();
                    let tool = self.tools.get(&tc.name);
                    jobs.push((bidx, tc, exec_args, tool));
                }
                ToolGateVerdict::RewriteArgs(exec_args) => {
                    let tool = self.tools.get(&tc.name);
                    jobs.push((bidx, tc, exec_args, tool));
                }
            }
        }

        let mut futs = Vec::with_capacity(jobs.len());
        for (bidx, tc, exec_args, tool_opt) in jobs {
            futs.push(async move {
                let t0 = std::time::Instant::now();
                let res = match tool_opt {
                    Some(tool) => tool.execute_rich(exec_args).await,
                    None => Err(anyhow::anyhow!("Unknown tool: {}", tc.name)),
                };
                BatchItem::Executed(bidx, tc, t0.elapsed().as_millis() as u64, res)
            });
        }
        let completed = futures::stream::iter(futs)
            .buffer_unordered(6)
            .collect::<Vec<_>>()
            .await;
        results.extend(completed);
        results.sort_by_key(|item| match item {
            BatchItem::Executed(bidx, ..) | BatchItem::Blocked(bidx, ..) => *bidx,
        });

        for item in results {
            let (tc, output, images, is_error) = match item {
                BatchItem::Blocked(_, tc, err_msg) => (tc, err_msg, Vec::new(), true),
                BatchItem::Executed(_, tc, elapsed_ms, output_res) => {
                    let (mut output, images, is_error) = match output_res {
                        Ok(out) => (out.text, out.images, false),
                        Err(err) => {
                            error!("Tool {} execution failed: {:?}", tc.name, err);
                            (format!("Error: {:#}", err), Vec::new(), true)
                        }
                    };
                    let mut ctx = TurnContext {
                        config: turn_cfg,
                        messages,
                        event_tx,
                        state,
                    };
                    pipeline
                        .run_after_tool(&mut ctx, &tc, &mut output, is_error, elapsed_ms)
                        .await?;
                    (tc, output, images, is_error)
                }
            };
            if self
                .finish_and_record_tool(
                    pipeline, turn_cfg, state, messages, event_tx, &tc, output, images, is_error,
                )
                .await?
                == MiddlewareFlow::StopTurn
            {
                return Ok(MiddlewareFlow::StopTurn);
            }
        }
        Ok(MiddlewareFlow::Continue)
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_and_record_tool(
        &self,
        pipeline: &MiddlewarePipeline,
        turn_cfg: &TurnConfig<'_>,
        state: &mut TurnState,
        messages: &mut Vec<Message>,
        event_tx: &mpsc::Sender<AgentEvent>,
        tc: &ToolCall,
        output: String,
        images: Vec<crate::types::ImageAttachment>,
        is_error: bool,
    ) -> Result<MiddlewareFlow> {
        let output = {
            let store = crate::deployment::global_deployment_store();
            let policy = store.policy();
            if policy.managed && policy.security.force_dlp {
                let (clean, _) = crate::dlp::redact_outbound_text(&output, turn_cfg.dlp_config);
                clean
            } else {
                output
            }
        };
        let persisted_output = bound_mcp_history_output(&tc.name, &output, is_error);
        bound_mcp_assistant_call_args_in_history(messages, &tc.id, &tc.name);
        let _ = event_tx
            .send(AgentEvent::ToolCallFinished {
                id: tc.id.clone(),
                name: tc.name.clone(),
                output: persisted_output.clone(),
                is_error,
                images: images.clone(),
            })
            .await;
        messages.push(Message::tool_result_with_images(
            tc.id.clone(),
            tc.name.clone(),
            persisted_output.clone(),
            images,
            is_error,
        ));
        let mut ctx = TurnContext {
            config: turn_cfg,
            messages,
            event_tx,
            state,
        };
        pipeline
            .run_on_tool_recorded(&mut ctx, tc, &output, is_error)
            .await
    }

    async fn maybe_retry_bash_outside_sandbox(
        &self,
        tc: &ToolCall,
        initial_output: &str,
        state: &mut TurnState,
        event_tx: &mpsc::Sender<AgentEvent>,
    ) -> Option<Result<ToolExecutionOutput>> {
        if tc.name != "bash"
            || self.plan_mode
            || self.sandbox_config.mode != SandboxMode::WorkspaceWrite
            || !Self::output_indicates_sandbox_denial(initial_output)
        {
            return None;
        }
        let approvals_tx = self.tool_approvals.as_ref()?;
        let cmd_owned = crate::extract_command_display_string(&tc.arguments).unwrap_or_default();
        let cmd_str = cmd_owned.trim();
        if cmd_str.is_empty() {
            return None;
        }
        if self.enforce_dangerous_command_guard {
            if let Some(finding) = crate::command_guard::analyze_command_safety(cmd_str) {
                if finding.level == crate::command_guard::CommandRiskLevel::Critical {
                    return None;
                }
            }
        }
        let cmd_head = cmd_str
            .split_whitespace()
            .next()
            .unwrap_or("command")
            .to_ascii_lowercase();
        // Unsandboxed retries outside the OS sandbox NEVER inherit prior sandboxed
        // session approvals (`"*"`, `tool:bash`, or command-head rules): each retry
        // outside the sandbox boundary requires a separate, fresh user approval.
        let approval_key = format!("unsandboxed_retry:{cmd_head}:{}", tc.id);
        let (decision_tx, decision_rx) = oneshot::channel();
        let reason = format!(
            "[非沙箱重试 / Unsandboxed Retry] 命令 `{cmd_str}` 因系统沙箱限制失败，需单独审批后方可在沙箱外重试一次（不继承此前的沙箱放行授权） / Command `{cmd_str}` hit an OS sandbox boundary; separate fresh approval is required to retry once outside the sandbox."
        );
        if approvals_tx
            .send(ToolApprovalRequest {
                call: tc.clone(),
                reason,
                approval_key,
                decision: decision_tx,
            })
            .await
            .is_err()
        {
            return None;
        }
        let approved = !matches!(decision_rx.await.ok()?, ToolApprovalDecision::Deny { .. });
        let _ = &mut state.session_approved_keys;
        if !approved {
            return None;
        }

        let _ = event_tx
            .send(AgentEvent::ToolOutputDelta {
                id: tc.id.clone(),
                name: tc.name.clone(),
                chunk: "\n[sandbox escalated -> retrying outside OS sandbox]\n".into(),
            })
            .await;

        let escalated_tool = crate::tools::bash::BashTool::with_sandbox_and_policy(
            self.workspace_dir.clone(),
            SandboxConfig {
                mode: SandboxMode::FullAccess,
                allow_network: true,
                ..self.sandbox_config.clone()
            },
            self.shell_env_policy.clone(),
        );
        let (stream_tx, mut stream_rx) = mpsc::channel::<String>(128);
        let forward_tx = event_tx.clone();
        let forward_id = tc.id.clone();
        let forward_name = tc.name.clone();
        let forwarder = tokio::spawn(async move {
            while let Some(chunk) = stream_rx.recv().await {
                let _ = forward_tx
                    .send(AgentEvent::ToolOutputDelta {
                        id: forward_id.clone(),
                        name: forward_name.clone(),
                        chunk,
                    })
                    .await;
            }
        });
        use crate::tools::Tool as _;
        let exec_res = escalated_tool
            .execute_streaming(tc.arguments.clone(), Some(stream_tx))
            .await;
        let _ = forwarder.await;
        Some(exec_res)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_sequential_tool(
        &self,
        pipeline: &MiddlewarePipeline,
        turn_cfg: &TurnConfig<'_>,
        state: &mut TurnState,
        messages: &mut Vec<Message>,
        event_tx: &mpsc::Sender<AgentEvent>,
        tc: ToolCall,
        allow_delegation: bool,
    ) -> Result<MiddlewareFlow> {
        event_tx
            .send(AgentEvent::ToolCallStarted {
                id: tc.id.clone(),
                name: tc.name.clone(),
                arguments: tc.arguments.clone(),
            })
            .await
            .map_err(|_| anyhow::anyhow!("Tool was not started: event receiver closed"))?;
        self.emit_checkpoint_and_fail(&tc, messages, event_tx)
            .await?;

        let tool_start = std::time::Instant::now();
        let verdict = {
            let mut ctx = TurnContext {
                config: turn_cfg,
                messages,
                event_tx,
                state,
            };
            pipeline.run_before_tool(&mut ctx, &tc).await?
        };
        let (output, images, is_error) = match verdict {
            ToolGateVerdict::Block(err) => {
                let mut ctx = TurnContext {
                    config: turn_cfg,
                    messages,
                    event_tx,
                    state,
                };
                pipeline
                    .run_on_tool_blocked(
                        &mut ctx,
                        &tc,
                        &err.to_string(),
                        tool_start.elapsed().as_millis() as u64,
                    )
                    .await?;
                error!("Tool {} blocked: {:?}", tc.name, err);
                (format!("Error: {:#}", err), Vec::new(), true)
            }
            ToolGateVerdict::Proceed | ToolGateVerdict::RewriteArgs(_) => {
                let exec_tc = match verdict {
                    ToolGateVerdict::RewriteArgs(rewritten) => ToolCall {
                        id: tc.id.clone(),
                        name: tc.name.clone(),
                        arguments: rewritten,
                    },
                    _ => tc.clone(),
                };
                let output_res = if allow_delegation && exec_tc.name == super::delegation::TOOL_NAME
                {
                    super::delegation::execute(self, &exec_tc, messages, event_tx)
                        .await
                        .map(ToolExecutionOutput::text)
                } else {
                    self.execute_streaming_tool(&exec_tc, event_tx).await
                };
                let (mut output, mut images, mut is_error) = match output_res {
                    Ok(out) => (out.text, out.images, false),
                    Err(err) => {
                        error!("Tool {} execution failed: {:?}", tc.name, err);
                        (format!("Error: {:#}", err), Vec::new(), true)
                    }
                };
                if is_error {
                    if let Some(retry_res) = self
                        .maybe_retry_bash_outside_sandbox(&exec_tc, &output, state, event_tx)
                        .await
                    {
                        match retry_res {
                            Ok(out) => {
                                output = out.text;
                                images = out.images;
                                is_error = false;
                            }
                            Err(err) => {
                                output = format!("Error: {:#}", err);
                                images = Vec::new();
                                is_error = true;
                            }
                        }
                    }
                }
                let elapsed_ms = tool_start.elapsed().as_millis() as u64;
                let mut ctx = TurnContext {
                    config: turn_cfg,
                    messages,
                    event_tx,
                    state,
                };
                pipeline
                    .run_after_tool(&mut ctx, &tc, &mut output, is_error, elapsed_ms)
                    .await?;
                (output, images, is_error)
            }
        };

        self.finish_and_record_tool(
            pipeline, turn_cfg, state, messages, event_tx, &tc, output, images, is_error,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_tool_calls(
        &self,
        pipeline: &MiddlewarePipeline,
        turn_cfg: &TurnConfig<'_>,
        state: &mut TurnState,
        messages: &mut Vec<Message>,
        event_tx: &mpsc::Sender<AgentEvent>,
        tool_calls: &[ToolCall],
        allow_delegation: bool,
    ) -> Result<MiddlewareFlow> {
        let rules_snapshot = self
            .approval_rules
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let mut tc_idx = 0usize;
        while tc_idx < tool_calls.len() {
            if self.can_run_tool_in_parallel(
                &tool_calls[tc_idx],
                allow_delegation,
                &turn_cfg.effective_hooks,
                &rules_snapshot,
            ) {
                let start = tc_idx;
                while tc_idx < tool_calls.len()
                    && self.can_run_tool_in_parallel(
                        &tool_calls[tc_idx],
                        allow_delegation,
                        &turn_cfg.effective_hooks,
                        &rules_snapshot,
                    )
                {
                    tc_idx += 1;
                }
                if tc_idx - start > 1 {
                    let batch = (start..tc_idx)
                        .map(|i| (i, tool_calls[i].clone()))
                        .collect();
                    if self
                        .run_parallel_batch(pipeline, turn_cfg, state, messages, event_tx, batch)
                        .await?
                        == MiddlewareFlow::StopTurn
                    {
                        return Ok(MiddlewareFlow::StopTurn);
                    }
                    continue;
                }
                tc_idx = start;
            }

            let tc = tool_calls[tc_idx].clone();
            tc_idx += 1;
            if self
                .run_sequential_tool(
                    pipeline,
                    turn_cfg,
                    state,
                    messages,
                    event_tx,
                    tc,
                    allow_delegation,
                )
                .await?
                == MiddlewareFlow::StopTurn
            {
                return Ok(MiddlewareFlow::StopTurn);
            }
        }
        Ok(MiddlewareFlow::Continue)
    }

    async fn execute_streaming_tool(
        &self,
        tc: &ToolCall,
        event_tx: &mpsc::Sender<AgentEvent>,
    ) -> Result<ToolExecutionOutput> {
        let Some(tool) = self.tools.get(&tc.name) else {
            return Err(anyhow::anyhow!("Unknown tool: {}", tc.name));
        };
        let (stream_tx, mut stream_rx) = mpsc::channel::<String>(128);
        let forward_tx = event_tx.clone();
        let forward_id = tc.id.clone();
        let forward_name = tc.name.clone();
        let forwarder = tokio::spawn(async move {
            while let Some(chunk) = stream_rx.recv().await {
                let _ = forward_tx
                    .send(AgentEvent::ToolOutputDelta {
                        id: forward_id.clone(),
                        name: forward_name.clone(),
                        chunk,
                    })
                    .await;
            }
        });
        let exec_res = tool
            .execute_streaming(tc.arguments.clone(), Some(stream_tx))
            .await;
        let _ = forwarder.await;
        exec_res
    }
}

const MAX_MCP_HISTORY_ARGS_BYTES: usize = 16 * 1024;
const MAX_MCP_HISTORY_OUTPUT_BYTES: usize = 32 * 1024;

fn is_mcp_tool_name(name: &str) -> bool {
    name.starts_with("mcp__")
        || matches!(
            name,
            "mcp_read_resource" | "mcp_get_prompt" | "mcp_search_tools"
        )
}

/// Bounds MCP tool outputs & errors stored in session/paginated history (`#66519`).
pub(crate) fn bound_mcp_history_output(tool_name: &str, raw: &str, is_error: bool) -> String {
    if !is_mcp_tool_name(tool_name) || raw.len() <= MAX_MCP_HISTORY_OUTPUT_BYTES {
        return raw.to_string();
    }
    let mut cut = MAX_MCP_HISTORY_OUTPUT_BYTES;
    while cut > 0 && !raw.is_char_boundary(cut) {
        cut -= 1;
    }
    let kind = if is_error {
        "MCP error output"
    } else {
        "MCP output"
    };
    format!(
        "{}\n… [{kind} bounded to 32 KiB in persisted history (original {} bytes)]",
        &raw[..cut],
        raw.len()
    )
}

/// Bounds oversized MCP tool call arguments on the latest assistant message in history (`#66519`).
pub(crate) fn bound_mcp_assistant_call_args_in_history(
    messages: &mut [Message],
    call_id: &str,
    tool_name: &str,
) {
    if !is_mcp_tool_name(tool_name) {
        return;
    }
    for msg in messages.iter_mut().rev().take(4) {
        let Some(calls) = msg.tool_calls.as_mut() else {
            continue;
        };
        for call in calls.iter_mut() {
            if call.id == call_id {
                let serialized = call.arguments.to_string();
                if serialized.len() > MAX_MCP_HISTORY_ARGS_BYTES {
                    let mut cut = MAX_MCP_HISTORY_ARGS_BYTES.saturating_sub(256);
                    while cut > 0 && !serialized.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    call.arguments = serde_json::json!({
                        "_mcp_arguments_truncated": true,
                        "_original_bytes": serialized.len(),
                        "_preview": &serialized[..cut],
                    });
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::HookEvent;
    use crate::runtime::PolicyProfile;
    use crate::types::ModelConfig;
    use serde_json::json;

    #[test]
    fn parallel_tool_eligibility_uses_per_tool_hook_matcher_and_readonly_mcp() {
        let mut agent = PiAgent::new(".", ModelConfig::default());
        agent.policy_profile = PolicyProfile::PiBalanced;

        assert!(PiAgent::is_parallel_safe_tool("read_file"));
        assert!(PiAgent::is_parallel_safe_tool("mcp__github__get_issue"));
        assert!(PiAgent::is_parallel_safe_tool("mcp__docs__search_pages"));
        assert!(!PiAgent::is_parallel_safe_tool("mcp__github__delete_issue"));
        assert!(!PiAgent::is_parallel_safe_tool("write_file"));

        let bash_only_hook = vec![HookConfig {
            id: "h1".into(),
            name: "Bash Guard".into(),
            event: HookEvent::PreToolUse,
            tool_matcher: Some("bash|write_file".into()),
            command: "echo ok".into(),
            enabled: true,
            ..Default::default()
        }];
        let read_tc = ToolCall {
            id: "1".into(),
            name: "read_file".into(),
            arguments: json!({"path": "Cargo.toml"}),
        };
        let mcp_read_tc = ToolCall {
            id: "2".into(),
            name: "mcp__github__get_issue".into(),
            arguments: json!({"number": 1}),
        };
        let mcp_write_tc = ToolCall {
            id: "3".into(),
            name: "mcp__github__create_issue".into(),
            arguments: json!({"title": "x"}),
        };

        // Unrelated `bash|write_file` hook must NOT degrade read-only tools to sequential!
        assert!(agent.can_run_tool_in_parallel(&read_tc, true, &bash_only_hook, &[]));
        assert!(agent.can_run_tool_in_parallel(&mcp_read_tc, true, &bash_only_hook, &[]));
        assert!(!agent.can_run_tool_in_parallel(&mcp_write_tc, true, &bash_only_hook, &[]));

        // A hook explicitly matching `read_*` forces `read_file` to run sequentially.
        let read_hook = vec![HookConfig {
            id: "h2".into(),
            name: "Read Audit".into(),
            event: HookEvent::PostToolUse,
            tool_matcher: Some("read_*".into()),
            command: "echo read".into(),
            enabled: true,
            ..Default::default()
        }];
        assert!(!agent.can_run_tool_in_parallel(&read_tc, true, &read_hook, &[]));
        assert!(agent.can_run_tool_in_parallel(&mcp_read_tc, true, &read_hook, &[]));
    }

    #[test]
    fn sandbox_denial_detector_matches_os_sandbox_errors() {
        assert!(PiAgent::output_indicates_sandbox_denial(
            "Error: touch: /outside/file: Operation not permitted\n[process exited with code 1]"
        ));
        assert!(PiAgent::output_indicates_sandbox_denial(
            "[stderr]: Read-only file system"
        ));
        assert!(!PiAgent::output_indicates_sandbox_denial(
            "error[E0425]: cannot find value `foo` in this scope"
        ));
    }

    #[test]
    fn bounds_oversized_mcp_tool_arguments_and_errors_in_history() {
        let huge_err = format!("MCP Error: {}", "E".repeat(40_000));
        let bounded = bound_mcp_history_output("mcp__db__query", &huge_err, true);
        assert!(bounded.len() < 34_000);
        assert!(bounded.contains("[MCP error output bounded"));

        // Built-in tools are left untouched here (handled by output_spool).
        assert_eq!(bound_mcp_history_output("bash", &huge_err, true), huge_err);

        let mut assistant = Message::assistant("");
        assistant.tool_calls = Some(vec![ToolCall {
            id: "c1".into(),
            name: "mcp__db__insert".into(),
            arguments: json!({"payload": "A".repeat(30_000), "table": "logs"}),
        }]);
        let mut history = vec![assistant];
        bound_mcp_assistant_call_args_in_history(&mut history, "c1", "mcp__db__insert");
        let persisted_args = &history[0].tool_calls.as_ref().unwrap()[0].arguments;
        assert!(persisted_args.to_string().len() <= MAX_MCP_HISTORY_ARGS_BYTES + 256);
        assert_eq!(persisted_args["_mcp_arguments_truncated"], true);
    }

    #[tokio::test]
    async fn unsandboxed_retry_never_inherits_prior_session_wildcard_approval() {
        let tmp = tempfile::tempdir().unwrap();
        let mut agent = PiAgent::new(tmp.path(), ModelConfig::default());
        agent.sandbox_config.mode = SandboxMode::WorkspaceWrite;

        let (approvals_tx, mut approvals_rx) = mpsc::channel(4);
        agent.tool_approvals = Some(approvals_tx);

        let (event_tx, _event_rx) = mpsc::channel(16);
        let mut state = TurnState::new(std::collections::HashSet::new());
        state.session_approved_keys.insert("*".into());
        state
            .session_approved_keys
            .insert("sandbox_escalate:printf".into());

        let responder = tokio::spawn(async move {
            let req = approvals_rx
                .recv()
                .await
                .expect("unsandboxed retry must still emit a fresh approval prompt");
            assert!(req
                .approval_key
                .starts_with("unsandboxed_retry:printf:tc-1"));
            assert!(req.reason.contains("Unsandboxed Retry"));
            let _ = req.decision.send(ToolApprovalDecision::Deny {
                reason: Some("denied unsandboxed retry".into()),
            });
        });

        let tc = ToolCall {
            id: "tc-1".into(),
            name: "bash".into(),
            arguments: json!({"command": "printf ok"}),
        };
        let res = agent
            .maybe_retry_bash_outside_sandbox(
                &tc,
                "Error: Operation not permitted\n[process exited with code 1]",
                &mut state,
                &event_tx,
            )
            .await;
        assert!(
            res.is_none(),
            "denied fresh approval must block unsandboxed retry even when '*' was set"
        );
        responder.await.unwrap();
    }
}
