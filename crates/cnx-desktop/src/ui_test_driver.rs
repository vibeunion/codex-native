//! Opt-in JSON-RPC 2.0 UI test automation bridge for isolated desktop E2E testing.
//!
//! Dormant by default (zero threads, zero sockets, zero attack surface in normal runs).
//! Activated only when at least one of the following environment variables is set:
//! - `CNX_UI_TEST_SOCK`: Unix domain socket path (`0o600` permissions on macOS/Linux).
//! - `CNX_UI_TEST_ADDR`: Loopback TCP `127.0.0.1:<port>` (or `[::1]:<port>`), optionally
//!   paired with `CNX_UI_TEST_TOKEN` (verified in constant time) and `CNX_UI_TEST_ADDR_FILE`.

use super::*;
use anyhow::{bail, Context as _, Result};
use base64::Engine as _;
use cnx_runtime::tools::desktop::{DesktopTool, WindowInfo};
use cnx_runtime::tools::Tool as _;
use cnx_runtime::{ImageAttachment, PolicyProfile, RemoteQrChannel, Role, ToolApprovalDecision};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const MAX_RPC_LINE_BYTES: u64 = 4 * 1024 * 1024;
const RPC_DISPATCH_TIMEOUT: Duration = Duration::from_secs(45);

use crate::headless_platform::is_headless_requested;

struct BuiltinMockOpenAi {
    api_base: String,
    requests: Arc<AtomicU64>,
}

static BUILTIN_MOCK_OPENAI: OnceLock<BuiltinMockOpenAi> = OnceLock::new();

fn mock_openai_request_count() -> u64 {
    BUILTIN_MOCK_OPENAI
        .get()
        .map_or(0, |m| m.requests.load(Ordering::Relaxed))
}

fn summarize_mock_chat_messages(messages: &[Value]) -> (String, usize, Option<String>) {
    let mut user_text = String::new();
    let mut image_count = 0usize;
    let mut latest_tool_output: Option<String> = None;

    for msg in messages.iter().rev() {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or_default();
        if role == "tool" && latest_tool_output.is_none() {
            let out = msg
                .get("content")
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string())
                })
                .unwrap_or_default();
            latest_tool_output = Some(out);
            continue;
        }
        if role == "user" {
            if let Some(s) = msg.get("content").and_then(Value::as_str) {
                user_text = s.to_string();
            } else if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                let mut parts = Vec::new();
                for item in arr {
                    let kind = item.get("type").and_then(Value::as_str).unwrap_or_default();
                    if kind == "text" {
                        if let Some(t) = item.get("text").and_then(Value::as_str) {
                            parts.push(t);
                        }
                    } else if kind == "image_url"
                        || kind == "input_image"
                        || item.get("image_url").is_some()
                    {
                        image_count += 1;
                    }
                }
                user_text = parts.join("\n");
            }
            break;
        }
    }
    (user_text, image_count, latest_tool_output)
}

fn extract_e2e_write_target(prompt: &str) -> Option<String> {
    let idx = prompt.find("e2e-write:")?;
    let rest = &prompt[idx + "e2e-write:".len()..];
    let rel: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
        .collect();
    if rel.is_empty() {
        Some("notes/e2e_approved.md".to_string())
    } else {
        Some(rel)
    }
}

fn handle_mock_openai_http<R: Read, W: Write>(
    reader_stream: R,
    mut writer: W,
    counter: &AtomicU64,
) -> Result<()> {
    let mut reader = BufReader::new(reader_stream);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line)? == 0 {
        return Ok(());
    }
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_ascii_uppercase();
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    let mut content_len = 0usize;
    let mut is_chunked = false;
    loop {
        let mut hdr = String::new();
        if reader.read_line(&mut hdr)? == 0 || hdr == "\r\n" || hdr == "\n" {
            break;
        }
        if let Some((k, v)) = hdr.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse::<usize>().unwrap_or(0);
            } else if k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
        }
    }

    let mut body_bytes = Vec::new();
    if is_chunked {
        loop {
            let mut sz_line = String::new();
            if reader.read_line(&mut sz_line)? == 0 {
                break;
            }
            let hex = sz_line.trim().split(';').next().unwrap_or("0");
            let chunk_sz = usize::from_str_radix(hex, 16).unwrap_or(0);
            if chunk_sz == 0 {
                let mut trail = String::new();
                let _ = reader.read_line(&mut trail);
                break;
            }
            let start = body_bytes.len();
            body_bytes.resize(start + chunk_sz, 0);
            reader.read_exact(&mut body_bytes[start..])?;
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf);
        }
    } else if content_len > 0 {
        body_bytes.resize(content_len.min(32 * 1024 * 1024), 0);
        reader.read_exact(&mut body_bytes)?;
    }

    let write_json = |w: &mut W, code: u16, reason: &str, val: Value| -> Result<()> {
        let raw = serde_json::to_vec(&val)?;
        write!(
            w,
            "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            raw.len()
        )?;
        w.write_all(&raw)?;
        w.flush()?;
        Ok(())
    };

    if method == "GET" && path.ends_with("/models") {
        return write_json(
            &mut writer,
            200,
            "OK",
            json!({
                "object": "list",
                "data": [{ "id": "cnx-e2e-gpt-5.4", "object": "model", "owned_by": "cnx-e2e" }],
            }),
        );
    }

    if method == "POST" && path.ends_with("/chat/completions") {
        let seq = counter.fetch_add(1, Ordering::Relaxed) + 1;
        let payload: Value = serde_json::from_slice(&body_bytes).unwrap_or_else(|_| json!({}));
        let model = payload
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("cnx-e2e-gpt-5.4");
        let stream = payload
            .get("stream")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let msgs = payload
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (user_text, image_count, latest_tool_output) = summarize_mock_chat_messages(&msgs);
        let write_target = if latest_tool_output.is_none() {
            extract_e2e_write_target(&user_text)
        } else {
            None
        };

        let cmpl_id = format!("chatcmpl_e2e_{seq}");
        if !stream {
            let reply = format!(
                "E2E-NONSTREAM-OK #{seq}: {}",
                user_text.chars().take(80).collect::<String>()
            );
            return write_json(
                &mut writer,
                200,
                "OK",
                json!({
                    "id": cmpl_id,
                    "object": "chat.completion",
                    "created": 1_760_000_000u64 + seq,
                    "model": model,
                    "choices": [{
                        "index": 0,
                        "message": { "role": "assistant", "content": reply },
                        "finish_reason": "stop",
                    }],
                }),
            );
        }

        write!(
            writer,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
        )?;
        let send_sse = |w: &mut W, v: Value| -> Result<()> {
            let s = serde_json::to_string(&v)?;
            write!(w, "data: {s}\n\n")?;
            w.flush()?;
            Ok(())
        };

        if let Some(rel_path) = write_target {
            let args_str = serde_json::to_string(&json!({
                "path": rel_path,
                "content": format!("# E2E Tool Approval Verified\n\nApproved target: `{rel_path}`\nRequest seq: {seq}\n"),
                "force": true,
            }))?;
            send_sse(
                &mut writer,
                json!({
                    "id": cmpl_id,
                    "object": "chat.completion.chunk",
                    "model": model,
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "role": "assistant",
                            "content": format!("正在准备写入 `{rel_path}`，等待审批确认..."),
                        },
                        "finish_reason": Value::Null,
                    }],
                }),
            )?;
            send_sse(
                &mut writer,
                json!({
                    "id": cmpl_id,
                    "object": "chat.completion.chunk",
                    "model": model,
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "tool_calls": [{
                                "index": 0,
                                "id": format!("call_e2e_{seq}"),
                                "type": "function",
                                "function": {
                                    "name": "write_file",
                                    "arguments": args_str,
                                },
                            }],
                        },
                        "finish_reason": Value::Null,
                    }],
                }),
            )?;
            send_sse(
                &mut writer,
                json!({
                    "id": cmpl_id,
                    "object": "chat.completion.chunk",
                    "model": model,
                    "choices": [{ "index": 0, "delta": {}, "finish_reason": "tool_calls" }],
                }),
            )?;
            write!(writer, "data: [DONE]\n\n")?;
            writer.flush()?;
            return Ok(());
        }

        let answer = if let Some(tool_out) = latest_tool_output {
            let preview: String = tool_out.chars().take(80).collect();
            format!("✅ 工具执行已完成（#{seq}）：文件已写入工作区，结果摘要：`{preview}`。")
        } else if image_count > 0 {
            let snippet: String = user_text.chars().take(60).collect();
            format!("🖼️ 多模态识图验证通过（#{seq}）：共接收 {image_count} 张加密图像附件，指令「{snippet}」。")
        } else {
            let snippet: String = user_text.chars().take(72).collect();
            format!("🚀 流式响应验证通过（#{seq}）：已处理「{snippet}」，端到端链路正常。")
        };

        if user_text.contains("e2e-perf-stream") {
            let chunks = [
                "First settled streaming architecture paragraph exceeding ninety-six bytes so the incremental Markdown prefix cache freezes closed blocks cleanly.\n\n",
                "```rust\n",
                "pub fn verify_frame_isolation(renders: u64) -> bool {\n",
                "    renders == 0\n",
                "}\n",
                "```\n\n",
                "Second settled paragraph confirming domain-epoch isolation across GPUI sub-views while the right-hand panel remains mounted.\n\n",
                "🚀 流式响应验证通过（",
                &format!("#{seq}）：增量前缀缓存与子视图零无关重绘校验完成。"),
            ];
            for (idx, piece) in chunks.iter().enumerate() {
                send_sse(
                    &mut writer,
                    json!({
                        "id": cmpl_id,
                        "object": "chat.completion.chunk",
                        "model": model,
                        "choices": [{
                            "index": 0,
                            "delta": if idx == 0 {
                                json!({ "role": "assistant", "content": piece })
                            } else {
                                json!({ "content": piece })
                            },
                            "finish_reason": Value::Null,
                        }],
                    }),
                )?;
                std::thread::sleep(Duration::from_millis(18));
            }
        } else {
            let chars: Vec<char> = answer.chars().collect();
            let split = (chars.len() / 2).max(1).min(chars.len());
            let part1: String = chars[..split].iter().collect();
            let part2: String = chars[split..].iter().collect();

            send_sse(
                &mut writer,
                json!({
                    "id": cmpl_id,
                    "object": "chat.completion.chunk",
                    "model": model,
                    "choices": [{
                        "index": 0,
                        "delta": { "role": "assistant", "content": part1 },
                        "finish_reason": Value::Null,
                    }],
                }),
            )?;
            std::thread::sleep(Duration::from_millis(25));
            if !part2.is_empty() {
                send_sse(
                    &mut writer,
                    json!({
                        "id": cmpl_id,
                        "object": "chat.completion.chunk",
                        "model": model,
                        "choices": [{
                            "index": 0,
                            "delta": { "content": part2 },
                            "finish_reason": Value::Null,
                        }],
                    }),
                )?;
            }
        }
        send_sse(
            &mut writer,
            json!({
                "id": cmpl_id,
                "object": "chat.completion.chunk",
                "model": model,
                "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }],
            }),
        )?;
        write!(writer, "data: [DONE]\n\n")?;
        writer.flush()?;
        return Ok(());
    }

    write_json(
        &mut writer,
        404,
        "Not Found",
        json!({ "error": { "message": "Mock route not found" } }),
    )
}

fn ensure_builtin_mock_openai_base() -> std::result::Result<String, (i64, String)> {
    if let Some(existing) = BUILTIN_MOCK_OPENAI.get() {
        return Ok(existing.api_base.clone());
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| (-32012, format!("Failed to bind mock OpenAI server: {e}")))?;
    let local = listener
        .local_addr()
        .map_err(|e| (-32012, format!("Failed to inspect mock OpenAI addr: {e}")))?;
    let api_base = format!("http://{local}/v1");
    let requests = Arc::new(AtomicU64::new(0));
    let req_clone = Arc::clone(&requests);

    std::thread::Builder::new()
        .name("codex-native-ui-test-mock-llm".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
                let Ok(reader_clone) = stream.try_clone() else {
                    continue;
                };
                let ctr = Arc::clone(&req_clone);
                std::thread::spawn(move || {
                    let _ = handle_mock_openai_http(reader_clone, stream, &ctr);
                });
            }
        })
        .map_err(|e| (-32012, format!("Failed to spawn mock OpenAI thread: {e}")))?;

    let _ = BUILTIN_MOCK_OPENAI.set(BuiltinMockOpenAi {
        api_base: api_base.clone(),
        requests,
    });
    Ok(BUILTIN_MOCK_OPENAI
        .get()
        .map(|m| m.api_base.clone())
        .unwrap_or(api_base))
}

