//! Native Language Server Protocol (LSP) client and workspace manager.
//!
//! Spawns language servers lazily over stdio using standard `Content-Length` JSON-RPC 2.0
//! framing and exposes go-to-definition, find-references, hover, diagnostics, symbol queries,
//! and semantic rename without requiring an external IDE.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex};

const LSP_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_LSP_FRAME_BYTES: usize = 32 * 1024 * 1024;
const MAX_LSP_HEADERS: usize = 64;
const MAX_LSP_HEADER_LINE_BYTES: usize = 8 * 1024;

fn canonicalize_diag_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspLocation {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnostic {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub severity: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspSymbol {
    pub name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    pub col: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerStatus {
    pub language: String,
    pub command: String,
    pub available: bool,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspRenameResult {
    pub files_changed: Vec<String>,
    pub edits_count: usize,
    pub applied: bool,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LspServerSpec {
    language_id: &'static str,
    commands: &'static [(&'static str, &'static [&'static str])],
}

pub fn detect_language_for_path(path: &Path) -> Option<&'static str> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some("rust"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "py" | "pyi" => Some("python"),
        "go" => Some("go"),
        "c" | "h" => Some("c"),
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => Some("cpp"),
        _ => None,
    }
}

fn server_spec_for_language(language_id: &str) -> Option<LspServerSpec> {
    match language_id {
        "rust" => Some(LspServerSpec {
            language_id: "rust",
            commands: &[("rust-analyzer", &[])],
        }),
        "typescript" | "javascript" => Some(LspServerSpec {
            language_id: "typescript",
            commands: &[("typescript-language-server", &["--stdio"])],
        }),
        "python" => Some(LspServerSpec {
            language_id: "python",
            commands: &[("pyright-langserver", &["--stdio"]), ("pylsp", &[])],
        }),
        "go" => Some(LspServerSpec {
            language_id: "go",
            commands: &[("gopls", &[])],
        }),
        "c" | "cpp" => Some(LspServerSpec {
            language_id: "cpp",
            commands: &[("clangd", &[])],
        }),
        _ => None,
    }
}

fn find_command_in_path(bin: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file())
}

fn resolve_server_command(spec: &LspServerSpec) -> Option<(&'static str, &'static [&'static str])> {
    for &(bin, args) in spec.commands {
        if find_command_in_path(bin) {
            return Some((bin, args));
        }
    }
    None
}

pub fn path_to_file_uri(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw_str = abs.to_string_lossy();
    let normalized = if let Some(unc) = raw_str.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(stripped) = raw_str.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        raw_str.into_owned()
    };
    let raw = normalized.replace('\\', "/");
    let encoded: String = raw
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = if cfg!(windows)
        && rest.as_bytes().first() == Some(&b'/')
        && rest.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic)
        && rest.as_bytes().get(2) == Some(&b':')
    {
        &rest[1..]
    } else {
        rest
    };
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'%' && idx + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[idx + 1..idx + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    idx += 3;
                    continue;
                }
            }
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

pub fn encode_lsp_frame(payload: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&body);
    out
}

pub fn try_decode_lsp_frame(buffer: &mut Vec<u8>) -> Result<Option<Value>> {
    let header_end = buffer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| (pos, 4usize))
        .or_else(|| {
            buffer
                .windows(2)
                .position(|w| w == b"\n\n")
                .map(|pos| (pos, 2usize))
        });

    let Some((header_pos, sep_len)) = header_end else {
        anyhow::ensure!(
            buffer.len() <= MAX_LSP_HEADER_LINE_BYTES * 4,
            "LSP frame header exceeds maximum allowed size"
        );
        return Ok(None);
    };
    let header_str =
        std::str::from_utf8(&buffer[..header_pos]).context("Invalid UTF-8 in LSP frame header")?;
    let mut content_length: Option<usize> = None;
    for (header_idx, line) in header_str.lines().enumerate() {
        anyhow::ensure!(
            header_idx < MAX_LSP_HEADERS && line.len() <= MAX_LSP_HEADER_LINE_BYTES,
            "LSP frame headers exceed limits"
        );
        if let Some((name, val)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("Content-Length") {
                content_length = val.trim().parse::<usize>().ok();
            }
        }
    }
    let len = content_length.context("LSP frame missing Content-Length header")?;
    anyhow::ensure!(
        len <= MAX_LSP_FRAME_BYTES,
        "LSP frame Content-Length ({len} bytes) exceeds 32 MiB limit"
    );
    let body_start = header_pos + sep_len;
    if buffer.len() < body_start + len {
        return Ok(None);
    }
    let body = buffer[body_start..body_start + len].to_vec();
    buffer.drain(..body_start + len);
    let value: Value = serde_json::from_slice(&body).context("Invalid JSON in LSP frame")?;
    Ok(Some(value))
}

struct LspClient {
    language: String,
    #[allow(dead_code)]
    command: String,
    workspace_dir: PathBuf,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value>>>>>,
    opened_docs: Arc<Mutex<HashMap<PathBuf, i64>>>,
    #[allow(dead_code)]
    diagnostics_store: Arc<StdMutex<HashMap<PathBuf, Vec<LspDiagnostic>>>>,
    next_id: AtomicI64,
    alive: Arc<AtomicBool>,
    child: StdMutex<Option<Child>>,
    reader_task: StdMutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if let Ok(mut guard) = self.reader_task.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.start_kill();
            }
        }
    }
}

