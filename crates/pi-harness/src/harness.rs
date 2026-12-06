//! Lightweight Codex-style app-server harness.
//!
//! The transport is JSON-RPC over newline-delimited stdio. It intentionally
//! keeps protocol types separate from the Pi UI and exposes stable thread/turn
//! lifecycle events for desktop and IDE hosts.

use anyhow::{Context, Result};
use pi_agent_core::{
    runtime::{PolicyProfile, RuntimeCapabilities},
    session::Session,
    types::{EngineKind, Message},
    ModelConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader, BufWriter},
    sync::{broadcast, mpsc, Mutex},
    task::AbortHandle,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    #[serde(default)]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    pub id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessEvent {
    pub thread_id: String,
    pub turn_id: String,
    pub event: pi_agent_core::types::AgentEvent,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct HarnessConfig {
    pub server_name: &'static str,
    pub default_engine: EngineKind,
    pub default_session_title: &'static str,
    pub enable_session_aliases: bool,
}

type SteerQueueMap = HashMap<String, Arc<std::sync::Mutex<VecDeque<String>>>>;

#[derive(Clone)]
pub(crate) struct HarnessServerCore {
    config: HarnessConfig,
    workspace_dir: PathBuf,
    model_config: ModelConfig,
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    turns: Arc<Mutex<HashMap<String, AbortHandle>>>,
    steer_queues: Arc<Mutex<SteerQueueMap>>,
    lsp_managers: Arc<Mutex<HashMap<PathBuf, Arc<pi_agent_core::lsp::LspManager>>>>,
    pending_approvals: Arc<
        Mutex<
            HashMap<
                String,
                tokio::sync::oneshot::Sender<pi_agent_core::runtime::ToolApprovalDecision>,
            >,
        >,
    >,
    event_bus: broadcast::Sender<Value>,
}

impl HarnessServerCore {
    pub(crate) fn new(
        workspace_dir: impl Into<PathBuf>,
        model_config: ModelConfig,
        config: HarnessConfig,
    ) -> Self {
        let model_config = hydrate_credentials(model_config, config.default_engine);
        let (event_bus, _) = broadcast::channel(256);
        Self {
            config,
            workspace_dir: workspace_dir.into(),
            model_config,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            turns: Arc::new(Mutex::new(HashMap::new())),
            steer_queues: Arc::new(Mutex::new(HashMap::new())),
            lsp_managers: Arc::new(Mutex::new(HashMap::new())),
            pending_approvals: Arc::new(Mutex::new(HashMap::new())),
            event_bus,
        }
    }