#[derive(Debug, Deserialize)]
struct InboundRpcLine {
    #[allow(dead_code)]
    #[serde(default)]
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Value,
    method: String,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    auth_token: Option<String>,
}

struct DriverEnvelope {
    id: Value,
    method: String,
    params: Value,
    resp_tx: std::sync::mpsc::SyncSender<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DriverBindConfig {
    #[cfg(unix)]
    unix_sock: Option<PathBuf>,
    tcp_addr: Option<SocketAddr>,
    tcp_addr_file: Option<PathBuf>,
    auth_token: Option<String>,
}

fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn parse_bind_config_from_env() -> Result<Option<DriverBindConfig>> {
    #[cfg(unix)]
    let unix_sock = std::env::var_os("CNX_UI_TEST_SOCK")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty());

    let tcp_addr = match std::env::var("CNX_UI_TEST_ADDR") {
        Ok(raw) if !raw.trim().is_empty() => {
            let addr: SocketAddr = raw
                .trim()
                .parse()
                .with_context(|| format!("Invalid CNX_UI_TEST_ADDR '{}'", raw.trim()))?;
            if !addr.ip().is_loopback() {
                bail!(
                    "CNX_UI_TEST_ADDR must bind a loopback IP (127.0.0.1 or ::1), got {}",
                    addr
                );
            }
            Some(addr)
        }
        _ => None,
    };

    #[cfg(unix)]
    let has_any = unix_sock.is_some() || tcp_addr.is_some();
    #[cfg(not(unix))]
    let has_any = tcp_addr.is_some();

    if !has_any {
        return Ok(None);
    }

    let tcp_addr_file = std::env::var_os("CNX_UI_TEST_ADDR_FILE")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty());
    let auth_token = std::env::var("CNX_UI_TEST_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Ok(Some(DriverBindConfig {
        #[cfg(unix)]
        unix_sock,
        tcp_addr,
        tcp_addr_file,
        auth_token,
    }))
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        },
    })
}

fn verify_request_token(req: &InboundRpcLine, expected: Option<&str>) -> bool {
    let Some(expected_tok) = expected.filter(|s| !s.is_empty()) else {
        return true;
    };
    let provided = req.auth_token.as_deref().or_else(|| {
        req.params
            .get("_auth_token")
            .and_then(Value::as_str)
            .or_else(|| req.params.get("auth_token").and_then(Value::as_str))
    });
    match provided {
        Some(tok) => constant_time_str_eq(tok.trim(), expected_tok),
        None => false,
    }
}

fn serve_client_stream<R: Read, W: Write>(
    mut writer: W,
    reader_stream: R,
    tx: &tokio::sync::mpsc::Sender<DriverEnvelope>,
    expected_token: Option<&str>,
) {
    let mut reader = BufReader::new(reader_stream);
    loop {
        let mut line = String::new();
        let read_res = (&mut reader)
            .take(MAX_RPC_LINE_BYTES + 1)
            .read_line(&mut line);
        let Ok(n) = read_res else {
            break;
        };
        if n == 0 {
            break;
        }
        if (line.len() as u64) > MAX_RPC_LINE_BYTES {
            let err = jsonrpc_err(Value::Null, -32600, "JSON-RPC line exceeds 4 MiB limit");
            if let Ok(mut out) = serde_json::to_string(&err) {
                out.push('\n');
                let _ = writer.write_all(out.as_bytes());
                let _ = writer.flush();
            }
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: InboundRpcLine = match serde_json::from_str(trimmed) {
            Ok(req) => req,
            Err(err) => {
                let resp = jsonrpc_err(Value::Null, -32700, format!("Parse error: {err}"));
                if let Ok(mut out) = serde_json::to_string(&resp) {
                    out.push('\n');
                    let _ = writer.write_all(out.as_bytes());
                    let _ = writer.flush();
                }
                continue;
            }
        };
        if !verify_request_token(&parsed, expected_token) {
            let resp = jsonrpc_err(parsed.id, -32001, "Unauthorized: invalid CNX_UI_TEST_TOKEN");
            if let Ok(mut out) = serde_json::to_string(&resp) {
                out.push('\n');
                let _ = writer.write_all(out.as_bytes());
                let _ = writer.flush();
            }
            continue;
        }

        let id_for_timeout = parsed.id.clone();
        let (resp_tx, resp_rx) = std::sync::mpsc::sync_channel::<Value>(1);
        let env = DriverEnvelope {
            id: parsed.id,
            method: parsed.method,
            params: parsed.params,
            resp_tx,
        };
        if tx.blocking_send(env).is_err() {
            let resp = jsonrpc_err(id_for_timeout, -32002, "Desktop UI loop has closed");
            if let Ok(mut out) = serde_json::to_string(&resp) {
                out.push('\n');
                let _ = writer.write_all(out.as_bytes());
                let _ = writer.flush();
            }
            break;
        }
        let resp = match resp_rx.recv_timeout(RPC_DISPATCH_TIMEOUT) {
            Ok(val) => val,
            Err(_) => jsonrpc_err(id_for_timeout, -32003, "UI RPC timed out after 45s"),
        };
        let Ok(mut encoded) = serde_json::to_string(&resp) else {
            break;
        };
        encoded.push('\n');
        if writer.write_all(encoded.as_bytes()).is_err() || writer.flush().is_err() {
            break;
        }
    }
}

pub(crate) fn maybe_start(
    window_handle: AnyWindowHandle,
    shell: Entity<projects::DesktopShell>,
    cx: &mut App,
) {
    let cfg = match parse_bind_config_from_env() {
        Ok(Some(c)) => c,
        Ok(None) => return,
        Err(err) => {
            tracing::error!("Failed to initialize CNX UI test driver: {err:#}");
            return;
        }
    };

    let (tx, mut rx) = tokio::sync::mpsc::channel::<DriverEnvelope>(64);

    #[cfg(unix)]
    if let Some(sock_path) = cfg.unix_sock.clone() {
        let tx_uds = tx.clone();
        let tok_uds = cfg.auth_token.clone();
        std::thread::Builder::new()
            .name("codex-native-ui-test-uds".into())
            .spawn(move || {
                use std::os::unix::fs::PermissionsExt;
                use std::os::unix::net::UnixListener;

                if let Some(parent) = sock_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::remove_file(&sock_path);
                let listener = match UnixListener::bind(&sock_path) {
                    Ok(l) => l,
                    Err(err) => {
                        tracing::error!(
                            "CNX_UI_TEST_SOCK bind failed on {}: {err}",
                            sock_path.display()
                        );
                        return;
                    }
                };
                let _ =
                    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
                tracing::info!("CNX UI test driver listening on {}", sock_path.display());

                for stream in listener.incoming().flatten() {
                    let Ok(reader_clone) = stream.try_clone() else {
                        continue;
                    };
                    let tx_conn = tx_uds.clone();
                    let tok_conn = tok_uds.clone();
                    std::thread::spawn(move || {
                        serve_client_stream(stream, reader_clone, &tx_conn, tok_conn.as_deref());
                    });
                }
            })
            .ok();
    }

    if let Some(addr) = cfg.tcp_addr {
        let tx_tcp = tx;
        let tok_tcp = cfg.auth_token;
        let addr_file = cfg.tcp_addr_file;
        std::thread::Builder::new()
            .name("codex-native-ui-test-tcp".into())
            .spawn(move || {
                let listener = match TcpListener::bind(addr) {
                    Ok(l) => l,
                    Err(err) => {
                        tracing::error!("CNX_UI_TEST_ADDR bind failed on {addr}: {err}");
                        return;
                    }
                };
                if let Ok(local) = listener.local_addr() {
                    tracing::info!("CNX UI test driver listening on tcp://{local}");
                    if let Some(path) = addr_file {
                        if let Some(parent) = path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        let _ = std::fs::write(&path, local.to_string());
                    }
                }
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_nodelay(true);
                    let Ok(reader_clone) = stream.try_clone() else {
                        continue;
                    };
                    let tx_conn = tx_tcp.clone();
                    let tok_conn = tok_tcp.clone();
                    std::thread::spawn(move || {
                        serve_client_stream(stream, reader_clone, &tx_conn, tok_conn.as_deref());
                    });
                }
            })
            .ok();
    }

    cx.spawn(async move |cx| {
        while let Some(env) = rx.recv().await {
            if env.method == "ui/screenshot" {
                let prep = cx.update_window(window_handle, |_, window, cx| {
                    window.refresh();
                    let app_entity = shell.read(cx).current_app();
                    let app = app_entity.read(cx);
                    (app.active_workspace_dir(), app.identity.brand_name.clone())
                });
                let (ws_dir, brand_name) = match prep {
                    Ok(pair) => pair,
                    Err(err) => {
                        let _ = env.resp_tx.send(jsonrpc_err(
                            env.id,
                            -32004,
                            format!("Window unavailable for screenshot: {err}"),
                        ));
                        continue;
                    }
                };
                let settle_ms = env
                    .params
                    .get("settle_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(180)
                    .min(3000);
                if settle_ms > 0 {
                    cx.background_executor()
                        .timer(Duration::from_millis(settle_ms))
                        .await;
                }
                let params = env.params;
                let shot_res = shared_desktop_runtime()
                    .spawn(async move { capture_test_window_png(ws_dir, brand_name, params).await })
                    .await;
                let payload = match shot_res {
                    Ok(Ok(val)) => jsonrpc_ok(env.id, val),
                    Ok(Err(err)) => jsonrpc_err(env.id, -32010, format!("{err:#}")),
                    Err(err) => jsonrpc_err(env.id, -32011, format!("Screenshot task join: {err}")),
                };
                let _ = env.resp_tx.send(payload);
                continue;
            }

            if env.method == "ui/quit" {
                let _ = cx.update_window(window_handle, |_, _, cx| {
                    let app_entity = shell.read(cx).current_app();
                    app_entity.update(cx, |app, _| {
                        app.native_ui.remote_gateway.stop();
                        app.persist_active_session_sync();
                    });
                });
                let _ = env
                    .resp_tx
                    .send(jsonrpc_ok(env.id, json!({ "ok": true, "quitting": true })));
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if is_headless_requested() {
                    crate::diagnostics::finalize_process_clean_shutdown();
                    std::process::exit(0);
                }
                cx.update(|cx| cx.quit());
                break;
            }

            let id = env.id;
            let method = env.method;
            let params = env.params;
            let update_res = cx.update_window(window_handle, |_, window, cx| {
                let app_entity = shell.read(cx).current_app();
                let res = app_entity.update(cx, |app, cx| {
                    dispatch_foreground_rpc(app, &method, &params, window, cx)
                });
                window.refresh();
                res
            });
            let reply = match update_res {
                Ok(Ok(val)) => jsonrpc_ok(id, val),
                Ok(Err((code, msg))) => jsonrpc_err(id, code, msg),
                Err(err) => jsonrpc_err(id, -32004, format!("Window update failed: {err}")),
            };
            let _ = env.resp_tx.send(reply);
        }
    })
    .detach();
}

async fn capture_test_window_png(
    ws_dir: PathBuf,
    brand_name: String,
    params: Value,
) -> Result<Value> {
    let out_path = params
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .context("ui/screenshot requires non-empty string 'path'")?;
    let max_edge = params
        .get("max_edge")
        .and_then(Value::as_u64)
        .unwrap_or(1600);
    let explicit_app = params
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let tool = DesktopTool::new(&ws_dir);
    let self_pid = std::process::id();

    // Locate this exact test instance's window by PID first so we never capture an unrelated window.
    let mut matched_win: Option<WindowInfo> = None;
    if let Ok(list_out) = tool.execute_rich(json!({ "action": "list_windows" })).await {
        if let Ok(windows) = serde_json::from_str::<Vec<WindowInfo>>(&list_out.text) {
            matched_win = windows
                .into_iter()
                .filter(|w| w.pid == self_pid && w.width > 64 && w.height > 64)
                .max_by_key(|w| (w.width as i64) * (w.height as i64));
        }
    }

    let app_query = explicit_app
        .or_else(|| {
            matched_win.as_ref().and_then(|w| {
                if !w.app.trim().is_empty() {
                    Some(w.app.clone())
                } else if !w.title.trim().is_empty() {
                    Some(w.title.clone())
                } else {
                    None
                }
            })
        })
        .unwrap_or(brand_name);

    let mut capture_mode = "window";
    let mut shot_out = tool
        .execute_rich(json!({
            "action": "screenshot",
            "app": app_query,
            "format": "png",
            "max_edge": max_edge,
        }))
        .await;

    if shot_out.is_err() {
        if let Some(ref w) = matched_win {
            capture_mode = "window_region";
            shot_out = tool
                .execute_rich(json!({
                    "action": "screenshot",
                    "region": {
                        "x": w.x,
                        "y": w.y,
                        "width": w.width.max(1),
                        "height": w.height.max(1),
                    },
                    "format": "png",
                    "max_edge": max_edge,
                }))
                .await;
        }
    }

    let (raw_bytes, width, height, mime_type) = match shot_out {
        Ok(output) => {
            let first_img = output
                .images
                .first()
                .context("Desktop screenshot returned no image attachment")?;
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(&first_img.data_base64)
                .context("Failed to decode base64 PNG screenshot")?;
            (
                decoded,
                first_img.width,
                first_img.height,
                first_img.mime_type.clone(),
            )
        }
        Err(_) if is_headless_requested() => {
            capture_mode = "headless_offscreen";
            let (w, h) = (320u32, 180u32);
            (
                encode_headless_placeholder_png(w, h),
                Some(w),
                Some(h),
                "image/png".to_string(),
            )
        }
        Err(err) => return Err(err).context("Desktop window screenshot capture failed"),
    };

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory {}", parent.display()))?;
    }
    std::fs::write(&out_path, &raw_bytes)
        .with_context(|| format!("Failed to write screenshot {}", out_path.display()))?;

    Ok(json!({
        "ok": true,
        "path": out_path.display().to_string(),
        "capture_mode": capture_mode,
        "matched_pid": matched_win.as_ref().map(|w| w.pid),
        "width": width,
        "height": height,
        "byte_len": raw_bytes.len(),
        "mime_type": mime_type,
    }))
}

