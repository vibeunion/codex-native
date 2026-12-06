use anyhow::Result;
use async_trait::async_trait;
use std::path::Path;
use tokio::sync::mpsc;

use crate::hooks::{run_hooks_with_mcp, HookConfig, HookEvent};
use crate::mcp::McpManager;
use crate::types::{AgentEvent, Message, Role, ToolCall};

use super::{MiddlewareFlow, ToolGateVerdict, TurnContext, TurnMiddleware};

pub struct HooksMiddleware;

pub(crate) async fn run_pre_compact_hooks(
    hooks: &[HookConfig],
    workspace_dir: &Path,
    mcp_manager: Option<&McpManager>,
    event_tx: &mpsc::Sender<AgentEvent>,
) {
    if hooks.is_empty() {
        return;
    }
    let payload = serde_json::json!({
        "event": "pre_compact",
        "workspace": workspace_dir.display().to_string(),
    })
    .to_string();
    let outcomes = run_hooks_with_mcp(
        hooks,
        HookEvent::PreCompact,
        None,
        &payload,
        workspace_dir,
        mcp_manager,
    )
    .await;
    for out in outcomes {
        let combined = out
            .decision_reason
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if out.stderr.is_empty() {
                    out.stdout.clone()
                } else {
                    out.stderr.clone()
                }
            });
        let _ = event_tx.try_send(AgentEvent::HookExecuted {
            event: "pre_compact".into(),
            name: out.hook_name,
            ok: !out.blocked && out.exit_code == 0,
            output: combined,
        });
    }
}

