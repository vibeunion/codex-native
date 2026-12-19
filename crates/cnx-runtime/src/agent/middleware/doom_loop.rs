use anyhow::Result;
use async_trait::async_trait;
use std::collections::hash_map::DefaultHasher;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

use crate::types::{AgentEvent, Message, ToolCall};

use super::policy::is_plan_mode_readonly_tool;
use super::{MiddlewareFlow, TurnContext, TurnMiddleware};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopStagnationSignal {
    None,
    WarnConsecutiveError(usize),
    StopConsecutiveError(usize),
    WarnReadonlyNoProgress(usize),
    StopReadonlyNoProgress(usize),
    WarnPingPongEdit(usize),
    StopPingPongEdit(usize),
    StopExplicitPolicyBlock(usize),
}

pub fn is_explicit_security_policy_block(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("blocked by codexstrict policy")
        || lower.contains("read-only sandbox forbids")
        || lower.contains("plan mode (read-only) blocked")
        || lower.contains("blocked by server approval_mode=deny")
        || lower.contains("deployment policy denied")
        || lower.contains("fail-closed policy")
        || lower.contains("egress denied by deployment policy")
}

#[derive(Default)]
pub struct DoomLoopTracker {
    last_error_sig: Option<(String, u64, u64)>,
    consecutive_error_count: usize,
    last_policy_block_sig: Option<(String, u64)>,
    policy_block_count: usize,
    last_readonly_sig: Option<(String, u64, u64)>,
    consecutive_readonly_count: usize,
    recent_edit_fingerprints: VecDeque<(String, u64)>,
}

impl DoomLoopTracker {
    fn hash_str(s: &str) -> u64 {
        let mut h = DefaultHasher::new();
        s.hash(&mut h);
        h.finish()
    }