    pub async fn handle_request<W>(
        &self,
        request: JsonRpcRequest,
        writer: Arc<Mutex<BufWriter<W>>>,
    ) -> JsonRpcResponse
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let id = request.id.clone();
        let result =
            match request.method.as_str() {
                "initialize" => self.initialize(),
                "thread/list" => self.thread_list().await,
                "session/list" if self.config.enable_session_aliases => self.thread_list().await,
                "thread/start" => self.thread_start(&request.params).await,
                "session/start" if self.config.enable_session_aliases => {
                    self.thread_start(&request.params).await
                }
                "thread/read" => self.thread_read(&request.params).await,
                "session/read" if self.config.enable_session_aliases => {
                    self.thread_read(&request.params).await
                }
                "thread/resume" => self.thread_resume(&request.params).await,
                "session/resume" if self.config.enable_session_aliases => {
                    self.thread_resume(&request.params).await
                }
                "thread/import" => self.thread_import(&request.params).await,
                "session/import" if self.config.enable_session_aliases => {
                    self.thread_import(&request.params).await
                }
                "thread/export" => self.thread_export(&request.params).await,
                "session/export" if self.config.enable_session_aliases => {
                    self.thread_export(&request.params).await
                }
                "session/fork" => self.session_fork(&request.params).await,
                "turn/start" => self.turn_start(&request.params, writer).await,
                "turn/steer" => self.turn_steer(&request.params).await,
                "turn/interrupt" => self.turn_interrupt(&request.params).await,
                "approval/respond" => self.approval_respond(&request.params).await,
                "model/list" => self.model_list(),
                "tools/list" => self.tools_list(),
                "skills/list" => self.skills_list(),
                "mcpServer/list" => self.mcp_server_list(),
                "lsp/diagnostics" => self.lsp_diagnostics(&request.params).await,
                "review/start" => self.review_start(&request.params).await,
                "turn/diff" => self.turn_diff().await,
                "ide/context" => serde_json::from_value::<
                    pi_agent_core::ide_context::IdeContextSnapshot,
                >(request.params.clone())
                .context("invalid IdeContextSnapshot payload")
                .and_then(|snap| {
                    pi_agent_core::ide_context::write_ide_context_snapshot(
                        &pi_agent_core::ide_context::default_ide_context_path(),
                        &snap,
                    )?;
                    Ok(json!({ "ok": true }))
                }),
                "ide/context/read" => {
                    let snap = pi_agent_core::ide_context::read_ide_context_snapshot(
                        &pi_agent_core::ide_context::default_ide_context_path(),
                    );
                    serde_json::to_value(snap).map_err(Into::into)
                }
                "auth/providers" => Ok(json!({
                    "api_key": true,
                    "oauth": [
                        "chatgpt",
                        "deepseek",
                        "anthropic",
                        "gemini",
                        "azure_openai",
                        "aws_bedrock",
                        "provider",
                        "pi",
                        "custom"
                    ],
                })),
                "shutdown" => Ok(json!({"ok": true})),
                method => Err(anyhow::anyhow!("unknown method: {method}")),
            };
        match result {
            Ok(result) => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(result),
                error: None,
            },
            Err(error) => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(JsonRpcError {
                    code: -32000,
                    message: error.to_string(),
                    data: None,
                }),
            },
        }
    }

    pub async fn run_stdio(self) -> Result<()> {
        let stdin = BufReader::new(tokio::io::stdin());
        let stdout = BufWriter::new(tokio::io::stdout());
        self.run_stream(stdin, stdout).await
    }

    pub async fn run_stream<R, W>(&self, reader: R, writer: W) -> Result<()>
    where
        R: tokio::io::AsyncRead + Unpin,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        self.run_client_stream(reader, writer, None, false).await
    }

    pub async fn run_tcp(&self, addr: &str, auth_token: Option<String>) -> Result<()> {
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .with_context(|| format!("Failed to bind harness TCP listener on {addr}"))?;
        let local_addr = listener.local_addr()?;
        eprintln!(
            "{}",
            json!({
                "harness_listen": format!("tcp:{local_addr}"),
                "token_required": auth_token.is_some(),
            })
        );
        loop {
            let (stream, _) = listener.accept().await?;
            let server = self.clone();
            let tok = auth_token.clone();
            tokio::spawn(async move {
                let (r, w) = stream.into_split();
                let _ = server.run_client_stream(r, w, tok, true).await;
            });
        }
    }

    #[cfg(unix)]
    pub async fn run_unix_socket(
        &self,
        socket_path: &Path,
        auth_token: Option<String>,
    ) -> Result<()> {
        if socket_path.exists() {
            let _ = std::fs::remove_file(socket_path);
        }
        if let Some(parent) = socket_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let listener = tokio::net::UnixListener::bind(socket_path).with_context(|| {
            format!(
                "Failed to bind harness unix socket {}",
                socket_path.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600));
        }
        eprintln!(
            "{}",
            json!({
                "harness_listen": format!("unix:{}", socket_path.display()),
                "token_required": auth_token.is_some(),
            })
        );
        loop {
            let (stream, _) = listener.accept().await?;
            let server = self.clone();
            let tok = auth_token.clone();
            tokio::spawn(async move {
                let (r, w) = stream.into_split();
                let _ = server.run_client_stream(r, w, tok, true).await;
            });
        }
    }

    async fn run_client_stream<R, W>(
        &self,
        reader: R,
        writer: W,
        expected_token: Option<String>,
        subscribe_broadcast: bool,
    ) -> Result<()>
    where
        R: tokio::io::AsyncRead + Unpin,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let mut lines = BufReader::new(reader).lines();
        let writer = Arc::new(Mutex::new(BufWriter::new(writer)));
        let mut authed = expected_token.is_none();

        let broadcast_task = if subscribe_broadcast {
            let mut rx = self.event_bus.subscribe();
            let w_clone = writer.clone();
            Some(tokio::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(msg) => {
                            if write_json(&w_clone, &msg).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }))
        } else {
            None
        };

        while let Some(line) = lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let request: JsonRpcRequest = match serde_json::from_str(&line) {
                Ok(req) => req,
                Err(err) => {
                    let resp = JsonRpcResponse {
                        jsonrpc: "2.0",
                        id: None,
                        result: None,
                        error: Some(JsonRpcError {
                            code: -32700,
                            message: format!("invalid JSON-RPC request: {err}"),
                            data: None,
                        }),
                    };
                    write_json(&writer, &resp).await?;
                    continue;
                }
            };

            if !authed {
                let supplied = request
                    .params
                    .get("token")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if matches!(request.method.as_str(), "initialize" | "auth/handshake")
                    && expected_token.as_deref() == Some(supplied)
                {
                    authed = true;
                } else {
                    let resp = JsonRpcResponse {
                        jsonrpc: "2.0",
                        id: request.id,
                        result: None,
                        error: Some(JsonRpcError {
                            code: -32001,
                            message: "unauthorized: pass valid `params.token` on initialize".into(),
                            data: None,
                        }),
                    };
                    write_json(&writer, &resp).await?;
                    continue;
                }
            }

            let shutdown = request.method == "shutdown";
            let response = self.handle_request(request, writer.clone()).await;
            write_json(&writer, &response).await?;
            if shutdown {
                break;
            }
        }
        if let Some(handle) = broadcast_task {
            handle.abort();
        }
        Ok(())
    }

    fn initialize(&self) -> Result<Value> {
        Ok(json!({
            "server": self.config.server_name,
            "protocol": 1,
            "engine": self.config.default_engine,
            "capabilities": RuntimeCapabilities::for_engine(self.config.default_engine),
        }))
    }

    async fn thread_start(&self, params: &Value) -> Result<Value> {
        let engine = parse_harness_engine(params, self.config.default_engine)?;
        if !engine.is_compiled() {
            anyhow::bail!("engine is not enabled in this build");
        }
        let id = params
            .get("thread_id")
            .or_else(|| params.get("session_id"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("thread-{}", pi_agent_core::auth::random_id_for_tests()));
        let default_title = if engine == self.config.default_engine {
            self.config.default_session_title
        } else {
            match engine {
                EngineKind::CodexCompatible => "New Codex session",
                EngineKind::PiNative => "New Pi session",
            }
        };
        let title = params
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(default_title);
        let mut session = Session::new(id.clone(), title);
        session.set_engine(engine);
        if let Some(codex_thread_id) = params.get("codex_thread_id").and_then(Value::as_str) {
            if engine == EngineKind::CodexCompatible {
                session.mark_codex_thread(codex_thread_id);
            } else {
                session.codex_thread_id = Some(codex_thread_id.to_string());
            }
        }
        self.sessions.lock().await.insert(id, session.clone());
        Ok(serde_json::to_value(session)?)
    }

    async fn thread_list(&self) -> Result<Value> {
        let sessions = self.sessions.lock().await;
        let steer = self.steer_queues.lock().await;
        let mut list: Vec<Value> = sessions
            .values()
            .map(|s| {
                json!({
                    "thread_id": s.id,
                    "title": s.title,
                    "message_count": s.messages.len(),
                    "updated_at": s.updated_at,
                    "running": steer.contains_key(&s.id),
                    "source": "memory",
                })
            })
            .collect();
        let shared = pi_agent_core::cli_handoff::list_shared_sessions(
            &pi_agent_core::cli_handoff::default_shared_sessions_dir(),
        );
        for s in shared {
            if !sessions.contains_key(&s.id) {
                list.push(json!({
                    "thread_id": s.id,
                    "title": s.title,
                    "message_count": s.messages.len(),
                    "updated_at": s.updated_at,
                    "running": false,
                    "source": "shared_disk",
                }));
            }
        }
        Ok(json!({ "threads": list }))
    }

    async fn thread_read(&self, params: &Value) -> Result<Value> {
        let id = required_thread_id(params)?;
        let sessions = self.sessions.lock().await;
        let session = sessions.get(id).cloned().context("thread not found")?;
        Ok(serde_json::to_value(session)?)
    }

    async fn thread_resume(&self, params: &Value) -> Result<Value> {
        let id = required_thread_id(params)?;
        {
            let sessions = self.sessions.lock().await;
            if let Some(existing) = sessions.get(id) {
                return Ok(serde_json::to_value(existing)?);
            }
        }
        let session = pi_agent_core::cli_handoff::load_shared_session(
            &pi_agent_core::cli_handoff::default_shared_sessions_dir(),
            id,
        )
        .with_context(|| format!("thread `{id}` not found in memory or shared sessions"))?;
        self.sessions
            .lock()
            .await
            .insert(session.id.clone(), session.clone());
        Ok(serde_json::to_value(session)?)
    }

    async fn thread_import(&self, params: &Value) -> Result<Value> {
        let raw = params
            .get("session")
            .or_else(|| params.get("raw"))
            .context("session payload is required")?;
        let mut session = if let Some(raw) = raw.as_str() {
            Session::import_codex_json(raw)?
        } else {
            Session::from_codex_value(raw)?
        };
        if !session.engine.is_compiled() {
            session.set_engine(EngineKind::default());
        }
        let id = session.id.clone();
        self.sessions.lock().await.insert(id, session.clone());
        Ok(serde_json::to_value(session)?)
    }

    async fn thread_export(&self, params: &Value) -> Result<Value> {
        let id = required_thread_id(params)?;
        let sessions = self.sessions.lock().await;
        let session = sessions.get(id).cloned().context("thread not found")?;
        Ok(session.export_codex_value())
    }

    async fn session_fork(&self, params: &Value) -> Result<Value> {
        let parent_id = required_thread_id(params)?;
        let engine = parse_harness_engine(params, self.config.default_engine)?;
        if !engine.is_compiled() {
            anyhow::bail!("engine is not enabled in this build");
        }
        let mut sessions = self.sessions.lock().await;
        let parent = sessions
            .get(parent_id)
            .cloned()
            .context("thread not found")?;
        let id = params
            .get("new_thread_id")
            .or_else(|| params.get("new_session_id"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("fork-{}", pi_agent_core::auth::random_id_for_tests()));
        let fork = parent.fork(id.clone(), engine);
        sessions.insert(id, fork.clone());
        Ok(serde_json::to_value(fork)?)
    }

    async fn turn_start<W>(&self, params: &Value, writer: Arc<Mutex<BufWriter<W>>>) -> Result<Value>
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let thread_id = required_thread_id(params)?.to_owned();
        let prompt = params
            .get("input")
            .or_else(|| params.get("prompt"))
            .and_then(Value::as_str)
            .context("turn input is required")?
            .to_owned();
        let turn_id = params
            .get("turn_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("turn-{}", pi_agent_core::auth::random_id_for_tests()));
        let (mut messages, engine) = {
            let sessions = self.sessions.lock().await;
            let session = sessions
                .get(&thread_id)
                .cloned()
                .context("thread not found")?;
            (session.messages, session.engine)
        };
        let requested_policy = parse_harness_policy(params)?;
        messages.push(Message::user(prompt));
        let interactive_approvals = params
            .get("interactive_approvals")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let workspace = self.workspace_dir.clone();
        let model_config = self.model_config.clone();
        let sessions = self.sessions.clone();
        let turns = self.turns.clone();
        let steer_queues = self.steer_queues.clone();
        let event_bus = self.event_bus.clone();
        let pending_approvals = self.pending_approvals.clone();
        let thread_for_task = thread_id.clone();
        let turn_for_task = turn_id.clone();
        let (event_tx, mut event_rx) = mpsc::channel(128);
        let worker = tokio::spawn(async move {
            let profile =
                requested_policy.unwrap_or_else(|| PolicyProfile::default_for_engine(engine));
            let mut spec =
                pi_agent_core::session_runtime::AgentAssemblySpec::new(workspace, model_config);
            spec.policy_options.profile = profile;
            let mut approval_forwarder = None;
            if interactive_approvals {
                let (approval_tx, mut approval_rx) =
                    mpsc::channel::<pi_agent_core::agent::ToolApprovalRequest>(16);
                spec.tool_approvals = Some(approval_tx);
                let writer_for_app = writer.clone();
                let pending_for_app = pending_approvals.clone();
                let tid = thread_for_task.clone();
                let turn_id_app = turn_for_task.clone();
                approval_forwarder = Some(tokio::spawn(async move {
                    while let Some(req) = approval_rx.recv().await {
                        let approval_id =
                            format!("apr-{}", pi_agent_core::auth::random_id_for_tests());
                        let (res_tx, res_rx) = tokio::sync::oneshot::channel();
                        pending_for_app
                            .lock()
                            .await
                            .insert(approval_id.clone(), res_tx);
                        let notification = json!({
                            "jsonrpc": "2.0",
                            "method": "approval/request",
                            "params": {
                                "approval_id": approval_id,
                                "thread_id": tid,
                                "turn_id": turn_id_app,
                                "tool_name": req.call.name,
                                "arguments": req.call.arguments,
                                "reason": req.reason,
                                "approval_key": req.approval_key,
                            },
                        });
                        let _ = write_json(&writer_for_app, &notification).await;
                        let decision = res_rx.await.unwrap_or(
                            pi_agent_core::runtime::ToolApprovalDecision::Deny { reason: None },
                        );
                        let _ = req.decision.send(decision);
                    }
                }));
            }
            let agent = pi_agent_core::session_runtime::AgentAssembler::assemble(spec);
            steer_queues
                .lock()
                .await
                .insert(thread_for_task.clone(), agent.steer_queue.clone());
            let task = tokio::spawn(async move {
                let mut messages = messages;
                let result = agent.run_turn(&mut messages, event_tx).await;
                (result, messages)
            });
            let mut task = Box::pin(task);
            let mut outcome = None;
            loop {
                tokio::select! {
                    Some(event) = event_rx.recv() => {
                        let notification = json!({
                            "jsonrpc": "2.0",
                            "method": "turn/event",
                            "params": HarnessEvent {
                                thread_id: thread_for_task.clone(),
                                turn_id: turn_for_task.clone(),
                                event,
                            },
                        });
                        let _ = event_bus.send(notification.clone());
                        let _ = write_json(&writer, &notification).await;
                    }
                    result = &mut task, if outcome.is_none() => {
                        outcome = Some(result.context("turn task failed")?);
                    }
                    else => break,
                }
                if outcome.is_some() && event_rx.is_empty() {
                    break;
                }
            }
            if let Some(handle) = approval_forwarder {
                handle.abort();
            }
            let (result, messages) = outcome.context("turn did not produce a result")?;
            let mut sessions = sessions.lock().await;
            if let Some(session) = sessions.get_mut(&thread_for_task) {
                session.messages = messages
                    .into_iter()
                    .filter(|message| message.role != pi_agent_core::types::Role::System)
                    .collect();
                session.updated_at = current_time_ms();
            }
            let completed = json!({
                "jsonrpc": "2.0",
                "method": "turn/completed",
                "params": {
                    "thread_id": thread_for_task,
                    "turn_id": turn_for_task,
                    "ok": result.is_ok(),
                },
            });
            let _ = event_bus.send(completed.clone());
            let _ = write_json(&writer, &completed).await;
            steer_queues.lock().await.remove(&thread_for_task);
            turns.lock().await.remove(&turn_for_task);
            Ok::<(), anyhow::Error>(())
        });
        self.turns
            .lock()
            .await
            .insert(turn_id.clone(), worker.abort_handle());
        Ok(json!({
            "thread_id": thread_id,
            "turn_id": turn_id,
            "status": "running",
        }))
    }

    async fn turn_steer(&self, params: &Value) -> Result<Value> {
        let thread_id = required_thread_id(params)?.to_owned();
        let message = params
            .get("message")
            .or_else(|| params.get("input"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("steer message/input is required")?
            .to_owned();
        let queue = self.steer_queues.lock().await.get(&thread_id).cloned();
        if let Some(q) = queue {
            if let Ok(mut guard) = q.lock() {
                guard.push_back(message.clone());
            }
            let _ = self.event_bus.send(json!({
                "jsonrpc": "2.0",
                "method": "turn/steered",
                "params": {
                    "thread_id": thread_id,
                    "message": message,
                },
            }));
            Ok(json!({ "thread_id": thread_id, "accepted": true }))
        } else {
            Ok(json!({
                "thread_id": thread_id,
                "accepted": false,
                "reason": "no active turn running on thread"
            }))
        }
    }

    async fn lsp_diagnostics(&self, params: &Value) -> Result<Value> {
        let ws = params
            .get("workspace_dir")
            .or_else(|| params.get("workspaceDir"))
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| self.workspace_dir.clone());
        let file_path = params
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mgr = {
            let mut guard = self.lsp_managers.lock().await;
            guard
                .entry(ws.clone())
                .or_insert_with(|| Arc::new(pi_agent_core::lsp::LspManager::new(ws)))
                .clone()
        };
        let diags = mgr.diagnostics(file_path).await?;
        Ok(json!({ "diagnostics": diags }))
    }

    async fn turn_interrupt(&self, params: &Value) -> Result<Value> {
        let turn_id = required_string(params, "turn_id")?;
        let handle = self.turns.lock().await.remove(turn_id);
        if let Some(handle) = handle {
            handle.abort();
            Ok(json!({"turn_id": turn_id, "status": "interrupted"}))
        } else {
            Ok(json!({"turn_id": turn_id, "status": "not_found"}))
        }
    }

    async fn approval_respond(&self, params: &Value) -> Result<Value> {
        let approval_id = params
            .get("approval_id")
            .or_else(|| params.get("requestId"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .context("approval_id is required")?;
        let decision = if let Some(raw) = params.get("decision").and_then(Value::as_str) {
            match raw.trim().to_ascii_lowercase().as_str() {
                "allow_once" | "approve" | "allow" => {
                    pi_agent_core::runtime::ToolApprovalDecision::AllowOnce
                }
                "allow_session" | "allow_for_session" => {
                    pi_agent_core::runtime::ToolApprovalDecision::AllowForSession
                }
                _ => pi_agent_core::runtime::ToolApprovalDecision::Deny { reason: None },
            }
        } else if params
            .get("allow")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            pi_agent_core::runtime::ToolApprovalDecision::AllowOnce
        } else {
            pi_agent_core::runtime::ToolApprovalDecision::Deny { reason: None }
        };
        let sender = self.pending_approvals.lock().await.remove(approval_id);
        if let Some(tx) = sender {
            let _ = tx.send(decision);
            Ok(json!({ "approval_id": approval_id, "resolved": true }))
        } else {
            Ok(json!({ "approval_id": approval_id, "resolved": false }))
        }
    }

    fn tools_list(&self) -> Result<Value> {
        let registry = pi_agent_core::tools::standard_tools(&self.workspace_dir);
        let tools: Vec<Value> = registry
            .iter_tools()
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name(),
                    "description": tool.description(),
                    "parameters": tool.parameters_schema(),
                })
            })
            .collect();
        Ok(json!({ "tools": tools }))
    }

    fn model_list(&self) -> Result<Value> {
        let catalog = pi_agent_core::codex_config::load_default_model_catalog();
        Ok(json!({
            "active_model": self.model_config.model,
            "provider": self.model_config.provider,
            "models": catalog.into_iter().map(|entry| json!({
                "slug": entry.slug,
                "display_name": entry.display_name,
                "description": entry.description,
                "supported_reasoning_levels": entry.supported_reasoning_levels,
            })).collect::<Vec<_>>(),
        }))
    }

    fn skills_list(&self) -> Result<Value> {
        let registry =
            pi_agent_core::skills::SkillRegistry::with_workspace_skills(&self.workspace_dir);
        let items: Vec<Value> = registry
            .all()
            .iter()
            .map(|skill| {
                json!({
                    "id": skill.id,
                    "name": skill.name,
                    "description": skill.description,
                    "category": skill.category,
                })
            })
            .collect();
        Ok(json!({ "skills": items }))
    }

    fn mcp_server_list(&self) -> Result<Value> {
        let mut servers = pi_agent_core::mcp::builtin_presets();
        if let Some(dir) = pi_agent_core::codex_config::default_codex_dir() {
            for discovered in pi_agent_core::mcp::discover_codex_mcp_servers(&dir) {
                if !servers.iter().any(|s| s.id == discovered.id) {
                    servers.push(discovered);
                }
            }
        }
        Ok(json!({
            "servers": servers.into_iter().map(|s| json!({
                "id": s.id,
                "name": s.name,
                "transport": format!("{:?}", s.transport),
                "command": s.command,
                "url": s.url,
                "enabled": s.enabled,
            })).collect::<Vec<_>>()
        }))
    }

    async fn review_start(&self, params: &Value) -> Result<Value> {
        let base = params.get("base").and_then(Value::as_str);
        let staged = params
            .get("staged")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let diff = crate::headless::collect_git_diff_for_review(&self.workspace_dir, base, staged)?;
        let prompt = crate::headless::build_structured_review_prompt(&diff);
        Ok(json!({
            "base": base.unwrap_or("working_tree"),
            "diff_bytes": diff.len(),
            "diff": diff,
            "prompt": prompt,
        }))
    }

    async fn run_git_diff_bounded(
        workspace: &Path,
        args: &[&str],
        max_bytes: usize,
    ) -> Result<Vec<u8>> {
        use tokio::io::AsyncReadExt;
        let mut cmd = tokio::process::Command::new("git");
        cmd.args(args)
            .current_dir(workspace)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let mut child = cmd.spawn().context("Failed to execute git diff")?;
        let mut stdout = child.stdout.take();
        let fut = async move {
            let mut out = Vec::new();
            if let Some(ref mut pipe) = stdout {
                let mut buf = [0u8; 8192];
                while let Ok(n) = pipe.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    if out.len() < max_bytes {
                        let keep = n.min(max_bytes - out.len());
                        out.extend_from_slice(&buf[..keep]);
                    }
                }
            }
            let _ = child.wait().await;
            out
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), fut)
            .await
            .context("git diff timed out")
    }

    async fn turn_diff(&self) -> Result<Value> {
        let (stat_res, diff_res) = tokio::join!(
            Self::run_git_diff_bounded(&self.workspace_dir, &["diff", "--stat"], 256 * 1024),
            Self::run_git_diff_bounded(
                &self.workspace_dir,
                &["diff", "--no-color"],
                2 * 1024 * 1024
            ),
        );
        Ok(json!({
            "stat": String::from_utf8_lossy(&stat_res?).into_owned(),
            "diff": String::from_utf8_lossy(&diff_res?).into_owned(),
        }))
    }
}

