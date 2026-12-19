//! UI-free bidirectional IM bot command router and headless `SessionRuntime` bridge.
//!
//! Shares identical inbound slash-command routing, workspace allowlist enforcement, model/effort
//! mutations, tool approval resolution, mid-flight steer queueing, and `BotReplyGranularity`-aware
//! outbound Telegram/Feishu notifications across `cnx-app` and `cnx-desktop`.

use crate::desktop_state::{new_id, Store};
use crate::i18n::Language;
use anyhow::Result;
use cnx_providers::proxy::ProxyConfig;
use cnx_runtime::im_bot::{
    is_workspace_allowed_for_bot, poll_telegram_updates_once, send_feishu_webhook_card,
    send_telegram_bot_message, verify_or_parse_feishu_event, BotReplyGranularity,
    ImBotGatewayConfig, InboundBotAction,
};
use cnx_runtime::{
    parse_reasoning_effort_token, AgentAssemblySpec, AgentEvent, Message, ModelConfig,
    PolicyProfile, ReasoningEffort, SandboxConfig, Session, SessionEvent, SessionHandle, SessionOp,
    SessionRuntime, SkillRegistry, ToolApprovalDecision,
};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImBotRouteEffect {
    None,
    BindCompleted,
    StateMutated,
    ResolvePendingApproval {
        allow: bool,
    },
    StopActiveTurn,
    SteerActiveTurn {
        instruction: String,
    },
    StartTurn {
        request_id: String,
        prompt: String,
        workspace_dir: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImBotRouteOutcome {
    pub reply_text: String,
    pub effect: ImBotRouteEffect,
}

/// Applies a parsed `InboundBotAction` to host preferences/session metadata and returns
/// the localized reply string together with any runtime side effect to execute.
#[allow(clippy::too_many_arguments)]
pub fn apply_inbound_im_bot_action(
    action: InboundBotAction,
    cfg: &ImBotGatewayConfig,
    workspace_dir: &mut PathBuf,
    session_model: &mut Option<String>,
    fallback_model_id: &str,
    reasoning_effort: &mut ReasoningEffort,
    active_run_count: usize,
    is_active_session_executing: bool,
    language: Language,
) -> ImBotRouteOutcome {
    let is_zh = language == Language::Chinese;
    match action {
        InboundBotAction::BoundSuccess { chat_label, .. } => ImBotRouteOutcome {
            reply_text: if is_zh {
                format!(
                    "配对成功（{chat_label}）！可发送 /status、/workspaces、/use <path>、/model <id>、/think <low|medium|high>、/approve、/deny、/stop 或直接发送自然语言任务。"
                )
            } else {
                format!(
                    "Paired ({chat_label})! Send /status, /workspaces, /use <path>, /model <id>, /think <level>, /approve, /deny, /stop, or any task prompt."
                )
            },
            effect: ImBotRouteEffect::BindCompleted,
        },
        InboundBotAction::UnauthorizedReply { message } => ImBotRouteOutcome {
            reply_text: message,
            effect: ImBotRouteEffect::None,
        },
        InboundBotAction::QueryStatus => {
            let effective_model = session_model
                .as_deref()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or(fallback_model_id);
            ImBotRouteOutcome {
                reply_text: format!(
                    "Workspace: {}\nModel: {}\nActive Runs: {}",
                    workspace_dir.display(),
                    effective_model,
                    active_run_count
                ),
                effect: ImBotRouteEffect::None,
            }
        }
        InboundBotAction::ListWorkspaces => {
            let list = if cfg.allowed_workspaces.is_empty() {
                format!("1. {}", workspace_dir.display())
            } else {
                cfg.allowed_workspaces
                    .iter()
                    .enumerate()
                    .map(|(i, p)| format!("{}. {p}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            ImBotRouteOutcome {
                reply_text: list,
                effect: ImBotRouteEffect::None,
            }
        }
        InboundBotAction::SwitchWorkspace { workspace } => {
            let candidate = PathBuf::from(workspace.trim());
            if is_workspace_allowed_for_bot(cfg, &candidate) && candidate.is_dir() {
                *workspace_dir = candidate.clone();
                ImBotRouteOutcome {
                    reply_text: format!("Workspace -> {}", candidate.display()),
                    effect: ImBotRouteEffect::StateMutated,
                }
            } else {
                ImBotRouteOutcome {
                    reply_text: if is_zh {
                        "目标目录不在白名单或不存在。".into()
                    } else {
                        "Workspace not in allowlist or missing.".into()
                    },
                    effect: ImBotRouteEffect::None,
                }
            }
        }
        InboundBotAction::SwitchModel { model } => {
            let trimmed = model.trim().to_string();
            *session_model = Some(trimmed.clone());
            ImBotRouteOutcome {
                reply_text: format!("Model -> {trimmed}"),
                effect: ImBotRouteEffect::StateMutated,
            }
        }
        InboundBotAction::SwitchThinkingEffort { effort } => {
            if let Some(parsed) = parse_reasoning_effort_token(&effort) {
                *reasoning_effort = parsed;
                ImBotRouteOutcome {
                    reply_text: format!("Reasoning -> {effort}"),
                    effect: ImBotRouteEffect::StateMutated,
                }
            } else {
                ImBotRouteOutcome {
                    reply_text: format!("Unknown effort: {effort}"),
                    effect: ImBotRouteEffect::None,
                }
            }
        }
        InboundBotAction::ApprovePending { allow } => ImBotRouteOutcome {
            reply_text: if allow {
                "Approved pending tool call.".into()
            } else {
                "Denied pending tool call.".into()
            },
            effect: ImBotRouteEffect::ResolvePendingApproval { allow },
        },
        InboundBotAction::StopActiveTurn => ImBotRouteOutcome {
            reply_text: "Stopped active run.".into(),
            effect: ImBotRouteEffect::StopActiveTurn,
        },
        InboundBotAction::SubmitPrompt {
            request_id,
            prompt,
            workspace_override,
        } => {
            let check_ws = workspace_override
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| workspace_dir.clone());
            if !is_workspace_allowed_for_bot(cfg, &check_ws) {
                return ImBotRouteOutcome {
                    reply_text: if is_zh {
                        "当前工作区未加入 IM 机器人白名单。".into()
                    } else {
                        "Active workspace is not in the IM bot allowlist.".into()
                    },
                    effect: ImBotRouteEffect::None,
                };
            }
            if is_active_session_executing {
                ImBotRouteOutcome {
                    reply_text: "Queued steer instruction for active run.".into(),
                    effect: ImBotRouteEffect::SteerActiveTurn {
                        instruction: prompt,
                    },
                }
            } else {
                ImBotRouteOutcome {
                    reply_text: "Task started on desktop.".into(),
                    effect: ImBotRouteEffect::StartTurn {
                        request_id,
                        prompt,
                        workspace_dir: check_ws,
                    },
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImBotTurnPauseOrFinish {
    Idle,
    AwaitingApproval {
        request_id: String,
        tool_name: String,
        approval_key: String,
        reason: String,
    },
    Completed {
        session_id: String,
        assistant_summary: String,
    },
    Interrupted {
        turn_id: String,
    },
    Failed {
        error: String,
    },
}

/// UI-free coordinator wiring bidirectional Telegram/Feishu IM bot commands to `Store`
/// persistence and live `SessionRuntime` turn execution (approvals, mid-flight steers, stops).
pub struct ImBotRuntimeBridge {
    store: Store,
    workspace_dir: PathBuf,
    base_model_config: ModelConfig,
    policy_profile: PolicyProfile,
    language: Language,
    runtime: SessionHandle,
    active_turn_running: bool,
    pending_approval_id: Option<String>,
}

impl ImBotRuntimeBridge {
    pub fn new(
        store: Store,
        workspace_dir: PathBuf,
        base_model_config: ModelConfig,
        policy_profile: PolicyProfile,
        language: Language,
    ) -> Self {
        Self {
            store,
            workspace_dir,
            base_model_config,
            policy_profile,
            language,
            runtime: SessionRuntime::spawn(64),
            active_turn_running: false,
            pending_approval_id: None,
        }
    }

    pub fn workspace_dir(&self) -> &PathBuf {
        &self.workspace_dir
    }

    pub fn is_turn_running(&self) -> bool {
        self.active_turn_running
    }

    pub fn pending_approval_id(&self) -> Option<&str> {
        self.pending_approval_id.as_deref()
    }

    pub async fn shutdown(&self) -> Result<()> {
        self.runtime.submit(SessionOp::Shutdown).await
    }

    pub async fn poll_and_route_telegram_once(
        &mut self,
        tg_api_base_override: Option<&str>,
    ) -> Result<Vec<ImBotRouteOutcome>> {
        let state = self.store.load()?;
        let proxy = state.preferences.proxy.clone();
        let mut live_cfg = state.preferences.im_bots.clone();
        let actions =
            poll_telegram_updates_once(&mut live_cfg, &proxy, tg_api_base_override).await?;
        if actions.is_empty() {
            return Ok(Vec::new());
        }

        let mut reload = self.store.load()?;
        reload.preferences.im_bots = live_cfg;
        self.store.save(&reload)?;

        let mut outcomes = Vec::with_capacity(actions.len());
        for (chat_id, act) in actions {
            let outcome = self.apply_and_dispatch(act, tg_api_base_override).await?;
            let current = self.store.load()?;
            if current.preferences.im_bots.enabled && current.preferences.im_bots.telegram.enabled {
                let _ = send_telegram_bot_message(
                    &current.preferences.im_bots.telegram.bot_token,
                    chat_id,
                    &outcome.reply_text,
                    &current.preferences.proxy,
                    tg_api_base_override,
                )
                .await;
            }
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    pub async fn route_feishu_event(
        &mut self,
        raw_json: &str,
        tg_api_base_override: Option<&str>,
    ) -> Result<(Option<Value>, Option<ImBotRouteOutcome>)> {
        let mut state = self.store.load()?;
        let (challenge, parsed) =
            verify_or_parse_feishu_event(&mut state.preferences.im_bots, raw_json)?;
        if challenge.is_some() {
            return Ok((challenge, None));
        }
        self.store.save(&state)?;
        let Some((_chat_id, action)) = parsed else {
            return Ok((None, None));
        };
        let outcome = self
            .apply_and_dispatch(action, tg_api_base_override)
            .await?;
        let current = self.store.load()?;
        if current.preferences.im_bots.enabled && current.preferences.im_bots.feishu.enabled {
            let _ = send_feishu_webhook_card(
                &current.preferences.im_bots.feishu,
                "IM Command Ack",
                "info",
                &outcome.reply_text,
                &current.preferences.proxy,
            )
            .await;
        }
        Ok((None, Some(outcome)))
    }

    async fn apply_and_dispatch(
        &mut self,
        action: InboundBotAction,
        _tg_api_base_override: Option<&str>,
    ) -> Result<ImBotRouteOutcome> {
        let mut state = self.store.load()?;
        if state.active_id.trim().is_empty() || !state.sessions.contains_key(&state.active_id) {
            let sid = format!("im-session-{}", new_id());
            state
                .sessions
                .insert(sid.clone(), Session::new(sid.clone(), "IM Bot Session"));
            state.active_id = sid;
        }
        let active_id = state.active_id.clone();
        let fallback_model = if !state.preferences.model.trim().is_empty() {
            state.preferences.model.clone()
        } else {
            self.base_model_config.model.clone()
        };
        let mut session_model = state.sessions.get(&active_id).and_then(|s| s.model.clone());
        let mut effort = state.preferences.reasoning_effort;
        let run_count = usize::from(self.active_turn_running);

        let outcome = apply_inbound_im_bot_action(
            action,
            &state.preferences.im_bots,
            &mut self.workspace_dir,
            &mut session_model,
            &fallback_model,
            &mut effort,
            run_count,
            self.active_turn_running,
            self.language,
        );

        state.preferences.reasoning_effort = effort;
        if let Some(sess) = state.sessions.get_mut(&active_id) {
            sess.model = session_model.clone();
        }
        self.store.save(&state)?;

        match &outcome.effect {
            ImBotRouteEffect::None
            | ImBotRouteEffect::BindCompleted
            | ImBotRouteEffect::StateMutated => {}
            ImBotRouteEffect::ResolvePendingApproval { allow } => {
                if let Some(req_id) = self.pending_approval_id.take() {
                    let decision = if *allow {
                        ToolApprovalDecision::AllowOnce
                    } else {
                        ToolApprovalDecision::Deny {
                            reason: Some("Denied from IM Bot".into()),
                        }
                    };
                    self.runtime
                        .submit(SessionOp::ApproveTool {
                            request_id: req_id,
                            decision,
                        })
                        .await?;
                }
            }
            ImBotRouteEffect::StopActiveTurn => {
                if self.active_turn_running {
                    self.runtime.submit(SessionOp::Interrupt).await?;
                }
            }
            ImBotRouteEffect::SteerActiveTurn { instruction } => {
                self.runtime
                    .submit(SessionOp::Steer {
                        instruction: instruction.clone(),
                    })
                    .await?;
            }
            ImBotRouteEffect::StartTurn {
                prompt,
                workspace_dir,
                ..
            } => {
                let mut reloaded = self.store.load()?;
                let sess = reloaded
                    .sessions
                    .get_mut(&active_id)
                    .expect("active session initialized");
                sess.cwd = Some(workspace_dir.to_string_lossy().into_owned());
                sess.messages.push(Message::user(prompt.clone()));
                let messages = sess.messages.clone();
                let effective_model = sess
                    .model
                    .clone()
                    .filter(|m| !m.trim().is_empty())
                    .unwrap_or(fallback_model);
                self.store.save(&reloaded)?;

                let mut model_cfg = self.base_model_config.clone();
                model_cfg.model = effective_model;
                let mut spec = AgentAssemblySpec::new(workspace_dir, model_cfg);
                spec.reasoning_effort = Some(reloaded.preferences.reasoning_effort);
                spec.policy_options.profile = self.policy_profile;
                spec.policy_options.sandbox_config = SandboxConfig {
                    mode: reloaded.preferences.sandbox_mode,
                    allow_network: reloaded.preferences.sandbox_allow_network,
                    ..Default::default()
                };
                spec.skills = Some(SkillRegistry::with_workspace_skills(workspace_dir));

                self.active_turn_running = true;
                self.pending_approval_id = None;
                self.runtime
                    .submit(SessionOp::SubmitTurn {
                        messages,
                        spec: Box::new(spec),
                    })
                    .await?;
            }
        }

        Ok(outcome)
    }

    /// Drives the active `SessionRuntime` turn until it either pauses on a tool approval
    /// (emitting bidirectional approval alerts to configured IM channels) or finishes/interrupts
    /// (persisting the updated session and emitting summary/milestone notifications).
    pub async fn drive_active_turn_until_pause_or_finish(
        &mut self,
        tg_api_base_override: Option<&str>,
    ) -> Result<ImBotTurnPauseOrFinish> {
        if !self.active_turn_running {
            return Ok(ImBotTurnPauseOrFinish::Idle);
        }

        while let Some(ev) = self.runtime.recv_event().await {
            match ev {
                SessionEvent::TurnStarted { .. } | SessionEvent::Compacted { .. } => {}
                SessionEvent::QuestionRequested { .. } => {}
                SessionEvent::Agent(agent_ev) => {
                    if let AgentEvent::ToolCallStarted(started) = agent_ev {
                        let name = started.name;
                        let snap = self.store.load()?;
                        if matches!(
                            snap.preferences.im_bots.reply_granularity,
                            BotReplyGranularity::MilestonesAndSummary
                                | BotReplyGranularity::DetailedStream
                        ) {
                            self.broadcast_bot_notification(
                                &snap.preferences.im_bots,
                                &snap.preferences.proxy,
                                "Tool Milestone",
                                "info",
                                &format!("Running tool `{name}`..."),
                                tg_api_base_override,
                            )
                            .await;
                        }
                    }
                }
                SessionEvent::ApprovalRequested {
                    request_id,
                    call,
                    reason,
                    approval_key,
                } => {
                    self.pending_approval_id = Some(request_id.clone());
                    let snap = self.store.load()?;
                    let alert_body = format!(
                        "Tool `{}` (`{approval_key}`) requires approval: {reason}\nReply `/approve` or `/deny`.",
                        call.name
                    );
                    self.broadcast_bot_notification(
                        &snap.preferences.im_bots,
                        &snap.preferences.proxy,
                        "Approval Required",
                        "approval",
                        &alert_body,
                        tg_api_base_override,
                    )
                    .await;
                    return Ok(ImBotTurnPauseOrFinish::AwaitingApproval {
                        request_id,
                        tool_name: call.name,
                        approval_key,
                        reason,
                    });
                }
                SessionEvent::TurnCompleted { messages, .. } => {
                    self.active_turn_running = false;
                    self.pending_approval_id = None;
                    let summary = messages
                        .iter()
                        .rev()
                        .find(|m| {
                            m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty()
                        })
                        .map(|m| m.content.trim().to_string())
                        .unwrap_or_else(|| "Turn completed.".into());

                    let mut snap = self.store.load()?;
                    let sid = snap.active_id.clone();
                    if let Some(sess) = snap.sessions.get_mut(&sid) {
                        sess.messages = messages;
                    }
                    let bots_cfg = snap.preferences.im_bots.clone();
                    let proxy_cfg = snap.preferences.proxy.clone();
                    self.store.save(&snap)?;

                    self.broadcast_bot_notification(
                        &bots_cfg,
                        &proxy_cfg,
                        "Task Completed",
                        "completed",
                        &summary,
                        tg_api_base_override,
                    )
                    .await;
                    return Ok(ImBotTurnPauseOrFinish::Completed {
                        session_id: sid,
                        assistant_summary: summary,
                    });
                }
                SessionEvent::TurnInterrupted { turn_id } => {
                    self.active_turn_running = false;
                    self.pending_approval_id = None;
                    let snap = self.store.load()?;
                    self.broadcast_bot_notification(
                        &snap.preferences.im_bots,
                        &snap.preferences.proxy,
                        "Task Interrupted",
                        "warning",
                        &format!("Interrupted active turn `{turn_id}`."),
                        tg_api_base_override,
                    )
                    .await;
                    return Ok(ImBotTurnPauseOrFinish::Interrupted { turn_id });
                }
                SessionEvent::TurnFailed { error, .. } => {
                    self.active_turn_running = false;
                    self.pending_approval_id = None;
                    let snap = self.store.load()?;
                    self.broadcast_bot_notification(
                        &snap.preferences.im_bots,
                        &snap.preferences.proxy,
                        "Task Failed",
                        "failed",
                        &error,
                        tg_api_base_override,
                    )
                    .await;
                    return Ok(ImBotTurnPauseOrFinish::Failed { error });
                }
            }
        }

        self.active_turn_running = false;
        Ok(ImBotTurnPauseOrFinish::Idle)
    }

    async fn broadcast_bot_notification(
        &self,
        cfg: &ImBotGatewayConfig,
        proxy: &ProxyConfig,
        title: &str,
        status_tag: &str,
        body: &str,
        tg_api_base_override: Option<&str>,
    ) {
        if !cfg.enabled {
            return;
        }
        if cfg.telegram.enabled {
            if let Some(chat_id) = cfg.telegram.bound_chat_id {
                let text = format!("{title}\n\n{body}");
                let _ = send_telegram_bot_message(
                    &cfg.telegram.bot_token,
                    chat_id,
                    &text,
                    proxy,
                    tg_api_base_override,
                )
                .await;
            }
        }
        if cfg.feishu.enabled && !cfg.feishu.webhook_url.trim().is_empty() {
            let _ = send_feishu_webhook_card(&cfg.feishu, title, status_tag, body, proxy).await;
        }
    }
}
