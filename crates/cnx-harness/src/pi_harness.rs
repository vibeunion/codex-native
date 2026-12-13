//! Native Pi Rust app-server harness.
//!
//! Shares the JSON-RPC over newline-delimited stdio/TCP/Unix-socket transport
//! with `CodexHarnessServer`, while defaulting sessions, capabilities,
//! credentials, and aliases (`session/*`) to `PiNative`. Pi-native turns are
//! executed by the embedded Rust PiAgent; there is no external process.

use crate::harness::{HarnessConfig, HarnessServerCore, JsonRpcRequest, JsonRpcResponse};
use anyhow::Result;
use cnx_runtime::{types::EngineKind, ModelConfig};
#[cfg(unix)]
use std::path::Path;
use std::{path::PathBuf, sync::Arc};
use tokio::{
    io::{AsyncWrite, BufWriter},
    sync::Mutex,
};

#[derive(Clone)]
pub struct PiHarnessServer(HarnessServerCore);

impl PiHarnessServer {
    pub fn new(workspace_dir: impl Into<PathBuf>, model_config: ModelConfig) -> Self {
        Self(HarnessServerCore::new(
            workspace_dir,
            model_config,
            HarnessConfig {
                server_name: "pi-native",
                default_engine: EngineKind::PiNative,
                default_session_title: "New Pi session",
                enable_session_aliases: true,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn sink_writer() -> Arc<Mutex<BufWriter<tokio::io::Sink>>> {
        Arc::new(Mutex::new(BufWriter::new(tokio::io::sink())))
    }

    #[tokio::test]
    async fn initialize_reports_pi_native_server_and_capabilities() {
        let server = PiHarnessServer::new(".", ModelConfig::default());
        let init = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "initialize".into(),
                    params: Value::Null,
                },
                sink_writer(),
            )
            .await;
        assert!(init.error.is_none());
        assert_eq!(
            init.result
                .as_ref()
                .and_then(|value| value.get("server"))
                .and_then(Value::as_str),
            Some("pi-native")
        );
        assert_eq!(
            init.result
                .as_ref()
                .and_then(|value| value.get("engine"))
                .and_then(Value::as_str),
            Some("pi_native")
        );
        assert_eq!(
            init.result
                .as_ref()
                .and_then(|value| value.pointer("/capabilities/engine"))
                .and_then(Value::as_str),
            Some("pi_native")
        );
        assert_eq!(
            init.result
                .as_ref()
                .and_then(|value| value.pointer("/capabilities/approvals"))
                .and_then(Value::as_bool),
            Some(true)
        );
    }

    #[tokio::test]
    async fn session_and_thread_lifecycle_work_natively() {
        let server = PiHarnessServer::new(".", ModelConfig::default());
        let output = sink_writer();

        let started = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "session/start".into(),
                    params: json!({"session_id": "pi-s1"}),
                },
                output.clone(),
            )
            .await;
        assert!(started.error.is_none());
        assert_eq!(
            started
                .result
                .as_ref()
                .and_then(|value| value.get("engine"))
                .and_then(Value::as_str),
            Some("pi_native")
        );
        assert_eq!(
            started
                .result
                .as_ref()
                .and_then(|value| value.get("title"))
                .and_then(Value::as_str),
            Some("New Pi session")
        );

        let listed = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "session/list".into(),
                    params: Value::Null,
                },
                output.clone(),
            )
            .await;
        assert!(listed.error.is_none());
        assert!(listed
            .result
            .as_ref()
            .and_then(|value| value.get("threads"))
            .and_then(Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|item| item.get("thread_id").and_then(Value::as_str) == Some("pi-s1"))));

        let read = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "session/read".into(),
                    params: json!({"session_id": "pi-s1"}),
                },
                output.clone(),
            )
            .await;
        assert!(read.error.is_none());
        assert_eq!(
            read.result
                .as_ref()
                .and_then(|value| value.get("id"))
                .and_then(Value::as_str),
            Some("pi-s1")
        );

        let thread_started = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(4)),
                    method: "thread/start".into(),
                    params: json!({"thread_id": "pi-t1"}),
                },
                output.clone(),
            )
            .await;
        assert!(thread_started.error.is_none());
        assert_eq!(
            thread_started
                .result
                .as_ref()
                .and_then(|value| value.get("engine"))
                .and_then(Value::as_str),
            Some("pi_native")
        );

        let forked = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(5)),
                    method: "session/fork".into(),
                    params: json!({"session_id": "pi-s1"}),
                },
                output.clone(),
            )
            .await;
        assert!(forked.error.is_none());
        assert_eq!(
            forked
                .result
                .as_ref()
                .and_then(|value| value.get("engine"))
                .and_then(Value::as_str),
            Some("pi_native")
        );

        let tools = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(6)),
                    method: "tools/list".into(),
                    params: Value::Null,
                },
                output.clone(),
            )
            .await;
        assert!(tools.error.is_none());
        assert!(tools
            .result
            .as_ref()
            .and_then(|value| value.get("tools"))
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty()));

        let skills = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(7)),
                    method: "skills/list".into(),
                    params: Value::Null,
                },
                output.clone(),
            )
            .await;
        assert!(skills.error.is_none());

        let ide = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(8)),
                    method: "ide/context".into(),
                    params: json!({
                        "editor": "VS Code",
                        "active_file": "src/main.rs",
                        "cursor_line": 10
                    }),
                },
                output.clone(),
            )
            .await;
        assert!(ide.error.is_none());

        let approval = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(9)),
                    method: "approval/respond".into(),
                    params: json!({"requestId": "missing-req", "allow": true}),
                },
                output,
            )
            .await;
        assert!(approval.error.is_none());
        assert_eq!(
            approval
                .result
                .as_ref()
                .and_then(|value| value.get("approval_id"))
                .and_then(Value::as_str),
            Some("missing-req")
        );
    }

    #[tokio::test]
    async fn pi_native_embedded_turn_completes_and_cleans_up_state() {
        // The Pi-native harness runs turns on the embedded Rust PiAgent.
        // Without provider credentials the turn must terminate quickly while
        // releasing the turn handle and steer queue registrations.
        let tmp = tempfile::tempdir().unwrap();
        let mut server = PiHarnessServer::new(tmp.path(), ModelConfig::default());
        server.0.provider_registry_path = None;
        server.0.credential_store_path = tmp.path().join("credentials.json");
        server.0.audit_log_path = None;
        server.0.load_external_codex_rules = false;
        let output = sink_writer();
        let started = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "session/start".into(),
                    params: json!({"session_id": "pi-turn"}),
                },
                output.clone(),
            )
            .await;
        assert!(started.error.is_none());

        let turn = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "turn/start".into(),
                    params: json!({"session_id": "pi-turn", "input": "hello"}),
                },
                output.clone(),
            )
            .await;
        assert!(turn.error.is_none());
        let turn_id = turn
            .result
            .as_ref()
            .and_then(|value| value.get("turn_id"))
            .and_then(Value::as_str)
            .expect("turn_id")
            .to_string();
        assert!(server.0.turns.lock().await.contains_key(&turn_id));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            if !server.0.turns.lock().await.contains_key(&turn_id) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "pi-native turn state was not cleaned up after completion"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(!server.0.steer_queues.lock().await.contains_key("pi-turn"));

        let read = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "session/read".into(),
                    params: json!({"session_id": "pi-turn"}),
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

    #[cfg(not(feature = "codex-harness"))]
    #[tokio::test]
    async fn pi_only_harness_rejects_codex_engine_and_normalizes_imports() {
        let server = PiHarnessServer::new(".", ModelConfig::default());
        let output = sink_writer();

        let start = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(1)),
                    method: "session/start".into(),
                    params: json!({"engine": "codex_compatible"}),
                },
                output.clone(),
            )
            .await;
        assert!(start.error.is_some());

        let imported = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(2)),
                    method: "session/import".into(),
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
        assert_eq!(
            imported
                .result
                .as_ref()
                .and_then(|value| value.get("engine"))
                .and_then(Value::as_str),
            Some("pi_native")
        );

        let fork = server
            .handle_request(
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!(3)),
                    method: "session/fork".into(),
                    params: json!({"session_id": "codex-import", "engine": "codex_compatible"}),
                },
                output,
            )
            .await;
        assert!(fork.error.is_some());
    }
}