#[cfg(feature = "codex-harness")]
#[derive(Clone)]
pub struct CodexHarnessServer(HarnessServerCore);

#[cfg(feature = "codex-harness")]
impl CodexHarnessServer {
    pub fn new(workspace_dir: impl Into<PathBuf>, model_config: ModelConfig) -> Self {
        Self(HarnessServerCore::new(
            workspace_dir,
            model_config,
            HarnessConfig {
                server_name: "codex-native",
                default_engine: EngineKind::CodexCompatible,
                default_session_title: "New Codex session",
                enable_session_aliases: false,
            },
        ))
    }

    pub async fn handle_request<W>(
        &self,
        request: JsonRpcRequest,
        writer: Arc<Mutex<BufWriter<W>>>,
    ) -> JsonRpcResponse
    where
        W: AsyncWrite + Unpin + Send + 'static,
    {
        self.0.handle_request(request, writer).await
    }

    pub async fn run_stdio(self) -> Result<()> {
        self.0.run_stdio().await
    }

    pub async fn run_stream<R, W>(&self, reader: R, writer: W) -> Result<()>
    where
        R: tokio::io::AsyncRead + Unpin,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        self.0.run_stream(reader, writer).await
    }

    pub async fn run_tcp(&self, addr: &str, auth_token: Option<String>) -> Result<()> {
        self.0.run_tcp(addr, auth_token).await
    }

    #[cfg(unix)]
    pub async fn run_unix_socket(
        &self,
        socket_path: &Path,
        auth_token: Option<String>,
    ) -> Result<()> {
        self.0.run_unix_socket(socket_path, auth_token).await
    }
}

