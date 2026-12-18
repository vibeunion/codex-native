//! Outbound Desktop Host tunnel client for `cnx-relayd` (`ws://` and `wss://` over `tokio-rustls`).
//!
//! - Authenticates to `wss://.../v1/host` using `Authorization: Bearer cnxp_{key_id}_{secret}`.
//! - Multiplexes all Mobile PWA RPC operations (`pair`, `auth`, `snapshot`, `command`, `transcribe`)
//!   and real-time `RemoteHostSnapshot` broadcasts over AES-256-GCM encrypted binary frames
//!   (`[8B client_id_be || 12B Nonce || Ciphertext || 16B Tag]`), keeping `cnx-relayd` zero-knowledge.
//! - Tracks live `RelayQuotaSnapshot` updates and surfaces structured close codes
//!   `4002` (`QuotaExceeded`) and `4003` (`LicenseExpired`) directly to Desktop Settings.

use super::e2ee::{normalize_relay_host_ws_url, pack_routed_e2ee_frame, unpack_routed_e2ee_frame};
use super::ws_http::{compute_ws_accept_key, read_ws_frame, WsOpcode};
use super::{GatewayBroadcastEvent, RemoteControlGateway, RemoteInboundCommand};
use anyhow::{bail, Context, Result};
use base64::Engine as _;
use cnx_protocol::relay_api::{
    RelayHostControlMsg, RelayQuotaSnapshot, WS_CLOSE_CONCURRENCY_EXCEEDED,
    WS_CLOSE_LICENSE_EXPIRED, WS_CLOSE_QUOTA_EXCEEDED,
};
use rand::Rng as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;

trait AsyncReadWrite: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncReadWrite for T {}

struct BoxedAsyncStream(Box<dyn AsyncReadWrite>);

impl AsyncRead for BoxedAsyncStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut *self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for BoxedAsyncStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut *self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut *self.0).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut *self.0).poll_shutdown(cx)
    }
}