fn encode_headless_placeholder_png(width: u32, height: u32) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if (crc & 1) != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let sum = crc32(&out[start..]);
        out.extend_from_slice(&sum.to_be_bytes());
    }

    let mut raw = Vec::with_capacity(((width * 4 + 1) * height) as usize);
    for y in 0..height {
        raw.push(0);
        for x in 0..width {
            let border = x < 3 || y < 3 || x + 3 >= width || y + 3 >= height;
            let header = y < 28;
            let (r, g, b) = if border {
                (56u8, 189u8, 248u8)
            } else if header {
                (24u8, 30u8, 46u8)
            } else {
                (15u8, 19u8, 30u8)
            };
            raw.extend_from_slice(&[r, g, b, 255]);
        }
    }

    let mut z = Vec::with_capacity(raw.len() + 64);
    z.extend_from_slice(&[0x78, 0x01]);
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in &raw {
        s1 = (s1 + u32::from(b)) % 65_521;
        s2 = (s2 + s1) % 65_521;
    }
    let chunks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (idx, chunk) in chunks.iter().enumerate() {
        let last = u8::from(idx + 1 == chunks.len());
        let len = chunk.len() as u16;
        z.push(last);
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    let mut png = Vec::with_capacity(z.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &z);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

fn parse_policy_profile_slug(raw: &str) -> Option<PolicyProfile> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "codex_strict" | "strict" | "codex" => Some(PolicyProfile::CodexStrict),
        "pi_balanced" | "balanced" => Some(PolicyProfile::PiBalanced),
        "pi_unrestricted" | "unrestricted" | "yolo" => Some(PolicyProfile::PiUnrestricted),
        _ => None,
    }
}

fn parse_right_panel_tab_slug(raw: &str) -> Option<RightPanelTab> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "diff" | "review" => Some(RightPanelTab::Diff),
        "files" => Some(RightPanelTab::Files),
        "search" => Some(RightPanelTab::Search),
        "preview" => Some(RightPanelTab::Preview),
        "github" => Some(RightPanelTab::GitHub),
        "worktrees" => Some(RightPanelTab::Worktrees),
        "checkpoints" => Some(RightPanelTab::Checkpoints),
        "problems" => Some(RightPanelTab::Problems),
        "logs" | "diag" | "diagnostics" => Some(RightPanelTab::Logs),
        _ => None,
    }
}

fn parse_qr_channel_slug(raw: &str) -> Option<RemoteQrChannel> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "lan" | "wifi" => Some(RemoteQrChannel::Lan),
        "tailscale" | "mesh" => Some(RemoteQrChannel::Tailscale),
        "relay_pro" | "relay" | "pro" => Some(RemoteQrChannel::RelayPro),
        "custom" | "domain" => Some(RemoteQrChannel::Custom),
        _ => None,
    }
}

fn parse_schedule_kind_slug(raw: &str) -> Option<desktop_state::AutomationScheduleKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "interval" => Some(desktop_state::AutomationScheduleKind::Interval),
        "daily" => Some(desktop_state::AutomationScheduleKind::Daily),
        "weekly" => Some(desktop_state::AutomationScheduleKind::Weekly),
        "cron" => Some(desktop_state::AutomationScheduleKind::Cron),
        _ => None,
    }
}

fn parse_approval_decision_slug(raw: &str, reason: Option<String>) -> Option<ToolApprovalDecision> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "allow_once" | "once" | "approve" => Some(ToolApprovalDecision::AllowOnce),
        "allow_for_session" | "session" => Some(ToolApprovalDecision::AllowForSession),
        "allow_all_for_session" | "all" => Some(ToolApprovalDecision::AllowAllForSession),
        "deny" | "reject" => Some(ToolApprovalDecision::Deny { reason }),
        _ => None,
    }
}

fn parse_annotation_kind_slug(
    raw: &str,
) -> Option<crate::inline_annotations::AnnotationTargetKind> {
    use crate::inline_annotations::AnnotationTargetKind;
    match raw.trim().to_ascii_lowercase().as_str() {
        "paragraph" | "para" | "p" => Some(AnnotationTargetKind::Paragraph),
        "reasoning" | "reasoning_step" | "thought" => Some(AnnotationTargetKind::ReasoningStep),
        "code" | "code_block" | "codeblock" => Some(AnnotationTargetKind::CodeBlock),
        _ => None,
    }
}

fn parse_share_access_mode_slug(raw: &str) -> Option<cnx_app::github::ShareAccessMode> {
    use cnx_app::github::ShareAccessMode;
    match raw.trim().to_ascii_lowercase().as_str() {
        "view_only" | "viewonly" | "readonly" | "read_only" => Some(ShareAccessMode::ViewOnly),
        "fork_and_continue" | "fork" | "continue" => Some(ShareAccessMode::ForkAndContinue),
        _ => None,
    }
}

fn extract_share_json_path_from_notice(notice: &str) -> Option<PathBuf> {
    let tail = notice
        .rsplit_once("）：")
        .map(|(_, p)| p)
        .or_else(|| notice.rsplit_once("): ").map(|(_, p)| p))?
        .trim();
    if tail.ends_with(".json") {
        Some(PathBuf::from(tail))
    } else {
        None
    }
}

