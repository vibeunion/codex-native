pub mod cdp;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod fallback;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
pub mod ws;

use crate::tools::image_utils::DEFAULT_MAX_IMAGE_EDGE;
use crate::tools::{Tool, ToolExecutionOutput, WorkspacePath};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use cnx_protocol::types::ImageAttachment;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

pub use cdp::{
    audit_live_cdp_dom_health, capture_cdp_preview, check_live_cdp_preview_unsaved_changes,
    close_live_cdp_preview, inspect_cdp_element_at, interact_cdp_preview,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserSiteDownloadPolicy {
    Allow,
    #[default]
    Ask,
    Block,
}

impl BrowserSiteDownloadPolicy {
    pub const ALL: [Self; 3] = [Self::Allow, Self::Ask, Self::Block];

    pub const fn next(self) -> Self {
        match self {
            Self::Ask => Self::Allow,
            Self::Allow => Self::Block,
            Self::Block => Self::Ask,
        }
    }

    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Allow => ("允许此站点下载", "Allow site downloads"),
            Self::Ask => ("默认询问", "Ask / Default"),
            Self::Block => ("拦截此站点下载", "Block site downloads"),
        }
    }

    pub const fn cdp_behavior(self, has_download_dir: bool) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => {
                if has_download_dir {
                    "allow"
                } else {
                    "default"
                }
            }
            Self::Block => "deny",
        }
    }
}