/// Encodes a client-to-server masked RFC 6455 WebSocket frame.
pub fn encode_client_ws_frame(opcode: WsOpcode, payload: &[u8]) -> Vec<u8> {
    let op_byte = match opcode {
        WsOpcode::Continuation => 0x0,
        WsOpcode::Text => 0x1,
        WsOpcode::Binary => 0x2,
        WsOpcode::Close => 0x8,
        WsOpcode::Ping => 0x9,
        WsOpcode::Pong => 0xA,
    };
    let mut mask_key = [0u8; 4];
    rand::rng().fill_bytes(&mut mask_key);

    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | op_byte);
    if payload.len() < 126 {
        out.push(0x80 | (payload.len() as u8));
    } else if payload.len() <= u16::MAX as usize {
        out.push(0x80 | 126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    out.extend_from_slice(&mask_key);
    for (i, &b) in payload.iter().enumerate() {
        out.push(b ^ mask_key[i & 3]);
    }
    out
}

pub fn encode_client_ws_close_frame(code: u16, reason: &str) -> Vec<u8> {
    let reason_bytes = reason.as_bytes();
    let cap = reason_bytes.len().min(120);
    let mut payload = Vec::with_capacity(2 + cap);
    payload.extend_from_slice(&code.to_be_bytes());
    payload.extend_from_slice(&reason_bytes[..cap]);
    encode_client_ws_frame(WsOpcode::Close, &payload)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayConnectionState {
    #[default]
    Disabled,
    Connecting,
    Connected,
    QuotaExceeded,
    LicenseExpired,
    ConcurrencyExceeded,
    AuthFailed,
    Disconnected,
}

impl RelayConnectionState {
    pub fn needs_billing_action(&self) -> bool {
        matches!(self, Self::QuotaExceeded | Self::LicenseExpired)
    }

    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::Disabled => "未启用",
            Self::Connecting => "连接中...",
            Self::Connected => "已连接 (E2EE 在线)",
            Self::QuotaExceeded => "流量或单帧超限 (4002)",
            Self::LicenseExpired => "订阅已到期 (4003)",
            Self::ConcurrencyExceeded => "并发主机数超限 (4004)",
            Self::AuthFailed => "激活码无效",
            Self::Disconnected => "连接断开 (自动重连中)",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayClientSnapshot {
    pub state: RelayConnectionState,
    pub endpoint: String,
    pub quota: Option<RelayQuotaSnapshot>,
    pub last_error: Option<String>,
    pub e2ee_fingerprint: String,
    pub connected_clients: usize,
    pub updated_at: u64,
}

static RUSTLS_CLIENT_CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();

fn shared_tls_client_config() -> Result<Arc<rustls::ClientConfig>> {
    if let Some(cfg) = RUSTLS_CLIENT_CFG.get() {
        return Ok(Arc::clone(cfg));
    }
    let mut root_store = rustls::RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    for cert in native.certs {
        let _ = root_store.add(cert);
    }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| anyhow::anyhow!("TLS protocol init error: {e}"))?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    let arc = Arc::new(cfg);
    let _ = RUSTLS_CLIENT_CFG.set(Arc::clone(&arc));
    Ok(arc)
}

enum HandshakeFailure {
    AuthFailed(String),
    QuotaExceeded(String),
    LicenseExpired(String),
    ConcurrencyExceeded(String),
    Transport(anyhow::Error),
}

async fn connect_relay_ws(
    ws_url: &url::Url,
    license_key: &str,
) -> std::result::Result<BoxedAsyncStream, HandshakeFailure> {
    let host = ws_url
        .host_str()
        .ok_or_else(|| HandshakeFailure::Transport(anyhow::anyhow!("Missing relay host")))?;
    let is_tls = ws_url.scheme() == "wss";
    let port = ws_url.port().unwrap_or(if is_tls { 443 } else { 80 });

    let tcp = tokio::time::timeout(Duration::from_secs(12), TcpStream::connect((host, port)))
        .await
        .map_err(|_| HandshakeFailure::Transport(anyhow::anyhow!("Relay TCP connect timed out")))?
        .map_err(|e| HandshakeFailure::Transport(e.into()))?;
    let _ = tcp.set_nodelay(true);

    let stream: BoxedAsyncStream = if is_tls {
        let tls_cfg = shared_tls_client_config().map_err(HandshakeFailure::Transport)?;
        let connector = tokio_rustls::TlsConnector::from(tls_cfg);
        let server_name =
            rustls_pki_types::ServerName::try_from(host.to_string()).map_err(|e| {
                HandshakeFailure::Transport(anyhow::anyhow!("Invalid TLS SNI '{host}': {e}"))
            })?;
        let tls_stream =
            tokio::time::timeout(Duration::from_secs(12), connector.connect(server_name, tcp))
                .await
                .map_err(|_| {
                    HandshakeFailure::Transport(anyhow::anyhow!("Relay TLS handshake timed out"))
                })?
                .map_err(|e| HandshakeFailure::Transport(e.into()))?;
        BoxedAsyncStream(Box::new(tls_stream))
    } else {
        BoxedAsyncStream(Box::new(tcp))
    };

    let host_header = match ws_url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    let path_and_query = match ws_url.query() {
        Some(q) => format!("{}?{q}", ws_url.path()),
        None => ws_url.path().to_string(),
    };
    upgrade_relay_ws_stream(stream, &host_header, &path_and_query, license_key).await
}

async fn upgrade_relay_ws_stream(
    mut stream: BoxedAsyncStream,
    host_header: &str,
    path_and_query: &str,
    license_key: &str,
) -> std::result::Result<BoxedAsyncStream, HandshakeFailure> {
    let mut nonce_bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let ws_key = base64::engine::general_purpose::STANDARD.encode(nonce_bytes);
    let expected_accept = compute_ws_accept_key(&ws_key);

    let req = format!(
        "GET {path_and_query} HTTP/1.1\r\n\
         Host: {host_header}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {ws_key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Authorization: Bearer {}\r\n\
         User-Agent: codex-native-host/{}\r\n\r\n",
        license_key.trim(),
        env!("CARGO_PKG_VERSION")
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| HandshakeFailure::Transport(e.into()))?;
    stream
        .flush()
        .await
        .map_err(|e| HandshakeFailure::Transport(e.into()))?;

    let mut resp_buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    let header_end = loop {
        let n = tokio::time::timeout(Duration::from_secs(12), stream.read(&mut byte))
            .await
            .map_err(|_| {
                HandshakeFailure::Transport(anyhow::anyhow!("Relay HTTP upgrade timed out"))
            })?
            .map_err(|e| HandshakeFailure::Transport(e.into()))?;
        if n == 0 {
            return Err(HandshakeFailure::Transport(anyhow::anyhow!(
                "Relay closed connection during upgrade"
            )));
        }
        resp_buf.push(byte[0]);
        if resp_buf.ends_with(b"\r\n\r\n") {
            break resp_buf.len();
        }
        if resp_buf.len() > 16 * 1024 {
            return Err(HandshakeFailure::Transport(anyhow::anyhow!(
                "Relay upgrade headers exceeded 16 KiB"
            )));
        }
    };

    let head_str = String::from_utf8_lossy(&resp_buf[..header_end - 4]);
    let mut lines = head_str.lines();
    let status_line = lines.next().unwrap_or("");
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);

    let mut headers = HashMap::new();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_len = val.parse::<usize>().unwrap_or(0).min(8192);
            }
            headers.insert(key, val);
        }
    }

    if status_code != 101 {
        let mut err_body = vec![0u8; content_len];
        if content_len > 0 {
            let _ = tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut err_body))
                .await;
        }
        let msg = serde_json::from_slice::<Value>(&err_body)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| status_line.to_string());
        return Err(match status_code {
            401 => HandshakeFailure::AuthFailed(msg),
            402 => HandshakeFailure::QuotaExceeded(msg),
            403 => HandshakeFailure::LicenseExpired(msg),
            429 => HandshakeFailure::ConcurrencyExceeded(msg),
            _ => HandshakeFailure::Transport(anyhow::anyhow!(
                "Relay rejected upgrade ({status_code}): {msg}"
            )),
        });
    }

    let got_accept = headers
        .get("sec-websocket-accept")
        .map(String::as_str)
        .unwrap_or("");
    if got_accept != expected_accept {
        return Err(HandshakeFailure::Transport(anyhow::anyhow!(
            "Invalid Sec-WebSocket-Accept from relay"
        )));
    }

    Ok(stream)
}