fn hydrate_credentials(mut model_config: ModelConfig, default_engine: EngineKind) -> ModelConfig {
    if model_config.api_key.is_some() {
        return model_config;
    }
    let env_provider = match default_engine {
        EngineKind::PiNative => std::env::var("PI_NATIVE_AUTH_PROVIDER")
            .or_else(|_| std::env::var("PI_AUTH_PROVIDER"))
            .or_else(|_| std::env::var("APP_AUTH_PROVIDER"))
            .or_else(|_| std::env::var("CODEX_NATIVE_AUTH_PROVIDER")),
        EngineKind::CodexCompatible => std::env::var("CODEX_NATIVE_AUTH_PROVIDER")
            .or_else(|_| std::env::var("APP_AUTH_PROVIDER")),
    };
    let Some(provider) = env_provider
        .ok()
        .and_then(|value| pi_agent_core::auth::AuthProvider::parse(&value))
    else {
        return model_config;
    };
    if let Ok(records) = pi_agent_core::auth::CredentialStore::new(
        pi_agent_core::auth::CredentialStore::default_path(),
    )
    .load()
    {
        if let Some(record) = records.get(&provider) {
            model_config.api_key = Some(record.access_token.clone());
        }
    }
    model_config
}

async fn write_json<W>(writer: &Arc<Mutex<BufWriter<W>>>, value: &impl Serialize) -> Result<()>
where
    W: AsyncWrite + Unpin + Send + 'static,
{
    let line = serde_json::to_string(value)?;
    let mut writer = writer.lock().await;
    writer.write_all(line.as_bytes()).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await?;
    Ok(())
}

