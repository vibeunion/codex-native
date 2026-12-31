use super::bridge::{self, BridgeClient};
use super::ws::CdpWebSocket;
use super::{
    default_profile_dir, describe_page_condition, discover_browser_binaries, validate_browser_url,
    BrowserBackend, BrowserClickOptions, BrowserDragOptions, BrowserEvalResult,
    BrowserHoverOptions, BrowserOpenOptions, BrowserScreenshot, BrowserScreenshotOptions,
    BrowserScrollOptions, BrowserSnapshot, BrowserTypeOptions, CdpStyleAdjustPatch, CdpTabInfo,
    MouseButtonKind,
};
use crate::tools::image_utils::{process_encoded_image, DEFAULT_JPEG_QUALITY};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex};
use tokio::time::{sleep, timeout, Instant};

const CDP_COMMAND_TIMEOUT: Duration = Duration::from_secs(20);

const CDP_DIAGNOSTICS_HOOK_SCRIPT: &str = r#"(() => {
    if (window.__codex_diag_installed__) return true;
    window.__codex_diag_installed__ = true;
    window.__codex_errors__ = Array.isArray(window.__codex_errors__) ? window.__codex_errors__ : [];
    window.__codex_console__ = Array.isArray(window.__codex_console__) ? window.__codex_console__ : [];
    window.__codex_net_failures__ = Array.isArray(window.__codex_net_failures__) ? window.__codex_net_failures__ : [];

    const pushBounded = (arr, item, cap) => {
        arr.push(item);
        if (arr.length > cap) arr.splice(0, arr.length - cap);
    };

    for (const level of ['log', 'info', 'warn', 'error']) {
        const orig = console[level];
        if (typeof orig === 'function') {
            console[level] = function(...args) {
                try {
                    const msg = args.map((a) => {
                        if (typeof a === 'string') return a;
                        try { return JSON.stringify(a); } catch (_) { return String(a); }
                    }).join(' ').slice(0, 500);
                    pushBounded(window.__codex_console__, { level, message: msg, ts: Date.now() }, 80);
                    if (level === 'error') {
                        pushBounded(window.__codex_errors__, msg, 40);
                    }
                } catch (_) {}
                return orig.apply(this, args);
            };
        }
    }

    window.addEventListener('error', (e) => {
        const msg = String(e.message || e.type || 'error');
        pushBounded(window.__codex_errors__, msg, 40);
        pushBounded(window.__codex_console__, { level: 'error', message: msg, ts: Date.now() }, 80);
    });
    window.addEventListener('unhandledrejection', (e) => {
        const msg = String(e.reason || 'unhandledrejection');
        pushBounded(window.__codex_errors__, msg, 40);
        pushBounded(window.__codex_console__, { level: 'error', message: msg, ts: Date.now() }, 80);
    });

    if (typeof window.fetch === 'function') {
        const origFetch = window.fetch;
        window.fetch = async function(...args) {
            const url = typeof args[0] === 'string' ? args[0] : (args[0] && args[0].url) || '';
            const method = (args[1] && args[1].method) || (args[0] && args[0].method) || 'GET';
            const t0 = performance.now();
            try {
                const resp = await origFetch.apply(this, args);
                if (!resp.ok) {
                    pushBounded(window.__codex_net_failures__, {
                        method: String(method).toUpperCase(),
                        url: String(url).slice(0, 300),
                        status: resp.status,
                        duration_ms: Math.round(performance.now() - t0),
                        error: resp.statusText || 'HTTP error'
                    }, 40);
                }
                return resp;
            } catch (err) {
                pushBounded(window.__codex_net_failures__, {
                    method: String(method).toUpperCase(),
                    url: String(url).slice(0, 300),
                    status: 0,
                    duration_ms: Math.round(performance.now() - t0),
                    error: String(err && err.message ? err.message : err)
                }, 40);
                throw err;
            }
        };
    }

    if (typeof window.XMLHttpRequest === 'function' && window.XMLHttpRequest.prototype) {
        const origOpen = window.XMLHttpRequest.prototype.open;
        const origSend = window.XMLHttpRequest.prototype.send;
        window.XMLHttpRequest.prototype.open = function(method, url, ...rest) {
            this.__codex_xhr_meta__ = {
                method: String(method || 'GET').toUpperCase(),
                url: String(url || '').slice(0, 300),
                t0: 0
            };
            return origOpen.call(this, method, url, ...rest);
        };
        window.XMLHttpRequest.prototype.send = function(...args) {
            if (this.__codex_xhr_meta__) {
                this.__codex_xhr_meta__.t0 = performance.now();
                this.addEventListener('loadend', () => {
                    try {
                        const m = this.__codex_xhr_meta__;
                        if (!m) return;
                        const st = typeof this.status === 'number' ? this.status : 0;
                        if (st === 0 || st >= 400) {
                            pushBounded(window.__codex_net_failures__, {
                                method: m.method,
                                url: m.url,
                                status: st,
                                duration_ms: Math.round(performance.now() - m.t0),
                                error: this.statusText || (st === 0 ? 'XHR network error' : 'XHR HTTP error')
                            }, 40);
                        }
                    } catch (_) {}
                }, { once: true });
            }
            return origSend.apply(this, args);
        };
    }
    return true;
})()"#;

#[derive(Debug, Clone)]
struct SnapshotRef {
    x: f64,
    y: f64,
}

struct BrowserSession {
    ws: Option<CdpWebSocket>,
    bridge: Option<BridgeClient>,
    next_id: u64,
    child: Option<Child>,
    refs: HashMap<String, SnapshotRef>,
    browser_name: String,
    debugger_url: String,
    http_base: Option<String>,
    active_target_id: Option<String>,
}

impl BrowserSession {
    async fn send_cdp(&mut self, method: &str, params: Value) -> Result<Value> {
        if let Some(client) = self.bridge.clone() {
            return client
                .call("cdp", json!({ "method": method, "params": params }))
                .await
                .with_context(|| format!("Browser bridge CDP '{method}' failed"));
        }
        let id = self.next_id;
        self.next_id += 1;

        let request = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let ws = self
            .ws
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Browser session has no active transport"))?;
        ws.send_text(&request.to_string()).await?;

        let deadline = Instant::now() + CDP_COMMAND_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                bail!("CDP command '{method}' timed out");
            }
            let raw = timeout(remaining, ws.recv_text())
                .await
                .with_context(|| format!("CDP command '{method}' timed out"))??;
            let parsed: Value = serde_json::from_str(&raw)
                .with_context(|| format!("Invalid JSON from CDP for '{method}'"))?;
            if parsed.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(error) = parsed.get("error") {
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown CDP error");
                    bail!("CDP '{method}' failed: {message}");
                }
                return Ok(parsed.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    async fn eval_json(&mut self, expression: &str, await_promise: bool) -> Result<Value> {
        let result = self
            .send_cdp(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": await_promise,
                }),
            )
            .await?;
        if let Some(details) = result.get("exceptionDetails") {
            let text = details
                .get("exception")
                .and_then(|e| e.get("description").or_else(|| e.get("value")))
                .and_then(Value::as_str)
                .or_else(|| details.get("text").and_then(Value::as_str))
                .unwrap_or("JavaScript evaluation threw an exception");
            bail!("{text}");
        }
        Ok(result
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    async fn enable_core_and_diagnostics(&mut self) -> Result<()> {
        self.send_cdp("Page.enable", json!({})).await?;
        self.send_cdp("Runtime.enable", json!({})).await?;
        self.send_cdp("DOM.enable", json!({})).await?;
        let _ = self.send_cdp("Performance.enable", json!({})).await;
        let _ = self
            .send_cdp(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({ "source": CDP_DIAGNOSTICS_HOOK_SCRIPT }),
            )
            .await;
        let _ = self.eval_json(CDP_DIAGNOSTICS_HOOK_SCRIPT, false).await;
        Ok(())
    }
}

fn extract_target_id_from_ws(ws_url: &str) -> Option<String> {
    let (_, id) = ws_url.rsplit_once("/devtools/page/")?;
    let clean = id.split(['?', '/']).next()?.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

fn derive_http_base_from_endpoint(endpoint: &str) -> Option<String> {
    let parsed = url::Url::parse(endpoint.trim()).ok()?;
    let host = parsed.host_str()?;
    let port = parsed.port_or_known_default()?;
    let scheme = match parsed.scheme() {
        "https" | "wss" => "https",
        _ => "http",
    };
    Some(format!("{scheme}://{host}:{port}"))
}

pub struct CdpBrowserBackend {
    http: reqwest::Client,
    session: Mutex<Option<BrowserSession>>,
}

impl Default for CdpBrowserBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl CdpBrowserBackend {
    pub fn new() -> Self {
        Self {
            http: super::shared_cdp_http_client(),
            session: Mutex::new(None),
        }
    }

    async fn resolve_page_ws_url(&self, cdp_url: &str) -> Result<(String, String)> {
        let trimmed = cdp_url.trim().trim_end_matches('/');
        if trimmed.starts_with("ws://") {
            if trimmed.contains("/devtools/page/") {
                let http_base =
                    derive_http_base_from_endpoint(trimmed).unwrap_or_else(|| trimmed.to_string());
                return Ok((trimmed.to_string(), http_base));
            }
            let parsed = url::Url::parse(trimmed).context("Invalid CDP WebSocket URL")?;
            let host = parsed.host_str().unwrap_or("127.0.0.1");
            let port = parsed.port_or_known_default().unwrap_or(9222);
            let http_base = format!("http://{host}:{port}");
            let page_ws = self.pick_or_create_page_ws(&http_base).await?;
            return Ok((page_ws, http_base));
        }

        if trimmed.starts_with("http://") {
            let page_ws = self.pick_or_create_page_ws(trimmed).await?;
            return Ok((page_ws, trimmed.to_string()));
        }

        bail!("cdp_url must start with http:// or ws://")
    }

    async fn query_raw_targets(&self, http_base: &str) -> Result<Vec<Value>> {
        let list_url = format!("{http_base}/json/list");
        let list_resp = self
            .http
            .get(&list_url)
            .send()
            .await
            .with_context(|| format!("Failed to query CDP targets at {list_url}"))?;
        let list_body =
            cnx_providers::proxy::read_response_text_bounded(list_resp, 2 * 1024 * 1024)
                .await
                .with_context(|| format!("Failed to read CDP targets from {list_url}"))?;
        let targets: Value =
            serde_json::from_str(&list_body).context("Invalid JSON from CDP /json/list")?;
        Ok(targets.as_array().cloned().unwrap_or_default())
    }

    async fn pick_or_create_page_ws(&self, http_base: &str) -> Result<String> {
        let arr = self.query_raw_targets(http_base).await?;
        let targets = Value::Array(arr);
        if let Some(ws_url) = first_page_ws_url(&targets) {
            return Ok(ws_url);
        }

        let new_url = format!("{http_base}/json/new?about:blank");
        let created_resp = match self.http.put(&new_url).send().await {
            Ok(resp) if resp.status().is_success() => resp,
            _ => self
                .http
                .get(&new_url)
                .send()
                .await
                .context("Failed to open a new CDP target tab")?,
        };
        let created_body =
            cnx_providers::proxy::read_response_text_bounded(created_resp, 2 * 1024 * 1024)
                .await
                .context("Failed to read CDP /json/new response")?;
        let created_val: Value =
            serde_json::from_str(&created_body).context("Invalid JSON from CDP /json/new")?;
        created_val
            .get("webSocketDebuggerUrl")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| anyhow::anyhow!("CDP target is missing webSocketDebuggerUrl"))
    }

    async fn spawn_and_connect(&self, options: &BrowserOpenOptions) -> Result<BrowserSession> {
        let (executable, browser_name) = if let Some(path) = &options.executable_path {
            let candidate = PathBuf::from(path);
            if !candidate.is_file() {
                bail!("Browser executable not found: {}", candidate.display());
            }
            (candidate, "Custom Browser".to_string())
        } else {
            let binaries = discover_browser_binaries();
            let first = binaries.into_iter().next().ok_or_else(|| {
                anyhow::anyhow!(
                    "No Chromium/Chrome/Edge browser executable found on this machine. \
                     Set CODEX_BROWSER_PATH or pass executable_path / cdp_url."
                )
            })?;
            (first.executable_path, first.name)
        };

        let base_profile_root = default_profile_dir();
        let profile_dir = if let Some(rel) = options
            .user_data_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let rel_path = PathBuf::from(rel);
            anyhow::ensure!(
                !rel_path.is_absolute()
                    && !rel_path.components().any(|c| matches!(
                        c,
                        std::path::Component::ParentDir
                            | std::path::Component::RootDir
                            | std::path::Component::Prefix(_)
                    )),
                "Browser profile user_data_dir must stay inside managed browser profiles directory"
            );
            base_profile_root.join(rel_path)
        } else {
            base_profile_root.clone()
        };
        std::fs::create_dir_all(&profile_dir).with_context(|| {
            format!(
                "Failed to create browser profile dir {}",
                profile_dir.display()
            )
        })?;
        let canon_base = std::fs::canonicalize(&base_profile_root).unwrap_or(base_profile_root);
        let canon_profile = std::fs::canonicalize(&profile_dir)?;
        anyhow::ensure!(
            canon_profile.starts_with(&canon_base),
            "Browser profile directory escaped managed root"
        );
        let active_port_file = canon_profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&active_port_file);