fn update_status<F>(status: &Arc<Mutex<RelayClientSnapshot>>, f: F)
where
    F: FnOnce(&mut RelayClientSnapshot),
{
    let mut guard = status.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard);
    guard.updated_at = super::unix_now_secs();
}

/// Runs a single outbound Host WebSocket upgrade + E2EE session over any pre-connected transport
/// (e.g. `tokio::io::duplex` for deterministic zero-socket sandboxed integration tests).
pub async fn run_single_relay_session_over_transport<S>(
    transport: S,
    gateway: Arc<RemoteControlGateway>,
    license_key: String,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let status = gateway.relay_status_arc();
    let fp = gateway.e2ee_key().fingerprint_short();
    update_status(&status, |s| {
        s.e2ee_fingerprint = fp;
        s.state = RelayConnectionState::Connecting;
    });
    let boxed = BoxedAsyncStream(Box::new(transport));
    match upgrade_relay_ws_stream(boxed, "localhost", "/v1/host", &license_key).await {
        Ok(ws_stream) => {
            update_status(&status, |s| {
                s.state = RelayConnectionState::Connected;
                s.last_error = None;
            });
            match run_relay_host_session(ws_stream, &gateway, &status).await {
                SessionEnd::Shutdown => {}
                SessionEnd::ClosedWithCode(WS_CLOSE_QUOTA_EXCEEDED, reason) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::QuotaExceeded;
                        s.last_error = Some(reason);
                    });
                }
                SessionEnd::ClosedWithCode(WS_CLOSE_LICENSE_EXPIRED, reason) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::LicenseExpired;
                        s.last_error = Some(reason);
                    });
                }
                SessionEnd::ClosedWithCode(WS_CLOSE_CONCURRENCY_EXCEEDED, reason) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::ConcurrencyExceeded;
                        s.last_error = Some(reason);
                    });
                }
                SessionEnd::ClosedWithCode(_, reason) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::Disconnected;
                        if !reason.is_empty() {
                            s.last_error = Some(reason);
                        }
                    });
                }
            }
        }
        Err(HandshakeFailure::AuthFailed(msg)) => {
            update_status(&status, |s| {
                s.state = RelayConnectionState::AuthFailed;
                s.last_error = Some(msg);
            });
        }
        Err(HandshakeFailure::QuotaExceeded(msg)) => {
            update_status(&status, |s| {
                s.state = RelayConnectionState::QuotaExceeded;
                s.last_error = Some(msg);
            });
        }
        Err(HandshakeFailure::LicenseExpired(msg)) => {
            update_status(&status, |s| {
                s.state = RelayConnectionState::LicenseExpired;
                s.last_error = Some(msg);
            });
        }
        Err(HandshakeFailure::ConcurrencyExceeded(msg)) => {
            update_status(&status, |s| {
                s.state = RelayConnectionState::ConcurrencyExceeded;
                s.last_error = Some(msg);
            });
        }
        Err(HandshakeFailure::Transport(err)) => {
            update_status(&status, |s| {
                s.state = RelayConnectionState::Disconnected;
                s.last_error = Some(err.to_string());
            });
        }
    }
}

