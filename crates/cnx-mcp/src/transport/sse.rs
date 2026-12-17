use super::{build_http_auth_headers, dispatch_mcp_server_message};
use crate::protocol::*;
use anyhow::{bail, Context, Result};
use cnx_protocol::tool::ToolExecutionOutput;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::timeout;

type SsePendingMap = Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Result<Value>>>>>;

const MAX_SSE_BUFFER_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct SseFrameBuffer {
    raw_bytes: Vec<u8>,
    text_buf: String,
    pending_cr: bool,
}

impl SseFrameBuffer {
    fn append_normalized_sse_text(
        text_buf: &mut String,
        pending_cr: &mut bool,
        mut s: &str,
    ) -> Result<()> {
        if *pending_cr {
            *pending_cr = false;
            if let Some(rest) = s.strip_prefix('\n') {
                s = rest;
            }
        }
        if s.is_empty() {
            return Ok(());
        }
        anyhow::ensure!(
            text_buf.len().saturating_add(s.len()) <= MAX_SSE_BUFFER_BYTES,
            "MCP SSE stream buffer exceeded {} bytes",
            MAX_SSE_BUFFER_BYTES
        );
        if !s.as_bytes().contains(&b'\r') {
            text_buf.push_str(s);
            return Ok(());
        }
        let mut rest = s;
        while let Some(pos) = rest.find('\r') {
            text_buf.push_str(&rest[..pos]);
            text_buf.push('\n');
            let after_cr = &rest[pos + 1..];
            if let Some(after_lf) = after_cr.strip_prefix('\n') {
                rest = after_lf;
            } else if after_cr.is_empty() {
                *pending_cr = true;
                return Ok(());
            } else {
                rest = after_cr;
            }
        }
        text_buf.push_str(rest);
        Ok(())
    }

    fn push_chunk(&mut self, chunk: &[u8], mut on_frame: impl FnMut(&str)) -> Result<()> {
        if self.raw_bytes.is_empty() {
            if let Ok(valid) = std::str::from_utf8(chunk) {
                Self::append_normalized_sse_text(&mut self.text_buf, &mut self.pending_cr, valid)?;
            } else {
                self.push_bytes_slow(chunk)?;
            }
        } else {
            self.push_bytes_slow(chunk)?;
        }

        let mut consumed = 0usize;
        while let Some(rel) = self.text_buf[consumed..].find("\n\n") {
            let frame_end = consumed + rel;
            on_frame(&self.text_buf[consumed..frame_end]);
            consumed = frame_end + 2;
        }
        if consumed > 0 {
            self.text_buf.drain(..consumed);
            if self.text_buf.capacity() > 64 * 1024 && self.text_buf.len() < 4096 {
                self.text_buf.shrink_to(4096);
            }
        }
        Ok(())
    }

    fn push_bytes_slow(&mut self, chunk: &[u8]) -> Result<()> {
        anyhow::ensure!(
            self.raw_bytes.len().saturating_add(chunk.len()) <= MAX_SSE_BUFFER_BYTES,
            "MCP SSE raw byte buffer exceeded {} bytes",
            MAX_SSE_BUFFER_BYTES
        );
        self.raw_bytes.extend_from_slice(chunk);
        let mut offset = 0usize;
        while offset < self.raw_bytes.len() {
            match std::str::from_utf8(&self.raw_bytes[offset..]) {
                Ok(valid) => {
                    Self::append_normalized_sse_text(
                        &mut self.text_buf,
                        &mut self.pending_cr,
                        valid,
                    )?;
                    offset = self.raw_bytes.len();
                    break;
                }
                Err(err) => {
                    let v = err.valid_up_to();
                    if v > 0 {
                        let valid = std::str::from_utf8(&self.raw_bytes[offset..offset + v])
                            .expect("valid UTF-8 prefix");
                        Self::append_normalized_sse_text(
                            &mut self.text_buf,
                            &mut self.pending_cr,
                            valid,
                        )?;
                        offset += v;
                    }
                    if let Some(bad_len) = err.error_len() {
                        Self::append_normalized_sse_text(
                            &mut self.text_buf,
                            &mut self.pending_cr,
                            "\u{FFFD}",
                        )?;
                        offset += bad_len;
                    } else {
                        break;
                    }
                }
            }
        }
        if offset > 0 {
            self.raw_bytes.drain(..offset);
            if self.raw_bytes.is_empty() && self.raw_bytes.capacity() > 64 * 1024 {
                self.raw_bytes.shrink_to(1024);
            }
        }
        Ok(())
    }
}

