//! Pure-Rust HTTP/1.1 + RFC 6455 WebSocket transport for `RemoteControlGateway`.

use super::pwa_ui::{MOBILE_PWA_HTML, MOBILE_PWA_MANIFEST_JSON};
use super::{RemoteControlGateway, RemoteInboundCommand};
use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_HTTP_HEADER_BYTES: usize = 32 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 12 * 1024 * 1024;
const MAX_WS_PAYLOAD_BYTES: usize = 12 * 1024 * 1024;

/// Pure-Rust RFC 3174 SHA-1 implementation used solely for RFC 6455 `Sec-WebSocket-Accept`.
pub fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, &word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Computes the RFC 6455 `Sec-WebSocket-Accept` response header value.
pub fn compute_ws_accept_key(client_key: &str) -> String {
    let mut input = String::with_capacity(client_key.trim().len() + WS_GUID.len());
    input.push_str(client_key.trim());
    input.push_str(WS_GUID);
    let digest = sha1_digest(input.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WsOpcode {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WsFrame {
    pub fin: bool,
    pub opcode: WsOpcode,
    pub payload: Vec<u8>,
}

/// Encodes a server-to-client unmasked RFC 6455 WebSocket frame.
pub fn encode_server_ws_frame(opcode: WsOpcode, payload: &[u8]) -> Vec<u8> {
    let op_byte = match opcode {
        WsOpcode::Continuation => 0x0,
        WsOpcode::Text => 0x1,
        WsOpcode::Binary => 0x2,
        WsOpcode::Close => 0x8,
        WsOpcode::Ping => 0x9,
        WsOpcode::Pong => 0xA,
    };
    let mut out = Vec::with_capacity(payload.len() + 10);
    out.push(0x80 | op_byte);
    if payload.len() < 126 {
        out.push(payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        out.push(126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

pub fn encode_ws_close_frame(code: u16, reason: &str) -> Vec<u8> {
    let reason_bytes = reason.as_bytes();
    let cap = reason_bytes.len().min(120);
    let mut payload = Vec::with_capacity(2 + cap);
    payload.extend_from_slice(&code.to_be_bytes());
    payload.extend_from_slice(&reason_bytes[..cap]);
    encode_server_ws_frame(WsOpcode::Close, &payload)
}

pub async fn read_ws_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Option<WsFrame>> {
    let mut hdr = [0u8; 2];
    match reader.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let fin = (hdr[0] & 0x80) != 0;
    let opcode = match hdr[0] & 0x0F {
        0x0 => WsOpcode::Continuation,
        0x1 => WsOpcode::Text,
        0x2 => WsOpcode::Binary,
        0x8 => WsOpcode::Close,
        0x9 => WsOpcode::Ping,
        0xA => WsOpcode::Pong,
        other => bail!("Unsupported WebSocket opcode 0x{other:x}"),
    };
    let masked = (hdr[1] & 0x80) != 0;
    let len7 = (hdr[1] & 0x7F) as usize;
    let len = if len7 < 126 {
        len7
    } else if len7 == 126 {
        let mut b = [0u8; 2];
        reader.read_exact(&mut b).await?;
        u16::from_be_bytes(b) as usize
    } else {
        let mut b = [0u8; 8];
        reader.read_exact(&mut b).await?;
        let raw = u64::from_be_bytes(b);
        anyhow::ensure!(
            raw <= MAX_WS_PAYLOAD_BYTES as u64,
            "WebSocket payload exceeds {MAX_WS_PAYLOAD_BYTES} bytes"
        );
        raw as usize
    };
    anyhow::ensure!(
        len <= MAX_WS_PAYLOAD_BYTES,
        "WebSocket payload exceeds {MAX_WS_PAYLOAD_BYTES} bytes"
    );

    let mut mask_key = [0u8; 4];
    if masked {
        reader.read_exact(&mut mask_key).await?;
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut payload).await?;
        if masked {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask_key[i & 3];
            }
        }
    }
    Ok(Some(WsFrame {
        fin,
        opcode,
        payload,
    }))
}

#[derive(Debug)]
pub struct ParsedHttpReq {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub fn parse_query_params(raw_query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in raw_query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub async fn read_http_req<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Option<ParsedHttpReq>> {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = reader.read(&mut tmp).await?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            bail!("Unexpected EOF inside HTTP headers");
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        anyhow::ensure!(buf.len() <= MAX_HTTP_HEADER_BYTES, "HTTP headers too large");
    }

    let (method, path, query, headers, content_len) = {
        let head = String::from_utf8_lossy(&buf[..header_end - 4]);
        let mut lines = head.lines();
        let req_line = lines.next().context("Empty HTTP request line")?;
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("GET").to_ascii_uppercase();
        let target = parts.next().unwrap_or("/");
        let (path_part, query_part) = target.split_once('?').unwrap_or((target, ""));
        let path = path_part.to_string();
        let query = parse_query_params(query_part);

        let mut headers = HashMap::new();
        let mut content_len = 0usize;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().to_string();
                if key == "content-length" {
                    content_len = val.parse::<usize>().context("Invalid Content-Length")?;
                }
                headers.insert(key, val);
            }
        }
        (method, path, query, headers, content_len)
    };
    anyhow::ensure!(
        content_len <= MAX_HTTP_BODY_BYTES,
        "HTTP body exceeds {MAX_HTTP_BODY_BYTES} bytes"
    );
    while buf.len() < header_end + content_len {
        let n = reader.read(&mut tmp).await?;
        if n == 0 {
            bail!("Unexpected EOF inside HTTP body");
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    Ok(Some(ParsedHttpReq {
        method,
        path,
        query,
        headers,
        body: buf[header_end..header_end + content_len].to_vec(),
    }))
}

async fn write_http_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body).await?;
    writer.flush().await?;
    Ok(())
}

async fn write_http_json<W: AsyncWrite + Unpin>(
    writer: &mut W,
    status: u16,
    reason: &str,
    val: Value,
) -> Result<()> {
    let bytes = serde_json::to_vec(&val)?;
    write_http_response(
        writer,
        status,
        reason,
        "application/json; charset=utf-8",
        &bytes,
    )
    .await
}

fn extract_bearer_token(req: &ParsedHttpReq) -> Option<String> {
    if let Some(auth) = req.headers.get("authorization") {
        if let Some(tok) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            let trimmed = tok.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Some(tok) = req.headers.get("x-remote-token") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    req.query
        .get("token")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub async fn serve_connection<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    peer: SocketAddr,
    gateway: Arc<RemoteControlGateway>,
) -> Result<()> {
    let Some(req) = tokio::time::timeout(Duration::from_secs(30), read_http_req(&mut stream))
        .await
        .context("HTTP request read timed out")??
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
        ("GET", "/api/health") => {
            write_http_json(&mut stream, 200, "OK", json!({ "status": "ok" })).await
        }
        ("POST", "/api/pair") => {
            let body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
            let code = body
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let device_name = body
                .get("device_name")
                .and_then(|v| v.as_str())
                .unwrap_or("Mobile Device")
                .trim();
            match gateway.exchange_pairing_code(code, device_name, Some(peer.ip())) {
                Ok((raw_token, device)) => {
                    write_http_json(
                        &mut stream,
                        200,
                        "OK",
                        json!({
                            "token": raw_token,
                            "device_id": device.device_id,
                            "device_name": device.device_name,
                        }),
                    )
                    .await
                }
                Err(err) => {
                    write_http_json(
                        &mut stream,
                        401,
                        "Unauthorized",
                        json!({ "error": err.to_string() }),
                    )
                    .await
                }
            }
        }
        ("GET", "/api/snapshot") => {
            let Some(tok) = extract_bearer_token(&req) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Missing device capability token" }),
                )
                .await;
            };
            let Some(_device_id) = gateway.authenticate_token(&tok, Some(peer.ip())) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Invalid or revoked device capability token" }),
                )
                .await;
            };
            let snap = gateway.latest_snapshot();
            write_http_json(&mut stream, 200, "OK", serde_json::to_value(snap)?).await
        }
        ("POST", "/api/command") => {
            let Some(tok) = extract_bearer_token(&req) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Missing device capability token" }),
                )
                .await;
            };
            let Some(device_id) = gateway.authenticate_token(&tok, Some(peer.ip())) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Invalid or revoked device capability token" }),
                )
                .await;
            };
            let raw_val: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(err) => {
                    return write_http_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        json!({ "error": format!("Invalid command JSON: {err}") }),
                    )
                    .await;
                }
            };
            let client_cmd_id = raw_val
                .get("client_cmd_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let cmd: RemoteInboundCommand = match serde_json::from_value(raw_val) {
                Ok(c) => c,
                Err(err) => {
                    return write_http_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        json!({ "error": format!("Invalid command JSON: {err}") }),
                    )
                    .await;
                }
            };
            let accepted = gateway.enqueue_inbound_command_idempotent(
                &device_id,
                client_cmd_id.as_deref(),
                cmd,
            );
            write_http_json(
                &mut stream,
                200,
                "OK",
                json!({ "ok": true, "deduplicated": !accepted }),
            )
            .await
        }
        ("POST", "/api/transcribe") => {
            let Some(tok) = extract_bearer_token(&req) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Missing device capability token" }),
                )
                .await;
            };
            let Some(_device_id) = gateway.authenticate_token(&tok, Some(peer.ip())) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Invalid or revoked device capability token" }),
                )
                .await;
            };
            if !gateway.has_audio_transcriber() {
                return write_http_json(
                    &mut stream,
                    501,
                    "Not Implemented",
                    json!({ "error": "Host offline Whisper voice transcription is not configured" }),
                )
                .await;
            }
            let body: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(err) => {
                    return write_http_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        json!({ "error": format!("Invalid audio JSON: {err}") }),
                    )
                    .await;
                }
            };
            let raw_b64 = body
                .get("data_base64")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let (data_url_mime, _) = super::strip_data_url_prefix(raw_b64);
            let mime_type = body
                .get("mime_type")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .or(data_url_mime)
                .unwrap_or("audio/webm");
            let file_name = body
                .get("file_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let decoded = match super::decode_base64_clean(raw_b64, super::MAX_REMOTE_AUDIO_BYTES) {
                Ok(bytes) => bytes,
                Err(err) => {
                    return write_http_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        json!({ "error": err.to_string() }),
                    )
                    .await;
                }
            };
            let hint = if file_name.is_empty() {
                mime_type.to_string()
            } else {
                format!("{file_name}|{mime_type}")
            };
            let gw = Arc::clone(&gateway);
            let transcribe_res = tokio::time::timeout(
                Duration::from_secs(120),
                tokio::task::spawn_blocking(move || gw.transcribe_audio_bytes(&decoded, &hint)),
            )
            .await;
            match transcribe_res {
                Ok(Ok(Ok(text))) => {
                    write_http_json(&mut stream, 200, "OK", json!({ "text": text })).await
                }
                Ok(Ok(Err(err))) => {
                    write_http_json(
                        &mut stream,
                        422,
                        "Unprocessable Entity",
                        json!({ "error": err.to_string() }),
                    )
                    .await
                }
                Ok(Err(join_err)) => {
                    write_http_json(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        json!({ "error": format!("Transcription worker error: {join_err}") }),
                    )
                    .await
                }
                Err(_) => {
                    write_http_json(
                        &mut stream,
                        504,
                        "Gateway Timeout",
                        json!({ "error": "Audio transcription timed out after 120s" }),
                    )
                    .await
                }
            }
        }
        ("GET", "/ws") => {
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
            let Some(tok) = extract_bearer_token(&req) else {
                return write_http_json(
                    &mut stream,
                    401,
                    "Unauthorized",
                    json!({ "error": "Missing WebSocket token" }),
                )
                .await;
            };
            let Some(device_id) = gateway.authenticate_token(&tok, Some(peer.ip())) else {
                // Upgrade briefly and close with 4001 so browser WebSocket immediately clears localStorage token.
                let accept = compute_ws_accept_key(&ws_key);
                let handshake = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                );
                let _ = stream.write_all(handshake.as_bytes()).await;
                let close = encode_ws_close_frame(4001, "Revoked or invalid token");
                let _ = stream.write_all(&close).await;
                let _ = stream.flush().await;
                return Ok(());
            };

            let last_ack_seq = req
                .query
                .get("last_ack_seq")
                .and_then(|s| s.trim().parse::<u64>().ok());
            let accept = compute_ws_accept_key(&ws_key);
            let handshake = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            stream.write_all(handshake.as_bytes()).await?;
            stream.flush().await?;
            run_websocket_session(stream, device_id, last_ack_seq, gateway).await
        }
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

