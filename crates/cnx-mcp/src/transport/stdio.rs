use super::dispatch_mcp_server_message;
use crate::protocol::*;
use anyhow::{bail, Context, Result};
use cnx_protocol::tool::ToolExecutionOutput;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio::time::{timeout, Instant};

struct TransportInner {
    reader: BufReader<Box<dyn AsyncRead + Unpin + Send>>,
    writer: Box<dyn AsyncWrite + Unpin + Send>,
    next_id: u64,
    _child: Option<Child>,
}

enum StdioRequestError {
    Transport(anyhow::Error),
    Protocol(anyhow::Error),
}

type SpawnedStdioTransport = (
    BufReader<Box<dyn AsyncRead + Unpin + Send>>,
    Box<dyn AsyncWrite + Unpin + Send>,
    Child,
);

pub(crate) fn is_allowed_stdio_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "PATH"
            | "HOME"
            | "USER"
            | "USERNAME"
            | "LOGNAME"
            | "SHELL"
            | "LANG"
            | "LC_ALL"
            | "LC_CTYPE"
            | "TMPDIR"
            | "TEMP"
            | "TMP"
            | "TERM"
            | "SYSTEMROOT"
            | "SYSTEMDRIVE"
            | "WINDIR"
            | "COMSPEC"
            | "PATHEXT"
            | "APPDATA"
            | "LOCALAPPDATA"
            | "USERPROFILE"
            | "HOMEDRIVE"
            | "HOMEPATH"
            | "PROGRAMFILES"
            | "PROGRAMFILES(X86)"
            | "PROGRAMW6432"
            | "PROGRAMDATA"
            | "COMMONPROGRAMFILES"
            | "COMMONPROGRAMFILES(X86)"
            | "COMMONPROGRAMW6432"
            | "NUMBER_OF_PROCESSORS"
            | "PROCESSOR_ARCHITECTURE"
            | "OS"
            | "HTTP_PROXY"
            | "HTTPS_PROXY"
            | "ALL_PROXY"
            | "NO_PROXY"
            | "SSL_CERT_FILE"
            | "SSL_CERT_DIR"
            | "NODE_EXTRA_CA_CERTS"
            | "PLAYWRIGHT_BROWSERS_PATH"
            | "NPM_CONFIG_CACHE"
    ) || upper.starts_with("XDG_")
}

fn build_platform_stdio_command(
    program: &str,
    args: &[String],
    config_env: &std::collections::HashMap<String, String>,
) -> Command {
    #[cfg(windows)]
    {
        let trimmed = program.trim();
        let has_sep = trimmed.contains('\\') || trimmed.contains('/');
        let has_ext = std::path::Path::new(trimmed).extension().is_some();
        if !has_sep && !has_ext {
            let path_os = config_env
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
                .map(|(_, v)| std::ffi::OsString::from(v))
                .or_else(|| std::env::var_os("PATH"));
            let pathext_raw = config_env
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("PATHEXT"))
                .map(|(_, v)| v.clone())
                .or_else(|| std::env::var_os("PATHEXT").map(|v| v.to_string_lossy().into_owned()))
                .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_string());
            let exts: Vec<String> = pathext_raw
                .split(';')
                .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|e| !e.is_empty())
                .collect();
            if let Some(path_val) = path_os {
                if let Some(resolved) = std::env::split_paths(&path_val).find_map(|dir| {
                    for ext in &exts {
                        let cand = dir.join(format!("{trimmed}.{ext}"));
                        if cand.is_file() {
                            return Some(cand);
                        }
                    }
                    None
                }) {
                    // Delegate directly to std/tokio `Command::new(resolved).args(args)` so Rust's
                    // CVE-2024-24576-hardened Windows batch argument escaper protects `.cmd`/`.bat`.
                    let mut cmd = Command::new(resolved);
                    cmd.args(args);
                    return cmd;
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = config_env;
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd
}

fn resolve_effective_stdio_program(raw_command: &str) -> String {
    let trimmed = raw_command.trim();
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "cua-driver" | "cua-driver.exe"
    ) {
        if let Some(resolved) = cnx_protocol::cua_env::resolve_cua_driver_binary_path() {
            return resolved.display().to_string();
        }
    }
    trimmed.to_string()
}

