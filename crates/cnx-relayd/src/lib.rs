//! `cnx-relayd` zero-knowledge E2EE blind WebSocket relay server and license billing REST API.
//!
//! Endpoints:
//! - `GET /` & `GET /index.html`: serves the self-contained Mobile PWA (`#room=...&k=...&pair=...` fragment stays local in browser).
//! - `GET /manifest.json`: Web App Manifest.
//! - `GET /v1/health`: liveness & service health JSON.
//! - `GET /v1/quota`: returns real-time `RelayQuotaSnapshot` for `Authorization: Bearer cnxp_...`.
//! - `GET /v1/host`: Desktop Host WebSocket tunnel (`Authorization: Bearer cnxp_...`).
//! - `GET /v1/client?room={room_slug}`: Mobile PWA zero-knowledge binary E2EE WebSocket endpoint.
//! - `POST /admin/v1/licenses/issue`: `RELAY_ADMIN_TOKEN`-protected automatic license issuance webhook.
//! - `POST /admin/v1/licenses/renew`: `RELAY_ADMIN_TOKEN`-protected automatic license renewal/upgrade webhook.

pub mod ledger;
pub mod ws_wire;

use crate::ledger::{
    constant_time_eq, unix_now_secs, LicenseLedger, LiveLicenseMeter, MeterChargeVerdict,
};
use crate::ws_wire::{
    encode_server_ws_frame, encode_ws_close_frame, extract_bearer_token, read_http_req,
    read_ws_frame_bounded, write_http_json, write_http_response, write_ws_upgrade_handshake,
    ParsedHttpReq, WsOpcode, WsReadOutcome,
};
use anyhow::{Context, Result};
use cnx_protocol::relay_api::{
    IssueLicenseRequest, RelayHostControlMsg, RenewLicenseRequest, WS_CLOSE_CONCURRENCY_EXCEEDED,
    WS_CLOSE_LICENSE_EXPIRED, WS_CLOSE_QUOTA_EXCEEDED,
};
use cnx_protocol::remote_pwa::{MOBILE_PWA_HTML, MOBILE_PWA_MANIFEST_JSON};
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

#[derive(Clone, Debug)]
pub struct RelayServerConfig {
    pub bind_addr: SocketAddr,
    pub db_path: PathBuf,
    pub admin_token: String,
    /// Interval for batch-flushing atomic byte counters to SQLite WAL (default: 10s).
    pub wal_flush_interval: Duration,
}

impl Default for RelayServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::from(([0, 0, 0, 0], cnx_protocol::DEFAULT_RELAYD_PORT)),
            db_path: PathBuf::from("./data/cnx-relayd.db"),
            admin_token: String::new(),
            wal_flush_interval: Duration::from_secs(10),
        }
    }
}

#[derive(Clone)]
enum OutboundPeerEvent {
    RawWsFrame(Vec<u8>),
    ForceClose { code: u16, reason: String },
}

#[derive(Default)]
struct RoomState {
    hosts: HashMap<u64, mpsc::Sender<OutboundPeerEvent>>,
    clients: HashMap<u64, mpsc::Sender<OutboundPeerEvent>>,
}

pub struct RelayState {
    pub ledger: Arc<LicenseLedger>,
    pub admin_token: String,
    rooms: Mutex<HashMap<String, RoomState>>,
    next_peer_id: AtomicU64,
}

impl RelayState {
    pub fn new(ledger: Arc<LicenseLedger>, admin_token: String) -> Arc<Self> {
        Arc::new(Self {
            ledger,
            admin_token,
            rooms: Mutex::new(HashMap::new()),
            next_peer_id: AtomicU64::new(1),
        })
    }

    fn alloc_peer_id(&self) -> u64 {
        self.next_peer_id.fetch_add(1, Ordering::Relaxed)
    }

    fn register_host(
        &self,
        room_slug: &str,
        host_id: u64,
        tx: mpsc::Sender<OutboundPeerEvent>,
    ) -> Vec<u64> {
        let mut rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
        let room = rooms.entry(room_slug.to_string()).or_default();
        room.hosts.insert(host_id, tx);
        room.clients.keys().copied().collect()
    }

    fn unregister_host(&self, room_slug: &str, host_id: u64) {
        let mut rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(room) = rooms.get_mut(room_slug) {
            room.hosts.remove(&host_id);
            if room.hosts.is_empty() && room.clients.is_empty() {
                rooms.remove(room_slug);
            }
        }
    }