pub(crate) fn spawn_relay_tunnel_loop(
    gateway: Arc<RemoteControlGateway>,
    endpoint: String,
    license_key: String,
    status: Arc<Mutex<RelayClientSnapshot>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let Some(ws_url) = normalize_relay_host_ws_url(&endpoint) else {
            update_status(&status, |s| {
                s.state = RelayConnectionState::Disconnected;
                s.last_error = Some(format!("无效的云中继地址: {endpoint}"));
            });
            return;
        };

        let mut backoff_secs = 2u64;
        loop {
            let fp = gateway.e2ee_key().fingerprint_short();
            update_status(&status, |s| {
                s.endpoint = endpoint.clone();
                s.e2ee_fingerprint = fp;
                if !matches!(
                    s.state,
                    RelayConnectionState::QuotaExceeded
                        | RelayConnectionState::LicenseExpired
                        | RelayConnectionState::AuthFailed
                ) {
                    s.state = RelayConnectionState::Connecting;
                }
            });

            match connect_relay_ws(&ws_url, &license_key).await {
                Ok(stream) => {
                    backoff_secs = 2;
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::Connected;
                        s.last_error = None;
                        s.connected_clients = 0;
                    });
                    let session_outcome = run_relay_host_session(stream, &gateway, &status).await;
                    match session_outcome {
                        SessionEnd::Shutdown => break,
                        SessionEnd::ClosedWithCode(WS_CLOSE_QUOTA_EXCEEDED, reason) => {
                            update_status(&status, |s| {
                                s.state = RelayConnectionState::QuotaExceeded;
                                s.connected_clients = 0;
                                s.last_error = Some(if reason.is_empty() {
                                    "月度加密流量已耗尽或单帧超过当前套餐上限 (4002)".into()
                                } else {
                                    reason
                                });
                            });
                            tokio::time::sleep(Duration::from_secs(45)).await;
                        }
                        SessionEnd::ClosedWithCode(WS_CLOSE_LICENSE_EXPIRED, reason) => {
                            update_status(&status, |s| {
                                s.state = RelayConnectionState::LicenseExpired;
                                s.connected_clients = 0;
                                s.last_error = Some(if reason.is_empty() {
                                    "Pro 云中继激活码已到期 (4003)".into()
                                } else {
                                    reason
                                });
                            });
                            tokio::time::sleep(Duration::from_secs(45)).await;
                        }
                        SessionEnd::ClosedWithCode(WS_CLOSE_CONCURRENCY_EXCEEDED, reason) => {
                            update_status(&status, |s| {
                                s.state = RelayConnectionState::ConcurrencyExceeded;
                                s.connected_clients = 0;
                                s.last_error = Some(if reason.is_empty() {
                                    "当前激活码在线宿主数量已达上限 (4004)".into()
                                } else {
                                    reason
                                });
                            });
                            tokio::time::sleep(Duration::from_secs(20)).await;
                        }
                        SessionEnd::ClosedWithCode(_, reason) => {
                            update_status(&status, |s| {
                                s.state = RelayConnectionState::Disconnected;
                                s.connected_clients = 0;
                                if !reason.is_empty() {
                                    s.last_error = Some(reason);
                                }
                            });
                            tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                        }
                    }
                }
                Err(HandshakeFailure::AuthFailed(msg)) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::AuthFailed;
                        s.last_error = Some(format!("激活码验证失败: {msg}"));
                    });
                    tokio::time::sleep(Duration::from_secs(45)).await;
                }
                Err(HandshakeFailure::QuotaExceeded(msg)) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::QuotaExceeded;
                        s.last_error = Some(msg);
                    });
                    tokio::time::sleep(Duration::from_secs(45)).await;
                }
                Err(HandshakeFailure::LicenseExpired(msg)) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::LicenseExpired;
                        s.last_error = Some(msg);
                    });
                    tokio::time::sleep(Duration::from_secs(45)).await;
                }
                Err(HandshakeFailure::ConcurrencyExceeded(msg)) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::ConcurrencyExceeded;
                        s.last_error = Some(msg);
                    });
                    tokio::time::sleep(Duration::from_secs(25)).await;
                }
                Err(HandshakeFailure::Transport(err)) => {
                    update_status(&status, |s| {
                        s.state = RelayConnectionState::Disconnected;
                        s.last_error = Some(err.to_string());
                    });
                    tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(30);
                }
            }
        }
    })
}