impl LspClient {
    fn is_alive(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        if let Ok(mut guard) = self.child.lock() {
            if let Some(child) = guard.as_mut() {
                if let Ok(Some(_)) = child.try_wait() {
                    self.alive.store(false, Ordering::Release);
                    return false;
                }
            }
        }
        true
    }

    async fn spawn(
        language: String,
        bin: &str,
        args: &[&str],
        workspace_dir: PathBuf,
        diagnostics_store: Arc<StdMutex<HashMap<PathBuf, Vec<LspDiagnostic>>>>,
    ) -> Result<Self> {
        let mut cmd = Command::new(bin);
        cnx_protocol::process::hide_std_console_window(cmd.as_std_mut());
        cmd.args(args)
            .current_dir(&workspace_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn LSP server '{bin}'"))?;
        let stdin = child
            .stdin
            .take()
            .context("LSP child process has no stdin")?;
        let stdout = child
            .stdout
            .take()
            .context("LSP child process has no stdout")?;

        let stdin = Arc::new(Mutex::new(stdin));
        let alive = Arc::new(AtomicBool::new(true));
        let pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_reader = Arc::clone(&pending);
        let diag_reader = Arc::clone(&diagnostics_store);
        let stdin_reader = Arc::clone(&stdin);
        let alive_reader = Arc::clone(&alive);
        let ws_reader = workspace_dir.clone();
        let canon_ws_reader =
            std::fs::canonicalize(&ws_reader).unwrap_or_else(|_| ws_reader.clone());

        type PendingLspRequests = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value>>>>>;
        let reader_handle = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let fail_all_pending =
                |msg: &'static str, pending: &PendingLspRequests, alive: &Arc<AtomicBool>| {
                    alive.store(false, Ordering::Release);
                    let pending = Arc::clone(pending);
                    async move {
                        let mut guard = pending.lock().await;
                        for (_, tx) in guard.drain() {
                            let _ = tx.send(Err(anyhow::anyhow!(msg)));
                        }
                    }
                };
            loop {
                let mut content_length: Option<usize> = None;
                let mut line = String::new();
                let mut header_count = 0usize;
                loop {
                    line.clear();
                    match reader.read_line(&mut line).await {
                        Ok(0) | Err(_) => {
                            fail_all_pending("LSP stdout closed", &pending_reader, &alive_reader)
                                .await;
                            return;
                        }
                        Ok(_) => {
                            if line.len() > MAX_LSP_HEADER_LINE_BYTES
                                || header_count >= MAX_LSP_HEADERS
                            {
                                fail_all_pending(
                                    "LSP header exceeded size limit",
                                    &pending_reader,
                                    &alive_reader,
                                )
                                .await;
                                return;
                            }
                            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                            if trimmed.is_empty() {
                                break;
                            }
                            header_count += 1;
                            if let Some((k, v)) = trimmed.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("Content-Length") {
                                    content_length = v.trim().parse::<usize>().ok();
                                }
                            }
                        }
                    }
                }
                let Some(len) = content_length else {
                    continue;
                };
                if len > MAX_LSP_FRAME_BYTES {
                    fail_all_pending(
                        "LSP Content-Length exceeded 32 MiB limit",
                        &pending_reader,
                        &alive_reader,
                    )
                    .await;
                    return;
                }
                let mut buf = vec![0u8; len];
                if reader.read_exact(&mut buf).await.is_err() {
                    fail_all_pending("LSP frame read error", &pending_reader, &alive_reader).await;
                    return;
                }
                let Ok(msg) = serde_json::from_slice::<Value>(&buf) else {
                    continue;
                };

                if let Some(method) = msg.get("method").and_then(Value::as_str) {
                    if let Some(req_id) = msg.get("id").filter(|v| !v.is_null()).cloned() {
                        // Server-initiated JSON-RPC request: reply cleanly so servers never stall.
                        let result = if method == "workspace/configuration" {
                            let count = msg
                                .pointer("/params/items")
                                .and_then(Value::as_array)
                                .map(|a| a.len())
                                .unwrap_or(0);
                            Value::Array(vec![Value::Null; count])
                        } else {
                            Value::Null
                        };
                        let reply = json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": result,
                        });
                        let bytes = encode_lsp_frame(&reply);
                        let stdin_reply = Arc::clone(&stdin_reader);
                        tokio::spawn(async move {
                            let mut guard = stdin_reply.lock().await;
                            let _ = guard.write_all(&bytes).await;
                            let _ = guard.flush().await;
                        });
                        continue;
                    }
                    if method == "textDocument/publishDiagnostics" {
                        if let Some(params) = msg.get("params") {
                            handle_publish_diagnostics(
                                params,
                                &ws_reader,
                                &canon_ws_reader,
                                &diag_reader,
                            );
                        }
                    }
                    continue;
                }

                if let Some(id) = msg.get("id").and_then(Value::as_i64) {
                    if let Some(tx) = pending_reader.lock().await.remove(&id) {
                        if let Some(err) = msg.get("error") {
                            let err_msg = err
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("LSP error")
                                .to_string();
                            let _ = tx.send(Err(anyhow::anyhow!("LSP error: {err_msg}")));
                        } else {
                            let _ = tx.send(Ok(msg.get("result").cloned().unwrap_or(Value::Null)));
                        }
                    }
                }
            }
        });

        let client = Self {
            language,
            command: bin.to_string(),
            workspace_dir,
            stdin,
            pending,
            opened_docs: Arc::new(Mutex::new(HashMap::new())),
            diagnostics_store,
            next_id: AtomicI64::new(1),
            alive,
            child: StdMutex::new(Some(child)),
            reader_task: StdMutex::new(Some(reader_handle)),
        };
        client.initialize().await?;
        Ok(client)
    }

    async fn send_frame(&self, payload: &Value) -> Result<()> {
        let bytes = encode_lsp_frame(payload);
        let mut stdin = self.stdin.lock().await;
        if let Err(err) = stdin.write_all(&bytes).await {
            self.alive.store(false, Ordering::Release);
            return Err(err.into());
        }
        if let Err(err) = stdin.flush().await {
            self.alive.store(false, Ordering::Release);
            return Err(err.into());
        }
        Ok(())
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send_frame(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
        .await
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        if let Err(err) = self
            .send_frame(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            }))
            .await
        {
            self.pending.lock().await.remove(&id);
            return Err(err);
        }
        match tokio::time::timeout(LSP_REQUEST_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => {
                self.pending.lock().await.remove(&id);
                bail!("LSP response channel closed for '{method}'")
            }
            Err(_) => {
                self.pending.lock().await.remove(&id);
                bail!("LSP request '{method}' timed out")
            }
        }
    }

    async fn initialize(&self) -> Result<()> {
        let root_uri = path_to_file_uri(&self.workspace_dir);
        let _ = self
            .request(
                "initialize",
                json!({
                    "processId": std::process::id(),
                    "rootUri": root_uri,
                    "workspaceFolders": [{
                        "uri": root_uri,
                        "name": self.workspace_dir.file_name().and_then(|s| s.to_str()).unwrap_or("workspace"),
                    }],
                    "capabilities": {
                        "textDocument": {
                            "synchronization": { "didSave": true },
                            "hover": { "contentFormat": ["markdown", "plaintext"] },
                            "definition": { "linkSupport": true },
                            "references": {},
                            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                            "rename": { "prepareSupport": false },
                            "publishDiagnostics": {}
                        },
                        "workspace": { "symbol": {} }
                    }
                }),
            )
            .await?;
        self.notify("notifications/initialized", json!({})).await?;
        Ok(())
    }

    async fn ensure_document_opened(&self, abs_path: &Path) -> Result<()> {
        let canon = std::fs::canonicalize(abs_path).unwrap_or_else(|_| abs_path.to_path_buf());
        {
            let opened = self.opened_docs.lock().await;
            if opened.contains_key(&canon) {
                return Ok(());
            }
        }
        let text = tokio::fs::read_to_string(&canon)
            .await
            .with_context(|| format!("Failed to read file for LSP: {}", canon.display()))?;
        let lang = detect_language_for_path(&canon).unwrap_or(&self.language);
        let uri = path_to_file_uri(&canon);
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": lang,
                    "version": 1,
                    "text": text,
                }
            }),
        )
        .await?;
        self.opened_docs.lock().await.insert(canon, 1);
        Ok(())
    }

    async fn refresh_document(&self, abs_path: &Path) -> Result<()> {
        let canon = std::fs::canonicalize(abs_path).unwrap_or_else(|_| abs_path.to_path_buf());
        let next_version = {
            let mut opened = self.opened_docs.lock().await;
            if let Some(ver) = opened.get_mut(&canon) {
                *ver += 1;
                Some(*ver)
            } else {
                None
            }
        };
        let Some(version) = next_version else {
            return self.ensure_document_opened(&canon).await;
        };
        let text = tokio::fs::read_to_string(&canon)
            .await
            .with_context(|| format!("Failed to read file for LSP refresh: {}", canon.display()))?;
        let uri = path_to_file_uri(&canon);
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {
                    "uri": uri,
                    "version": version,
                },
                "contentChanges": [{ "text": text }],
            }),
        )
        .await?;
        Ok(())
    }
}