    fn register_client(
        &self,
        room_slug: &str,
        client_id: u64,
        tx: mpsc::Sender<OutboundPeerEvent>,
    ) {
        let host_senders: Vec<mpsc::Sender<OutboundPeerEvent>> = {
            let mut rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
            let room = rooms.entry(room_slug.to_string()).or_default();
            room.clients.insert(client_id, tx);
            room.hosts.values().cloned().collect()
        };
        if let Ok(ctrl) = serde_json::to_vec(&RelayHostControlMsg::ClientJoined { client_id }) {
            let ws_text = encode_server_ws_frame(WsOpcode::Text, &ctrl);
            for htx in host_senders {
                let _ = htx.try_send(OutboundPeerEvent::RawWsFrame(ws_text.clone()));
            }
        }
    }

    fn unregister_client(&self, room_slug: &str, client_id: u64) {
        let host_senders: Vec<mpsc::Sender<OutboundPeerEvent>> = {
            let mut rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(room) = rooms.get_mut(room_slug) {
                room.clients.remove(&client_id);
                let hosts = room.hosts.values().cloned().collect();
                if room.hosts.is_empty() && room.clients.is_empty() {
                    rooms.remove(room_slug);
                }
                hosts
            } else {
                Vec::new()
            }
        };
        if let Ok(ctrl) = serde_json::to_vec(&RelayHostControlMsg::ClientLeft { client_id }) {
            let ws_text = encode_server_ws_frame(WsOpcode::Text, &ctrl);
            for htx in host_senders {
                let _ = htx.try_send(OutboundPeerEvent::RawWsFrame(ws_text.clone()));
            }
        }
    }

    fn forward_client_e2ee_to_hosts(&self, room_slug: &str, client_id: u64, e2ee_frame: &[u8]) {
        let host_senders: Vec<mpsc::Sender<OutboundPeerEvent>> = {
            let rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
            rooms
                .get(room_slug)
                .map(|r| r.hosts.values().cloned().collect())
                .unwrap_or_default()
        };
        if host_senders.is_empty() {
            return;
        }
        let mut routed = Vec::with_capacity(8 + e2ee_frame.len());
        routed.extend_from_slice(&client_id.to_be_bytes());
        routed.extend_from_slice(e2ee_frame);
        let ws_bin = encode_server_ws_frame(WsOpcode::Binary, &routed);
        for htx in host_senders {
            let _ = htx.try_send(OutboundPeerEvent::RawWsFrame(ws_bin.clone()));
        }
    }

    fn forward_host_e2ee_to_clients(
        &self,
        room_slug: &str,
        target_client_id: u64,
        e2ee_frame: &[u8],
    ) {
        let client_senders: Vec<mpsc::Sender<OutboundPeerEvent>> = {
            let rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
            let Some(room) = rooms.get(room_slug) else {
                return;
            };
            if target_client_id == 0 {
                room.clients.values().cloned().collect()
            } else {
                room.clients
                    .get(&target_client_id)
                    .cloned()
                    .into_iter()
                    .collect()
            }
        };
        if client_senders.is_empty() {
            return;
        }
        let ws_bin = encode_server_ws_frame(WsOpcode::Binary, e2ee_frame);
        for ctx in client_senders {
            let _ = ctx.try_send(OutboundPeerEvent::RawWsFrame(ws_bin.clone()));
        }
    }

    fn push_quota_sync_to_room_hosts(&self, meter: &LiveLicenseMeter) {
        let host_senders: Vec<mpsc::Sender<OutboundPeerEvent>> = {
            let rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
            rooms
                .get(&meter.room_slug)
                .map(|r| r.hosts.values().cloned().collect())
                .unwrap_or_default()
        };
        if host_senders.is_empty() {
            return;
        }
        if let Ok(ctrl) = serde_json::to_vec(&RelayHostControlMsg::QuotaSync {
            quota: meter.snapshot(),
        }) {
            let ws_text = encode_server_ws_frame(WsOpcode::Text, &ctrl);
            for htx in host_senders {
                let _ = htx.try_send(OutboundPeerEvent::RawWsFrame(ws_text.clone()));
            }
        }
    }

