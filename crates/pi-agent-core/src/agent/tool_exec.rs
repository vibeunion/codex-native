use super::middleware::ToolGateVerdict;
use super::{
    middleware, MiddlewareFlow, MiddlewarePipeline, PiAgent, ToolCheckpoint, TurnConfig,
    TurnContext, TurnState,
};
use crate::runtime::{evaluate_tool_policy_with_rules, ApprovalRule, ToolPolicyVerdict};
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
        matches!(
            name,
            "read_file"
                | "grep"
                | "find"
                | "find_files"
                | "semantic_search"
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
        )
    }

    fn can_run_tool_in_parallel(
        &self,
        tc: &ToolCall,
        allow_delegation: bool,
        has_tool_hooks: bool,
        rules_snapshot: &[ApprovalRule],
    ) -> bool {
        if has_tool_hooks || (allow_delegation && tc.name == super::delegation::TOOL_NAME) {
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
                    let tool = self.tools.get(&tc.name);
                    jobs.push((bidx, tc, tool));
                }
            }
        }

        let mut futs = Vec::with_capacity(jobs.len());
        for (bidx, tc, tool_opt) in jobs {
            futs.push(async move {
                let t0 = std::time::Instant::now();
                let res = match tool_opt {
                    Some(tool) => tool.execute_rich(tc.arguments.clone()).await,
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
        let _ = event_tx
            .send(AgentEvent::ToolCallFinished {
                id: tc.id.clone(),
                name: tc.name.clone(),
                output: output.clone(),
                is_error,
                images: images.clone(),
            })
            .await;
        messages.push(Message::tool_result_with_images(
            tc.id.clone(),
            tc.name.clone(),
            output.clone(),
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
            ToolGateVerdict::Proceed => {
                let output_res = if allow_delegation && tc.name == super::delegation::TOOL_NAME {
                    super::delegation::execute(self, &tc, messages, event_tx)
                        .await
                        .map(ToolExecutionOutput::text)
                } else {
                    self.execute_streaming_tool(&tc, event_tx).await
                };
                let elapsed_ms = tool_start.elapsed().as_millis() as u64;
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
        let has_tool_hooks = turn_cfg.effective_hooks.iter().any(|h| {
            matches!(
                h.event,
                crate::hooks::HookEvent::PreToolUse | crate::hooks::HookEvent::PostToolUse
            )
        });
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
                has_tool_hooks,
                &rules_snapshot,
            ) {
                let start = tc_idx;
                while tc_idx < tool_calls.len()
                    && self.can_run_tool_in_parallel(
                        &tool_calls[tc_idx],
                        allow_delegation,
                        has_tool_hooks,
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