        let mut cmd = Command::new(&executable);
        cnx_protocol::process::hide_std_console_window(cmd.as_std_mut());
        cmd.arg("--remote-debugging-port=0")
            .arg(format!("--user-data-dir={}", canon_profile.display()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-background-networking")
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if options.headless {
            cmd.arg("--headless=new");
        }
        cmd.arg("about:blank");

        let mut child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn browser {}", executable.display()))?;

        let stderr = child.stderr.take();
        let (ws_tx, ws_rx) = oneshot::channel::<String>();
        if let Some(stderr) = stderr {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                let mut tx = Some(ws_tx);
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(found) = extract_devtools_ws(&line) {
                        if let Some(sender) = tx.take() {
                            let _ = sender.send(found);
                        }
                    }
                }
            });
        }

        let debugger_endpoint = wait_for_devtools_endpoint(ws_rx, &active_port_file).await?;
        let (page_ws_url, debugger_url) = self.resolve_page_ws_url(&debugger_endpoint).await?;
        let active_target_id = extract_target_id_from_ws(&page_ws_url);
        let http_base = derive_http_base_from_endpoint(&debugger_url);
        let ws = CdpWebSocket::connect(&page_ws_url).await?;
        Ok(BrowserSession {
            ws: Some(ws),
            bridge: None,
            next_id: 1,
            child: Some(child),
            refs: HashMap::new(),
            browser_name,
            debugger_url,
            http_base,
            active_target_id,
        })
    }

    async fn switch_session_to_target(
        &self,
        session: &mut BrowserSession,
        target_val: &Value,
    ) -> Result<CdpTabInfo> {
        let ws_url = target_val
            .get("webSocketDebuggerUrl")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Target tab is missing webSocketDebuggerUrl"))?;
        let tab_id = target_val
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| extract_target_id_from_ws(ws_url))
            .unwrap_or_default();
        let new_ws = CdpWebSocket::connect(ws_url).await?;
        if let Some(mut old_ws) = session.ws.replace(new_ws) {
            let _ = old_ws.close().await;
        }
        session.next_id = 1;
        session.refs.clear();
        session.active_target_id = (!tab_id.is_empty()).then(|| tab_id.clone());
        session.enable_core_and_diagnostics().await?;

        let title = target_val
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let url = target_val
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok(CdpTabInfo {
            id: tab_id,
            title,
            url,
            active: true,
        })
    }
}

async fn resolve_session_target(
    session: &mut BrowserSession,
    ref_id: Option<&str>,
    selector: Option<&str>,
    x: Option<f64>,
    y: Option<f64>,
    action_name: &str,
) -> Result<(f64, f64, String)> {
    if let Some(rid) = ref_id {
        let escaped = serde_json::to_string(rid)?;
        let fresh = locate_element_center(
            session,
            &format!(
                "((window.__codex_ref_map__ && window.__codex_ref_map__.get({escaped})) || document.querySelector('[data-codex-ref=' + {escaped} + ']'))"
            ),
        )
        .await?;
        match fresh {
            Some((cx, cy)) => Ok((cx, cy, format!("ref {rid}"))),
            None => match session.refs.get(rid) {
                Some(cached) => Ok((cached.x, cached.y, format!("cached ref {rid}"))),
                None => bail!("Snapshot element '{rid}' not found. Run snapshot first."),
            },
        }
    } else if let Some(sel) = selector {
        let escaped = serde_json::to_string(sel)?;
        let (cx, cy) =
            locate_element_center(session, &format!("document.querySelector({escaped})"))
                .await?
                .ok_or_else(|| anyhow::anyhow!("Selector '{sel}' matched no element"))?;
        Ok((cx, cy, format!("selector '{sel}'")))
    } else if let (Some(px), Some(py)) = (x, y) {
        Ok((px, py, format!("coordinates ({px:.1}, {py:.1})")))
    } else {
        bail!("{action_name} requires ref_id, selector, or both x and y coordinates")
    }
}

fn discover_local_active_cdp_endpoint() -> Option<String> {
    for port in [9222u16, 9229, 9333] {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(80)).is_ok() {
            return Some(format!("http://127.0.0.1:{port}"));
        }
    }
    let status = bridge::browser_bridge_status();
    if status.extension_connected && status.authorized_tab_id.is_some() {
        return Some(bridge::BRIDGE_ENDPOINT.to_string());
    }
    None
}

#[async_trait]
impl BrowserBackend for CdpBrowserBackend {
    async fn open(&self, options: BrowserOpenOptions) -> Result<String> {
        if let Some(url) = &options.url {
            validate_browser_url(url)?;
        }

        self.close().await?;

        let effective_cdp_url = options.cdp_url.clone().or_else(|| {
            if options.attach_existing {
                discover_local_active_cdp_endpoint()
            } else {
                None
            }
        });

        let mut session = if let Some(cdp_url) = &effective_cdp_url {
            if bridge::is_bridge_endpoint(cdp_url) {
                let client = bridge::connect_bridge_client().await?;
                let status = bridge::browser_bridge_status();
                BrowserSession {
                    ws: None,
                    bridge: Some(client),
                    next_id: 1,
                    child: None,
                    refs: HashMap::new(),
                    browser_name: "Codex Native Browser Bridge (Extension)".into(),
                    debugger_url: bridge::BRIDGE_ENDPOINT.into(),
                    http_base: None,
                    active_target_id: status.authorized_tab_id,
                }
            } else {
                let (page_ws_url, debugger_url) = self.resolve_page_ws_url(cdp_url).await?;
                let active_target_id = extract_target_id_from_ws(&page_ws_url);
                let http_base = derive_http_base_from_endpoint(&debugger_url);
                let ws = CdpWebSocket::connect(&page_ws_url).await?;
                BrowserSession {
                    ws: Some(ws),
                    bridge: None,
                    next_id: 1,
                    child: None,
                    refs: HashMap::new(),
                    browser_name: "Attached CDP Browser".into(),
                    debugger_url,
                    http_base,
                    active_target_id,
                }
            }
        } else {
            self.spawn_and_connect(&options).await?
        };

        session.enable_core_and_diagnostics().await?;
        apply_site_download_behavior(&mut session, options.url.as_deref()).await;

        if let Some(url) = &options.url {
            navigate_session(&mut session, url, 15).await?;
            let _ = session.eval_json(CDP_DIAGNOSTICS_HOOK_SCRIPT, false).await;
        }

        let summary = format!(
            "Browser ready ({}) at {}",
            session.browser_name, session.debugger_url
        );
        *self.session.lock().await = Some(session);
        Ok(summary)
    }

    async fn navigate(&self, url: &str, timeout_secs: u64) -> Result<(String, String)> {
        validate_browser_url(url)?;
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        session.refs.clear();
        apply_site_download_behavior(session, Some(url)).await;
        let res = navigate_session(session, url, timeout_secs).await?;
        let _ = session.eval_json(CDP_DIAGNOSTICS_HOOK_SCRIPT, false).await;
        Ok(res)
    }

    async fn snapshot(
        &self,
        max_nodes: usize,
        include_text: bool,
        viewport_only: bool,
    ) -> Result<BrowserSnapshot> {
        let capped = max_nodes.clamp(1, 300);
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        capture_snapshot_on_session(session, capped, include_text, viewport_only).await
    }

    async fn click(&self, options: BrowserClickOptions) -> Result<String> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;

        let (x, y, target_desc) = resolve_session_target(
            session,
            options.ref_id.as_deref(),
            options.selector.as_deref(),
            options.x,
            options.y,
            "click",
        )
        .await?;

        let button = match options.button {
            MouseButtonKind::Left => "left",
            MouseButtonKind::Right => "right",
            MouseButtonKind::Middle => "middle",
        };
        let clicks = if options.double_click { 2 } else { 1 };

