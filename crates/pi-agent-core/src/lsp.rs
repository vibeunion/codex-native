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
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex};

const LSP_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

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
    let ext = path.extension().and_then(|e| e.to_str())?.to_ascii_lowercase();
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
            commands: &[
                ("pyright-langserver", &["--stdio"]),
                ("pylsp", &[]),
            ],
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
    let raw = abs.to_string_lossy().replace('\\', "/");
    let encoded: String = raw
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'/'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b':' => (b as char).to_string(),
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
    let rest = if cfg!(windows) {
        rest.strip_prefix('/').unwrap_or(rest)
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
        .or_else(|| buffer.windows(2).position(|w| w == b"\n\n").map(|pos| (pos, 2usize)));

    let Some((header_pos, sep_len)) = header_end else {
        return Ok(None);
    };
    let header_str = std::str::from_utf8(&buffer[..header_pos])
        .context("Invalid UTF-8 in LSP frame header")?;
    let mut content_length: Option<usize> = None;
    for line in header_str.lines() {
        if let Some((name, val)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("Content-Length") {
                content_length = val.trim().parse::<usize>().ok();
            }
        }
    }
    let len = content_length.context("LSP frame missing Content-Length header")?;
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
    command: String,
    workspace_dir: PathBuf,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value>>>>>,
    opened_docs: Arc<Mutex<HashMap<PathBuf, i64>>>,
    diagnostics_store: Arc<StdMutex<HashMap<PathBuf, Vec<LspDiagnostic>>>>,
    next_id: AtomicI64,
    _child: Arc<Mutex<Child>>,
}

impl LspClient {
    async fn spawn(
        language: String,
        bin: &str,
        args: &[&str],
        workspace_dir: PathBuf,
        diagnostics_store: Arc<StdMutex<HashMap<PathBuf, Vec<LspDiagnostic>>>>,
    ) -> Result<Self> {
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .current_dir(&workspace_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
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

        let pending: Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_reader = Arc::clone(&pending);
        let diag_reader = Arc::clone(&diagnostics_store);
        let ws_reader = workspace_dir.clone();

        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut content_length: Option<usize> = None;
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line).await {
                        Ok(0) | Err(_) => {
                            let mut guard = pending_reader.lock().await;
                            for (_, tx) in guard.drain() {
                                let _ = tx.send(Err(anyhow::anyhow!("LSP stdout closed")));
                            }
                            return;
                        }
                        Ok(_) => {
                            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                            if trimmed.is_empty() {
                                break;
                            }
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
                let mut buf = vec![0u8; len];
                if reader.read_exact(&mut buf).await.is_err() {
                    return;
                }
                let Ok(msg) = serde_json::from_slice::<Value>(&buf) else {
                    continue;
                };

                if let Some(id) = msg.get("id").and_then(Value::as_i64) {
                    if msg.get("method").is_none() {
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
                    continue;
                }

                if msg.get("method").and_then(Value::as_str) == Some("textDocument/publishDiagnostics")
                {
                    if let Some(params) = msg.get("params") {
                        handle_publish_diagnostics(params, &ws_reader, &diag_reader);
                    }
                }
            }
        });

        let client = Self {
            language,
            command: bin.to_string(),
            workspace_dir,
            stdin: Arc::new(Mutex::new(stdin)),
            pending,
            opened_docs: Arc::new(Mutex::new(HashMap::new())),
            diagnostics_store,
            next_id: AtomicI64::new(1),
            _child: Arc::new(Mutex::new(child)),
        };
        client.initialize().await?;
        Ok(client)
    }

    async fn send_frame(&self, payload: &Value) -> Result<()> {
        let bytes = encode_lsp_frame(payload);
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(&bytes).await?;
        stdin.flush().await?;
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
    store: &Arc<StdMutex<HashMap<PathBuf, Vec<LspDiagnostic>>>>,
) {
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return;
    };
    let Some(path) = file_uri_to_path(uri) else {
        return;
    };
    let rel = rel_path_string(workspace_dir, &path);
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
    if let Ok(mut guard) = store.lock() {
        if parsed.is_empty() {
            guard.remove(&path);
        } else {
            guard.insert(path, parsed);
        }
    }
}

