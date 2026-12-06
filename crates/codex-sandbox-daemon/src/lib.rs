use anyhow::{bail, Context, Result};
use pi_protocol::sandbox_api::{
    CreateRemoteSandboxRequest, RemoteSandboxDiffSnapshot, RemoteSandboxInfo,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::RwLock;

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

struct BoundedAsyncOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_truncated: bool,
    stderr_truncated: bool,
}

async fn read_async_pipe_bounded<R: tokio::io::AsyncRead + Unpin>(
    mut pipe: R,
    max_bytes: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = pipe.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if out.len() < max_bytes {
            let keep = n.min(max_bytes - out.len());
            out.extend_from_slice(&buf[..keep]);
            if keep < n {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    Ok((out, truncated))
}

async fn run_command_bounded(
    cmd: &mut Command,
    label: &str,
    timeout: Duration,
    max_bytes: usize,
) -> Result<BoundedAsyncOutput> {
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to start {label}"))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let fut = async move {
        let out_fut = async move {
            match stdout_pipe {
                Some(p) => read_async_pipe_bounded(p, max_bytes).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let err_fut = async move {
            match stderr_pipe {
                Some(p) => read_async_pipe_bounded(p, max_bytes).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let (status, (stdout, stdout_truncated), (stderr, stderr_truncated)) =
            tokio::try_join!(child.wait(), out_fut, err_fut)?;
        Ok::<_, std::io::Error>(BoundedAsyncOutput {
            status,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
        })
    };
    tokio::time::timeout(timeout, fut)
        .await
        .with_context(|| format!("{label} timed out after {:.1}s", timeout.as_secs_f32()))?
        .with_context(|| format!("{label} execution failed"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeMode {
    Docker,
    Podman,
    Local,
}

impl RuntimeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
            Self::Local => "local",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "docker" => Self::Docker,
            "podman" => Self::Podman,
            _ => Self::Local,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DaemonConfig {
    pub bind_addr: String,
    pub bearer_token: String,
    pub data_dir: PathBuf,
    pub runtime: RuntimeMode,
    pub default_image: String,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0:7433".into(),
            bearer_token: String::new(),
            data_dir: std::env::temp_dir().join("codex-sandbox-daemon"),
            runtime: RuntimeMode::Local,
            default_image: "ubuntu:24.04".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SandboxRecord {
    #[serde(flatten)]
    pub info: RemoteSandboxInfo,
    #[serde(skip)]
    pub workspace_dir: PathBuf,
    #[serde(skip)]
    pub container_id: Option<String>,
}

#[derive(Clone)]
pub struct DaemonState {
    pub config: DaemonConfig,
    pub sandboxes: Arc<RwLock<HashMap<String, SandboxRecord>>>,
}

impl DaemonState {
    pub fn new(config: DaemonConfig) -> Self {
        Self {
            config,
            sandboxes: Arc::new(RwLock::new(HashMap::new())),
        }
    }
}

pub async fn serve(listener: TcpListener, state: DaemonState) -> Result<()> {
    tokio::fs::create_dir_all(&state.config.data_dir).await?;
    let conn_sem = Arc::new(tokio::sync::Semaphore::new(64));
    loop {
        let (stream, _) = listener.accept().await?;
        let Ok(permit) = Arc::clone(&conn_sem).try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let st = state.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = handle_connection(stream, st).await;
        });
    }
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn read_http_request(stream: &mut TcpStream) -> Result<Option<ParsedHttpRequest>> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        anyhow::ensure!(buf.len() <= 64 * 1024, "HTTP header too large");
    }

    let head_str = String::from_utf8_lossy(&buf[..header_end - 4]);
    let mut lines = head_str.lines();
    let req_line = lines.next().context("Empty HTTP request line")?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_uppercase();
    let raw_target = parts.next().unwrap_or("/");
    let path = raw_target.split('?').next().unwrap_or("/").to_string();

    let mut headers = HashMap::new();
    let mut seen_content_len: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "transfer-encoding" {
                anyhow::bail!("Transfer-Encoding is not supported");
            }
            if key == "content-length" {
                let parsed = val
                    .parse::<usize>()
                    .with_context(|| format!("Invalid Content-Length header: '{val}'"))?;
                if let Some(prev) = seen_content_len {
                    anyhow::ensure!(prev == parsed, "Conflicting Content-Length headers");
                }
                seen_content_len = Some(parsed);
            }
            headers.insert(key, val);
        }
    }

    let content_len = seen_content_len.unwrap_or(0);
    anyhow::ensure!(content_len <= 8 * 1024 * 1024, "HTTP body exceeds 8 MiB");

    while buf.len() < header_end + content_len {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            anyhow::bail!("Unexpected EOF while reading HTTP request body");
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = buf[header_end..header_end + content_len].to_vec();
    Ok(Some(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    }))
}

async fn write_json_response(
    stream: &mut TcpStream,
    status_code: u16,
    status_text: &str,
    payload: Value,
) -> Result<()> {
    let body = serde_json::to_vec(&payload)?;
    let header = format!(
        "HTTP/1.1 {status_code} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    tokio::time::timeout(Duration::from_secs(15), async {
        stream.write_all(header.as_bytes()).await?;
        stream.write_all(&body).await?;
        stream.flush().await
    })
    .await
    .context("Timed out writing HTTP JSON response")??;
    Ok(())
}

async fn handle_connection(mut stream: TcpStream, state: DaemonState) -> Result<()> {
    let req =
        match tokio::time::timeout(Duration::from_secs(30), read_http_request(&mut stream)).await {
            Ok(res) => match res? {
                Some(r) => r,
                None => return Ok(()),
            },
            Err(_) => {
                let _ = write_json_response(
                    &mut stream,
                    408,
                    "Request Timeout",
                    json!({ "error": "HTTP request timed out" }),
                )
                .await;
                return Ok(());
            }
        };

    if !state.config.bearer_token.trim().is_empty() {
        let expected = format!("Bearer {}", state.config.bearer_token.trim());
        let authorized = req
            .headers
            .get("authorization")
            .is_some_and(|v| constant_time_eq(v.trim().as_bytes(), expected.as_bytes()));
        if !authorized {
            return write_json_response(
                &mut stream,
                401,
                "Unauthorized",
                json!({ "error": "Unauthorized: invalid or missing Bearer token" }),
            )
            .await;
        }
    }

    match dispatch_request(&req, &state).await {
        Ok((code, reason, payload)) => {
            write_json_response(&mut stream, code, reason, payload).await
        }
        Err(err) => {
            write_json_response(
                &mut stream,
                400,
                "Bad Request",
                json!({ "error": err.to_string() }),
            )
            .await
        }
    }
}

async fn dispatch_request(
    req: &ParsedHttpRequest,
    state: &DaemonState,
) -> Result<(u16, &'static str, Value)> {
    let segs: Vec<&str> = req
        .path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    match (req.method.as_str(), segs.as_slice()) {
        ("GET", ["v1", "health"]) => Ok((
            200,
            "OK",
            json!({
                "status": "ok",
                "runtime": state.config.runtime.as_str(),
                "version": env!("CARGO_PKG_VERSION"),
            }),
        )),
        ("GET", ["v1", "sandboxes"]) => {
            let guard = state.sandboxes.read().await;
            let mut list: Vec<SandboxRecord> = guard.values().cloned().collect();
            list.sort_by_key(|s| s.info.created_at);
            Ok((200, "OK", json!({ "sandboxes": list })))
        }
        ("POST", ["v1", "sandboxes"]) => {
            let body: CreateRemoteSandboxRequest = if req.body.is_empty() {
                CreateRemoteSandboxRequest {
                    image: state.config.default_image.clone(),
                    ..Default::default()
                }
            } else {
                serde_json::from_slice(&req.body).context("Invalid JSON body")?
            };
            let record = create_sandbox_instance(state, body).await?;
            Ok((200, "OK", serde_json::to_value(record)?))
        }
        ("DELETE", ["v1", "sandboxes", id]) => {
            destroy_sandbox_instance(state, id).await?;
            Ok((200, "OK", json!({ "deleted": id })))
        }
        ("GET", ["v1", "sandboxes", id, "diff"]) => {
            let rec = get_sandbox(state, id).await?;
            let (diff, files, branch) = run_git_diff_snapshot(&rec.workspace_dir).await?;
            Ok((
                200,
                "OK",
                serde_json::to_value(RemoteSandboxDiffSnapshot {
                    diff,
                    files,
                    branch,
                })?,
            ))
        }
        ("GET", ["v1", "sandboxes", id, "files"]) => {
            let rec = get_sandbox(state, id).await?;
            let files = list_sandbox_files(&rec.workspace_dir, 400).await?;
            Ok((200, "OK", json!({ "files": files })))
        }
        ("POST", ["v1", "sandboxes", id, "git_commit"]) => {
            let rec = get_sandbox(state, id).await?;
            let args: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
            let msg = args
                .get("message")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Commit message must not be empty")?;
            let push = args.get("push").and_then(|v| v.as_bool()).unwrap_or(false);
            let output = run_git_commit(&rec.workspace_dir, msg, push).await?;
            Ok((200, "OK", json!({ "output": output })))
        }
        ("POST", ["v1", "sandboxes", id, "git_pr"]) => {
            let rec = get_sandbox(state, id).await?;
            let args: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let body = args
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let url = run_git_create_pr(&rec.workspace_dir, title, body).await?;
            Ok((200, "OK", json!({ "url": url })))
        }
        ("POST", ["v1", "sandboxes", id, action]) => {
            let rec = get_sandbox(state, id).await?;
            let args: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
            let output = execute_sandbox_action(&rec, state.config.runtime, action, &args).await?;
            Ok((200, "OK", json!({ "output": output })))
        }
        _ => Ok((
            404,
            "Not Found",
            json!({ "error": format!("Unknown route: {} {}", req.method, req.path) }),
        )),
    }
}

async fn get_sandbox(state: &DaemonState, id: &str) -> Result<SandboxRecord> {
    let guard = state.sandboxes.read().await;
    guard
        .get(id)
        .cloned()
        .with_context(|| format!("Sandbox '{id}' not found"))
}

fn validate_repo_clone_url(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    anyhow::ensure!(
        !trimmed.starts_with('-'),
        "Repository URL must not start with '-'"
    );
    anyhow::ensure!(
        !trimmed.chars().any(char::is_whitespace) && !trimmed.contains('\0'),
        "Repository URL contains invalid whitespace or control characters"
    );
    let allowed_scheme = trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("git@");
    anyhow::ensure!(
        allowed_scheme,
        "Repository URL must use https://, http://, or git@"
    );
    Ok(trimmed)
}

fn validate_cli_token<'a>(raw: &'a str, field: &str) -> Result<&'a str> {
    let trimmed = raw.trim();
    anyhow::ensure!(!trimmed.is_empty(), "{field} must not be empty");
    anyhow::ensure!(!trimmed.starts_with('-'), "{field} must not start with '-'");
    anyhow::ensure!(
        !trimmed.chars().any(char::is_whitespace) && !trimmed.contains('\0'),
        "{field} contains invalid characters"
    );
    Ok(trimmed)
}

fn harden_host_git_cmd(cmd: &mut Command, ws: &Path) {
    cmd.args([
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "diff.external=",
        "-c",
        "core.sshCommand=false",
        "-c",
        "credential.helper=",
        "-c",
        "pager.diff=false",
        "-c",
        "protocol.ext.allow=never",
    ])
    .current_dir(ws)
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("GIT_TERMINAL_PROMPT", "0");
}

async fn create_sandbox_instance(
    state: &DaemonState,
    body: CreateRemoteSandboxRequest,
) -> Result<SandboxRecord> {
    let repo_url_trimmed = body.repo_url.trim();
    if !repo_url_trimmed.is_empty() {
        validate_repo_clone_url(repo_url_trimmed)?;
    }
    let branch_trimmed = body.branch.trim();
    if !branch_trimmed.is_empty() {
        validate_cli_token(branch_trimmed, "branch")?;
        anyhow::ensure!(
            !branch_trimmed.contains(".."),
            "branch must not contain '..'"
        );
    }
    let image = if body.image.trim().is_empty() {
        state.config.default_image.clone()
    } else {
        validate_cli_token(body.image.trim(), "image")?.to_string()
    };
    let cpu_parsed: f64 = body
        .cpu_limit
        .trim()
        .parse()
        .with_context(|| format!("Invalid cpu_limit '{}'", body.cpu_limit))?;
    anyhow::ensure!(
        cpu_parsed.is_finite() && (0.1..=64.0).contains(&cpu_parsed),
        "cpu_limit must be between 0.1 and 64.0"
    );
    let cpu_str = format!("{cpu_parsed}");

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let id = {
        use rand::Rng as _;
        let mut rnd = [0u8; 16];
        rand::rng().fill_bytes(&mut rnd);
        let hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
        format!("sbx-{hex}")
    };
    let ws = state.config.data_dir.join("sandboxes").join(&id);
    tokio::fs::create_dir_all(&ws).await?;

    let setup_res: Result<Option<String>> = async {
        if !repo_url_trimmed.is_empty() {
            let mut cmd = Command::new("git");
            cmd.args([
                "-c",
                "protocol.ext.allow=never",
                "-c",
                "core.hooksPath=/dev/null",
                "clone",
                "--depth",
                "1",
            ]);
            if !branch_trimmed.is_empty() {
                cmd.args(["--branch", branch_trimmed]);
            }
            cmd.arg("--").arg(repo_url_trimmed).arg(&ws);
            cmd.env("GIT_TERMINAL_PROMPT", "0");
            let out =
                run_command_bounded(&mut cmd, "git clone", Duration::from_secs(120), 256 * 1024)
                    .await?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                bail!("git clone into sandbox failed: {stderr}");
            }
        } else {
            let mut cmd = Command::new("git");
            cmd.args(["init"]).current_dir(&ws);
            let _ =
                run_command_bounded(&mut cmd, "git init", Duration::from_secs(15), 64 * 1024).await;
        }

        let container_id = match state.config.runtime {
            RuntimeMode::Docker | RuntimeMode::Podman => {
                let cli = state.config.runtime.as_str();
                let vol = format!("{}:/workspace", ws.display());
                let mem = format!("{}m", body.memory_limit_mb.clamp(256, 32768));
                let net = if body.allow_network { "bridge" } else { "none" };
                let mut cmd = Command::new(cli);
                cmd.args([
                    "run",
                    "-d",
                    "--rm",
                    "--name",
                    &id,
                    "--memory",
                    &mem,
                    "--cpus",
                    &cpu_str,
                    "--pids-limit=256",
                    "--network",
                    net,
                    "--cap-drop=ALL",
                    "--security-opt=no-new-privileges",
                    "-v",
                    &vol,
                    "-w",
                    "/workspace",
                    &image,
                    "sleep",
                    "infinity",
                ]);
                let out = run_command_bounded(&mut cmd, cli, Duration::from_secs(60), 128 * 1024)
                    .await
                    .with_context(|| format!("Failed to start {cli} container"))?;
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    bail!("{cli} run failed: {err}");
                }
                Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
            }
            RuntimeMode::Local => None,
        };
        Ok(container_id)
    }
    .await;

    let container_id = match setup_res {
        Ok(cid) => cid,
        Err(err) => {
            let _ = tokio::fs::remove_dir_all(&ws).await;
            return Err(err);
        }
    };

    let rec = SandboxRecord {
        info: RemoteSandboxInfo {
            id: id.clone(),
            repo_url: body.repo_url,
            branch: body.branch,
            image,
            status: "running".into(),
            runtime: state.config.runtime.as_str().into(),
            created_at: now,
        },
        workspace_dir: ws,
        container_id,
    };
    state.sandboxes.write().await.insert(id, rec.clone());
    Ok(rec)
}