enum SessionEnd {
    Shutdown,
    ClosedWithCode(u16, String),
}

async fn run_relay_host_session(
    mut stream: BoxedAsyncStream,
    gateway: &Arc<RemoteControlGateway>,
    status: &Arc<Mutex<RelayClientSnapshot>>,
) -> SessionEnd {
    let mut broadcast_rx = gateway.subscribe_events();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    let authed_clients: Arc<Mutex<HashMap<u64, String>>> = Arc::new(Mutex::new(HashMap::new()));
    let mut ping_interval = tokio::time::interval(Duration::from_secs(25));
    ping_interval.tick().await;

    loop {
        tokio::select! {
            _ = ping_interval.tick() => {
                let ping = encode_client_ws_frame(WsOpcode::Ping, b"cnx-host");
                if stream.write_all(&ping).await.is_err() {
                    return SessionEnd::ClosedWithCode(1006, "Ping write failed".into());
                }
            }
            Some(raw_ws_frame) = out_rx.recv() => {
                if stream.write_all(&raw_ws_frame).await.is_err() || stream.flush().await.is_err() {
                    return SessionEnd::ClosedWithCode(1006, "Relay write failed".into());
                }
            }
            ev = broadcast_rx.recv() => {
                match ev {
                    Ok(GatewayBroadcastEvent::Snapshot(snap_json)) => {
                        let targets: Vec<u64> = {
                            let mut map = authed_clients.lock().unwrap_or_else(|e| e.into_inner());
                            map.retain(|_, dev_id| gateway.is_device_active(dev_id));
                            map.keys().copied().collect()
                        };
                        if !targets.is_empty() {
                            let key = gateway.e2ee_key();
                            for cid in targets {
                                if let Ok(enc) = key.encrypt_frame(snap_json.as_bytes()) {
                                    let routed = pack_routed_e2ee_frame(cid, &enc);
                                    let ws_bin = encode_client_ws_frame(WsOpcode::Binary, &routed);
                                    if stream.write_all(&ws_bin).await.is_err() {
                                        return SessionEnd::ClosedWithCode(1006, "Snapshot push failed".into());
                                    }
                                }
                            }
                            let _ = stream.flush().await;
                        }
                    }
                    Ok(GatewayBroadcastEvent::DeviceRevoked(revoked_id)) => {
                        let revoked_clients: Vec<u64> = {
                            let mut map = authed_clients.lock().unwrap_or_else(|e| e.into_inner());
                            let ids: Vec<u64> = map
                                .iter()
                                .filter(|(_, dev_id)| *dev_id == &revoked_id)
                                .map(|(&cid, _)| cid)
                                .collect();
                            for cid in &ids {
                                map.remove(cid);
                            }
                            ids
                        };
                        if !revoked_clients.is_empty() {
                            let key = gateway.e2ee_key();
                            let notice = serde_json::to_vec(&json!({ "type": "revoked" }))
                                .unwrap_or_default();
                            for cid in revoked_clients {
                                if let Ok(enc) = key.encrypt_frame(&notice) {
                                    let routed = pack_routed_e2ee_frame(cid, &enc);
                                    let _ = stream
                                        .write_all(&encode_client_ws_frame(WsOpcode::Binary, &routed))
                                        .await;
                                }
                            }
                            let _ = stream.flush().await;
                        }
                    }
                    Ok(GatewayBroadcastEvent::Shutdown) => {
                        let _ = stream
                            .write_all(&encode_client_ws_close_frame(1000, "Host stopping"))
                            .await;
                        let _ = stream.flush().await;
                        return SessionEnd::Shutdown;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return SessionEnd::Shutdown;
                    }
                }
            }
            frame_res = read_ws_frame(&mut stream) => {
                let frame = match frame_res {
                    Ok(Some(f)) => f,
                    Ok(None) => return SessionEnd::ClosedWithCode(1006, String::new()),
                    Err(err) => return SessionEnd::ClosedWithCode(1006, err.to_string()),
                };
                match frame.opcode {
                    WsOpcode::Close => {
                        let (code, reason) = if frame.payload.len() >= 2 {
                            let c = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
                            let r = String::from_utf8_lossy(&frame.payload[2..]).into_owned();
                            (c, r)
                        } else {
                            (1000, String::new())
                        };
                        let _ = stream
                            .write_all(&encode_client_ws_close_frame(1000, "ack"))
                            .await;
                        return SessionEnd::ClosedWithCode(code, reason);
                    }
                    WsOpcode::Ping => {
                        let _ = stream
                            .write_all(&encode_client_ws_frame(WsOpcode::Pong, &frame.payload))
                            .await;
                    }
                    WsOpcode::Pong => {}
                    WsOpcode::Text => {
                        if let Ok(ctrl) = serde_json::from_slice::<RelayHostControlMsg>(&frame.payload) {
                            match ctrl {
                                RelayHostControlMsg::RelayWelcome { quota }
                                | RelayHostControlMsg::QuotaSync { quota } => {
                                    update_status(status, |s| {
                                        s.quota = Some(quota);
                                    });
                                }
                                RelayHostControlMsg::ClientJoined { .. } => {
                                    update_status(status, |s| {
                                        s.connected_clients = s.connected_clients.saturating_add(1);
                                    });
                                }
                                RelayHostControlMsg::ClientLeft { client_id } => {
                                    authed_clients
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .remove(&client_id);
                                    update_status(status, |s| {
                                        s.connected_clients = s.connected_clients.saturating_sub(1);
                                    });
                                }
                            }
                        }
                    }
                    WsOpcode::Binary | WsOpcode::Continuation => {
                        let Ok((client_id, e2ee_slice)) = unpack_routed_e2ee_frame(&frame.payload) else {
                            continue;
                        };
                        let key = gateway.e2ee_key();
                        let Ok(plaintext) = key.decrypt_frame(e2ee_slice) else {
                            continue;
                        };
                        let gw_clone = Arc::clone(gateway);
                        let authed_clone = Arc::clone(&authed_clients);
                        let out_tx_clone = out_tx.clone();
                        tokio::spawn(async move {
                            if let Some(reply_val) =
                                handle_decrypted_client_rpc(&gw_clone, &authed_clone, client_id, &plaintext).await
                            {
                                if let Ok(reply_bytes) = serde_json::to_vec(&reply_val) {
                                    if let Ok(enc) = gw_clone.e2ee_key().encrypt_frame(&reply_bytes) {
                                        let routed = pack_routed_e2ee_frame(client_id, &enc);
                                        let ws_bin = encode_client_ws_frame(WsOpcode::Binary, &routed);
                                        let _ = out_tx_clone.send(ws_bin).await;
                                    }
                                }
                            }
                        });
                    }
                }
            }
        }
    }
}