    fn force_close_entire_room(&self, room_slug: &str, code: u16, reason: &str) {
        let peers: Vec<mpsc::Sender<OutboundPeerEvent>> = {
            let rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
            let Some(room) = rooms.get(room_slug) else {
                return;
            };
            room.hosts
                .values()
                .chain(room.clients.values())
                .cloned()
                .collect()
        };
        for tx in peers {
            let _ = tx.try_send(OutboundPeerEvent::ForceClose {
                code,
                reason: reason.to_string(),
            });
        }
    }
}

pub struct RunningRelayServer {
    pub local_addr: SocketAddr,
    pub state: Arc<RelayState>,
    accept_task: JoinHandle<()>,
    flush_task: JoinHandle<()>,
}

impl RunningRelayServer {
    pub async fn shutdown(self) {
        self.accept_task.abort();
        self.flush_task.abort();
        let _ = self.state.ledger.flush_dirty_deltas_to_sqlite();
    }
}

pub async fn start_relay_server(cfg: RelayServerConfig) -> Result<RunningRelayServer> {
    let ledger = LicenseLedger::open(&cfg.db_path)?;
    let state = RelayState::new(Arc::clone(&ledger), cfg.admin_token);
    let listener = TcpListener::bind(cfg.bind_addr)
        .await
        .with_context(|| format!("Failed to bind cnx-relayd on {}", cfg.bind_addr))?;
    let local_addr = listener.local_addr()?;

    let state_for_flush = Arc::clone(&state);
    let flush_every = cfg.wal_flush_interval.max(Duration::from_millis(50));
    let flush_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(flush_every);
        interval.tick().await;
        loop {
            interval.tick().await;
            if let Err(err) = state_for_flush.ledger.flush_dirty_deltas_to_sqlite() {
                tracing::warn!("SQLite WAL batch flush error: {err}");
            }
        }
    });

    let state_for_accept = Arc::clone(&state);
    let conn_sem = Arc::new(tokio::sync::Semaphore::new(4096));
    let accept_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _peer)) = listener.accept().await else {
                break;
            };
            let _ = stream.set_nodelay(true);
            let Ok(permit) = Arc::clone(&conn_sem).try_acquire_owned() else {
                drop(stream);
                continue;
            };
            let st = Arc::clone(&state_for_accept);
            tokio::spawn(async move {
                let _permit = permit;
                let _ = serve_relay_connection(stream, st).await;
            });
        }
    });

    Ok(RunningRelayServer {
        local_addr,
        state,
        accept_task,
        flush_task,
    })
}

fn verify_admin_bearer(req: &ParsedHttpReq, expected_admin_token: &str) -> bool {
    let clean_expected = expected_admin_token.trim();
    if clean_expected.is_empty() {
        return false;
    }
    let Some(submitted) = extract_bearer_token(req) else {
        return false;
    };
    constant_time_eq(&submitted, clean_expected)
}

