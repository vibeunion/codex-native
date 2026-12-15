use super::ws::CdpWebSocket;
use super::{
    default_profile_dir, discover_browser_binaries, validate_browser_url, BrowserBackend,
    BrowserClickOptions, BrowserEvalResult, BrowserOpenOptions, BrowserScreenshot,
    BrowserScreenshotOptions, BrowserSnapshot, BrowserTypeOptions, MouseButtonKind,
};
use crate::tools::image_utils::{process_encoded_image, DEFAULT_JPEG_QUALITY};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex};
use tokio::time::{sleep, timeout, Instant};

const CDP_COMMAND_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
struct SnapshotRef {
    x: f64,
    y: f64,
}

struct BrowserSession {
    ws: CdpWebSocket,
    next_id: u64,
    child: Option<Child>,
    refs: HashMap<String, SnapshotRef>,
    browser_name: String,
    debugger_url: String,
}

impl BrowserSession {
    async fn send_cdp(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;

        let request = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        self.ws.send_text(&request.to_string()).await?;

        let deadline = Instant::now() + CDP_COMMAND_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                bail!("CDP command '{method}' timed out");
            }
            let raw = timeout(remaining, self.ws.recv_text())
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
                return Ok((trimmed.to_string(), trimmed.to_string()));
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

    async fn pick_or_create_page_ws(&self, http_base: &str) -> Result<String> {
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
        let ws = CdpWebSocket::connect(&page_ws_url).await?;
        Ok(BrowserSession {
            ws,
            next_id: 1,
            child: Some(child),
            refs: HashMap::new(),
            browser_name,
            debugger_url,
        })
    }
}