        session
            .send_cdp(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseMoved",
                    "x": x,
                    "y": y,
                }),
            )
            .await?;

        for click_index in 1..=clicks {
            session
                .send_cdp(
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": "mousePressed",
                        "x": x,
                        "y": y,
                        "button": button,
                        "clickCount": click_index,
                    }),
                )
                .await?;
            session
                .send_cdp(
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": "mouseReleased",
                        "x": x,
                        "y": y,
                        "button": button,
                        "clickCount": click_index,
                    }),
                )
                .await?;
        }

        Ok(format!(
            "Clicked {target_desc} with {button} button at ({x:.1}, {y:.1})"
        ))
    }

    async fn hover(&self, options: BrowserHoverOptions) -> Result<(String, Option<(f64, f64)>)> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        let (x, y, target_desc) = resolve_session_target(
            session,
            options.ref_id.as_deref(),
            options.selector.as_deref(),
            options.x,
            options.y,
            "hover",
        )
        .await?;
        session
            .send_cdp(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseMoved",
                    "x": x,
                    "y": y,
                }),
            )
            .await?;
        Ok((
            format!("Hovered {target_desc} at ({x:.1}, {y:.1})"),
            Some((x, y)),
        ))
    }

    async fn scroll(&self, options: BrowserScrollOptions) -> Result<(String, Option<(f64, f64)>)> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        let (x, y, target_desc) = if options.ref_id.is_some()
            || options.selector.is_some()
            || (options.x.is_some() && options.y.is_some())
        {
            resolve_session_target(
                session,
                options.ref_id.as_deref(),
                options.selector.as_deref(),
                options.x,
                options.y,
                "scroll",
            )
            .await?
        } else {
            (640.0, 360.0, "viewport".to_string())
        };
        session
            .send_cdp(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseWheel",
                    "x": x,
                    "y": y,
                    "deltaX": options.delta_x,
                    "deltaY": options.delta_y,
                }),
            )
            .await?;
        Ok((
            format!(
                "Scrolled {target_desc} (dx={:.0}, dy={:.0}) at ({x:.1}, {y:.1})",
                options.delta_x, options.delta_y
            ),
            Some((x, y)),
        ))
    }

    async fn drag(&self, options: BrowserDragOptions) -> Result<(String, Option<(f64, f64)>)> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        let (sx, sy, from_desc) = resolve_session_target(
            session,
            options.ref_id.as_deref(),
            options.selector.as_deref(),
            options.x,
            options.y,
            "drag start",
        )
        .await?;
        let (ex, ey, to_desc) = resolve_session_target(
            session,
            options.to_ref_id.as_deref(),
            options.to_selector.as_deref(),
            options.to_x,
            options.to_y,
            "drag destination",
        )
        .await?;

        session
            .send_cdp(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseMoved", "x": sx, "y": sy }),
            )
            .await?;
        session
            .send_cdp(
                "Input.dispatchMouseEvent",
                json!({ "type": "mousePressed", "x": sx, "y": sy, "button": "left", "clickCount": 1 }),
            )
            .await?;
        for step in 1..=8 {
            let t = step as f64 / 8.0;
            let mx = sx + (ex - sx) * t;
            let my = sy + (ey - sy) * t;
            session
                .send_cdp(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mouseMoved", "x": mx, "y": my, "buttons": 1 }),
                )
                .await?;
            sleep(Duration::from_millis(10)).await;
        }
        session
            .send_cdp(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseReleased", "x": ex, "y": ey, "button": "left", "clickCount": 1 }),
            )
            .await?;
        Ok((
            format!("Dragged {from_desc} to {to_desc} at ({ex:.1}, {ey:.1})"),
            Some((ex, ey)),
        ))
    }

    async fn type_text(&self, options: BrowserTypeOptions) -> Result<String> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;

        if let Some(ref_id) = options.ref_id.as_deref() {
            let escaped = serde_json::to_string(ref_id)?;
            focus_and_optionally_clear(
                session,
                &format!(
                    "((window.__codex_ref_map__ && window.__codex_ref_map__.get({escaped})) || document.querySelector('[data-codex-ref=' + {escaped} + ']'))"
                ),
                options.clear,
            )
            .await?;
        } else if let Some(selector) = options.selector.as_deref() {
            let escaped = serde_json::to_string(selector)?;
            focus_and_optionally_clear(
                session,
                &format!("document.querySelector({escaped})"),
                options.clear,
            )
            .await?;
        } else if options.clear {
            session
                .eval_json(
                    "(() => { const el = document.activeElement; if (el && 'value' in el) { el.value = ''; el.dispatchEvent(new Event('input', {bubbles: true})); } })()",
                    false,
                )
                .await?;
        }

        session
            .send_cdp("Input.insertText", json!({ "text": options.text }))
            .await?;

        if options.submit {
            session
                .send_cdp(
                    "Input.dispatchKeyEvent",
                    json!({
                        "type": "rawKeyDown",
                        "key": "Enter",
                        "code": "Enter",
                        "windowsVirtualKeyCode": 13,
                        "nativeVirtualKeyCode": 13,
                    }),
                )
                .await?;
            session
                .send_cdp(
                    "Input.dispatchKeyEvent",
                    json!({
                        "type": "keyUp",
                        "key": "Enter",
                        "code": "Enter",
                        "windowsVirtualKeyCode": 13,
                        "nativeVirtualKeyCode": 13,
                    }),
                )
                .await?;
        }

        Ok(format!(
            "Typed {} character(s){}",
            options.text.chars().count(),
            if options.submit {
                " and pressed Enter"
            } else {
                ""
            }
        ))
    }

    async fn wait_for(
        &self,
        selector: Option<&str>,
        text: Option<&str>,
        timeout_ms: u64,
    ) -> Result<String> {
        let sel_json = serde_json::to_string(&selector.unwrap_or(""))?;
        let txt_json = serde_json::to_string(&text.unwrap_or(""))?;
        let probe_js = format!(
            r#"(() => {{
                const sel = {sel_json};
                const txt = {txt_json};
                let selOk = true;
                if (sel) {{
                    const el = document.querySelector(sel);
                    if (!el) selOk = false;
                    else {{
                        const r = el.getBoundingClientRect();
                        selOk = r.width > 0 && r.height > 0;
                    }}
                }}
                let txtOk = true;
                if (txt) {{
                    const bodyTxt = (document.body && document.body.innerText) || '';
                    txtOk = bodyTxt.toLowerCase().includes(txt.toLowerCase());
                }}
                return selOk && txtOk;
            }})()"#
        );
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(100, 20_000));
        loop {
            {
                let mut guard = self.session.lock().await;
                let session = require_session(&mut guard)?;
                if session
                    .eval_json(&probe_js, false)
                    .await
                    .ok()
                    .and_then(|v| v.as_bool())
                    == Some(true)
                {
                    return Ok(format!(
                        "Condition satisfied ({})",
                        describe_page_condition(selector, text)
                    ));
                }
            }
            if Instant::now() >= deadline {
                bail!(
                    "Timed out after {}ms waiting for page condition ({})",
                    timeout_ms,
                    describe_page_condition(selector, text)
                );
            }
            sleep(Duration::from_millis(160)).await;
        }
    }

    async fn console_log(&self, level_filter: Option<&str>, clear: bool) -> Result<Value> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        let lvl_json = serde_json::to_string(&level_filter.unwrap_or("all"))?;
        let clr = if clear { "true" } else { "false" };
        let script = format!(
            r#"(() => {{
                const filter = ({lvl_json} || 'all').toLowerCase();
                const all = Array.isArray(window.__codex_console__) ? window.__codex_console__ : [];
                const errors = Array.isArray(window.__codex_errors__) ? window.__codex_errors__.slice() : [];
                const entries = filter === 'all' ? all.slice() : all.filter((e) => e.level === filter);
                if ({clr}) {{
                    window.__codex_console__ = [];
                    window.__codex_errors__ = [];
                }}
                return {{ url: location.href || '', count: entries.length, entries, unhandled_errors: errors }};
            }})()"#
        );
        session.eval_json(&script, false).await
    }

    async fn network_log(&self, only_failed: bool, url_filter: Option<&str>) -> Result<Value> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        let needle_json = serde_json::to_string(&url_filter.unwrap_or(""))?;
        let failed_only = if only_failed { "true" } else { "false" };
        let script = format!(
            r#"(() => {{
                const needle = ({needle_json} || '').toLowerCase();
                const onlyFailed = {failed_only};
                const resEntries = (performance.getEntriesByType ? performance.getEntriesByType('resource') : [])
                    .map((r) => ({{
                        url: r.name,
                        initiator: r.initiatorType || 'other',
                        status: typeof r.responseStatus === 'number' ? r.responseStatus : 200,
                        duration_ms: Math.round(r.duration || 0),
                        transfer_bytes: r.transferSize || 0
                    }}));
                const hookFailures = Array.isArray(window.__codex_net_failures__) ? window.__codex_net_failures__ : [];
                let items = resEntries.filter((e) => !needle || e.url.toLowerCase().includes(needle));
                if (onlyFailed) {{
                    items = items.filter((e) => e.status >= 400 || e.status === 0);
                }}
                const failures = hookFailures.filter((f) => !needle || String(f.url || '').toLowerCase().includes(needle));
                return {{
                    url: location.href || '',
                    total_resources: resEntries.length,
                    returned: items.slice(-60),
                    fetch_xhr_failures: failures.slice(-30)
                }};
            }})()"#
        );
        session.eval_json(&script, false).await
    }

    async fn perf_metrics(&self) -> Result<Value> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        let cdp_metrics = session
            .send_cdp("Performance.getMetrics", json!({}))
            .await
            .unwrap_or_else(|_| json!({ "metrics": [] }));
        let mut metric_map = serde_json::Map::new();
        if let Some(arr) = cdp_metrics.get("metrics").and_then(Value::as_array) {
            for item in arr {
                if let (Some(k), Some(v)) = (
                    item.get("name").and_then(Value::as_str),
                    item.get("value").and_then(Value::as_f64),
                ) {
                    metric_map.insert(k.to_string(), json!(v));
                }
            }
        }
        let dom_timing = session
            .eval_json(
                r#"(() => {
                    const nav = (performance.getEntriesByType && performance.getEntriesByType('navigation')[0]) || null;
                    const mem = performance.memory ? {
                        js_heap_used_mb: Math.round((performance.memory.usedJSHeapSize / 1048576) * 10) / 10,
                        js_heap_total_mb: Math.round((performance.memory.totalJSHeapSize / 1048576) * 10) / 10
                    } : null;
                    return {
                        url: location.href || '',
                        title: document.title || '',
                        dom_nodes: document.getElementsByTagName('*').length,
                        ttfb_ms: nav ? Math.round(nav.responseStart) : null,
                        dom_interactive_ms: nav ? Math.round(nav.domInteractive) : null,
                        dom_content_loaded_ms: nav ? Math.round(nav.domContentLoadedEventEnd) : null,
                        load_event_ms: nav ? Math.round(nav.loadEventEnd) : null,
                        resource_count: performance.getEntriesByType ? performance.getEntriesByType('resource').length : 0,
                        memory: mem
                    };
                })()"#,
                false,
            )
            .await
            .unwrap_or_else(|_| json!({}));
        Ok(json!({
            "navigation": dom_timing,
            "cdp_metrics": Value::Object(metric_map),
        }))
    }

    async fn list_tabs(&self) -> Result<Vec<CdpTabInfo>> {
        let bridge_client = {
            let guard = self.session.lock().await;
            require_session_ref(&guard)?.bridge.clone()
        };
        if let Some(client) = bridge_client {
            let val = client.call("tabs.list", json!({})).await?;
            return Ok(bridge::parse_bridge_tabs(&val));
        }
        let (http_base, active_id) = {
            let mut guard = self.session.lock().await;
            let session = require_session(&mut guard)?;
            let base = session.http_base.clone().ok_or_else(|| {
                anyhow::anyhow!("Active CDP session does not expose an HTTP target list endpoint")
            })?;
            (base, session.active_target_id.clone())
        };
        let raw = self.query_raw_targets(&http_base).await?;
        Ok(parse_cdp_page_tabs(&raw, active_id.as_deref()))
    }

    async fn new_tab(&self, url: Option<&str>) -> Result<CdpTabInfo> {
        let target_url = url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("about:blank");
        if target_url != "about:blank" {
            validate_browser_url(target_url)?;
        }
        let bridge_client = {
            let guard = self.session.lock().await;
            require_session_ref(&guard)?.bridge.clone()
        };
        if let Some(client) = bridge_client {
            let val = client
                .call("tabs.new", json!({ "url": target_url }))
                .await?;
            let tab_val = val.get("tab").cloned().unwrap_or(Value::Null);
            let tab_id = tab_val
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let tab_url = tab_val
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or(target_url)
                .to_string();
            let authorized = tab_val
                .get("authorized")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !authorized {
                bail!(
                    "Opened new tab {tab_url} (id {tab_id}), but the bridge extension only drives the single explicitly authorized tab. Click the Codex Native Browser Bridge toolbar icon (ON) on the new tab, then use tabs activate."
                );
            }
            let mut tab = CdpTabInfo {
                id: tab_id,
                title: tab_val
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                url: tab_url,
                active: true,
            };
            let mut guard = self.session.lock().await;
            let session = require_session(&mut guard)?;
            session.active_target_id = (!tab.id.is_empty()).then(|| tab.id.clone());
            session.refs.clear();
            let _ = session.enable_core_and_diagnostics().await;
            apply_site_download_behavior(session, Some(target_url)).await;
            if target_url != "about:blank" && tab.url != target_url {
                let (final_u, title) = navigate_session(session, target_url, 15).await?;
                let _ = session.eval_json(CDP_DIAGNOSTICS_HOOK_SCRIPT, false).await;
                tab.url = final_u;
                tab.title = title;
            }
            return Ok(tab);
        }
        let http_base = {
            let mut guard = self.session.lock().await;
            let session = require_session(&mut guard)?;
            session.http_base.clone().ok_or_else(|| {
                anyhow::anyhow!("Active CDP session does not expose an HTTP /json/new endpoint")
            })?
        };
        let new_endpoint = format!("{http_base}/json/new?{target_url}");
        let created_resp = match self.http.put(&new_endpoint).send().await {
            Ok(resp) if resp.status().is_success() => resp,
            _ => self
                .http
                .get(&new_endpoint)
                .send()
                .await
                .context("Failed to create new browser tab via CDP /json/new")?,
        };
        let body = cnx_providers::proxy::read_response_text_bounded(created_resp, 2 * 1024 * 1024)
            .await
            .context("Failed to read /json/new response")?;
        let created_val: Value =
            serde_json::from_str(&body).context("Invalid JSON from /json/new")?;

        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        let mut tab = self.switch_session_to_target(session, &created_val).await?;
        apply_site_download_behavior(session, Some(target_url)).await;
        if target_url != "about:blank" && tab.url != target_url {
            let (final_u, title) = navigate_session(session, target_url, 15).await?;
            let _ = session.eval_json(CDP_DIAGNOSTICS_HOOK_SCRIPT, false).await;
            tab.url = final_u;
            tab.title = title;
        }
        Ok(tab)
    }

    async fn activate_tab(&self, tab_id: &str) -> Result<CdpTabInfo> {
        let clean_id = tab_id.trim();
        if clean_id.is_empty() {
            bail!("tab_id must not be empty");
        }
        let bridge_client = {
            let guard = self.session.lock().await;
            require_session_ref(&guard)?.bridge.clone()
        };
        if let Some(client) = bridge_client {
            let val = client
                .call("tabs.activate", json!({ "tabId": clean_id }))
                .await?;
            let tab_val = val.get("tab").cloned().unwrap_or(Value::Null);
            let mut guard = self.session.lock().await;
            let session = require_session(&mut guard)?;
            session.active_target_id = Some(clean_id.to_string());
            session.refs.clear();
            let _ = session.enable_core_and_diagnostics().await;
            return Ok(CdpTabInfo {
                id: clean_id.to_string(),
                title: tab_val
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                url: tab_val
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                active: true,
            });
        }
        let http_base = {
            let mut guard = self.session.lock().await;
            let session = require_session(&mut guard)?;
            session.http_base.clone().ok_or_else(|| {
                anyhow::anyhow!("Active CDP session does not expose /json/activate")
            })?
        };
        let _ = self
            .http
            .get(format!("{http_base}/json/activate/{clean_id}"))
            .send()
            .await;
        let raw = self.query_raw_targets(&http_base).await?;
        let chosen = raw
            .iter()
            .find(|t| t.get("id").and_then(Value::as_str) == Some(clean_id))
            .ok_or_else(|| anyhow::anyhow!("Browser tab '{clean_id}' not found"))?;
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        self.switch_session_to_target(session, chosen).await
    }

    async fn close_tab(&self, tab_id: &str) -> Result<String> {
        let clean_id = tab_id.trim();
        if clean_id.is_empty() {
            bail!("tab_id must not be empty");
        }
        let bridge_client = {
            let guard = self.session.lock().await;
            require_session_ref(&guard)?.bridge.clone()
        };
        if let Some(client) = bridge_client {
            let was_active = {
                let guard = self.session.lock().await;
                require_session_ref(&guard)?.active_target_id.as_deref() == Some(clean_id)
            };
            client
                .call("tabs.close", json!({ "tabId": clean_id }))
                .await?;
            if was_active {
                let mut guard = self.session.lock().await;
                if let Ok(session) = require_session(&mut guard) {
                    session.active_target_id = None;
                    session.refs.clear();
                }
            }
            return Ok(format!("Closed tab {clean_id}"));
        }
        let (http_base, was_active) = {
            let mut guard = self.session.lock().await;
            let session = require_session(&mut guard)?;
            let base = session
                .http_base
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Active CDP session does not expose /json/close"))?;
            let active = session.active_target_id.as_deref() == Some(clean_id);
            (base, active)
        };
        let _ = self
            .http
            .get(format!("{http_base}/json/close/{clean_id}"))
            .send()
            .await
            .context("Failed to close CDP tab")?;
        if was_active {
            if let Ok(remaining) = self.query_raw_targets(&http_base).await {
                if let Some(next_page) = remaining.iter().find(|t| {
                    t.get("type").and_then(Value::as_str).unwrap_or("page") == "page"
                        && t.get("id").and_then(Value::as_str) != Some(clean_id)
                }) {
                    let mut guard = self.session.lock().await;
                    if let Ok(session) = require_session(&mut guard) {
                        let _ = self.switch_session_to_target(session, next_page).await;
                    }
                }
            }
        }
        Ok(format!("Closed tab {clean_id}"))
    }

    async fn screenshot(&self, options: BrowserScreenshotOptions) -> Result<BrowserScreenshot> {
        let fmt = match options.format.to_ascii_lowercase().as_str() {
            "png" => "png",
            _ => "jpeg",
        };
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;

        if options.annotate && session.refs.is_empty() {
            let _ = capture_snapshot_on_session(session, 120, false, true).await;
        }

        if options.annotate {
            let _ = session.eval_json(SOM_INJECT_SCRIPT, false).await;
        }

        let mut params = json!({
            "format": fmt,
            "captureBeyondViewport": options.full_page,
        });
        if fmt == "jpeg" {
            params["quality"] = json!(DEFAULT_JPEG_QUALITY);
        }

        let capture_res = session.send_cdp("Page.captureScreenshot", params).await;
        if options.annotate {
            let _ = session.eval_json(SOM_CLEANUP_SCRIPT, false).await;
        }
        let res = capture_res?;

        let raw_base64 = res
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Page.captureScreenshot did not return image data"))?
            .to_string();

        let raw_bytes = BASE64
            .decode(&raw_base64)
            .context("Failed to decode CDP screenshot base64")?;

        let (final_mime, final_bytes, data_base64, width, height, orig_w, orig_h, scale_factor) =
            if options.max_edge > 0 {
                match process_encoded_image(&raw_bytes, fmt, options.max_edge, DEFAULT_JPEG_QUALITY)
                {
                    Ok(processed) => {
                        let b64 = BASE64.encode(&processed.bytes);
                        (
                            processed.mime_type,
                            processed.bytes,
                            b64,
                            Some(processed.width),
                            Some(processed.height),
                            Some(processed.original_width),
                            Some(processed.original_height),
                            processed.scale_factor,
                        )
                    }
                    Err(_) => {
                        let (w, h) = if fmt == "png" {
                            crate::tools::desktop::parse_png_dimensions(&raw_bytes)
                        } else {
                            (None, None)
                        };
                        (
                            format!("image/{fmt}"),
                            raw_bytes,
                            raw_base64,
                            w,
                            h,
                            w,
                            h,
                            1.0,
                        )
                    }
                }
            } else {
                let (w, h) = if fmt == "png" {
                    crate::tools::desktop::parse_png_dimensions(&raw_bytes)
                } else {
                    (None, None)
                };
                (
                    format!("image/{fmt}"),
                    raw_bytes,
                    raw_base64,
                    w,
                    h,
                    w,
                    h,
                    1.0,
                )
            };

        if let Some(path) = &options.save_path {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, &final_bytes)
                .with_context(|| format!("Failed to write screenshot to {}", path.display()))?;
        }

        Ok(BrowserScreenshot {
            mime_type: final_mime,
            data_base64,
            width,
            height,
            original_width: orig_w,
            original_height: orig_h,
            scale_factor,
            byte_len: final_bytes.len(),
            saved_path: options.save_path.map(|p| p.display().to_string()),
        })
    }

    async fn eval(&self, expression: &str, await_promise: bool) -> Result<BrowserEvalResult> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;
        let value = session.eval_json(expression, await_promise).await?;
        Ok(BrowserEvalResult { value })
    }

    async fn close(&self) -> Result<()> {
        let mut guard = self.session.lock().await;
        if let Some(mut session) = guard.take() {
            if let Some(mut ws) = session.ws.take() {
                let _ = ws.close().await;
            }
            if let Some(mut child) = session.child.take() {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
        }
        Ok(())
    }
}

