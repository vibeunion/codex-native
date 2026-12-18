use anyhow::Result;
use async_trait::async_trait;
use std::path::Path;
use tokio::sync::mpsc;

use crate::hook_trust::{apply_hook_updated_input, HookExecutionPolicy};
use crate::hooks::{
    drain_completed_async_hook_outcomes, run_hooks_with_policy, HookConfig, HookEvent,
};
use crate::mcp::McpManager;
use crate::types::{AgentEvent, Message, Role, ToolCall};

use super::{MiddlewareFlow, ToolGateVerdict, TurnContext, TurnMiddleware};

pub struct HooksMiddleware;

fn scope_key_for_async_hooks(policy: &HookExecutionPolicy, workspace_dir: &Path) -> String {
    if policy.session_id.trim().is_empty() {
        workspace_dir.display().to_string()
    } else {
        policy.session_id.clone()
    }
}

fn deliver_drained_async_hooks(ctx: &mut TurnContext<'_>) {
    let key = scope_key_for_async_hooks(&ctx.state.hook_policy, ctx.config.workspace_dir);
    for out in drain_completed_async_hook_outcomes(&key) {
        let summary = out
            .system_message
            .clone()
            .or_else(|| out.additional_context.clone())
            .unwrap_or_else(|| out.stdout.clone());
        let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
            event: "async_background".into(),
            name: out.hook_name.clone(),
            ok: out.exit_code == 0,
            output: summary,
        });
        if let Some(extra) = out.additional_context.filter(|s| !s.trim().is_empty()) {
            if let Some(last_user) = ctx.messages.iter_mut().rev().find(|m| m.role == Role::User) {
                last_user.content.push_str(&format!(
                    "\n\n[Async Hook '{}' context]\n{}",
                    out.hook_name, extra
                ));
            }
        }
    }
}

