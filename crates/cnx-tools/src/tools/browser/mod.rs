pub mod agent_web;
pub mod bridge;
pub mod cdp;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod fallback;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
pub mod ws;

use crate::tools::image_utils::{render_action_crosshair_receipt, DEFAULT_MAX_IMAGE_EDGE};
use crate::tools::{Tool, ToolExecutionOutput, WorkspacePath};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use cnx_protocol::types::ImageAttachment;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

pub use bridge::{
    auto_guide_bridge_extension_install, bridge_dir, browser_bridge_status,
    detect_browser_native_debug_support, ensure_bridge_runtime, ensure_bridge_runtime_sync,
    is_bridge_endpoint, list_bridge_tabs, open_browser_url, open_native_remote_debug_page,
    release_bridge_extension, run_bridge_install_wizard, BridgeConfig, BridgeInstallInfo,
    BrowserBridgeStatus, BrowserNativeDebugInfo, BRIDGE_ENDPOINT,
};
pub use cdp::{
    activate_live_cdp_tab, apply_live_cdp_style_adjust, audit_live_cdp_dom_health,
    audit_live_cdp_network_and_perf, capture_cdp_preview, check_live_cdp_preview_unsaved_changes,
    close_live_cdp_preview, close_live_cdp_tab, has_active_live_cdp_session,
    inspect_cdp_element_at, interact_cdp_preview, list_live_cdp_tabs, new_live_cdp_tab,
    shared_cdp_backend,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CdpTabInfo {
    pub id: String,
    pub title: String,
    pub url: String,
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CdpStyleAdjustPatch {
    pub selector: String,
    pub text_override: Option<String>,
    pub font_size: Option<String>,
    pub color: Option<String>,
    pub background_color: Option<String>,
    pub padding: Option<String>,
    pub border_radius: Option<String>,
}

impl CdpStyleAdjustPatch {
    pub fn to_annotation_summary(&self) -> String {
        let mut decls = Vec::new();
        if let Some(v) = self
            .font_size
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            decls.push(format!("font-size: {v}"));
        }
        if let Some(v) = self
            .color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            decls.push(format!("color: {v}"));
        }
        if let Some(v) = self
            .background_color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            decls.push(format!("background-color: {v}"));
        }
        if let Some(v) = self
            .padding
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            decls.push(format!("padding: {v}"));
        }
        if let Some(v) = self
            .border_radius
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            decls.push(format!("border-radius: {v}"));
        }
        let mut parts = Vec::new();
        if let Some(txt) = self
            .text_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(format!("text=\"{txt}\""));
        }
        if !decls.is_empty() {
            parts.push(format!("css=\"{}\"", decls.join("; ")));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("[style-adjust: {}]", parts.join(" "))
        }
    }
}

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
    KeyEvent {
        event_type: String,
        key: String,
        #[serde(default)]
        modifiers: u8,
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
    pub font_size: String,
    pub color: String,
    pub background_color: String,
    pub padding: String,
    pub border_radius: String,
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

/// Detects raw CDP/socket failures caused by a controlled browser process exiting
/// (Windows 10053 aborted connection / 10061 refused, or dead `/json/list`).
fn is_dead_cdp_error(err: &anyhow::Error) -> bool {
    let msg = format!("{err:#}").to_ascii_lowercase();
    msg.contains("os error 10053")
        || msg.contains("os error 10061")
        || msg.contains("connection refused")
        || msg.contains("actively refused")
}

/// Formats a `wait_for` condition without exposing raw Rust `Option` Debug syntax.
fn describe_page_condition(selector: Option<&str>, text: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(s) = selector.filter(|s| !s.trim().is_empty()) {
        parts.push(format!("selector `{s}`"));
    }
    if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
        parts.push(format!("text `{t}`"));
    }
    if parts.is_empty() {
        "page condition".to_string()
    } else {
        parts.join(", ")
    }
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
    #[serde(default)]
    pub attach_existing: bool,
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
pub struct BrowserHoverOptions {
    pub ref_id: Option<String>,
    pub selector: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserScrollOptions {
    pub ref_id: Option<String>,
    pub selector: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub delta_x: f64,
    pub delta_y: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserDragOptions {
    pub ref_id: Option<String>,
    pub selector: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub to_ref_id: Option<String>,
    pub to_selector: Option<String>,
    pub to_x: Option<f64>,
    pub to_y: Option<f64>,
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

    async fn hover(&self, options: BrowserHoverOptions) -> Result<(String, Option<(f64, f64)>)> {
        let pt = options.x.zip(options.y);
        let target = options
            .ref_id
            .or(options.selector)
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!("`{s}`"))
            .unwrap_or_else(|| "page".to_string());
        Ok((format!("Hovered {target}"), pt))
    }

    async fn scroll(&self, options: BrowserScrollOptions) -> Result<(String, Option<(f64, f64)>)> {
        let pt = options.x.zip(options.y);
        Ok((
            format!(
                "Scrolled (dx={:.0}, dy={:.0})",
                options.delta_x, options.delta_y
            ),
            pt,
        ))
    }

    async fn drag(&self, options: BrowserDragOptions) -> Result<(String, Option<(f64, f64)>)> {
        let pt = options.to_x.zip(options.to_y);
        Ok(("Dragged element".into(), pt))
    }

    async fn wait_for(
        &self,
        selector: Option<&str>,
        text: Option<&str>,
        _timeout_ms: u64,
    ) -> Result<String> {
        Ok(format!(
            "Matched wait_for ({})",
            describe_page_condition(selector, text)
        ))
    }

    async fn console_log(&self, _level_filter: Option<&str>, _clear: bool) -> Result<Value> {
        Ok(serde_json::json!({ "entries": [], "errors": [] }))
    }

    async fn network_log(&self, _only_failed: bool, _url_filter: Option<&str>) -> Result<Value> {
        Ok(serde_json::json!({ "requests": [], "failed": [] }))
    }

    async fn perf_metrics(&self) -> Result<Value> {
        Ok(serde_json::json!({ "metrics": {} }))
    }

    async fn list_tabs(&self) -> Result<Vec<CdpTabInfo>> {
        Ok(Vec::new())
    }

    async fn new_tab(&self, url: Option<&str>) -> Result<CdpTabInfo> {
        Ok(CdpTabInfo {
            id: "tab-new".into(),
            title: "New Tab".into(),
            url: url.unwrap_or("about:blank").to_string(),
            active: true,
        })
    }

    async fn activate_tab(&self, tab_id: &str) -> Result<CdpTabInfo> {
        Ok(CdpTabInfo {
            id: tab_id.to_string(),
            title: "Active Tab".into(),
            url: String::new(),
            active: true,
        })
    }

    async fn close_tab(&self, tab_id: &str) -> Result<String> {
        Ok(format!("Closed tab {tab_id}"))
    }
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
    full_cdp_access: bool,
}

impl BrowserTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self::with_backend(workspace_dir, cdp::shared_cdp_backend())
    }

    pub fn with_default_cdp_url(
        workspace_dir: impl Into<PathBuf>,
        default_cdp_url: Option<String>,
    ) -> Self {
        Self::with_options(workspace_dir, default_cdp_url, true)
    }

    pub fn with_options(
        workspace_dir: impl Into<PathBuf>,
        default_cdp_url: Option<String>,
        full_cdp_access: bool,
    ) -> Self {
        let mut tool = Self::new(workspace_dir);
        tool.default_cdp_url = default_cdp_url
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        tool.full_cdp_access = full_cdp_access;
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
            full_cdp_access: true,
        }
    }

    async fn maybe_attach_visual_receipt(
        &self,
        message: String,
        arguments: &Value,
        crosshair_point: Option<(f64, f64)>,
        badge: &str,
    ) -> Result<ToolExecutionOutput> {
        let want_receipt = arguments
            .get("verify_screenshot")
            .or_else(|| arguments.get("receipt"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !want_receipt {
            return Ok(ToolExecutionOutput::text(message));
        }
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let shot = match self
            .backend
            .screenshot(BrowserScreenshotOptions {
                format: "jpeg".into(),
                full_page: false,
                max_edge: DEFAULT_MAX_IMAGE_EDGE,
                annotate: false,
                save_path: None,
            })
            .await
        {
            Ok(s) => s,
            Err(_) => return Ok(ToolExecutionOutput::text(message)),
        };

        let pt = crosshair_point.or_else(|| parse_point_from_click_message(&message));
        if let Some((px, py)) = pt {
            if let Ok(raw_bytes) = BASE64.decode(&shot.data_base64) {
                let sx = px * shot.scale_factor;
                let sy = py * shot.scale_factor;
                if let Ok(marked) =
                    render_action_crosshair_receipt(&raw_bytes, sx, sy, badge, "jpeg")
                {
                    return Ok(ToolExecutionOutput::with_images(
                        format!("{message}\n[Visual receipt attached with crosshair at ({px:.0}, {py:.0})]"),
                        vec![ImageAttachment {
                            mime_type: marked.mime_type,
                            data_base64: BASE64.encode(&marked.bytes),
                            width: Some(marked.width),
                            height: Some(marked.height),
                        }],
                    ));
                }
            }
        }

        Ok(ToolExecutionOutput::with_images(
            format!("{message}\n[Post-action visual receipt attached]"),
            vec![ImageAttachment {
                mime_type: shot.mime_type,
                data_base64: shot.data_base64,
                width: shot.width,
                height: shot.height,
            }],
        ))
    }
}

fn parse_point_from_click_message(msg: &str) -> Option<(f64, f64)> {
    let (_, tail) = msg.rsplit_once("at (")?;
    let (coords, _) = tail.split_once(')')?;
    let (xs, ys) = coords.split_once(',')?;
    let x = xs.trim().parse::<f64>().ok()?;
    let y = ys.trim().parse::<f64>().ok()?;
    Some((x, y))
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
    if bridge::is_bridge_endpoint(cdp_endpoint) {
        let tabs = bridge::list_bridge_tabs().await?;
        let status = bridge::browser_bridge_status();
        let browser_version = if status.extension_version.trim().is_empty() {
            "Codex Native Browser Bridge".to_string()
        } else {
            format!(
                "Codex Native Browser Bridge v{}",
                status.extension_version.trim()
            )
        };
        return Ok(ChromeCdpProbe {
            browser_version,
            debugger_url: BRIDGE_ENDPOINT.to_string(),
            tabs: tabs
                .into_iter()
                .map(|t| ChromeCdpTab {
                    title: if t.title.trim().is_empty() {
                        "(untitled)".to_string()
                    } else {
                        t.title
                    },
                    url: t.url,
                })
                .collect(),
        });
    }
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

pub fn chrome_bridge_profile_dir() -> PathBuf {
    let dot_dir = format!(".{}", cnx_protocol::AppIdentity::compiled_slug());
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(dot_dir)
        .join("chrome-bridge-profile")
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
    let profile = chrome_bridge_profile_dir();
    let ext_dir = bridge::bridge_dir();
    format!(
        "\"{bin}\" --remote-debugging-port={port} --user-data-dir=\"{}\" --load-extension=\"{}\"",
        profile.display(),
        ext_dir.display()
    )
}

pub fn launch_chrome_with_debugging(port: u16) -> Result<String> {
    let binary = discover_browser_binaries()
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("No Chrome/Chromium/Edge binary found on this machine"))?;
    let profile_dir = chrome_bridge_profile_dir();
    std::fs::create_dir_all(&profile_dir).with_context(|| {
        format!(
            "Failed to create Chrome bridge profile dir {}",
            profile_dir.display()
        )
    })?;
    let ext_dir = bridge::ensure_bridge_runtime_sync()
        .map(|info| info.extension_dir)
        .unwrap_or_else(|_| bridge::bridge_dir().display().to_string());

    let mut browser_cmd = std::process::Command::new(&binary.executable_path);
    cnx_protocol::process::hide_std_console_window(&mut browser_cmd);
    browser_cmd
        .arg(format!("--remote-debugging-port={port}"))
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg(format!("--load-extension={ext_dir}"))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("Failed to launch {}", binary.name))?;

    Ok(format!(
        "Launched {} on http://127.0.0.1:{port} (profile: {}, auto-loaded bridge extension: {}, CDP bridge endpoint also available at bridge://local)",
        binary.name,
        profile_dir.display(),
        ext_dir
    ))
}