pub(crate) fn parse_cdp_page_tabs(raw: &[Value], active_id: Option<&str>) -> Vec<CdpTabInfo> {
    let mut tabs: Vec<CdpTabInfo> = raw
        .iter()
        .filter(|t| t.get("type").and_then(Value::as_str).unwrap_or("page") == "page")
        .filter_map(|t| {
            let id = t.get("id").and_then(Value::as_str)?.trim().to_string();
            if id.is_empty() {
                return None;
            }
            let title = t
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("New Tab")
                .to_string();
            let url = t
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("about:blank")
                .to_string();
            let active = active_id.is_some_and(|aid| aid == id);
            Some(CdpTabInfo {
                id,
                title,
                url,
                active,
            })
        })
        .collect();
    if !tabs.is_empty() && !tabs.iter().any(|t| t.active) {
        tabs[0].active = true;
    }
    tabs
}

fn require_session_ref(slot: &Option<BrowserSession>) -> Result<&BrowserSession> {
    slot.as_ref()
        .ok_or_else(|| anyhow::anyhow!("No active browser session. Call browser open first."))
}

fn require_session(slot: &mut Option<BrowserSession>) -> Result<&mut BrowserSession> {
    slot.as_mut()
        .ok_or_else(|| anyhow::anyhow!("No active browser session. Call action='open' first."))
}