async fn handle_decrypted_client_rpc(
    gateway: &Arc<RemoteControlGateway>,
    authed_clients: &Arc<Mutex<HashMap<u64, String>>>,
    client_id: u64,
    plaintext: &[u8],
) -> Option<Value> {
    let req: Value = serde_json::from_slice(plaintext).ok()?;
    let req_id = req.get("req_id").cloned().unwrap_or(Value::Null);
    let op = req.get("op").and_then(|v| v.as_str()).unwrap_or("");

    match op {
        "pair" => {
            let code = req
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let device_name = req
                .get("device_name")
                .and_then(|v| v.as_str())
                .unwrap_or("Mobile PWA (E2EE Relay)")
                .trim();
            match gateway.exchange_pairing_code(code, device_name, None) {
                Ok((raw_token, device)) => {
                    authed_clients
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(client_id, device.device_id.clone());
                    Some(json!({
                        "type": "rpc_res",
                        "req_id": req_id,
                        "ok": true,
                        "token": raw_token,
                        "device_id": device.device_id,
                        "device_name": device.device_name,
                        "seq": gateway.latest_seq(),
                        "snapshot": gateway.latest_snapshot(),
                    }))
                }
                Err(err) => Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 401,
                    "error": err.to_string(),
                })),
            }
        }
        "auth" | "snapshot" => {
            let tok = req.get("token").and_then(|v| v.as_str()).unwrap_or("");
            let Some(device_id) = gateway.authenticate_token(tok, None) else {
                authed_clients
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&client_id);
                return Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 401,
                    "error": "设备凭证无效或已吊销",
                }));
            };
            authed_clients
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(client_id, device_id);
            let replayed_events: Vec<Value> = req
                .get("last_ack_seq")
                .and_then(|v| v.as_u64())
                .map(|ack| {
                    gateway
                        .replay_since(ack)
                        .into_iter()
                        .filter_map(|f| serde_json::from_str::<Value>(&f.payload_json).ok())
                        .collect()
                })
                .unwrap_or_default();
            Some(json!({
                "type": "rpc_res",
                "req_id": req_id,
                "ok": true,
                "seq": gateway.latest_seq(),
                "snapshot": gateway.latest_snapshot(),
                "replayed_events": replayed_events,
            }))
        }
        "command" => {
            let tok = req.get("token").and_then(|v| v.as_str()).unwrap_or("");
            let Some(device_id) = gateway.authenticate_token(tok, None) else {
                authed_clients
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&client_id);
                return Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 401,
                    "error": "设备凭证无效或已吊销",
                }));
            };
            authed_clients
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(client_id, device_id.clone());
            let Some(cmd_val) = req.get("command").cloned() else {
                return Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 400,
                    "error": "Missing command payload",
                }));
            };
            let client_cmd_id = cmd_val
                .get("client_cmd_id")
                .and_then(Value::as_str)
                .or_else(|| req.get("client_cmd_id").and_then(Value::as_str))
                .map(str::to_string);
            match serde_json::from_value::<RemoteInboundCommand>(cmd_val) {
                Ok(cmd) => {
                    let accepted = gateway.enqueue_inbound_command_idempotent(
                        &device_id,
                        client_cmd_id.as_deref(),
                        cmd,
                    );
                    Some(json!({
                        "type": "rpc_res",
                        "req_id": req_id,
                        "ok": true,
                        "deduplicated": !accepted,
                    }))
                }
                Err(err) => Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 400,
                    "error": format!("Invalid command JSON: {err}"),
                })),
            }
        }
        "transcribe" => {
            let tok = req.get("token").and_then(|v| v.as_str()).unwrap_or("");
            let Some(device_id) = gateway.authenticate_token(tok, None) else {
                return Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 401,
                    "error": "设备凭证无效或已吊销",
                }));
            };
            authed_clients
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(client_id, device_id);
            if !gateway.has_audio_transcriber() {
                return Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 501,
                    "error": "Host offline Whisper voice transcription is not configured",
                }));
            }
            let raw_b64 = req
                .get("data_base64")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let (data_url_mime, _) = super::strip_data_url_prefix(raw_b64);
            let mime_type = req
                .get("mime_type")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .or(data_url_mime)
                .unwrap_or("audio/webm");
            let file_name = req
                .get("file_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let decoded = match super::decode_base64_clean(raw_b64, super::MAX_REMOTE_AUDIO_BYTES) {
                Ok(b) => b,
                Err(err) => {
                    return Some(json!({
                        "type": "rpc_res",
                        "req_id": req_id,
                        "ok": false,
                        "status": 400,
                        "error": err.to_string(),
                    }));
                }
            };
            let hint = if file_name.is_empty() {
                mime_type.to_string()
            } else {
                format!("{file_name}|{mime_type}")
            };
            let gw = Arc::clone(gateway);
            let res = tokio::time::timeout(
                Duration::from_secs(120),
                tokio::task::spawn_blocking(move || gw.transcribe_audio_bytes(&decoded, &hint)),
            )
            .await;
            match res {
                Ok(Ok(Ok(text))) => Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": true,
                    "text": text,
                })),
                Ok(Ok(Err(err))) => Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 422,
                    "error": err.to_string(),
                })),
                Ok(Err(join_err)) => Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 500,
                    "error": format!("Transcription worker error: {join_err}"),
                })),
                Err(_) => Some(json!({
                    "type": "rpc_res",
                    "req_id": req_id,
                    "ok": false,
                    "status": 504,
                    "error": "Audio transcription timed out after 120s",
                })),
            }
        }
        _ => Some(json!({
            "type": "rpc_res",
            "req_id": req_id,
            "ok": false,
            "status": 400,
            "error": format!("Unsupported E2EE relay op '{op}'"),
        })),
    }
}