pub async fn serve_relay_connection<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    state: Arc<RelayState>,
) -> Result<()> {
    let Some(req) = tokio::time::timeout(Duration::from_secs(20), read_http_req(&mut stream))
        .await
        .context("HTTP header read timed out")??
    else {
        return Ok(());
    };

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/" | "/index.html") => {
            write_http_response(
                &mut stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                MOBILE_PWA_HTML.as_bytes(),
            )
            .await
        }
        ("GET", "/manifest.json") => {
            write_http_response(
                &mut stream,
                200,
                "OK",
                "application/manifest+json; charset=utf-8",
                MOBILE_PWA_MANIFEST_JSON.as_bytes(),
            )
            .await
        }
        ("GET", "/v1/health" | "/healthz") => {
            write_http_json(
                &mut stream,
                200,
                "OK",
                json!({
                    "status": "ok",
                    "service": "cnx-relayd",
                    "mode": "zero-knowledge-e2ee",
                }),
            )
            .await
        }
        ("GET", "/v1/quota") => {
            let Some(raw_key) = extract_bearer_token(&req) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Missing Bearer cnxp_ license key" }),
                )
                .await;
            };
            let Some(meter) = state.ledger.authenticate_license_key(&raw_key) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Invalid cnxp_ license key" }),
                )
                .await;
            };
            write_http_json(
                &mut stream,
                200,
                "OK",
                serde_json::to_value(meter.snapshot())?,
            )
            .await
        }
        ("POST", "/admin/v1/licenses/issue") => {
            if !verify_admin_bearer(&req, &state.admin_token) {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Invalid or unset RELAY_ADMIN_TOKEN" }),
                )
                .await;
            }
            let parsed: IssueLicenseRequest = if req.body.is_empty() {
                IssueLicenseRequest {
                    tier: cnx_protocol::RelayTier::Pro,
                    duration_days: Some(30),
                    expires_at: None,
                    room_slug: None,
                    monthly_quota_bytes: None,
                    max_frame_bytes: None,
                    max_hosts: None,
                    max_clients: None,
                    external_ref: None,
                }
            } else {
                match serde_json::from_slice(&req.body) {
                    Ok(v) => v,
                    Err(err) => {
                        return write_http_json(
                            &mut stream,
                            400,
                            "Bad Request",
                            json!({ "error": format!("Invalid IssueLicenseRequest JSON: {err}") }),
                        )
                        .await;
                    }
                }
            };
            match state.ledger.issue_license(parsed) {
                Ok(resp) => {
                    write_http_json(&mut stream, 201, "Created", serde_json::to_value(resp)?).await
                }
                Err(err) => {
                    write_http_json(
                        &mut stream,
                        422,
                        "Unprocessable Entity",
                        json!({ "error": err.to_string() }),
                    )
                    .await
                }
            }
        }
        ("POST", "/admin/v1/licenses/renew") => {
            if !verify_admin_bearer(&req, &state.admin_token) {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Invalid or unset RELAY_ADMIN_TOKEN" }),
                )
                .await;
            }
            let parsed: RenewLicenseRequest = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(err) => {
                    return write_http_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        json!({ "error": format!("Invalid RenewLicenseRequest JSON: {err}") }),
                    )
                    .await;
                }
            };
            match state.ledger.renew_license(parsed) {
                Ok(resp) => {
                    if let Some(meter) = state.ledger.lookup_by_room(&resp.quota.room_slug) {
                        state.push_quota_sync_to_room_hosts(&meter);
                    }
                    write_http_json(&mut stream, 200, "OK", serde_json::to_value(resp)?).await
                }
                Err(err) => {
                    write_http_json(
                        &mut stream,
                        404,
                        "Not Found",
                        json!({ "error": err.to_string() }),
                    )
                    .await
                }
            }
        }
        ("GET", "/v1/host") => handle_host_ws_upgrade(stream, req, state).await,
        ("GET", "/v1/client") => handle_client_ws_upgrade(stream, req, state).await,
        _ => {
            write_http_json(
                &mut stream,
                404,
                "Not Found",
                json!({ "error": "Route not found" }),
            )
            .await
        }
    }
}

async fn upgrade_and_immediately_close<S: AsyncWrite + Unpin>(
    mut stream: S,
    ws_key: &str,
    close_code: u16,
    reason: &str,
) -> Result<()> {
    write_ws_upgrade_handshake(&mut stream, ws_key).await?;
    let close_frame = encode_ws_close_frame(close_code, reason);
    stream.write_all(&close_frame).await?;
    stream.flush().await?;
    Ok(())
}