const SOM_INJECT_SCRIPT: &str = r#"(() => {
    const old = document.getElementById('__codex_som_overlay__');
    if (old) old.remove();
    const overlay = document.createElement('div');
    overlay.id = '__codex_som_overlay__';
    overlay.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647;';
    const palette = ['#e53935','#1e88e5','#43a047','#f4821e','#8e24aa','#00897b'];
    const entries = (window.__codex_ref_map__ instanceof Map && window.__codex_ref_map__.size > 0)
        ? Array.from(window.__codex_ref_map__.entries())
        : Array.from(document.querySelectorAll('[data-codex-ref]')).map((el) => [el.getAttribute('data-codex-ref'), el]);
    let i = 0;
    for (const [ref, el] of entries) {
        if (!ref || !el || typeof el.getBoundingClientRect !== 'function') continue;
        const rect = el.getBoundingClientRect();
        if (rect.width <= 1 || rect.height <= 1) continue;
        if (rect.bottom < 0 || rect.right < 0 || rect.top > window.innerHeight || rect.left > window.innerWidth) continue;
        const color = palette[i++ % palette.length];
        const box = document.createElement('div');
        box.style.cssText = `position:fixed;left:${rect.left}px;top:${rect.top}px;width:${rect.width}px;height:${rect.height}px;border:2px solid ${color};box-sizing:border-box;pointer-events:none;`;
        const tag = document.createElement('span');
        tag.textContent = ref;
        tag.style.cssText = `position:absolute;left:-2px;top:${rect.top >= 16 ? -16 : 0}px;background:${color};color:#fff;font:700 11px/14px monospace;padding:1px 4px;border-radius:2px;white-space:nowrap;`;
        box.appendChild(tag);
        overlay.appendChild(box);
    }
    (document.documentElement || document.body).appendChild(overlay);
    return i;
})()"#;

const SOM_CLEANUP_SCRIPT: &str = r#"(() => {
    const old = document.getElementById('__codex_som_overlay__');
    if (old) old.remove();
    return true;
})()"#;

async fn capture_snapshot_on_session(
    session: &mut BrowserSession,
    max_nodes: usize,
    include_text: bool,
    viewport_only: bool,
) -> Result<BrowserSnapshot> {
    let script = format!(
        r#"(() => {{
            const maxNodes = {max_nodes};
            const includeText = {include_text};
            const viewportOnly = {viewport_only};
            const vw = window.innerWidth || 1280;
            const vh = window.innerHeight || 720;
            const margin = 120;
            const interactiveTags = new Set(['a','button','input','textarea','select','summary','option']);
            const interactiveRoles = new Set(['button','link','textbox','checkbox','radio','tab','menuitem','combobox','listbox','switch','slider','searchbox']);
            const headingTags = new Set(['h1','h2','h3']);
            const nodes = [];
            const seen = new Set();
            const refMap = new Map();
            window.__codex_ref_map__ = refMap;
            let counter = 1;

            function isVisible(el, rect) {{
                if (rect.width < 2 || rect.height < 2) return false;
                if (el.getAttribute('aria-hidden') === 'true') return false;
                const style = window.getComputedStyle(el);
                if (style.display === 'none' || style.visibility === 'hidden' || parseFloat(style.opacity || '1') === 0) return false;
                if (viewportOnly) {{
                    if (rect.bottom < -margin || rect.right < -margin || rect.top > vh + margin || rect.left > vw + margin) return false;
                }}
                return true;
            }}

            function isOccluded(rootDoc, el, rect, offX, offY) {{
                const cx = Math.min(Math.max(rect.left + rect.width / 2 - offX, 0), vw - 1);
                const cy = Math.min(Math.max(rect.top + rect.height / 2 - offY, 0), vh - 1);
                if (!rootDoc || typeof rootDoc.elementFromPoint !== 'function') return false;
                const hit = rootDoc.elementFromPoint(cx, cy);
                if (!hit) return false;
                return !(hit === el || el.contains(hit) || hit.contains(el));
            }}

            function isCandidate(el) {{
                const tag = el.tagName ? el.tagName.toLowerCase() : '';
                if (interactiveTags.has(tag) || headingTags.has(tag)) return true;
                const role = (el.getAttribute('role') || '').toLowerCase();
                if (interactiveRoles.has(role)) return true;
                if (el.getAttribute('contenteditable') === 'true') return true;
                const tabindex = el.getAttribute('tabindex');
                if (tabindex !== null && tabindex !== '-1') return true;
                const style = window.getComputedStyle(el);
                if (style.cursor === 'pointer' && el.children.length <= 3) return true;
                return false;
            }}

            function walkRoot(root, rootDoc, offX, offY) {{
                if (!root || nodes.length >= maxNodes) return;
                const all = root.querySelectorAll('*');
                for (const el of all) {{
                    if (nodes.length >= maxNodes) break;
                    if (!seen.has(el) && isCandidate(el)) {{
                        seen.add(el);
                        const rawRect = el.getBoundingClientRect();
                        const rect = {{
                            left: rawRect.left + offX,
                            top: rawRect.top + offY,
                            right: rawRect.right + offX,
                            bottom: rawRect.bottom + offY,
                            width: rawRect.width,
                            height: rawRect.height
                        }};
                        if (isVisible(el, rect) && !isOccluded(rootDoc, el, rect, offX, offY)) {{
                            const refId = 'e' + counter++;
                            refMap.set(refId, el);
                            const tag = el.tagName.toLowerCase();
                            const role = el.getAttribute('role') || (tag === 'a' ? 'link' : tag === 'button' ? 'button' : tag);
                            const rawName = el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.innerText || el.value || el.getAttribute('alt') || el.getAttribute('title') || '';
                            const name = String(rawName).replace(/\s+/g, ' ').trim().slice(0, 120);
                            const value = typeof el.value === 'string' ? el.value.slice(0, 120) : null;
                            const href = tag === 'a' ? (el.getAttribute('href') || null) : null;
                            const interactive = !headingTags.has(tag);
                            nodes.push({{
                                ref_id: refId,
                                tag,
                                role,
                                name,
                                value,
                                href,
                                x: Math.round((rect.left + rect.width / 2) * 10) / 10,
                                y: Math.round((rect.top + rect.height / 2) * 10) / 10,
                                width: Math.round(rect.width * 10) / 10,
                                height: Math.round(rect.height * 10) / 10,
                                interactive
                            }});
                        }}
                    }}
                    if (el.shadowRoot) {{
                        walkRoot(el.shadowRoot, el.shadowRoot, offX, offY);
                    }}
                    if (el.tagName && el.tagName.toLowerCase() === 'iframe') {{
                        try {{
                            const idoc = el.contentDocument;
                            if (idoc && idoc.body) {{
                                const irect = el.getBoundingClientRect();
                                walkRoot(idoc, idoc, offX + irect.left, offY + irect.top);
                            }}
                        }} catch (_) {{}}
                    }}
                }}
            }}

            walkRoot(document, document, 0, 0);
            const textExcerpt = includeText && document.body ? String(document.body.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 2000) : null;
            return {{
                url: location.href || '',
                title: document.title || '',
                viewport_width: vw,
                viewport_height: vh,
                nodes,
                text_excerpt: textExcerpt
            }};
        }})()"#
    );

    let value = session.eval_json(&script, false).await?;
    let snapshot: BrowserSnapshot =
        serde_json::from_value(value).context("Unexpected snapshot shape from browser")?;
    session.refs.clear();
    for node in &snapshot.nodes {
        session.refs.insert(
            node.ref_id.clone(),
            SnapshotRef {
                x: node.x,
                y: node.y,
            },
        );
    }
    Ok(snapshot)
}

async fn navigate_session(
    session: &mut BrowserSession,
    url: &str,
    timeout_secs: u64,
) -> Result<(String, String)> {
    let nav = session
        .send_cdp("Page.navigate", json!({ "url": url }))
        .await?;
    if let Some(err) = nav.get("errorText").and_then(Value::as_str) {
        bail!("Navigation to '{url}' failed: {err}");
    }

    let deadline = Instant::now() + Duration::from_secs(timeout_secs.clamp(1, 60));
    loop {
        if let Ok(state) = session.eval_json("document.readyState", false).await {
            if matches!(state.as_str(), Some("interactive" | "complete")) {
                break;
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        sleep(Duration::from_millis(120)).await;
    }

    let meta = session
        .eval_json(
            "({ url: location.href || '', title: document.title || '' })",
            false,
        )
        .await
        .unwrap_or_else(|_| json!({ "url": url, "title": "" }));
    let final_url = meta
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or(url)
        .to_string();
    let title = meta
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Ok((final_url, title))
}

async fn locate_element_center(
    session: &mut BrowserSession,
    lookup_js: &str,
) -> Result<Option<(f64, f64)>> {
    let script = format!(
        r#"(() => {{
            const el = {lookup_js};
            if (!el) return null;
            el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }});
            const r = el.getBoundingClientRect();
            return {{ x: r.left + r.width / 2, y: r.top + r.height / 2 }};
        }})()"#
    );
    let val = session.eval_json(&script, false).await?;
    if val.is_null() {
        return Ok(None);
    }
    let x = val.get("x").and_then(Value::as_f64);
    let y = val.get("y").and_then(Value::as_f64);
    Ok(x.zip(y))
}

async fn focus_and_optionally_clear(
    session: &mut BrowserSession,
    lookup_js: &str,
    clear: bool,
) -> Result<()> {
    let clear_flag = if clear { "true" } else { "false" };
    let script = format!(
        r#"(() => {{
            const el = {lookup_js};
            if (!el) return false;
            el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }});
            el.focus();
            if ({clear_flag} && 'value' in el) {{
                el.value = '';
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
            }}
            return true;
        }})()"#
    );
    let found = session.eval_json(&script, false).await?;
    if found.as_bool() != Some(true) {
        bail!("Target element was not found on the page");
    }
    Ok(())
}

fn first_page_ws_url(targets: &Value) -> Option<String> {
    let arr = targets.as_array()?;
    arr.iter()
        .find(|t| t.get("type").and_then(Value::as_str) == Some("page"))
        .or_else(|| arr.first())
        .and_then(|t| t.get("webSocketDebuggerUrl"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn extract_devtools_ws(line: &str) -> Option<String> {
    let idx = line.find("ws://")?;
    let ws = line[idx..].split_whitespace().next()?;
    Some(ws.to_string())
}

async fn wait_for_devtools_endpoint(
    mut ws_rx: oneshot::Receiver<String>,
    active_port_file: &Path,
) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(ws_url) = ws_rx.try_recv() {
            return Ok(ws_url);
        }
        if let Ok(content) = std::fs::read_to_string(active_port_file) {
            if let Some(port_line) = content.lines().next() {
                if let Ok(port) = port_line.trim().parse::<u16>() {
                    return Ok(format!("http://127.0.0.1:{port}"));
                }
            }
        }
        if Instant::now() >= deadline {
            bail!("Timed out waiting for browser DevTools debugging port");
        }
        sleep(Duration::from_millis(75)).await;
    }
}

async fn apply_site_download_behavior(session: &mut BrowserSession, target_url: Option<&str>) {
    let dl_dir = super::remembered_browser_download_dir();
    let policy = target_url
        .map(super::site_download_policy_for_url)
        .unwrap_or(super::BrowserSiteDownloadPolicy::Ask);
    let behavior = policy.cdp_behavior(dl_dir.is_some());
    let mut params = json!({ "behavior": behavior });
    if behavior == "allow" {
        let dir = dl_dir.unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join("Downloads"))
                .unwrap_or_else(std::env::temp_dir)
        });
        let _ = std::fs::create_dir_all(&dir);
        params["downloadPath"] = json!(dir.to_string_lossy());
    }
    let _ = session
        .send_cdp("Browser.setDownloadBehavior", params)
        .await;
}

static LIVE_PREVIEW_BACKEND: std::sync::OnceLock<(Arc<CdpBrowserBackend>, Mutex<Option<String>>)> =
    std::sync::OnceLock::new();

