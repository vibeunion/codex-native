//! Lightweight Codex-style app-server harness.
//!
//! The transport is JSON-RPC over newline-delimited stdio, TCP, or Unix domain
//! sockets. It keeps protocol types separate from the desktop UI and exposes
//! stable thread/turn lifecycle events for desktop and IDE hosts.

use anyhow::{Context, Result};
use cnx_runtime::{
    ide_context::IdeContextSnapshot,
    runtime::{PolicyProfile, RuntimeCapabilities},
    sandbox::{SandboxConfig, SandboxMode},
    session::Session,
    types::{EngineKind, Message},
    ModelConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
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
    pub event: cnx_runtime::types::AgentEvent,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct HarnessConfig {
    pub server_name: &'static str,
    pub default_engine: EngineKind,
    pub default_session_title: &'static str,
    pub enable_session_aliases: bool,
}

type SteerQueueMap = HashMap<String, Arc<std::sync::Mutex<VecDeque<String>>>>;
type PendingApprovalsMap = Arc<
    Mutex<
        HashMap<String, tokio::sync::oneshot::Sender<cnx_runtime::runtime::ToolApprovalDecision>>,
    >,
>;
type PendingQuestionsMap =
    Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<cnx_runtime::UserQuestionResponse>>>>;

#[derive(Clone)]
pub(crate) struct ActiveTurnControl {
    pub(crate) thread_id: String,
    pub(crate) steer_queue: Arc<std::sync::Mutex<VecDeque<String>>>,
    pub(crate) worker_abort: Option<AbortHandle>,
    pub(crate) child_aborts: Arc<std::sync::Mutex<Vec<AbortHandle>>>,
    pub(crate) approval_ids: Arc<std::sync::Mutex<Vec<String>>>,
    pub(crate) question_ids: Arc<std::sync::Mutex<Vec<String>>>,
}

impl ActiveTurnControl {
    fn abort_all_tasks(&self) {
        if let Some(ref handle) = self.worker_abort {
            handle.abort();
        }
        if let Ok(mut children) = self.child_aborts.lock() {
            for handle in children.drain(..) {
                handle.abort();
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn cleanup_turn_state(
    thread_id: &str,
    turn_id: &str,
    expected_queue: &Arc<std::sync::Mutex<VecDeque<String>>>,
    turns: &Arc<Mutex<HashMap<String, ActiveTurnControl>>>,
    steer_queues: &Arc<Mutex<SteerQueueMap>>,
    pending_approvals: &PendingApprovalsMap,
    pending_questions: &PendingQuestionsMap,
    approval_ids: &Arc<std::sync::Mutex<Vec<String>>>,
    question_ids: &Arc<std::sync::Mutex<Vec<String>>>,
) {
    turns.lock().await.remove(turn_id);
    {
        let mut steer_guard = steer_queues.lock().await;
        if steer_guard
            .get(thread_id)
            .is_some_and(|existing| Arc::ptr_eq(existing, expected_queue))
        {
            steer_guard.remove(thread_id);
        }
    }
    let apr_to_remove: Vec<String> = approval_ids
        .lock()
        .map(|mut ids| std::mem::take(&mut *ids))
        .unwrap_or_default();
    if !apr_to_remove.is_empty() {
        let mut apr_guard = pending_approvals.lock().await;
        for id in apr_to_remove {
            apr_guard.remove(&id);
        }
    }
    let qst_to_remove: Vec<String> = question_ids
        .lock()
        .map(|mut ids| std::mem::take(&mut *ids))
        .unwrap_or_default();
    if !qst_to_remove.is_empty() {
        let mut qst_guard = pending_questions.lock().await;
        for id in qst_to_remove {
            qst_guard.remove(&id);
        }
    }
}

struct TurnCleanupGuard {
    armed: bool,
    thread_id: String,
    turn_id: String,
    steer_queue: Arc<std::sync::Mutex<VecDeque<String>>>,
    turns: Arc<Mutex<HashMap<String, ActiveTurnControl>>>,
    steer_queues: Arc<Mutex<SteerQueueMap>>,
    pending_approvals: PendingApprovalsMap,
    pending_questions: PendingQuestionsMap,
    child_aborts: Arc<std::sync::Mutex<Vec<AbortHandle>>>,
    approval_ids: Arc<std::sync::Mutex<Vec<String>>>,
    question_ids: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Drop for TurnCleanupGuard {
    fn drop(&mut self) {
        if let Ok(mut children) = self.child_aborts.lock() {
            for handle in children.drain(..) {
                handle.abort();
            }
        }
        if !self.armed {
            return;
        }
        let thread_id = self.thread_id.clone();
        let turn_id = self.turn_id.clone();
        let steer_queue = self.steer_queue.clone();
        let turns = self.turns.clone();
        let steer_queues = self.steer_queues.clone();
        let pending_approvals = self.pending_approvals.clone();
        let pending_questions = self.pending_questions.clone();
        let approval_ids = self.approval_ids.clone();
        let question_ids = self.question_ids.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                cleanup_turn_state(
                    &thread_id,
                    &turn_id,
                    &steer_queue,
                    &turns,
                    &steer_queues,
                    &pending_approvals,
                    &pending_questions,
                    &approval_ids,
                    &question_ids,
                )
                .await;
            });
        }
    }
}

#[derive(Clone)]
pub(crate) struct HarnessServerCore {
    config: HarnessConfig,
    workspace_dir: PathBuf,
    model_config: ModelConfig,
    pub(crate) sessions: Arc<Mutex<HashMap<String, Session>>>,
    pub(crate) turns: Arc<Mutex<HashMap<String, ActiveTurnControl>>>,
    pub(crate) steer_queues: Arc<Mutex<SteerQueueMap>>,
    pub(crate) session_preapproved_keys: Arc<Mutex<HashMap<String, HashSet<String>>>>,
    lsp_managers: Arc<Mutex<HashMap<PathBuf, Arc<cnx_runtime::lsp::LspManager>>>>,
    pub(crate) mcp_manager: Arc<cnx_runtime::mcp::McpManager>,
    pub(crate) pending_approvals: PendingApprovalsMap,
    pub(crate) pending_questions: PendingQuestionsMap,
    pub(crate) ide_context_path: PathBuf,
    pub(crate) latest_ide_context: Arc<Mutex<Option<IdeContextSnapshot>>>,
    pub(crate) audit_log_path: Option<PathBuf>,
    pub(crate) provider_registry_path: Option<PathBuf>,
    pub(crate) credential_store_path: PathBuf,
    pub(crate) load_external_codex_rules: bool,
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
        let provider_registry_path =
            cnx_runtime::default_managed_data_dir().map(|dir| dir.join("providers.json"));
        Self {
            config,
            workspace_dir: workspace_dir.into(),
            model_config,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            turns: Arc::new(Mutex::new(HashMap::new())),
            steer_queues: Arc::new(Mutex::new(HashMap::new())),
            session_preapproved_keys: Arc::new(Mutex::new(HashMap::new())),
            lsp_managers: Arc::new(Mutex::new(HashMap::new())),
            mcp_manager: Arc::new(cnx_runtime::mcp::McpManager::new()),
            pending_approvals: Arc::new(Mutex::new(HashMap::new())),
            pending_questions: Arc::new(Mutex::new(HashMap::new())),
            ide_context_path: cnx_runtime::ide_context::default_ide_context_path(),
            latest_ide_context: Arc::new(Mutex::new(None)),
            audit_log_path: Some(cnx_runtime::default_audit_log_path()),
            provider_registry_path,
            credential_store_path: cnx_runtime::auth::CredentialStore::default_path(),
            load_external_codex_rules: true,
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
        let result = match request.method.as_str() {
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
            "question/respond" => self.question_respond(&request.params).await,
            "model/list" => self.model_list(&request.params).await,
            "model/select" => self.model_select(&request.params).await,
            "tools/list" => self.tools_list(),
            "skills/list" => self.skills_list(),
            "mcpServer/list" => self.mcp_server_list(),
            "mcpServer/connect" => self.mcp_server_connect(&request.params).await,
            "mcpServer/disconnect" => self.mcp_server_disconnect(&request.params),
            "workflow/journal" => self.workflow_journal(&request.params),
            "workflow/export_fixture" => self.workflow_export_fixture(&request.params),
            "workflow/verify_fixture" => self.workflow_verify_fixture(&request.params),
            "lsp/diagnostics" => self.lsp_diagnostics(&request.params).await,
            "review/start" => self.review_start(&request.params).await,
            "turn/diff" => self.turn_diff().await,
            "ide/context" => self.ide_context_write(&request.params).await,
            "ide/context/read" => self.ide_context_read().await,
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

            let is_notification = request.id.is_none();
            let shutdown = request.method == "shutdown";
            let response = self.handle_request(request, writer.clone()).await;
            if !is_notification {
                write_json(&writer, &response).await?;
            }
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

    async fn ide_context_write(&self, params: &Value) -> Result<Value> {
        let snap: IdeContextSnapshot =
            serde_json::from_value(params.clone()).context("invalid IdeContextSnapshot payload")?;
        cnx_runtime::ide_context::write_ide_context_snapshot(&self.ide_context_path, &snap)?;
        *self.latest_ide_context.lock().await = Some(snap);
        Ok(json!({ "ok": true }))
    }

    async fn ide_context_read(&self) -> Result<Value> {
        let cached = self.latest_ide_context.lock().await.clone();
        let snap = cached.or_else(|| {
            cnx_runtime::ide_context::read_ide_context_snapshot(&self.ide_context_path)
        });
        Ok(serde_json::to_value(snap)?)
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
            .unwrap_or_else(|| format!("thread-{}", cnx_runtime::auth::random_id_for_tests()));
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
        if let Some(cwd) = params
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            session.cwd = Some(cwd.to_string());
        }
        if let Some(model) = params
            .get("model")
            .or_else(|| params.get("model_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            session.model = Some(model.to_string());
        }
        if let Some(provider) = params
            .get("provider")
            .or_else(|| params.get("model_provider"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            session.model_provider = Some(provider.to_string());
        }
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
        let shared = cnx_runtime::cli_handoff::list_shared_sessions(
            &cnx_runtime::cli_handoff::default_shared_sessions_dir(),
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
        let session = cnx_runtime::cli_handoff::load_shared_session(
            &cnx_runtime::cli_handoff::default_shared_sessions_dir(),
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

    /// Switch the model for a thread. With the embedded engine there is no
    /// persistent process to reconfigure: the selection is stored on the
    /// session and applied when the next turn assembles its agent.
    async fn model_select(&self, params: &Value) -> Result<Value> {
        let thread_id = required_thread_id(params)?;
        let model = params
            .get("model")
            .or_else(|| params.get("model_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .context("model is required")?
            .to_string();
        let provider = params
            .get("provider")
            .or_else(|| params.get("model_provider"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string);
        let mut sessions = self.sessions.lock().await;
        let session = sessions.get_mut(thread_id).context("thread not found")?;
        session.model = Some(model.clone());
        if let Some(provider) = provider.clone() {
            session.model_provider = Some(provider.clone());
        }
        Ok(json!({
            "thread_id": thread_id,
            "model": model,
            "provider": session.model_provider,
        }))
    }

    async fn session_fork(&self, params: &Value) -> Result<Value> {
        let parent_id = required_thread_id(params)?;
        let engine = parse_harness_engine(params, self.config.default_engine)?;
        if !engine.is_compiled() {
            anyhow::bail!("engine is not enabled in this build");
        }
        let sessions = self.sessions.lock().await;
        let parent = sessions
            .get(parent_id)
            .cloned()
            .context("thread not found")?;
        let id = params
            .get("new_thread_id")
            .or_else(|| params.get("new_session_id"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("fork-{}", cnx_runtime::auth::random_id_for_tests()));
        let fork = parent.fork(id.clone(), engine);
        drop(sessions);
        let mut sessions = self.sessions.lock().await;
        sessions.insert(id, fork.clone());
        Ok(serde_json::to_value(fork)?)
    }

    async fn resolve_ide_snapshot_for_turn(
        &self,
        params: &Value,
        turn_workspace: &Path,
    ) -> Option<IdeContextSnapshot> {
        if params.get("include_ide_context").and_then(Value::as_bool) == Some(false) {
            return None;
        }
        if let Some(inline_val) = params
            .get("ide_context")
            .or_else(|| params.get("ideContext"))
            .filter(|v| !v.is_null())
        {
            if let Ok(snap) = serde_json::from_value::<IdeContextSnapshot>(inline_val.clone()) {
                return Some(snap);
            }
        }
        let snap = match self.latest_ide_context.lock().await.clone() {
            Some(cached) => Some(cached),
            None => cnx_runtime::ide_context::read_ide_context_snapshot(&self.ide_context_path),
        }?;
        if let Some(ref snap_ws) = snap
            .workspace
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            let snap_path = Path::new(snap_ws);
            let canon_turn = cnx_protocol::paths::canonicalize_clean(turn_workspace)
                .unwrap_or_else(|_| turn_workspace.to_path_buf());
            let canon_snap = cnx_protocol::paths::canonicalize_clean(snap_path)
                .unwrap_or_else(|_| snap_path.to_path_buf());
            if canon_snap != canon_turn && !canon_turn.starts_with(&canon_snap) {
                return None;
            }
        }
        Some(snap)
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
            .unwrap_or_default()
            .to_owned();
        let images = parse_turn_images(params)?;
        let turn_skills = parse_turn_string_list(params, "skills")?;
        let turn_files = parse_turn_string_list(params, "files")?;
        if prompt.trim().is_empty() && images.is_empty() {
            anyhow::bail!("turn input is required");
        }
        let requested_policy = parse_harness_policy(params)?;
        let requested_sandbox = parse_turn_sandbox(params)?;
        let param_model = params
            .get("model")
            .or_else(|| params.get("model_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let param_provider = params
            .get("provider")
            .or_else(|| params.get("model_provider"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let param_cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir());

        let turn_id = params
            .get("turn_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("turn-{}", cnx_runtime::auth::random_id_for_tests()));

        if self.steer_queues.lock().await.contains_key(&thread_id) {
            anyhow::bail!("a turn is already running on thread `{thread_id}`");
        }

        let (engine, turn_workspace, saved_model, saved_provider) = {
            let mut sessions = self.sessions.lock().await;
            let session = sessions.get_mut(&thread_id).context("thread not found")?;
            if let Some(ref cwd) = param_cwd {
                session.cwd = Some(cwd.display().to_string());
            }
            if let Some(ref m) = param_model {
                session.model = Some(m.clone());
            }
            if let Some(ref p) = param_provider {
                session.model_provider = Some(p.clone());
            }
            let effective_ws = param_cwd
                .clone()
                .unwrap_or_else(|| session.effective_workspace(&self.workspace_dir));
            (
                session.engine,
                effective_ws,
                session.model.clone(),
                session.model_provider.clone(),
            )
        };

        // `initialize` advertises `capabilities.approvals: true`, so interactive
        // approval forwarding is enabled by default unless the caller explicitly
        // opts out (`"interactive_approvals": false`).
        let interactive_approvals = params
            .get("interactive_approvals")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let resolved_target = cnx_runtime::turn_runner::resolve_runtime_target(
            &self.model_config,
            saved_model.as_deref(),
            saved_provider.as_deref(),
            self.provider_registry_path.as_deref(),
            &self.credential_store_path,
        );
        let creds_for_turn =
            cnx_runtime::auth::CredentialStore::new(self.credential_store_path.clone());

        let ide_snapshot = self
            .resolve_ide_snapshot_for_turn(params, &turn_workspace)
            .await;
        let preapproved_for_thread = self
            .session_preapproved_keys
            .lock()
            .await
            .get(&thread_id)
            .cloned()
            .unwrap_or_default();

        let steer_queue = Arc::new(std::sync::Mutex::new(VecDeque::new()));
        let child_aborts: Arc<std::sync::Mutex<Vec<AbortHandle>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let turn_approval_ids: Arc<std::sync::Mutex<Vec<String>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let turn_question_ids: Arc<std::sync::Mutex<Vec<String>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));

        self.steer_queues
            .lock()
            .await
            .insert(thread_id.clone(), steer_queue.clone());

        let sessions = self.sessions.clone();
        let turns = self.turns.clone();
        let steer_queues = self.steer_queues.clone();
        let session_preapproved_keys = self.session_preapproved_keys.clone();
        let mcp_manager = self.mcp_manager.clone();
        let event_bus = self.event_bus.clone();
        let pending_approvals = self.pending_approvals.clone();
        let pending_questions = self.pending_questions.clone();
        let audit_log_path = self.audit_log_path.clone();
        let load_external_codex_rules = self.load_external_codex_rules;
        let thread_for_task = thread_id.clone();
        let turn_for_task = turn_id.clone();
        let steer_queue_for_worker = steer_queue.clone();
        let child_aborts_for_worker = child_aborts.clone();
        let approval_ids_for_worker = turn_approval_ids.clone();
        let question_ids_for_worker = turn_question_ids.clone();
        let (event_tx, mut event_rx) = mpsc::channel(128);

        let worker = tokio::spawn(async move {
            let mut cleanup_guard = TurnCleanupGuard {
                armed: true,
                thread_id: thread_for_task.clone(),
                turn_id: turn_for_task.clone(),
                steer_queue: steer_queue_for_worker.clone(),
                turns: turns.clone(),
                steer_queues: steer_queues.clone(),
                pending_approvals: pending_approvals.clone(),
                pending_questions: pending_questions.clone(),
                child_aborts: child_aborts_for_worker.clone(),
                approval_ids: approval_ids_for_worker.clone(),
                question_ids: question_ids_for_worker.clone(),
            };

            let profile =
                requested_policy.unwrap_or_else(|| PolicyProfile::default_for_engine(engine));
            let mut spec = cnx_runtime::session_runtime::AgentAssemblySpec::new(
                turn_workspace.clone(),
                resolved_target.model_config.clone(),
            );
            spec.apply_project_codex_defaults = true;
            spec.extra_headers = resolved_target.extra_headers.clone();
            spec.prompt_cache_key = Some(thread_for_task.clone());
            spec.policy_options.profile = profile;
            if let Some(sb) = requested_sandbox {
                spec.policy_options.sandbox_config = sb;
            }
            spec.policy_options.preapproved_keys = preapproved_for_thread;
            spec.policy_options.audit_log_path = audit_log_path;
            spec.policy_options.audit_session_id = thread_for_task.clone();
            if load_external_codex_rules && engine == EngineKind::CodexCompatible {
                spec.policy_options.approval_rules =
                    cnx_runtime::load_default_codex_approval_rules();
            }
            spec.skills = Some(cnx_runtime::skills::SkillRegistry::with_workspace_skills(
                &turn_workspace,
            ));
            spec.mcp_manager = Some(mcp_manager.clone());
            spec.register_mcp_deferred_threshold =
                Some(Some(cnx_runtime::DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD));
            spec.steer_queue = Some(steer_queue_for_worker.clone());

            let canon_ws = cnx_protocol::paths::canonicalize_clean(&turn_workspace)
                .unwrap_or_else(|_| turn_workspace.clone());
            let resolve_ctx_path = |raw: &str| -> PathBuf {
                let p = Path::new(raw);
                let candidate = if p.is_absolute() {
                    cnx_protocol::paths::strip_windows_verbatim_path(p.to_path_buf())
                } else {
                    cnx_protocol::paths::join_relative_components(&canon_ws, p)
                };
                cnx_protocol::paths::canonicalize_clean(&candidate).unwrap_or(candidate)
            };
            let mut active_ctx_paths: Vec<PathBuf> =
                turn_files.iter().map(|f| resolve_ctx_path(f)).collect();
            if let Some(ref snap) = ide_snapshot {
                if let Some(active_file) = snap
                    .active_file
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    active_ctx_paths.push(resolve_ctx_path(active_file));
                }
                if let Some(ide_block) =
                    cnx_runtime::ide_context::format_ide_context_prompt(snap, &turn_workspace)
                {
                    spec.prompt_options.local_memory_appendix = Some(ide_block);
                }
            }
            spec.prompt_options.active_context_paths = active_ctx_paths;

            let (question_tx, mut question_rx) =
                mpsc::unbounded_channel::<cnx_runtime::UserQuestionRequest>();
            spec.question_handler = Some(question_tx);
            {
                let writer_for_q = writer.clone();
                let pending_for_q = pending_questions.clone();
                let q_ids_track = question_ids_for_worker.clone();
                let tid_q = thread_for_task.clone();
                let turn_id_q = turn_for_task.clone();
                let q_handle = tokio::spawn(async move {
                    while let Some(req) = question_rx.recv().await {
                        let question_id = req.id.clone();
                        let (res_tx, res_rx) = tokio::sync::oneshot::channel();
                        if let Ok(mut ids) = q_ids_track.lock() {
                            ids.push(question_id.clone());
                        }
                        pending_for_q
                            .lock()
                            .await
                            .insert(question_id.clone(), res_tx);
                        let notification = json!({
                            "jsonrpc": "2.0",
                            "method": "question/request",
                            "params": {
                                "question_id": question_id,
                                "thread_id": tid_q,
                                "turn_id": turn_id_q,
                                "questions": req.questions,
                            },
                        });
                        let _ = write_json(&writer_for_q, &notification).await;
                        let response = res_rx.await.unwrap_or(cnx_runtime::UserQuestionResponse {
                            answers: Vec::new(),
                            cancelled: true,
                        });
                        let _ = req.answer_tx.send(response);
                    }
                });
                if let Ok(mut aborts) = child_aborts_for_worker.lock() {
                    aborts.push(q_handle.abort_handle());
                }
            }

            if interactive_approvals {
                let (approval_tx, mut approval_rx) =
                    mpsc::channel::<cnx_runtime::agent::ToolApprovalRequest>(16);
                spec.tool_approvals = Some(approval_tx);
                let writer_for_app = writer.clone();
                let pending_for_app = pending_approvals.clone();
                let a_ids_track = approval_ids_for_worker.clone();
                let session_preapproved_for_app = session_preapproved_keys.clone();
                let tid = thread_for_task.clone();
                let turn_id_app = turn_for_task.clone();
                let a_handle = tokio::spawn(async move {
                    while let Some(req) = approval_rx.recv().await {
                        let approval_id =
                            format!("apr-{}", cnx_runtime::auth::random_id_for_tests());
                        let approval_key = req.approval_key.clone();
                        let (res_tx, res_rx) = tokio::sync::oneshot::channel();
                        if let Ok(mut ids) = a_ids_track.lock() {
                            ids.push(approval_id.clone());
                        }
                        pending_for_app
                            .lock()
                            .await
                            .insert(approval_id.clone(), res_tx);
                        let notification = json!({
                            "jsonrpc": "2.0",
                            "method": "approval/request",
                            "params": {
                                "approval_id": approval_id,
                                "requestId": approval_id,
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
                            cnx_runtime::runtime::ToolApprovalDecision::Deny { reason: None },
                        );
                        match &decision {
                            cnx_runtime::runtime::ToolApprovalDecision::AllowForSession => {
                                session_preapproved_for_app
                                    .lock()
                                    .await
                                    .entry(tid.clone())
                                    .or_default()
                                    .insert(approval_key);
                            }
                            cnx_runtime::runtime::ToolApprovalDecision::AllowAllForSession => {
                                let mut guard = session_preapproved_for_app.lock().await;
                                let set = guard.entry(tid.clone()).or_default();
                                set.insert("*".to_string());
                                set.insert(approval_key);
                            }
                            _ => {}
                        }
                        let _ = req.decision.send(decision);
                    }
                });
                if let Ok(mut aborts) = child_aborts_for_worker.lock() {
                    aborts.push(a_handle.abort_handle());
                }
            }

            // All engines run on the embedded Rust PiAgent; there is no
            // external process backend. Both modes share this execution path.
            let task = {
                let messages = {
                    let mut session_guard = sessions.lock().await;
                    let Some(session) = session_guard.get_mut(&thread_for_task) else {
                        return Err(anyhow::anyhow!("thread not found"));
                    };
                    session.messages.push(Message::user_with_attachments(
                        prompt.clone(),
                        turn_skills.clone(),
                        turn_files.clone(),
                        images.clone(),
                    ));
                    session.messages.clone()
                };
                let agent = cnx_runtime::session_runtime::AgentAssembler::assemble(spec);
                let failover_opts = resolved_target.failover_options_for_client(&agent.client);
                let run_handle = tokio::spawn(async move {
                    cnx_runtime::turn_runner::run_turn_with_failover(
                        agent,
                        messages,
                        event_tx,
                        creds_for_turn,
                        failover_opts,
                    )
                    .await
                });
                if let Ok(mut aborts) = child_aborts_for_worker.lock() {
                    aborts.push(run_handle.abort_handle());
                }
                run_handle
            };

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

            if let Ok(mut aborts) = child_aborts_for_worker.lock() {
                for handle in aborts.drain(..) {
                    handle.abort();
                }
            }
            let (result, messages) = outcome.context("turn did not produce a result")?;
            {
                let mut sessions = sessions.lock().await;
                if let Some(session) = sessions.get_mut(&thread_for_task) {
                    session.messages = messages
                        .into_iter()
                        .filter(|message| message.role != cnx_runtime::types::Role::System)
                        .collect();
                    session.updated_at = current_time_ms();
                }
            }
            let completed = json!({
                "jsonrpc": "2.0",
                "method": "turn/completed",
                "params": {
                    "thread_id": thread_for_task.clone(),
                    "turn_id": turn_for_task.clone(),
                    "ok": result.is_ok(),
                },
            });
            let _ = event_bus.send(completed.clone());
            let _ = write_json(&writer, &completed).await;

            cleanup_turn_state(
                &thread_for_task,
                &turn_for_task,
                &steer_queue_for_worker,
                &turns,
                &steer_queues,
                &pending_approvals,
                &pending_questions,
                &approval_ids_for_worker,
                &question_ids_for_worker,
            )
            .await;
            cleanup_guard.armed = false;
            Ok::<(), anyhow::Error>(())
        });

        let control = ActiveTurnControl {
            thread_id: thread_id.clone(),
            steer_queue,
            worker_abort: Some(worker.abort_handle()),
            child_aborts,
            approval_ids: turn_approval_ids,
            question_ids: turn_question_ids,
        };
        if !worker.is_finished() {
            self.turns.lock().await.insert(turn_id.clone(), control);
        }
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

    async fn question_respond(&self, params: &Value) -> Result<Value> {
        let question_id = params
            .get("question_id")
            .or_else(|| params.get("requestId"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .context("question_id is required")?;
        let cancelled = params
            .get("cancelled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let answers: Vec<Vec<String>> = params
            .get("answers")
            .and_then(Value::as_array)
            .map(|groups| {
                groups
                    .iter()
                    .map(|group| {
                        group
                            .as_array()
                            .map(|items| {
                                items
                                    .iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect::<Vec<String>>()
                            })
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let sender = self.pending_questions.lock().await.remove(question_id);
        if let Some(tx) = sender {
            let _ = tx.send(cnx_runtime::UserQuestionResponse { answers, cancelled });
            Ok(json!({ "question_id": question_id, "resolved": true }))
        } else {
            Ok(json!({ "question_id": question_id, "resolved": false }))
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
                .or_insert_with(|| Arc::new(cnx_runtime::lsp::LspManager::new(ws)))
                .clone()
        };
        let diags = mgr.diagnostics(file_path).await?;
        Ok(json!({ "diagnostics": diags }))
    }

    async fn turn_interrupt(&self, params: &Value) -> Result<Value> {
        let turn_id = required_string(params, "turn_id")?;
        let control = self.turns.lock().await.remove(turn_id);
        if let Some(control) = control {
            control.abort_all_tasks();
            cleanup_turn_state(
                &control.thread_id,
                turn_id,
                &control.steer_queue,
                &self.turns,
                &self.steer_queues,
                &self.pending_approvals,
                &self.pending_questions,
                &control.approval_ids,
                &control.question_ids,
            )
            .await;
            Ok(json!({
                "turn_id": turn_id,
                "thread_id": control.thread_id,
                "status": "interrupted"
            }))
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
        let deny_reason = params
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let decision = if let Some(raw) = params.get("decision").and_then(Value::as_str) {
            match raw.trim().to_ascii_lowercase().as_str() {
                "allow_once" | "approve" | "allow" => {
                    cnx_runtime::runtime::ToolApprovalDecision::AllowOnce
                }
                "allow_session" | "allow_for_session" => {
                    cnx_runtime::runtime::ToolApprovalDecision::AllowForSession
                }
                "allow_all" | "allow_all_for_session" => {
                    cnx_runtime::runtime::ToolApprovalDecision::AllowAllForSession
                }
                _ => cnx_runtime::runtime::ToolApprovalDecision::Deny {
                    reason: deny_reason,
                },
            }
        } else if params
            .get("allow")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            cnx_runtime::runtime::ToolApprovalDecision::AllowOnce
        } else {
            cnx_runtime::runtime::ToolApprovalDecision::Deny {
                reason: deny_reason,
            }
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
        let mut registry = cnx_runtime::tools::standard_tools(&self.workspace_dir);
        self.mcp_manager.register_tools_into(&mut registry);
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

    async fn model_list(&self, params: &Value) -> Result<Value> {
        let default_resolved = cnx_runtime::turn_runner::resolve_runtime_target(
            &self.model_config,
            None,
            None,
            self.provider_registry_path.as_deref(),
            &self.credential_store_path,
        );
        let mut active_model = default_resolved.model_config.model;
        let mut active_provider = default_resolved.model_config.provider;
        if let Ok(tid) = required_thread_id(params) {
            if let Some(session) = self.sessions.lock().await.get(tid) {
                let resolved = cnx_runtime::turn_runner::resolve_runtime_target(
                    &self.model_config,
                    session.model.as_deref(),
                    session.model_provider.as_deref(),
                    self.provider_registry_path.as_deref(),
                    &self.credential_store_path,
                );
                active_model = resolved.model_config.model;
                active_provider = resolved.model_config.provider;
            }
        }
        let catalog = cnx_runtime::codex_config::load_default_model_catalog();
        Ok(json!({
            "active_model": active_model,
            "provider": active_provider,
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
            cnx_runtime::skills::SkillRegistry::with_workspace_skills(&self.workspace_dir);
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

    fn discover_available_mcp_configs(&self) -> Vec<cnx_runtime::mcp::McpServerConfig> {
        let mut servers = cnx_runtime::mcp::builtin_presets();
        if let Some(dir) = cnx_runtime::codex_config::default_codex_dir() {
            for discovered in cnx_runtime::mcp::discover_codex_mcp_servers(&dir) {
                if !servers.iter().any(|s| s.id == discovered.id) {
                    servers.push(discovered);
                }
            }
        }
        servers
    }

    fn mcp_server_list(&self) -> Result<Value> {
        let servers = self.discover_available_mcp_configs();
        let connected_summaries = self.mcp_manager.server_summaries();
        let mut items: Vec<Value> = servers
            .into_iter()
            .map(|s| {
                let connected_info = connected_summaries.iter().find(|(id, _, _, _)| id == &s.id);
                let valid = s.is_config_valid();
                json!({
                    "id": s.id,
                    "name": s.name,
                    "transport": format!("{:?}", s.transport),
                    "command": s.command,
                    "url": s.url,
                    "enabled": s.enabled,
                    "config_valid": valid,
                    "config_issues": s.config_issues,
                    "connected": connected_info.is_some_and(|(_, _, _, ok)| *ok),
                    "tool_count": connected_info.map_or(0, |(_, _, count, _)| *count),
                })
            })
            .collect();
        for (id, name, count, ok) in connected_summaries {
            if !items
                .iter()
                .any(|entry| entry.get("id").and_then(Value::as_str) == Some(id.as_str()))
            {
                items.push(json!({
                    "id": id,
                    "name": name,
                    "transport": "Custom",
                    "command": "",
                    "url": "",
                    "enabled": true,
                    "config_valid": true,
                    "config_issues": [],
                    "connected": ok,
                    "tool_count": count,
                }));
            }
        }
        Ok(json!({ "servers": items }))
    }

    async fn mcp_server_connect(&self, params: &Value) -> Result<Value> {
        let config = if let Some(cfg_val) = params.get("server") {
            serde_json::from_value::<cnx_runtime::mcp::McpServerConfig>(cfg_val.clone())
                .context("invalid MCP server configuration")?
        } else {
            let server_id = required_string(params, "id")?;
            self.discover_available_mcp_configs()
                .into_iter()
                .find(|s| s.id == server_id || s.name == server_id)
                .with_context(|| format!("MCP server `{server_id}` not found"))?
        };
        let id = config.id.clone();
        let tools = self.mcp_manager.connect_server(config).await?;
        Ok(json!({
            "id": id,
            "connected": true,
            "tool_count": tools.len(),
            "tools": tools.into_iter().map(|t| t.name).collect::<Vec<_>>(),
        }))
    }

    fn mcp_server_disconnect(&self, params: &Value) -> Result<Value> {
        let server_id = required_string(params, "id")?;
        self.mcp_manager.disconnect_server(server_id);
        Ok(json!({ "id": server_id, "connected": false }))
    }

    fn workflow_journal(&self, params: &Value) -> Result<Value> {
        let run_id = required_string(params, "run_id")?;
        let events = cnx_runtime::workflow::load_workflow_journal(run_id)?;
        let reduced = cnx_runtime::workflow::reduce_workflow_journal(&events);
        Ok(json!({
            "run_id": run_id,
            "events": events,
            "snapshot": reduced.as_ref().map(|(s, _)| s),
            "tool_traces": reduced.map(|(_, t)| t).unwrap_or_default(),
        }))
    }

    fn workflow_export_fixture(&self, params: &Value) -> Result<Value> {
        let fixture = if let Some(snap_val) = params.get("snapshot").filter(|v| !v.is_null()) {
            let snap: cnx_runtime::workflow::WorkflowSnapshot =
                serde_json::from_value(snap_val.clone()).context("invalid snapshot payload")?;
            cnx_runtime::workflow::export_snapshot_replay_fixture(&snap, None)
        } else {
            let run_id = required_string(params, "run_id")?;
            let events = cnx_runtime::workflow::load_workflow_journal(run_id)?;
            cnx_runtime::workflow::export_workflow_replay_fixture(&events)?
        };
        let saved_path = if params.get("save").and_then(Value::as_bool).unwrap_or(false) {
            Some(
                cnx_runtime::workflow::save_replay_fixture_to_workspace(
                    &self.workspace_dir,
                    &fixture,
                )?
                .display()
                .to_string(),
            )
        } else {
            None
        };
        Ok(json!({
            "fixture": fixture,
            "saved_path": saved_path,
        }))
    }

    fn workflow_verify_fixture(&self, params: &Value) -> Result<Value> {
        let fixture_val = params
            .get("fixture")
            .filter(|v| !v.is_null())
            .context("fixture object is required")?;
        let fixture: cnx_runtime::workflow::WorkflowReplayFixture =
            serde_json::from_value(fixture_val.clone())
                .context("invalid WorkflowReplayFixture payload")?;
        let report = cnx_runtime::workflow::verify_workflow_replay_fixture(&fixture)?;
        Ok(serde_json::to_value(report)?)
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
        cnx_protocol::process::hide_tokio_console_window(&mut cmd);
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
        .and_then(|value| cnx_runtime::auth::AuthProvider::parse(&value))
    else {
        return model_config;
    };
    if let Ok(records) =
        cnx_runtime::auth::CredentialStore::new(cnx_runtime::auth::CredentialStore::default_path())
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

fn parse_turn_string_list(params: &Value, key: &str) -> Result<Vec<String>> {
    let Some(raw) = params.get(key) else {
        return Ok(Vec::new());
    };
    let items = raw
        .as_array()
        .with_context(|| format!("`{key}` must be an array of strings"))?;
    let mut out = Vec::new();
    for item in items {
        let text = item
            .as_str()
            .with_context(|| format!("`{key}` entries must be strings"))?;
        let trimmed = text.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

fn parse_turn_images(params: &Value) -> Result<Vec<cnx_runtime::types::ImageAttachment>> {
    let mut images = Vec::new();
    for key in ["images", "attachments"] {
        let Some(items) = params.get(key).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let mime = item
                .get("mime_type")
                .or_else(|| item.get("mimeType"))
                .and_then(Value::as_str)
                .unwrap_or("image/png")
                .to_string();
            let data = item
                .get("data_base64")
                .or_else(|| item.get("dataBase64"))
                .or_else(|| item.get("data"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if data.is_empty() {
                anyhow::bail!("image attachment missing base64 data");
            }
            images.push(cnx_runtime::types::ImageAttachment {
                mime_type: mime,
                data_base64: data,
                width: item.get("width").and_then(Value::as_u64).map(|v| v as u32),
                height: item.get("height").and_then(Value::as_u64).map(|v| v as u32),
            });
        }
    }
    Ok(images)
}

fn parse_turn_sandbox(params: &Value) -> Result<Option<SandboxConfig>> {
    let Some(raw) = params.get("sandbox").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let Some(raw_str) = raw.as_str() else {
        anyhow::bail!("unsupported sandbox: {raw}");
    };
    let trimmed = raw_str.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "read_only" | "readonly" | "read-only" => Ok(Some(SandboxConfig {
            mode: SandboxMode::ReadOnly,
            allow_network: false,
            ..SandboxConfig::default()
        })),
        "workspace_write" | "workspace-write" => Ok(Some(SandboxConfig {
            mode: SandboxMode::WorkspaceWrite,
            ..SandboxConfig::default()
        })),
        "danger_full_access" | "full_access" | "danger-full-access" | "full" => {
            Ok(Some(SandboxConfig {
                mode: SandboxMode::FullAccess,
                allow_network: true,
                ..SandboxConfig::default()
            }))
        }
        other => anyhow::bail!("unsupported sandbox: {other}"),
    }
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
    use tokio::io::AsyncReadExt;

    fn isolated_harness(dir: &Path, model_config: ModelConfig) -> CodexHarnessServer {
        let mut server = CodexHarnessServer::new(dir, model_config);
        server.0.ide_context_path = dir.join("ide_context.json");
        server.0.audit_log_path = Some(dir.join("audit.jsonl"));
        server.0.provider_registry_path = Some(dir.join("providers.json"));
        server.0.credential_store_path = dir.join("credentials.json");
        server.0.load_external_codex_rules = false;
        server
    }

    /// Reads one HTTP/1.1 request through `Content-Length` before the caller replies.
    ///
    /// A harness turn posts the system prompt and every tool schema. That body is
    /// larger than one socket read. Replying after a single 4096-byte `read` leaves
    /// the client blocked in its upload on Windows, so the 401 never surfaces and
    /// account failover does not run.
    async fn read_full_http_request(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::new();
        loop {
            let mut chunk = [0u8; 8192];
            let n = socket.read(&mut chunk).await.expect("read HTTP request");
            assert!(n > 0, "EOF before the HTTP request was complete");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(end) = buf.windows(4).position(|b| b == b"\r\n\r\n") {
                let header_end = end + 4;
                let headers = String::from_utf8_lossy(&buf[..end]).into_owned();
                let len = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .expect("Content-Length");
                if buf.len() >= header_end + len {
                    let body = buf[header_end..header_end + len].to_vec();
                    return (headers, body);
                }
            }
            assert!(buf.len() <= 8 * 1024 * 1024, "HTTP request exceeded 8 MiB");
        }
    }

    fn http_header_value<'a>(headers: &'a str, name: &str) -> &'a str {
        headers
            .lines()
            .find(|line| {
                line.len() > name.len()
                    && line.as_bytes().get(name.len()) == Some(&b':')
                    && line[..name.len()].eq_ignore_ascii_case(name)
            })
            .map(|line| line[name.len() + 1..].trim())
            .unwrap_or("")
    }

    async fn read_http_json_request(socket: &mut tokio::net::TcpStream) -> Value {
        let (_headers, body) = read_full_http_request(socket).await;
        serde_json::from_slice(&body).unwrap()
    }

    async fn write_sse_response(socket: &mut tokio::net::TcpStream, sse_body: &str) {
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    }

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

    #[cfg(feature = "cnx-native")]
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

    #[cfg(all(feature = "codex-harness", not(feature = "cnx-native")))]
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

    #[cfg(feature = "cnx-native")]
    #[tokio::test]
    async fn imported_threads_can_be_exported_and_forked() {
        let tmp = tempfile::tempdir().unwrap();
        let server = isolated_harness(tmp.path(), ModelConfig::default());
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

    #[tokio::test]
    async fn embedded_turn_completes_and_cleans_up_state() {
        let tmp = tempfile::tempdir().unwrap();
        let server = isolated_harness(
            tmp.path(),
            ModelConfig {
                provider: "openai-compatible".into(),
                model: "test-model".into(),
                api_base: Some("http://127.0.0.1:9/v1".into()),
                api_key: Some("sk-test".into()),
                temperature: 0.2,
                max_tokens: Some(128),
            },
        );
        let output = Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())));
        let thread = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "turn-embed"}),
                },
                output.clone(),
            )
            .await;
        assert!(thread.error.is_none());

        let started = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "turn/start".into(),
                    params: json!({"thread_id": "turn-embed", "input": "hello"}),
                },
                output.clone(),
            )
            .await;
        assert!(started.error.is_none());
        let turn_id = started
            .result
            .as_ref()
            .and_then(|value| value.get("turn_id"))
            .and_then(Value::as_str)
            .expect("turn_id")
            .to_string();

        let steered = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "turn/steer".into(),
                    params: json!({"thread_id": "turn-embed", "message": "adjust"}),
                },
                output.clone(),
            )
            .await;
        assert!(steered.error.is_none());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            if !server.0.turns.lock().await.contains_key(&turn_id)
                && !server
                    .0
                    .steer_queues
                    .lock()
                    .await
                    .contains_key("turn-embed")
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "turn state was not cleaned up after completion"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }

        let read = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(4)),
                    method: "thread/read".into(),
                    params: json!({"thread_id": "turn-embed"}),
                },
                output,
            )
            .await;
        assert!(read.error.is_none());
        let messages = read
            .result
            .as_ref()
            .and_then(|value| value.get("messages"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert!(messages.iter().any(|m| m
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|c| c.contains("hello"))));
    }

    #[tokio::test]
    async fn model_select_applies_to_subsequent_turns_and_model_list() {
        let tmp = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_base = format!("http://{}/v1", listener.local_addr().unwrap());

        let (seen_model_tx, seen_model_rx) = tokio::sync::oneshot::channel::<String>();
        let mock_llm = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let req = read_http_json_request(&mut socket).await;
            let _ = seen_model_tx.send(req["model"].as_str().unwrap_or_default().to_string());
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"switched ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            write_sse_response(&mut socket, sse).await;
        });

        let server = isolated_harness(
            tmp.path(),
            ModelConfig {
                provider: "openai-compatible".into(),
                model: "initial-default-model".into(),
                api_base: Some(api_base),
                api_key: Some("sk-harness-test".into()),
                temperature: 0.1,
                max_tokens: Some(128),
            },
        );
        let output = Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())));

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "t-model"}),
                },
                output.clone(),
            )
            .await;

        let selected = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "model/select".into(),
                    params: json!({
                        "thread_id": "t-model",
                        "model": "gpt-5.4-switched",
                        "provider": "openai"
                    }),
                },
                output.clone(),
            )
            .await;
        assert!(selected.error.is_none());

        let listed = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "model/list".into(),
                    params: json!({"thread_id": "t-model"}),
                },
                output.clone(),
            )
            .await;
        assert_eq!(
            listed
                .result
                .as_ref()
                .and_then(|v| v.get("active_model"))
                .and_then(Value::as_str),
            Some("gpt-5.4-switched")
        );

        let started = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(4)),
                    method: "turn/start".into(),
                    params: json!({"thread_id": "t-model", "input": "ping"}),
                },
                output.clone(),
            )
            .await;
        assert!(started.error.is_none());

        let observed = tokio::time::timeout(std::time::Duration::from_secs(5), seen_model_rx)
            .await
            .expect("LLM request should arrive")
            .unwrap();
        assert_eq!(observed, "gpt-5.4-switched");
        mock_llm.await.unwrap();
    }

    #[tokio::test]
    async fn interactive_approvals_default_true_gates_writes_and_persists_session_allow() {
        let tmp = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_base = format!("http://{}/v1", listener.local_addr().unwrap());

        let mock_llm = tokio::spawn(async move {
            // Turn 1: call write_file -> triggers approval/request -> succeeds after allow_for_session.
            let (mut s1, _) = listener.accept().await.unwrap();
            let _ = read_http_json_request(&mut s1).await;
            let sse1 = concat!(
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"tc_1\",\"type\":\"function\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"first.txt\\\",\\\"content\\\":\\\"one\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            write_sse_response(&mut s1, sse1).await;

            let (mut s2, _) = listener.accept().await.unwrap();
            let _ = read_http_json_request(&mut s2).await;
            write_sse_response(
                &mut s2,
                "data: {\"choices\":[{\"delta\":{\"content\":\"done 1\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            )
            .await;

            // Turn 2: call write_file again -> preapproved for session, so no second approval prompt needed.
            let (mut s3, _) = listener.accept().await.unwrap();
            let _ = read_http_json_request(&mut s3).await;
            let sse3 = concat!(
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"tc_2\",\"type\":\"function\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"second.txt\\\",\\\"content\\\":\\\"two\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            write_sse_response(&mut s3, sse3).await;

            let (mut s4, _) = listener.accept().await.unwrap();
            let _ = read_http_json_request(&mut s4).await;
            write_sse_response(
                &mut s4,
                "data: {\"choices\":[{\"delta\":{\"content\":\"done 2\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            )
            .await;
        });

        let server = isolated_harness(
            tmp.path(),
            ModelConfig {
                provider: "openai-compatible".into(),
                model: "gpt-5.4".into(),
                api_base: Some(api_base),
                api_key: Some("sk-apr-test".into()),
                temperature: 0.0,
                max_tokens: Some(128),
            },
        );
        let (client_end, server_end) = tokio::io::duplex(64 * 1024);
        let mut client_lines = BufReader::new(client_end).lines();
        let writer = Arc::new(Mutex::new(BufWriter::new(server_end)));

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "t-apr", "engine": "codex_compatible"}),
                },
                writer.clone(),
            )
            .await;

        // Omit `interactive_approvals`: must default to true and emit `approval/request`.
        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "turn/start".into(),
                    params: json!({"thread_id": "t-apr", "input": "write first.txt"}),
                },
                writer.clone(),
            )
            .await;

        let mut approval_id = None;
        while let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), client_lines.next_line()).await
        {
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["method"] == "approval/request" {
                approval_id = msg["params"]["approval_id"].as_str().map(str::to_string);
                break;
            }
        }
        let apr_id = approval_id.expect("approval/request notification must be emitted by default");
        assert!(!tmp.path().join("first.txt").exists());

        let apr_resp = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "approval/respond".into(),
                    params: json!({"approval_id": apr_id, "decision": "allow_for_session"}),
                },
                writer.clone(),
            )
            .await;
        assert_eq!(apr_resp.result.unwrap()["resolved"], true);

        // Wait for Turn 1 completion notification.
        while let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), client_lines.next_line()).await
        {
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["method"] == "turn/completed" {
                assert_eq!(msg["params"]["ok"], true);
                break;
            }
        }
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("first.txt")).unwrap(),
            "one"
        );
        assert!(tmp.path().join("audit.jsonl").is_file());

        // Turn 2 must succeed without emitting another `approval/request`.
        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(4)),
                    method: "turn/start".into(),
                    params: json!({"thread_id": "t-apr", "input": "write second.txt"}),
                },
                writer.clone(),
            )
            .await;
        while let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), client_lines.next_line()).await
        {
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert_ne!(
                msg["method"], "approval/request",
                "AllowForSession should skip second prompt"
            );
            if msg["method"] == "turn/completed" {
                assert_eq!(msg["params"]["ok"], true);
                break;
            }
        }
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("second.txt")).unwrap(),
            "two"
        );
        mock_llm.await.unwrap();
    }

    #[tokio::test]
    async fn turn_interrupt_aborts_tasks_and_cleans_running_state_immediately() {
        let tmp = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_base = format!("http://{}/v1", listener.local_addr().unwrap());

        let mock_llm = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.unwrap();
            let _ = read_http_json_request(&mut s1).await;
            let sse = concat!(
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"tc_int\",\"type\":\"function\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"never.txt\\\",\\\"content\\\":\\\"x\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            write_sse_response(&mut s1, sse).await;
        });

        let server = isolated_harness(
            tmp.path(),
            ModelConfig {
                provider: "openai-compatible".into(),
                model: "gpt-5.4".into(),
                api_base: Some(api_base),
                api_key: Some("sk-int-test".into()),
                temperature: 0.0,
                max_tokens: Some(128),
            },
        );
        let (client_end, server_end) = tokio::io::duplex(64 * 1024);
        let mut client_lines = BufReader::new(client_end).lines();
        let writer = Arc::new(Mutex::new(BufWriter::new(server_end)));

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "t-int", "engine": "codex_compatible"}),
                },
                writer.clone(),
            )
            .await;

        let started = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "turn/start".into(),
                    params: json!({"thread_id": "t-int", "input": "trigger approval then interrupt"}),
                },
                writer.clone(),
            )
            .await;
        let turn_id = started.result.unwrap()["turn_id"]
            .as_str()
            .unwrap()
            .to_string();

        // Wait until the turn is paused awaiting approval so turns, steer_queues, and pending_approvals are all live.
        while let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), client_lines.next_line()).await
        {
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["method"] == "approval/request" {
                break;
            }
        }
        assert_eq!(server.0.pending_approvals.lock().await.len(), 1);

        let interrupted = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "turn/interrupt".into(),
                    params: json!({"turn_id": turn_id}),
                },
                writer.clone(),
            )
            .await;
        assert_eq!(interrupted.result.unwrap()["status"], "interrupted");

        // State maps and `thread/list` running status must be clean immediately with zero leak.
        assert!(!server.0.turns.lock().await.contains_key(&turn_id));
        assert!(!server.0.steer_queues.lock().await.contains_key("t-int"));
        assert!(server.0.pending_approvals.lock().await.is_empty());

        let list = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(4)),
                    method: "thread/list".into(),
                    params: Value::Null,
                },
                writer,
            )
            .await;
        let running = list
            .result
            .as_ref()
            .and_then(|v| v.get("threads"))
            .and_then(Value::as_array)
            .and_then(|arr| arr.iter().find(|t| t["thread_id"] == "t-int"))
            .and_then(|t| t.get("running"))
            .and_then(Value::as_bool);
        assert_eq!(running, Some(false));
        assert!(!tmp.path().join("never.txt").exists());
        mock_llm.await.unwrap();
    }

    #[tokio::test]
    async fn turn_start_wires_ide_context_and_scoped_instructions_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let sub_dir = tmp.path().join("sub");
        std::fs::create_dir_all(&sub_dir).unwrap();
        std::fs::write(
            sub_dir.join("AGENTS.md"),
            "SCOPED_SUB_RULE: always use zero-copy slices.",
        )
        .unwrap();
        std::fs::write(sub_dir.join("lib.rs"), "pub fn demo() {}\n").unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_base = format!("http://{}/v1", listener.local_addr().unwrap());

        let (sys_tx, sys_rx) = tokio::sync::oneshot::channel::<String>();
        let mock_llm = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.unwrap();
            let req = read_http_json_request(&mut s1).await;
            let sys_prompt = req["messages"]
                .as_array()
                .and_then(|m| m.first())
                .and_then(|m| m["content"].as_str())
                .unwrap_or_default()
                .to_string();
            let _ = sys_tx.send(sys_prompt);
            write_sse_response(
                &mut s1,
                "data: {\"choices\":[{\"delta\":{\"content\":\"inspected\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            )
            .await;
        });

        let server = isolated_harness(
            tmp.path(),
            ModelConfig {
                provider: "openai-compatible".into(),
                model: "gpt-5.4".into(),
                api_base: Some(api_base),
                api_key: Some("sk-ide-test".into()),
                temperature: 0.0,
                max_tokens: Some(128),
            },
        );
        let (client_end, server_end) = tokio::io::duplex(64 * 1024);
        let mut client_lines = BufReader::new(client_end).lines();
        let writer = Arc::new(Mutex::new(BufWriter::new(server_end)));

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "ide/context".into(),
                    params: json!({
                        "editor": "Cursor",
                        "workspace": tmp.path().display().to_string(),
                        "active_file": "sub/lib.rs",
                        "cursor_line": 1,
                        "selection_text": "pub fn demo() {}",
                        "diagnostics": [{
                            "file": "sub/lib.rs",
                            "line": 1,
                            "severity": "warning",
                            "message": "missing docs"
                        }]
                    }),
                },
                writer.clone(),
            )
            .await;

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "t-ide"}),
                },
                writer.clone(),
            )
            .await;

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "turn/start".into(),
                    params: json!({"thread_id": "t-ide", "input": "explain active code"}),
                },
                writer.clone(),
            )
            .await;

        while let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), client_lines.next_line()).await
        {
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["method"] == "turn/completed" {
                break;
            }
        }

        let sys_prompt = sys_rx.await.unwrap();
        assert!(sys_prompt.contains("<ide_context editor=\"Cursor\""));
        assert!(sys_prompt.contains("sub/lib.rs:1"));
        assert!(sys_prompt.contains("missing docs"));
        assert!(sys_prompt.contains("SCOPED_SUB_RULE: always use zero-copy slices."));

        // User message on the session transcript must stay clean without `<ide_context>` injected into it.
        let read = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(4)),
                    method: "thread/read".into(),
                    params: json!({"thread_id": "t-ide"}),
                },
                writer,
            )
            .await;
        let first_user = read.result.unwrap()["messages"][0]["content"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(first_user, "explain active code");
        mock_llm.await.unwrap();
    }

    #[tokio::test]
    async fn codex_strict_with_interactive_approvals_false_fails_closed_on_write() {
        let tmp = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_base = format!("http://{}/v1", listener.local_addr().unwrap());

        let (tool_err_tx, tool_err_rx) = tokio::sync::oneshot::channel::<String>();
        let mock_llm = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.unwrap();
            let _ = read_http_json_request(&mut s1).await;
            let sse1 = concat!(
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"tc_fc\",\"type\":\"function\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"forbidden.txt\\\",\\\"content\\\":\\\"no\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            write_sse_response(&mut s1, sse1).await;

            let (mut s2, _) = listener.accept().await.unwrap();
            let req2 = read_http_json_request(&mut s2).await;
            let tool_msg = req2["messages"]
                .as_array()
                .and_then(|msgs| msgs.iter().rev().find(|m| m["role"] == "tool"))
                .and_then(|m| m["content"].as_str())
                .unwrap_or_default()
                .to_string();
            let _ = tool_err_tx.send(tool_msg);
            write_sse_response(
                &mut s2,
                "data: {\"choices\":[{\"delta\":{\"content\":\"blocked\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            )
            .await;
        });

        let server = isolated_harness(
            tmp.path(),
            ModelConfig {
                provider: "openai-compatible".into(),
                model: "gpt-5.4".into(),
                api_base: Some(api_base),
                api_key: Some("sk-fc-test".into()),
                temperature: 0.0,
                max_tokens: Some(128),
            },
        );
        let (client_end, server_end) = tokio::io::duplex(64 * 1024);
        let mut client_lines = BufReader::new(client_end).lines();
        let writer = Arc::new(Mutex::new(BufWriter::new(server_end)));

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "t-fc", "engine": "codex_compatible"}),
                },
                writer.clone(),
            )
            .await;

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "turn/start".into(),
                    params: json!({
                        "thread_id": "t-fc",
                        "input": "try writing without interactive approvals",
                        "interactive_approvals": false
                    }),
                },
                writer,
            )
            .await;

        while let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), client_lines.next_line()).await
        {
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert_ne!(msg["method"], "approval/request");
            if msg["method"] == "turn/completed" {
                break;
            }
        }

        let tool_output = tool_err_rx.await.unwrap();
        assert!(tool_output.contains("CodexStrict"));
        assert!(!tmp.path().join("forbidden.txt").exists());
        mock_llm.await.unwrap();
    }

    #[tokio::test]
    async fn turn_start_rotates_provider_pool_accounts_on_401_via_failover() {
        use cnx_runtime::auth::{AccountCredential, AuthProvider, CredentialStore};
        use cnx_runtime::provider_registry::{
            AccountProfile, ManagedModel, ModelOrigin, ModelSource, ProviderRegistry,
            ProviderRegistryStore, WireApi,
        };

        let tmp = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_base = format!("http://{}/v1", listener.local_addr().unwrap());

        let (hdrs_tx, hdrs_rx) = tokio::sync::oneshot::channel::<(String, String, usize)>();
        let mock_llm = tokio::spawn(async move {
            // Primary account returns 401 only after the full request is consumed.
            let (mut s1, _) = listener.accept().await.unwrap();
            let (_headers, body) = read_full_http_request(&mut s1).await;
            let primary_body_len = body.len();
            s1.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 23\r\nConnection: close\r\n\r\n{\"error\":\"bad_token\"}\n\n",
            )
            .await
            .unwrap();
            let _ = s1.shutdown().await;

            // Secondary account in pool succeeds and carries chatgpt-account-id.
            let (mut s2, _) = listener.accept().await.unwrap();
            let (headers, _body) = read_full_http_request(&mut s2).await;
            let auth_hdr = http_header_value(&headers, "authorization").to_string();
            let acct_hdr = http_header_value(&headers, "chatgpt-account-id").to_string();
            let _ = hdrs_tx.send((auth_hdr, acct_hdr, primary_body_len));
            write_sse_response(
                &mut s2,
                "data: {\"choices\":[{\"delta\":{\"content\":\"pool failover ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            )
            .await;
            let _ = s2.shutdown().await;
        });

        // Base config has no explicit API key so Harness resolves the active ProviderPool from providers.json.
        let server = isolated_harness(tmp.path(), ModelConfig::default());
        let creds = CredentialStore::new(server.0.credential_store_path.clone());
        let reg_store =
            ProviderRegistryStore::for_path(server.0.provider_registry_path.clone().unwrap());
        let mut reg = ProviderRegistry {
            accounts: vec![
                AccountProfile {
                    id: "acct-1".into(),
                    provider: AuthProvider::ChatGpt,
                    label: "Primary".into(),
                    email: None,
                    plan: None,
                    account_id: Some("org-primary".into()),
                    base_url: api_base.clone(),
                    wire_api: WireApi::ChatCompletions,
                    enabled: true,
                    is_default: true,
                    created_at: 1,
                },
                AccountProfile {
                    id: "acct-2".into(),
                    provider: AuthProvider::ChatGpt,
                    label: "Backup".into(),
                    email: None,
                    plan: None,
                    account_id: Some("org-backup".into()),
                    base_url: api_base,
                    wire_api: WireApi::ChatCompletions,
                    enabled: true,
                    is_default: false,
                    created_at: 2,
                },
            ],
            models: vec![{
                let mut m = ManagedModel::new(
                    "pool:chatgpt::gpt-5.4".into(),
                    "gpt-5.4".into(),
                    "GPT-5.4".into(),
                    ModelSource::ProviderPool {
                        provider: AuthProvider::ChatGpt,
                    },
                    true,
                    ModelOrigin::Builtin,
                );
                m.supports_vision = Some(true);
                m
            }],
            active_model_key: Some("pool:chatgpt::gpt-5.4".into()),
            ..ProviderRegistry::default()
        };
        let _ = &mut reg;
        reg_store.save(&reg).unwrap();
        creds
            .save_account_token(AccountCredential {
                id: "acct-1".into(),
                provider: AuthProvider::ChatGpt,
                access_token: "tok-revoked-1".into(),
                refresh_token: None,
                id_token: None,
                account_id: Some("org-primary".into()),
                token_type: "Bearer".into(),
                expires_at: None,
            })
            .unwrap();
        creds
            .save_account_token(AccountCredential {
                id: "acct-2".into(),
                provider: AuthProvider::ChatGpt,
                access_token: "tok-good-2".into(),
                refresh_token: None,
                id_token: None,
                account_id: Some("org-backup".into()),
                token_type: "Bearer".into(),
                expires_at: None,
            })
            .unwrap();

        let (client_end, server_end) = tokio::io::duplex(64 * 1024);
        let mut client_lines = BufReader::new(client_end).lines();
        let writer = Arc::new(Mutex::new(BufWriter::new(server_end)));

        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "t-pool"}),
                },
                writer.clone(),
            )
            .await;
        server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "turn/start".into(),
                    params: json!({"thread_id": "t-pool", "input": "hello failover"}),
                },
                writer.clone(),
            )
            .await;

        while let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_secs(5), client_lines.next_line()).await
        {
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["method"] == "turn/completed" {
                assert_eq!(msg["params"]["ok"], true);
                break;
            }
        }

        let (auth_hdr, acct_hdr, primary_body_len) = hdrs_rx.await.unwrap();
        assert!(
            primary_body_len > 4096,
            "harness chat body is {primary_body_len} bytes; one 4096-byte read cannot finish it"
        );
        assert!(auth_hdr.contains("tok-good-2"));
        assert!(acct_hdr.contains("org-backup"));

        let read = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "thread/read".into(),
                    params: json!({"thread_id": "t-pool"}),
                },
                writer,
            )
            .await;
        assert!(read.result.unwrap()["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "pool failover ok"));
        mock_llm.await.unwrap();
    }

    #[tokio::test]
    async fn turn_start_rejects_empty_input_and_unknown_thread() {
        let server = CodexHarnessServer::new(".", ModelConfig::default());
        let output = Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())));
        let empty = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "turn/start".into(),
                    params: json!({"thread_id": "nope", "input": "   "}),
                },
                output.clone(),
            )
            .await;
        assert!(empty.error.is_some());
    }

    #[cfg(feature = "cnx-native")]
    fn output_clone_unused_check() -> Arc<Mutex<BufWriter<tokio::io::Sink>>> {
        Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())))
    }
}