async fn destroy_sandbox_instance(state: &DaemonState, id: &str) -> Result<()> {
    let removed = state.sandboxes.write().await.remove(id);
    if let Some(rec) = removed {
        if let Some(cid) = rec.container_id {
            let cli = state.config.runtime.as_str();
            let mut cmd = Command::new(cli);
            cmd.args(["rm", "-f", &cid]);
            let _ = run_command_bounded(&mut cmd, cli, Duration::from_secs(15), 64 * 1024).await;
        }
        let _ = tokio::fs::remove_dir_all(&rec.workspace_dir).await;
    }
    Ok(())
}

fn resolve_sandbox_path(root: &Path, raw: &str, must_exist: bool) -> Result<PathBuf> {
    let p = Path::new(raw.trim());
    anyhow::ensure!(!raw.trim().is_empty(), "Path must not be empty");
    anyhow::ensure!(!p.is_absolute(), "Absolute paths are forbidden in sandbox");
    for comp in p.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            bail!("Path traversal forbidden in sandbox");
        }
    }
    let canon_root = std::fs::canonicalize(root).context("Invalid sandbox workspace root")?;
    let mut cur = canon_root.clone();
    for comp in p.components() {
        if let Component::Normal(seg) = comp {
            cur.push(seg);
            if let Ok(meta) = std::fs::symlink_metadata(&cur) {
                if meta.file_type().is_symlink() {
                    let resolved = std::fs::canonicalize(&cur)
                        .with_context(|| format!("Symlink target outside sandbox: {raw}"))?;
                    anyhow::ensure!(
                        resolved.starts_with(&canon_root),
                        "Symlink escapes sandbox workspace: {raw}"
                    );
                    cur = resolved;
                }
            }
        }
    }
    if must_exist {
        let resolved = std::fs::canonicalize(&cur)
            .with_context(|| format!("Path does not exist in sandbox: {raw}"))?;
        anyhow::ensure!(
            resolved.starts_with(&canon_root),
            "Resolved path escapes sandbox workspace: {raw}"
        );
        return Ok(resolved);
    }
    if let Ok(resolved) = std::fs::canonicalize(&cur) {
        anyhow::ensure!(
            resolved.starts_with(&canon_root),
            "Resolved path escapes sandbox workspace: {raw}"
        );
        return Ok(resolved);
    }
    Ok(cur)
}