fn shared_live_preview_backend() -> &'static (Arc<CdpBrowserBackend>, Mutex<Option<String>>) {
    LIVE_PREVIEW_BACKEND.get_or_init(|| (Arc::new(CdpBrowserBackend::new()), Mutex::new(None)))
}

/// Returns the process-wide shared CDP browser session hub used across multi-turn Agent
/// `BrowserTool` invocations and the desktop Pure-GPUI Preview Canvas.
pub fn shared_cdp_backend() -> Arc<CdpBrowserBackend> {
    Arc::clone(&shared_live_preview_backend().0)
}

/// Non-blocking check returning `true` when the shared CDP browser session currently holds an open tab/transport.
pub fn has_active_live_cdp_session() -> bool {
    LIVE_PREVIEW_BACKEND
        .get()
        .and_then(|(backend, _)| backend.session.try_lock().ok())
        .is_some_and(|guard| guard.is_some())
}

/// Closes any persistent live CDP preview session cleanly.
pub async fn close_live_cdp_preview() {
    if let Some((backend, ep_slot)) = LIVE_PREVIEW_BACKEND.get() {
        *ep_slot.lock().await = None;
        let _ = backend.close().await;
    }
}

/// Lists open tabs on the persistent Pure-GPUI CDP preview browser instance.
pub async fn list_live_cdp_tabs(_cdp_endpoint: Option<&str>) -> Result<Vec<CdpTabInfo>> {
    let Some((backend, _)) = LIVE_PREVIEW_BACKEND.get() else {
        return Ok(Vec::new());
    };
    backend.list_tabs().await.or_else(|_| Ok(Vec::new()))
}

/// Opens a new tab on the single persistent CDP preview browser (avoiding extra Chrome clones)
/// and returns the updated tab strip plus a fresh rendered frame.
pub async fn new_live_cdp_tab(
    url: &str,
    viewport: super::PreviewViewport,
    cdp_endpoint: Option<&str>,
) -> Result<(Vec<CdpTabInfo>, super::CdpPreviewCapture)> {
    validate_browser_url(url)?;
    ensure_live_preview_session(url, viewport, cdp_endpoint, false).await?;
    let (backend, _) = shared_live_preview_backend();
    let _ = backend.new_tab(Some(url)).await?;
    let tabs = backend.list_tabs().await.unwrap_or_default();
    let frame = collect_live_preview_frame(url, viewport).await?;
    Ok((tabs, frame))
}

/// Switches the active tab on the single persistent CDP preview browser and captures its frame.
pub async fn activate_live_cdp_tab(
    tab_id: &str,
    viewport: super::PreviewViewport,
    _cdp_endpoint: Option<&str>,
) -> Result<(Vec<CdpTabInfo>, super::CdpPreviewCapture)> {
    let (backend, _) = shared_live_preview_backend();
    let tab = backend.activate_tab(tab_id).await?;
    let (vw, vh) = viewport.dimensions();
    {
        let mut guard = backend.session.lock().await;
        if let Ok(session) = require_session(&mut guard) {
            let _ = session
                .send_cdp(
                    "Emulation.setDeviceMetricsOverride",
                    json!({
                        "width": vw,
                        "height": vh,
                        "deviceScaleFactor": 1,
                        "mobile": viewport == super::PreviewViewport::Mobile,
                    }),
                )
                .await;
        }
    }
    let tabs = backend.list_tabs().await.unwrap_or_default();
    let fallback_url = if tab.url.is_empty() {
        "about:blank"
    } else {
        tab.url.as_str()
    };
    let frame = collect_live_preview_frame(fallback_url, viewport).await?;
    Ok((tabs, frame))
}

/// Closes a tab on the persistent CDP preview browser and captures the remaining active tab if any.
pub async fn close_live_cdp_tab(
    tab_id: &str,
    viewport: super::PreviewViewport,
    _cdp_endpoint: Option<&str>,
) -> Result<(Vec<CdpTabInfo>, Option<super::CdpPreviewCapture>)> {
    let (backend, _) = shared_live_preview_backend();
    let _ = backend.close_tab(tab_id).await?;
    let tabs = backend.list_tabs().await.unwrap_or_default();
    let frame = if let Some(active) = tabs.iter().find(|t| t.active).or_else(|| tabs.first()) {
        collect_live_preview_frame(&active.url, viewport).await.ok()
    } else {
        None
    };
    Ok((tabs, frame))
}

/// Applies live Style Adjust edits (text content, font-size, color, background, padding, radius)
/// directly to the picked DOM selector in the persistent CDP preview page and returns a fresh frame.
pub async fn apply_live_cdp_style_adjust(
    url: &str,
    viewport: super::PreviewViewport,
    patch: CdpStyleAdjustPatch,
    cdp_endpoint: Option<&str>,
) -> Result<super::CdpPreviewCapture> {
    validate_browser_url(url)?;
    if patch.selector.trim().is_empty() {
        bail!("Pick an element on the preview canvas first before applying Style Adjust.");
    }
    ensure_live_preview_session(url, viewport, cdp_endpoint, false).await?;
    let (backend, _) = shared_live_preview_backend();
    {
        let mut guard = backend.session.lock().await;
        let session = require_session(&mut guard)?;
        let payload = serde_json::to_string(&patch)?;
        let script = format!(
            r#"(() => {{
                const p = {payload};
                const el = document.querySelector(p.selector);
                if (!el) return false;
                if (typeof p.text_override === 'string' && p.text_override.trim().length > 0) {{
                    if ('value' in el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')) {{
                        el.value = p.text_override;
                    }} else {{
                        el.textContent = p.text_override;
                    }}
                }}
                if (p.font_size && p.font_size.trim()) el.style.fontSize = p.font_size.trim();
                if (p.color && p.color.trim()) el.style.color = p.color.trim();
                if (p.background_color && p.background_color.trim()) el.style.backgroundColor = p.background_color.trim();
                if (p.padding && p.padding.trim()) el.style.padding = p.padding.trim();
                if (p.border_radius && p.border_radius.trim()) el.style.borderRadius = p.border_radius.trim();
                return true;
            }})()"#
        );
        let applied = session.eval_json(&script, false).await?;
        if applied.as_bool() != Some(true) {
            bail!(
                "Selector `{}` was not found in the current live DOM",
                patch.selector
            );
        }
    }
    sleep(Duration::from_millis(50)).await;
    collect_live_preview_frame(url, viewport).await
}

/// Checks whether the currently open live CDP page has a registered `beforeunload` guard or
/// user-modified `<input>` / `<textarea>` / `[contenteditable]` fields (`26.1209`).
pub async fn check_live_cdp_preview_unsaved_changes() -> bool {
    let Some((backend, _)) = LIVE_PREVIEW_BACKEND.get() else {
        return false;
    };
    let mut guard = backend.session.lock().await;
    let Some(session) = guard.as_mut() else {
        return false;
    };
    let js = r#"(() => {
        try {
            if (typeof window.onbeforeunload === 'function') return true;
            const els = document.querySelectorAll('input, textarea, [contenteditable="true"]');
            for (const el of els) {
                if (el.tagName === 'INPUT') {
                    const t = (el.type || 'text').toLowerCase();
                    if (t === 'checkbox' || t === 'radio') {
                        if (el.checked !== el.defaultChecked) return true;
                    } else if (t !== 'hidden' && t !== 'submit' && t !== 'button') {
                        if (el.value !== el.defaultValue && el.value.length > 0) return true;
                    }
                } else if (el.tagName === 'TEXTAREA') {
                    if (el.value !== el.defaultValue && el.value.length > 0) return true;
                } else if (el.isContentEditable && (el.dataset.codexDirty === '1')) {
                    return true;
                }
            }
        } catch (_) {}
        return false;
    })()"#;
    session
        .eval_json(js, false)
        .await
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Runs a pure-CDP live DOM, accessibility (`alt` / unlabeled controls), and performance timing
/// snapshot audit on the currently open live CDP preview session (pure GPUI + CDP).
pub async fn audit_live_cdp_dom_health() -> Result<String> {
    let Some((backend, _)) = LIVE_PREVIEW_BACKEND.get() else {
        anyhow::bail!("No live CDP preview session is open — capture or open a page first.");
    };
    let mut guard = backend.session.lock().await;
    let Some(session) = guard.as_mut() else {
        anyhow::bail!("No active CDP browser tab attached.");
    };
    let js = r#"(() => {
        const nodes = document.getElementsByTagName('*').length;
        const imgs = Array.from(document.querySelectorAll('img'));
        const missingAlt = imgs.filter(i => !i.hasAttribute('alt') || i.getAttribute('alt').trim() === '').length;
        const controls = Array.from(document.querySelectorAll('button, input:not([type="hidden"]), select, textarea'));
        const unlabeled = controls.filter(el => {
            const aria = (el.getAttribute('aria-label') || el.getAttribute('aria-labelledby') || el.getAttribute('title') || el.getAttribute('placeholder') || '').trim();
            const txt = (el.innerText || el.value || '').trim();
            const id = el.id;
            const hasLabelFor = id && document.querySelector(`label[for="${CSS.escape(id)}"]`);
            return !aria && !txt && !hasLabelFor && !el.closest('label');
        }).length;
        const nav = (performance.getEntriesByType && performance.getEntriesByType('navigation')[0]) || null;
        const loadMs = nav ? Math.round(nav.domContentLoadedEventEnd || nav.duration || 0) : Math.round(performance.now());
        return JSON.stringify({
            title: document.title || '(untitled)',
            dom_nodes: nodes,
            images_missing_alt: missingAlt,
            unlabeled_controls: unlabeled,
            dom_ready_ms: loadMs
        });
    })()"#;
    let val = session.eval_json(js, false).await?;
    let raw = val.as_str().unwrap_or("{}");
    let parsed: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    Ok(format!(
        "DOM={} nodes · Missing alt={} · Unlabeled controls={} · DCL={}ms ({})",
        parsed["dom_nodes"].as_u64().unwrap_or(0),
        parsed["images_missing_alt"].as_u64().unwrap_or(0),
        parsed["unlabeled_controls"].as_u64().unwrap_or(0),
        parsed["dom_ready_ms"].as_u64().unwrap_or(0),
        parsed["title"].as_str().unwrap_or("page"),
    ))
}