fn role_label(role: &Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn build_ui_snapshot(app: &PiDesktopApp, cx: &App) -> Value {
    let active_messages: Vec<Value> = app
        .session
        .messages
        .iter()
        .map(|m| {
            let tool_calls: Vec<String> = m
                .tool_calls
                .as_ref()
                .map(|calls| calls.iter().map(|c| c.name.clone()).collect())
                .unwrap_or_default();
            let tool_result = m.tool_result.as_ref().map(|tr| {
                json!({
                    "name": tr.name,
                    "is_error": tr.is_error,
                    "output_preview": tr.output.chars().take(400).collect::<String>(),
                })
            });
            let image_count = m.images.as_ref().map_or(0, Vec::len)
                + m.tool_result.as_ref().map_or(0, |tr| tr.images.len());
            json!({
                "id": m.id,
                "role": role_label(&m.role),
                "content": m.content,
                "reasoning": m.reasoning,
                "image_count": image_count,
                "tool_calls": tool_calls,
                "tool_result": tool_result,
            })
        })
        .collect();

    let conversations: Vec<Value> = app
        .conversations
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "title": c.title,
                "is_active": c.is_active,
                "running": app.is_session_executing(&c.id),
                "needs_approval": app.session_needs_approval(&c.id),
            })
        })
        .collect();

    let mut pending_approvals = Vec::new();
    for (sid, run) in &app.active_runs {
        if let Some(ap) = run.pending_approval.as_ref() {
            pending_approvals.push(json!({
                "session_id": sid,
                "tool_name": ap.call.name,
                "arguments": ap.call.arguments,
                "reason": ap.reason,
                "approval_key": ap.approval_key,
            }));
        }
    }

    let tabular = app.dev_tools.file_preview_tabular.as_ref().map(|t| {
        json!({
            "format": t.format,
            "headers": t.headers,
            "row_count": t.rows.len(),
            "total_rows": t.total_rows,
            "truncated": t.truncated,
            "first_row": t.rows.first(),
            "sheets": t.sheets,
            "active_sheet": t.active_sheet,
        })
    });

    let automations: Vec<Value> = app
        .auto_state
        .automations
        .iter()
        .map(|a| {
            json!({
                "id": a.id,
                "name": a.name,
                "prompt": a.prompt,
                "minutes": a.minutes,
                "schedule_kind": format!("{:?}", a.schedule_kind),
                "cron_expr": a.cron_expr,
                "enabled": a.enabled,
                "use_worktree": a.use_worktree,
            })
        })
        .collect();

    let doctor = app.aux_ui.last_doctor_report.as_ref().map(|r| {
        json!({
            "ok_count": r.ok_count,
            "warn_count": r.warn_count,
            "error_count": r.error_count,
            "checks_count": r.items.len(),
            "checks": r.items.iter().map(|c| json!({
                "id": c.id,
                "label": c.label,
                "status": format!("{:?}", c.status),
                "detail": c.detail,
            })).collect::<Vec<_>>(),
        })
    });

    let cfg = &app.preferences.remote_control;
    let urls = cfg.reachable_urls();
    let relay_snap = app.native_ui.remote_gateway.relay_status();
    let qr = app
        .native_ui
        .remote_gateway
        .active_pairing_qr_for_channel(cfg.qr_channel, cfg, &urls);
    let paired = app.native_ui.remote_gateway.paired_devices();

    let active_session_json = json!({
        "id": app.session.id,
        "title": app.session.title,
        "engine": format!("{:?}", app.session.engine),
        "sandbox_mode_override": app.session.sandbox_mode_override,
        "policy_profile_override": app.session.policy_profile_override,
        "package_scope": app.session.package_scope,
        "message_count": app.session.messages.len(),
        "messages": active_messages,
    });
    let file_preview_json = json!({
        "selected_file": app.ws_ops.selected_preview_file,
        "content_len": app.ws_ops.preview_file_content.len(),
        "content_preview": app.ws_ops.preview_file_content.chars().take(600).collect::<String>(),
        "save_notice": app.ws_ops.preview_save_notice,
        "review_notice": app.review_ui.review_action_notice,
        "tabular": tabular,
    });
    let review_mode = match app.review.mode {
        review::ReviewMode::Staged => "staged",
        review::ReviewMode::Branch => "branch",
        review::ReviewMode::Untracked => "untracked",
        _ => "working",
    };
    let review_json = json!({
        "active_branch": app.review.active_branch,
        "mode": review_mode,
        "files": app.review.files,
        "conflicts": app.review.conflicts,
    });
    let active_pin_code = qr
        .as_ref()
        .map(|(_, ch, _)| ch.pin_code.clone())
        .or_else(|| {
            app.native_ui
                .remote_gateway
                .active_pairing_challenge()
                .map(|c| c.pin_code)
        });
    let voice_ready =
        crate::voice_input::is_offline_transcription_ready(&app.effective_voice_config());
    let mut remote_map = serde_json::Map::new();
    remote_map.insert("enabled".into(), json!(cfg.enabled));
    remote_map.insert("bind_port".into(), json!(cfg.bind_port));
    remote_map.insert(
        "allow_lan_or_tailscale".into(),
        json!(cfg.allow_lan_or_tailscale),
    );
    remote_map.insert("qr_channel".into(), json!(format!("{:?}", cfg.qr_channel)));
    remote_map.insert("advertise_host".into(), json!(cfg.advertise_host));
    remote_map.insert("relay_enabled".into(), json!(cfg.relay_enabled));
    remote_map.insert("relay_endpoint".into(), json!(cfg.relay_endpoint));
    remote_map.insert("relay_upgrade_url".into(), json!(cfg.relay_upgrade_url));
    remote_map.insert(
        "keep_awake_enabled".into(),
        json!(app.preferences.keep_awake_enabled),
    );
    remote_map.insert(
        "keep_awake_active".into(),
        json!(app.native_ui.keep_awake.is_active()),
    );
    remote_map.insert(
        "gateway_listening_addr".into(),
        json!(app
            .native_ui
            .remote_gateway
            .listening_addr()
            .map(|a| a.to_string())),
    );
    remote_map.insert("loopback_url".into(), json!(urls.loopback_url));
    remote_map.insert("lan_url".into(), json!(urls.lan_url));
    remote_map.insert("tailscale_url".into(), json!(urls.tailscale_url));
    remote_map.insert("custom_url".into(), json!(urls.custom_url));
    remote_map.insert("lan_ipv4s".into(), json!(urls.probe.lan_ipv4s));
    remote_map.insert("tailscale_ipv4s".into(), json!(urls.probe.tailscale_ipv4s));
    remote_map.insert(
        "tailscale_magic_dns".into(),
        json!(urls.probe.tailscale_magic_dns),
    );
    remote_map.insert(
        "active_pairing_url".into(),
        json!(qr.as_ref().map(|(u, _, _)| u.clone())),
    );
    remote_map.insert("active_pin_code".into(), json!(active_pin_code));
    remote_map.insert(
        "qr_matrix_size".into(),
        json!(qr.as_ref().map(|(_, _, m)| m.size)),
    );
    remote_map.insert(
        "relay_state".into(),
        json!(format!("{:?}", relay_snap.state)),
    );
    remote_map.insert(
        "relay_state_label_zh".into(),
        json!(relay_snap.state.label_zh()),
    );
    remote_map.insert(
        "relay_needs_billing".into(),
        json!(relay_snap.state.needs_billing_action()),
    );
    remote_map.insert(
        "relay_e2ee_fingerprint".into(),
        json!(relay_snap.e2ee_fingerprint),
    );
    remote_map.insert("relay_last_error".into(), json!(relay_snap.last_error));
    remote_map.insert("relay_quota".into(), json!(relay_snap.quota));
    remote_map.insert("paired_devices".into(), json!(paired));
    remote_map.insert("notice".into(), json!(app.sync_remote.remote_ctrl_notice));
    remote_map.insert("voice_transcribe_ready".into(), json!(voice_ready));

    let channels_json: Vec<Value> = app
        .provider_ui
        .provider_registry
        .channels
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.name,
                "base_url": c.base_url,
                "wire_api": format!("{:?}", c.wire_api),
                "enabled": c.enabled,
            })
        })
        .collect();
    let registry_models_json: Vec<Value> = app
        .provider_ui
        .provider_registry
        .models
        .iter()
        .map(|m| {
            json!({
                "key": m.key,
                "model_id": m.model_id,
                "display_name": m.display_name,
                "enabled": m.enabled,
                "origin": format!("{:?}", m.origin),
                "supports_vision": m.supports_vision,
                "detected_vision": m.detected_vision,
            })
        })
        .collect();

    let composer_draft = app.input_state.read(cx).value().to_string();
    let settings_search_query = app
        .settings_ui
        .settings_search_input
        .read(cx)
        .value()
        .to_string();
    let has_non_system_messages = app.session.messages.iter().any(|m| m.role != Role::System);
    let onboarding_json = json!({
        "completed": app.preferences.onboarding_completed,
        "wizard_visible": !app.preferences.onboarding_completed
            && !app.settings_ui.show_settings
            && app.sidebar.selected_nav == "chat"
            && !has_non_system_messages,
        "settings_expert_mode": app.preferences.settings_expert_mode,
        "settings_search_query": settings_search_query,
        "settings_search_hits_count": app.active_settings_search_hit_count(cx),
        "visible_settings_sections": app.visible_settings_nav_section_keys(cx),
    });

    let ann_queue = app.draft_state.inline_annotations.get(&app.session.id);
    let ann_items_json: Vec<Value> = ann_queue
        .map(|q| {
            q.items()
                .iter()
                .map(|it| {
                    json!({
                        "number": it.number,
                        "badge": crate::inline_annotations::circled_annotation_badge(it.number),
                        "kind": it.kind.label(false),
                        "anchor_key": it.anchor_key,
                        "target_title": it.target_title,
                        "excerpt": it.excerpt,
                        "comment": it.comment,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let inline_annotations_json = json!({
        "count": ann_items_json.len(),
        "active_editor_open": app.draft_state.active_annotation_target.is_some(),
        "items": ann_items_json,
        "prompt_appendix_preview": ann_queue
            .and_then(|q| q.format_prompt_appendix(app.language == Language::Chinese)),
    });

    let mut selected_turns: Vec<usize> = app
        .overlay_ui
        .share_selected_turns
        .iter()
        .copied()
        .collect();
    selected_turns.sort_unstable();
    let share_bundle_json = json!({
        "selected_turns": selected_turns,
        "last_notice": app.overlay_ui.share_last_notice,
    });
    let active_ws = app.active_workspace_dir();

    json!({
        "pid": std::process::id(),
        "workspace_dir": active_ws.display().to_string(),
        "is_scratchpad_workspace": cnx_runtime::scratchpad::is_scratchpad_workspace(&active_ws),
        "workspace_has_git": active_ws.join(".git").exists(),
        "composer_draft": composer_draft,
        "language": if app.language == Language::Chinese { "zh" } else { "en" },
        "selected_nav": app.sidebar.selected_nav,
        "show_settings": app.settings_ui.show_settings,
        "settings_section": app.settings_ui.settings_section.key(),
        "settings_error": app.settings_ui.settings_error,
        "right_panel_visible": app.review_ui.review_visible,
        "right_panel_tab": format!("{:?}", app.overlay_ui.right_panel_tab).to_ascii_lowercase(),
        "terminal_visible": app.terminal_ui.terminal_visible,
        "policy_profile": format!("{:?}", app.effective_policy_profile_for_session(&app.session.id)),
        "api_base": app.api_base,
        "model": app.effective_model_id(),
        "is_executing": app.is_executing,
        "any_executing": app.any_session_executing(),
        "status_message": app.status_message,
        "performance_hud_enabled": app.preferences.performance_hud_enabled,
        "run_error": app.run_error,
        "onboarding": onboarding_json,
        "inline_annotations": inline_annotations_json,
        "share_bundle": share_bundle_json,
        "provider_registry": {
            "active_model_key": app.provider_ui.provider_registry.active_model_key,
            "channel_fetching_id": app.provider_ui.channel_fetching_id,
            "channels": channels_json,
            "models": registry_models_json,
        },
        "active_session": active_session_json,
        "conversations_count": app.conversations.len(),
        "conversations": conversations,
        "pending_approvals": pending_approvals,
        "file_preview": file_preview_json,
        "review": review_json,
        "automations": automations,
        "doctor": doctor,
        "mock_provider_requests": mock_openai_request_count(),
        "remote_control": Value::Object(remote_map),
    })
}

fn dispatch_foreground_rpc(
    app: &mut PiDesktopApp,
    method: &str,
    params: &Value,
    window: &mut Window,
    cx: &mut Context<PiDesktopApp>,
) -> std::result::Result<Value, (i64, String)> {
    match method {
        "ui/ping" => Ok(json!({
            "ok": true,
            "pid": std::process::id(),
            "version": env!("CARGO_PKG_VERSION"),
            "brand": app.identity.brand_name,
        })),
        "ui/snapshot" => Ok(build_ui_snapshot(app, cx)),
        "ui/perf_snapshot" | "perf.snapshot" => Ok(app
            .caches
            .frame_telemetry
            .borrow()
            .snapshot()
            .to_json_value()),
        "ui/perf_reset" | "perf.reset" => {
            app.caches.frame_telemetry.borrow_mut().reset();
            Ok(json!({ "ok": true }))
        }
        "ui/configure_provider" => {
            if let Some(lang) = params.get("language").and_then(Value::as_str) {
                let target_lang = if lang.trim().eq_ignore_ascii_case("en") {
                    Language::English
                } else {
                    Language::Chinese
                };
                app.change_language(target_lang, window, cx);
            }
            let use_channel_form = params
                .get("use_channel_form")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if params
                .get("clear_registry")
                .and_then(Value::as_bool)
                .unwrap_or(!use_channel_form)
            {
                app.provider_ui.provider_registry.active_model_key = None;
                app.provider_ui.provider_registry.models.clear();
                app.provider_ui.provider_registry.accounts.clear();
                app.provider_ui.provider_registry.channels.clear();
                app.project_overrides.model = None;
                app.save_provider_registry();
            }
            let use_mock = params
                .get("use_builtin_mock")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            if use_channel_form {
                let ch_name = params
                    .get("channel_name")
                    .and_then(Value::as_str)
                    .unwrap_or("Custom Gateway")
                    .trim()
                    .to_string();
                let raw_base = params
                    .get("api_base")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let raw_key = params
                    .get("api_key")
                    .or_else(|| params.get("api_secret"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let raw_models = params
                    .get("channel_models")
                    .and_then(Value::as_str)
                    .or_else(|| params.get("model").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string();

                app.create_provider_from_preset(None, window, cx);
                app.provider_ui
                    .channel_name_input
                    .update(cx, |i, cx| i.set_value(ch_name, window, cx));
                app.provider_ui
                    .channel_base_input
                    .update(cx, |i, cx| i.set_value(raw_base, window, cx));
                if !raw_key.trim().is_empty() {
                    app.provider_ui
                        .channel_key_input
                        .update(cx, |i, cx| i.set_value(raw_key, window, cx));
                }
                app.commit_selected_channel_inline(window, cx);
                if !raw_models.trim().is_empty() {
                    for mid in raw_models
                        .split([',', '\n', '，'])
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        app.provider_ui
                            .custom_model_input
                            .update(cx, |i, cx| i.set_value(mid.to_string(), window, cx));
                        app.add_custom_managed_model(window, cx);
                    }
                }
                app.session.model = None;
            } else {
                let resolved_base = if use_mock {
                    if app.api_key.trim().is_empty() {
                        app.api_key = "local-e2e".into();
                    }
                    Some(ensure_builtin_mock_openai_base()?)
                } else {
                    params
                        .get("api_base")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                };
                if let Some(clean) = resolved_base {
                    app.api_base = clean.clone();
                    app.preferences.api_base = Some(clean.clone());
                    app.settings_ui
                        .settings_base_input
                        .update(cx, |i, cx| i.set_value(clean, window, cx));
                }
                if let Some(key) = params
                    .get("api_key")
                    .or_else(|| params.get("api_secret"))
                    .and_then(Value::as_str)
                {
                    let clean = key.trim().to_string();
                    app.api_key = clean.clone();
                    app.settings_ui
                        .settings_key_input
                        .update(cx, |i, cx| i.set_value(clean, window, cx));
                }
                if let Some(model) = params.get("model").and_then(Value::as_str) {
                    let clean = model.trim().to_string();
                    app.model_identifier = clean.clone();
                    app.preferences.model = clean.clone();
                    app.session.model = Some(clean.clone());
                    app.settings_ui
                        .settings_model_input
                        .update(cx, |i, cx| i.set_value(clean, window, cx));
                }
            }

            if let Some(select_id) = params
                .get("select_model_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Some(key) = app
                    .provider_ui
                    .provider_registry
                    .models
                    .iter()
                    .find(|m| m.enabled && (m.model_id == select_id || m.key == select_id))
                    .map(|m| m.key.clone())
                {
                    app.select_managed_model(&key, window, cx);
                    app.session.model = None;
                }
            }

            if params
                .get("fetch_channel_models")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                let target_ch = params
                    .get("channel_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        app.provider_ui
                            .provider_registry
                            .channels
                            .last()
                            .map(|c| c.id.clone())
                    });
                if let Some(cid) = target_ch {
                    app.fetch_channel_models(cid, false, window, cx);
                }
            }

            app.native_ui.show_onboard_banner = false;

            let mut next_agent = (*app.agent).clone();
            next_agent.model_config = ModelConfig {
                provider: "openai-compatible".into(),
                model: app.effective_model_id(),
                api_base: Some(app.api_base.clone()),
                api_key: (!app.api_key.trim().is_empty()).then(|| app.api_key.clone()),
                temperature: 0.2,
                max_tokens: Some(8192),
            };
            app.agent = Arc::new(next_agent);

            if let Some(raw_prof) = params.get("policy_profile").and_then(Value::as_str) {
                let prof = parse_policy_profile_slug(raw_prof).ok_or_else(|| {
                    (
                        -32602,
                        format!("Invalid policy_profile '{raw_prof}' (expected codex_strict|pi_balanced|pi_unrestricted)"),
                    )
                })?;
                app.project_overrides.policy_profile = None;
                app.set_policy_profile(prof, cx);
            }
            if params
                .get("trust_workspace")
                .and_then(Value::as_bool)
                .unwrap_or(true)
            {
                app.trust_active_workspace(cx);
            }

            let mut touched_voice = false;
            if let Some(v_cli) = params.get("voice_cli_path").and_then(Value::as_str) {
                let val = v_cli.trim().to_string();
                app.aux_ui
                    .voice_cli_input
                    .update(cx, |i, cx| i.set_value(val, window, cx));
                touched_voice = true;
            }
            if let Some(v_mod) = params.get("voice_model_path").and_then(Value::as_str) {
                let val = v_mod.trim().to_string();
                app.aux_ui
                    .voice_model_input
                    .update(cx, |i, cx| i.set_value(val, window, cx));
                touched_voice = true;
            }
            if let Some(v_lang) = params.get("voice_language").and_then(Value::as_str) {
                let val = v_lang.trim().to_string();
                app.aux_ui
                    .voice_lang_input
                    .update(cx, |i, cx| i.set_value(val, window, cx));
                touched_voice = true;
            }
            if touched_voice {
                app.save_voice_settings(cx);
            }
            app.publish_remote_host_snapshot();
            app.persist_active_session();
            cx.notify();
            Ok(json!({
                "ok": app.settings_ui.settings_error.is_empty(),
                "settings_error": app.settings_ui.settings_error,
                "api_base": app.api_base,
                "model": app.effective_model_id(),
                "channels_count": app.provider_ui.provider_registry.channels.len(),
                "models_count": app.provider_ui.provider_registry.models.len(),
                "policy_profile": format!("{:?}", app.effective_policy_profile_for_session(&app.session.id)),
                "voice_transcribe_ready": crate::voice_input::is_offline_transcription_ready(&app.effective_voice_config()),
            }))
        }
        "ui/navigate" => {
            if let Some(sid) = params
                .get("activate_session_id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                app.activate_conversation(sid.trim(), window, cx);
            }
            if let Some(nav) = params.get("nav").and_then(Value::as_str) {
                app.sidebar.selected_nav = match nav.trim().to_ascii_lowercase().as_str() {
                    "chat" => "chat",
                    "automations" => "automations",
                    "skills" => "skills",
                    other => {
                        return Err((
                            -32602,
                            format!("Invalid nav '{other}' (expected chat|automations|skills)"),
                        ));
                    }
                };
                app.settings_ui.show_settings = false;
            }
            if let Some(sec) = params.get("settings_section").and_then(Value::as_str) {
                let target = crate::settings::section_from_key(Some(sec.trim()));
                app.settings_ui.settings_section = target;
                app.settings_ui.show_settings = true;
                if target == crate::ui_primitives::SettingsSection::AgentConfig {
                    app.ensure_sync_remote_inputs(window, cx);
                }
            }
            if let Some(show_set) = params.get("show_settings").and_then(Value::as_bool) {
                app.settings_ui.show_settings = show_set;
                if show_set
                    && app.settings_ui.settings_section
                        == crate::ui_primitives::SettingsSection::AgentConfig
                {
                    app.ensure_sync_remote_inputs(window, cx);
                }
            }
            if let Some(tab_raw) = params.get("right_panel_tab").and_then(Value::as_str) {
                let tab = parse_right_panel_tab_slug(tab_raw)
                    .ok_or_else(|| (-32602, format!("Invalid right_panel_tab '{tab_raw}'")))?;
                app.overlay_ui.right_panel_tab = tab;
                app.review_ui.review_visible = true;
                match tab {
                    RightPanelTab::Diff => app.refresh_review(cx),
                    RightPanelTab::Worktrees => app.refresh_worktrees_panel(cx),
                    RightPanelTab::Problems => app.refresh_problems_panel(cx),
                    _ => {}
                }
            }
            if let Some(vis) = params.get("right_panel_visible").and_then(Value::as_bool) {
                app.review_ui.review_visible = vis;
                if vis && app.overlay_ui.right_panel_tab == RightPanelTab::Diff {
                    app.refresh_review(cx);
                }
            }
            if let Some(term_vis) = params.get("terminal_visible").and_then(Value::as_bool) {
                app.terminal_ui.terminal_visible = term_vis;
            }
            cx.notify();
            Ok(json!({
                "ok": true,
                "selected_nav": app.sidebar.selected_nav,
                "show_settings": app.settings_ui.show_settings,
                "settings_section": app.settings_ui.settings_section.key(),
                "right_panel_visible": app.review_ui.review_visible,
                "right_panel_tab": format!("{:?}", app.overlay_ui.right_panel_tab).to_ascii_lowercase(),
                "terminal_visible": app.terminal_ui.terminal_visible,
            }))
        }
        "ui/chat_new" => {
            app.new_conversation(window, cx);
            app.session.initiator = cnx_protocol::SessionInitiator::Automation;
            app.session.initiator_label = Some("UI RPC".into());
            app.persist_active_session();
            Ok(json!({
                "ok": true,
                "session_id": app.session.id,
                "title": app.session.title,
            }))
        }
        "ui/chat_submit" => {
            let prompt = params
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let skills: Vec<String> = params
                .get("skills")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let files: Vec<String> = params
                .get("files")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let images: Vec<ImageAttachment> = match params.get("images") {
                Some(v) if !v.is_null() => serde_json::from_value(v.clone())
                    .map_err(|e| (-32602, format!("Invalid images array: {e}")))?,
                _ => Vec::new(),
            };
            if prompt.trim().is_empty() && images.is_empty() {
                return Err((
                    -32602,
                    "ui/chat_submit requires 'prompt' or 'images'".into(),
                ));
            }
            let target_sid = params
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| app.session.id.clone());

            if let Some(target_sess) = app.session_mut(&target_sid) {
                if !target_sess.messages.iter().any(|m| m.role == Role::User)
                    && target_sess.initiator == cnx_protocol::SessionInitiator::User
                {
                    target_sess.initiator = cnx_protocol::SessionInitiator::Automation;
                    target_sess.initiator_label = Some("UI RPC".into());
                }
            }
            if target_sid == app.session.id {
                app.submit_prompt_with_attachments(prompt, skills, files, images, cx);
            } else {
                app.submit_prompt_for_session(
                    target_sid.clone(),
                    prompt,
                    skills,
                    files,
                    images,
                    cx,
                );
            }
            Ok(json!({
                "ok": true,
                "session_id": target_sid,
                "is_executing": app.is_session_executing(&target_sid),
            }))
        }
        "ui/chat_approve" => {
            let decision_str = params
                .get("decision")
                .and_then(Value::as_str)
                .unwrap_or("allow_once");
            let reason = params
                .get("reason")
                .and_then(Value::as_str)
                .map(str::to_string);
            let decision = parse_approval_decision_slug(decision_str, reason).ok_or_else(|| {
                (
                    -32602,
                    format!("Invalid approval decision '{decision_str}'"),
                )
            })?;
            let sid = params
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    app.active_runs
                        .get(&app.session.id)
                        .filter(|r| r.pending_approval.is_some())
                        .map(|_| app.session.id.clone())
                })
                .or_else(|| {
                    app.active_runs
                        .iter()
                        .find(|(_, r)| r.pending_approval.is_some())
                        .map(|(k, _)| k.clone())
                })
                .ok_or_else(|| (-32005, "No pending tool approval found".to_string()))?;

            app.resolve_tool_approval(&sid, decision, cx);
            Ok(json!({
                "ok": true,
                "session_id": sid,
            }))
        }
        "ui/chat_fork" => {
            if let Some(mid) = params
                .get("message_id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                app.fork_from_message(mid.trim(), window, cx);
            } else {
                app.fork_active_conversation(window, cx);
            }
            Ok(json!({
                "ok": true,
                "session_id": app.session.id,
                "title": app.session.title,
                "conversations_count": app.conversations.len(),
            }))
        }
        "ui/file_preview" => {
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let line = params
                .get("line")
                .and_then(Value::as_u64)
                .map(|v| v as usize);
            let xlsx_sheet = params
                .get("xlsx_sheet")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            if path.is_none() && xlsx_sheet.is_none() {
                return Err((
                    -32602,
                    "ui/file_preview requires 'path' and/or 'xlsx_sheet'".into(),
                ));
            }
            if let Some(rel) = path {
                app.open_file_preview_with_line(rel, line, cx);
            } else if let Some(sheet) = xlsx_sheet {
                app.select_xlsx_preview_sheet(sheet, cx);
            }
            Ok(json!({
                "ok": true,
                "selected_file": app.ws_ops.selected_preview_file,
            }))
        }
        "ui/automation_create" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| (-32602, "ui/automation_create requires 'name'".to_string()))?
                .to_string();
            let prompt = params
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| (-32602, "ui/automation_create requires 'prompt'".to_string()))?
                .to_string();

            app.sidebar.selected_nav = "automations";
            app.settings_ui.show_settings = false;
            app.edit_automation(None, window, cx);

            if let Some(kind_raw) = params.get("schedule_kind").and_then(Value::as_str) {
                app.auto_state.automation_schedule_kind = parse_schedule_kind_slug(kind_raw)
                    .ok_or_else(|| (-32602, format!("Invalid schedule_kind '{kind_raw}'")))?;
            }
            if let Some(wt) = params.get("use_worktree").and_then(Value::as_bool) {
                app.auto_state.automation_use_worktree = wt;
            }
            if let Some(inputs) = app.auto_state.inputs.as_ref() {
                let (n_in, p_in, m_in, c_in) = (
                    inputs.automation_name.clone(),
                    inputs.automation_prompt.clone(),
                    inputs.automation_minutes.clone(),
                    inputs.automation_cron_input.clone(),
                );
                n_in.update(cx, |i, cx| i.set_value(name, window, cx));
                p_in.update(cx, |i, cx| i.set_value(prompt, window, cx));
                if let Some(mins) = params.get("minutes").and_then(Value::as_u64) {
                    m_in.update(cx, |i, cx| i.set_value(mins.to_string(), window, cx));
                }
                if let Some(cron) = params.get("cron_expr").and_then(Value::as_str) {
                    c_in.update(cx, |i, cx| i.set_value(cron.trim().to_string(), window, cx));
                }
            }
            app.save_automation(cx);
            if !app.auto_state.automation_error.is_empty() {
                return Err((-32006, app.auto_state.automation_error.clone()));
            }
            Ok(json!({
                "ok": true,
                "count": app.auto_state.automations.len(),
                "latest_id": app.auto_state.automations.last().map(|a| a.id.clone()),
            }))
        }
        "ui/doctor_run" => {
            let post_to_chat = params
                .get("post_to_chat")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            app.run_doctor_command(post_to_chat, cx);
            Ok(json!({ "ok": true }))
        }
        "ui/remote_configure" => {
            app.ensure_sync_remote_inputs(window, cx);
            let mut dirty_basic = false;

            if let Some(port_u64) = params.get("bind_port").and_then(Value::as_u64) {
                let port = u16::try_from(port_u64)
                    .map_err(|_| (-32602, format!("Invalid bind_port {port_u64}")))?;
                app.preferences.remote_control.bind_port = port;
                if let Some(sr) = app.sync_remote.inputs.as_ref() {
                    let p_in = sr.remote_ctrl_port_input.clone();
                    p_in.update(cx, |i, cx| i.set_value(port.to_string(), window, cx));
                }
                dirty_basic = true;
            }
            if let Some(host) = params.get("advertise_host").and_then(Value::as_str) {
                let val = host.trim().to_string();
                app.preferences.remote_control.advertise_host = val.clone();
                if let Some(sr) = app.sync_remote.inputs.as_ref() {
                    let h_in = sr.remote_ctrl_host_input.clone();
                    h_in.update(cx, |i, cx| i.set_value(val, window, cx));
                }
                dirty_basic = true;
            }
            if let Some(ep) = params.get("relay_endpoint").and_then(Value::as_str) {
                let val = ep.trim().to_string();
                app.preferences.remote_control.relay_endpoint = val.clone();
                if let Some(sr) = app.sync_remote.inputs.as_ref() {
                    let r_in = sr.remote_ctrl_relay_url_input.clone();
                    r_in.update(cx, |i, cx| i.set_value(val, window, cx));
                }
            }
            if let Some(up) = params.get("relay_upgrade_url").and_then(Value::as_str) {
                let val = up.trim().to_string();
                app.preferences.remote_control.relay_upgrade_url = val.clone();
                if let Some(sr) = app.sync_remote.inputs.as_ref() {
                    let u_in = sr.remote_ctrl_relay_upgrade_input.clone();
                    u_in.update(cx, |i, cx| i.set_value(val, window, cx));
                }
            }
            if let Some(lic) = params.get("relay_license_key").and_then(Value::as_str) {
                let val = lic.trim().to_string();
                if let Some(sr) = app.sync_remote.inputs.as_ref() {
                    let k_in = sr.remote_ctrl_relay_key_input.clone();
                    k_in.update(cx, |i, cx| i.set_value(val, window, cx));
                }
            }

            if let Some(keep) = params.get("keep_awake").and_then(Value::as_bool) {
                app.toggle_keep_awake_enabled(keep, cx);
            }
            if let Some(lan) = params
                .get("allow_lan_or_tailscale")
                .and_then(Value::as_bool)
            {
                app.toggle_remote_control_lan_access(lan, cx);
            }
            if let Some(en) = params.get("enabled").and_then(Value::as_bool) {
                app.toggle_remote_control_enabled(en, cx);
            } else if dirty_basic && app.preferences.remote_control.enabled {
                app.save_remote_control_settings(cx);
            }

            if params
                .get("activate_relay")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                app.save_remote_relay_license_and_connect(cx);
            } else if let Some(rel_on) = params.get("relay_enabled").and_then(Value::as_bool) {
                app.toggle_remote_relay_enabled(rel_on, cx);
            }

            if let Some(ch_raw) = params.get("qr_channel").and_then(Value::as_str) {
                let ch = parse_qr_channel_slug(ch_raw)
                    .ok_or_else(|| (-32602, format!("Invalid qr_channel '{ch_raw}'")))?;
                app.select_remote_qr_channel(ch, cx);
            }
            if params
                .get("rescan_nics")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                app.rescan_remote_network_interfaces(cx);
            }
            if params
                .get("rotate_e2ee_key")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                app.rotate_remote_relay_e2ee_key_action(cx);
            }
            if params
                .get("refresh_qr")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                app.refresh_remote_pairing_qr(cx);
            }
            if let Some(dev_id) = params
                .get("revoke_device_id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                app.revoke_paired_remote_device(dev_id.trim(), cx);
            }
            if params
                .get("publish_snapshot")
                .and_then(Value::as_bool)
                .unwrap_or(true)
            {
                app.publish_remote_host_snapshot();
            }
            cx.notify();
            Ok(build_ui_snapshot(app, cx)["remote_control"].clone())
        }
        "ui/onboarding" => {
            if let Some(expert) = params.get("settings_expert_mode").and_then(Value::as_bool) {
                app.preferences.settings_expert_mode = expert;
                app.persist_active_session();
            }
            if let Some(q) = params.get("settings_search_query").and_then(Value::as_str) {
                let query = q.to_string();
                app.settings_ui
                    .settings_search_input
                    .update(cx, |inp, cx| inp.set_value(query, window, cx));
            }
            if let Some(act) = params.get("action").and_then(Value::as_str) {
                match act.trim().to_ascii_lowercase().as_str() {
                    "reset" => {
                        app.preferences.onboarding_completed = false;
                        app.settings_ui.show_settings = false;
                        app.sidebar.selected_nav = "chat";
                        if app.session.messages.iter().any(|m| m.role != Role::System) {
                            app.new_conversation(window, cx);
                        }
                        app.persist_active_session();
                    }
                    "try_starter_task" => {
                        app.preferences.onboarding_completed = true;
                        app.persist_active_session();
                        let prompt = if app.language == Language::Chinese {
                            "请扫描当前工作区目录结构，总结核心模块职责并给出可立即执行的下一步改进建议。".to_string()
                        } else {
                            "Scan this workspace layout, summarize core responsibilities, and suggest high-impact next improvements.".to_string()
                        };
                        app.prefill_composer_draft(prompt, window, cx);
                    }
                    "complete" => {
                        app.preferences.onboarding_completed = true;
                        app.persist_active_session();
                    }
                    "clear_draft" => {
                        app.prefill_composer_draft(String::new(), window, cx);
                        app.draft_state.drafts.remove(&app.session.id);
                    }
                    other => {
                        return Err((-32602, format!("Invalid ui/onboarding action '{other}'")));
                    }
                }
            }
            cx.notify();
            let snap = build_ui_snapshot(app, cx);
            Ok(json!({
                "ok": true,
                "onboarding": snap["onboarding"],
                "composer_draft": snap["composer_draft"],
            }))
        }
        "ui/annotation" => {
            let act = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("queue")
                .trim()
                .to_ascii_lowercase();
            match act.as_str() {
                "queue" => {
                    let kind_raw = params
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("paragraph");
                    let kind = parse_annotation_kind_slug(kind_raw)
                        .ok_or_else(|| (-32602, format!("Invalid annotation kind '{kind_raw}'")))?;
                    let anchor_key = params
                        .get("anchor_key")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            (-32602, "ui/annotation queue requires 'anchor_key'".into())
                        })?
                        .to_string();
                    let target_title = params
                        .get("target_title")
                        .and_then(Value::as_str)
                        .unwrap_or("Target")
                        .trim()
                        .to_string();
                    let excerpt = params
                        .get("excerpt")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let comment = params
                        .get("comment")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            (
                                -32602,
                                "ui/annotation queue requires non-empty 'comment'".into(),
                            )
                        })?
                        .to_string();
                    app.open_inline_annotation_editor(
                        kind,
                        anchor_key,
                        target_title,
                        excerpt,
                        window,
                        cx,
                    );
                    app.overlay_ui
                        .annotation_comment_input
                        .update(cx, |inp, cx| inp.set_value(comment, window, cx));
                    app.commit_active_inline_annotation(window, cx);
                }
                "remove" => {
                    let num = params
                        .get("number")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| (-32602, "ui/annotation remove requires 'number'".into()))?
                        as usize;
                    if let Some(q) = app.draft_state.inline_annotations.get_mut(&app.session.id) {
                        q.remove_by_number(num);
                    }
                    cx.notify();
                }
                "clear" => {
                    app.draft_state.inline_annotations.remove(&app.session.id);
                    app.draft_state.active_annotation_target = None;
                    cx.notify();
                }
                other => {
                    return Err((-32602, format!("Invalid ui/annotation action '{other}'")));
                }
            }
            Ok(build_ui_snapshot(app, cx)["inline_annotations"].clone())
        }
        "ui/scratchpad" => {
            let act = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("open")
                .trim()
                .to_ascii_lowercase();
            match act.as_str() {
                "open" => {
                    let target_dir = cnx_runtime::scratchpad::default_scratchpad_dir();
                    app.open_zero_git_scratchpad_action(window, cx);
                    Ok(json!({
                        "ok": true,
                        "target_dir": target_dir.display().to_string(),
                    }))
                }
                "promote_to_git" => {
                    app.promote_active_scratchpad_to_git_action(cx);
                    let active_ws = app.active_workspace_dir();
                    let has_git = active_ws.join(".git").exists();
                    Ok(json!({
                        "ok": has_git,
                        "workspace_dir": active_ws.display().to_string(),
                        "workspace_has_git": has_git,
                        "is_scratchpad_workspace": cnx_runtime::scratchpad::is_scratchpad_workspace(&active_ws),
                        "status_message": app.status_message,
                    }))
                }
                "switch_workspace" => {
                    let raw_path = params
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            (
                                -32602,
                                "ui/scratchpad switch_workspace requires 'path'".into(),
                            )
                        })?;
                    app.select_project(Some(PathBuf::from(raw_path)), window, cx);
                    Ok(json!({
                        "ok": true,
                        "requested_path": raw_path,
                    }))
                }
                other => Err((-32602, format!("Invalid ui/scratchpad action '{other}'"))),
            }
        }
        "ui/share_bundle" => {
            let act = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("export")
                .trim()
                .to_ascii_lowercase();
            match act.as_str() {
                "select_turns" => {
                    app.overlay_ui.share_selected_turns.clear();
                    if let Some(arr) = params.get("turns").and_then(Value::as_array) {
                        for item in arr {
                            if let Some(idx) = item.as_u64() {
                                app.overlay_ui.share_selected_turns.insert(idx as usize);
                            }
                        }
                    }
                    cx.notify();
                    Ok(build_ui_snapshot(app, cx)["share_bundle"].clone())
                }
                "export" => {
                    if let Some(arr) = params.get("turns").and_then(Value::as_array) {
                        app.overlay_ui.share_selected_turns.clear();
                        for item in arr {
                            if let Some(idx) = item.as_u64() {
                                app.overlay_ui.share_selected_turns.insert(idx as usize);
                            }
                        }
                    }
                    let mode_raw = params
                        .get("access_mode")
                        .and_then(Value::as_str)
                        .unwrap_or("view_only");
                    let mode = parse_share_access_mode_slug(mode_raw).ok_or_else(|| {
                        (-32602, format!("Invalid share access_mode '{mode_raw}'"))
                    })?;
                    let ttl_hours = params.get("ttl_hours").and_then(Value::as_u64);
                    app.export_turn_selective_share_bundle_action(mode, ttl_hours, cx);
                    let shares_dir = cnx_app::desktop_state::state_root().join("shares");
                    let json_path =
                        extract_share_json_path_from_notice(&app.overlay_ui.share_last_notice)
                            .unwrap_or_else(|| shares_dir.join("share.json"));
                    let html_path = json_path.with_extension("html");
                    Ok(json!({
                        "ok": json_path.is_file(),
                        "shares_dir": shares_dir.display().to_string(),
                        "bundle_json_path": json_path.display().to_string(),
                        "standalone_html_path": html_path.display().to_string(),
                        "notice": app.overlay_ui.share_last_notice,
                    }))
                }
                "import_clipboard" => {
                    if let Some(raw_json) = params
                        .get("bundle_json")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            raw_json.to_string(),
                        ));
                    }
                    let prev_sid = app.session.id.clone();
                    app.import_shared_bundle_from_clipboard_action(cx);
                    let imported = app.session.id != prev_sid;
                    Ok(json!({
                        "ok": true,
                        "imported": imported,
                        "previous_session_id": prev_sid,
                        "active_session_id": app.session.id,
                        "active_session_title": app.session.title,
                        "status_message": app.status_message,
                    }))
                }
                other => Err((-32602, format!("Invalid ui/share_bundle action '{other}'"))),
            }
        }
        "ui/goal_contract" => {
            let act = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("status")
                .to_ascii_lowercase();
            match act.as_str() {
                "set" => {
                    let obj = params
                        .get("objective")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if obj.is_empty() {
                        return Err((-32602, "ui/goal_contract set requires 'objective'".into()));
                    }
                    let ws = app.active_workspace_dir();
                    app.task_states
                        .entry(app.session.id.clone())
                        .or_default()
                        .set_goal_for_workspace(obj, Some(&ws));
                    app.persist_active_session();
                    cx.notify();
                }
                "toggle_milestone" => {
                    let idx = params.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    app.toggle_active_goal_milestone(idx, cx);
                }
                "record_verify" => {
                    let passed = params
                        .get("passed")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let output = params
                        .get("output")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some(goal) = app
                        .task_states
                        .get_mut(&app.session.id)
                        .and_then(|s| s.goal.as_mut())
                    {
                        goal.record_verification_result(passed, output);
                    }
                    app.persist_active_session();
                    cx.notify();
                }
                "status" => {}
                other => {
                    return Err((-32602, format!("Invalid ui/goal_contract action '{other}'")))
                }
            }
            let goal_opt = app
                .task_states
                .get(&app.session.id)
                .and_then(|s| s.goal.as_ref());
            Ok(json!({
                "has_goal": goal_opt.is_some(),
                "objective": goal_opt.map(|g| g.objective.clone()),
                "milestones_total": goal_opt.map_or(0, |g| g.milestones.len()),
                "milestones_done": goal_opt.map_or(0, |g| g.completed_milestones_count()),
                "verification_command": goal_opt.and_then(|g| g.verification_command.clone()),
                "verification_status": goal_opt.map(|g| format!("{:?}", g.verification_status)),
                "protected_paths": goal_opt.map(|g| g.protected_paths.clone()).unwrap_or_default(),
                "auto_repair_prompt": goal_opt.and_then(|g| g.build_auto_repair_prompt()),
            }))
        }
        "ui/thread_sandbox" => {
            if let Some(mode_raw) = params.get("sandbox_mode").and_then(Value::as_str) {
                let parsed =
                    if mode_raw.trim().is_empty() || mode_raw.eq_ignore_ascii_case("inherit") {
                        None
                    } else {
                        crate::execution::parse_session_sandbox_mode_override(Some(mode_raw))
                            .ok_or_else(|| (-32602, format!("Invalid sandbox_mode '{mode_raw}'")))
                            .map(Some)?
                    };
                app.set_thread_sandbox_mode_override(parsed, cx);
            }
            let eff = app.effective_sandbox_config();
            let probe_prompt = params
                .get("automation_prompt")
                .and_then(Value::as_str)
                .unwrap_or("");
            let preflight = if !probe_prompt.trim().is_empty() {
                let job = cnx_app::desktop_state::Automation {
                    prompt: probe_prompt.to_string(),
                    ..Default::default()
                };
                job.diagnose_automation_sandbox_preflight(cnx_runtime::SandboxMode::ReadOnly, false)
                    .map(|d| {
                        json!({
                            "warning_en": d.warning_en,
                            "recommended_mode": format!("{:?}", d.recommended_mode),
                            "recommended_allow_network": d.recommended_allow_network,
                        })
                    })
            } else {
                None
            };
            Ok(json!({
                "session_sandbox_override": app.session.sandbox_mode_override,
                "effective_sandbox_mode": format!("{:?}", eff.mode),
                "global_sandbox_mode": format!("{:?}", app.preferences.sandbox_mode),
                "automation_preflight": preflight,
            }))
        }
        "ui/package_scope" => {
            if params.get("scope").is_some() {
                let next = params
                    .get("scope")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                app.set_session_package_scope(next, cx);
            }
            let ws = app.active_workspace_dir();
            let pkgs = cnx_runtime::monorepo::discover_monorepo_packages(&ws);
            Ok(json!({
                "active_scope": app.session.package_scope,
                "discovered_packages": pkgs.iter().map(|p| json!({
                    "name": p.name,
                    "rel_path": p.rel_path,
                    "ecosystem": p.ecosystem,
                })).collect::<Vec<_>>(),
            }))
        }
        "ui/cdp_inject" => {
            if let Some(frame_str) = params.get("raw_frame").and_then(Value::as_str) {
                let ingested = app
                    .native_ui
                    .browser_canvas
                    .ingest_cdp_json_frame(frame_str);
                let ws = app.active_workspace_dir();
                let resolved = params
                    .get("selector")
                    .and_then(Value::as_str)
                    .and_then(|sel| {
                        crate::cdp_canvas::resolve_dom_element_to_workspace_source(
                            &ws,
                            sel,
                            params.get("tag").and_then(Value::as_str).unwrap_or("div"),
                            params.get("text").and_then(Value::as_str).unwrap_or(""),
                            params.get("hint").and_then(Value::as_str),
                        )
                    });
                return Ok(json!({
                    "ingested": ingested,
                    "resolved_source": resolved.map(|(f, l)| json!({ "file": f, "line": l })),
                }));
            }
            Err((-32602, "ui/cdp_inject requires 'raw_frame'".into()))
        }
        "ui/skill_crystallize" => {
            let scope = match params.get("scope").and_then(Value::as_str) {
                Some("global") => cnx_runtime::skill_crystallizer::SkillSaveScope::PersonalGlobal,
                _ => cnx_runtime::skill_crystallizer::SkillSaveScope::WorkspaceShared,
            };
            let custom_name = params
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string);
            let saved = app.crystallize_active_session_to_skill_action(scope, custom_name, cx);
            Ok(json!({
                "ok": saved.is_some(),
                "saved_path": saved.map(|p| p.display().to_string()),
                "status_message": app.status_message,
            }))
        }
        "ui/pty_triage" => {
            if app.pty_manager.tabs.is_empty() {
                let cwd = app.active_workspace_dir();
                let _ = app.pty_manager.open_tab(&cwd);
            }
            let Some(tab) = app.pty_manager.active_tab() else {
                return Err((-32000, "No PTY tab available".into()));
            };
            let act = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("status");
            match act {
                "simulate_failure" => {
                    let code = params.get("exit_code").and_then(Value::as_i64).unwrap_or(1) as i32;
                    let cmd = params.get("command").and_then(Value::as_str);
                    tab.record_command_exit(code, cmd);
                    let banner = tab.active_failure_banner();
                    let prompt = tab.build_redacted_terminal_triage_prompt(
                        40,
                        app.language == Language::Chinese,
                    );
                    Ok(json!({
                        "banner_active": banner.is_some(),
                        "exit_code": banner.as_ref().map(|(c, _)| *c),
                        "last_command": banner.and_then(|(_, c)| c),
                        "triage_prompt": prompt,
                    }))
                }
                "dismiss" => {
                    tab.dismiss_failure_banner();
                    Ok(json!({
                        "banner_active": tab.active_failure_banner().is_some(),
                    }))
                }
                _ => Ok(json!({
                    "banner_active": tab.active_failure_banner().is_some(),
                })),
            }
        }
        "ui/quota_pause" => {
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("get")
                .trim();
            let sid = app.session.id.clone();
            match action {
                "trigger" => {
                    let err_msg = params
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("HTTP 429: usage_limit_reached: 5-hour rolling window exhausted. Try again in 42m 10s.");
                    let now_ms = params
                        .get("now_ms")
                        .and_then(Value::as_u64)
                        .unwrap_or_else(|| cnx_app::desktop_state::now().saturating_mul(1000));
                    let schedule = cnx_runtime::build_quota_pause_schedule(err_msg, now_ms)
                        .ok_or_else(|| {
                            (
                                -32602,
                                "Error string did not match a quota/rate-limit window".to_string(),
                            )
                        })?;
                    let auto_pref = app.preferences.auto_resume_on_quota_reset;
                    let st = app.task_states.entry(sid.clone()).or_default();
                    st.pause_for_quota_limit(&schedule, auto_pref, now_ms);
                    app.notify_composer(cx);
                    cx.notify();
                    let qp = app
                        .task_states
                        .get(&sid)
                        .and_then(|s| s.quota_pause.clone());
                    Ok(json!({
                        "paused": qp.is_some(),
                        "quota_pause": qp,
                        "goal_status": app.task_states.get(&sid).and_then(|s| s.goal.as_ref()).map(|g| g.status.clone()),
                    }))
                }
                "toggle_auto_resume" => {
                    app.toggle_quota_auto_resume_action(&sid, cx);
                    let qp = app
                        .task_states
                        .get(&sid)
                        .and_then(|s| s.quota_pause.clone());
                    Ok(json!({
                        "auto_resume_on_quota_reset": app.preferences.auto_resume_on_quota_reset,
                        "quota_pause": qp,
                    }))
                }
                "tick_auto_resume" => {
                    let sim_now_ms = params
                        .get("now_ms")
                        .and_then(Value::as_u64)
                        .unwrap_or_else(|| cnx_app::desktop_state::now().saturating_mul(1000));
                    let ready = app
                        .task_states
                        .get(&sid)
                        .is_some_and(|st| st.should_auto_resume_quota_pause(sim_now_ms));
                    if ready {
                        if let Some(st) = app.task_states.get_mut(&sid) {
                            st.clear_quota_pause_and_resume(sim_now_ms);
                        }
                        app.notify_composer(cx);
                        cx.notify();
                    }
                    Ok(json!({
                        "resumed": ready,
                        "paused": app.task_states.get(&sid).and_then(|s| s.quota_pause.as_ref()).is_some(),
                        "goal_status": app.task_states.get(&sid).and_then(|s| s.goal.as_ref()).map(|g| g.status.clone()),
                    }))
                }
                "clear" => {
                    app.dismiss_quota_pause_card_action(&sid, cx);
                    Ok(json!({ "paused": false }))
                }
                _ => {
                    let qp = app
                        .task_states
                        .get(&sid)
                        .and_then(|s| s.quota_pause.clone());
                    Ok(json!({
                        "paused": qp.is_some(),
                        "quota_pause": qp,
                    }))
                }
            }
        }
        "ui/approvals_reviewer" => {
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("get")
                .trim();
            match action {
                "set" => {
                    let raw = params.get("mode").and_then(Value::as_str).unwrap_or("user");
                    let parsed = if raw.eq_ignore_ascii_case("inherit") {
                        None
                    } else {
                        Some(
                            cnx_runtime::ApprovalsReviewerMode::parse_slug(raw).ok_or_else(
                                || (-32602, format!("Invalid approvals_reviewer mode '{raw}'")),
                            )?,
                        )
                    };
                    app.set_session_approvals_reviewer_action(parsed, cx);
                }
                "evaluate" => {
                    let tool = params.get("tool").and_then(Value::as_str).unwrap_or("bash");
                    let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
                    let ws = app.active_workspace_dir();
                    let protected = app
                        .task_states
                        .get(&app.session.id)
                        .and_then(|s| s.goal.as_ref())
                        .map(|g| g.protected_paths.clone())
                        .unwrap_or_default();
                    let verdict = cnx_runtime::evaluate_auto_approval_review(
                        tool, &args, &ws, &protected, None,
                    );
                    let auto_approved = matches!(
                        verdict,
                        cnx_runtime::AutoReviewVerdict::AutoApproveLowRisk { .. }
                    );
                    return Ok(json!({
                        "auto_approved": auto_approved,
                        "verdict": verdict,
                    }));
                }
                _ => {}
            }
            let effective = app
                .session
                .approvals_reviewer_override
                .as_deref()
                .and_then(cnx_runtime::ApprovalsReviewerMode::parse_slug)
                .unwrap_or(app.preferences.approvals_reviewer);
            Ok(json!({
                "session_override": app.session.approvals_reviewer_override,
                "global_default": app.preferences.approvals_reviewer.as_slug(),
                "effective": effective.as_slug(),
            }))
        }
        "ui/workbench_mode" => {
            if let Some(raw_mode) = params.get("mode").and_then(Value::as_str) {
                let mode = cnx_runtime::WorkbenchMode::parse_slug(raw_mode)
                    .ok_or_else(|| (-32602, format!("Invalid workbench mode '{raw_mode}'")))?;
                app.set_workbench_mode_action(mode, cx);
            }
            if let Some(raw_lang) = params.get("reply_language").and_then(Value::as_str) {
                let lang = cnx_runtime::ReplyLanguage::parse_slug(raw_lang)
                    .ok_or_else(|| (-32602, format!("Invalid reply_language '{raw_lang}'")))?;
                app.set_reply_language_action(lang, cx);
            }
            Ok(json!({
                "workbench_mode": app.preferences.workbench_mode.as_slug(),
                "reply_language": app.preferences.reply_language.as_slug(),
                "ui_language": if app.language == crate::Language::Chinese { "zh" } else { "en" },
                "right_panel_tab": crate::ui_state::right_panel_tab_to_key(app.overlay_ui.right_panel_tab),
                "reply_directive": app.preferences.reply_language.system_prompt_directive(app.language == crate::Language::Chinese),
                "workbench_directive": app.preferences.workbench_mode.system_prompt_directive(),
            }))
        }
        "ui/design_check" => {
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("audit")
                .trim();
            if action == "clear" {
                app.overlay_ui.last_design_audit = None;
                app.notify_composer(cx);
                cx.notify();
                return Ok(json!({ "cleared": true }));
            }
            let files: Vec<String> = params
                .get("files")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_else(|| app.review.files.clone());
            let ws = app.active_workspace_dir();
            let report = cnx_runtime::design_audit::audit_workspace_design_system(&ws, &files, &[]);
            let fix_prompt = cnx_runtime::design_audit::build_design_fix_prompt(&report);
            app.overlay_ui.last_design_audit = Some(report.clone());
            app.notify_composer(cx);
            cx.notify();
            Ok(json!({
                "files_scanned": report.files_scanned,
                "finding_count": report.findings.len(),
                "findings": report.findings,
                "fix_prompt": fix_prompt,
            }))
        }
        "ui/open_with_attach" => {
            let raw_path = params
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "ui/open_with_attach requires 'path'".to_string()))?;
            let kind = app
                .attach_external_file_to_active_session(raw_path, cx)
                .map_err(|e| (-32602, e))?;
            Ok(json!({
                "attached_kind": kind,
                "draft_files": app.active_draft_files(),
                "draft_image_count": app.active_draft_images().len(),
            }))
        }
        "ui/safe_mode_sentinel" => {
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("status")
                .trim();
            let root = cnx_app::desktop_state::state_root();
            match action {
                "simulate_crash_loop" => {
                    let _ = cnx_app::crash_sentinel::mark_startup_begin_in_root(&root, 100);
                    app.overlay_ui.crash_sentinel =
                        cnx_app::crash_sentinel::mark_startup_begin_in_root(&root, 200);
                    app.notify_composer(cx);
                    cx.notify();
                }
                "enter_safe_mode" => {
                    app.enter_crash_safe_mode_action(cx);
                }
                "acknowledge" => {
                    app.dismiss_crash_safe_mode_banner_action(cx);
                }
                _ => {}
            }
            Ok(json!({
                "sentinel": app.overlay_ui.crash_sentinel,
            }))
        }
        "ui/wave13_probe" => {
            // R1: Editable blueprint + >=75% fresh-context handoff + live workflow concurrency (1..=16)
            let mut bp = cnx_app::plan_blueprint::parse_plan_markdown_into_blueprint(
                "msg-w13",
                1,
                "1. Inspect schema\n2. Apply patch\n3. Remove temp file\n",
            );
            bp.toggle_step(2);
            bp.move_step(1, -1);
            let compiled_bp = bp.compile_execution_markdown();
            let fresh_pct =
                cnx_app::plan_blueprint::should_recommend_fresh_context_handoff(108_000, 128_000);

            // R2: Multi-variant scorecard summary
            let scorecard = cnx_app::desktop_state::ArenaCandidate {
                label: "Variant A".into(),
                model_id: "gpt-6.3-astra".into(),
                files_changed: 4,
                additions: 64,
                deletions: 19,
                verification_passed: Some(true),
                ..cnx_app::desktop_state::ArenaCandidate::default()
            }
            .scorecard_summary();

            // R3: Context pin/drop + layered `/debug-config` + low-latency compaction effort clamp
            app.session.toggle_pin_context_item("@Cargo.toml");
            app.session.toggle_drop_context_item("mcp__heavy_tool");
            let ws = app.active_workspace_dir();
            let cfg_layers = cnx_app::config_inspector::inspect_effective_config_layers(
                &ws,
                &app.session,
                &app.preferences,
                false,
                false,
            );
            let hi_client = cnx_runtime::provider::LlmClient::new()
                .with_reasoning_effort(cnx_runtime::ReasoningEffort::XHigh);
            let (_, clamped_cfg) = cnx_runtime::compact::build_low_latency_compaction_request(
                &hi_client,
                &cnx_runtime::ModelConfig::default(),
            );

            // R4: 60-second Appshot continuity routing + ephemeral side-chat context inheritance
            let route_60s = cnx_app::companion_routing::resolve_appshot_destination(
                cnx_app::companion_routing::AppshotRoutePolicy::Automatic,
                Some(&app.session.id),
                Some(100_000),
                142_000,
                false,
                true,
            );
            let side_chat = cnx_app::companion_routing::build_ephemeral_side_chat(
                &app.session,
                Some("selected code line"),
                12,
            );

            // R5: PTY localhost port sniffer
            let sniffed_url = cnx_desktop_terminal::pty_terminal::extract_listening_localhost_url(
                "Server listening on http://127.0.0.1:4173/app\n",
            );

            // R6: Office region token + >10-page PDF paged index + Markdown table CSV export
            let region_tok = cnx_runtime::office_region::OfficeRegionRef::SpreadsheetRange {
                rel_path: "budget.xlsx".into(),
                sheet_name: "Q4".into(),
                cell_range: Some("A1:E20".into()),
            }
            .format_composer_token();
            let pdf_pages: Vec<String> =
                (1..=12).map(|p| format!("Page {p} Title\nBody")).collect();
            let paged_pdf =
                cnx_runtime::office_region::build_pdf_attachment_index("handbook.pdf", &pdf_pages);
            let csv_out = cnx_runtime::office_region::markdown_table_to_csv(
                "| ColA | ColB |\n| --- | --- |\n| 1 | 2 |\n",
            );

            // R7: Safe memory gate + commit-bound PR viewed ledger + bounded CI autofix state machine
            let mem_gate = cnx_runtime::local_memory::evaluate_memory_write_gate(
                &cnx_runtime::local_memory::MemoryConsolidationGate {
                    session_idle: true,
                    has_untrusted_external_context: true,
                    disable_on_external_context: true,
                    remaining_quota_pct: Some(80),
                    min_quota_pct: 15,
                    require_write_confirmation: false,
                    session_write_allowed: true,
                },
            );
            let mut pr_viewed = cnx_app::github::PrViewedLedger::default();
            pr_viewed.mark_viewed(12, "src/main.rs", "sha-1");
            let viewed_same = pr_viewed.is_viewed_at(12, "src/main.rs", "sha-1");
            let viewed_new_sha = pr_viewed.is_viewed_at(12, "src/main.rs", "sha-2");
            let mut ci_loop = cnx_app::github::CiAutofixLoopState::start(88, 3, "error: E0308");
            ci_loop.mark_pushed_waiting_checks();
            ci_loop.advance_on_check_result(false, "error: E0308");

            Ok(json!({
                "blueprint_enabled_steps": bp.enabled_count(),
                "blueprint_has_exclusions": compiled_bp.contains("Explicitly Excluded Steps"),
                "fresh_context_recommend_pct": fresh_pct,
                "arena_scorecard": scorecard,
                "pinned_item": app.session.is_context_item_pinned("@Cargo.toml"),
                "dropped_item": app.session.is_context_item_dropped("mcp__heavy_tool"),
                "config_layer_count": cfg_layers.entries.len(),
                "compaction_max_tokens": clamped_cfg.max_tokens,
                "appshot_attached_active": matches!(
                    route_60s,
                    cnx_app::companion_routing::AppshotRouteTarget::AttachToSession(_)
                ),
                "side_chat_has_quote": side_chat.quoted_selection.is_some(),
                "sniffed_localhost_url": sniffed_url,
                "office_region_token": region_tok,
                "paged_pdf_active": paged_pdf.paged_mode_active,
                "csv_exported": csv_out.is_some(),
                "untrusted_memory_skipped": mem_gate == cnx_runtime::local_memory::MemoryWriteDecision::SkipUntrustedExternalContext,
                "pr_viewed_invalidated_on_new_sha": viewed_same && !viewed_new_sha,
                "ci_halted_on_repeat_error": ci_loop.phase == cnx_app::github::CiAutofixPhase::HaltedSameError,
            }))
        }
        "ui/project_cleanup" => {
            let paths: Vec<std::path::PathBuf> = params
                .get("paths")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(std::path::PathBuf::from)
                        .collect()
                })
                .unwrap_or_default();
            let opts = cnx_app::desktop_state::BulkProjectCleanupOptions {
                remove_sessions: params
                    .get("remove_sessions")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                remove_managed_worktrees: params
                    .get("remove_managed_worktrees")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                remove_caches: params
                    .get("remove_caches")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            let report = app
                .bulk_cleanup_projects_action(paths, opts, cx)
                .map_err(|e| (-32603, e.to_string()))?;
            Ok(json!({ "report": report }))
        }
        "ui/triage_inbox" => {
            let active_ws = app.active_workspace_dir();
            let items = cnx_app::triage_inbox::collect_cross_project_triage_inbox_in_root(
                &cnx_app::desktop_state::state_root(),
                std::slice::from_ref(&active_ws),
                &[],
                20,
            );
            Ok(json!({
                "count": items.len(),
                "items": items,
            }))
        }
        other => Err((-32601, format!("Unknown UI test RPC method '{other}'"))),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        extract_share_json_path_from_notice, jsonrpc_ok, parse_annotation_kind_slug,
        parse_policy_profile_slug, parse_qr_channel_slug, parse_right_panel_tab_slug,
        parse_share_access_mode_slug, serve_client_stream, verify_request_token, DriverEnvelope,
        InboundRpcLine,
    };
    use crate::inline_annotations::AnnotationTargetKind;
    use crate::RightPanelTab;
    use cnx_app::github::ShareAccessMode;
    use cnx_runtime::{PolicyProfile, RemoteQrChannel};
    use serde_json::{json, Value};
    #[cfg(unix)]
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;

    #[test]
    fn verifies_request_token_in_constant_time_and_parses_slugs() {
        let req_unauth = InboundRpcLine {
            jsonrpc: Some("2.0".into()),
            id: json!(1),
            method: "ui/ping".into(),
            params: json!({}),
            auth_token: None,
        };
        assert!(verify_request_token(&req_unauth, None));
        assert!(!verify_request_token(&req_unauth, Some("secret-tok")));

        let req_top = InboundRpcLine {
            jsonrpc: Some("2.0".into()),
            id: json!(2),
            method: "ui/ping".into(),
            params: json!({}),
            auth_token: Some("secret-tok".into()),
        };
        assert!(verify_request_token(&req_top, Some("secret-tok")));
        assert!(!verify_request_token(&req_top, Some("wrong-tok")));

        let req_param = InboundRpcLine {
            jsonrpc: Some("2.0".into()),
            id: json!(3),
            method: "ui/ping".into(),
            params: json!({ "_auth_token": "secret-tok" }),
            auth_token: None,
        };
        assert!(verify_request_token(&req_param, Some("secret-tok")));

        assert_eq!(
            parse_policy_profile_slug("codex_strict"),
            Some(PolicyProfile::CodexStrict)
        );
        assert_eq!(
            parse_policy_profile_slug("pi_unrestricted"),
            Some(PolicyProfile::PiUnrestricted)
        );
        assert_eq!(
            parse_right_panel_tab_slug("files"),
            Some(RightPanelTab::Files)
        );
        assert_eq!(
            parse_qr_channel_slug("relay_pro"),
            Some(RemoteQrChannel::RelayPro)
        );
        assert_eq!(
            parse_qr_channel_slug("tailscale"),
            Some(RemoteQrChannel::Tailscale)
        );
        assert_eq!(
            parse_annotation_kind_slug("paragraph"),
            Some(AnnotationTargetKind::Paragraph)
        );
        assert_eq!(
            parse_annotation_kind_slug("code"),
            Some(AnnotationTargetKind::CodeBlock)
        );
        assert_eq!(
            parse_annotation_kind_slug("reasoning"),
            Some(AnnotationTargetKind::ReasoningStep)
        );
        assert_eq!(
            parse_share_access_mode_slug("view_only"),
            Some(ShareAccessMode::ViewOnly)
        );
        assert_eq!(
            parse_share_access_mode_slug("fork_and_continue"),
            Some(ShareAccessMode::ForkAndContinue)
        );
        assert_eq!(
            extract_share_json_path_from_notice(
                "已导出并复制脱敏分享包（1 轮对话，自动脱敏 2 处敏感凭证）：/tmp/shares/share-1.json"
            ),
            Some(PathBuf::from("/tmp/shares/share-1.json"))
        );
        assert_eq!(
            extract_share_json_path_from_notice(
                "Exported & copied DLP share bundle (1 turns, 2 secrets redacted): /tmp/shares/share-2.json"
            ),
            Some(PathBuf::from("/tmp/shares/share-2.json"))
        );
    }

    #[test]
    fn serves_jsonrpc_stream_and_unix_socket_round_trip() {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<DriverEnvelope>(4);
        let responder = std::thread::spawn(move || {
            while let Some(env) = rx.blocking_recv() {
                let _ = env
                    .resp_tx
                    .send(jsonrpc_ok(env.id, json!({ "echo_method": env.method })));
            }
        });

        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ui/ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ui/ping\",\"auth_token\":\"tok-123\"}\n",
        );
        let mut out_buf: Vec<u8> = Vec::new();
        serve_client_stream(
            &mut out_buf,
            std::io::Cursor::new(input.as_bytes()),
            &tx,
            Some("tok-123"),
        );
        let lines: Vec<&str> = std::str::from_utf8(&out_buf).unwrap().lines().collect();
        assert_eq!(lines.len(), 2);
        let v1: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(v1["error"]["code"], -32001);
        let v2: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(v2["result"]["echo_method"], "ui/ping");

        #[cfg(unix)]
        {
            use std::os::unix::net::{UnixListener, UnixStream};
            let dir = tempfile::tempdir().unwrap();
            let sock = dir.path().join("driver.sock");
            match UnixListener::bind(&sock) {
                Ok(listener) => {
                    let tx_sock = tx.clone();
                    let srv = std::thread::spawn(move || {
                        let (stream, _) = listener.accept().unwrap();
                        let reader_clone = stream.try_clone().unwrap();
                        serve_client_stream(stream, reader_clone, &tx_sock, Some("tok-123"));
                    });
                    let mut client = UnixStream::connect(&sock).unwrap();
                    let mut reader = BufReader::new(client.try_clone().unwrap());
                    client
                        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ui/snapshot\",\"auth_token\":\"tok-123\"}\n")
                        .unwrap();
                    let mut reply = String::new();
                    reader.read_line(&mut reply).unwrap();
                    let parsed: Value = serde_json::from_str(&reply).unwrap();
                    assert_eq!(parsed["result"]["echo_method"], "ui/snapshot");
                    drop(client);
                    drop(reader);
                    srv.join().unwrap();
                }
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {}
                Err(err) => panic!("UnixListener::bind failed: {err}"),
            }
        }

        drop(tx);
        responder.join().unwrap();
    }
}