/// Fetches current `RelayQuotaSnapshot` via HTTP(S) `GET /v1/quota` (`Bearer cnxp_...`).
pub async fn fetch_relay_quota_http(
    relay_endpoint: &str,
    license_key: &str,
) -> Result<RelayQuotaSnapshot> {
    let origin = super::e2ee::normalize_relay_web_origin(relay_endpoint)
        .context("Invalid relay endpoint URL")?;
    let url = format!("{origin}/v1/quota");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;
    let resp = client
        .get(&url)
        .bearer_auth(license_key.trim())
        .send()
        .await
        .with_context(|| format!("Failed to reach {url}"))?;
    let code = resp.status();
    if !code.is_success() {
        let body = resp.text().await.unwrap_or_default();
        bail!("Relay quota check failed ({code}): {body}");
    }
    resp.json::<RelayQuotaSnapshot>()
        .await
        .context("Invalid RelayQuotaSnapshot JSON")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn client_masked_ws_frame_decodes_cleanly_on_server_reader() {
        let payload = vec![0xAB; 1024];
        let masked = encode_client_ws_frame(WsOpcode::Binary, &payload);
        // Ensure mask bit (0x80) is set in second header byte per RFC 6455 §5.3
        assert_ne!(masked[1] & 0x80, 0);
        let mut cur = std::io::Cursor::new(masked);
        let frame = read_ws_frame(&mut cur).await.unwrap().unwrap();
        assert_eq!(frame.opcode, WsOpcode::Binary);
        assert_eq!(frame.payload, payload);
    }
}