pub(crate) async fn run_compact_lifecycle_hooks(
    hooks: &[HookConfig],
    event: HookEvent,
    trigger: &str,
    workspace_dir: &Path,
    mcp_manager: Option<&McpManager>,
    policy: &HookExecutionPolicy,
    event_tx: &mpsc::Sender<AgentEvent>,
) {
    if hooks.is_empty() {
        return;
    }
    let payload = serde_json::json!({
        "event": event.as_str(),
        "trigger": trigger,
        "workspace": workspace_dir.display().to_string(),
    })
    .to_string();
    let outcomes = run_hooks_with_policy(
        hooks,
        event,
        None,
        &payload,
        workspace_dir,
        mcp_manager,
        policy,
    )
    .await;
    for out in outcomes {
        let combined = out
            .decision_reason
            .clone()
            .or_else(|| out.system_message.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if out.stderr.is_empty() {
                    out.stdout.clone()
                } else {
                    out.stderr.clone()
                }
            });
        let _ = event_tx.try_send(AgentEvent::HookExecuted {
            event: event.as_str().into(),
            name: out.hook_name,
            ok: !out.blocked && !out.skipped_untrusted && out.exit_code == 0,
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
        deliver_drained_async_hooks(ctx);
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
                "source": if is_first_turn { "startup" } else { "resume" },
                "workspace": ctx.config.workspace_dir.display().to_string(),
                "prompt": latest_prompt,
            })
            .to_string();
            let outcomes = run_hooks_with_policy(
                &ctx.config.effective_hooks,
                ev,
                None,
                &payload,
                ctx.config.workspace_dir,
                ctx.config.mcp_manager.map(|m| m.as_ref()),
                &ctx.state.hook_policy,
            )
            .await;
            for out in outcomes {
                let combined = out
                    .decision_reason
                    .clone()
                    .or_else(|| out.system_message.clone())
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
                    ok: !out.blocked && !out.skipped_untrusted && out.exit_code == 0,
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
        deliver_drained_async_hooks(ctx);
        if ctx.config.effective_hooks.is_empty() {
            return Ok(ToolGateVerdict::Proceed);
        }
        let mut current_args = tc.arguments.clone();
        let mut was_rewritten = false;
        let hook_payload = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "tool": tc.name,
            "tool_name": tc.name,
            "tool_use_id": tc.id,
            "arguments": current_args,
            "tool_input": current_args,
        })
        .to_string();
        let pre_outcomes = run_hooks_with_policy(
            &ctx.config.effective_hooks,
            HookEvent::PreToolUse,
            Some(&tc.name),
            &hook_payload,
            ctx.config.workspace_dir,
            ctx.config.mcp_manager.map(|m| m.as_ref()),
            &ctx.state.hook_policy,
        )
        .await;
        for out in pre_outcomes {
            let ok = !out.blocked && !out.skipped_untrusted && out.exit_code == 0;
            let combined = out
                .decision_reason
                .clone()
                .or_else(|| out.system_message.clone())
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
            if let Some(updated) = out.updated_input.as_ref() {
                if let Some(next_args) = apply_hook_updated_input(&tc.name, &current_args, updated)
                {
                    current_args = next_args;
                    was_rewritten = true;
                }
            }
        }
        if was_rewritten {
            Ok(ToolGateVerdict::RewriteArgs(current_args))
        } else {
            Ok(ToolGateVerdict::Proceed)
        }
    }

    async fn after_tool(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        output: &mut String,
        is_error: bool,
        _elapsed_ms: u64,
    ) -> Result<()> {
        if ctx.config.effective_hooks.is_empty() {
            return Ok(());
        }
        let hook_payload = serde_json::json!({
            "hook_event_name": "PostToolUse",
            "tool": tc.name,
            "tool_name": tc.name,
            "tool_use_id": tc.id,
            "arguments": tc.arguments,
            "tool_input": tc.arguments,
            "tool_response": *output,
            "is_error": is_error,
        })
        .to_string();
        let post_outcomes = run_hooks_with_policy(
            &ctx.config.effective_hooks,
            HookEvent::PostToolUse,
            Some(&tc.name),
            &hook_payload,
            ctx.config.workspace_dir,
            ctx.config.mcp_manager.map(|m| m.as_ref()),
            &ctx.state.hook_policy,
        )
        .await;
        for out in post_outcomes {
            if out.skipped_untrusted {
                let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
                    event: "post_tool_use".into(),
                    name: out.hook_name,
                    ok: false,
                    output: out.stderr,
                });
                continue;
            }
            let ok = !out.blocked && out.exit_code == 0;
            let combined = out
                .additional_context
                .clone()
                .or_else(|| out.decision_reason.clone())
                .or_else(|| out.system_message.clone())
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
            if out.blocked {
                *output = format!(
                    "[Tool output replaced by PostToolUse hook '{}']\n{}",
                    out.hook_name, combined
                );
            } else if !is_error && !combined.is_empty() {
                output.push_str(&format!("\n[Hook '{}': {}]", out.hook_name, combined));
            }
        }
        if is_error {
            let err_lower = output.to_ascii_lowercase();
            let is_interrupt = err_lower.contains("interrupt") || err_lower.contains("cancel");
            let fail_payload = serde_json::json!({
                "event": "post_tool_use_failure",
                "hook_event_name": "PostToolUseFailure",
                "tool": tc.name,
                "tool_name": tc.name,
                "tool_use_id": tc.id,
                "arguments": tc.arguments,
                "tool_input": tc.arguments,
                "error": *output,
                "is_interrupt": is_interrupt,
            })
            .to_string();
            let fail_outcomes = run_hooks_with_policy(
                &ctx.config.effective_hooks,
                HookEvent::PostToolUseFailure,
                Some(&tc.name),
                &fail_payload,
                ctx.config.workspace_dir,
                ctx.config.mcp_manager.map(|m| m.as_ref()),
                &ctx.state.hook_policy,
            )
            .await;
            for out in fail_outcomes {
                if out.skipped_untrusted {
                    let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
                        event: "post_tool_use_failure".into(),
                        name: out.hook_name,
                        ok: false,
                        output: out.stderr,
                    });
                    continue;
                }
                let ok = !out.blocked && out.exit_code == 0;
                let recovery = out
                    .additional_context
                    .clone()
                    .or_else(|| out.decision_reason.clone())
                    .or_else(|| out.system_message.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        if out.stderr.is_empty() {
                            out.stdout.clone()
                        } else {
                            format!("{}\n{}", out.stdout, out.stderr).trim().to_string()
                        }
                    });
                let _ = ctx.event_tx.try_send(AgentEvent::HookExecuted {
                    event: "post_tool_use_failure".into(),
                    name: out.hook_name.clone(),
                    ok,
                    output: recovery.clone(),
                });
                if !recovery.trim().is_empty() {
                    output.push_str(&format!(
                        "\n[PostToolUseFailure Hook '{}': {}]",
                        out.hook_name,
                        recovery.trim()
                    ));
                }
            }
        }
        Ok(())
    }

    async fn on_no_tool_calls(
        &self,
        ctx: &mut TurnContext<'_>,
        assistant_msg: &Message,
    ) -> Result<MiddlewareFlow> {
        deliver_drained_async_hooks(ctx);
        if ctx.config.effective_hooks.is_empty() {
            return Ok(MiddlewareFlow::Continue);
        }
        let payload = serde_json::json!({
            "event": "stop",
            "stop_hook_active": ctx.state.stop_hook_retries > 0,
            "workspace": ctx.config.workspace_dir.display().to_string(),
            "assistant_text": assistant_msg.content,
            "last_assistant_message": assistant_msg.content,
        })
        .to_string();
        let outcomes = run_hooks_with_policy(
            &ctx.config.effective_hooks,
            HookEvent::Stop,
            None,
            &payload,
            ctx.config.workspace_dir,
            ctx.config.mcp_manager.map(|m| m.as_ref()),
            &ctx.state.hook_policy,
        )
        .await;
        let mut retry_reasons = Vec::new();
        for out in outcomes {
            let ok = !out.blocked && !out.skipped_untrusted && out.exit_code == 0;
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
                    "Hook '{}' requested continuation (exit {}):\n{}",
                    out.hook_name, out.exit_code, combined
                );
                if let Some(extra) = out.additional_context.filter(|s| !s.trim().is_empty()) {
                    reason.push_str("\n\n");
                    reason.push_str(&extra);
                }
                retry_reasons.push(reason);
            }
        }
        // Official Codex Stop hook continuation cap: bounded at 8 consecutive continuations.
        if !retry_reasons.is_empty() && ctx.state.stop_hook_retries < 8 {
            ctx.state.stop_hook_retries += 1;
            ctx.messages.push(assistant_msg.clone());
            ctx.messages.push(Message::user(format!(
                "[Stop hook feedback — attempt {}/8]\n{}\n\nPlease address the issues above before completing.",
                ctx.state.stop_hook_retries,
                retry_reasons.join("\n---\n")
            )));
            return Ok(MiddlewareFlow::RetryIteration);
        }
        Ok(MiddlewareFlow::Continue)
    }
}