#[async_trait]
impl BrowserBackend for CdpBrowserBackend {
    async fn open(&self, options: BrowserOpenOptions) -> Result<String> {
        if let Some(url) = &options.url {
            validate_browser_url(url)?;
        }

        // Replace any previous session cleanly before starting a new one.
        self.close().await?;

        let mut session = if let Some(cdp_url) = &options.cdp_url {
            let (page_ws_url, debugger_url) = self.resolve_page_ws_url(cdp_url).await?;
            let ws = CdpWebSocket::connect(&page_ws_url).await?;
            BrowserSession {
                ws,
                next_id: 1,
                child: None,
                refs: HashMap::new(),
                browser_name: "Attached CDP Browser".into(),
                debugger_url,
            }
        } else {
            self.spawn_and_connect(&options).await?
        };

        session.send_cdp("Page.enable", json!({})).await?;
        session.send_cdp("Runtime.enable", json!({})).await?;
        session.send_cdp("DOM.enable", json!({})).await?;
        apply_site_download_behavior(&mut session, options.url.as_deref()).await;

        if let Some(url) = &options.url {
            navigate_session(&mut session, url, 15).await?;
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
        navigate_session(session, url, timeout_secs).await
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

        let (x, y, target_desc) = if let Some(ref_id) = options.ref_id.as_deref() {
            let escaped = serde_json::to_string(ref_id)?;
            let fresh = locate_element_center(
                session,
                &format!("document.querySelector('[data-codex-ref=' + {escaped} + ']')"),
            )
            .await?;
            match fresh {
                Some((cx, cy)) => (cx, cy, format!("ref {ref_id}")),
                None => match session.refs.get(ref_id) {
                    Some(cached) => (cached.x, cached.y, format!("cached ref {ref_id}")),
                    None => bail!("Snapshot element '{ref_id}' not found. Run snapshot first."),
                },
            }
        } else if let Some(selector) = options.selector.as_deref() {
            let escaped = serde_json::to_string(selector)?;
            let (cx, cy) =
                locate_element_center(session, &format!("document.querySelector({escaped})"))
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("Selector '{selector}' matched no element"))?;
            (cx, cy, format!("selector '{selector}'"))
        } else if let (Some(x), Some(y)) = (options.x, options.y) {
            (x, y, format!("coordinates ({x:.1}, {y:.1})"))
        } else {
            bail!("click requires ref_id, selector, or both x and y coordinates");
        };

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

    async fn type_text(&self, options: BrowserTypeOptions) -> Result<String> {
        let mut guard = self.session.lock().await;
        let session = require_session(&mut guard)?;

        if let Some(ref_id) = options.ref_id.as_deref() {
            let escaped = serde_json::to_string(ref_id)?;
            focus_and_optionally_clear(
                session,
                &format!("document.querySelector('[data-codex-ref=' + {escaped} + ']')"),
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
            let _ = session.ws.close().await;
            if let Some(mut child) = session.child.take() {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
        }
        Ok(())
    }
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
    const els = document.querySelectorAll('[data-codex-ref]');
    let i = 0;
    for (const el of els) {
        const ref = el.getAttribute('data-codex-ref');
        if (!ref) continue;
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
                            el.setAttribute('data-codex-ref', refId);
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

static LIVE_PREVIEW_BACKEND: std::sync::OnceLock<(CdpBrowserBackend, Mutex<Option<String>>)> =
    std::sync::OnceLock::new();

fn shared_live_preview_backend() -> &'static (CdpBrowserBackend, Mutex<Option<String>>) {
    LIVE_PREVIEW_BACKEND.get_or_init(|| (CdpBrowserBackend::new(), Mutex::new(None)))
}

/// Closes any persistent live CDP preview session cleanly.
pub async fn close_live_cdp_preview() {
    if let Some((backend, ep_slot)) = LIVE_PREVIEW_BACKEND.get() {
        *ep_slot.lock().await = None;
        let _ = backend.close().await;
    }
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
/// snapshot audit on the currently open live CDP preview session (zero WebView).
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
        sess_guard.is_none() || *ep_guard != desired_ep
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
        let mut guard = backend.session.lock().await;
        if let Some(session) = guard.as_mut() {
            let hook_script = r#"(() => {
                window.__codex_errors__ = [];
                window.addEventListener('error', (e) => {
                    window.__codex_errors__.push(String(e.message || e.type));
                });
                window.addEventListener('unhandledrejection', (e) => {
                    window.__codex_errors__.push(String(e.reason || 'unhandledrejection'));
                });
            })()"#;
            let _ = session
                .send_cdp(
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({ "source": hook_script }),
                )
                .await;
        }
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
                const errs = Array.isArray(window.__codex_errors__) ? window.__codex_errors__.slice(0, 12) : [];
                const failed = performance.getEntriesByType('resource')
                    .filter((r) => typeof r.responseStatus === 'number' && r.responseStatus >= 400)
                    .slice(0, 12)
                    .map((r) => `${r.responseStatus} ${r.name}`);
                return {
                    title: document.title || '',
                    url: location.href || '',
                    errors: errs,
                    failed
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
            const styles = `display:${{cs.display}}; font:${{cs.fontSize}}; color:${{cs.color}}; padding:${{cs.padding}}`;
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
                let vk = match key.as_str() {
                    "Enter" => 13,
                    "Backspace" => 8,
                    "Tab" => 9,
                    "Escape" => 27,
                    "ArrowUp" => 38,
                    "ArrowDown" => 40,
                    "ArrowLeft" => 37,
                    "ArrowRight" => 39,
                    _ => 0,
                };
                for kind in ["rawKeyDown", "keyUp"] {
                    let mut payload = json!({ "type": kind, "key": key });
                    if vk > 0 {
                        payload["windowsVirtualKeyCode"] = json!(vk);
                        payload["nativeVirtualKeyCode"] = json!(vk);
                    }
                    let _ = session.send_cdp("Input.dispatchKeyEvent", payload).await;
                }
            }
            super::CdpInteractionKind::Navigate { url: target_url } => {
                validate_browser_url(&target_url)?;
                apply_site_download_behavior(session, Some(&target_url)).await;
                navigate_session(session, &target_url, 15).await?;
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

            // Tiny valid 1x1 PNG header + data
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
                    | "Input.dispatchMouseEvent"
                    | "Input.insertText"
                    | "Input.dispatchKeyEvent" => json!({}),
                    "Page.navigate" => {
                        // Send an unsolicited CDP event first to verify filtering.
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
                        } else if expr.contains("location.href") && expr.contains("nodes") {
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
        assert_eq!(shot.width, Some(1));
        assert_eq!(shot.height, Some(1));

        let eval = backend.eval("21 * 2", true).await.unwrap();
        assert_eq!(eval.value, json!(42));

        backend.close().await.unwrap();
        server.abort();
    }
}