fn handle_publish_diagnostics(
    params: &Value,
    workspace_dir: &Path,
    canon_workspace_dir: &Path,
    store: &Arc<StdMutex<HashMap<PathBuf, Vec<LspDiagnostic>>>>,
) {
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return;
    };
    let Some(path) = file_uri_to_path(uri) else {
        return;
    };
    let mut cache = HashMap::new();
    let rel = rel_path_string_with_cache(workspace_dir, canon_workspace_dir, &path, &mut cache);
    let mut parsed = Vec::new();
    if let Some(items) = params.get("diagnostics").and_then(Value::as_array) {
        for item in items.iter().take(100) {
            let range = item.get("range");
            let line = range
                .and_then(|r| r.get("start"))
                .and_then(|s| s.get("line"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32
                + 1;
            let col = range
                .and_then(|r| r.get("start"))
                .and_then(|s| s.get("character"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32
                + 1;
            let severity = match item.get("severity").and_then(Value::as_u64) {
                Some(1) => "error",
                Some(2) => "warning",
                Some(3) => "info",
                Some(4) => "hint",
                _ => "info",
            }
            .to_string();
            let message = item
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let source = item
                .get("source")
                .and_then(Value::as_str)
                .map(|s| s.to_string());
            if !message.is_empty() {
                parsed.push(LspDiagnostic {
                    file: rel.clone(),
                    line,
                    col,
                    severity,
                    message,
                    source,
                });
            }
        }
    }
    let canon_path = canonicalize_diag_path(&path);
    if let Ok(mut guard) = store.lock() {
        if parsed.is_empty() {
            guard.remove(&canon_path);
        } else {
            guard.insert(canon_path, parsed);
        }
    }
}

fn to_forward_slash_string(p: &Path) -> String {
    let lossy = p.to_string_lossy();
    if lossy.contains('\\') {
        lossy.replace('\\', "/")
    } else {
        lossy.into_owned()
    }
}

fn rel_path_string_with_cache(
    raw_ws: &Path,
    canon_ws: &Path,
    path: &Path,
    cache: &mut HashMap<PathBuf, String>,
) -> String {
    if let Ok(stripped) = path
        .strip_prefix(canon_ws)
        .or_else(|_| path.strip_prefix(raw_ws))
    {
        return to_forward_slash_string(stripped);
    }
    if let Some(cached) = cache.get(path) {
        return cached.clone();
    }
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let formatted = to_forward_slash_string(resolved.strip_prefix(canon_ws).unwrap_or(&resolved));
    cache.insert(path.to_path_buf(), formatted.clone());
    formatted
}

fn parse_locations(value: &Value, workspace_dir: &Path, canon_ws: &Path) -> Vec<LspLocation> {
    let mut out = Vec::new();
    let mut path_cache = HashMap::new();
    let mut push_one = |item: &Value, out: &mut Vec<LspLocation>| {
        let uri = item
            .get("uri")
            .or_else(|| item.get("targetUri"))
            .and_then(Value::as_str);
        let range = item
            .get("range")
            .or_else(|| item.get("targetSelectionRange"))
            .or_else(|| item.get("targetRange"));
        let (Some(uri), Some(range)) = (uri, range) else {
            return;
        };
        let Some(path) = file_uri_to_path(uri) else {
            return;
        };
        let line = range
            .pointer("/start/line")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32
            + 1;
        let col = range
            .pointer("/start/character")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32
            + 1;
        let end_line = range
            .pointer("/end/line")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32
            + 1;
        let end_col = range
            .pointer("/end/character")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32
            + 1;
        out.push(LspLocation {
            file: rel_path_string_with_cache(workspace_dir, canon_ws, &path, &mut path_cache),
            line,
            col,
            end_line,
            end_col,
        });
    };

    if let Some(arr) = value.as_array() {
        for item in arr {
            push_one(item, &mut out);
        }
    } else if value.is_object() {
        push_one(value, &mut out);
    }
    out
}

fn symbol_kind_label(kind: u64) -> &'static str {
    match kind {
        1 => "file",
        2 => "module",
        3 => "namespace",
        4 => "package",
        5 => "class",
        6 => "method",
        7 => "property",
        8 => "field",
        9 => "constructor",
        10 => "enum",
        11 => "interface",
        12 => "fn",
        13 => "var",
        14 => "const",
        22 => "enum_member",
        23 => "struct",
        26 => "type_param",
        _ => "symbol",
    }
}

fn flatten_symbols(
    value: &Value,
    default_file: &str,
    workspace_dir: &Path,
    canon_ws: &Path,
    cache: &mut HashMap<PathBuf, String>,
    out: &mut Vec<LspSymbol>,
) {
    let Some(items) = value.as_array() else {
        return;
    };
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let kind =
            symbol_kind_label(item.get("kind").and_then(Value::as_u64).unwrap_or(0)).to_string();
        if let Some(loc) = item.get("location") {
            let file = loc
                .get("uri")
                .and_then(Value::as_str)
                .and_then(file_uri_to_path)
                .map(|p| rel_path_string_with_cache(workspace_dir, canon_ws, &p, cache))
                .unwrap_or_else(|| default_file.to_string());
            let line = loc
                .pointer("/range/start/line")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32
                + 1;
            let col = loc
                .pointer("/range/start/character")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32
                + 1;
            out.push(LspSymbol {
                name,
                kind,
                file,
                line,
                col,
            });
        } else if let Some(range) = item.get("selectionRange").or_else(|| item.get("range")) {
            let line = range
                .pointer("/start/line")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32
                + 1;
            let col = range
                .pointer("/start/character")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32
                + 1;
            out.push(LspSymbol {
                name,
                kind,
                file: default_file.to_string(),
                line,
                col,
            });
            if let Some(children) = item.get("children") {
                flatten_symbols(children, default_file, workspace_dir, canon_ws, cache, out);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEditOp {
    pub start_line: usize,
    pub start_char: usize,
    pub end_line: usize,
    pub end_char: usize,
    pub new_text: String,
}

fn compute_line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn lsp_line_col_to_byte_offset_indexed(
    text: &str,
    line_starts: &[usize],
    line: usize,
    utf16_col: usize,
) -> usize {
    let Some(&line_start) = line_starts.get(line) else {
        return text.len();
    };
    let mut utf16_count = 0usize;
    for (rel_idx, ch) in text[line_start..].char_indices() {
        if ch == '\n' || ch == '\r' || utf16_count >= utf16_col {
            return line_start + rel_idx;
        }
        utf16_count += ch.len_utf16();
    }
    text.len()
}

pub fn apply_text_edits(original: &str, edits: &[TextEditOp]) -> String {
    if edits.is_empty() {
        return original.to_string();
    }
    let line_starts = compute_line_starts(original);
    let mut resolved: Vec<(usize, usize, usize, &str)> = Vec::with_capacity(edits.len());
    for (idx, edit) in edits.iter().enumerate() {
        let start = lsp_line_col_to_byte_offset_indexed(
            original,
            &line_starts,
            edit.start_line,
            edit.start_char,
        );
        let end = lsp_line_col_to_byte_offset_indexed(
            original,
            &line_starts,
            edit.end_line,
            edit.end_char,
        );
        if start <= end && end <= original.len() {
            resolved.push((start, end, idx, edit.new_text.as_str()));
        }
    }
    resolved.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut out = String::with_capacity(original.len());
    let mut cursor = 0usize;
    for (start, end, _, new_text) in resolved {
        if start < cursor {
            continue;
        }
        out.push_str(&original[cursor..start]);
        out.push_str(new_text);
        cursor = end;
    }
    out.push_str(&original[cursor..]);
    out
}

pub struct LspManager {
    workspace_dir: PathBuf,
    canonical_workspace_dir: PathBuf,
    clients: Mutex<HashMap<String, Arc<LspClient>>>,
    diagnostics: Arc<StdMutex<HashMap<PathBuf, Vec<LspDiagnostic>>>>,
}

impl LspManager {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        let workspace_dir = workspace_dir.into();
        let canonical_workspace_dir =
            std::fs::canonicalize(&workspace_dir).unwrap_or_else(|_| workspace_dir.clone());
        Self {
            workspace_dir,
            canonical_workspace_dir,
            clients: Mutex::new(HashMap::new()),
            diagnostics: Arc::new(StdMutex::new(HashMap::new())),
        }
    }

    pub fn workspace_dir(&self) -> &Path {
        &self.workspace_dir
    }

    pub fn available_servers(&self) -> Vec<LspServerStatus> {
        let mut running_langs = HashSet::new();
        if let Ok(guard) = self.clients.try_lock() {
            for (k, client) in guard.iter() {
                if client.is_alive() {
                    running_langs.insert(k.clone());
                }
            }
        }
        ["rust", "typescript", "python", "go", "cpp"]
            .into_iter()
            .filter_map(server_spec_for_language)
            .map(|spec| {
                let resolved = resolve_server_command(&spec);
                LspServerStatus {
                    language: spec.language_id.to_string(),
                    command: resolved
                        .map(|(bin, _)| bin.to_string())
                        .unwrap_or_else(|| spec.commands[0].0.to_string()),
                    available: resolved.is_some(),
                    running: running_langs.contains(spec.language_id),
                }
            })
            .collect()
    }

    async fn client_for_path(&self, path: &Path) -> Result<Arc<LspClient>> {
        let lang = detect_language_for_path(path).with_context(|| {
            format!("Unsupported language extension for LSP: {}", path.display())
        })?;
        let spec = server_spec_for_language(lang)
            .with_context(|| format!("No LSP server configuration registered for '{lang}'"))?;
        let canonical_lang = spec.language_id.to_string();
        {
            let mut clients = self.clients.lock().await;
            if let Some(existing) = clients.get(&canonical_lang) {
                if existing.is_alive() {
                    return Ok(Arc::clone(existing));
                }
                clients.remove(&canonical_lang);
            }
        }
        let (bin, args) = resolve_server_command(&spec).with_context(|| {
            format!(
                "LSP server '{}' is not installed or not in PATH",
                spec.commands[0].0
            )
        })?;
        let spawned = Arc::new(
            LspClient::spawn(
                canonical_lang.clone(),
                bin,
                args,
                self.workspace_dir.clone(),
                Arc::clone(&self.diagnostics),
            )
            .await?,
        );
        let mut clients = self.clients.lock().await;
        if let Some(existing) = clients.get(&canonical_lang) {
            if existing.is_alive() {
                return Ok(Arc::clone(existing));
            }
        }
        clients.insert(canonical_lang, Arc::clone(&spawned));
        Ok(spawned)
    }

    fn resolve_abs_path(&self, raw: &str) -> Result<PathBuf> {
        let p = Path::new(raw.trim());
        let joined = if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.workspace_dir.join(p)
        };
        let resolved = std::fs::canonicalize(&joined)
            .with_context(|| format!("File not found for LSP: {}", joined.display()))?;
        if !resolved.starts_with(&self.canonical_workspace_dir) {
            bail!("Path escapes workspace: {}", resolved.display());
        }
        Ok(resolved)
    }

    pub async fn definition(
        &self,
        rel_or_abs: &str,
        line: u32,
        col: u32,
    ) -> Result<Vec<LspLocation>> {
        let path = self.resolve_abs_path(rel_or_abs)?;
        let client = self.client_for_path(&path).await?;
        client.ensure_document_opened(&path).await?;
        let uri = path_to_file_uri(&path);
        let res = client
            .request(
                "textDocument/definition",
                json!({
                    "textDocument": { "uri": uri },
                    "position": {
                        "line": line.saturating_sub(1),
                        "character": col.saturating_sub(1),
                    }
                }),
            )
            .await?;
        Ok(parse_locations(
            &res,
            &self.workspace_dir,
            &self.canonical_workspace_dir,
        ))
    }

    pub async fn references(
        &self,
        rel_or_abs: &str,
        line: u32,
        col: u32,
        include_declaration: bool,
    ) -> Result<Vec<LspLocation>> {
        let path = self.resolve_abs_path(rel_or_abs)?;
        let client = self.client_for_path(&path).await?;
        client.ensure_document_opened(&path).await?;
        let uri = path_to_file_uri(&path);
        let res = client
            .request(
                "textDocument/references",
                json!({
                    "textDocument": { "uri": uri },
                    "position": {
                        "line": line.saturating_sub(1),
                        "character": col.saturating_sub(1),
                    },
                    "context": { "includeDeclaration": include_declaration }
                }),
            )
            .await?;
        Ok(parse_locations(
            &res,
            &self.workspace_dir,
            &self.canonical_workspace_dir,
        ))
    }

    pub async fn hover(&self, rel_or_abs: &str, line: u32, col: u32) -> Result<String> {
        let path = self.resolve_abs_path(rel_or_abs)?;
        let client = self.client_for_path(&path).await?;
        client.ensure_document_opened(&path).await?;
        let uri = path_to_file_uri(&path);
        let res = client
            .request(
                "textDocument/hover",
                json!({
                    "textDocument": { "uri": uri },
                    "position": {
                        "line": line.saturating_sub(1),
                        "character": col.saturating_sub(1),
                    }
                }),
            )
            .await?;
        Ok(extract_hover_text(&res))
    }

    pub async fn is_server_running_for_path(&self, path: &Path) -> bool {
        let Some(lang) = detect_language_for_path(path) else {
            return false;
        };
        let Some(spec) = server_spec_for_language(lang) else {
            return false;
        };
        let clients = self.clients.lock().await;
        clients.get(spec.language_id).is_some_and(|c| c.is_alive())
    }

    pub async fn refresh_and_diagnostics(&self, rel_or_abs: &str) -> Result<Vec<LspDiagnostic>> {
        let path = self.resolve_abs_path(rel_or_abs)?;
        let client = self.client_for_path(&path).await?;
        client.refresh_document(&path).await?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let canon = canonicalize_diag_path(&path);
        let guard = self
            .diagnostics
            .lock()
            .map_err(|_| anyhow::anyhow!("lock poisoned"))?;
        Ok(guard.get(&canon).cloned().unwrap_or_default())
    }

    pub fn cached_diagnostics_snapshot(&self) -> Vec<LspDiagnostic> {
        let Ok(guard) = self.diagnostics.lock() else {
            return Vec::new();
        };
        let mut all: Vec<LspDiagnostic> = guard.values().flat_map(|v| v.iter().cloned()).collect();
        all.sort_by(|a, b| a.file.cmp(&b.file).then_with(|| a.line.cmp(&b.line)));
        all
    }

    pub async fn diagnostics(&self, rel_or_abs: Option<&str>) -> Result<Vec<LspDiagnostic>> {
        if let Some(target) = rel_or_abs.map(str::trim).filter(|s| !s.is_empty()) {
            let path = self.resolve_abs_path(target)?;
            let client = self.client_for_path(&path).await?;
            client.ensure_document_opened(&path).await?;
            // Give the language server a brief window to publish initial diagnostics.
            tokio::time::sleep(Duration::from_millis(350)).await;
            let canon = canonicalize_diag_path(&path);
            let guard = self
                .diagnostics
                .lock()
                .map_err(|_| anyhow::anyhow!("lock poisoned"))?;
            return Ok(guard.get(&canon).cloned().unwrap_or_default());
        }
        let guard = self
            .diagnostics
            .lock()
            .map_err(|_| anyhow::anyhow!("lock poisoned"))?;
        let mut all: Vec<LspDiagnostic> = guard.values().flat_map(|v| v.iter().cloned()).collect();
        all.sort_by(|a, b| a.file.cmp(&b.file).then_with(|| a.line.cmp(&b.line)));
        Ok(all)
    }

    pub async fn document_symbols(&self, rel_or_abs: &str) -> Result<Vec<LspSymbol>> {
        let path = self.resolve_abs_path(rel_or_abs)?;
        let client = self.client_for_path(&path).await?;
        client.ensure_document_opened(&path).await?;
        let uri = path_to_file_uri(&path);
        let res = client
            .request(
                "textDocument/documentSymbol",
                json!({ "textDocument": { "uri": uri } }),
            )
            .await?;
        let mut cache = HashMap::new();
        let rel = rel_path_string_with_cache(
            &self.workspace_dir,
            &self.canonical_workspace_dir,
            &path,
            &mut cache,
        );
        let mut syms = Vec::new();
        flatten_symbols(
            &res,
            &rel,
            &self.workspace_dir,
            &self.canonical_workspace_dir,
            &mut cache,
            &mut syms,
        );
        Ok(syms)
    }

    pub async fn workspace_symbols(&self, query: &str) -> Result<Vec<LspSymbol>> {
        let clients: Vec<Arc<LspClient>> = {
            let guard = self.clients.lock().await;
            guard.values().cloned().collect()
        };
        let mut out = Vec::new();
        let mut cache = HashMap::new();
        for client in clients {
            if let Ok(res) = client
                .request("workspace/symbol", json!({ "query": query }))
                .await
            {
                flatten_symbols(
                    &res,
                    "",
                    &self.workspace_dir,
                    &self.canonical_workspace_dir,
                    &mut cache,
                    &mut out,
                );
            }
        }
        Ok(out)
    }

    pub async fn rename(
        &self,
        rel_or_abs: &str,
        line: u32,
        col: u32,
        new_name: &str,
        apply: bool,
    ) -> Result<LspRenameResult> {
        let path = self.resolve_abs_path(rel_or_abs)?;
        let client = self.client_for_path(&path).await?;
        client.ensure_document_opened(&path).await?;
        let uri = path_to_file_uri(&path);
        let res = client
            .request(
                "textDocument/rename",
                json!({
                    "textDocument": { "uri": uri },
                    "position": {
                        "line": line.saturating_sub(1),
                        "character": col.saturating_sub(1),
                    },
                    "newName": new_name,
                }),
            )
            .await?;

        let edits_by_file = extract_workspace_edits(&res, &self.workspace_dir);
        let mut files_changed = Vec::new();
        let mut edits_count = 0usize;
        let mut preview_lines = Vec::new();
        let mut cache = HashMap::new();
        for (file_path, edits) in edits_by_file {
            if file_path.components().any(|c| c.as_os_str() == ".git") {
                continue;
            }
            if std::fs::symlink_metadata(&file_path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                continue;
            }
            let Ok(canonical_target) = std::fs::canonicalize(&file_path) else {
                continue;
            };
            if !canonical_target.starts_with(&self.canonical_workspace_dir) {
                continue;
            }
            edits_count += edits.len();
            let rel = rel_path_string_with_cache(
                &self.workspace_dir,
                &self.canonical_workspace_dir,
                &canonical_target,
                &mut cache,
            );
            preview_lines.push(format!("{rel}: {} edit(s)", edits.len()));
            files_changed.push(rel);
            if apply {
                let raw = tokio::fs::read_to_string(&canonical_target).await?;
                let updated = apply_text_edits(&raw, &edits);
                tokio::fs::write(&canonical_target, updated).await?;
            }
        }

        Ok(LspRenameResult {
            files_changed,
            edits_count,
            applied: apply,
            preview: preview_lines.join("\n"),
        })
    }
}

fn extract_hover_text(val: &Value) -> String {
    let Some(contents) = val.get("contents") else {
        return String::new();
    };
    if let Some(s) = contents.as_str() {
        return s.trim().to_string();
    }
    if let Some(s) = contents.get("value").and_then(Value::as_str) {
        return s.trim().to_string();
    }
    if let Some(arr) = contents.as_array() {
        return arr
            .iter()
            .filter_map(|item| {
                item.as_str().map(str::to_string).or_else(|| {
                    item.get("value")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
            })
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    String::new()
}

fn parse_edit_array(items: &[Value]) -> Vec<TextEditOp> {
    items
        .iter()
        .filter_map(|item| {
            let range = item.get("range")?;
            let start_line = range.pointer("/start/line")?.as_u64()? as usize;
            let start_char = range.pointer("/start/character")?.as_u64()? as usize;
            let end_line = range.pointer("/end/line")?.as_u64()? as usize;
            let end_char = range.pointer("/end/character")?.as_u64()? as usize;
            let new_text = item.get("newText")?.as_str()?.to_string();
            Some(TextEditOp {
                start_line,
                start_char,
                end_line,
                end_char,
                new_text,
            })
        })
        .collect()
}

fn extract_workspace_edits(
    val: &Value,
    _workspace_dir: &Path,
) -> HashMap<PathBuf, Vec<TextEditOp>> {
    let mut map: HashMap<PathBuf, Vec<TextEditOp>> = HashMap::new();
    if let Some(changes) = val.get("changes").and_then(Value::as_object) {
        for (uri, arr) in changes {
            if let (Some(path), Some(items)) = (file_uri_to_path(uri), arr.as_array()) {
                let parsed = parse_edit_array(items);
                if !parsed.is_empty() {
                    map.entry(path).or_default().extend(parsed);
                }
            }
        }
    }
    if let Some(doc_changes) = val.get("documentChanges").and_then(Value::as_array) {
        for item in doc_changes {
            let uri = item.pointer("/textDocument/uri").and_then(Value::as_str);
            let edits = item.get("edits").and_then(Value::as_array);
            if let (Some(uri), Some(items)) = (uri, edits) {
                if let Some(path) = file_uri_to_path(uri) {
                    let parsed = parse_edit_array(items);
                    if !parsed.is_empty() {
                        map.entry(path).or_default().extend(parsed);
                    }
                }
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_frame_roundtrip_handles_multibyte_utf8() {
        let payload = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"note": "中文测试"}});
        let mut framed = encode_lsp_frame(&payload);
        let decoded = try_decode_lsp_frame(&mut framed).unwrap().unwrap();
        assert_eq!(decoded, payload);
        assert!(framed.is_empty());
    }

    #[test]
    fn detects_supported_languages_by_extension() {
        assert_eq!(
            detect_language_for_path(Path::new("src/main.rs")),
            Some("rust")
        );
        assert_eq!(
            detect_language_for_path(Path::new("web/app.tsx")),
            Some("typescript")
        );
        assert_eq!(
            detect_language_for_path(Path::new("scripts/run.py")),
            Some("python")
        );
        assert_eq!(
            detect_language_for_path(Path::new("cmd/main.go")),
            Some("go")
        );
        assert_eq!(
            detect_language_for_path(Path::new("native/foo.cpp")),
            Some("cpp")
        );
        assert_eq!(detect_language_for_path(Path::new("README.md")), None);
    }

    #[test]
    fn file_uri_roundtrip_works() {
        let original = PathBuf::from("/tmp/codex native/main.rs");
        let uri = path_to_file_uri(&original);
        assert!(uri.starts_with("file://"));
        assert_eq!(file_uri_to_path(&uri), Some(original));
    }

    #[test]
    fn apply_text_edits_applies_reverse_order_cleanly() {
        let source = "let foo = 1;\nlet bar = foo + foo;\n";
        let edits = vec![
            TextEditOp {
                start_line: 0,
                start_char: 4,
                end_line: 0,
                end_char: 7,
                new_text: "baz".into(),
            },
            TextEditOp {
                start_line: 1,
                start_char: 10,
                end_line: 1,
                end_char: 13,
                new_text: "baz".into(),
            },
            TextEditOp {
                start_line: 1,
                start_char: 16,
                end_line: 1,
                end_char: 19,
                new_text: "baz".into(),
            },
        ];
        let updated = apply_text_edits(source, &edits);
        assert_eq!(updated, "let baz = 1;\nlet bar = baz + baz;\n");

        // Unsorted edits with UTF-16 surrogate pair emoji and zero-width insertion
        let unicode_src = "let 😀 = a + b;\n";
        let u_edits = vec![
            TextEditOp {
                start_line: 0,
                start_char: 13,
                end_line: 0,
                end_char: 14,
                new_text: "y".into(),
            },
            TextEditOp {
                start_line: 0,
                start_char: 9,
                end_line: 0,
                end_char: 10,
                new_text: "x".into(),
            },
            TextEditOp {
                start_line: 0,
                start_char: 4,
                end_line: 0,
                end_char: 4,
                new_text: "mut ".into(),
            },
        ];
        assert_eq!(
            apply_text_edits(unicode_src, &u_edits),
            "let mut 😀 = x + y;\n"
        );
    }

    #[test]
    fn rel_path_string_with_cache_strips_prefix_without_syscalls() {
        let raw_ws = Path::new("/virtual/nonexistent/repo");
        let canon_ws = Path::new("/real/nonexistent/repo");
        let p = Path::new("/real/nonexistent/repo/src/lib.rs");
        let mut cache = HashMap::new();
        assert_eq!(
            rel_path_string_with_cache(raw_ws, canon_ws, p, &mut cache),
            "src/lib.rs"
        );
        assert!(cache.is_empty());
    }

    #[test]
    fn lsp_frame_rejects_oversized_content_length() {
        let mut oversized =
            format!("Content-Length: {}\r\n\r\n{{}}", MAX_LSP_FRAME_BYTES + 1).into_bytes();
        let err = try_decode_lsp_frame(&mut oversized).unwrap_err();
        assert!(err.to_string().contains("32 MiB limit"));
    }

    #[test]
    fn handle_publish_diagnostics_canonicalizes_key_path() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();
        let canon_file = canonicalize_diag_path(&file);
        let uri = path_to_file_uri(&file);
        let store = Arc::new(StdMutex::new(HashMap::new()));
        let params = json!({
            "uri": uri,
            "diagnostics": [{
                "range": {"start": {"line": 0, "character": 3}},
                "severity": 1,
                "message": "unused variable"
            }]
        });
        handle_publish_diagnostics(
            &params,
            dir.path(),
            &canonicalize_diag_path(dir.path()),
            &store,
        );
        let guard = store.lock().unwrap();
        let items = guard
            .get(&canon_file)
            .expect("canonicalized diagnostic entry");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].message, "unused variable");
    }
}