/// Runs a 1-click Full CDP Network, JS Heap, Layout & Runtime Performance snapshot on the live preview tab.
pub async fn audit_live_cdp_network_and_perf() -> Result<String> {
    let Some((backend, _)) = LIVE_PREVIEW_BACKEND.get() else {
        anyhow::bail!("No live CDP preview session is open — capture or open a page first.");
    };
    let perf = backend.perf_metrics().await?;
    let net = backend.network_log(false, None).await?;
    let heap_mb = perf
        .pointer("/cdp_metrics/JSHeapUsedSize")
        .and_then(Value::as_f64)
        .map(|b| b / 1_048_576.0)
        .or_else(|| {
            perf.pointer("/navigation/memory/js_heap_used_mb")
                .and_then(Value::as_f64)
        })
        .unwrap_or(0.0);
    let layouts = perf
        .pointer("/cdp_metrics/LayoutCount")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as u64;
    let recalc = perf
        .pointer("/cdp_metrics/RecalcStyleCount")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as u64;
    let ttfb = perf
        .pointer("/navigation/ttfb_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_res = net
        .get("total_resources")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let failed_cnt = net
        .get("fetch_xhr_failures")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    Ok(format!(
        "JSHeap={heap_mb:.1}MB · TTFB={ttfb}ms · Resources={total_res} (Failed={failed_cnt}) · Layouts={layouts} · StyleRecalc={recalc}"
    ))
}

async fn ensure_live_preview_session(
    url: &str,
    viewport: super::PreviewViewport,
    cdp_endpoint: Option<&str>,
    force_navigate: bool,
) -> Result<()> {
    let (backend, ep_slot) = shared_live_preview_backend();
    let desired_ep = cdp_endpoint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut need_reopen = {
        let ep_guard = ep_slot.lock().await;
        let sess_guard = backend.session.lock().await;
        sess_guard.is_none() || (desired_ep.is_some() && *ep_guard != desired_ep)
    };

    if !need_reopen {
        let mut guard = backend.session.lock().await;
        if let Some(session) = guard.as_mut() {
            if session.eval_json("1", false).await.is_err() {
                need_reopen = true;
            }
        }
    }

    if need_reopen {
        backend
            .open(BrowserOpenOptions {
                url: None,
                headless: true,
                cdp_url: desired_ep.clone(),
                user_data_dir: Some("live-preview".into()),
                ..Default::default()
            })
            .await?;
        *ep_slot.lock().await = desired_ep;
    }

    let (vw, vh) = viewport.dimensions();
    let mut guard = backend.session.lock().await;
    let session = require_session(&mut guard)?;
    let _ = session
        .send_cdp(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": vw,
                "height": vh,
                "deviceScaleFactor": 1,
                "mobile": viewport == super::PreviewViewport::Mobile,
            }),
        )
        .await;
    apply_site_download_behavior(session, Some(url)).await;

    let current_url = session
        .eval_json("location.href || ''", false)
        .await
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let blank_or_different = current_url.is_empty()
        || current_url == "about:blank"
        || (force_navigate && current_url.trim_end_matches('/') != url.trim_end_matches('/'));
    if blank_or_different {
        navigate_session(session, url, 15).await?;
        let _ = session.eval_json(CDP_DIAGNOSTICS_HOOK_SCRIPT, false).await;
    }
    Ok(())
}

async fn collect_live_preview_frame(
    url_fallback: &str,
    viewport: super::PreviewViewport,
) -> Result<super::CdpPreviewCapture> {
    let (vw, vh) = viewport.dimensions();
    let (backend, _) = shared_live_preview_backend();
    let shot = backend
        .screenshot(BrowserScreenshotOptions {
            full_page: false,
            format: "png".into(),
            annotate: false,
            max_edge: 1600,
            save_path: None,
        })
        .await?;

    let mut guard = backend.session.lock().await;
    let session = require_session(&mut guard)?;
    let telemetry = session
        .eval_json(
            r#"(() => {
                const errs = Array.isArray(window.__codex_errors__) ? window.__codex_errors__.slice(-12) : [];
                const resFailed = (performance.getEntriesByType ? performance.getEntriesByType('resource') : [])
                    .filter((r) => typeof r.responseStatus === 'number' && r.responseStatus >= 400)
                    .slice(-12)
                    .map((r) => `${r.responseStatus} ${r.name}`);
                const hookFailed = Array.isArray(window.__codex_net_failures__)
                    ? window.__codex_net_failures__.slice(-12).map((f) => `${f.status || 'ERR'} ${f.method} ${f.url}`)
                    : [];
                const combinedFailed = Array.from(new Set([...resFailed, ...hookFailed])).slice(0, 12);
                return {
                    title: document.title || '',
                    url: location.href || '',
                    errors: errs,
                    failed: combinedFailed
                };
            })()"#,
            false,
        )
        .await
        .unwrap_or_else(|_| json!({}));

    let png_bytes = BASE64
        .decode(&shot.data_base64)
        .context("Failed to decode CDP preview screenshot")?;
    Ok(super::CdpPreviewCapture {
        png_bytes,
        width: shot.width.unwrap_or(vw),
        height: shot.height.unwrap_or(vh),
        page_title: telemetry
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        page_url: telemetry
            .get("url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(url_fallback)
            .to_string(),
        console_errors: telemetry
            .get("errors")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        failed_requests: telemetry
            .get("failed")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// Captures a live CDP screenshot + console/network diagnostics using a persistent live CDP session.
pub async fn capture_cdp_preview(
    url: &str,
    viewport: super::PreviewViewport,
    cdp_endpoint: Option<&str>,
) -> Result<super::CdpPreviewCapture> {
    validate_browser_url(url)?;
    ensure_live_preview_session(url, viewport, cdp_endpoint, false).await?;
    collect_live_preview_frame(url, viewport).await
}

/// Inspects the DOM element at normalized `(x_norm, y_norm)` coordinates via persistent CDP session.
pub async fn inspect_cdp_element_at(
    url: &str,
    x_norm: f32,
    y_norm: f32,
    viewport: super::PreviewViewport,
    cdp_endpoint: Option<&str>,
) -> Result<super::CdpDomHit> {
    validate_browser_url(url)?;
    let (vw, vh) = viewport.dimensions();
    ensure_live_preview_session(url, viewport, cdp_endpoint, false).await?;
    let (backend, _) = shared_live_preview_backend();
    let mut guard = backend.session.lock().await;
    let session = require_session(&mut guard)?;
    let px_x = (x_norm.clamp(0.0, 1.0) * vw as f32).round();
    let px_y = (y_norm.clamp(0.0, 1.0) * vh as f32).round();
    let script = format!(
        r#"(() => {{
            const el = document.elementFromPoint({px_x}, {px_y});
            if (!el) return {{ selector: '', tag: '', text: '', styles: '', codex_annotation: null }};
            const tag = (el.tagName || '').toLowerCase();
            const idPart = el.id ? '#' + el.id : '';
            const clsList = typeof el.className === 'string'
                ? el.className.trim().split(/\s+/).filter(Boolean).slice(0, 3).map((c) => '.' + c).join('')
                : '';
            const testId = el.getAttribute('data-testid');
            const selector = testId ? `[data-testid="${{testId}}"]` : `${{tag}}${{idPart}}${{clsList}}`;
            const cs = window.getComputedStyle(el);
            const styles = `display:${{cs.display}}; font:${{cs.fontSize}}; color:${{cs.color}}; bg:${{cs.backgroundColor}}; padding:${{cs.padding}}`;
            const text = (el.innerText || el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 100);
            const rect = el.getBoundingClientRect();
            const vw = Math.max(window.innerWidth || 1, 1);
            const vh = Math.max(window.innerHeight || 1, 1);
            let codexAnnotation = el.getAttribute('data-codex-annotation')
                || (el.closest && el.closest('[data-codex-annotation]') ? el.closest('[data-codex-annotation]').getAttribute('data-codex-annotation') : null);
            try {{
                const hook = window.__codexAnnotation;
                if (!codexAnnotation && typeof hook === 'function') {{
                    const res = hook(el);
                    if (res !== undefined && res !== null) {{
                        codexAnnotation = typeof res === 'string' ? res : JSON.stringify(res);
                    }}
                }} else if (!codexAnnotation && hook && typeof hook === 'object') {{
                    const mapped = hook[selector] || (el.id && hook['#' + el.id]) || hook.default || hook;
                    codexAnnotation = typeof mapped === 'string' ? mapped : JSON.stringify(mapped);
                }} else if (!codexAnnotation && typeof hook === 'string') {{
                    codexAnnotation = hook;
                }}
            }} catch (_) {{}}
            return {{
                selector,
                tag,
                text,
                styles,
                font_size: cs.fontSize || '',
                color: cs.color || '',
                background_color: cs.backgroundColor || '',
                padding: cs.padding || '',
                border_radius: cs.borderRadius || '',
                rect_x: rect.left / vw,
                rect_y: rect.top / vh,
                rect_w: rect.width / vw,
                rect_h: rect.height / vh,
                codex_annotation: codexAnnotation ? String(codexAnnotation).slice(0, 400) : null
            }};
        }})()"#
    );
    let val = session.eval_json(&script, false).await?;
    Ok(serde_json::from_value(val).unwrap_or_default())
}

fn cdp_virtual_key_code(key: &str) -> i32 {
    match key {
        "Enter" => 13,
        "Backspace" => 8,
        "Tab" => 9,
        "Escape" => 27,
        " " | "Space" => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Delete" => 46,
        "Shift" => 16,
        "Control" => 17,
        "Alt" => 18,
        "Meta" => 91,
        s if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_alphabetic() {
                b.to_ascii_uppercase() as i32
            } else if b.is_ascii_digit() {
                b as i32
            } else {
                0
            }
        }
        _ => 0,
    }
}

