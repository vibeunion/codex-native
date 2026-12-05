use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::RwLock;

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
    pub id: String,
    pub repo_url: String,
    pub branch: String,
    pub image: String,
    pub status: String,
    pub runtime: String,
    pub created_at: u64,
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

#[derive(Deserialize)]
struct CreateSandboxBody {
    #[serde(default)]
    repo_url: String,
    #[serde(default = "default_branch")]
    branch: String,
    #[serde(default)]
    image: String,
    #[serde(default)]
    allow_network: bool,
    #[serde(default = "default_memory_mb")]
    memory_limit_mb: u32,
    #[serde(default = "default_cpu_limit")]
    cpu_limit: String,
}

fn default_branch() -> String {
    "main".into()
}
fn default_memory_mb() -> u32 {
    2048
}
fn default_cpu_limit() -> String {
    "2".into()
}

pub async fn serve(listener: TcpListener, state: DaemonState) -> Result<()> {
    tokio::fs::create_dir_all(&state.config.data_dir).await?;
    loop {
        let (stream, _) = listener.accept().await?;
        let st = state.clone();
        tokio::spawn(async move {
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
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    anyhow::ensure!(content_len <= 8 * 1024 * 1024, "HTTP body exceeds 8 MiB");

    while buf.len() < header_end + content_len {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = buf[header_end..buf.len().min(header_end + content_len)].to_vec();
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
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.flush().await?;
    Ok(())
}

async fn handle_connection(mut stream: TcpStream, state: DaemonState) -> Result<()> {
    let Some(req) = read_http_request(&mut stream).await? else {
        return Ok(());
    };

    if !state.config.bearer_token.trim().is_empty() {
        let expected = format!("Bearer {}", state.config.bearer_token.trim());
        let authorized = req
            .headers
            .get("authorization")
            .is_some_and(|v| v.trim() == expected);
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
        Ok((code, reason, payload)) => write_json_response(&mut stream, code, reason, payload).await,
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

async fn dispatch_request(req: &ParsedHttpRequest, state: &DaemonState) -> Result<(u16, &'static str, Value)> {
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
            list.sort_by_key(|s| s.created_at);
            Ok((200, "OK", json!({ "sandboxes": list })))
        }
        ("POST", ["v1", "sandboxes"]) => {
            let body: CreateSandboxBody = if req.body.is_empty() {
                CreateSandboxBody {
                    repo_url: String::new(),
                    branch: default_branch(),
                    image: state.config.default_image.clone(),
                    allow_network: false,
                    memory_limit_mb: default_memory_mb(),
                    cpu_limit: default_cpu_limit(),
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
                json!({
                    "diff": diff,
                    "files": files,
                    "branch": branch,
                }),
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
            let title = args.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
            let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("").trim();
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

async fn create_sandbox_instance(state: &DaemonState, body: CreateSandboxBody) -> Result<SandboxRecord> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let id = format!("sbx-{:x}", nanos & 0xffff_ffff_u128);
    let ws = state.config.data_dir.join("sandboxes").join(&id);
    tokio::fs::create_dir_all(&ws).await?;

    if !body.repo_url.trim().is_empty() {
        let mut cmd = Command::new("git");
        cmd.args(["clone", "--depth", "1"]);
        if !body.branch.trim().is_empty() {
            cmd.args(["--branch", body.branch.trim()]);
        }
        cmd.arg(body.repo_url.trim()).arg(&ws);
        let out = cmd.output().await?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            bail!("git clone into sandbox failed: {stderr}");
        }
    } else {
        let _ = Command::new("git")
            .args(["init"])
            .current_dir(&ws)
            .output()
            .await;
    }

    let image = if body.image.trim().is_empty() {
        state.config.default_image.clone()
    } else {
        body.image.trim().to_string()
    };

    let container_id = match state.config.runtime {
        RuntimeMode::Docker | RuntimeMode::Podman => {
            let cli = state.config.runtime.as_str();
            let vol = format!("{}:/workspace", ws.display());
            let mem = format!("{}m", body.memory_limit_mb.clamp(256, 32768));
            let net = if body.allow_network { "bridge" } else { "none" };
            let out = Command::new(cli)
                .args([
                    "run",
                    "-d",
                    "--rm",
                    "--name",
                    &id,
                    "--memory",
                    &mem,
                    "--cpus",
                    body.cpu_limit.trim(),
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
                ])
                .output()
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

    let rec = SandboxRecord {
        id: id.clone(),
        repo_url: body.repo_url,
        branch: body.branch,
        image,
        status: "running".into(),
        runtime: state.config.runtime.as_str().into(),
        created_at: now,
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
            let _ = Command::new(cli).args(["rm", "-f", &cid]).output().await;
        }
        let _ = tokio::fs::remove_dir_all(&rec.workspace_dir).await;
    }
    Ok(())
}

fn resolve_sandbox_path(root: &Path, raw: &str) -> Result<PathBuf> {
    let p = Path::new(raw.trim());
    anyhow::ensure!(!raw.trim().is_empty(), "Path must not be empty");
    anyhow::ensure!(!p.is_absolute(), "Absolute paths are forbidden in sandbox");
    for comp in p.components() {
        if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
            bail!("Path traversal forbidden in sandbox");
        }
    }
    Ok(root.join(p))
}

async fn run_git_diff_snapshot(ws: &Path) -> Result<(String, Vec<String>, String)> {
    let branch_out = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(ws)
        .output()
        .await
        .ok();
    let branch = branch_out
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".into());

    let diff_out = Command::new("git")
        .args(["diff", "HEAD"])
        .current_dir(ws)
        .output()
        .await?;
    let mut diff = String::from_utf8_lossy(&diff_out.stdout).into_owned();
    if diff.trim().is_empty() {
        let fallback = Command::new("git")
            .args(["diff"])
            .current_dir(ws)
            .output()
            .await?;
        diff = String::from_utf8_lossy(&fallback.stdout).into_owned();
    }

    let status_out = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(ws)
        .output()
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
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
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
    let add = Command::new("git")
        .args(["add", "-A"])
        .current_dir(ws)
        .output()
        .await?;
    if !add.status.success() {
        bail!("git add failed: {}", String::from_utf8_lossy(&add.stderr).trim());
    }
    let commit = Command::new("git")
        .args([
            "-c",
            "user.name=codex-native",
            "-c",
            "user.email=codex-native@users.noreply.github.com",
            "commit",
            "-m",
            message,
        ])
        .current_dir(ws)
        .output()
        .await?;
    if !commit.status.success() {
        let stderr = String::from_utf8_lossy(&commit.stderr);
        let stdout = String::from_utf8_lossy(&commit.stdout);
        bail!("git commit failed: {}{}", stdout.trim(), stderr.trim());
    }
    let mut msg = String::from_utf8_lossy(&commit.stdout).trim().to_string();
    if push {
        let p = Command::new("git")
            .args(["push"])
            .current_dir(ws)
            .output()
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
    let out = cmd
        .output()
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
            let fut = async {
                match (runtime, &rec.container_id) {
                    (RuntimeMode::Docker | RuntimeMode::Podman, Some(cid)) => {
                        let cli = runtime.as_str();
                        Command::new(cli)
                            .args(["exec", cid, "sh", "-lc", cmd_str])
                            .stdout(Stdio::piped())
                            .stderr(Stdio::piped())
                            .output()
                            .await
                    }
                    _ => {
                        Command::new("sh")
                            .args(["-c", cmd_str])
                            .current_dir(&rec.workspace_dir)
                            .stdout(Stdio::piped())
                            .stderr(Stdio::piped())
                            .output()
                            .await
                    }
                }
            };
            let out = tokio::time::timeout(Duration::from_secs(timeout_secs), fut)
                .await
                .context("Remote sandbox command timed out")??;
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let combined = format!("{stdout}{stderr}");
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
            let rel = args.get("path").and_then(|v| v.as_str()).context("Missing 'path'")?;
            let target = resolve_sandbox_path(&rec.workspace_dir, rel)?;
            let text = tokio::fs::read_to_string(&target)
                .await
                .with_context(|| format!("Failed to read {rel}"))?;
            let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(1).max(1) as usize;
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(400) as usize;
            let slice: Vec<String> = text
                .lines()
                .enumerate()
                .skip(offset - 1)
                .take(limit)
                .map(|(i, l)| format!("{}: {l}", i + 1))
                .collect();
            Ok(slice.join("\n"))
        }
        "write_file" => {
            let rel = args.get("path").and_then(|v| v.as_str()).context("Missing 'path'")?;
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let target = resolve_sandbox_path(&rec.workspace_dir, rel)?;
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(&target, content).await?;
            Ok(format!("Wrote {} byte(s) to {rel}", content.len()))
        }
        "edit_file" => {
            let rel = args.get("path").and_then(|v| v.as_str()).context("Missing 'path'")?;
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
            let target = resolve_sandbox_path(&rec.workspace_dir, rel)?;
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
            let pat = args.get("pattern").and_then(|v| v.as_str()).context("Missing 'pattern'")?;
            let re = Regex::new(pat).context("Invalid regex")?;
            let sub = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            let root = if sub == "." {
                rec.workspace_dir.clone()
            } else {
                resolve_sandbox_path(&rec.workspace_dir, sub)?
            };
            let mut hits = Vec::new();
            let mut stack = vec![root];
            while let Some(cur) = stack.pop() {
                if hits.len() >= 100 {
                    break;
                }
                if cur.is_file() {
                    if let Ok(text) = tokio::fs::read_to_string(&cur).await {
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
                } else if let Ok(mut rd) = tokio::fs::read_dir(&cur).await {
                    while let Ok(Some(entry)) = rd.next_entry().await {
                        let name = entry.file_name();
                        if name == ".git" || name == "target" || name == "node_modules" {
                            continue;
                        }
                        stack.push(entry.path());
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
                if cur.is_file() {
                    let rel = cur.strip_prefix(&rec.workspace_dir).unwrap_or(&cur);
                    let rel_s = rel.to_string_lossy().replace('\\', "/");
                    if pat.is_empty() || rel_s.contains(pat) {
                        files.push(rel_s);
                    }
                } else if let Ok(mut rd) = tokio::fs::read_dir(&cur).await {
                    while let Ok(Some(entry)) = rd.next_entry().await {
                        let name = entry.file_name();
                        if name == ".git" || name == "target" || name == "node_modules" {
                            continue;
                        }
                        stack.push(entry.path());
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
        let bad_client = RemoteSandboxClient::new(&endpoint, "wrong", &ProxyConfig::default()).unwrap();
        assert!(bad_client.health().await.is_err());

        let client = Arc::new(
            RemoteSandboxClient::new(&endpoint, "test-secret-token", &ProxyConfig::default()).unwrap(),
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
}