pub struct McpSseClient {
    config: McpServerConfig,
    http_post: reqwest::Client,
    post_url: String,
    startup_timeout: Duration,
    tool_timeout: Duration,
    next_id: Mutex<u64>,
    pending: SsePendingMap,
    stream_alive: Arc<AtomicBool>,
    reader_task: tokio::task::JoinHandle<()>,
}

impl Drop for McpSseClient {
    fn drop(&mut self) {
        self.reader_task.abort();
    }
}

impl McpSseClient {
    pub async fn connect(config: &McpServerConfig) -> Result<Self> {
        Self::connect_with_callbacks(config, McpClientCallbacks::default()).await
    }

    pub async fn connect_with_callbacks(
        config: &McpServerConfig,
        callbacks: McpClientCallbacks,
    ) -> Result<Self> {
        let sse_url = super::interpolate_mcp_env(config.url.trim(), &config.env);
        anyhow::ensure!(!sse_url.is_empty(), "MCP SSE URL must not be empty");
        let startup_timeout = Duration::from_secs(
            config
                .startup_timeout_sec
                .unwrap_or(MCP_REQUEST_TIMEOUT.as_secs())
                .clamp(1, 300),
        );
        let tool_timeout = Duration::from_secs(
            config
                .tool_timeout_sec
                .unwrap_or(MCP_REQUEST_TIMEOUT.as_secs())
                .clamp(1, 3600),
        );
        // Never set an overall request timeout on the long-lived SSE stream client.
        let sse_http = reqwest::Client::builder()
            .connect_timeout(startup_timeout)
            .build()?;
        let http_post = reqwest::Client::builder().timeout(tool_timeout).build()?;
        let headers = build_http_auth_headers(config, &sse_url).await;

        let mut req = sse_http
            .get(&sse_url)
            .header("Accept", "text/event-stream")
            .header("Cache-Control", "no-cache");
        for (k, v) in &headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = timeout(startup_timeout, req.send())
            .await
            .context("MCP SSE connection timed out")?
            .with_context(|| format!("Failed to open MCP SSE stream at '{sse_url}'"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            let body = super::read_bounded_http_text(resp, 64 * 1024)
                .await
                .unwrap_or_default();
            bail!(
                "MCP SSE returned 401 Unauthorized: OAuth authentication required ({})",
                body.chars().take(160).collect::<String>()
            );
        }
        if !status.is_success() {
            let body = super::read_bounded_http_text(resp, 64 * 1024)
                .await
                .unwrap_or_default();
            bail!(
                "MCP SSE returned HTTP {status}: {}",
                body.chars().take(240).collect::<String>()
            );
        }

        let pending: SsePendingMap = Arc::new(Mutex::new(HashMap::new()));
        let stream_alive = Arc::new(AtomicBool::new(true));
        let (endpoint_tx, endpoint_rx) = tokio::sync::oneshot::channel::<Result<String>>();
        let post_url_shared: Arc<tokio::sync::RwLock<Option<String>>> =
            Arc::new(tokio::sync::RwLock::new(None));

        let base_url = url::Url::parse(&sse_url)
            .with_context(|| format!("Invalid MCP SSE URL '{sse_url}'"))?;
        let pending_bg = pending.clone();
        let alive_bg = stream_alive.clone();
        let post_url_bg = post_url_shared.clone();
        let http_post_bg = http_post.clone();
        let config_bg = config.clone();
        let server_id_bg = config.id.clone();
        let callbacks_bg = callbacks;
        let msg_sem = Arc::new(tokio::sync::Semaphore::new(16));
        let mut byte_stream = resp.bytes_stream();

        let reader_task = tokio::spawn(async move {
            let mut endpoint_tx = Some(endpoint_tx);
            let mut frame_buf = SseFrameBuffer::default();

            enum FrameAction {
                Response(u64, Result<Value>),
                ServerMsg(Value),
            }

            let dispatch_frame = |frame: &str,
                                  base_url: &url::Url,
                                  endpoint_tx: &mut Option<
                tokio::sync::oneshot::Sender<Result<String>>,
            >| {
                let mut event_name = String::new();
                let mut data_lines = Vec::new();
                for line in frame.lines() {
                    if line.starts_with(':') || line.trim().is_empty() {
                        continue;
                    }
                    if let Some(ev) = line.strip_prefix("event:") {
                        event_name = ev.trim().to_string();
                    } else if let Some(d) = line.strip_prefix("data:") {
                        data_lines.push(d.strip_prefix(' ').unwrap_or(d).to_string());
                    }
                }
                let data = data_lines.join("\n").trim().to_string();
                if data.is_empty() || data == "[DONE]" {
                    return None::<FrameAction>;
                }
                let is_endpoint_event = event_name.eq_ignore_ascii_case("endpoint")
                    || (endpoint_tx.is_some() && !data.starts_with('{'));
                if is_endpoint_event {
                    if let Some(tx) = endpoint_tx.take() {
                        let resolved = validate_sse_endpoint(base_url, &data);
                        let _ = tx.send(resolved);
                    }
                    return None;
                }
                if let Ok(msg) = serde_json::from_str::<Value>(&data) {
                    if msg.get("method").is_some() {
                        return Some(FrameAction::ServerMsg(msg));
                    }
                    if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                        let res = if let Some(err) = msg.get("error") {
                            let text = err
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown MCP error");
                            Err(anyhow::anyhow!("MCP SSE returned error: {text}"))
                        } else {
                            Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                        };
                        return Some(FrameAction::Response(id, res));
                    }
                }
                None
            };

            while let Some(chunk_res) = byte_stream.next().await {
                match chunk_res {
                    Ok(chunk) => {
                        let mut actions = Vec::new();
                        if let Err(err) = frame_buf.push_chunk(&chunk, |frame| {
                            if let Some(act) = dispatch_frame(frame, &base_url, &mut endpoint_tx) {
                                actions.push(act);
                            }
                        }) {
                            if let Some(tx) = endpoint_tx.take() {
                                let _ = tx.send(Err(err));
                            }
                            break;
                        }
                        for act in actions {
                            match act {
                                FrameAction::Response(id, res) => {
                                    if let Some(tx) = pending_bg.lock().await.remove(&id) {
                                        let _ = tx.send(res);
                                    }
                                }
                                FrameAction::ServerMsg(msg) => {
                                    let Ok(permit) = Arc::clone(&msg_sem).try_acquire_owned()
                                    else {
                                        continue;
                                    };
                                    let srv_id = server_id_bg.clone();
                                    let cb = callbacks_bg.clone();
                                    let post_url_lock = post_url_bg.clone();
                                    let http_p = http_post_bg.clone();
                                    let cfg_clone = config_bg.clone();
                                    tokio::spawn(async move {
                                        let _permit = permit;
                                        if let Some(reply) = dispatch_mcp_server_message(
                                            &srv_id,
                                            &msg,
                                            tool_timeout,
                                            &cb,
                                        )
                                        .await
                                        {
                                            if let Some(url_str) =
                                                post_url_lock.read().await.as_deref()
                                            {
                                                let hdrs =
                                                    build_http_auth_headers(&cfg_clone, url_str)
                                                        .await;
                                                let mut req = http_p
                                                    .post(url_str)
                                                    .header("Content-Type", "application/json")
                                                    .header(
                                                        "Accept",
                                                        "application/json, text/event-stream",
                                                    );
                                                for (k, v) in &hdrs {
                                                    req = req.header(k.as_str(), v.as_str());
                                                }
                                                let _ = req.json(&reply).send().await;
                                            }
                                        }
                                    });
                                }
                            }
                        }
                    }
                    Err(err) => {
                        if let Some(tx) = endpoint_tx.take() {
                            let _ = tx.send(Err(anyhow::anyhow!("MCP SSE stream error: {err:#}")));
                        }
                        break;
                    }
                }
            }

            alive_bg.store(false, Ordering::Relaxed);
            if let Some(tx) = endpoint_tx.take() {
                let _ = tx.send(Err(anyhow::anyhow!(
                    "MCP SSE stream closed before sending endpoint event"
                )));
            }
            let mut guard = pending_bg.lock().await;
            for (_, tx) in guard.drain() {
                let _ = tx.send(Err(anyhow::anyhow!("MCP SSE stream closed unexpectedly")));
            }
        });

        let post_url = match timeout(startup_timeout, endpoint_rx).await {
            Ok(Ok(Ok(u))) => u,
            Ok(Ok(Err(e))) => {
                reader_task.abort();
                return Err(e);
            }
            Ok(Err(_)) => {
                reader_task.abort();
                bail!("MCP SSE endpoint channel closed unexpectedly");
            }
            Err(_) => {
                reader_task.abort();
                bail!("Timed out waiting for MCP SSE 'endpoint' event");
            }
        };
        *post_url_shared.write().await = Some(post_url.clone());

        let client = Self {
            config: config.clone(),
            http_post,
            post_url,
            startup_timeout,
            tool_timeout,
            next_id: Mutex::new(1),
            pending,
            stream_alive,
            reader_task,
        };
        client.initialize().await?;
        Ok(client)
    }