    fn extract_edit_fingerprint(
        tool_name: &str,
        args: &serde_json::Value,
    ) -> Option<(String, u64)> {
        match tool_name {
            "write_file" => {
                let path = args.get("path")?.as_str()?.trim().to_string();
                let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
                Some((path, Self::hash_str(content)))
            }
            "edit_file" => {
                let path = args.get("path")?.as_str()?.trim().to_string();
                let new_str = args
                    .get("new_string")
                    .or_else(|| args.get("new_text"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                Some((path, Self::hash_str(new_str)))
            }
            "apply_patch" => {
                let patch = args
                    .get("patch")
                    .or_else(|| args.get("input"))
                    .and_then(|v| v.as_str())?;
                Some(("__patch__".into(), Self::hash_str(patch)))
            }
            _ => None,
        }
    }

    pub fn record(
        &mut self,
        tool_name: &str,
        arguments: &serde_json::Value,
        is_error: bool,
        output: &str,
    ) -> usize {
        match self.record_detailed(tool_name, arguments, is_error, output) {
            LoopStagnationSignal::None => 0,
            LoopStagnationSignal::WarnConsecutiveError(n)
            | LoopStagnationSignal::StopConsecutiveError(n)
            | LoopStagnationSignal::WarnReadonlyNoProgress(n)
            | LoopStagnationSignal::StopReadonlyNoProgress(n)
            | LoopStagnationSignal::WarnPingPongEdit(n)
            | LoopStagnationSignal::StopPingPongEdit(n) => n,
            LoopStagnationSignal::StopExplicitPolicyBlock(_) => 4,
        }
    }

    pub fn record_detailed(
        &mut self,
        tool_name: &str,
        arguments: &serde_json::Value,
        is_error: bool,
        output: &str,
    ) -> LoopStagnationSignal {
        let args_hash = Self::hash_str(&arguments.to_string());
        let prefix: String = output.trim().chars().take(160).collect();
        let out_hash = Self::hash_str(&prefix);

        if is_error {
            self.last_readonly_sig = None;
            self.consecutive_readonly_count = 0;

            if is_explicit_security_policy_block(output) {
                let block_sig = (tool_name.to_string(), args_hash);
                if self.last_policy_block_sig.as_ref() == Some(&block_sig) {
                    self.policy_block_count += 1;
                } else {
                    self.last_policy_block_sig = Some(block_sig);
                    self.policy_block_count = 1;
                }
                if self.policy_block_count >= 2 {
                    return LoopStagnationSignal::StopExplicitPolicyBlock(self.policy_block_count);
                }
            }

            let sig = (tool_name.to_string(), args_hash, out_hash);
            if self.last_error_sig.as_ref() == Some(&sig) {
                self.consecutive_error_count += 1;
            } else {
                self.last_error_sig = Some(sig);
                self.consecutive_error_count = 1;
            }
            return match self.consecutive_error_count {
                3 => LoopStagnationSignal::WarnConsecutiveError(3),
                n if n >= 4 => LoopStagnationSignal::StopConsecutiveError(n),
                _ => LoopStagnationSignal::None,
            };
        }

        // Non-error call resets error streak and policy-block streak.
        self.last_error_sig = None;
        self.consecutive_error_count = 0;
        self.last_policy_block_sig = None;
        self.policy_block_count = 0;

        // Track A/B ping-pong edit loops where the exact same file state reappears repeatedly.
        if let Some(fp) = Self::extract_edit_fingerprint(tool_name, arguments) {
            self.last_readonly_sig = None;
            self.consecutive_readonly_count = 0;
            if self.recent_edit_fingerprints.len() >= 12 {
                self.recent_edit_fingerprints.pop_front();
            }
            self.recent_edit_fingerprints.push_back(fp.clone());
            let repeats = self
                .recent_edit_fingerprints
                .iter()
                .filter(|item| **item == fp)
                .count();
            return match repeats {
                3 => LoopStagnationSignal::WarnPingPongEdit(3),
                n if n >= 4 => LoopStagnationSignal::StopPingPongEdit(n),
                _ => LoopStagnationSignal::None,
            };
        }

        // Track zero-progress identical read-only tool repetition (`!is_error`).
        if is_plan_mode_readonly_tool(tool_name) {
            let ro_sig = (tool_name.to_string(), args_hash, out_hash);
            if self.last_readonly_sig.as_ref() == Some(&ro_sig) {
                self.consecutive_readonly_count += 1;
            } else {
                self.last_readonly_sig = Some(ro_sig);
                self.consecutive_readonly_count = 1;
            }
            return match self.consecutive_readonly_count {
                3 => LoopStagnationSignal::WarnReadonlyNoProgress(3),
                n if n >= 4 => LoopStagnationSignal::StopReadonlyNoProgress(n),
                _ => LoopStagnationSignal::None,
            };
        }

        self.last_readonly_sig = None;
        self.consecutive_readonly_count = 0;
        LoopStagnationSignal::None
    }
}

pub struct DoomLoopMiddleware;

#[async_trait]
impl TurnMiddleware for DoomLoopMiddleware {
    fn name(&self) -> &'static str {
        "doom_loop"
    }

    async fn on_tool_recorded(
        &self,
        ctx: &mut TurnContext<'_>,
        tc: &ToolCall,
        output: &str,
        is_error: bool,
    ) -> Result<MiddlewareFlow> {
        let signal =
            ctx.state
                .doom_tracker
                .record_detailed(&tc.name, &tc.arguments, is_error, output);
        match signal {
            LoopStagnationSignal::None => Ok(MiddlewareFlow::Continue),
            LoopStagnationSignal::WarnConsecutiveError(_) => {
                ctx.messages.push(Message::user(format!(
                    "[Doom-Loop Guard] Tool `{}` failed 3 consecutive times with identical arguments and error. Try a different approach or explain the blocker instead of repeating it.",
                    tc.name
                )));
                Ok(MiddlewareFlow::Continue)
            }
            LoopStagnationSignal::WarnReadonlyNoProgress(_) => {
                ctx.messages.push(Message::user(format!(
                    "[Zero-Progress Guard] Tool `{}` returned the exact same read-only output 3 consecutive times without advancing the task. Synthesize what you found or take the next concrete step.",
                    tc.name
                )));
                Ok(MiddlewareFlow::Continue)
            }
            LoopStagnationSignal::WarnPingPongEdit(_) => {
                ctx.messages.push(Message::user(format!(
                    "[Zero-Progress Guard] File mutation via `{}` oscillated back to an identical earlier content state 3 times (ping-pong edit loop). Stop toggling and verify the root cause before editing again.",
                    tc.name
                )));
                Ok(MiddlewareFlow::Continue)
            }
            LoopStagnationSignal::StopConsecutiveError(n)
            | LoopStagnationSignal::StopReadonlyNoProgress(n)
            | LoopStagnationSignal::StopPingPongEdit(n)
            | LoopStagnationSignal::StopExplicitPolicyBlock(n) => {
                let _ = ctx
                    .event_tx
                    .send(AgentEvent::loop_guard_triggered(
                        tc.name.clone(),
                        n,
                        output.chars().take(200).collect::<String>(),
                    ))
                    .await;
                Ok(MiddlewareFlow::StopTurn)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::middleware::{TurnConfig, TurnState};
    use crate::dlp::DlpConfig;
    use crate::provider::LlmClient;
    use crate::runtime::{ApprovalRule, PolicyProfile};
    use crate::sandbox::SandboxConfig;
    use crate::types::ModelConfig;
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn doom_loop_injects_hint_at_three_and_stops_at_four() {
        let model = ModelConfig::default();
        let client = LlmClient::new();
        let sandbox = SandboxConfig::default();
        let rules = Arc::new(Mutex::new(Vec::<ApprovalRule>::new()));
        let dlp_cfg = DlpConfig::default();
        let cfg = TurnConfig {
            workspace_dir: Path::new("."),
            model_config: &model,
            client: &client,
            policy_profile: PolicyProfile::PiBalanced,
            plan_mode: false,
            sandbox_config: &sandbox,
            desktop_control_enabled: true,
            enforce_dangerous_command_guard: true,
            auto_compact_threshold_pct: None,
            summary_model_config: None,
            approval_rules: &rules,
            effective_hooks: Vec::new(),
            mcp_manager: None,
            tool_approvals: None,
            dlp_config: &dlp_cfg,
            audit_log_path: None,
            audit_session_id: "doom-test",
            session_budget_usd: None,
            output_schema: None,
            allow_delegation: false,
        };
        let mut messages = Vec::new();
        let (tx, mut rx) = mpsc::channel(8);
        let mut state = TurnState::new(HashSet::new());
        let mut ctx = TurnContext {
            config: &cfg,
            messages: &mut messages,
            event_tx: &tx,
            state: &mut state,
        };
        let tc = ToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "false"}),
        };

        for _ in 0..3 {
            assert_eq!(
                DoomLoopMiddleware
                    .on_tool_recorded(&mut ctx, &tc, "boom", true)
                    .await
                    .unwrap(),
                MiddlewareFlow::Continue
            );
        }
        assert_eq!(ctx.messages.len(), 1);
        assert!(ctx.messages[0].content.contains("[Doom-Loop Guard]"));

        assert_eq!(
            DoomLoopMiddleware
                .on_tool_recorded(&mut ctx, &tc, "boom", true)
                .await
                .unwrap(),
            MiddlewareFlow::StopTurn
        );
        let ev = rx.recv().await.unwrap();
        assert!(matches!(
            ev,
            AgentEvent::LoopGuardTriggered(ev) if ev.repeat_count == 4
        ));
    }

    #[test]
    fn zero_progress_readonly_ping_pong_and_policy_fast_fail_trigger() {
        let mut tracker = DoomLoopTracker::default();
        let ro_args = serde_json::json!({"path": "src/main.rs"});
        assert_eq!(
            tracker.record_detailed("read_file", &ro_args, false, "fn main() {}"),
            LoopStagnationSignal::None
        );
        assert_eq!(
            tracker.record_detailed("read_file", &ro_args, false, "fn main() {}"),
            LoopStagnationSignal::None
        );
        assert_eq!(
            tracker.record_detailed("read_file", &ro_args, false, "fn main() {}"),
            LoopStagnationSignal::WarnReadonlyNoProgress(3)
        );
        assert_eq!(
            tracker.record_detailed("read_file", &ro_args, false, "fn main() {}"),
            LoopStagnationSignal::StopReadonlyNoProgress(4)
        );

        // Ping-pong A -> B -> A -> B -> A -> B -> A
        let mut ping_pong = DoomLoopTracker::default();
        let state_a =
            serde_json::json!({"path": "src/lib.rs", "content": "pub fn v() -> i32 { 1 }"});
        let state_b =
            serde_json::json!({"path": "src/lib.rs", "content": "pub fn v() -> i32 { 2 }"});
        assert_eq!(
            ping_pong.record_detailed("write_file", &state_a, false, "ok"),
            LoopStagnationSignal::None
        );
        assert_eq!(
            ping_pong.record_detailed("write_file", &state_b, false, "ok"),
            LoopStagnationSignal::None
        );
        assert_eq!(
            ping_pong.record_detailed("write_file", &state_a, false, "ok"),
            LoopStagnationSignal::None
        );
        assert_eq!(
            ping_pong.record_detailed("write_file", &state_b, false, "ok"),
            LoopStagnationSignal::None
        );
        assert_eq!(
            ping_pong.record_detailed("write_file", &state_a, false, "ok"),
            LoopStagnationSignal::WarnPingPongEdit(3)
        );
        assert_eq!(
            ping_pong.record_detailed("write_file", &state_b, false, "ok"),
            LoopStagnationSignal::WarnPingPongEdit(3)
        );
        assert_eq!(
            ping_pong.record_detailed("write_file", &state_a, false, "ok"),
            LoopStagnationSignal::StopPingPongEdit(4)
        );

        // Explicit security policy block fast-fails on 2nd repeat
        let mut pol = DoomLoopTracker::default();
        let edit_args = serde_json::json!({"path": "a.rs"});
        assert_eq!(
            pol.record_detailed(
                "write_file",
                &edit_args,
                true,
                "Read-only sandbox forbids 'write_file'."
            ),
            LoopStagnationSignal::None
        );
        assert_eq!(
            pol.record_detailed(
                "write_file",
                &edit_args,
                true,
                "Read-only sandbox forbids 'write_file'."
            ),
            LoopStagnationSignal::StopExplicitPolicyBlock(2)
        );
    }
}