/// Dispatches a live interactive action on the persistent CDP preview page and returns a fresh frame.
pub async fn interact_cdp_preview(
    url: &str,
    viewport: super::PreviewViewport,
    action: super::CdpInteractionKind,
    cdp_endpoint: Option<&str>,
) -> Result<super::CdpPreviewCapture> {
    validate_browser_url(url)?;
    let (vw, vh) = viewport.dimensions();
    let is_hover = matches!(action, super::CdpInteractionKind::MouseMove { .. });
    ensure_live_preview_session(url, viewport, cdp_endpoint, false).await?;
    let (backend, _) = shared_live_preview_backend();

    {
        let mut guard = backend.session.lock().await;
        let session = require_session(&mut guard)?;
        apply_site_download_behavior(session, Some(url)).await;

        match action {
            super::CdpInteractionKind::Click { x_norm, y_norm } => {
                let px_x = (x_norm.clamp(0.0, 1.0) * vw as f32).round();
                let px_y = (y_norm.clamp(0.0, 1.0) * vh as f32).round();
                for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
                    let _ = session
                        .send_cdp(
                            "Input.dispatchMouseEvent",
                            json!({
                                "type": kind,
                                "x": px_x,
                                "y": px_y,
                                "button": "left",
                                "clickCount": 1,
                            }),
                        )
                        .await;
                }
            }
            super::CdpInteractionKind::RightClick { x_norm, y_norm } => {
                let px_x = (x_norm.clamp(0.0, 1.0) * vw as f32).round();
                let px_y = (y_norm.clamp(0.0, 1.0) * vh as f32).round();
                for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
                    let _ = session
                        .send_cdp(
                            "Input.dispatchMouseEvent",
                            json!({
                                "type": kind,
                                "x": px_x,
                                "y": px_y,
                                "button": "right",
                                "clickCount": 1,
                            }),
                        )
                        .await;
                }
            }
            super::CdpInteractionKind::MouseMove { x_norm, y_norm } => {
                let px_x = (x_norm.clamp(0.0, 1.0) * vw as f32).round();
                let px_y = (y_norm.clamp(0.0, 1.0) * vh as f32).round();
                let _ = session
                    .send_cdp(
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": "mouseMoved",
                            "x": px_x,
                            "y": px_y,
                        }),
                    )
                    .await;
            }
            super::CdpInteractionKind::Scroll {
                x_norm,
                y_norm,
                delta_y,
            } => {
                let px_x = (x_norm.clamp(0.0, 1.0) * vw as f32).round();
                let px_y = (y_norm.clamp(0.0, 1.0) * vh as f32).round();
                let _ = session
                    .send_cdp(
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": "mouseWheel",
                            "x": px_x,
                            "y": px_y,
                            "deltaX": 0.0,
                            "deltaY": delta_y,
                        }),
                    )
                    .await;
            }
            super::CdpInteractionKind::TypeText { text, submit } => {
                if !text.is_empty() {
                    let _ = session
                        .send_cdp("Input.insertText", json!({ "text": text }))
                        .await;
                }
                if submit {
                    for kind in ["rawKeyDown", "keyUp"] {
                        let _ = session
                            .send_cdp(
                                "Input.dispatchKeyEvent",
                                json!({
                                    "type": kind,
                                    "key": "Enter",
                                    "code": "Enter",
                                    "windowsVirtualKeyCode": 13,
                                    "nativeVirtualKeyCode": 13,
                                }),
                            )
                            .await;
                    }
                }
            }
            super::CdpInteractionKind::KeyPress { key } => {
                let vk = cdp_virtual_key_code(&key);
                for kind in ["rawKeyDown", "keyUp"] {
                    let mut payload = json!({ "type": kind, "key": key });
                    if vk > 0 {
                        payload["windowsVirtualKeyCode"] = json!(vk);
                        payload["nativeVirtualKeyCode"] = json!(vk);
                    }
                    let _ = session.send_cdp("Input.dispatchKeyEvent", payload).await;
                }
            }
            super::CdpInteractionKind::KeyEvent {
                event_type,
                key,
                modifiers,
            } => {
                let cdp_type = match event_type.as_str() {
                    "keyUp" | "keyup" | "up" => "keyUp",
                    "char" => "char",
                    _ => "rawKeyDown",
                };
                let vk = cdp_virtual_key_code(&key);
                let mut payload = json!({
                    "type": cdp_type,
                    "key": key,
                    "modifiers": modifiers & 0x0F,
                });
                if vk > 0 {
                    payload["windowsVirtualKeyCode"] = json!(vk);
                    payload["nativeVirtualKeyCode"] = json!(vk);
                }
                if cdp_type == "rawKeyDown" && key.chars().count() == 1 && (modifiers & 0x06) == 0 {
                    payload["text"] = json!(key);
                }
                let _ = session.send_cdp("Input.dispatchKeyEvent", payload).await;
            }
            super::CdpInteractionKind::Navigate { url: target_url } => {
                validate_browser_url(&target_url)?;
                apply_site_download_behavior(session, Some(&target_url)).await;
                navigate_session(session, &target_url, 15).await?;
                let _ = session.eval_json(CDP_DIAGNOSTICS_HOOK_SCRIPT, false).await;
            }
            super::CdpInteractionKind::Back => {
                let _ = session.eval_json("history.back(); true", false).await;
            }
            super::CdpInteractionKind::Forward => {
                let _ = session.eval_json("history.forward(); true", false).await;
            }
            super::CdpInteractionKind::Reload => {
                let _ = session
                    .send_cdp("Page.reload", json!({ "ignoreCache": false }))
                    .await;
            }
        }
    }

    tokio::time::sleep(std::time::Duration::from_millis(if is_hover {
        35
    } else {
        90
    }))
    .await;
    collect_live_preview_frame(url, viewport).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::browser::ws::compute_accept_key;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn read_ws_frame(stream: &mut tokio::net::TcpStream) -> String {
        let mut head = [0u8; 2];
        stream.read_exact(&mut head).await.unwrap();
        let len_code = head[1] & 0x7F;
        let len = match len_code {
            126 => {
                let mut ext = [0u8; 2];
                stream.read_exact(&mut ext).await.unwrap();
                u16::from_be_bytes(ext) as usize
            }
            127 => {
                let mut ext = [0u8; 8];
                stream.read_exact(&mut ext).await.unwrap();
                u64::from_be_bytes(ext) as usize
            }
            n => n as usize,
        };
        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask).await.unwrap();
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload).await.unwrap();
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
        String::from_utf8(payload).unwrap()
    }

    async fn write_ws_text(stream: &mut tokio::net::TcpStream, text: &str) {
        let bytes = text.as_bytes();
        let mut head = vec![0x81];
        if bytes.len() < 126 {
            head.push(bytes.len() as u8);
        } else {
            head.push(126);
            head.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        }
        stream.write_all(&head).await.unwrap();
        stream.write_all(bytes).await.unwrap();
    }

    #[test]
    fn parses_cdp_page_tabs_and_target_ids_cleanly() {
        assert_eq!(
            extract_target_id_from_ws("ws://127.0.0.1:9222/devtools/page/ABC123"),
            Some("ABC123".into())
        );
        let raw = vec![
            json!({"id": "t1", "type": "page", "title": "Docs", "url": "https://docs.local"}),
            json!({"id": "sw1", "type": "service_worker", "title": "SW", "url": "https://docs.local/sw.js"}),
            json!({"id": "t2", "type": "page", "title": "App", "url": "http://localhost:3000"}),
        ];
        let tabs = parse_cdp_page_tabs(&raw, Some("t2"));
        assert_eq!(tabs.len(), 2);
        assert!(!tabs[0].active);
        assert!(tabs[1].active);
        assert_eq!(tabs[1].title, "App");
    }

    #[tokio::test]
    async fn cdp_backend_runs_full_page_session_against_mock_cdp_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Connection 1: GET /json/list
            let (mut http_stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let mut http_req = Vec::new();
            loop {
                let n = http_stream.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                http_req.extend_from_slice(&buf[..n]);
                if http_req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let targets_json = serde_json::to_string(&json!([{
                "id": "tab-1",
                "type": "page",
                "webSocketDebuggerUrl": format!("ws://{addr}/devtools/page/tab-1")
            }]))
            .unwrap();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                targets_json.len(),
                targets_json
            );
            http_stream.write_all(http_resp.as_bytes()).await.unwrap();
            let _ = http_stream.shutdown().await;
            drop(http_stream);

            // Connection 2: WS /devtools/page/tab-1
            let (mut ws_stream, _) = listener.accept().await.unwrap();
            let mut req = Vec::new();
            loop {
                let n = ws_stream.read(&mut buf).await.unwrap();
                req.extend_from_slice(&buf[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req_str = String::from_utf8_lossy(&req);
            let key = req_str
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("sec-websocket-key")
                        .then(|| v.trim().to_string())
                })
                .unwrap();
            let accept = compute_accept_key(&key);
            ws_stream
                .write_all(
                    format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();

            let tiny_png_b64 = BASE64.encode([
                137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0,
                1, 8, 6, 0, 0, 0, 31, 21, 196, 137,
            ]);

            loop {
                let raw = match timeout(Duration::from_secs(5), read_ws_frame(&mut ws_stream)).await
                {
                    Ok(msg) => msg,
                    Err(_) => break,
                };
                if raw.is_empty() {
                    break;
                }
                let cmd: Value = serde_json::from_str(&raw).unwrap();
                let id = cmd["id"].as_u64().unwrap();
                let method = cmd["method"].as_str().unwrap();

                let result = match method {
                    "Page.enable"
                    | "Runtime.enable"
                    | "DOM.enable"
                    | "Performance.enable"
                    | "Page.addScriptToEvaluateOnNewDocument"
                    | "Input.dispatchMouseEvent"
                    | "Input.insertText"
                    | "Input.dispatchKeyEvent" => json!({}),
                    "Performance.getMetrics" => json!({
                        "metrics": [
                            {"name": "JSHeapUsedSize", "value": 12582912.0},
                            {"name": "LayoutCount", "value": 4.0}
                        ]
                    }),
                    "Page.navigate" => {
                        write_ws_text(
                            &mut ws_stream,
                            &json!({"method": "Page.loadEventFired", "params": {"timestamp": 1}})
                                .to_string(),
                        )
                        .await;
                        json!({"frameId": "f1"})
                    }
                    "Page.captureScreenshot" => json!({"data": tiny_png_b64}),
                    "Runtime.evaluate" => {
                        let expr = cmd["params"]["expression"].as_str().unwrap_or("");
                        if expr == "document.readyState" {
                            json!({"result": {"value": "complete"}})
                        } else if expr.contains("__codex_diag_installed__") {
                            json!({"result": {"value": true}})
                        } else if expr.contains("dom_content_loaded_ms") {
                            json!({"result": {"value": {"url": "https://example.com/", "dom_nodes": 42, "ttfb_ms": 18}}})
                        } else if expr.contains("location.href") && expr.contains("walkRoot") {
                            json!({"result": {"value": {
                                "url": "https://example.com/",
                                "title": "Example Domain",
                                "viewport_width": 1280,
                                "viewport_height": 720,
                                "nodes": [{
                                    "ref_id": "e1",
                                    "tag": "button",
                                    "role": "button",
                                    "name": "Submit",
                                    "value": null,
                                    "href": null,
                                    "x": 100.0,
                                    "y": 200.0,
                                    "width": 80.0,
                                    "height": 32.0,
                                    "interactive": true
                                }],
                                "text_excerpt": "Example Domain"
                            }}})
                        } else if expr.contains("location.href") {
                            json!({"result": {"value": {"url": "https://example.com/", "title": "Example Domain"}}})
                        } else if expr.contains("scrollIntoView")
                            && expr.contains("getBoundingClientRect")
                        {
                            json!({"result": {"value": {"x": 100.0, "y": 200.0}}})
                        } else if expr.contains("scrollIntoView") {
                            json!({"result": {"value": true}})
                        } else {
                            json!({"result": {"value": 42}})
                        }
                    }
                    _ => json!({}),
                };

                write_ws_text(
                    &mut ws_stream,
                    &json!({"id": id, "result": result}).to_string(),
                )
                .await;
            }
        });

        let backend = CdpBrowserBackend::new();
        let opened = backend
            .open(BrowserOpenOptions {
                cdp_url: Some(format!("http://{addr}")),
                url: Some("https://example.com".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(opened.contains("Attached CDP Browser"));

        let snap = backend.snapshot(50, true, true).await.unwrap();
        assert_eq!(snap.title, "Example Domain");
        assert_eq!(snap.nodes[0].ref_id, "e1");

        let clicked = backend
            .click(BrowserClickOptions {
                ref_id: Some("e1".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(clicked.contains("e1"));

        let hovered = backend
            .hover(BrowserHoverOptions {
                ref_id: Some("e1".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(hovered.0.contains("e1"));

        let scrolled = backend
            .scroll(BrowserScrollOptions {
                delta_y: 240.0,
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(scrolled.0.contains("dy=240"));

        let perf = backend.perf_metrics().await.unwrap();
        assert_eq!(perf["cdp_metrics"]["LayoutCount"], json!(4.0));
        assert_eq!(perf["navigation"]["dom_nodes"], json!(42));

        let typed = backend
            .type_text(BrowserTypeOptions {
                ref_id: Some("e1".into()),
                text: "hello".into(),
                submit: true,
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(typed.contains("5 character(s)"));

        let shot = backend
            .screenshot(BrowserScreenshotOptions {
                format: "png".into(),
                full_page: false,
                max_edge: 0,
                annotate: true,
                save_path: None,
            })
            .await
            .unwrap();
        assert_eq!(shot.mime_type, "image/png");

        let eval = backend.eval("21 * 2", true).await.unwrap();
        assert_eq!(eval.value, json!(42));

        backend.close().await.unwrap();
        server.abort();
    }
}