    async fn initialize(&self) -> Result<()> {
        let _ = self
            .request_with_timeout(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "elicitation": {}, "sampling": {} },
                    "clientInfo": {
                        "name": "codex-native",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
                self.startup_timeout,
            )
            .await
            .context("MCP SSE initialize handshake failed")?;
        let _ = self.notify("notifications/initialized", json!({})).await;
        Ok(())
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let hdrs = build_http_auth_headers(&self.config, &self.post_url).await;
        let mut req = self
            .http_post
            .post(&self.post_url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (k, v) in &hdrs {
            req = req.header(k.as_str(), v.as_str());
        }
        let _ = req.json(&payload).send().await;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.request_with_timeout(method, params, self.tool_timeout)
            .await
    }

    async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        req_timeout: Duration,
    ) -> Result<Value> {
        if !self.stream_alive.load(Ordering::Relaxed) {
            bail!("MCP SSE stream is closed");
        }
        let id = {
            let mut guard = self.next_id.lock().await;
            let cur = *guard;
            *guard += 1;
            cur
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.pending.lock().await.insert(id, tx);

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let hdrs = build_http_auth_headers(&self.config, &self.post_url).await;
        let mut req = self
            .http_post
            .post(&self.post_url)
            .timeout(req_timeout)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (k, v) in &hdrs {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = match req.json(&payload).send().await {
            Ok(resp) => resp,
            Err(err) => {
                self.pending.lock().await.remove(&id);
                return Err(err).with_context(|| format!("MCP SSE POST '{method}' failed"));
            }
        };
        let status = resp.status();
        let body = super::read_bounded_http_text(resp, 16 * 1024 * 1024)
            .await
            .unwrap_or_default();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.pending.lock().await.remove(&id);
            bail!(
                "MCP SSE '{method}' returned 401 Unauthorized: OAuth authentication required ({})",
                body.chars().take(160).collect::<String>()
            );
        }
        if !status.is_success() {
            self.pending.lock().await.remove(&id);
            bail!(
                "MCP SSE '{method}' returned {status}: {}",
                body.chars().take(240).collect::<String>()
            );
        }
        if !body.trim().is_empty() && (body.trim_start().starts_with('{') || body.contains("data:"))
        {
            self.pending.lock().await.remove(&id);
            return parse_jsonrpc_http_or_sse_body(&body, id, method);
        }

        match timeout(req_timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => {
                self.pending.lock().await.remove(&id);
                bail!("MCP SSE response channel closed for '{method}'")
            }
            Err(_) => {
                self.pending.lock().await.remove(&id);
                bail!("MCP SSE request '{method}' timed out")
            }
        }
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolDescriptor>> {
        const MAX_MCP_PAGES: usize = 64;
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("tools/list", params).await?;
            let (mut page_tools, next_cursor) = parse_tools_list_page(&res)?;
            all_tools.append(&mut page_tools);
            match next_cursor {
                Some(c) if seen.insert(c.clone()) => cursor = Some(c),
                _ => break,
            }
        }
        Ok(all_tools)
    }

    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<ToolExecutionOutput> {
        let res = self
            .request(
                "tools/call",
                json!({
                    "name": name,
                    "arguments": if arguments.is_null() { json!({}) } else { arguments },
                }),
            )
            .await?;
        parse_tool_call_result(name, &res)
    }

    pub async fn list_resources(&self) -> Result<Vec<McpResourceDescriptor>> {
        const MAX_MCP_PAGES: usize = 64;
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("resources/list", params).await?;
            let (mut page, next_cursor) = parse_resources_list_page(&res)?;
            all.append(&mut page);
            match next_cursor {
                Some(c) if seen.insert(c.clone()) => cursor = Some(c),
                _ => break,
            }
        }
        Ok(all)
    }