async fn handle_host_ws_upgrade<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    req: ParsedHttpReq,
    state: Arc<RelayState>,
) -> Result<()> {
    let upgrade_ok = req
        .headers
        .get("upgrade")
        .is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
    let Some(ws_key) = req.headers.get("sec-websocket-key").cloned() else {
        return write_http_json(
            &mut stream,
            400,
            "Bad Request",
            json!({ "error": "Missing Sec-WebSocket-Key" }),
        )
        .await;
    };
    if !upgrade_ok {
        return write_http_json(
            &mut stream,
            400,
            "Bad Request",
            json!({ "error": "Expected Upgrade: websocket" }),
        )
        .await;
    }

    let Some(raw_key) = extract_bearer_token(&req) else {
        return write_http_json(
            &mut stream,
            401,
            "Unauthorized",
            json!({ "error": "Missing Bearer cnxp_ license key" }),
        )
        .await;
    };
    let Some(meter) = state.ledger.authenticate_license_key(&raw_key) else {
        return write_http_json(
            &mut stream,
            401,
            "Unauthorized",
            json!({ "error": "Invalid cnxp_ license key" }),
        )
        .await;
    };

    let now = unix_now_secs();
    if meter.is_expired_or_disabled(now) {
        return upgrade_and_immediately_close(
            stream,
            &ws_key,
            WS_CLOSE_LICENSE_EXPIRED,
            "License Expired",
        )
        .await;
    }
    if meter.snapshot().remaining_bytes() == 0 {
        return upgrade_and_immediately_close(
            stream,
            &ws_key,
            WS_CLOSE_QUOTA_EXCEEDED,
            "Quota Exceeded",
        )
        .await;
    }
    let Some(_host_slot) = meter.try_acquire_host_slot() else {
        return upgrade_and_immediately_close(
            stream,
            &ws_key,
            WS_CLOSE_CONCURRENCY_EXCEEDED,
            "Concurrent Host Limit Reached",
        )
        .await;
    };

    write_ws_upgrade_handshake(&mut stream, &ws_key).await?;

    let host_id = state.alloc_peer_id();
    let (tx, mut rx) = mpsc::channel::<OutboundPeerEvent>(128);
    let existing_clients = state.register_host(&meter.room_slug, host_id, tx);

    // Send initial RelayWelcome with quota snapshot + any already-waiting mobile clients
    let welcome = serde_json::to_vec(&RelayHostControlMsg::RelayWelcome {
        quota: meter.snapshot(),
    })?;
    if stream
        .write_all(&encode_server_ws_frame(WsOpcode::Text, &welcome))
        .await
        .is_err()
    {
        state.unregister_host(&meter.room_slug, host_id);
        return Ok(());
    }
    for cid in existing_clients {
        let joined = serde_json::to_vec(&RelayHostControlMsg::ClientJoined { client_id: cid })?;
        let _ = stream
            .write_all(&encode_server_ws_frame(WsOpcode::Text, &joined))
            .await;
    }
    let _ = stream.flush().await;

    let mut sync_tick = tokio::time::interval(Duration::from_secs(10));
    sync_tick.tick().await;
    let mut relayed_frames_since_sync = 0u32;

    loop {
        // Host frames include an 8-byte routing header `[8B client_id_be || E2EE_FRAME]`
        let max_wire_len = meter
            .max_frame_bytes
            .load(Ordering::Acquire)
            .saturating_add(8);

        tokio::select! {
            _ = sync_tick.tick() => {
                if meter.is_expired_or_disabled(unix_now_secs()) {
                    let _ = stream.write_all(&encode_ws_close_frame(WS_CLOSE_LICENSE_EXPIRED, "License Expired")).await;
                    let _ = stream.flush().await;
                    state.force_close_entire_room(&meter.room_slug, WS_CLOSE_LICENSE_EXPIRED, "License Expired");
                    break;
                }
                if relayed_frames_since_sync > 0 {
                    relayed_frames_since_sync = 0;
                    if let Ok(qmsg) = serde_json::to_vec(&RelayHostControlMsg::QuotaSync { quota: meter.snapshot() }) {
                        if stream.write_all(&encode_server_ws_frame(WsOpcode::Text, &qmsg)).await.is_err() {
                            break;
                        }
                    }
                }
            }
            Some(ev) = rx.recv() => {
                match ev {
                    OutboundPeerEvent::RawWsFrame(raw) => {
                        if stream.write_all(&raw).await.is_err() || stream.flush().await.is_err() {
                            break;
                        }
                    }
                    OutboundPeerEvent::ForceClose { code, reason } => {
                        let _ = stream.write_all(&encode_ws_close_frame(code, &reason)).await;
                        let _ = stream.flush().await;
                        break;
                    }
                }
            }
            read_res = read_ws_frame_bounded(&mut stream, max_wire_len) => {
                match read_res {
                    Ok(WsReadOutcome::Eof) | Err(_) => break,
                    Ok(WsReadOutcome::FrameTooLarge(_)) => {
                        let _ = stream
                            .write_all(&encode_ws_close_frame(
                                WS_CLOSE_QUOTA_EXCEEDED,
                                "Quota Exceeded: frame exceeds plan limit",
                            ))
                            .await;
                        let _ = stream.flush().await;
                        break;
                    }
                    Ok(WsReadOutcome::Frame(frame)) => match frame.opcode {
                        WsOpcode::Close => {
                            let _ = stream.write_all(&encode_ws_close_frame(1000, "bye")).await;
                            break;
                        }
                        WsOpcode::Ping => {
                            let _ = stream
                                .write_all(&encode_server_ws_frame(WsOpcode::Pong, &frame.payload))
                                .await;
                        }
                        WsOpcode::Pong | WsOpcode::Text => {}
                        WsOpcode::Binary | WsOpcode::Continuation => {
                            if frame.payload.len() < 8 + 28 {
                                continue;
                            }
                            let mut cid_bytes = [0u8; 8];
                            cid_bytes.copy_from_slice(&frame.payload[..8]);
                            let target_cid = u64::from_be_bytes(cid_bytes);
                            let e2ee_slice = &frame.payload[8..];

                            match meter.try_charge_frame(e2ee_slice.len(), unix_now_secs()) {
                                MeterChargeVerdict::Allowed { .. } => {
                                    relayed_frames_since_sync = relayed_frames_since_sync.saturating_add(1);
                                    state.forward_host_e2ee_to_clients(&meter.room_slug, target_cid, e2ee_slice);
                                }
                                MeterChargeVerdict::FrameTooLarge { .. }
                                | MeterChargeVerdict::QuotaExceeded { .. } => {
                                    if let Ok(qmsg) = serde_json::to_vec(&RelayHostControlMsg::QuotaSync {
                                        quota: meter.snapshot(),
                                    }) {
                                        let _ = stream
                                            .write_all(&encode_server_ws_frame(WsOpcode::Text, &qmsg))
                                            .await;
                                    }
                                    let _ = stream
                                        .write_all(&encode_ws_close_frame(
                                            WS_CLOSE_QUOTA_EXCEEDED,
                                            "Quota Exceeded",
                                        ))
                                        .await;
                                    let _ = stream.flush().await;
                                    state.force_close_entire_room(
                                        &meter.room_slug,
                                        WS_CLOSE_QUOTA_EXCEEDED,
                                        "Quota Exceeded",
                                    );
                                    break;
                                }
                                MeterChargeVerdict::LicenseExpired => {
                                    let _ = stream
                                        .write_all(&encode_ws_close_frame(
                                            WS_CLOSE_LICENSE_EXPIRED,
                                            "License Expired",
                                        ))
                                        .await;
                                    let _ = stream.flush().await;
                                    state.force_close_entire_room(
                                        &meter.room_slug,
                                        WS_CLOSE_LICENSE_EXPIRED,
                                        "License Expired",
                                    );
                                    break;
                                }
                            }
                        }
                    },
                }
            }
        }
    }

    state.unregister_host(&meter.room_slug, host_id);
    Ok(())
}