fn parse_harness_engine(params: &Value, default_engine: EngineKind) -> Result<EngineKind> {
    let Some(raw) = params.get("engine").filter(|value| !value.is_null()) else {
        return Ok(default_engine);
    };
    let Some(raw_str) = raw.as_str() else {
        anyhow::bail!("unsupported engine: {raw}");
    };
    let trimmed = raw_str.trim();
    if trimmed.is_empty() {
        return Ok(default_engine);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "pi_native" | "pi" => Ok(EngineKind::PiNative),
        "codex_compatible" | "codex" => Ok(EngineKind::CodexCompatible),
        other => anyhow::bail!("unsupported engine: {other}"),
    }
}

fn parse_harness_policy(params: &Value) -> Result<Option<PolicyProfile>> {
    let Some(raw) = params.get("policy").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let Some(raw_str) = raw.as_str() else {
        anyhow::bail!("unsupported policy: {raw}");
    };
    let trimmed = raw_str.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "strict" | "codex_strict" => Ok(Some(PolicyProfile::CodexStrict)),
        "balanced" | "pi_balanced" => Ok(Some(PolicyProfile::PiBalanced)),
        "unrestricted" | "pi_unrestricted" => Ok(Some(PolicyProfile::PiUnrestricted)),
        other => anyhow::bail!("unsupported policy: {other}"),
    }
}