fn spawn_stdio_process(
    config: &McpServerConfig,
    stderr_tail: Arc<std::sync::Mutex<String>>,
) -> Result<SpawnedStdioTransport> {
    if let Ok(mut guard) = stderr_tail.lock() {
        guard.clear();
    }
    if config
        .args
        .iter()
        .any(|a| a.chars().any(|c| matches!(c, '\r' | '\n' | '\0')))
    {
        bail!(
            "MCP server '{}' args contain invalid control characters",
            config.name
        );
    }
    let effective_cmd = resolve_effective_stdio_program(&config.command);
    let mut cmd = build_platform_stdio_command(&effective_cmd, &config.args, &config.env);
    cnx_protocol::process::hide_std_console_window(cmd.as_std_mut());
    cmd.env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);

    for (key, val) in std::env::vars_os() {
        let k = key.to_string_lossy();
        if is_allowed_stdio_env_key(&k) {
            cmd.env(key, val);
        }
    }
    cmd.envs(&config.env);

    if let Some(cwd) = config
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cmd.current_dir(cwd);
    }
    for var in &config.env_vars {
        let key = var.trim();
        if !key.is_empty() && !config.env.contains_key(key) {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }
    }

    let mut child = cmd.spawn().with_context(|| {
        format!(
            "Failed to spawn MCP server '{}' ({} {})",
            config.name,
            config.command,
            config.args.join(" ")
        )
    })?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("MCP child stdin unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("MCP child stdout unavailable"))?;
    if let Some(mut stderr) = child.stderr.take() {
        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        if let Ok(mut guard) = stderr_tail.lock() {
                            guard.push_str(&chunk);
                            const MAX_TAIL: usize = 4096;
                            if guard.len() > MAX_TAIL {
                                let mut start = guard.len() - MAX_TAIL;
                                while start < guard.len() && !guard.is_char_boundary(start) {
                                    start += 1;
                                }
                                *guard = guard[start..].to_string();
                            }
                        }
                    }
                }
            }
        });
    }

    Ok((BufReader::new(Box::new(stdout)), Box::new(stdin), child))
}

fn format_stderr_tail(stderr_tail: &Arc<std::sync::Mutex<String>>) -> String {
    let tail = stderr_tail
        .lock()
        .map(|g| g.trim().to_string())
        .unwrap_or_default();
    if tail.is_empty() {
        String::new()
    } else {
        format!(" | stderr: {tail}")
    }
}

const MAX_STDIO_LINE_BYTES: usize = 16 * 1024 * 1024;
const MAX_MCP_PAGES: usize = 64;

async fn read_jsonrpc_line_bounded(
    reader: &mut BufReader<Box<dyn AsyncRead + Unpin + Send>>,
) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let avail = reader.fill_buf().await?;
        if avail.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let chunk_len = pos + 1;
            if buf.len().saturating_add(chunk_len) > MAX_STDIO_LINE_BYTES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "MCP stdio JSON-RPC line exceeded 16 MiB limit",
                ));
            }
            buf.extend_from_slice(&avail[..chunk_len]);
            reader.consume(chunk_len);
            return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
        }
        if buf.len().saturating_add(avail.len()) > MAX_STDIO_LINE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "MCP stdio JSON-RPC line exceeded 16 MiB limit",
            ));
        }
        buf.extend_from_slice(avail);
        let consumed = avail.len();
        reader.consume(consumed);
    }
}