async fn handle_client_ws_upgrade<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    req: ParsedHttpReq,
    state: Arc<RelayState>,
) -> Result<()> {
    let upgrade_ok = req
        .headers
        .get("upgrade")
        .is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
    let Some(ws_key) = req.headers.get("sec-websocket-key").cloned() else {
        return write_http_json(
            &mut stream,
            400,
            "Bad Request",
            json!({ "error": "Missing Sec-WebSocket-Key" }),
        )
        .await;
    };
    if !upgrade_ok {
        return write_http_json(
            &mut stream,
            400,
            "Bad Request",
            json!({ "error": "Expected Upgrade: websocket" }),
        )
        .await;
    }

    let room_slug = req
        .query
        .get("room")
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let Some(meter) = state.ledger.lookup_by_room(&room_slug) else {
        return write_http_json(
            &mut stream,
            404,
            "Not Found",
            json!({ "error": "Unknown relay room" }),
        )
        .await;
    };

    let now = unix_now_secs();
    if meter.is_expired_or_disabled(now) {
        return upgrade_and_immediately_close(
            stream,
            &ws_key,
            WS_CLOSE_LICENSE_EXPIRED,
            "License Expired",
        )
        .await;
    }
    if meter.snapshot().remaining_bytes() == 0 {
        return upgrade_and_immediately_close(
            stream,
            &ws_key,
            WS_CLOSE_QUOTA_EXCEEDED,
            "Quota Exceeded",
        )
        .await;
    }
    let Some(_client_slot) = meter.try_acquire_client_slot() else {
        return upgrade_and_immediately_close(
            stream,
            &ws_key,
            WS_CLOSE_CONCURRENCY_EXCEEDED,
            "Concurrent Mobile Client Limit Reached",
        )
        .await;
    };

    write_ws_upgrade_handshake(&mut stream, &ws_key).await?;

    let client_id = state.alloc_peer_id();
    let (tx, mut rx) = mpsc::channel::<OutboundPeerEvent>(128);
    state.register_client(&meter.room_slug, client_id, tx);

    let mut ping_tick = tokio::time::interval(Duration::from_secs(25));
    ping_tick.tick().await;

    loop {
        let max_frame = meter.max_frame_bytes.load(Ordering::Acquire);
        tokio::select! {
            _ = ping_tick.tick() => {
                if meter.is_expired_or_disabled(unix_now_secs()) {
                    let _ = stream.write_all(&encode_ws_close_frame(WS_CLOSE_LICENSE_EXPIRED, "License Expired")).await;
                    let _ = stream.flush().await;
                    break;
                }
                if stream.write_all(&encode_server_ws_frame(WsOpcode::Ping, b"cnx")).await.is_err() {
                    break;
                }
            }
            Some(ev) = rx.recv() => {
                match ev {
                    OutboundPeerEvent::RawWsFrame(raw) => {
                        if stream.write_all(&raw).await.is_err() || stream.flush().await.is_err() {
                            break;
                        }
                    }
                    OutboundPeerEvent::ForceClose { code, reason } => {
                        let _ = stream.write_all(&encode_ws_close_frame(code, &reason)).await;
                        let _ = stream.flush().await;
                        break;
                    }
                }
            }
            read_res = read_ws_frame_bounded(&mut stream, max_frame) => {
                match read_res {
                    Ok(WsReadOutcome::Eof) | Err(_) => break,
                    Ok(WsReadOutcome::FrameTooLarge(_)) => {
                        state.push_quota_sync_to_room_hosts(&meter);
                        let _ = stream
                            .write_all(&encode_ws_close_frame(
                                WS_CLOSE_QUOTA_EXCEEDED,
                                "Quota Exceeded: frame exceeds plan limit",
                            ))
                            .await;
                        let _ = stream.flush().await;
                        state.force_close_entire_room(
                            &meter.room_slug,
                            WS_CLOSE_QUOTA_EXCEEDED,
                            "Quota Exceeded: frame exceeds plan limit",
                        );
                        break;
                    }
                    Ok(WsReadOutcome::Frame(frame)) => match frame.opcode {
                        WsOpcode::Close => {
                            let _ = stream.write_all(&encode_ws_close_frame(1000, "bye")).await;
                            break;
                        }
                        WsOpcode::Ping => {
                            let _ = stream
                                .write_all(&encode_server_ws_frame(WsOpcode::Pong, &frame.payload))
                                .await;
                        }
                        WsOpcode::Pong | WsOpcode::Text => {
                            // Zero-knowledge enforcement: plaintext Text frames from clients are ignored!
                        }
                        WsOpcode::Binary | WsOpcode::Continuation => {
                            if frame.payload.len() < 28 {
                                continue;
                            }
                            match meter.try_charge_frame(frame.payload.len(), unix_now_secs()) {
                                MeterChargeVerdict::Allowed { .. } => {
                                    state.forward_client_e2ee_to_hosts(
                                        &meter.room_slug,
                                        client_id,
                                        &frame.payload,
                                    );
                                }
                                MeterChargeVerdict::FrameTooLarge { .. }
                                | MeterChargeVerdict::QuotaExceeded { .. } => {
                                    state.push_quota_sync_to_room_hosts(&meter);
                                    let _ = stream
                                        .write_all(&encode_ws_close_frame(
                                            WS_CLOSE_QUOTA_EXCEEDED,
                                            "Quota Exceeded",
                                        ))
                                        .await;
                                    let _ = stream.flush().await;
                                    state.force_close_entire_room(
                                        &meter.room_slug,
                                        WS_CLOSE_QUOTA_EXCEEDED,
                                        "Quota Exceeded",
                                    );
                                    break;
                                }
                                MeterChargeVerdict::LicenseExpired => {
                                    let _ = stream
                                        .write_all(&encode_ws_close_frame(
                                            WS_CLOSE_LICENSE_EXPIRED,
                                            "License Expired",
                                        ))
                                        .await;
                                    let _ = stream.flush().await;
                                    state.force_close_entire_room(
                                        &meter.room_slug,
                                        WS_CLOSE_LICENSE_EXPIRED,
                                        "License Expired",
                                    );
                                    break;
                                }
                            }
                        }
                    },
                }
            }
        }
    }

    state.unregister_client(&meter.room_slug, client_id);
    Ok(())
}