async fn run_git_diff_snapshot(ws: &Path) -> Result<(String, Vec<String>, String)> {
    let mut branch_cmd = Command::new("git");
    harden_host_git_cmd(&mut branch_cmd, ws);
    branch_cmd.args(["rev-parse", "--abbrev-ref", "HEAD"]);
    let branch_out = run_command_bounded(
        &mut branch_cmd,
        "git rev-parse",
        Duration::from_secs(10),
        16 * 1024,
    )
    .await
    .ok();
    let branch = branch_out
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".into());

    let mut diff_cmd = Command::new("git");
    harden_host_git_cmd(&mut diff_cmd, ws);
    diff_cmd.args(["diff", "HEAD"]);
    let diff_out = run_command_bounded(
        &mut diff_cmd,
        "git diff",
        Duration::from_secs(15),
        1024 * 1024,
    )
    .await?;
    let mut diff = String::from_utf8_lossy(&diff_out.stdout).into_owned();
    if diff.trim().is_empty() {
        let mut fallback_cmd = Command::new("git");
        harden_host_git_cmd(&mut fallback_cmd, ws);
        fallback_cmd.args(["diff"]);
        let fallback = run_command_bounded(
            &mut fallback_cmd,
            "git diff",
            Duration::from_secs(15),
            1024 * 1024,
        )
        .await?;
        diff = String::from_utf8_lossy(&fallback.stdout).into_owned();
    }

    let mut status_cmd = Command::new("git");
    harden_host_git_cmd(&mut status_cmd, ws);
    status_cmd.args(["status", "--porcelain"]);
    let status_out = run_command_bounded(
        &mut status_cmd,
        "git status",
        Duration::from_secs(10),
        256 * 1024,
    )
    .await?;
    let mut files = Vec::new();
    for line in String::from_utf8_lossy(&status_out.stdout).lines() {
        if line.len() >= 4 {
            let raw = line[3..].trim();
            let path = raw.rsplit(" -> ").next().unwrap_or(raw).trim_matches('"');
            if !path.is_empty() {
                files.push(path.to_string());
            }
        }
    }
    Ok((diff, files, branch))
}