fn rel_path_string(workspace_dir: &Path, path: &Path) -> String {
    let ws = std::fs::canonicalize(workspace_dir).unwrap_or_else(|_| workspace_dir.to_path_buf());
    let p = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    p.strip_prefix(&ws)
        .unwrap_or(&p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn parse_locations(value: &Value, workspace_dir: &Path) -> Vec<LspLocation> {
    let mut out = Vec::new();
    let push_one = |item: &Value, out: &mut Vec<LspLocation>| {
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
            file: rel_path_string(workspace_dir, &path),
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
        let kind = symbol_kind_label(item.get("kind").and_then(Value::as_u64).unwrap_or(0))
            .to_string();
        if let Some(loc) = item.get("location") {
            let file = loc
                .get("uri")
                .and_then(Value::as_str)
                .and_then(file_uri_to_path)
                .map(|p| rel_path_string(workspace_dir, &p))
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
        } else if let Some(range) = item
            .get("selectionRange")
            .or_else(|| item.get("range"))
        {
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
                flatten_symbols(children, default_file, workspace_dir, out);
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

fn lsp_line_col_to_byte_offset(text: &str, line: usize, utf16_col: usize) -> usize {
    let mut cur_line = 0usize;
    let mut line_start = 0usize;
    for (idx, ch) in text.char_indices() {
        if cur_line == line {
            break;
        }
        if ch == '\n' {
            cur_line += 1;
            line_start = idx + 1;
        }
    }
    if cur_line < line {
        return text.len();
    }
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
    let mut sorted = edits.to_vec();
    sorted.sort_by(|a, b| {
        b.start_line
            .cmp(&a.start_line)
            .then_with(|| b.start_char.cmp(&a.start_char))
    });
    let mut text = original.to_string();
    for edit in sorted {
        let start = lsp_line_col_to_byte_offset(&text, edit.start_line, edit.start_char);
        let end = lsp_line_col_to_byte_offset(&text, edit.end_line, edit.end_char);
        if start <= end && end <= text.len() {
            text.replace_range(start..end, &edit.new_text);
        }
    }
    text
}

pub struct LspManager {
    workspace_dir: PathBuf,
    clients: Mutex<HashMap<String, Arc<LspClient>>>,
    diagnostics: Arc<StdMutex<HashMap<PathBuf, Vec<LspDiagnostic>>>>,
}

impl LspManager {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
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
            for k in guard.keys() {
                running_langs.insert(k.clone());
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
        let spec = server_spec_for_language(lang).with_context(|| {
            format!("No LSP server configuration registered for '{lang}'")
        })?;
        let canonical_lang = spec.language_id.to_string();
        let mut clients = self.clients.lock().await;
        if let Some(existing) = clients.get(&canonical_lang) {
            return Ok(Arc::clone(existing));
        }
        let (bin, args) = resolve_server_command(&spec).with_context(|| {
            format!(
                "LSP server '{}' is not installed or not in PATH",
                spec.commands[0].0
            )
        })?;
        let client = Arc::new(
            LspClient::spawn(
                canonical_lang.clone(),
                bin,
                args,
                self.workspace_dir.clone(),
                Arc::clone(&self.diagnostics),
            )
            .await?,
        );
        clients.insert(canonical_lang, Arc::clone(&client));
        Ok(client)
    }

    fn resolve_abs_path(&self, raw: &str) -> Result<PathBuf> {
        let p = Path::new(raw.trim());
        let joined = if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.workspace_dir.join(p)
        };
        let ws = std::fs::canonicalize(&self.workspace_dir)
            .unwrap_or_else(|_| self.workspace_dir.clone());
        let resolved = std::fs::canonicalize(&joined)
            .with_context(|| format!("File not found for LSP: {}", joined.display()))?;
        if !resolved.starts_with(&ws) {
            bail!("Path escapes workspace: {}", resolved.display());
        }
        Ok(resolved)
    }

    pub async fn definition(&self, rel_or_abs: &str, line: u32, col: u32) -> Result<Vec<LspLocation>> {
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
        Ok(parse_locations(&res, &self.workspace_dir))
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
        Ok(parse_locations(&res, &self.workspace_dir))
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
        clients.contains_key(spec.language_id)
    }

    pub async fn refresh_and_diagnostics(&self, rel_or_abs: &str) -> Result<Vec<LspDiagnostic>> {
        let path = self.resolve_abs_path(rel_or_abs)?;
        let client = self.client_for_path(&path).await?;
        client.refresh_document(&path).await?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let guard = self
            .diagnostics
            .lock()
            .map_err(|_| anyhow::anyhow!("lock poisoned"))?;
        Ok(guard.get(&path).cloned().unwrap_or_default())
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
            let guard = self.diagnostics.lock().map_err(|_| anyhow::anyhow!("lock poisoned"))?;
            return Ok(guard.get(&path).cloned().unwrap_or_default());
        }
        let guard = self.diagnostics.lock().map_err(|_| anyhow::anyhow!("lock poisoned"))?;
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
        let rel = rel_path_string(&self.workspace_dir, &path);
        let mut syms = Vec::new();
        flatten_symbols(&res, &rel, &self.workspace_dir, &mut syms);
        Ok(syms)
    }

    pub async fn workspace_symbols(&self, query: &str) -> Result<Vec<LspSymbol>> {
        let clients: Vec<Arc<LspClient>> = {
            let guard = self.clients.lock().await;
            guard.values().cloned().collect()
        };
        let mut out = Vec::new();
        for client in clients {
            if let Ok(res) = client
                .request("workspace/symbol", json!({ "query": query }))
                .await
            {
                flatten_symbols(&res, "", &self.workspace_dir, &mut out);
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
        let ws = std::fs::canonicalize(&self.workspace_dir)
            .unwrap_or_else(|_| self.workspace_dir.clone());

        for (file_path, edits) in edits_by_file {
            if !file_path.starts_with(&ws) {
                continue;
            }
            edits_count += edits.len();
            let rel = rel_path_string(&self.workspace_dir, &file_path);
            preview_lines.push(format!("{rel}: {} edit(s)", edits.len()));
            files_changed.push(rel);
            if apply {
                let raw = tokio::fs::read_to_string(&file_path).await?;
                let updated = apply_text_edits(&raw, &edits);
                tokio::fs::write(&file_path, updated).await?;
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
                item.as_str()
                    .map(str::to_string)
                    .or_else(|| item.get("value").and_then(Value::as_str).map(str::to_string))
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

fn extract_workspace_edits(val: &Value, _workspace_dir: &Path) -> HashMap<PathBuf, Vec<TextEditOp>> {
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
        assert_eq!(detect_language_for_path(Path::new("src/main.rs")), Some("rust"));
        assert_eq!(detect_language_for_path(Path::new("web/app.tsx")), Some("typescript"));
        assert_eq!(detect_language_for_path(Path::new("scripts/run.py")), Some("python"));
        assert_eq!(detect_language_for_path(Path::new("cmd/main.go")), Some("go"));
        assert_eq!(detect_language_for_path(Path::new("native/foo.cpp")), Some("cpp"));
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
    }
}