/// Ensures the localhost bridge server + embedded extension files are ready, then launches the
/// dedicated persistent browser with the extension auto-mounted.
pub async fn launch_chrome_with_bridge(port: u16) -> Result<String> {
    bridge::ensure_bridge_runtime().await?;
    launch_chrome_with_debugging(port)
}

#[async_trait]
impl Tool for BrowserTool {
    fn name(&self) -> &str {
        "browser"
    }

    fn description(&self) -> &str {
        "Automate a local Chromium/Chrome/Edge browser via Chrome DevTools Protocol (CDP) on macOS and Windows (shared persistent session synced with the live Pure-GPUI Preview Canvas). \
         Supports actions: open (pass attach_existing=true to reuse an active local Chrome debug port with logged-in cookies), navigate, snapshot (returns [e1], [e2] element refs), click, hover, scroll, drag, type, \
         wait_for (selector/text), batch (run up to 10 sequential browser steps in one turn), tabs (list/new/activate/close), \
         discover_site (3-tier probe of WebMCP document.modelContext tools, /.well-known/model-context.json, and /llms.txt), call_page_tool (invoke live page tool with mandatory confirmation gate), console_log, network_log, perf_metrics, screenshot, eval, close. \
         Pass verify_screenshot=true on click/type/scroll/drag/batch to receive an immediate post-action visual receipt."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "open",
                        "navigate",
                        "snapshot",
                        "click",
                        "hover",
                        "scroll",
                        "drag",
                        "type",
                        "wait_for",
                        "batch",
                        "tabs",
                        "console_log",
                        "network_log",
                        "perf_metrics",
                        "screenshot",
                        "discover_site",
                        "call_page_tool",
                        "eval",
                        "close"
                    ],
                    "description": "Browser automation action to run"
                },
                "attach_existing": {
                    "type": "boolean",
                    "description": "When true on action='open', auto-attach to an already-running local debug browser (127.0.0.1:9222/9229/9333) to reuse logged-in sessions (default false)",
                    "default": false
                },
                "steps": {
                    "type": "array",
                    "items": { "type": "object" },
                    "description": "Ordered browser action objects (max 10) to run sequentially when action='batch', short-circuiting on the first failure"
                },
                "sub_action": {
                    "type": "string",
                    "enum": ["list", "new", "activate", "close"],
                    "description": "Sub-action when action='tabs' (default 'list')"
                },
                "tab_id": {
                    "type": "string",
                    "description": "Target tab ID for tabs sub_action='activate' or 'close'"
                },
                "url": {
                    "type": "string",
                    "description": "Target URL for 'open', 'navigate', or 'tabs' (sub_action='new')"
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
                "timeout_ms": {
                    "type": "integer",
                    "description": "Maximum wait duration in ms for wait_for (default 5000, max 20000)",
                    "default": 5000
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
                "verify_screenshot": {
                    "type": "boolean",
                    "description": "Capture an automatic post-action screenshot receipt with crosshair marker (default false)",
                    "default": false
                },
                "ref_id": {
                    "type": "string",
                    "description": "Element reference ID from snapshot (e.g. 'e1') for click/hover/scroll/drag/type"
                },
                "selector": {
                    "type": "string",
                    "description": "CSS selector for click/hover/scroll/drag/type/wait_for"
                },
                "x": {
                    "type": "number",
                    "description": "Viewport X coordinate for click/hover/scroll/drag start"
                },
                "y": {
                    "type": "number",
                    "description": "Viewport Y coordinate for click/hover/scroll/drag start"
                },
                "to_ref_id": {
                    "type": "string",
                    "description": "Destination element ref ID for drag"
                },
                "to_selector": {
                    "type": "string",
                    "description": "Destination CSS selector for drag"
                },
                "to_x": {
                    "type": "number",
                    "description": "Destination viewport X coordinate for drag"
                },
                "to_y": {
                    "type": "number",
                    "description": "Destination viewport Y coordinate for drag"
                },
                "delta_x": {
                    "type": "number",
                    "description": "Horizontal wheel delta in pixels for scroll (default 0)",
                    "default": 0
                },
                "delta_y": {
                    "type": "number",
                    "description": "Vertical wheel delta in pixels for scroll (positive scrolls down; default 360)",
                    "default": 360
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
                    "description": "Text to insert for 'type' action, or visible text substring to wait for in 'wait_for'"
                },
                "clear": {
                    "type": "boolean",
                    "description": "Clear input value before typing, or clear stored console logs in console_log (default false)",
                    "default": false
                },
                "submit": {
                    "type": "boolean",
                    "description": "Press Enter after typing (default false)",
                    "default": false
                },
                "level": {
                    "type": "string",
                    "description": "Optional log level filter ('error', 'warn', 'all') for console_log"
                },
                "only_failed": {
                    "type": "boolean",
                    "description": "Only return HTTP >= 400 / failed network requests in network_log (default false)",
                    "default": false
                },
                "filter": {
                    "type": "string",
                    "description": "Optional URL substring filter for network_log"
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
                },
                "tool_name": {
                    "type": "string",
                    "description": "Registered WebMCP page tool name for action='call_page_tool'"
                },
                "tool_args": {
                    "type": "object",
                    "description": "JSON arguments object passed to action='call_page_tool'"
                },
                "user_confirmed": {
                    "type": "boolean",
                    "description": "Set true ONLY after explicit human confirmation for mutating/destructive call_page_tool operations (default false)",
                    "default": false
                },
                "max_llms_chars": {
                    "type": "integer",
                    "description": "Maximum characters of /llms.txt returned by action='discover_site' (default 12000)",
                    "default": 12000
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
            .unwrap_or_default()
            .to_string();
        let mut first_err = match self.execute_rich_inner(arguments.clone()).await {
            Ok(out) => return Ok(out),
            Err(err) => err,
        };
        if !matches!(action.as_str(), "open" | "close") && is_dead_cdp_error(&first_err) {
            let requested_cdp_url = arguments
                .get("cdp_url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| self.default_cdp_url.clone());
            let mut reattached = self
                .backend
                .open(BrowserOpenOptions {
                    cdp_url: requested_cdp_url.clone(),
                    attach_existing: true,
                    ..Default::default()
                })
                .await
                .is_ok();
            if !reattached && requested_cdp_url.is_some() {
                // Configured endpoint is gone; fall back to discovering a local browser.
                reattached = self
                    .backend
                    .open(BrowserOpenOptions {
                        attach_existing: true,
                        ..Default::default()
                    })
                    .await
                    .is_ok();
            }
            if !reattached {
                reattached = self
                    .backend
                    .open(BrowserOpenOptions::default())
                    .await
                    .is_ok();
            }
            if reattached {
                match self.execute_rich_inner(arguments).await {
                    Ok(mut out) => {
                        out.text = format!(
                            "Controlled browser connection dropped; reconnected automatically and retried the action.\n{}",
                            out.text
                        );
                        return Ok(out);
                    }
                    Err(err) => first_err = err,
                }
            }
        }
        if is_dead_cdp_error(&first_err) {
            return Err(anyhow::anyhow!(
                "Controlled browser is unavailable: the browser process or CDP endpoint closed unexpectedly, and automatic reconnect/restart could not complete the action ({first_err}). Retry the action, or call `browser` with action `open` to start a fresh session."
            ));
        }
        Err(first_err)
    }
}

impl BrowserTool {
    async fn execute_rich_inner(&self, arguments: Value) -> Result<ToolExecutionOutput> {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing required 'action' argument"))?;

        let is_mutating_tab_op = action == "tabs"
            && matches!(
                arguments.get("sub_action").and_then(Value::as_str),
                Some("new" | "activate" | "close")
            );
        if is_browser_user_takeover()
            && (is_mutating_tab_op
                || matches!(
                    action,
                    "open"
                        | "navigate"
                        | "click"
                        | "hover"
                        | "scroll"
                        | "drag"
                        | "type"
                        | "call_page_tool"
                        | "eval"
                        | "close"
                ))
        {
            return Ok(ToolExecutionOutput::text(
                "Browser session is currently in manual User Takeover ('Take over' mode in Preview). \
                 Wait for the user to click 'Return control' before running mutating browser actions \
                 (read-only 'snapshot', 'screenshot', 'console_log', 'network_log', and 'perf_metrics' remain available).",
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
                    attach_existing: arguments
                        .get("attach_existing")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                Ok(ToolExecutionOutput::text(self.backend.open(options).await?))
            }
            "batch" => {
                let steps = arguments
                    .get("steps")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow::anyhow!("batch requires a non-empty 'steps' array"))?;
                if steps.is_empty() || steps.len() > 10 {
                    bail!("batch 'steps' must contain between 1 and 10 actions");
                }
                let mut report_lines = Vec::with_capacity(steps.len());
                let mut last_images = Vec::new();
                for (idx, step) in steps.iter().enumerate() {
                    let step_action = step.get("action").and_then(Value::as_str).unwrap_or("");
                    if step_action.is_empty() || step_action == "batch" {
                        bail!(
                            "Invalid step #{} action '{step_action}' inside browser batch",
                            idx + 1
                        );
                    }
                    let out = Box::pin(self.execute_rich(step.clone()))
                        .await
                        .with_context(|| {
                            format!(
                                "Browser batch aborted at step {}/{} ({step_action})",
                                idx + 1,
                                steps.len()
                            )
                        })?;
                    report_lines.push(format!(
                        "Step {}/{} [{}]: {}",
                        idx + 1,
                        steps.len(),
                        step_action,
                        out.text
                    ));
                    if !out.images.is_empty() {
                        last_images = out.images;
                    }
                }
                let summary = report_lines.join("\n");
                if last_images.is_empty() {
                    self.maybe_attach_visual_receipt(summary, &arguments, None, "B")
                        .await
                } else {
                    Ok(ToolExecutionOutput::with_images(summary, last_images))
                }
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
                let x = arguments.get("x").and_then(Value::as_f64);
                let y = arguments.get("y").and_then(Value::as_f64);
                let options = BrowserClickOptions {
                    ref_id: arguments
                        .get("ref_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    selector: arguments
                        .get("selector")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    x,
                    y,
                    button,
                    double_click: arguments
                        .get("double_click")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                let msg = self.backend.click(options).await?;
                self.maybe_attach_visual_receipt(msg, &arguments, x.zip(y), "#1")
                    .await
            }
            "hover" => {
                let options = BrowserHoverOptions {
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
                };
                let (msg, pt) = self.backend.hover(options).await?;
                self.maybe_attach_visual_receipt(msg, &arguments, pt, "H")
                    .await
            }
            "scroll" => {
                let options = BrowserScrollOptions {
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
                    delta_x: arguments
                        .get("delta_x")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                    delta_y: arguments
                        .get("delta_y")
                        .and_then(Value::as_f64)
                        .unwrap_or(360.0),
                };
                let (msg, pt) = self.backend.scroll(options).await?;
                self.maybe_attach_visual_receipt(msg, &arguments, pt, "S")
                    .await
            }
            "drag" => {
                let options = BrowserDragOptions {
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
                    to_ref_id: arguments
                        .get("to_ref_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    to_selector: arguments
                        .get("to_selector")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    to_x: arguments.get("to_x").and_then(Value::as_f64),
                    to_y: arguments.get("to_y").and_then(Value::as_f64),
                };
                let (msg, pt) = self.backend.drag(options).await?;
                self.maybe_attach_visual_receipt(msg, &arguments, pt, "D")
                    .await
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
                let msg = self.backend.type_text(options).await?;
                self.maybe_attach_visual_receipt(msg, &arguments, None, "T")
                    .await
            }
            "wait_for" => {
                let selector = arguments
                    .get("selector")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let text = arguments
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if selector.is_none() && text.is_none() {
                    bail!("wait_for requires 'selector' and/or 'text'");
                }
                let timeout_ms = arguments
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(5_000)
                    .clamp(100, 20_000);
                let out = self.backend.wait_for(selector, text, timeout_ms).await?;
                Ok(ToolExecutionOutput::text(out))
            }
            "tabs" => {
                let sub = arguments
                    .get("sub_action")
                    .and_then(Value::as_str)
                    .unwrap_or("list");
                match sub {
                    "list" => {
                        let tabs = self.backend.list_tabs().await?;
                        Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                            &tabs,
                        )?))
                    }
                    "new" => {
                        let url = arguments.get("url").and_then(Value::as_str);
                        if let Some(u) = url {
                            validate_browser_url(u)?;
                        }
                        let tab = self.backend.new_tab(url).await?;
                        Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                            &tab,
                        )?))
                    }
                    "activate" => {
                        let tid = arguments
                            .get("tab_id")
                            .and_then(Value::as_str)
                            .ok_or_else(|| anyhow::anyhow!("tabs activate requires 'tab_id'"))?;
                        let tab = self.backend.activate_tab(tid).await?;
                        Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                            &tab,
                        )?))
                    }
                    "close" => {
                        let tid = arguments
                            .get("tab_id")
                            .and_then(Value::as_str)
                            .ok_or_else(|| anyhow::anyhow!("tabs close requires 'tab_id'"))?;
                        let res = self.backend.close_tab(tid).await?;
                        Ok(ToolExecutionOutput::text(res))
                    }
                    other => bail!("Unsupported tabs sub_action '{other}'"),
                }
            }
            "console_log" => {
                anyhow::ensure!(
                    self.full_cdp_access,
                    "Full CDP diagnostics (`console_log`) are disabled by policy (`browser_full_cdp_enabled = false`)."
                );
                let level = arguments.get("level").and_then(Value::as_str);
                let clear = arguments
                    .get("clear")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let val = self.backend.console_log(level, clear).await?;
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &val,
                )?))
            }
            "network_log" => {
                anyhow::ensure!(
                    self.full_cdp_access,
                    "Full CDP diagnostics (`network_log`) are disabled by policy (`browser_full_cdp_enabled = false`)."
                );
                let only_failed = arguments
                    .get("only_failed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let filter = arguments.get("filter").and_then(Value::as_str);
                let val = self.backend.network_log(only_failed, filter).await?;
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &val,
                )?))
            }
            "perf_metrics" => {
                anyhow::ensure!(
                    self.full_cdp_access,
                    "Full CDP diagnostics (`perf_metrics`) are disabled by policy (`browser_full_cdp_enabled = false`)."
                );
                let val = self.backend.perf_metrics().await?;
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &val,
                )?))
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
            "discover_site" => {
                let max_llms_chars = arguments
                    .get("max_llms_chars")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(12_000);
                let report = agent_web::discover_site_capabilities(
                    self.backend.as_ref(),
                    agent_web::SiteDiscoveryOptions { max_llms_chars },
                )
                .await?;
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &report,
                )?))
            }
            "call_page_tool" => {
                let tool_name = arguments
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("call_page_tool requires 'tool_name'"))?;
                let empty_args = serde_json::json!({});
                let tool_args = arguments.get("tool_args").unwrap_or(&empty_args);
                let user_confirmed = arguments
                    .get("user_confirmed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let outcome = agent_web::call_live_page_tool(
                    self.backend.as_ref(),
                    tool_name,
                    tool_args,
                    user_confirmed,
                )
                .await?;
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &outcome,
                )?))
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
            Ok(format!(
                "Clicked {:?} with left button at (40.0, 24.0)",
                options.ref_id
            ))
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
            let img = image::RgbaImage::from_pixel(100, 80, image::Rgba([245, 245, 245, 255]));
            let (mime, raw) = crate::tools::image_utils::encode_rgba_image(&img, fmt, 80).unwrap();
            Ok(BrowserScreenshot {
                mime_type: mime,
                data_base64: BASE64.encode(&raw),
                width: Some(100),
                height: Some(80),
                original_width: Some(100),
                original_height: Some(80),
                scale_factor: 1.0,
                byte_len: raw.len(),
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
    async fn browser_tool_dispatches_actions_diagnostics_tabs_and_receipts() {
        let dir = tempfile::tempdir().unwrap();
        let tool = BrowserTool::with_backend(dir.path(), Arc::new(MockBrowserBackend));

        let nav = tool
            .execute_rich(json!({"action": "navigate", "url": "https://example.com"}))
            .await
            .unwrap();
        assert!(nav.text.contains("Mock Title"));

        let snap = tool
            .execute_rich(json!({"action": "snapshot"}))
            .await
            .unwrap();
        assert!(snap.text.contains("[e1] button \"Submit\" @(40,24)"));

        let clicked = tool
            .execute_rich(json!({"action": "click", "ref_id": "e1", "verify_screenshot": true}))
            .await
            .unwrap();
        assert!(clicked.text.contains("Visual receipt attached"));
        assert_eq!(clicked.images.len(), 1);

        let waited = tool
            .execute_rich(json!({"action": "wait_for", "selector": "#ready", "timeout_ms": 500}))
            .await
            .unwrap();
        assert!(waited.text.contains("#ready"));

        let tabs = tool
            .execute_rich(
                json!({"action": "tabs", "sub_action": "new", "url": "https://example.org"}),
            )
            .await
            .unwrap();
        assert!(tabs.text.contains("https://example.org"));

        let net = tool
            .execute_rich(json!({"action": "network_log", "only_failed": true}))
            .await
            .unwrap();
        assert!(net.text.contains("failed"));

        let perf = tool
            .execute_rich(json!({"action": "perf_metrics"}))
            .await
            .unwrap();
        assert!(perf.text.contains("metrics"));

        let patch = CdpStyleAdjustPatch {
            selector: "button.cta".into(),
            text_override: Some("Get Started".into()),
            font_size: Some("16px".into()),
            color: Some("#ffffff".into()),
            background_color: None,
            padding: Some("8px 16px".into()),
            border_radius: None,
        };
        assert_eq!(
            patch.to_annotation_summary(),
            "[style-adjust: text=\"Get Started\" css=\"font-size: 16px; color: #ffffff; padding: 8px 16px\"]"
        );

        let batched = tool
            .execute_rich(json!({
                "action": "batch",
                "steps": [
                    {"action": "click", "ref_id": "e1"},
                    {"action": "type", "ref_id": "e1", "text": "codex", "submit": true},
                    {"action": "wait_for", "selector": "#done"}
                ],
                "verify_screenshot": true
            }))
            .await
            .unwrap();
        assert!(batched.text.contains("Step 1/3 [click]"));
        assert!(batched.text.contains("Step 2/3 [type]"));
        assert!(batched.text.contains("Step 3/3 [wait_for]"));
        assert_eq!(batched.images.len(), 1);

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
        assert!(!cmd.contains("--disable-extensions-except"));
        assert!(chrome_bridge_profile_dir()
            .to_string_lossy()
            .contains(&format!(".{}", cnx_protocol::AppIdentity::compiled_slug())));
        assert_eq!(PreviewViewport::Desktop.dimensions(), (1280, 800));
        assert_eq!(PreviewViewport::Mobile.dimensions(), (390, 844));
    }
}