async fn send_stdio_request_locked(
    inner: &mut TransportInner,
    stderr_tail: &Arc<std::sync::Mutex<String>>,
    server_id: &str,
    callbacks: &McpClientCallbacks,
    method: &str,
    params: Value,
    req_timeout: Duration,
) -> std::result::Result<Value, StdioRequestError> {
    let id = inner.next_id;
    inner.next_id += 1;

    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let line = format!("{payload}\n");
    let write_timeout = req_timeout.min(Duration::from_secs(15));
    match timeout(write_timeout, async {
        inner.writer.write_all(line.as_bytes()).await?;
        inner.writer.flush().await
    })
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            return Err(StdioRequestError::Transport(anyhow::anyhow!(
                "Failed to send MCP request '{method}': {err:#}{}",
                format_stderr_tail(stderr_tail)
            )));
        }
        Err(_) => {
            return Err(StdioRequestError::Transport(anyhow::anyhow!(
                "Timed out writing MCP request '{method}'{}",
                format_stderr_tail(stderr_tail)
            )));
        }
    }

    let deadline = Instant::now() + req_timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(StdioRequestError::Protocol(anyhow::anyhow!(
                "MCP request '{method}' timed out{}",
                format_stderr_tail(stderr_tail)
            )));
        }
        let read_res = match timeout(remaining, read_jsonrpc_line_bounded(&mut inner.reader)).await
        {
            Ok(res) => res,
            Err(_) => {
                return Err(StdioRequestError::Protocol(anyhow::anyhow!(
                    "MCP request '{method}' timed out{}",
                    format_stderr_tail(stderr_tail)
                )));
            }
        };
        let Some(raw) = (match read_res {
            Ok(opt) => opt,
            Err(err) => {
                return Err(StdioRequestError::Transport(anyhow::anyhow!(
                    "MCP server stdout read error during '{method}': {err:#}{}",
                    format_stderr_tail(stderr_tail)
                )));
            }
        }) else {
            return Err(StdioRequestError::Transport(anyhow::anyhow!(
                "MCP server closed stdout unexpectedly during '{method}'{}",
                format_stderr_tail(stderr_tail)
            )));
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        // Handle server-initiated MCP requests (`elicitation/create`, `sampling/createMessage`)
        // and server notifications (`notifications/*/list_changed`) arriving mid-call.
        if msg.get("method").is_some() {
            if let Some(reply_payload) =
                dispatch_mcp_server_message(server_id, &msg, remaining, callbacks).await
            {
                let reply_line = format!("{reply_payload}\n");
                let _ = inner.writer.write_all(reply_line.as_bytes()).await;
                let _ = inner.writer.flush().await;
            }
            continue;
        }
        if msg.get("id").and_then(Value::as_u64) == Some(id) {
            if let Some(error) = msg.get("error") {
                let text = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown MCP error");
                return Err(StdioRequestError::Protocol(anyhow::anyhow!(
                    "MCP '{method}' returned error: {text}"
                )));
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

pub struct McpStdioClient {
    inner: Mutex<TransportInner>,
    startup_timeout: Duration,
    tool_timeout: Duration,
    stderr_tail: Arc<std::sync::Mutex<String>>,
    config: Option<McpServerConfig>,
    server_id: String,
    callbacks: McpClientCallbacks,
    exited: AtomicBool,
}

#[cfg(unix)]
impl Drop for TransportInner {
    fn drop(&mut self) {
        if let Some(child) = self._child.as_ref() {
            if let Some(pid) = child.id() {
                unsafe {
                    libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
                }
            }
        }
    }
}

impl McpStdioClient {
    pub async fn spawn(config: &McpServerConfig) -> Result<Self> {
        Self::spawn_with_callbacks(config, McpClientCallbacks::default()).await
    }

    pub async fn spawn_with_elicitation(
        config: &McpServerConfig,
        elicitation_tx: Option<tokio::sync::mpsc::Sender<McpElicitationRequest>>,
    ) -> Result<Self> {
        Self::spawn_with_callbacks(
            config,
            McpClientCallbacks {
                elicitation_tx,
                ..Default::default()
            },
        )
        .await
    }

    pub async fn spawn_with_callbacks(
        config: &McpServerConfig,
        callbacks: McpClientCallbacks,
    ) -> Result<Self> {
        let stderr_tail = Arc::new(std::sync::Mutex::new(String::new()));
        let (reader, writer, child) = spawn_stdio_process(config, stderr_tail.clone())?;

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

        let client = Self {
            inner: Mutex::new(TransportInner {
                reader,
                writer,
                next_id: 1,
                _child: Some(child),
            }),
            startup_timeout,
            tool_timeout,
            stderr_tail,
            config: Some(config.clone()),
            server_id: config.id.clone(),
            callbacks,
            exited: AtomicBool::new(false),
        };
        client.initialize().await?;
        Ok(client)
    }

    pub async fn from_streams_and_init(
        reader: Box<dyn AsyncRead + Unpin + Send>,
        writer: Box<dyn AsyncWrite + Unpin + Send>,
    ) -> Result<Self> {
        let client = Self {
            inner: Mutex::new(TransportInner {
                reader: BufReader::new(reader),
                writer,
                next_id: 1,
                _child: None,
            }),
            startup_timeout: MCP_REQUEST_TIMEOUT,
            tool_timeout: MCP_REQUEST_TIMEOUT,
            stderr_tail: Arc::new(std::sync::Mutex::new(String::new())),
            config: None,
            server_id: "stdio-test".into(),
            callbacks: McpClientCallbacks::default(),
            exited: AtomicBool::new(false),
        };
        client.initialize().await?;
        Ok(client)
    }

    pub(crate) fn format_stderr_suffix(&self) -> String {
        format_stderr_tail(&self.stderr_tail)
    }

    pub fn stderr_tail(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Non-blocking check returning true when the underlying stdio child process has exited.
    pub fn is_child_exited(&self) -> bool {
        if self.exited.load(Ordering::Relaxed) {
            return true;
        }
        if let Ok(mut inner) = self.inner.try_lock() {
            if let Some(child) = inner._child.as_mut() {
                if let Ok(Some(_)) = child.try_wait() {
                    self.exited.store(true, Ordering::Relaxed);
                    return true;
                }
            }
        }
        false
    }

    async fn reconnect_locked(&self, inner: &mut TransportInner) -> Result<()> {
        let Some(cfg) = &self.config else {
            bail!("MCP stdio client cannot reconnect without launch config");
        };
        let (reader, writer, child) = spawn_stdio_process(cfg, self.stderr_tail.clone())?;
        inner.reader = reader;
        inner.writer = writer;
        inner._child = Some(child);
        inner.next_id = 1;

        if let Err(err) = send_stdio_request_locked(
            inner,
            &self.stderr_tail,
            &self.server_id,
            &self.callbacks,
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
        {
            let err = match err {
                StdioRequestError::Transport(e) | StdioRequestError::Protocol(e) => e,
            };
            tokio::time::sleep(Duration::from_millis(25)).await;
            self.exited.store(true, Ordering::Relaxed);
            bail!(
                "MCP initialize handshake failed: {err:#}{}",
                self.format_stderr_suffix()
            );
        }

        let notify_line = format!(
            "{}\n",
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized",
                "params": {},
            })
        );
        inner.writer.write_all(notify_line.as_bytes()).await?;
        inner.writer.flush().await?;
        self.exited.store(false, Ordering::Relaxed);
        Ok(())
    }

    async fn initialize(&self) -> Result<()> {
        if let Err(err) = self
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
        {
            // Give stderr reader a tiny slice to flush trailing lines on early crash.
            tokio::time::sleep(Duration::from_millis(25)).await;
            let suffix = self.format_stderr_suffix();
            bail!("MCP initialize handshake failed: {err:#}{suffix}");
        }

        self.notify("notifications/initialized", json!({})).await?;
        Ok(())
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let mut inner = self.inner.lock().await;
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let line = format!("{payload}\n");
        inner.writer.write_all(line.as_bytes()).await?;
        inner.writer.flush().await?;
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
        let mut inner = self.inner.lock().await;
        let child_dead = self.exited.load(Ordering::Relaxed)
            || inner
                ._child
                .as_mut()
                .and_then(|c| c.try_wait().ok().flatten())
                .is_some();
        if child_dead {
            self.exited.store(true, Ordering::Relaxed);
            if method != "initialize" && self.config.is_some() {
                self.reconnect_locked(&mut inner).await?;
            }
        }

        match send_stdio_request_locked(
            &mut inner,
            &self.stderr_tail,
            &self.server_id,
            &self.callbacks,
            method,
            params.clone(),
            req_timeout,
        )
        .await
        {
            Ok(res) => Ok(res),
            Err(StdioRequestError::Protocol(err)) => Err(err),
            Err(StdioRequestError::Transport(first_err)) => {
                self.exited.store(true, Ordering::Relaxed);
                if method != "initialize" && self.config.is_some() {
                    if let Err(reconnect_err) = self.reconnect_locked(&mut inner).await {
                        bail!("{first_err:#} | reconnect failed: {reconnect_err:#}");
                    }
                    match send_stdio_request_locked(
                        &mut inner,
                        &self.stderr_tail,
                        &self.server_id,
                        &self.callbacks,
                        method,
                        params,
                        req_timeout,
                    )
                    .await
                    {
                        Ok(res) => return Ok(res),
                        Err(StdioRequestError::Transport(err)) => {
                            self.exited.store(true, Ordering::Relaxed);
                            return Err(err);
                        }
                        Err(StdioRequestError::Protocol(err)) => return Err(err),
                    }
                }
                Err(first_err)
            }
        }
    }

    pub async fn list_tools(&self) -> Result<Vec<McpToolDescriptor>> {
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = std::collections::HashSet::new();

        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("tools/list", params).await?;
            let (mut page_tools, next_cursor) = parse_tools_list_page(&res)?;
            all_tools.append(&mut page_tools);
            match next_cursor {
                Some(c) if seen_cursors.insert(c.clone()) => cursor = Some(c),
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
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = std::collections::HashSet::new();
        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("resources/list", params).await?;
            let (mut page, next_cursor) = parse_resources_list_page(&res)?;
            all.append(&mut page);
            match next_cursor {
                Some(c) if seen_cursors.insert(c.clone()) => cursor = Some(c),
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
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = std::collections::HashSet::new();
        for _ in 0..MAX_MCP_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.request("prompts/list", params).await?;
            let (mut page, next_cursor) = parse_prompts_list_page(&res)?;
            all.append(&mut page);
            match next_cursor {
                Some(c) if seen_cursors.insert(c.clone()) => cursor = Some(c),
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