async fn run_websocket_session<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    device_id: String,
    last_ack_seq: Option<u64>,
    gateway: Arc<RemoteControlGateway>,
) -> Result<()> {
    let mut broadcast_rx = gateway.subscribe_events();

    // Replay missed monotonic frames when `last_ack_seq` is supplied, otherwise push latest snapshot.
    let replayed = last_ack_seq
        .map(|ack| gateway.replay_since(ack))
        .unwrap_or_default();
    if !replayed.is_empty() {
        for frame in replayed {
            stream
                .write_all(&encode_server_ws_frame(
                    WsOpcode::Text,
                    frame.payload_json.as_bytes(),
                ))
                .await?;
        }
        stream.flush().await?;
    } else if last_ack_seq.is_none_or(|ack| ack < gateway.latest_seq() || gateway.latest_seq() == 0)
    {
        let initial_msg = serde_json::to_vec(&json!({
            "type": "snapshot",
            "seq": gateway.latest_seq(),
            "snapshot": gateway.latest_snapshot(),
        }))?;
        stream
            .write_all(&encode_server_ws_frame(WsOpcode::Text, &initial_msg))
            .await?;
        stream.flush().await?;
    }

    let mut frag_buf: Vec<u8> = Vec::new();
    let mut ping_interval = tokio::time::interval(Duration::from_secs(25));
    ping_interval.tick().await;

    loop {
        tokio::select! {
            _ = ping_interval.tick() => {
                if !gateway.is_device_active(&device_id) {
                    let _ = stream.write_all(&encode_ws_close_frame(4001, "Device revoked")).await;
                    break;
                }
                if stream.write_all(&encode_server_ws_frame(WsOpcode::Ping, b"cnx")).await.is_err() {
                    break;
                }
            }
            ev = broadcast_rx.recv() => {
                match ev {
                    Ok(super::GatewayBroadcastEvent::Snapshot(snap_json)) => {
                        if stream.write_all(&encode_server_ws_frame(WsOpcode::Text, snap_json.as_bytes())).await.is_err() {
                            break;
                        }
                    }
                    Ok(super::GatewayBroadcastEvent::DeviceRevoked(revoked_id)) => {
                        if revoked_id == device_id {
                            let _ = stream.write_all(&encode_ws_close_frame(4001, "Device revoked")).await;
                            let _ = stream.flush().await;
                            break;
                        }
                    }
                    Ok(super::GatewayBroadcastEvent::Shutdown) => {
                        let _ = stream.write_all(&encode_ws_close_frame(1001, "Gateway stopping")).await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let snap_bytes = serde_json::to_vec(&json!({
                            "type": "snapshot",
                            "seq": gateway.latest_seq(),
                            "snapshot": gateway.latest_snapshot(),
                        }))?;
                        if stream.write_all(&encode_server_ws_frame(WsOpcode::Text, &snap_bytes)).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            frame_res = read_ws_frame(&mut stream) => {
                let Some(frame) = frame_res? else {
                    break;
                };
                match frame.opcode {
                    WsOpcode::Close => {
                        let _ = stream.write_all(&encode_ws_close_frame(1000, "bye")).await;
                        break;
                    }
                    WsOpcode::Ping => {
                        let _ = stream.write_all(&encode_server_ws_frame(WsOpcode::Pong, &frame.payload)).await;
                    }
                    WsOpcode::Pong => {}
                    WsOpcode::Text | WsOpcode::Binary => {
                        frag_buf.clear();
                        frag_buf.extend_from_slice(&frame.payload);
                        if frame.fin {
                            handle_ws_text_message(&gateway, &device_id, &frag_buf);
                            frag_buf.clear();
                        }
                    }
                    WsOpcode::Continuation => {
                        anyhow::ensure!(
                            frag_buf.len() + frame.payload.len() <= MAX_WS_PAYLOAD_BYTES,
                            "Fragmented WebSocket message too large"
                        );
                        frag_buf.extend_from_slice(&frame.payload);
                        if frame.fin {
                            handle_ws_text_message(&gateway, &device_id, &frag_buf);
                            frag_buf.clear();
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn handle_ws_text_message(gateway: &RemoteControlGateway, device_id: &str, payload: &[u8]) {
    if !gateway.is_device_active(device_id) {
        return;
    }
    if let Ok(raw_val) = serde_json::from_slice::<Value>(payload) {
        let client_cmd_id = raw_val
            .get("client_cmd_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Ok(cmd) = serde_json::from_value::<RemoteInboundCommand>(raw_val) {
            let _ = gateway.enqueue_inbound_command_idempotent(
                device_id,
                client_cmd_id.as_deref(),
                cmd,
            );
        }
    }
}

pub(crate) async fn spawn_gateway_listener(
    gateway: Arc<RemoteControlGateway>,
    target_addr: SocketAddr,
) -> Result<(SocketAddr, JoinHandle<()>)> {
    let listener = TcpListener::bind(target_addr)
        .await
        .with_context(|| format!("Failed to bind Remote Control gateway on {target_addr}"))?;
    let local_addr = listener.local_addr()?;
    let conn_sem = Arc::new(tokio::sync::Semaphore::new(32));
    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, peer)) = listener.accept().await else {
                break;
            };
            let Ok(permit) = Arc::clone(&conn_sem).try_acquire_owned() else {
                drop(stream);
                continue;
            };
            let gw_conn = Arc::clone(&gateway);
            tokio::spawn(async move {
                let _permit = permit;
                let _ = serve_connection(stream, peer, gw_conn).await;
            });
        }
    });
    Ok((local_addr, handle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_accept_key_matches_official_test_vector() {
        assert_eq!(
            compute_ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[tokio::test]
    async fn encodes_and_decodes_masked_and_extended_ws_frames_and_http_requests() {
        // Test 16-bit server frame round-trip
        let big = vec![b'A'; 400];
        let raw_server = encode_server_ws_frame(WsOpcode::Text, &big);
        let mut cursor = std::io::Cursor::new(raw_server);
        let decoded = read_ws_frame(&mut cursor).await.unwrap().unwrap();
        assert!(decoded.fin);
        assert_eq!(decoded.opcode, WsOpcode::Text);
        assert_eq!(decoded.payload, big);

        // Test masked client frame decoding
        let mask = [0x37u8, 0xFA, 0x21, 0x3D];
        let msg = b"Hello";
        let mut client_frame = vec![0x81, 0x80 | (msg.len() as u8)];
        client_frame.extend_from_slice(&mask);
        for (i, &b) in msg.iter().enumerate() {
            client_frame.push(b ^ mask[i & 3]);
        }
        let mut c2 = std::io::Cursor::new(client_frame);
        let dec_client = read_ws_frame(&mut c2).await.unwrap().unwrap();
        assert_eq!(dec_client.payload, msg);

        // Test HTTP request parsing with query + JSON body
        let raw_http = b"POST /api/pair?token=abc%20123 HTTP/1.1\r\nHost: 127.0.0.1:8788\r\nContent-Length: 15\r\n\r\n{\"code\":\"1234\"}";
        let mut hcur = std::io::Cursor::new(raw_http.to_vec());
        let parsed = read_http_req(&mut hcur).await.unwrap().unwrap();
        assert_eq!(parsed.method, "POST");
        assert_eq!(parsed.path, "/api/pair");
        assert_eq!(
            parsed.query.get("token").map(String::as_str),
            Some("abc 123")
        );
        assert_eq!(parsed.body, b"{\"code\":\"1234\"}");
    }
}
