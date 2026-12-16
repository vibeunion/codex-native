#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod fallback;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use crate::tools::image_utils::{
    process_rgba_image, render_action_crosshair_receipt, SomMark, DEFAULT_JPEG_QUALITY,
    DEFAULT_MAX_IMAGE_EDGE,
};
use crate::tools::{Tool, ToolExecutionOutput, WorkspacePath};
use anyhow::{bail, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use cnx_protocol::types::ImageAttachment;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowInfo {
    pub app: String,
    pub title: String,
    pub pid: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_focused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiNode {
    pub id: String,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub depth: usize,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClickRequest {
    pub x: f64,
    pub y: f64,
    pub button: MouseButton,
    pub double_click: bool,
    #[serde(default)]
    pub background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_node: Option<UiNode>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HoverRequest {
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScrollRequest {
    pub x: f64,
    pub y: f64,
    pub delta_x: f64,
    pub delta_y: f64,
    #[serde(default)]
    pub background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DragRequest {
    pub from_x: f64,
    pub from_y: f64,
    pub to_x: f64,
    pub to_y: f64,
    pub button: MouseButton,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ScreenshotRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

fn default_scale_one() -> f64 {
    1.0
}

#[derive(Debug, Clone)]
pub struct DesktopScreenshotOptions {
    pub format: String,
    pub max_edge: u32,
    pub annotate_nodes: Vec<UiNode>,
    pub app: Option<String>,
}

impl Default for DesktopScreenshotOptions {
    fn default() -> Self {
        Self {
            format: "jpeg".into(),
            max_edge: DEFAULT_MAX_IMAGE_EDGE,
            annotate_nodes: Vec::new(),
            app: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopScreenshot {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionState {
    Granted,
    Denied,
    Unknown,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionItem {
    pub id: String,
    pub name_zh: String,
    pub name_en: String,
    pub state: PermissionState,
    pub detail_zh: String,
    pub detail_en: String,
    pub can_request: bool,
    pub can_open_settings: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopPermissionsReport {
    pub platform: String,
    pub abort_hotkey: String,
    pub items: Vec<PermissionItem>,
}

/// Checks whether a target process/window is an OS privilege or TCC security prompt
/// (macOS `SecurityAgent` / `UniversalAccessAuthWarn`, Windows `consent.exe` / `CredentialUIBroker`).
/// Note: Terminal apps (`Terminal`, `iTerm2`, `Warp`, `pwsh`, `cmd`, `WindowsTerminal`) are
/// intentionally ALLOWED so users can drive terminal TUIs smoothly.
pub fn is_os_security_auth_dialog(app_name: &str) -> bool {
    let norm = app_name
        .trim()
        .trim_end_matches(".exe")
        .trim_end_matches(".app")
        .to_ascii_lowercase();
    matches!(
        norm.as_str(),
        "securityagent"
            | "universalaccessauthwarn"
            | "coreservicesuiagent"
            | "consent"
            | "credentialuibroker"
    )
}

/// Checks whether a target process/window is `codex-native` itself to prevent accidental
/// self-click/self-type recursion loops unless `allow_self: true` is explicitly specified.
pub fn is_self_host_app(pid: u32, app_name: &str) -> bool {
    if pid > 0 && pid == std::process::id() {
        return true;
    }
    let norm = app_name
        .trim()
        .trim_end_matches(".exe")
        .trim_end_matches(".app")
        .to_ascii_lowercase();
    matches!(
        norm.as_str(),
        "codex-native" | "codex native" | "cnx-desktop"
    )
}

pub fn validate_target_process_safety(pid: u32, app_name: &str, allow_self: bool) -> Result<()> {
    if is_os_security_auth_dialog(app_name) {
        bail!(
            "Desktop automation blocked on OS security/privilege dialog '{app_name}'. Approve or dismiss system permission prompts manually."
        );
    }
    if !allow_self && is_self_host_app(pid, app_name) {
        bail!(
            "Prevented accidental self-automation on host window '{app_name}' (pass `allow_self: true` if you intentionally want to drive Codex Native's own UI)."
        );
    }
    Ok(())
}

#[async_trait]
pub trait DesktopBackend: Send + Sync {
    fn permissions_report(&self) -> DesktopPermissionsReport;
    fn request_permission(&self, permission_id: &str) -> Result<DesktopPermissionsReport>;
    fn open_permission_settings(&self, permission_id: &str) -> Result<()>;
    async fn list_windows(&self) -> Result<Vec<WindowInfo>>;
    async fn focus_app(&self, app: &str) -> Result<String>;
    async fn launch_app(&self, app: &str, args: &[String]) -> Result<String>;
    async fn ui_tree(
        &self,
        app: Option<&str>,
        max_depth: usize,
        max_nodes: usize,
    ) -> Result<Vec<UiNode>>;
    async fn screenshot(
        &self,
        region: Option<ScreenshotRegion>,
        save_path: Option<PathBuf>,
        options: DesktopScreenshotOptions,
    ) -> Result<DesktopScreenshot>;
    async fn click(&self, req: ClickRequest) -> Result<String>;
    async fn type_text(&self, text: &str) -> Result<String>;
    async fn hotkey(&self, keys: &[String]) -> Result<String>;
    async fn hover(&self, req: HoverRequest) -> Result<String>;
    async fn scroll(&self, req: ScrollRequest) -> Result<String>;
    async fn drag(&self, req: DragRequest) -> Result<String>;
    async fn type_text_with_options(
        &self,
        text: &str,
        _app: Option<&str>,
        _target_node: Option<&UiNode>,
        _background: bool,
    ) -> Result<String> {
        self.type_text(text).await
    }
    async fn hotkey_with_options(
        &self,
        keys: &[String],
        _app: Option<&str>,
        _background: bool,
    ) -> Result<String> {
        self.hotkey(keys).await
    }
}

fn default_backend() -> Arc<dyn DesktopBackend> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::MacOsDesktopBackend)
    }
    #[cfg(target_os = "windows")]
    {
        Arc::new(windows::WindowsDesktopBackend)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Arc::new(fallback::FallbackDesktopBackend)
    }
}

pub fn check_permissions() -> DesktopPermissionsReport {
    #[cfg(target_os = "macos")]
    {
        macos::check_permissions()
    }
    #[cfg(target_os = "windows")]
    {
        windows::check_permissions()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        fallback::check_permissions()
    }
}

pub fn request_permission(permission_id: &str) -> Result<DesktopPermissionsReport> {
    #[cfg(target_os = "macos")]
    {
        macos::request_permission(permission_id)
    }
    #[cfg(target_os = "windows")]
    {
        windows::request_permission(permission_id)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        fallback::request_permission(permission_id)
    }
}

pub fn open_permission_settings(permission_id: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::open_permission_settings(permission_id)
    }
    #[cfg(target_os = "windows")]
    {
        windows::open_permission_settings(permission_id)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        fallback::open_permission_settings(permission_id)
    }
}

pub fn is_global_abort_hotkey_pressed() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::is_global_abort_hotkey_pressed()
    }
    #[cfg(target_os = "windows")]
    {
        windows::is_global_abort_hotkey_pressed()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        fallback::is_global_abort_hotkey_pressed()
    }
}

pub fn abort_hotkey_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘⇧Esc"
    } else {
        "Ctrl+Alt+Esc"
    }
}

/// Maps a desktop coordinate `(coord)` inside `[origin, origin + span)` onto Win32 `0..=65535`.
pub fn normalize_absolute_mouse_coord(coord: i32, origin: i32, span: i32) -> Result<i32> {
    if span <= 1 {
        bail!("Virtual screen span must be > 1 (got {span})");
    }
    let rel = (coord as i64) - (origin as i64);
    let max_idx = (span as i64) - 1;
    let clamped = rel.clamp(0, max_idx);
    let scaled = ((clamped * 65535) + (max_idx / 2)) / max_idx;
    Ok(scaled as i32)
}

pub fn parse_hotkey_tokens(arguments: &Value) -> Result<Vec<String>> {
    if let Some(arr) = arguments.get("keys").and_then(Value::as_array) {
        let tokens: Vec<String> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if !tokens.is_empty() {
            return Ok(tokens);
        }
    }
    if let Some(raw) = arguments.get("hotkey").and_then(Value::as_str) {
        let tokens: Vec<String> = raw
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if !tokens.is_empty() {
            return Ok(tokens);
        }
    }
    bail!("hotkey requires 'keys' array or 'hotkey' string (e.g. [\"Cmd\", \"C\"] or \"Ctrl+C\")")
}

pub(crate) fn capture_screenshot_via_xcap(
    region: Option<ScreenshotRegion>,
    save_path: Option<PathBuf>,
    options: DesktopScreenshotOptions,
) -> Result<DesktopScreenshot> {
    use anyhow::Context as _;

    let window_capture = if region.is_none() {
        options
            .app
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|target_app| {
                let needle = target_app.to_ascii_lowercase();
                let windows = xcap::Window::all().ok()?;
                let chosen_win = windows
                    .into_iter()
                    .filter(|w| {
                        !w.is_minimized().unwrap_or(false)
                            && w.width().unwrap_or(0) > 16
                            && w.height().unwrap_or(0) > 16
                            && (w
                                .app_name()
                                .unwrap_or_default()
                                .to_ascii_lowercase()
                                .contains(&needle)
                                || w.title()
                                    .unwrap_or_default()
                                    .to_ascii_lowercase()
                                    .contains(&needle))
                    })
                    .max_by_key(|w| {
                        (w.width().unwrap_or(0) as u64) * (w.height().unwrap_or(0) as u64)
                    })?;
                let win_x = chosen_win.x().unwrap_or(0);
                let win_y = chosen_win.y().unwrap_or(0);
                let win_w = chosen_win.width().unwrap_or(1).max(1);
                let win_h = chosen_win.height().unwrap_or(1).max(1);
                let img = chosen_win.capture_image().ok()?;
                let sx = img.width() as f64 / win_w as f64;
                let sy = img.height() as f64 / win_h as f64;
                Some((win_x, win_y, sx, sy, img))
            })
    } else {
        None
    };

    let (origin_x, origin_y, px_scale_x, px_scale_y, final_img) =
        if let Some((wx, wy, sx, sy, img)) = window_capture {
            (wx, wy, sx, sy, img)
        } else {
            let monitors = xcap::Monitor::all().context("Failed to enumerate displays via xcap")?;
            if monitors.is_empty() {
                bail!("No active displays found");
            }

            let chosen = if let Some(r) = region {
                monitors
                    .iter()
                    .find(|m| {
                        let Ok(mx) = m.x() else { return false };
                        let Ok(my) = m.y() else { return false };
                        let Ok(mw) = m.width() else { return false };
                        let Ok(mh) = m.height() else { return false };
                        r.x >= mx && r.y >= my && r.x < mx + (mw as i32) && r.y < my + (mh as i32)
                    })
                    .or_else(|| monitors.iter().find(|m| m.is_primary().unwrap_or(false)))
                    .unwrap_or(&monitors[0])
            } else {
                monitors
                    .iter()
                    .find(|m| m.is_primary().unwrap_or(false))
                    .unwrap_or(&monitors[0])
            };

            let mon_x = chosen.x().unwrap_or(0);
            let mon_y = chosen.y().unwrap_or(0);
            let mon_w = chosen.width().unwrap_or(1).max(1);
            let mon_h = chosen.height().unwrap_or(1).max(1);

            let full = chosen
                .capture_image()
                .context("Failed to capture monitor image via xcap")?;

            let sx = full.width() as f64 / mon_w as f64;
            let sy = full.height() as f64 / mon_h as f64;

            if let Some(r) = region {
                let rel_x = ((r.x - mon_x).max(0) as f64 * sx).round() as u32;
                let rel_y = ((r.y - mon_y).max(0) as f64 * sy).round() as u32;
                let crop_w = ((r.width.max(1) as f64 * sx).round() as u32)
                    .min(full.width().saturating_sub(rel_x))
                    .max(1);
                let crop_h = ((r.height.max(1) as f64 * sy).round() as u32)
                    .min(full.height().saturating_sub(rel_y))
                    .max(1);
                (
                    r.x,
                    r.y,
                    sx,
                    sy,
                    image::imageops::crop_imm(&full, rel_x, rel_y, crop_w, crop_h).to_image(),
                )
            } else {
                (mon_x, mon_y, sx, sy, full)
            }
        };

    let (resized_w, resized_h) = {
        let orig_w = final_img.width();
        let orig_h = final_img.height();
        let longest = orig_w.max(orig_h);
        if options.max_edge == 0 || longest <= options.max_edge || orig_w == 0 || orig_h == 0 {
            (orig_w, orig_h)
        } else {
            let scale = options.max_edge as f64 / longest as f64;
            (
                ((orig_w as f64 * scale).round() as u32).max(1),
                ((orig_h as f64 * scale).round() as u32).max(1),
            )
        }
    };
    let resize_scale = if final_img.width() > 0 {
        resized_w as f64 / final_img.width() as f64
    } else {
        1.0
    };

    let marks: Vec<SomMark> = options
        .annotate_nodes
        .iter()
        .filter_map(|node| {
            if node.width <= 0 || node.height <= 0 {
                return None;
            }
            let x = ((node.x - origin_x) as f64 * px_scale_x * resize_scale).round() as i32;
            let y = ((node.y - origin_y) as f64 * px_scale_y * resize_scale).round() as i32;
            let w = (node.width as f64 * px_scale_x * resize_scale).round() as i32;
            let h = (node.height as f64 * px_scale_y * resize_scale).round() as i32;
            if x + w <= 0 || y + h <= 0 || x >= resized_w as i32 || y >= resized_h as i32 {
                return None;
            }
            Some(SomMark {
                label: node.id.clone(),
                x,
                y,
                width: w,
                height: h,
            })
        })
        .collect();

    let processed = process_rgba_image(
        final_img,
        &options.format,
        options.max_edge,
        DEFAULT_JPEG_QUALITY,
        (!marks.is_empty()).then_some(marks.as_slice()),
    )?;

    if let Some(path) = &save_path {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, &processed.bytes)
            .with_context(|| format!("Failed to write screenshot to {}", path.display()))?;
    }

    Ok(DesktopScreenshot {
        mime_type: processed.mime_type,
        data_base64: BASE64.encode(&processed.bytes),
        width: Some(processed.width),
        height: Some(processed.height),
        original_width: Some(processed.original_width),
        original_height: Some(processed.original_height),
        scale_factor: processed.scale_factor,
        byte_len: processed.bytes.len(),
        saved_path: save_path.map(|p| p.display().to_string()),
    })
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn list_windows_via_xcap() -> Result<Vec<WindowInfo>> {
    use anyhow::Context as _;

    let windows = xcap::Window::all().context("Failed to enumerate windows via xcap")?;
    let mut out = Vec::with_capacity(windows.len());
    for w in windows {
        if w.is_minimized().unwrap_or(false) {
            continue;
        }
        let app = w.app_name().unwrap_or_default();
        let title = w.title().unwrap_or_default();
        if app.trim().is_empty() && title.trim().is_empty() {
            continue;
        }
        out.push(WindowInfo {
            app,
            title,
            pid: w.pid().unwrap_or(0),
            x: w.x().unwrap_or(0),
            y: w.y().unwrap_or(0),
            width: w.width().unwrap_or(0) as i32,
            height: w.height().unwrap_or(0) as i32,
            is_focused: w.is_focused().unwrap_or(false),
        });
    }
    Ok(out)
}

pub fn parse_png_dimensions(bytes: &[u8]) -> (Option<u32>, Option<u32>) {
    const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if bytes.len() < 24 || bytes[..8] != PNG_SIG || &bytes[12..16] != b"IHDR" {
        return (None, None);
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (Some(width), Some(height))
}

fn is_layout_container_role(role: &str) -> bool {
    matches!(
        role,
        "AXGroup"
            | "AXSplitGroup"
            | "AXScrollArea"
            | "AXLayoutArea"
            | "AXUnknown"
            | "Pane"
            | "Group"
            | "Custom"
            | "Unknown"
    )
}

/// Prunes zero-size and unlabelled pure layout container nodes, re-numbering
/// surviving elements cleanly as `u1`, `u2`, ...
pub fn prune_ui_tree(nodes: Vec<UiNode>) -> Vec<UiNode> {
    let mut kept = Vec::with_capacity(nodes.len());
    for mut node in nodes {
        if node.width <= 0 || node.height <= 0 {
            continue;
        }
        let has_name = !node.name.trim().is_empty();
        let has_value = node.value.as_deref().is_some_and(|v| !v.trim().is_empty());
        if !has_name && !has_value && is_layout_container_role(node.role.trim()) {
            continue;
        }
        node.id = format!("u{}", kept.len() + 1);
        kept.push(node);
    }
    kept
}

/// Renders a token-efficient line-oriented summary of UI nodes for LLM consumption.
pub fn format_compact_ui_tree(nodes: &[UiNode]) -> String {
    if nodes.is_empty() {
        return "(no visible UI nodes)".into();
    }
    let mut lines = Vec::with_capacity(nodes.len());
    for node in nodes {
        let indent = "  ".repeat(node.depth.min(4));
        let mut line = format!("{indent}[{}] {}", node.id, node.role);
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
        line.push_str(&format!(
            " @({},{},{}x{})",
            node.x, node.y, node.width, node.height
        ));
        lines.push(line);
    }
    lines.join("\n")
}

pub struct DesktopTool {
    workspace_dir: PathBuf,
    backend: Arc<dyn DesktopBackend>,
    last_nodes: Mutex<HashMap<String, UiNode>>,
    last_app: Mutex<Option<String>>,
}

impl DesktopTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self::with_backend(workspace_dir, default_backend())
    }

    pub fn with_backend(
        workspace_dir: impl Into<PathBuf>,
        backend: Arc<dyn DesktopBackend>,
    ) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            backend,
            last_nodes: Mutex::new(HashMap::new()),
            last_app: Mutex::new(None),
        }
    }

    fn cache_nodes(&self, nodes: &[UiNode], app: Option<&str>) {
        let mut map = self.last_nodes.lock().unwrap_or_else(|e| e.into_inner());
        map.clear();
        for node in nodes {
            map.insert(node.id.clone(), node.clone());
        }
        if let Some(target_app) = app.map(str::trim).filter(|s| !s.is_empty()) {
            *self.last_app.lock().unwrap_or_else(|e| e.into_inner()) = Some(target_app.to_string());
        }
    }

    fn effective_target_app(&self, explicit: Option<&str>) -> Option<String> {
        explicit
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.last_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            })
    }

    fn resolve_point_or_node(
        &self,
        arguments: &Value,
        action_name: &str,
    ) -> Result<(f64, f64, Option<UiNode>)> {
        if let Some(node_id) = arguments.get("node_id").and_then(Value::as_str) {
            let cached = self
                .last_nodes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(node_id)
                .cloned()
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "UI node '{node_id}' not found. Run ui_tree or screenshot with annotate=true first."
                    )
                })?;
            let cx = cached.x as f64 + cached.width as f64 / 2.0;
            let cy = cached.y as f64 + cached.height as f64 / 2.0;
            Ok((cx, cy, Some(cached)))
        } else {
            let x = arguments
                .get("x")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("{action_name} requires 'node_id' or 'x'"))?;
            let y = arguments
                .get("y")
                .and_then(Value::as_f64)
                .ok_or_else(|| anyhow::anyhow!("{action_name} requires 'node_id' or 'y'"))?;
            Ok((x, y, None))
        }
    }

    async fn check_target_safety(
        &self,
        app: Option<&str>,
        point: Option<(f64, f64)>,
        allow_self: bool,
    ) -> Result<()> {
        if let Some(target_app) = app.map(str::trim).filter(|s| !s.is_empty()) {
            validate_target_process_safety(0, target_app, allow_self)?;
        }
        if let Ok(windows) = self.backend.list_windows().await {
            if let Some(target_app) = app.map(str::trim).filter(|s| !s.is_empty()) {
                let needle = target_app.to_ascii_lowercase();
                if let Some(win) = windows.iter().find(|w| {
                    w.app.to_ascii_lowercase().contains(&needle)
                        || w.title.to_ascii_lowercase().contains(&needle)
                }) {
                    validate_target_process_safety(win.pid, &win.app, allow_self)?;
                }
            } else if let Some((px, py)) = point {
                let ix = px.round() as i32;
                let iy = py.round() as i32;
                if let Some(win) = windows.iter().find(|w| {
                    ix >= w.x
                        && iy >= w.y
                        && ix < w.x.saturating_add(w.width.max(1))
                        && iy < w.y.saturating_add(w.height.max(1))
                }) {
                    validate_target_process_safety(win.pid, &win.app, allow_self)?;
                }
            } else if let Some(focused) = windows.iter().find(|w| w.is_focused) {
                validate_target_process_safety(focused.pid, &focused.app, allow_self)?;
            }
        }
        Ok(())
    }

    async fn maybe_attach_visual_receipt(
        &self,
        message: String,
        arguments: &Value,
        app: Option<&str>,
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
        tokio::time::sleep(Duration::from_millis(80)).await;
        let shot = match self
            .backend
            .screenshot(
                None,
                None,
                DesktopScreenshotOptions {
                    format: "jpeg".into(),
                    max_edge: DEFAULT_MAX_IMAGE_EDGE,
                    annotate_nodes: Vec::new(),
                    app: app.map(str::to_string),
                },
            )
            .await
        {
            Ok(s) => s,
            Err(_) => return Ok(ToolExecutionOutput::text(message)),
        };

        if let Some((px, py)) = crosshair_point {
            if let Ok(raw_bytes) = BASE64.decode(&shot.data_base64) {
                let mut local_x = px;
                let mut local_y = py;
                if let Some(target_app) = app.map(str::trim).filter(|s| !s.is_empty()) {
                    if let Ok(wins) = self.backend.list_windows().await {
                        let needle = target_app.to_ascii_lowercase();
                        if let Some(w) = wins.into_iter().find(|w| {
                            w.app.to_ascii_lowercase().contains(&needle)
                                || w.title.to_ascii_lowercase().contains(&needle)
                        }) {
                            local_x = (px - w.x as f64).max(0.0);
                            local_y = (py - w.y as f64).max(0.0);
                        }
                    }
                }
                let scaled_x = local_x * shot.scale_factor;
                let scaled_y = local_y * shot.scale_factor;
                if let Ok(marked) =
                    render_action_crosshair_receipt(&raw_bytes, scaled_x, scaled_y, badge, "jpeg")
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

#[async_trait]
impl Tool for DesktopTool {
    fn name(&self) -> &str {
        "desktop"
    }

    fn description(&self) -> &str {
        "Automate native desktop windows and applications on macOS and Windows (including non-intrusive macOS background computer use with background=true). \
         Supports actions: permissions, list_windows, focus_app, launch_app, ui_tree (returns [u1] IDs), \
         screenshot (full screen, region, or background single-window capture via app=... with optional Set-of-Mark annotate=true), \
         click, hover, scroll, drag, type_text, hotkey, and wait_for (polls UI tree until matching text/role appears). \
         Pass verify_screenshot=true on click/scroll/drag/type_text to receive an immediate post-action visual receipt with crosshair."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "permissions",
                        "list_windows",
                        "focus_app",
                        "launch_app",
                        "ui_tree",
                        "screenshot",
                        "click",
                        "hover",
                        "scroll",
                        "drag",
                        "type_text",
                        "hotkey",
                        "wait_for"
                    ],
                    "description": "Desktop automation action to run"
                },
                "app": {
                    "type": "string",
                    "description": "Application/window name or executable path for focus_app, launch_app, ui_tree, wait_for, window-only background screenshot, or background click/hover/scroll/type_text/hotkey"
                },
                "background": {
                    "type": "boolean",
                    "description": "When true on macOS, actuate the target app in the background via Accessibility actions / PID-targeted events without moving the physical mouse cursor or stealing foreground window focus (default false)",
                    "default": false
                },
                "allow_self": {
                    "type": "boolean",
                    "description": "Allow targeting Codex Native's own window (default false to prevent accidental self-recursion)",
                    "default": false
                },
                "verify_screenshot": {
                    "type": "boolean",
                    "description": "Capture an automatic post-action screenshot receipt with crosshair marker (default false)",
                    "default": false
                },
                "args": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional arguments for launch_app"
                },
                "max_depth": {
                    "type": "integer",
                    "description": "UI tree traversal depth (default 4, max 10)",
                    "default": 4
                },
                "max_nodes": {
                    "type": "integer",
                    "description": "Maximum UI tree nodes to return (default 120, max 300)",
                    "default": 120
                },
                "format": {
                    "type": "string",
                    "enum": ["compact", "json", "jpeg", "png"],
                    "description": "For ui_tree: 'compact' (default) or 'json'. For screenshot: 'jpeg' (default) or 'png'."
                },
                "max_edge": {
                    "type": "integer",
                    "description": "Maximum longest pixel edge for screenshot downscaling (default 1280; 0 disables resize)",
                    "default": 1280
                },
                "annotate": {
                    "type": "boolean",
                    "description": "Draw Set-of-Mark [u1] bounding boxes onto screenshot (default false)",
                    "default": false
                },
                "region": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer" },
                        "y": { "type": "integer" },
                        "width": { "type": "integer" },
                        "height": { "type": "integer" }
                    },
                    "required": ["x", "y", "width", "height"],
                    "description": "Optional screen region for screenshot"
                },
                "save_path": {
                    "type": "string",
                    "description": "Optional workspace-relative path to save screenshot bytes"
                },
                "node_id": {
                    "type": "string",
                    "description": "Cached UI node ID from ui_tree/annotated screenshot (e.g. 'u1') for click/hover/scroll/drag or background type_text"
                },
                "x": {
                    "type": "number",
                    "description": "Screen X coordinate for click/hover/scroll/drag start (when node_id is not used)"
                },
                "y": {
                    "type": "number",
                    "description": "Screen Y coordinate for click/hover/scroll/drag start (when node_id is not used)"
                },
                "to_node_id": {
                    "type": "string",
                    "description": "Destination UI node ID for drag"
                },
                "to_x": {
                    "type": "number",
                    "description": "Destination screen X coordinate for drag"
                },
                "to_y": {
                    "type": "number",
                    "description": "Destination screen Y coordinate for drag"
                },
                "delta_x": {
                    "type": "number",
                    "description": "Horizontal scroll delta in pixels for scroll (default 0)",
                    "default": 0
                },
                "delta_y": {
                    "type": "number",
                    "description": "Vertical scroll delta in pixels for scroll (positive scrolls down, negative scrolls up; default 320)",
                    "default": 320
                },
                "button": {
                    "type": "string",
                    "enum": ["left", "right", "middle"],
                    "description": "Mouse button for click or drag (default left)"
                },
                "double_click": {
                    "type": "boolean",
                    "description": "Perform double-click (default false)",
                    "default": false
                },
                "text": {
                    "type": "string",
                    "description": "Unicode text to type for type_text, or substring to wait for in wait_for"
                },
                "role": {
                    "type": "string",
                    "description": "Optional UI element role filter for wait_for (e.g. 'AXButton', 'Button')"
                },
                "timeout_ms": {
                    "type": "integer",
                    "description": "Maximum wait duration in milliseconds for wait_for (default 5000, max 15000)",
                    "default": 5000
                },
                "keys": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Key combination for hotkey, e.g. [\"Cmd\", \"C\"] or [\"Ctrl\", \"V\"]"
                },
                "hotkey": {
                    "type": "string",
                    "description": "Alternative '+'-separated hotkey string, e.g. \"Ctrl+Shift+S\""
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
        let allow_self = arguments
            .get("allow_self")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        match action {
            "permissions" => Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                &self.backend.permissions_report(),
            )?)),
            "list_windows" => {
                let windows = self.backend.list_windows().await?;
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &windows,
                )?))
            }
            "focus_app" => {
                let app = arguments
                    .get("app")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("focus_app requires 'app'"))?;
                self.check_target_safety(Some(app), None, allow_self)
                    .await?;
                *self.last_app.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(app.trim().to_string());
                Ok(ToolExecutionOutput::text(
                    self.backend.focus_app(app).await?,
                ))
            }
            "launch_app" => {
                let app = arguments
                    .get("app")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("launch_app requires 'app'"))?;
                validate_target_process_safety(0, app, allow_self)?;
                let args: Vec<String> = arguments
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                *self.last_app.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(app.trim().to_string());
                Ok(ToolExecutionOutput::text(
                    self.backend.launch_app(app, &args).await?,
                ))
            }
            "ui_tree" => {
                let app = arguments.get("app").and_then(Value::as_str);
                let max_depth = arguments
                    .get("max_depth")
                    .and_then(Value::as_u64)
                    .unwrap_or(4) as usize;
                let max_nodes = arguments
                    .get("max_nodes")
                    .and_then(Value::as_u64)
                    .unwrap_or(120) as usize;
                let format = arguments
                    .get("format")
                    .and_then(Value::as_str)
                    .unwrap_or("compact");
                let raw_nodes = self.backend.ui_tree(app, max_depth, max_nodes).await?;
                let nodes = prune_ui_tree(raw_nodes);
                self.cache_nodes(&nodes, app);
                let text = if format.eq_ignore_ascii_case("json") {
                    serde_json::to_string_pretty(&nodes)?
                } else {
                    format_compact_ui_tree(&nodes)
                };
                Ok(ToolExecutionOutput::text(text))
            }
            "wait_for" => {
                let app = self.effective_target_app(arguments.get("app").and_then(Value::as_str));
                let text_needle = arguments
                    .get("text")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
                let role_needle = arguments
                    .get("role")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
                if text_needle.is_none() && role_needle.is_none() {
                    bail!("wait_for requires 'text' and/or 'role' to match in the UI tree");
                }
                let timeout_ms = arguments
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(5_000)
                    .clamp(100, 15_000);
                let deadline = Instant::now() + Duration::from_millis(timeout_ms);
                loop {
                    if let Ok(raw) = self.backend.ui_tree(app.as_deref(), 5, 160).await {
                        let nodes = prune_ui_tree(raw);
                        if let Some(hit) = nodes.iter().find(|n| {
                            let role_ok = role_needle
                                .as_ref()
                                .is_none_or(|r| n.role.to_lowercase().contains(r));
                            let text_ok = text_needle.as_ref().is_none_or(|t| {
                                n.name.to_lowercase().contains(t)
                                    || n.value
                                        .as_deref()
                                        .is_some_and(|v| v.to_lowercase().contains(t))
                            });
                            role_ok && text_ok
                        }) {
                            let matched = hit.clone();
                            self.cache_nodes(&nodes, app.as_deref());
                            return Ok(ToolExecutionOutput::text(format!(
                                "Matched [{}] {} \"{}\" @({},{},{}x{})",
                                matched.id,
                                matched.role,
                                matched.name,
                                matched.x,
                                matched.y,
                                matched.width,
                                matched.height
                            )));
                        }
                    }
                    if Instant::now() >= deadline {
                        bail!(
                            "Timed out after {}ms waiting for UI element (text={:?}, role={:?}, app={:?})",
                            timeout_ms,
                            text_needle,
                            role_needle,
                            app
                        );
                    }
                    tokio::time::sleep(Duration::from_millis(180)).await;
                }
            }
            "screenshot" => {
                let region = match arguments.get("region") {
                    Some(val) if !val.is_null() => {
                        let parsed: ScreenshotRegion = serde_json::from_value(val.clone())?;
                        if parsed.width <= 0 || parsed.height <= 0 {
                            bail!("screenshot region width and height must be positive");
                        }
                        Some(parsed)
                    }
                    _ => None,
                };
                let save_path = match arguments.get("save_path").and_then(Value::as_str) {
                    Some(raw) => Some(WorkspacePath::new(&self.workspace_dir).for_write(raw)?),
                    None => None,
                };
                let format = arguments
                    .get("format")
                    .and_then(Value::as_str)
                    .unwrap_or("jpeg")
                    .to_string();
                let max_edge = arguments
                    .get("max_edge")
                    .and_then(Value::as_u64)
                    .map(|v| v as u32)
                    .unwrap_or(DEFAULT_MAX_IMAGE_EDGE);
                let annotate = arguments
                    .get("annotate")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let app = arguments
                    .get("app")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                let annotate_nodes = if annotate {
                    let cached: Vec<UiNode> = self
                        .last_nodes
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .values()
                        .cloned()
                        .collect();
                    if cached.is_empty() || app.is_some() {
                        if let Ok(raw) = self.backend.ui_tree(app, 4, 80).await {
                            let pruned = prune_ui_tree(raw);
                            self.cache_nodes(&pruned, app);
                            pruned
                        } else {
                            Vec::new()
                        }
                    } else {
                        let mut sorted = cached;
                        sorted.sort_by_key(|n| {
                            n.id.trim_start_matches('u')
                                .parse::<usize>()
                                .unwrap_or(usize::MAX)
                        });
                        sorted
                    }
                } else {
                    if let Some(target_app) = app {
                        *self.last_app.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(target_app.to_string());
                    }
                    Vec::new()
                };

                let shot = self
                    .backend
                    .screenshot(
                        region,
                        save_path,
                        DesktopScreenshotOptions {
                            format,
                            max_edge,
                            annotate_nodes: annotate_nodes.clone(),
                            app: app.map(str::to_string),
                        },
                    )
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
                    "annotated_nodes": annotate_nodes.len(),
                    "target_app": app,
                }))?;
                let output_text = if annotate && !annotate_nodes.is_empty() {
                    format!(
                        "{meta}\n\nSet-of-Mark UI Nodes:\n{}",
                        format_compact_ui_tree(&annotate_nodes)
                    )
                } else {
                    meta
                };
                Ok(ToolExecutionOutput::with_images(
                    output_text,
                    vec![ImageAttachment {
                        mime_type: shot.mime_type,
                        data_base64: shot.data_base64,
                        width: shot.width,
                        height: shot.height,
                    }],
                ))
            }
            "click" => {
                let background = arguments
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let app = if background {
                    self.effective_target_app(arguments.get("app").and_then(Value::as_str))
                } else {
                    arguments
                        .get("app")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                };
                let (x, y, target_node) = self.resolve_point_or_node(&arguments, "click")?;
                self.check_target_safety(app.as_deref(), Some((x, y)), allow_self)
                    .await?;
                let button = match arguments
                    .get("button")
                    .and_then(Value::as_str)
                    .unwrap_or("left")
                {
                    "right" => MouseButton::Right,
                    "middle" => MouseButton::Middle,
                    _ => MouseButton::Left,
                };
                let double_click = arguments
                    .get("double_click")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let msg = self
                    .backend
                    .click(ClickRequest {
                        x,
                        y,
                        button,
                        double_click,
                        background,
                        app: app.clone(),
                        target_node,
                    })
                    .await?;
                self.maybe_attach_visual_receipt(
                    msg,
                    &arguments,
                    app.as_deref(),
                    Some((x, y)),
                    "#1",
                )
                .await
            }
            "hover" => {
                let background = arguments
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let app = if background {
                    self.effective_target_app(arguments.get("app").and_then(Value::as_str))
                } else {
                    arguments
                        .get("app")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                };
                let (x, y, _) = self.resolve_point_or_node(&arguments, "hover")?;
                self.check_target_safety(app.as_deref(), Some((x, y)), allow_self)
                    .await?;
                let msg = self
                    .backend
                    .hover(HoverRequest {
                        x,
                        y,
                        background,
                        app: app.clone(),
                    })
                    .await?;
                self.maybe_attach_visual_receipt(msg, &arguments, app.as_deref(), Some((x, y)), "H")
                    .await
            }
            "scroll" => {
                let background = arguments
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let app = if background {
                    self.effective_target_app(arguments.get("app").and_then(Value::as_str))
                } else {
                    arguments
                        .get("app")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                };
                let (x, y, _) = if arguments.get("node_id").is_some()
                    || (arguments.get("x").is_some() && arguments.get("y").is_some())
                {
                    self.resolve_point_or_node(&arguments, "scroll")?
                } else {
                    (640.0, 400.0, None)
                };
                self.check_target_safety(app.as_deref(), Some((x, y)), allow_self)
                    .await?;
                let delta_x = arguments
                    .get("delta_x")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let delta_y = arguments
                    .get("delta_y")
                    .and_then(Value::as_f64)
                    .unwrap_or(320.0);
                let msg = self
                    .backend
                    .scroll(ScrollRequest {
                        x,
                        y,
                        delta_x,
                        delta_y,
                        background,
                        app: app.clone(),
                    })
                    .await?;
                self.maybe_attach_visual_receipt(msg, &arguments, app.as_deref(), Some((x, y)), "S")
                    .await
            }
            "drag" => {
                let app = arguments
                    .get("app")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let (from_x, from_y, _) = self.resolve_point_or_node(&arguments, "drag")?;
                let (to_x, to_y) = if let Some(to_nid) =
                    arguments.get("to_node_id").and_then(Value::as_str)
                {
                    let cached = self
                        .last_nodes
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(to_nid)
                        .cloned()
                        .ok_or_else(|| {
                            anyhow::anyhow!("Destination UI node '{to_nid}' not found")
                        })?;
                    (
                        cached.x as f64 + cached.width as f64 / 2.0,
                        cached.y as f64 + cached.height as f64 / 2.0,
                    )
                } else {
                    let tx = arguments
                        .get("to_x")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| anyhow::anyhow!("drag requires 'to_node_id' or 'to_x'"))?;
                    let ty = arguments
                        .get("to_y")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| anyhow::anyhow!("drag requires 'to_node_id' or 'to_y'"))?;
                    (tx, ty)
                };
                self.check_target_safety(app.as_deref(), Some((from_x, from_y)), allow_self)
                    .await?;
                self.check_target_safety(app.as_deref(), Some((to_x, to_y)), allow_self)
                    .await?;
                let button = match arguments
                    .get("button")
                    .and_then(Value::as_str)
                    .unwrap_or("left")
                {
                    "right" => MouseButton::Right,
                    "middle" => MouseButton::Middle,
                    _ => MouseButton::Left,
                };
                let msg = self
                    .backend
                    .drag(DragRequest {
                        from_x,
                        from_y,
                        to_x,
                        to_y,
                        button,
                    })
                    .await?;
                self.maybe_attach_visual_receipt(
                    msg,
                    &arguments,
                    app.as_deref(),
                    Some((to_x, to_y)),
                    "D",
                )
                .await
            }
            "type_text" => {
                let text = arguments
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("type_text requires 'text'"))?;
                let background = arguments
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let app = if background {
                    self.effective_target_app(arguments.get("app").and_then(Value::as_str))
                } else {
                    arguments
                        .get("app")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                };
                let target_node =
                    arguments
                        .get("node_id")
                        .and_then(Value::as_str)
                        .and_then(|nid| {
                            self.last_nodes
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .get(nid)
                                .cloned()
                        });
                let pt = target_node.as_ref().map(|n| {
                    (
                        n.x as f64 + n.width as f64 / 2.0,
                        n.y as f64 + n.height as f64 / 2.0,
                    )
                });
                self.check_target_safety(app.as_deref(), pt, allow_self)
                    .await?;
                let msg = self
                    .backend
                    .type_text_with_options(text, app.as_deref(), target_node.as_ref(), background)
                    .await?;
                self.maybe_attach_visual_receipt(msg, &arguments, app.as_deref(), pt, "T")
                    .await
            }
            "hotkey" => {
                let keys = parse_hotkey_tokens(&arguments)?;
                let background = arguments
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let app = if background {
                    self.effective_target_app(arguments.get("app").and_then(Value::as_str))
                } else {
                    arguments
                        .get("app")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                };
                self.check_target_safety(app.as_deref(), None, allow_self)
                    .await?;
                Ok(ToolExecutionOutput::text(
                    self.backend
                        .hotkey_with_options(&keys, app.as_deref(), background)
                        .await?,
                ))
            }
            other => bail!("Unsupported desktop action '{other}'"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct MockDesktopBackend;

    #[async_trait]
    impl DesktopBackend for MockDesktopBackend {
        fn permissions_report(&self) -> DesktopPermissionsReport {
            DesktopPermissionsReport {
                platform: "mock".into(),
                abort_hotkey: abort_hotkey_label().into(),
                items: vec![],
            }
        }

        fn request_permission(&self, _permission_id: &str) -> Result<DesktopPermissionsReport> {
            Ok(self.permissions_report())
        }

        fn open_permission_settings(&self, _permission_id: &str) -> Result<()> {
            Ok(())
        }

        async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
            Ok(vec![
                WindowInfo {
                    app: "Notes".into(),
                    title: "Scratch".into(),
                    pid: 42,
                    x: 10,
                    y: 20,
                    width: 800,
                    height: 600,
                    is_focused: true,
                },
                WindowInfo {
                    app: "iTerm2".into(),
                    title: "zsh".into(),
                    pid: 43,
                    x: 820,
                    y: 20,
                    width: 600,
                    height: 500,
                    is_focused: false,
                },
            ])
        }

        async fn focus_app(&self, app: &str) -> Result<String> {
            Ok(format!("focused {app}"))
        }

        async fn launch_app(&self, app: &str, args: &[String]) -> Result<String> {
            Ok(format!("launched {app} {:?}", args))
        }

        async fn ui_tree(
            &self,
            _app: Option<&str>,
            _max_depth: usize,
            _max_nodes: usize,
        ) -> Result<Vec<UiNode>> {
            Ok(vec![UiNode {
                id: "u1".into(),
                role: "AXButton".into(),
                name: "Save".into(),
                value: None,
                x: 50,
                y: 60,
                width: 80,
                height: 24,
                depth: 1,
            }])
        }

        async fn screenshot(
            &self,
            _region: Option<ScreenshotRegion>,
            save_path: Option<PathBuf>,
            options: DesktopScreenshotOptions,
        ) -> Result<DesktopScreenshot> {
            let img = image::RgbaImage::from_pixel(120, 80, image::Rgba([230, 235, 240, 255]));
            let (mime, raw) =
                crate::tools::image_utils::encode_rgba_image(&img, &options.format, 80).unwrap();
            Ok(DesktopScreenshot {
                mime_type: mime,
                data_base64: BASE64.encode(&raw),
                width: Some(120),
                height: Some(80),
                original_width: Some(120),
                original_height: Some(80),
                scale_factor: 1.0,
                byte_len: raw.len(),
                saved_path: save_path.map(|p| p.display().to_string()),
            })
        }

        async fn click(&self, req: ClickRequest) -> Result<String> {
            if req.background {
                let node_name = req
                    .target_node
                    .as_ref()
                    .map(|n| n.name.as_str())
                    .unwrap_or("");
                Ok(format!(
                    "bg-click {:?} {},{} app={:?} node={node_name}",
                    req.button, req.x, req.y, req.app
                ))
            } else {
                Ok(format!("click {:?} {},{}", req.button, req.x, req.y))
            }
        }

        async fn hover(&self, req: HoverRequest) -> Result<String> {
            Ok(format!("hover {},{} bg={}", req.x, req.y, req.background))
        }

        async fn scroll(&self, req: ScrollRequest) -> Result<String> {
            Ok(format!(
                "scroll {},{} dx={} dy={} bg={}",
                req.x, req.y, req.delta_x, req.delta_y, req.background
            ))
        }

        async fn drag(&self, req: DragRequest) -> Result<String> {
            Ok(format!(
                "drag {},{} -> {},{}",
                req.from_x, req.from_y, req.to_x, req.to_y
            ))
        }

        async fn type_text(&self, text: &str) -> Result<String> {
            Ok(format!("typed {text}"))
        }

        async fn type_text_with_options(
            &self,
            text: &str,
            app: Option<&str>,
            target_node: Option<&UiNode>,
            background: bool,
        ) -> Result<String> {
            if background {
                Ok(format!(
                    "bg-typed {text} app={app:?} node={:?}",
                    target_node.map(|n| n.id.as_str())
                ))
            } else {
                self.type_text(text).await
            }
        }

        async fn hotkey(&self, keys: &[String]) -> Result<String> {
            Ok(format!("hotkey {}", keys.join("+")))
        }

        async fn hotkey_with_options(
            &self,
            keys: &[String],
            app: Option<&str>,
            background: bool,
        ) -> Result<String> {
            if background {
                Ok(format!("bg-hotkey {} app={app:?}", keys.join("+")))
            } else {
                self.hotkey(keys).await
            }
        }
    }

    #[test]
    fn absolute_mouse_coord_handles_negative_multi_monitor_origins() {
        assert_eq!(
            normalize_absolute_mouse_coord(-1920, -1920, 3840).unwrap(),
            0
        );
        assert_eq!(
            normalize_absolute_mouse_coord(1919, -1920, 3840).unwrap(),
            65535
        );
        let mid = normalize_absolute_mouse_coord(0, -1920, 3840).unwrap();
        assert!((32760..=32780).contains(&mid));
        assert!(normalize_absolute_mouse_coord(0, 0, 1).is_err());
    }

    #[test]
    fn safety_guard_blocks_self_and_os_auth_prompts_while_allowing_terminals() {
        assert!(validate_target_process_safety(0, "Terminal", false).is_ok());
        assert!(validate_target_process_safety(0, "iTerm2", false).is_ok());
        assert!(validate_target_process_safety(0, "pwsh.exe", false).is_ok());
        assert!(validate_target_process_safety(0, "WindowsTerminal", false).is_ok());

        assert!(validate_target_process_safety(0, "SecurityAgent", false).is_err());
        assert!(validate_target_process_safety(0, "SecurityAgent", true).is_err());
        assert!(validate_target_process_safety(0, "consent.exe", true).is_err());

        assert!(validate_target_process_safety(std::process::id(), "Notes", false).is_err());
        assert!(validate_target_process_safety(0, "codex-native", false).is_err());
        assert!(validate_target_process_safety(0, "codex-native", true).is_ok());
    }

    #[test]
    fn hotkey_tokens_and_png_dimensions_parse_cleanly() {
        assert_eq!(
            parse_hotkey_tokens(&json!({"keys": ["Cmd", "Shift", "4"]})).unwrap(),
            vec!["Cmd", "Shift", "4"]
        );
        assert_eq!(
            parse_hotkey_tokens(&json!({"hotkey": "Ctrl+Alt+Esc"})).unwrap(),
            vec!["Ctrl", "Alt", "Esc"]
        );
        assert!(parse_hotkey_tokens(&json!({})).is_err());

        let png = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 5, 0, 0, 0,
            2, 208,
        ];
        assert_eq!(parse_png_dimensions(&png), (Some(1280), Some(720)));
        assert_eq!(parse_png_dimensions(b"not-png"), (None, None));
    }

    #[test]
    fn live_check_permissions_returns_structured_items() {
        let report = check_permissions();
        assert!(!report.platform.is_empty());
        assert!(!report.abort_hotkey.is_empty());
        assert!(!report.items.is_empty());
    }

    #[tokio::test]
    async fn desktop_tool_dispatches_all_actions_and_visual_receipts_with_mock_backend() {
        let dir = tempfile::tempdir().unwrap();
        let tool = DesktopTool::with_backend(dir.path(), Arc::new(MockDesktopBackend));

        let perms = tool
            .execute_rich(json!({"action": "permissions"}))
            .await
            .unwrap();
        assert!(perms.text.contains("mock"));

        let wins = tool
            .execute_rich(json!({"action": "list_windows"}))
            .await
            .unwrap();
        assert!(wins.text.contains("Scratch"));

        let focused = tool
            .execute_rich(json!({"action": "focus_app", "app": "iTerm2"}))
            .await
            .unwrap();
        assert!(focused.text.contains("iTerm2"));

        // Self-loop guard blocks accidental click on codex-native unless allow_self=true
        assert!(tool
            .execute_rich(json!({"action": "focus_app", "app": "codex-native"}))
            .await
            .is_err());
        assert!(tool
            .execute_rich(json!({"action": "focus_app", "app": "codex-native", "allow_self": true}))
            .await
            .is_ok());

        let waited = tool
            .execute_rich(
                json!({"action": "wait_for", "app": "Notes", "text": "save", "timeout_ms": 500}),
            )
            .await
            .unwrap();
        assert!(waited.text.contains("Matched [u1] AXButton \"Save\""));

        let shot = tool
            .execute_rich(
                json!({"action": "screenshot", "save_path": "shots/screen.jpg", "annotate": true}),
            )
            .await
            .unwrap();
        assert_eq!(shot.images.len(), 1);
        assert_eq!(shot.images[0].mime_type, "image/jpeg");
        assert!(shot.text.contains("Set-of-Mark UI Nodes"));

        let clicked_with_receipt = tool
            .execute_rich(json!({"action": "click", "node_id": "u1", "verify_screenshot": true}))
            .await
            .unwrap();
        assert!(clicked_with_receipt.text.contains("90,72"));
        assert!(clicked_with_receipt
            .text
            .contains("Visual receipt attached"));
        assert_eq!(clicked_with_receipt.images.len(), 1);

        let hovered = tool
            .execute_rich(json!({"action": "hover", "node_id": "u1", "background": true}))
            .await
            .unwrap();
        assert!(hovered.text.contains("hover 90,72 bg=true"));

        let scrolled = tool
            .execute_rich(
                json!({"action": "scroll", "node_id": "u1", "delta_y": 240, "background": true}),
            )
            .await
            .unwrap();
        assert!(scrolled.text.contains("scroll 90,72 dx=0 dy=240 bg=true"));

        let dragged = tool
            .execute_rich(json!({"action": "drag", "node_id": "u1", "to_x": 300, "to_y": 400}))
            .await
            .unwrap();
        assert!(dragged.text.contains("drag 90,72 -> 300,400"));

        let bg_type = tool
            .execute_rich(
                json!({"action": "type_text", "node_id": "u1", "text": "hello", "background": true}),
            )
            .await
            .unwrap();
        assert!(bg_type.text.contains("bg-typed hello"));

        let bg_hk = tool
            .execute_rich(json!({"action": "hotkey", "hotkey": "Cmd+S", "background": true}))
            .await
            .unwrap();
        assert!(bg_hk.text.contains("bg-hotkey Cmd+S app=Some(\"Notes\")"));
    }

    #[test]
    fn prune_ui_tree_drops_zero_size_and_unnamed_containers_and_renumbers() {
        let pruned = prune_ui_tree(vec![
            UiNode {
                id: "u1".into(),
                role: "AXGroup".into(),
                name: "".into(),
                value: None,
                x: 0,
                y: 0,
                width: 400,
                height: 300,
                depth: 0,
            },
            UiNode {
                id: "u2".into(),
                role: "AXButton".into(),
                name: "Hidden".into(),
                value: None,
                x: 10,
                y: 10,
                width: 0,
                height: 20,
                depth: 1,
            },
            UiNode {
                id: "u3".into(),
                role: "AXButton".into(),
                name: "OK".into(),
                value: None,
                x: 100,
                y: 120,
                width: 80,
                height: 30,
                depth: 1,
            },
        ]);
        assert_eq!(pruned.len(), 1);
        assert_eq!(pruned[0].id, "u1");
        assert_eq!(pruned[0].name, "OK");
        let compact = format_compact_ui_tree(&pruned);
        assert!(compact.contains("[u1] AXButton \"OK\" @(100,120,80x30)"));
    }
}