pub fn extract_browser_site_origin(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed == "about:blank" {
        return None;
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = url::Url::parse(&candidate).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if let Some(port) = parsed.port() {
        Some(format!("{host}:{port}"))
    } else {
        Some(host)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CdpInteractionKind {
    Click {
        x_norm: f32,
        y_norm: f32,
    },
    RightClick {
        x_norm: f32,
        y_norm: f32,
    },
    MouseMove {
        x_norm: f32,
        y_norm: f32,
    },
    Scroll {
        x_norm: f32,
        y_norm: f32,
        delta_y: f32,
    },
    TypeText {
        text: String,
        submit: bool,
    },
    KeyPress {
        key: String,
    },
    Navigate {
        url: String,
    },
    Back,
    Forward,
    Reload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewViewport {
    #[default]
    Desktop,
    Tablet,
    Mobile,
}

impl PreviewViewport {
    pub const ALL: [Self; 3] = [Self::Desktop, Self::Tablet, Self::Mobile];

    pub const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Desktop => (1280, 800),
            Self::Tablet => (768, 1024),
            Self::Mobile => (390, 844),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Desktop => "Desktop",
            Self::Tablet => "Tablet",
            Self::Mobile => "Mobile",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdpPreviewCapture {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub page_title: String,
    pub page_url: String,
    pub console_errors: Vec<String>,
    pub failed_requests: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CdpDomHit {
    pub selector: String,
    pub tag: String,
    pub text: String,
    pub styles: String,
    pub rect_x: Option<f32>,
    pub rect_y: Option<f32>,
    pub rect_w: Option<f32>,
    pub rect_h: Option<f32>,
    pub codex_annotation: Option<String>,
}

static BROWSER_USER_TAKEOVER: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static BROWSER_DOWNLOAD_DIR: std::sync::OnceLock<std::sync::Mutex<Option<PathBuf>>> =
    std::sync::OnceLock::new();
static BROWSER_SITE_POLICIES: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, BrowserSiteDownloadPolicy>>,
> = std::sync::OnceLock::new();

pub fn set_browser_user_takeover(active: bool) {
    BROWSER_USER_TAKEOVER.store(active, std::sync::atomic::Ordering::SeqCst);
}

pub fn is_browser_user_takeover() -> bool {
    BROWSER_USER_TAKEOVER.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn set_remembered_browser_download_dir(dir: Option<PathBuf>) {
    let cell = BROWSER_DOWNLOAD_DIR.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut guard) = cell.lock() {
        *guard = dir.filter(|p| !p.as_os_str().is_empty());
    }
}

pub fn remembered_browser_download_dir() -> Option<PathBuf> {
    BROWSER_DOWNLOAD_DIR
        .get()
        .and_then(|c| c.lock().ok())
        .and_then(|g| g.clone())
}

pub fn set_browser_site_download_policies(
    policies: std::collections::HashMap<String, BrowserSiteDownloadPolicy>,
) {
    let cell = BROWSER_SITE_POLICIES
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(mut guard) = cell.lock() {
        *guard = policies;
    }
}

pub fn set_single_browser_site_download_policy(
    raw_url_or_origin: &str,
    policy: BrowserSiteDownloadPolicy,
) -> Option<String> {
    let origin = extract_browser_site_origin(raw_url_or_origin)?;
    let cell = BROWSER_SITE_POLICIES
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(mut guard) = cell.lock() {
        if policy == BrowserSiteDownloadPolicy::Ask {
            guard.remove(&origin);
        } else {
            guard.insert(origin.clone(), policy);
        }
    }
    Some(origin)
}

pub fn site_download_policy_for_url(raw_url: &str) -> BrowserSiteDownloadPolicy {
    let Some(origin) = extract_browser_site_origin(raw_url) else {
        return BrowserSiteDownloadPolicy::Ask;
    };
    BROWSER_SITE_POLICIES
        .get()
        .and_then(|c| c.lock().ok())
        .and_then(|g| g.get(&origin).copied())
        .unwrap_or(BrowserSiteDownloadPolicy::Ask)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserBinary {
    pub name: String,
    pub executable_path: PathBuf,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserOpenOptions {
    pub url: Option<String>,
    pub headless: bool,
    pub cdp_url: Option<String>,
    pub executable_path: Option<String>,
    pub user_data_dir: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MouseButtonKind {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserClickOptions {
    pub ref_id: Option<String>,
    pub selector: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub button: MouseButtonKind,
    pub double_click: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserTypeOptions {
    pub text: String,
    pub ref_id: Option<String>,
    pub selector: Option<String>,
    pub clear: bool,
    pub submit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserSnapshotNode {
    pub ref_id: String,
    pub tag: String,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub href: Option<String>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub interactive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserSnapshot {
    pub url: String,
    pub title: String,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub nodes: Vec<BrowserSnapshotNode>,
    pub text_excerpt: Option<String>,
}

fn default_scale_one() -> f64 {
    1.0
}

#[derive(Debug, Clone)]
pub struct BrowserScreenshotOptions {
    pub format: String,
    pub full_page: bool,
    pub max_edge: u32,
    pub annotate: bool,
    pub save_path: Option<PathBuf>,
}

impl Default for BrowserScreenshotOptions {
    fn default() -> Self {
        Self {
            format: "jpeg".into(),
            full_page: false,
            max_edge: DEFAULT_MAX_IMAGE_EDGE,
            annotate: false,
            save_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserScreenshot {
    pub mime_type: String,
    pub data_base64: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_height: Option<u32>,
    #[serde(default = "default_scale_one")]
    pub scale_factor: f64,
    pub byte_len: usize,
    pub saved_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserEvalResult {
    pub value: Value,
}

pub trait BrowserPlatform: Send + Sync {
    fn discover_binaries(&self) -> Vec<BrowserBinary>;
    fn default_profile_dir(&self) -> PathBuf;
}

#[async_trait]
pub trait BrowserBackend: Send + Sync {
    async fn open(&self, options: BrowserOpenOptions) -> Result<String>;
    async fn navigate(&self, url: &str, timeout_secs: u64) -> Result<(String, String)>;
    async fn snapshot(
        &self,
        max_nodes: usize,
        include_text: bool,
        viewport_only: bool,
    ) -> Result<BrowserSnapshot>;
    async fn click(&self, options: BrowserClickOptions) -> Result<String>;
    async fn type_text(&self, options: BrowserTypeOptions) -> Result<String>;
    async fn screenshot(&self, options: BrowserScreenshotOptions) -> Result<BrowserScreenshot>;
    async fn eval(&self, expression: &str, await_promise: bool) -> Result<BrowserEvalResult>;
    async fn close(&self) -> Result<()>;
}

fn current_platform() -> &'static dyn BrowserPlatform {
    #[cfg(target_os = "macos")]
    {
        &macos::MacOsBrowserPlatform
    }
    #[cfg(target_os = "windows")]
    {
        &windows::WindowsBrowserPlatform
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        &fallback::FallbackBrowserPlatform
    }
}

pub fn discover_browser_binaries() -> Vec<BrowserBinary> {
    current_platform().discover_binaries()
}

pub fn default_profile_dir() -> PathBuf {
    current_platform().default_profile_dir()
}

pub fn validate_browser_url(raw: &str) -> Result<()> {
    let trimmed = raw.trim();
    if trimmed == "about:blank" {
        return Ok(());
    }
    let parsed =
        url::Url::parse(trimmed).map_err(|e| anyhow::anyhow!("Invalid URL '{raw}': {e}"))?;
    match parsed.scheme() {
        "http" | "https" | "file" => Ok(()),
        other => bail!("Unsupported browser URL scheme '{other}'. Expected http, https, or file."),
    }
}

/// Formats a browser snapshot into a compact, token-efficient line representation.
pub fn format_compact_snapshot(snapshot: &BrowserSnapshot) -> String {
    let mut out = format!(
        "URL: {} | Title: {} | Viewport: {}x{}",
        snapshot.url, snapshot.title, snapshot.viewport_width, snapshot.viewport_height
    );
    if snapshot.nodes.is_empty() {
        out.push_str("\n(no visible interactive nodes)");
    } else {
        out.push('\n');
        for node in &snapshot.nodes {
            let mut line = format!("[{}] {}", node.ref_id, node.role);
            if node.tag != node.role {
                line.push_str(&format!("<{}>", node.tag));
            }
            let name = node.name.trim();
            if !name.is_empty() {
                line.push_str(&format!(" \"{name}\""));
            }
            if let Some(val) = node
                .value
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                line.push_str(&format!(" val=\"{val}\""));
            }
            if let Some(href) = node
                .href
                .as_deref()
                .map(str::trim)
                .filter(|h| !h.is_empty())
            {
                line.push_str(&format!(" href=\"{href}\""));
            }
            line.push_str(&format!(" @({:.0},{:.0})", node.x, node.y));
            out.push('\n');
            out.push_str(&line);
        }
    }
    if let Some(text) = snapshot
        .text_excerpt
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        out.push_str("\n\nPage text:\n");
        out.push_str(text);
    }
    out
}

pub struct BrowserTool {
    workspace_dir: PathBuf,
    backend: Arc<dyn BrowserBackend>,
    default_cdp_url: Option<String>,
}

impl BrowserTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self::with_backend(workspace_dir, Arc::new(cdp::CdpBrowserBackend::new()))
    }

    pub fn with_default_cdp_url(
        workspace_dir: impl Into<PathBuf>,
        default_cdp_url: Option<String>,
    ) -> Self {
        let mut tool = Self::new(workspace_dir);
        tool.default_cdp_url = default_cdp_url
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        tool
    }

    pub fn with_backend(
        workspace_dir: impl Into<PathBuf>,
        backend: Arc<dyn BrowserBackend>,
    ) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            backend,
            default_cdp_url: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChromeCdpTab {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChromeCdpProbe {
    pub browser_version: String,
    pub debugger_url: String,
    pub tabs: Vec<ChromeCdpTab>,
}

pub fn normalize_cdp_http_endpoint(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok("http://127.0.0.1:9222".to_string());
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let parsed = url::Url::parse(trimmed).context("Invalid CDP HTTP URL")?;
        let host = parsed.host_str().unwrap_or("127.0.0.1");
        let port = parsed.port_or_known_default().unwrap_or(9222);
        return Ok(format!("{}://{}:{}", parsed.scheme(), host, port));
    }
    if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        let parsed = url::Url::parse(trimmed).context("Invalid CDP WebSocket URL")?;
        let scheme = if parsed.scheme() == "wss" {
            "https"
        } else {
            "http"
        };
        let host = parsed.host_str().unwrap_or("127.0.0.1");
        let port = parsed.port_or_known_default().unwrap_or(9222);
        return Ok(format!("{scheme}://{host}:{port}"));
    }
    Ok(format!("http://{}", trimmed.trim_end_matches('/')))
}

pub(super) fn shared_cdp_http_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(std::time::Duration::from_secs(3))
                .timeout(std::time::Duration::from_secs(10))
                .pool_idle_timeout(std::time::Duration::from_secs(60))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

pub async fn probe_chrome_cdp(cdp_endpoint: &str) -> Result<ChromeCdpProbe> {
    let base = normalize_cdp_http_endpoint(cdp_endpoint)?;
    let client = shared_cdp_http_client();
    let ver_resp = client
        .get(format!("{base}/json/version"))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .with_context(|| format!("Failed to reach Chrome CDP at {base}"))?
        .error_for_status()
        .context("Chrome CDP /json/version returned error")?;
    let ver_body = cnx_providers::proxy::read_response_text_bounded(ver_resp, 2 * 1024 * 1024)
        .await
        .context("Failed to read /json/version")?;
    let ver_json: Value =
        serde_json::from_str(&ver_body).context("Invalid JSON from /json/version")?;
    let browser_version = ver_json
        .get("Browser")
        .and_then(Value::as_str)
        .unwrap_or("Chrome CDP")
        .to_string();
    let debugger_url = ver_json
        .get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .unwrap_or(&base)
        .to_string();

    let resp = client
        .get(format!("{base}/json/list"))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .with_context(|| format!("Failed to fetch Chrome tabs at {base}/json/list"))?;
    let tabs_raw: Vec<Value> =
        cnx_providers::proxy::read_response_text_bounded(resp, 2 * 1024 * 1024)
            .await
            .ok()
            .and_then(|txt| serde_json::from_str(&txt).ok())
            .unwrap_or_default();
    let tabs = tabs_raw
        .into_iter()
        .filter(|t| t.get("type").and_then(Value::as_str).unwrap_or("page") == "page")
        .take(20)
        .map(|t| ChromeCdpTab {
            title: t
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("(untitled)")
                .to_string(),
            url: t
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
        .collect();

    Ok(ChromeCdpProbe {
        browser_version,
        debugger_url,
        tabs,
    })
}

pub fn chrome_debug_launch_command(port: u16) -> String {
    let bin = discover_browser_binaries()
        .into_iter()
        .next()
        .map(|b| b.executable_path.display().to_string())
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into()
            } else if cfg!(target_os = "windows") {
                "chrome.exe".into()
            } else {
                "google-chrome".into()
            }
        });
    let profile = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("chrome-bridge-profile");
    format!(
        "\"{bin}\" --remote-debugging-port={port} --user-data-dir=\"{}\"",
        profile.display()
    )
}

pub fn launch_chrome_with_debugging(port: u16) -> Result<String> {
    let binary = discover_browser_binaries()
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("No Chrome/Chromium/Edge binary found on this machine"))?;
    let profile_dir = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("chrome-bridge-profile");
    std::fs::create_dir_all(&profile_dir).with_context(|| {
        format!(
            "Failed to create Chrome bridge profile dir {}",
            profile_dir.display()
        )
    })?;

    let mut browser_cmd = std::process::Command::new(&binary.executable_path);
    cnx_protocol::process::hide_std_console_window(&mut browser_cmd);
    browser_cmd
        .arg(format!("--remote-debugging-port={port}"))
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("Failed to launch {}", binary.name))?;

    Ok(format!(
        "Launched {} on http://127.0.0.1:{port} (profile: {})",
        binary.name,
        profile_dir.display()
    ))
}

#[async_trait]
impl Tool for BrowserTool {
    fn name(&self) -> &str {
        "browser"
    }

    fn description(&self) -> &str {
        "Automate a local Chromium/Chrome/Edge browser via Chrome DevTools Protocol (CDP) on macOS and Windows. \
         Supports actions: open, navigate, snapshot (returns [e1], [e2] element refs), click, type, screenshot (multimodal image), eval, close."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["open", "navigate", "snapshot", "click", "type", "screenshot", "eval", "close"],
                    "description": "Browser automation action to run"
                },
                "url": {
                    "type": "string",
                    "description": "Target URL for 'open' or 'navigate'"
                },
                "headless": {
                    "type": "boolean",
                    "description": "Launch browser headless when spawning (default false)",
                    "default": false
                },
                "cdp_url": {
                    "type": "string",
                    "description": "Optional existing CDP http:// or ws:// endpoint to attach to"
                },
                "executable_path": {
                    "type": "string",
                    "description": "Optional browser executable path override"
                },
                "user_data_dir": {
                    "type": "string",
                    "description": "Optional browser profile directory override"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Navigation timeout in seconds (default 15)",
                    "default": 15
                },
                "max_nodes": {
                    "type": "integer",
                    "description": "Maximum interactive nodes to collect in snapshot (default 120, max 300)",
                    "default": 120
                },
                "include_text": {
                    "type": "boolean",
                    "description": "Include page visible text excerpt in snapshot (default true)",
                    "default": true
                },
                "viewport_only": {
                    "type": "boolean",
                    "description": "Only include elements near/inside the current viewport in snapshot (default true)",
                    "default": true
                },
                "format": {
                    "type": "string",
                    "enum": ["compact", "json", "jpeg", "png"],
                    "description": "For snapshot: 'compact' (default) or 'json'. For screenshot: 'jpeg' (default) or 'png'."
                },
                "max_edge": {
                    "type": "integer",
                    "description": "Maximum longest pixel edge for screenshot downscaling (default 1280; 0 disables resize)",
                    "default": 1280
                },
                "annotate": {
                    "type": "boolean",
                    "description": "Draw temporary Set-of-Mark [e1] visual labels on page elements during screenshot (default false)",
                    "default": false
                },
                "ref_id": {
                    "type": "string",
                    "description": "Element reference ID from snapshot (e.g. 'e1') for click/type"
                },
                "selector": {
                    "type": "string",
                    "description": "CSS selector for click/type when ref_id is not used"
                },
                "x": {
                    "type": "number",
                    "description": "Viewport X coordinate for click"
                },
                "y": {
                    "type": "number",
                    "description": "Viewport Y coordinate for click"
                },
                "button": {
                    "type": "string",
                    "enum": ["left", "right", "middle"],
                    "description": "Mouse button for click (default left)"
                },
                "double_click": {
                    "type": "boolean",
                    "description": "Perform double-click (default false)",
                    "default": false
                },
                "text": {
                    "type": "string",
                    "description": "Text to insert for 'type' action"
                },
                "clear": {
                    "type": "boolean",
                    "description": "Clear input value before typing (default false)",
                    "default": false
                },
                "submit": {
                    "type": "boolean",
                    "description": "Press Enter after typing (default false)",
                    "default": false
                },
                "full_page": {
                    "type": "boolean",
                    "description": "Capture beyond viewport for screenshot (default false)",
                    "default": false
                },
                "save_path": {
                    "type": "string",
                    "description": "Optional workspace-relative path to save screenshot bytes"
                },
                "expression": {
                    "type": "string",
                    "description": "JavaScript expression to evaluate for 'eval'"
                },
                "await_promise": {
                    "type": "boolean",
                    "description": "Await promise returned by expression (default true)",
                    "default": true
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        Ok(self.execute_rich(arguments).await?.text)
    }

    async fn execute_rich(&self, arguments: Value) -> Result<ToolExecutionOutput> {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing required 'action' argument"))?;

        if is_browser_user_takeover()
            && matches!(
                action,
                "open" | "navigate" | "click" | "type" | "eval" | "close"
            )
        {
            return Ok(ToolExecutionOutput::text(
                "Browser session is currently in manual User Takeover ('Take over' mode in Preview). \
                 Wait for the user to click 'Return control' before running mutating browser actions \
                 (read-only 'snapshot' and 'screenshot' remain available).",
            ));
        }

        match action {
            "open" => {
                if arguments
                    .get("executable_path")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
                {
                    anyhow::bail!(
                        "Custom browser `executable_path` tool argument is disabled for security; configure CODEX_BROWSER_PATH in the host environment instead"
                    );
                }
                let safe_user_data_dir = if let Some(raw_dir) = arguments
                    .get("user_data_dir")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let p = PathBuf::from(raw_dir);
                    anyhow::ensure!(
                        !p.is_absolute()
                            && !p.components().any(|c| matches!(
                                c,
                                std::path::Component::ParentDir
                                    | std::path::Component::RootDir
                                    | std::path::Component::Prefix(_)
                            )),
                        "browser `user_data_dir` must be a relative profile name without traversal"
                    );
                    Some(raw_dir.to_string())
                } else {
                    None
                };
                let options = BrowserOpenOptions {
                    url: arguments
                        .get("url")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    headless: arguments
                        .get("headless")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    cdp_url: arguments
                        .get("cdp_url")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| self.default_cdp_url.clone()),
                    executable_path: None,
                    user_data_dir: safe_user_data_dir,
                };
                Ok(ToolExecutionOutput::text(self.backend.open(options).await?))
            }
            "navigate" => {
                let url = arguments
                    .get("url")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("navigate requires 'url'"))?;
                let timeout_secs = arguments
                    .get("timeout_secs")
                    .and_then(Value::as_u64)
                    .unwrap_or(15);
                let (final_url, title) = self.backend.navigate(url, timeout_secs).await?;
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &serde_json::json!({
                        "url": final_url,
                        "title": title,
                    }),
                )?))
            }
            "snapshot" => {
                let max_nodes = arguments
                    .get("max_nodes")
                    .and_then(Value::as_u64)
                    .unwrap_or(120) as usize;
                let include_text = arguments
                    .get("include_text")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let viewport_only = arguments
                    .get("viewport_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let format = arguments
                    .get("format")
                    .and_then(Value::as_str)
                    .unwrap_or("compact");
                let snapshot = self
                    .backend
                    .snapshot(max_nodes, include_text, viewport_only)
                    .await?;
                let text = if format.eq_ignore_ascii_case("json") {
                    serde_json::to_string_pretty(&snapshot)?
                } else {
                    format_compact_snapshot(&snapshot)
                };
                Ok(ToolExecutionOutput::text(text))
            }
            "click" => {
                let button = match arguments
                    .get("button")
                    .and_then(Value::as_str)
                    .unwrap_or("left")
                {
                    "right" => MouseButtonKind::Right,
                    "middle" => MouseButtonKind::Middle,
                    _ => MouseButtonKind::Left,
                };
                let options = BrowserClickOptions {
                    ref_id: arguments
                        .get("ref_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    selector: arguments
                        .get("selector")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    x: arguments.get("x").and_then(Value::as_f64),
                    y: arguments.get("y").and_then(Value::as_f64),
                    button,
                    double_click: arguments
                        .get("double_click")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                Ok(ToolExecutionOutput::text(
                    self.backend.click(options).await?,
                ))
            }
            "type" => {
                let text = arguments
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("type requires 'text'"))?
                    .to_string();
                let options = BrowserTypeOptions {
                    text,
                    ref_id: arguments
                        .get("ref_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    selector: arguments
                        .get("selector")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    clear: arguments
                        .get("clear")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    submit: arguments
                        .get("submit")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                Ok(ToolExecutionOutput::text(
                    self.backend.type_text(options).await?,
                ))
            }
            "screenshot" => {
                let format = arguments
                    .get("format")
                    .and_then(Value::as_str)
                    .unwrap_or("jpeg")
                    .to_string();
                let full_page = arguments
                    .get("full_page")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let max_edge = arguments
                    .get("max_edge")
                    .and_then(Value::as_u64)
                    .map(|v| v as u32)
                    .unwrap_or(DEFAULT_MAX_IMAGE_EDGE);
                let annotate = arguments
                    .get("annotate")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let save_path = match arguments.get("save_path").and_then(Value::as_str) {
                    Some(raw) => Some(WorkspacePath::new(&self.workspace_dir).for_write(raw)?),
                    None => None,
                };
                let shot = self
                    .backend
                    .screenshot(BrowserScreenshotOptions {
                        format,
                        full_page,
                        max_edge,
                        annotate,
                        save_path,
                    })
                    .await?;
                let meta = serde_json::to_string_pretty(&serde_json::json!({
                    "mime_type": shot.mime_type,
                    "width": shot.width,
                    "height": shot.height,
                    "original_width": shot.original_width,
                    "original_height": shot.original_height,
                    "scale_factor": shot.scale_factor,
                    "byte_len": shot.byte_len,
                    "saved_path": shot.saved_path,
                    "annotated": annotate,
                }))?;
                Ok(ToolExecutionOutput::with_images(
                    meta,
                    vec![ImageAttachment {
                        mime_type: shot.mime_type,
                        data_base64: shot.data_base64,
                        width: shot.width,
                        height: shot.height,
                    }],
                ))
            }
            "eval" => {
                let expression = arguments
                    .get("expression")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("eval requires 'expression'"))?;
                let await_promise = arguments
                    .get("await_promise")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let result = self.backend.eval(expression, await_promise).await?;
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &result,
                )?))
            }
            "close" => {
                self.backend.close().await?;
                Ok(ToolExecutionOutput::text("Browser session closed."))
            }
            other => bail!("Unsupported browser action '{other}'"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct MockBrowserBackend;

    #[async_trait]
    impl BrowserBackend for MockBrowserBackend {
        async fn open(&self, options: BrowserOpenOptions) -> Result<String> {
            Ok(format!("opened {:?}", options.url))
        }

        async fn navigate(&self, url: &str, _timeout_secs: u64) -> Result<(String, String)> {
            Ok((url.to_string(), "Mock Title".to_string()))
        }

        async fn snapshot(
            &self,
            _max_nodes: usize,
            _include_text: bool,
            _viewport_only: bool,
        ) -> Result<BrowserSnapshot> {
            Ok(BrowserSnapshot {
                url: "https://mock.local".into(),
                title: "Mock".into(),
                viewport_width: 1280,
                viewport_height: 720,
                nodes: vec![BrowserSnapshotNode {
                    ref_id: "e1".into(),
                    tag: "button".into(),
                    role: "button".into(),
                    name: "Submit".into(),
                    value: None,
                    href: None,
                    x: 40.0,
                    y: 24.0,
                    width: 80.0,
                    height: 30.0,
                    interactive: true,
                }],
                text_excerpt: Some("hello".into()),
            })
        }

        async fn click(&self, options: BrowserClickOptions) -> Result<String> {
            Ok(format!("clicked {:?}", options.ref_id))
        }

        async fn type_text(&self, options: BrowserTypeOptions) -> Result<String> {
            Ok(format!("typed {}", options.text))
        }

        async fn screenshot(&self, options: BrowserScreenshotOptions) -> Result<BrowserScreenshot> {
            let fmt = if options.format.eq_ignore_ascii_case("png") {
                "png"
            } else {
                "jpeg"
            };
            Ok(BrowserScreenshot {
                mime_type: format!("image/{fmt}"),
                data_base64: "AQID".into(),
                width: Some(100),
                height: Some(80),
                original_width: Some(100),
                original_height: Some(80),
                scale_factor: 1.0,
                byte_len: 3,
                saved_path: options.save_path.map(|p| p.display().to_string()),
            })
        }

        async fn eval(&self, expression: &str, _await_promise: bool) -> Result<BrowserEvalResult> {
            Ok(BrowserEvalResult {
                value: json!(expression),
            })
        }

        async fn close(&self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn browser_tool_dispatches_actions_and_attaches_screenshot_image() {
        let dir = tempfile::tempdir().unwrap();
        let tool = BrowserTool::with_backend(dir.path(), Arc::new(MockBrowserBackend));

        let nav = tool
            .execute_rich(json!({"action": "navigate", "url": "https://example.com"}))
            .await
            .unwrap();
        assert!(nav.text.contains("Mock Title"));
        assert!(nav.images.is_empty());

        let snap = tool
            .execute_rich(json!({"action": "snapshot"}))
            .await
            .unwrap();
        assert!(snap.text.contains("[e1] button \"Submit\" @(40,24)"));

        let shot = tool
            .execute_rich(
                json!({"action": "screenshot", "format": "png", "save_path": "shots/home.png"}),
            )
            .await
            .unwrap();
        assert_eq!(shot.images.len(), 1);
        assert_eq!(shot.images[0].mime_type, "image/png");
        assert_eq!(shot.images[0].data_base64, "AQID");
        assert!(shot.text.contains("home.png"));

        assert!(tool
            .execute_rich(json!({"action": "screenshot", "save_path": "../escape.png"}))
            .await
            .is_err());
    }

    #[test]
    fn normalizes_cdp_endpoint_and_builds_launch_cmd() {
        assert_eq!(
            normalize_cdp_http_endpoint("127.0.0.1:9222").unwrap(),
            "http://127.0.0.1:9222"
        );
        assert_eq!(
            normalize_cdp_http_endpoint("ws://127.0.0.1:9333/devtools/browser/1").unwrap(),
            "http://127.0.0.1:9333"
        );
        let cmd = chrome_debug_launch_command(9222);
        assert!(cmd.contains("--remote-debugging-port=9222"));
        assert_eq!(PreviewViewport::Desktop.dimensions(), (1280, 800));
        assert_eq!(PreviewViewport::Mobile.dimensions(), (390, 844));
    }
}