    pub async fn read_resource(&self, uri: &str) -> Result<Vec<McpResourceContent>> {
        let res = self
            .request("resources/read", json!({ "uri": uri }))
            .await?;
        parse_resource_read_result(&res)
    }

    pub async fn list_prompts(&self) -> Result<Vec<McpPromptDescriptor>> {
        const MAX_MCP_PAGES: usize = 64;
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("prompts/list", params).await?;
            let (mut page, next_cursor) = parse_prompts_list_page(&res)?;
            all.append(&mut page);
            match next_cursor {
                Some(c) if seen.insert(c.clone()) => cursor = Some(c),
                _ => break,
            }
        }
        Ok(all)
    }

    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: HashMap<String, String>,
    ) -> Result<(Option<String>, Vec<McpPromptMessage>)> {
        let res = self
            .request(
                "prompts/get",
                json!({
                    "name": name,
                    "arguments": arguments,
                }),
            )
            .await?;
        parse_prompt_get_result(&res)
    }
}

fn validate_sse_endpoint(base_url: &reqwest::Url, raw_endpoint: &str) -> Result<String> {
    let resolved = base_url
        .join(raw_endpoint.trim())
        .with_context(|| format!("Invalid SSE endpoint '{raw_endpoint}'"))?;
    anyhow::ensure!(
        matches!(resolved.scheme(), "http" | "https"),
        "MCP SSE endpoint must use http/https (got '{}')",
        resolved.scheme()
    );
    anyhow::ensure!(
        resolved.origin() == base_url.origin(),
        "MCP SSE endpoint origin mismatch: '{}' != '{}'",
        resolved.origin().ascii_serialization(),
        base_url.origin().ascii_serialization()
    );
    Ok(resolved.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_frame_buffer_handles_split_crlf_and_multibyte_utf8() {
        let mut buf = SseFrameBuffer::default();
        let mut frames = Vec::new();
        // Split both UTF-8 ("你好") and "\r\n" right across chunk boundary.
        let part1 = b"event: message\r\ndata: \xe4\xbd";
        let part2 = b"\xa0\xe5\xa5\xbd\r";
        let part3 = b"\nid: 1\r\n\r\ndata: second\n\n";

        buf.push_chunk(part1, |f| frames.push(f.to_string()))
            .unwrap();
        buf.push_chunk(part2, |f| frames.push(f.to_string()))
            .unwrap();
        assert!(
            frames.is_empty(),
            "split CRLF must not emit premature frame"
        );

        buf.push_chunk(part3, |f| frames.push(f.to_string()))
            .unwrap();
        assert_eq!(
            frames,
            vec![
                "event: message\ndata: 你好\nid: 1".to_string(),
                "data: second".to_string()
            ]
        );
    }

    #[test]
    fn sse_frame_buffer_rejects_oversized_payload() {
        let mut buf = SseFrameBuffer::default();
        let big = vec![b'a'; MAX_SSE_BUFFER_BYTES + 1];
        let err = buf.push_chunk(&big, |_| {}).unwrap_err();
        assert!(format!("{err:#}").contains("exceeded"));
    }

    #[test]
    fn validate_sse_endpoint_enforces_same_origin() {
        let base = reqwest::Url::parse("https://mcp.example.com:8443/sse").unwrap();
        assert_eq!(
            validate_sse_endpoint(&base, "/messages?sid=abc").unwrap(),
            "https://mcp.example.com:8443/messages?sid=abc"
        );
        assert!(validate_sse_endpoint(&base, "https://evil.example/steal").is_err());
        assert!(validate_sse_endpoint(&base, "http://mcp.example.com:8443/messages").is_err());
        assert!(validate_sse_endpoint(&base, "http://127.0.0.1:9000/messages").is_err());
    }
}
