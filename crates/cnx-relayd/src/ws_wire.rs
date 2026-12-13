//! Minimal zero-dependency HTTP/1.1 + RFC 6455 WebSocket wire framing for `cnx-relayd`.

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde_json::Value;
use std::collections::HashMap;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
pub const MAX_HTTP_HEADER_BYTES: usize = 32 * 1024;
pub const MAX_ADMIN_HTTP_BODY_BYTES: usize = 256 * 1024;
pub const HARD_MAX_WS_FRAME_BYTES: usize = 16 * 1024 * 1024;
const MAX_DRAIN_OVERSIZE_BYTES: usize = 2 * 1024 * 1024;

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

#[derive(Debug)]
pub enum WsReadOutcome {
    Frame(WsFrame),
    FrameTooLarge(usize),
    Eof,
}

pub async fn read_ws_frame_bounded<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_payload_bytes: usize,
) -> Result<WsReadOutcome> {
    let mut hdr = [0u8; 2];
    match reader.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(WsReadOutcome::Eof),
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
        if raw > HARD_MAX_WS_FRAME_BYTES as u64 {
            return Ok(WsReadOutcome::FrameTooLarge(HARD_MAX_WS_FRAME_BYTES + 1));
        }
        raw as usize
    };
    if len > max_payload_bytes || len > HARD_MAX_WS_FRAME_BYTES {
        if len <= MAX_DRAIN_OVERSIZE_BYTES {
            let drain_bytes = (len + if masked { 4 } else { 0 }) as u64;
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                tokio::io::copy(&mut reader.take(drain_bytes), &mut tokio::io::sink()),
            )
            .await;
        }
        return Ok(WsReadOutcome::FrameTooLarge(len));
    }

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
    Ok(WsReadOutcome::Frame(WsFrame {
        fin,
        opcode,
        payload,
    }))
}

/// Sends an RFC 6455 Close frame, flushes and half-closes the write side (`FIN`),
/// and briefly drains the peer's Close acknowledgement so the OS never emits a TCP `RST`
/// that would clobber structured application close codes (`4002` / `4003` / `4004`).
pub async fn send_ws_close_and_shutdown<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    code: u16,
    reason: &str,
) {
    let _ = stream.write_all(&encode_ws_close_frame(code, reason)).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
    let mut discard = [0u8; 256];
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(150),
        stream.read(&mut discard),
    )
    .await;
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
        content_len <= MAX_ADMIN_HTTP_BODY_BYTES,
        "HTTP body exceeds {MAX_ADMIN_HTTP_BODY_BYTES} bytes"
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

pub fn extract_bearer_token(req: &ParsedHttpReq) -> Option<String> {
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
    req.query
        .get("token")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub async fn write_http_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Frame-Options: DENY\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn write_http_json<W: AsyncWrite + Unpin>(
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

pub async fn write_ws_upgrade_handshake<W: AsyncWrite + Unpin>(
    writer: &mut W,
    client_ws_key: &str,
) -> Result<()> {
    let accept = compute_ws_accept_key(client_ws_key);
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    writer.write_all(resp.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}