#[async_trait]
impl TurnMiddleware for HooksMiddleware {
    fn name(&self) -> &'static str {
        "hooks"
    }

    async fn before_turn(&self, ctx: &mut TurnContext<'_>) -> Result<()> {
        if !ctx.config.allow_delegation || ctx.config.effective_hooks.is_empty() {
            return Ok(());
        }
        let latest_prompt = ctx
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| m.content.as_str())
            .unwrap_or("")
            .to_string();
        let is_first_turn = !ctx.messages.iter().any(|m| m.role == Role::Assistant);
        let events: &[HookEvent] = if is_first_turn {
            &[HookEvent::SessionStart, HookEvent::UserPromptSubmit]
        } else {
            &[HookEvent::UserPromptSubmit]
        };

        for &ev in events {
            let payload = serde_json::json!({
                "event": ev.as_str(),
                "workspace": ctx.config.workspace_dir.display().to_string(),
                "prompt": latest_prompt,
            })
            .to_string();
            let outcomes = run_hooks_with_mcp(
                &ctx.config.effective_hooks,
                ev,
                None,
                &payload,
                ctx.config.workspace_dir,
                ctx.config.mcp_manager.map(|m| m.as_ref()),
            )
            .await;
            for out in outcomes {
                let combined = out
                    .decision_reason
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        if out.stderr.is_empty() {
                            out.stdout.clone()
                        } else {
                            out.stderr.clone()
                        }
                    });
                let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
                    event: ev.as_str().into(),
                    name: out.hook_name.clone(),
                    ok: !out.blocked && out.exit_code == 0,
                    output: combined.clone(),
                });
                if out.blocked {
                    anyhow::bail!(
                        "Blocked by {} hook '{}': {}",
                        ev.as_str(),
                        out.hook_name,
                        combined
                    );
                }
                if let Some(extra) = out.additional_context.filter(|s| !s.trim().is_empty()) {
                    if let Some(last_user) =
                        ctx.messages.iter_mut().rev().find(|m| m.role == Role::User)
                    {
                        last_user.content.push_str(&format!(
                            "\n\n[Hook '{}' context]\n{}",
                            out.hook_name, extra
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    async fn before_tool(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
    ) -> Result<ToolGateVerdict> {
        if ctx.config.effective_hooks.is_empty() {
            return Ok(ToolGateVerdict::Proceed);
        }
        let hook_payload = serde_json::json!({
            "tool": tc.name,
            "arguments": tc.arguments,
        })
        .to_string();
        let pre_outcomes = run_hooks_with_mcp(
            &ctx.config.effective_hooks,
            HookEvent::PreToolUse,
            Some(&tc.name),
            &hook_payload,
            ctx.config.workspace_dir,
            ctx.config.mcp_manager.map(|m| m.as_ref()),
        )
        .await;
        for out in pre_outcomes {
            let ok = !out.blocked && out.exit_code == 0;
            let combined = out
                .decision_reason
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if out.stderr.is_empty() {
                        out.stdout.clone()
                    } else {
                        out.stderr.clone()
                    }
                });
            let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
                event: "pre_tool_use".into(),
                name: out.hook_name.clone(),
                ok,
                output: combined.clone(),
            });
            if out.blocked {
                return Ok(ToolGateVerdict::Block(anyhow::anyhow!(
                    "Blocked by PreToolUse hook '{}': {}",
                    out.hook_name,
                    combined
                )));
            }
        }
        Ok(ToolGateVerdict::Proceed)
    }

    async fn after_tool(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        output: &mut String,
        is_error: bool,
        _elapsed_ms: u64,
    ) -> Result<()> {
        if ctx.config.effective_hooks.is_empty() || is_error {
            return Ok(());
        }
        let hook_payload = serde_json::json!({
            "tool": tc.name,
            "arguments": tc.arguments,
        })
        .to_string();
        let post_outcomes = run_hooks_with_mcp(
            &ctx.config.effective_hooks,
            HookEvent::PostToolUse,
            Some(&tc.name),
            &hook_payload,
            ctx.config.workspace_dir,
            ctx.config.mcp_manager.map(|m| m.as_ref()),
        )
        .await;
        for out in post_outcomes {
            let ok = !out.blocked && out.exit_code == 0;
            let combined = out
                .additional_context
                .clone()
                .or_else(|| out.decision_reason.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if out.stderr.is_empty() {
                        out.stdout.clone()
                    } else {
                        format!("{}\n{}", out.stdout, out.stderr).trim().to_string()
                    }
                });
            let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
                event: "post_tool_use".into(),
                name: out.hook_name.clone(),
                ok,
                output: combined.clone(),
            });
            if !combined.is_empty() {
                output.push_str(&format!("\n[Hook '{}': {}]", out.hook_name, combined));
            }
        }
        Ok(())
    }

    async fn on_no_tool_calls(
        &self,
        ctx: &mut TurnContext<'_>,
        assistant_msg: &Message,
    ) -> Result<MiddlewareFlow> {
        if ctx.config.effective_hooks.is_empty() {
            return Ok(MiddlewareFlow::Continue);
        }
        let payload = serde_json::json!({
            "event": "stop",
            "workspace": ctx.config.workspace_dir.display().to_string(),
            "assistant_text": assistant_msg.content,
        })
        .to_string();
        let outcomes = run_hooks_with_mcp(
            &ctx.config.effective_hooks,
            HookEvent::Stop,
            None,
            &payload,
            ctx.config.workspace_dir,
            ctx.config.mcp_manager.map(|m| m.as_ref()),
        )
        .await;
        let mut retry_reasons = Vec::new();
        for out in outcomes {
            let ok = !out.blocked && out.exit_code == 0;
            let combined = out
                .decision_reason
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if out.stderr.is_empty() {
                        out.stdout.clone()
                    } else {
                        out.stderr.clone()
                    }
                });
            let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
                event: "stop".into(),
                name: out.hook_name.clone(),
                ok,
                output: combined.clone(),
            });
            if out.blocked {
                let mut reason = format!(
                    "Hook '{}' failed (exit {}):\n{}",
                    out.hook_name, out.exit_code, combined
                );
                if let Some(extra) = out.additional_context.filter(|s| !s.trim().is_empty()) {
                    reason.push_str("\n\n");
                    reason.push_str(&extra);
                }
                retry_reasons.push(reason);
            }
        }
        if !retry_reasons.is_empty() && ctx.state.stop_hook_retries < 2 {
            ctx.state.stop_hook_retries += 1;
            ctx.messages.push(Message::user(format!(
                "[Stop Hook Verification Failed — fix the issues below and verify again]:\n{}",
                retry_reasons.join("\n\n")
            )));
            return Ok(MiddlewareFlow::RetryIteration);
        }
        Ok(MiddlewareFlow::Continue)
    }
}