fn required_thread_id(params: &Value) -> Result<&str> {
    params
        .get("thread_id")
        .or_else(|| params.get("threadId"))
        .or_else(|| params.get("session_id"))
        .or_else(|| params.get("sessionId"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .context("thread_id is required")
}

fn required_string<'a>(params: &'a Value, name: &str) -> Result<&'a str> {
    params
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .with_context(|| format!("{name} is required"))
}

fn current_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(all(test, feature = "codex-harness"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn initialize_and_thread_start_are_protocol_stable() {
        let server = CodexHarnessServer::new(".", ModelConfig::default());
        let output = Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())));
        let init = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "initialize".into(),
                    params: Value::Null,
                },
                output.clone(),
            )
            .await;
        assert!(init.error.is_none());
        let expected_engine = serde_json::to_value(EngineKind::default()).unwrap();
        assert_eq!(
            init.result
                .as_ref()
                .and_then(|value| value.pointer("/capabilities/engine")),
            Some(&expected_engine)
        );
        assert_eq!(
            init.result
                .as_ref()
                .and_then(|value| value.pointer("/capabilities/approvals"))
                .and_then(Value::as_bool),
            Some(true)
        );
        let thread = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "thread/start".into(),
                    params: json!({"title":"Imported"}),
                },
                output,
            )
            .await;
        assert_eq!(
            thread.result.as_ref().and_then(|value| value.get("engine")),
            Some(&expected_engine)
        );
    }

    #[cfg(feature = "pi-native")]
    #[tokio::test]
    async fn thread_start_supports_pi_native_engine() {
        let server = CodexHarnessServer::new(".", ModelConfig::default());
        let output = Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())));
        let thread = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/start".into(),
                    params: json!({"engine": "pi_native"}),
                },
                output,
            )
            .await;
        assert!(thread.error.is_none());
        assert_eq!(
            thread
                .result
                .as_ref()
                .and_then(|value| value.get("engine"))
                .and_then(Value::as_str),
            Some("pi_native")
        );
        assert_eq!(
            thread
                .result
                .as_ref()
                .and_then(|value| value.get("title"))
                .and_then(Value::as_str),
            Some("New Pi session")
        );
    }

    #[cfg(all(feature = "codex-harness", not(feature = "pi-native")))]
    #[tokio::test]
    async fn codex_only_build_rejects_pi_native_engine() {
        let server = CodexHarnessServer::new(".", ModelConfig::default());
        let output = Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())));
        let start = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/start".into(),
                    params: json!({"engine": "pi_native"}),
                },
                output.clone(),
            )
            .await;
        assert!(start.error.is_some());

        let codex_thread = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "codex-base"}),
                },
                output.clone(),
            )
            .await;
        assert!(codex_thread.error.is_none());

        let fork = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "session/fork".into(),
                    params: json!({"thread_id": "codex-base", "engine": "pi_native"}),
                },
                output,
            )
            .await;
        assert!(fork.error.is_some());
    }

    #[cfg(feature = "pi-native")]
    #[tokio::test]
    async fn imported_threads_can_be_exported_and_forked() {
        let server = CodexHarnessServer::new(".", ModelConfig::default());
        let output = Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())));
        let imported = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/import".into(),
                    params: json!({
                        "session": {
                            "thread_id": "codex-import",
                            "items": [{"type":"user_message","content":"hello"}]
                        }
                    }),
                },
                output.clone(),
            )
            .await;
        assert!(imported.error.is_none());
        let exported = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "thread/export".into(),
                    params: json!({"thread_id":"codex-import"}),
                },
                output.clone(),
            )
            .await;
        assert_eq!(
            exported
                .result
                .as_ref()
                .and_then(|value| value.get("thread_id"))
                .and_then(Value::as_str),
            Some("codex-import")
        );
        let fork = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "session/fork".into(),
                    params: json!({"thread_id":"codex-import","engine":"pi_native"}),
                },
                output,
            )
            .await;
        assert_eq!(
            fork.result
                .as_ref()
                .and_then(|value| value.get("engine"))
                .and_then(Value::as_str),
            Some("pi_native")
        );

        let ide_resp = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(4)),
                    method: "ide/context".into(),
                    params: json!({
                        "editor": "VS Code",
                        "active_file": "src/main.rs",
                        "cursor_line": 10
                    }),
                },
                output_clone_unused_check(),
            )
            .await;
        assert!(ide_resp.error.is_none());
    }

    #[cfg(feature = "pi-native")]
    fn output_clone_unused_check() -> Arc<Mutex<BufWriter<tokio::io::Sink>>> {
        Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())))
    }
}