async fn list_sandbox_files(ws: &Path, max_files: usize) -> Result<Vec<String>> {
    let ws_clone = ws.to_path_buf();
    tokio::task::spawn_blocking(move || {
        const SKIP: &[&str] = &[".git", "target", "node_modules", ".next", "dist", "build"];
        let mut files = Vec::new();
        let mut stack = vec![ws_clone.clone()];
        while let Some(dir) = stack.pop() {
            if files.len() >= max_files {
                break;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    if !SKIP.contains(&name.as_str()) {
                        stack.push(path);
                    }
                } else if let Ok(rel) = path.strip_prefix(&ws_clone) {
                    files.push(rel.to_string_lossy().replace('\\', "/"));
                    if files.len() >= max_files {
                        break;
                    }
                }
            }
        }
        files.sort();
        Ok(files)
    })
    .await?
}

async fn run_git_commit(ws: &Path, message: &str, push: bool) -> Result<String> {
    let mut add_cmd = Command::new("git");
    harden_host_git_cmd(&mut add_cmd, ws);
    add_cmd.args(["add", "-A"]);
    let add =
        run_command_bounded(&mut add_cmd, "git add", Duration::from_secs(15), 128 * 1024).await?;
    if !add.status.success() {
        bail!(
            "git add failed: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        );
    }
    let mut commit_cmd = Command::new("git");
    harden_host_git_cmd(&mut commit_cmd, ws);
    commit_cmd.args([
        "-c",
        "user.name=codex-native",
        "-c",
        "user.email=codex-native@users.noreply.github.com",
        "commit",
        "--no-verify",
        "-m",
        message,
    ]);
    let commit = run_command_bounded(
        &mut commit_cmd,
        "git commit",
        Duration::from_secs(30),
        128 * 1024,
    )
    .await?;
    if !commit.status.success() {
        let stderr = String::from_utf8_lossy(&commit.stderr);
        let stdout = String::from_utf8_lossy(&commit.stdout);
        bail!("git commit failed: {}{}", stdout.trim(), stderr.trim());
    }
    let mut msg = String::from_utf8_lossy(&commit.stdout).trim().to_string();
    if push {
        let mut push_cmd = Command::new("git");
        harden_host_git_cmd(&mut push_cmd, ws);
        push_cmd.args(["push"]);
        let p = run_command_bounded(
            &mut push_cmd,
            "git push",
            Duration::from_secs(60),
            128 * 1024,
        )
        .await?;
        if !p.status.success() {
            msg.push_str(&format!(
                " (push failed: {})",
                String::from_utf8_lossy(&p.stderr).trim()
            ));
        } else {
            msg.push_str(" (pushed)");
        }
    }
    Ok(msg)
}

async fn run_git_create_pr(ws: &Path, title: &str, body: &str) -> Result<String> {
    let mut cmd = Command::new("gh");
    cmd.args(["pr", "create"]).current_dir(ws);
    if title.is_empty() {
        cmd.arg("--fill");
    } else {
        cmd.args(["--title", title, "--body", body]);
    }
    let out = run_command_bounded(
        &mut cmd,
        "gh pr create",
        Duration::from_secs(30),
        128 * 1024,
    )
    .await
    .context("Failed to execute `gh pr create` inside remote sandbox")?;
    if !out.status.success() {
        bail!(
            "gh pr create failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

async fn execute_sandbox_action(
    rec: &SandboxRecord,
    runtime: RuntimeMode,
    action: &str,
    args: &Value,
) -> Result<String> {
    match action {
        "exec" => {
            let cmd_str = args
                .get("command")
                .and_then(|v| v.as_str())
                .context("Missing 'command'")?;
            let timeout_secs = args
                .get("timeout_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(60)
                .clamp(1, 600);
            let mut cmd = match (runtime, &rec.container_id) {
                (RuntimeMode::Docker | RuntimeMode::Podman, Some(cid)) => {
                    let cli = runtime.as_str();
                    let mut c = Command::new(cli);
                    c.args(["exec", cid, "sh", "-lc", cmd_str]);
                    c
                }
                _ => {
                    let mut c = Command::new("sh");
                    c.args(["-c", cmd_str]).current_dir(&rec.workspace_dir);
                    c
                }
            };
            let out = run_command_bounded(
                &mut cmd,
                "Remote sandbox command",
                Duration::from_secs(timeout_secs),
                1024 * 1024,
            )
            .await?;
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let mut combined = format!("{stdout}{stderr}");
            if out.stdout_truncated || out.stderr_truncated {
                combined.push_str("\n... (output truncated)");
            }
            if !out.status.success() {
                bail!(
                    "Exit {}: {}",
                    out.status.code().unwrap_or(-1),
                    combined.trim()
                );
            }
            Ok(combined)
        }
        "read_file" => {
            let rel = args
                .get("path")
                .and_then(|v| v.as_str())
                .context("Missing 'path'")?;
            let target = resolve_sandbox_path(&rec.workspace_dir, rel, true)?;
            let offset = args
                .get("offset")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .max(1) as usize;
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(400)
                .min(4000) as usize;
            let file = tokio::fs::File::open(&target)
                .await
                .with_context(|| format!("Failed to read {rel}"))?;
            let mut reader = BufReader::new(file);
            let mut slice = Vec::new();
            let mut line_num = 0usize;
            let mut bytes_seen = 0usize;
            const MAX_READ_BYTES: usize = 2 * 1024 * 1024;
            const MAX_LINE_BYTES: usize = 64 * 1024;
            let mut line_buf = Vec::with_capacity(512);
            loop {
                line_buf.clear();
                let mut hit_eof = false;
                let mut line_truncated = false;
                loop {
                    let avail = reader
                        .fill_buf()
                        .await
                        .with_context(|| format!("Failed to read {rel}"))?;
                    if avail.is_empty() {
                        hit_eof = true;
                        break;
                    }
                    if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
                        let take = (pos + 1).min(MAX_LINE_BYTES.saturating_sub(line_buf.len()));
                        line_buf.extend_from_slice(&avail[..take]);
                        if pos + 1 > take {
                            line_truncated = true;
                        }
                        reader.consume(pos + 1);
                        break;
                    }
                    let take = avail
                        .len()
                        .min(MAX_LINE_BYTES.saturating_sub(line_buf.len()));
                    line_buf.extend_from_slice(&avail[..take]);
                    if avail.len() > take {
                        line_truncated = true;
                    }
                    let n = avail.len();
                    reader.consume(n);
                    if line_buf.len() >= MAX_LINE_BYTES {
                        // Fast-forward past remaining bytes of an oversized single line safely in 64 KiB steps.
                        loop {
                            let more = reader
                                .fill_buf()
                                .await
                                .with_context(|| format!("Failed to read {rel}"))?;
                            if more.is_empty() {
                                hit_eof = true;
                                break;
                            }
                            if let Some(nl) = more.iter().position(|&b| b == b'\n') {
                                reader.consume(nl + 1);
                                break;
                            }
                            let ml = more.len();
                            reader.consume(ml);
                            bytes_seen = bytes_seen.saturating_add(ml);
                            if bytes_seen > MAX_READ_BYTES {
                                break;
                            }
                        }
                        break;
                    }
                }
                if hit_eof && line_buf.is_empty() {
                    break;
                }
                line_num += 1;
                bytes_seen = bytes_seen.saturating_add(line_buf.len());
                if bytes_seen > MAX_READ_BYTES {
                    anyhow::ensure!(
                        !slice.is_empty(),
                        "{rel} exceeds 2 MiB read limit before offset {offset}"
                    );
                    slice.push("... (truncated at 2 MiB read limit)".to_string());
                    break;
                }
                if line_num >= offset {
                    let mut text = String::from_utf8_lossy(&line_buf)
                        .trim_end_matches(&['\r', '\n'][..])
                        .to_string();
                    if line_truncated {
                        text.push_str(" ... [line truncated]");
                    }
                    slice.push(format!("{line_num}: {text}"));
                    if slice.len() >= limit {
                        break;
                    }
                }
                if hit_eof {
                    break;
                }
            }
            Ok(slice.join("\n"))
        }
        "write_file" => {
            let rel = args
                .get("path")
                .and_then(|v| v.as_str())
                .context("Missing 'path'")?;
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let target = resolve_sandbox_path(&rec.workspace_dir, rel, false)?;
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(&target, content).await?;
            Ok(format!("Wrote {} byte(s) to {rel}", content.len()))
        }
        "edit_file" => {
            let rel = args
                .get("path")
                .and_then(|v| v.as_str())
                .context("Missing 'path'")?;
            let old_text = args
                .get("old_text")
                .or_else(|| args.get("target_content"))
                .and_then(|v| v.as_str())
                .context("Missing 'old_text'")?;
            let new_text = args
                .get("new_text")
                .or_else(|| args.get("replacement_content"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let target = resolve_sandbox_path(&rec.workspace_dir, rel, true)?;
            let meta = tokio::fs::metadata(&target).await?;
            anyhow::ensure!(
                meta.len() <= 4 * 1024 * 1024,
                "{rel} exceeds 4 MiB edit limit"
            );
            let existing = tokio::fs::read_to_string(&target).await?;
            anyhow::ensure!(
                existing.contains(old_text),
                "Target snippet not found in {rel}"
            );
            let updated = existing.replacen(old_text, new_text, 1);
            tokio::fs::write(&target, updated).await?;
            Ok(format!("Edited {rel}"))
        }
        "grep" => {
            let pat = args
                .get("pattern")
                .and_then(|v| v.as_str())
                .context("Missing 'pattern'")?;
            let re = Regex::new(pat).context("Invalid regex")?;
            let sub = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            let root = if sub == "." {
                std::fs::canonicalize(&rec.workspace_dir)?
            } else {
                resolve_sandbox_path(&rec.workspace_dir, sub, true)?
            };
            let mut hits = Vec::new();
            let mut stack = vec![root];
            while let Some(cur) = stack.pop() {
                if hits.len() >= 100 {
                    break;
                }
                let Ok(meta) = tokio::fs::symlink_metadata(&cur).await else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_file() {
                    if meta.len() > 1024 * 1024 {
                        continue;
                    }
                    if let Ok(bytes) = tokio::fs::read(&cur).await {
                        if bytes.contains(&0) {
                            continue;
                        }
                        let text = String::from_utf8_lossy(&bytes);
                        let rel = cur.strip_prefix(&rec.workspace_dir).unwrap_or(&cur);
                        for (idx, line) in text.lines().enumerate() {
                            if re.is_match(line) {
                                hits.push(format!("{}:{}: {}", rel.display(), idx + 1, line));
                                if hits.len() >= 100 {
                                    break;
                                }
                            }
                        }
                    }
                } else if meta.is_dir() {
                    if let Ok(mut rd) = tokio::fs::read_dir(&cur).await {
                        while let Ok(Some(entry)) = rd.next_entry().await {
                            let name = entry.file_name();
                            if name == ".git" || name == "target" || name == "node_modules" {
                                continue;
                            }
                            if entry.file_type().await.is_ok_and(|ft| !ft.is_symlink()) {
                                stack.push(entry.path());
                            }
                        }
                    }
                }
            }
            Ok(if hits.is_empty() {
                "No matches".into()
            } else {
                hits.join("\n")
            })
        }
        "find" => {
            let pat = args.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
            let mut files = Vec::new();
            let mut stack = vec![rec.workspace_dir.clone()];
            while let Some(cur) = stack.pop() {
                if files.len() >= 200 {
                    break;
                }
                let Ok(meta) = tokio::fs::symlink_metadata(&cur).await else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_file() {
                    let rel = cur.strip_prefix(&rec.workspace_dir).unwrap_or(&cur);
                    let rel_s = rel.to_string_lossy().replace('\\', "/");
                    if pat.is_empty() || rel_s.contains(pat) {
                        files.push(rel_s);
                    }
                } else if meta.is_dir() {
                    if let Ok(mut rd) = tokio::fs::read_dir(&cur).await {
                        while let Ok(Some(entry)) = rd.next_entry().await {
                            let name = entry.file_name();
                            if name == ".git" || name == "target" || name == "node_modules" {
                                continue;
                            }
                            if entry.file_type().await.is_ok_and(|ft| !ft.is_symlink()) {
                                stack.push(entry.path());
                            }
                        }
                    }
                }
            }
            files.sort();
            Ok(files.join("\n"))
        }
        other => bail!("Unsupported sandbox action: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_agent_core::remote_sandbox::{
        register_remote_sandbox_tools, CreateRemoteSandboxRequest, RemoteSandboxClient,
    };
    use pi_agent_core::tools::ToolRegistry;
    use pi_agent_core::ProxyConfig;

    #[tokio::test]
    async fn end_to_end_daemon_auth_sandbox_and_remote_tool_proxies() {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = DaemonState::new(DaemonConfig {
            bind_addr: addr.to_string(),
            bearer_token: "test-secret-token".into(),
            data_dir: dir.path().to_path_buf(),
            runtime: RuntimeMode::Local,
            default_image: "ubuntu:24.04".into(),
        });

        let server = tokio::spawn(async move {
            let _ = serve(listener, state).await;
        });

        let endpoint = format!("http://{addr}");
        // Wrong token must fail with 401
        let bad_client =
            RemoteSandboxClient::new(&endpoint, "wrong", &ProxyConfig::default()).unwrap();
        assert!(bad_client.health().await.is_err());

        let client = Arc::new(
            RemoteSandboxClient::new(&endpoint, "test-secret-token", &ProxyConfig::default())
                .unwrap(),
        );
        let health = client.health().await.unwrap();
        assert_eq!(health["status"], "ok");

        let sbx = client
            .create_sandbox(CreateRemoteSandboxRequest {
                repo_url: String::new(),
                branch: "main".into(),
                image: "ubuntu:24.04".into(),
                allow_network: false,
                memory_limit_mb: 512,
                cpu_limit: "1".into(),
            })
            .await
            .unwrap();
        assert_eq!(client.list_sandboxes().await.unwrap().len(), 1);

        let mut reg = ToolRegistry::new();
        register_remote_sandbox_tools(&mut reg, client.clone(), sbx.id.clone());

        reg.get("write_file")
            .unwrap()
            .execute(json!({ "path": "hello.txt", "content": "line 1\nline 2\n" }))
            .await
            .unwrap();
        let read_out = reg
            .get("read_file")
            .unwrap()
            .execute(json!({ "path": "hello.txt" }))
            .await
            .unwrap();
        assert!(read_out.contains("line 2"));

        let exec_out = reg
            .get("bash")
            .unwrap()
            .execute(json!({ "command": "cat hello.txt" }))
            .await
            .unwrap();
        assert!(exec_out.contains("line 1"));

        let grep_out = reg
            .get("grep")
            .unwrap()
            .execute(json!({ "pattern": "line 2" }))
            .await
            .unwrap();
        assert!(grep_out.contains("hello.txt:2"));

        let files = client.list_files(&sbx.id).await.unwrap();
        assert!(files.contains(&"hello.txt".to_string()));

        let snap = client.git_diff_snapshot(&sbx.id).await.unwrap();
        assert!(snap.files.contains(&"hello.txt".to_string()));

        let commit_out = client
            .git_commit(&sbx.id, "test remote commit", false)
            .await
            .unwrap();
        assert!(commit_out.contains("test remote commit"));

        let snap_after = client.git_diff_snapshot(&sbx.id).await.unwrap();
        assert!(snap_after.files.is_empty());

        client.destroy_sandbox(&sbx.id).await.unwrap();
        assert!(client.list_sandboxes().await.unwrap().is_empty());
        server.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn resolve_sandbox_path_blocks_symlink_escape_and_exec_caps_timeout_and_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "top-secret").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("escape_dir")).unwrap();
        assert!(resolve_sandbox_path(dir.path(), "escape_dir/secret.txt", true).is_err());
        assert!(resolve_sandbox_path(dir.path(), "escape_dir/new.txt", false).is_err());

        let mut trunc_cmd = Command::new("sh");
        trunc_cmd.args(["-c", "head -c 2048 /dev/zero | tr '\\0' 'z'"]);
        let trunc = run_command_bounded(&mut trunc_cmd, "trunc", Duration::from_secs(2), 64)
            .await
            .unwrap();
        assert_eq!(trunc.stdout.len(), 64);
        assert!(trunc.stdout_truncated);

        let started = std::time::Instant::now();
        let mut sleep_cmd = Command::new("sleep");
        sleep_cmd.arg("5");
        let err = run_command_bounded(&mut sleep_cmd, "sleep", Duration::from_millis(150), 1024)
            .await
            .err()
            .expect("sleep should time out");
        assert!(err.to_string().contains("timed out"));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn validates_sandbox_create_repo_url_and_container_flags() {
        assert!(validate_repo_clone_url("https://github.com/org/repo.git").is_ok());
        assert!(validate_repo_clone_url("--upload-pack=/bin/sh").is_err());
        assert!(validate_repo_clone_url("file:///etc/passwd").is_err());
        assert!(validate_repo_clone_url("ext::sh -c id").is_err());
        assert!(validate_cli_token("--privileged", "image").is_err());
        assert!(validate_cli_token("ubuntu:24.04", "image").is_ok());
    }
}
