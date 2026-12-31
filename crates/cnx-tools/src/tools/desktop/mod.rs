#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod fallback;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use crate::tools::image_utils::DEFAULT_MAX_IMAGE_EDGE;
use crate::tools::{Tool, ToolExecutionOutput, WorkspacePath};
use anyhow::{bail, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use cnx_protocol::types::ImageAttachment;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_token: Option<String>,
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenshotTransform {
    pub origin_x: i32,
    pub origin_y: i32,
    pub logical_width: u32,
    pub logical_height: u32,
    pub image_width: u32,
    pub image_height: u32,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_y: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_height: Option<u32>,
    pub byte_len: usize,
    pub saved_path: Option<String>,
}

impl DesktopScreenshot {
    pub fn transform(&self) -> Option<ScreenshotTransform> {
        let image_width = self.width?.max(1);
        let image_height = self.height?.max(1);
        let logical_width = self
            .logical_width
            .or(self.original_width)
            .unwrap_or(image_width)
            .max(1);
        let logical_height = self
            .logical_height
            .or(self.original_height)
            .unwrap_or(image_height)
            .max(1);
        Some(ScreenshotTransform {
            origin_x: self.origin_x.unwrap_or(0),
            origin_y: self.origin_y.unwrap_or(0),
            logical_width,
            logical_height,
            image_width,
            image_height,
        })
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActuatorEffectStatus {
    Confirmed,
    Partial,
    Unverifiable,
    SuspectedNoop,
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActuatorReceipt {
    pub status: ActuatorEffectStatus,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readback_value: Option<String>,
    pub detail: String,
}

pub(crate) fn cua_driver_permission_item() -> PermissionItem {
    match cnx_protocol::cua_env::probe_host_cua_driver_status() {
        cnx_protocol::cua_env::HostCuaDriverStatus::Installed {
            binary_path,
            version,
        } => PermissionItem {
            id: "cua_driver".into(),
            name_zh: "Cua Driver 原生后台驱动 (Cua 2.0)".into(),
            name_en: "Cua Driver Background Engine (Cua 2.0)".into(),
            state: PermissionState::Granted,
            detail_zh: format!(
                "已检测到宿主 Cua Driver（{}，路径：{}），可同时使用内置纯 Rust 引擎与 cua-driver MCP 服务。",
                version,
                binary_path.display()
            ),
            detail_en: format!(
                "Detected host Cua Driver ({} at {}); both built-in Rust desktop engine and cua-driver MCP are ready.",
                version,
                binary_path.display()
            ),
            can_request: true,
            can_open_settings: false,
        },
        cnx_protocol::cua_env::HostCuaDriverStatus::NotInstalled => {
            let install_cmd = cnx_protocol::cua_env::cua_driver_install_command_for_current_os();
            PermissionItem {
                id: "cua_driver".into(),
                name_zh: "Cua Driver 原生后台驱动 (可选 MCP)".into(),
                name_en: "Cua Driver Background Engine (Optional MCP)".into(),
                state: PermissionState::Info,
                detail_zh: format!(
                    "内置纯 Rust 后台操控引擎已就绪；如需挂载外部 cua-driver MCP，可执行：`{install_cmd}`"
                ),
                detail_en: format!(
                    "Built-in pure-Rust background desktop engine is active; optional host cua-driver MCP can be installed via `{install_cmd}`"
                ),
                can_request: false,
                can_open_settings: false,
            }
        }
    }
}

pub(crate) fn request_cua_driver_permission() -> Result<()> {
    cnx_protocol::cua_env::spawn_cua_driver_permissions_grant().map_err(anyhow::Error::msg)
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
    if matches!(
        norm.as_str(),
        "codex-native" | "codex native" | "cnx-desktop"
    ) {
        return true;
    }
    let identity = cnx_protocol::AppIdentity::from_environment();
    norm == identity.brand_name.trim().to_ascii_lowercase() || norm == identity.slug()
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
    async fn set_value(
        &self,
        text: &str,
        app: Option<&str>,
        target_node: Option<&UiNode>,
        background: bool,
    ) -> Result<ActuatorReceipt> {
        let detail = self
            .type_text_with_options(text, app, target_node, background)
            .await?;
        Ok(ActuatorReceipt {
            status: ActuatorEffectStatus::Unverifiable,
            action: "set_value".into(),
            app: app.map(str::to_string),
            element_token: target_node.and_then(|n| n.element_token.clone()),
            readback_value: None,
            detail,
        })
    }
    async fn invoke_menu(&self, path: &[String], app: Option<&str>) -> Result<ActuatorReceipt> {
        bail!(
            "invoke_menu ({}) is not supported by this desktop backend (app={app:?})",
            path.join(" -> ")
        )
    }
}

pub(crate) fn default_backend() -> Arc<dyn DesktopBackend> {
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

/// Projects VLM or user coordinates onto OS logical screen coordinates.
///
/// Supported `coord_space` values:
/// - `"screen"` (default): raw OS logical screen coordinates `(x, y)`.
/// - `"screenshot"` / `"image"`: pixel coordinates on the last downscaled screenshot
///   (e.g. Qwen2.5-VL / Claude Computer Use), auto-compensating Retina HiDPI,
///   `max_edge` downscaling, window-only capture offsets, and negative multi-monitor origins.
/// - `"ui_tars"` / `"normalized_1000"`: ByteDance UI-TARS (1.5 / 2) & Seed-VL `0..1000` space.
/// - `"normalized"`: `0.0..1.0` unit coordinates relative to the last captured screenshot.
pub fn project_point_to_screen(
    x: f64,
    y: f64,
    coord_space: &str,
    transform: Option<ScreenshotTransform>,
) -> Result<(f64, f64)> {
    let mode = coord_space.trim().to_ascii_lowercase();
    match mode.as_str() {
        "" | "screen" | "os" | "logical" => Ok((x, y)),
        "screenshot" | "image" | "pixel" => {
            let tf = transform.ok_or_else(|| {
                anyhow::anyhow!(
                    "coord_space='{coord_space}' requires taking a desktop screenshot first"
                )
            })?;
            let sx = tf.origin_x as f64
                + (x / tf.image_width.max(1) as f64) * tf.logical_width as f64;
            let sy = tf.origin_y as f64
                + (y / tf.image_height.max(1) as f64) * tf.logical_height as f64;
            Ok((sx, sy))
        }
        "ui_tars" | "normalized_1000" | "1000" => {
            let tf = transform.ok_or_else(|| {
                anyhow::anyhow!(
                    "coord_space='{coord_space}' requires taking a desktop screenshot first"
                )
            })?;
            let sx = tf.origin_x as f64 + (x / 1000.0) * tf.logical_width as f64;
            let sy = tf.origin_y as f64 + (y / 1000.0) * tf.logical_height as f64;
            Ok((sx, sy))
        }
        "normalized" | "0_1" | "unit" => {
            let tf = transform.ok_or_else(|| {
                anyhow::anyhow!(
                    "coord_space='{coord_space}' requires taking a desktop screenshot first"
                )
            })?;
            let sx = tf.origin_x as f64 + x * tf.logical_width as f64;
            let sy = tf.origin_y as f64 + y * tf.logical_height as f64;
            Ok((sx, sy))
        }
        other => bail!(
            "Unsupported coord_space '{other}' (expected 'screen', 'screenshot', 'ui_tars', or 'normalized')"
        ),
    }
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

#[cfg(any(target_os = "macos", target_os = "windows"))]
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

    let marks: Vec<crate::tools::image_utils::SomMark> = options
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
            Some(crate::tools::image_utils::SomMark {
                label: node.id.clone(),
                x,
                y,
                width: w,
                height: h,
            })
        })
        .collect();

    let logical_w = ((final_img.width() as f64) / px_scale_x.max(0.01))
        .round()
        .max(1.0) as u32;
    let logical_h = ((final_img.height() as f64) / px_scale_y.max(0.01))
        .round()
        .max(1.0) as u32;

    let processed = crate::tools::image_utils::process_rgba_image(
        final_img,
        &options.format,
        options.max_edge,
        crate::tools::image_utils::DEFAULT_JPEG_QUALITY,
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
        origin_x: Some(origin_x),
        origin_y: Some(origin_y),
        logical_width: Some(logical_w),
        logical_height: Some(logical_h),
        byte_len: processed.bytes.len(),
        saved_path: save_path.map(|p| p.display().to_string()),
    })
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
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

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn list_windows_via_xcap() -> Result<Vec<WindowInfo>> {
    Ok(Vec::new())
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
        if let Some(tok) = node
            .element_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            line.push_str(&format!(" token={tok}"));
        }
        lines.push(line);
    }
    lines.join("\n")
}

pub fn parse_snapshot_element_token(raw: &str) -> Option<(u64, usize)> {
    let rest = raw.trim().strip_prefix('s')?;
    let (gen_str, idx_str) = rest.split_once(':')?;
    let gen = gen_str.parse::<u64>().ok()?;
    let idx = idx_str.parse::<usize>().ok()?;
    (gen > 0 && idx > 0).then_some((gen, idx))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VirtualCursorState {
    pub session_id: String,
    pub x: f64,
    pub y: f64,
    pub last_button: MouseButton,
    pub target_app: Option<String>,
    pub background: bool,
    pub updated_at_ms: u64,
}

#[derive(Default)]
struct DesktopStateCache {
    snapshot_generation: u64,
    last_nodes: HashMap<String, UiNode>,
    last_tokens: HashMap<String, UiNode>,
    last_app: Option<String>,
    last_transform: Option<ScreenshotTransform>,
    virtual_cursor: Option<VirtualCursorState>,
}

fn session_desktop_state_registry() -> &'static Mutex<HashMap<String, Arc<Mutex<DesktopStateCache>>>>
{
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<Mutex<DesktopStateCache>>>>> =
        OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn shared_desktop_state_for_session(session_id: &str) -> Arc<Mutex<DesktopStateCache>> {
    let key = if session_id.trim().is_empty() {
        "default"
    } else {
        session_id.trim()
    };
    let mut map = session_desktop_state_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        map.entry(key.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(DesktopStateCache::default()))),
    )
}

pub fn inspect_session_virtual_cursor(session_id: &str) -> Option<VirtualCursorState> {
    let state = shared_desktop_state_for_session(session_id);
    let guard = state.lock().unwrap_or_else(|e| e.into_inner());
    guard.virtual_cursor.clone()
}

pub fn clear_session_virtual_cursor(session_id: &str) {
    let mut map = session_desktop_state_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.remove(session_id.trim());
}

pub struct DesktopTool {
    workspace_dir: PathBuf,
    session_id: String,
    backend: Arc<dyn DesktopBackend>,
    state: Arc<Mutex<DesktopStateCache>>,
}

impl DesktopTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self::for_session(workspace_dir, "default")
    }

    pub fn for_session(workspace_dir: impl Into<PathBuf>, session_id: impl Into<String>) -> Self {
        let sid = session_id.into();
        let state = shared_desktop_state_for_session(&sid);
        Self {
            workspace_dir: workspace_dir.into(),
            session_id: sid,
            backend: default_backend(),
            state,
        }
    }

    pub fn with_backend(
        workspace_dir: impl Into<PathBuf>,
        backend: Arc<dyn DesktopBackend>,
    ) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
            session_id: "isolated".into(),
            backend,
            state: Arc::new(Mutex::new(DesktopStateCache::default())),
        }
    }

    pub fn record_virtual_cursor(
        &self,
        override_session: Option<&str>,
        x: f64,
        y: f64,
        button: MouseButton,
        target_app: Option<String>,
        background: bool,
    ) {
        let sid = override_session
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.session_id);
        let state_arc = if sid == self.session_id {
            Arc::clone(&self.state)
        } else {
            shared_desktop_state_for_session(sid)
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let mut guard = state_arc.lock().unwrap_or_else(|e| e.into_inner());
        guard.virtual_cursor = Some(VirtualCursorState {
            session_id: sid.to_string(),
            x,
            y,
            last_button: button,
            target_app,
            background,
            updated_at_ms: now_ms,
        });
    }

    fn cache_nodes(&self, nodes: &[UiNode], app: Option<&str>) -> (u64, Vec<UiNode>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.snapshot_generation = guard.snapshot_generation.saturating_add(1);
        let gen = guard.snapshot_generation;
        guard.last_nodes.clear();
        guard.last_tokens.clear();
        let mut stamped = Vec::with_capacity(nodes.len());
        for (idx, node) in nodes.iter().enumerate() {
            let mut copy = node.clone();
            let token = format!("s{:08}:{}", gen, idx + 1);
            copy.element_token = Some(token.clone());
            guard.last_nodes.insert(copy.id.clone(), copy.clone());
            guard.last_tokens.insert(token, copy.clone());
            stamped.push(copy);
        }
        if let Some(target_app) = app.map(str::trim).filter(|s| !s.is_empty()) {
            guard.last_app = Some(target_app.to_string());
        }
        (gen, stamped)
    }

    fn resolve_element_token(&self, token: &str) -> Result<UiNode> {
        let clean = token.trim();
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = guard.last_tokens.get(clean) {
            return Ok(hit.clone());
        }
        if let Some((tok_gen, _)) = parse_snapshot_element_token(clean) {
            if guard.snapshot_generation == 0 {
                bail!(
                    "element_token '{clean}' cannot be resolved before taking a snapshot. Call action='get_window_state' or action='ui_tree' first."
                );
            }
            if tok_gen < guard.snapshot_generation {
                bail!(
                    "Stale element_token '{clean}' (belongs to snapshot s{:08}, current snapshot is s{:08}). Fail-closed safety blocked actuating an outdated UI snapshot; call action='get_window_state' for fresh element_token handles.",
                    tok_gen,
                    guard.snapshot_generation
                );
            }
        }
        bail!(
            "Unknown element_token '{clean}' in current snapshot s{:08}. Call action='get_window_state' or action='ui_tree' to refresh tokens.",
            guard.snapshot_generation
        )
    }

    fn resolve_optional_target_node(&self, arguments: &Value) -> Result<Option<UiNode>> {
        if let Some(tok) = arguments
            .get("element_token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(self.resolve_element_token(tok)?));
        }
        if let Some(nid) = arguments
            .get("node_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let node = self.cached_node(nid).ok_or_else(|| {
                anyhow::anyhow!(
                    "UI node '{nid}' not found. Run get_window_state, ui_tree, or screenshot with annotate=true first."
                )
            })?;
            return Ok(Some(node));
        }
        Ok(None)
    }

    fn set_last_app(&self, app: &str) {
        let trimmed = app.trim();
        if !trimmed.is_empty() {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_app = Some(trimmed.to_string());
        }
    }

    fn set_last_transform(&self, transform: Option<ScreenshotTransform>) {
        if transform.is_some() {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_transform = transform;
        }
    }

    fn last_transform(&self) -> Option<ScreenshotTransform> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_transform
    }

    fn cached_node(&self, node_id: &str) -> Option<UiNode> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_nodes
            .get(node_id)
            .cloned()
    }

    fn cached_nodes_vec(&self) -> Vec<UiNode> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_nodes
            .values()
            .cloned()
            .collect()
    }

    fn effective_target_app(&self, explicit: Option<&str>) -> Option<String> {
        explicit
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .last_app
                    .clone()
            })
    }

    async fn resolve_effective_app_or_pid(
        &self,
        arguments: &Value,
        inherit_cached: bool,
    ) -> Result<Option<String>> {
        if let Some(explicit) = arguments
            .get("app")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(explicit.to_string()));
        }
        if let Some(pid) = arguments
            .get("pid")
            .and_then(Value::as_u64)
            .filter(|&p| p > 0)
        {
            let wins = self.backend.list_windows().await?;
            let win_idx = arguments
                .get("window_id")
                .and_then(Value::as_u64)
                .map(|v| v as usize);
            let matched = if let Some(idx) = win_idx {
                wins.get(idx)
                    .filter(|w| w.pid == pid as u32)
                    .or_else(|| wins.iter().find(|w| w.pid == pid as u32))
            } else {
                wins.iter().find(|w| w.pid == pid as u32)
            };
            let win = matched.ok_or_else(|| {
                anyhow::anyhow!("No visible window found for pid {pid}. Call list_windows first.")
            })?;
            let resolved = if !win.app.trim().is_empty() {
                win.app.clone()
            } else {
                win.title.clone()
            };
            return Ok(Some(resolved));
        }
        if inherit_cached {
            return Ok(self.effective_target_app(None));
        }
        Ok(None)
    }

    fn resolve_point_or_node(
        &self,
        arguments: &Value,
        action_name: &str,
    ) -> Result<(f64, f64, Option<UiNode>)> {
        if let Some(token) = arguments
            .get("element_token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let cached = self.resolve_element_token(token)?;
            let cx = cached.x as f64 + cached.width as f64 / 2.0;
            let cy = cached.y as f64 + cached.height as f64 / 2.0;
            Ok((cx, cy, Some(cached)))
        } else if let Some(node_id) = arguments.get("node_id").and_then(Value::as_str) {
            let cached = self.cached_node(node_id).ok_or_else(|| {
                anyhow::anyhow!(
                    "UI node '{node_id}' not found. Run get_window_state, ui_tree, or screenshot with annotate=true first."
                )
            })?;
            let cx = cached.x as f64 + cached.width as f64 / 2.0;
            let cy = cached.y as f64 + cached.height as f64 / 2.0;
            Ok((cx, cy, Some(cached)))
        } else {
            let raw_x = arguments.get("x").and_then(Value::as_f64).ok_or_else(|| {
                anyhow::anyhow!(
                    "{action_name} requires 'element_token', 'node_id', 'target_text', or 'x'"
                )
            })?;
            let raw_y = arguments.get("y").and_then(Value::as_f64).ok_or_else(|| {
                anyhow::anyhow!(
                    "{action_name} requires 'element_token', 'node_id', 'target_text', or 'y'"
                )
            })?;
            let coord_space = arguments
                .get("coord_space")
                .and_then(Value::as_str)
                .unwrap_or("screen");
            let (x, y) = project_point_to_screen(raw_x, raw_y, coord_space, self.last_transform())?;
            Ok((x, y, None))
        }
    }

    async fn resolve_point_node_or_text(
        &self,
        arguments: &Value,
        app: Option<&str>,
        action_name: &str,
    ) -> Result<(f64, f64, Option<UiNode>)> {
        if let Some(raw_target) = arguments
            .get("target_text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let needle = raw_target.to_lowercase();
            let find_in_nodes = |nodes: &[UiNode]| -> Option<UiNode> {
                nodes
                    .iter()
                    .find(|n| {
                        n.name.trim().to_lowercase() == needle
                            || n.value
                                .as_deref()
                                .is_some_and(|v| v.trim().to_lowercase() == needle)
                    })
                    .or_else(|| {
                        nodes.iter().find(|n| {
                            n.name.to_lowercase().contains(&needle)
                                || n.value
                                    .as_deref()
                                    .is_some_and(|v| v.to_lowercase().contains(&needle))
                        })
                    })
                    .cloned()
            };

            // L1: Check cached or live Accessibility UI tree first (0 tokens, exact OS bounds).
            let cached_nodes = self.cached_nodes_vec();
            if app.is_none() {
                if let Some(hit) = find_in_nodes(&cached_nodes) {
                    return Ok((
                        hit.x as f64 + hit.width as f64 / 2.0,
                        hit.y as f64 + hit.height as f64 / 2.0,
                        Some(hit),
                    ));
                }
            }
            if let Ok(raw_nodes) = self.backend.ui_tree(app, 5, 160).await {
                let pruned = prune_ui_tree(raw_nodes);
                let (_, stamped) = self.cache_nodes(&pruned, app);
                if let Some(hit) = find_in_nodes(&stamped) {
                    return Ok((
                        hit.x as f64 + hit.width as f64 / 2.0,
                        hit.y as f64 + hit.height as f64 / 2.0,
                        Some(hit),
                    ));
                }
            }

            // L2: Fallback to OS-native offline OCR (Apple Vision / Windows.Media.Ocr OcrRect).
            let shot = self
                .backend
                .screenshot(
                    None,
                    None,
                    DesktopScreenshotOptions {
                        format: "png".into(),
                        max_edge: 2048,
                        annotate_nodes: Vec::new(),
                        app: app.map(str::to_string),
                    },
                )
                .await?;
            let tf = shot.transform().ok_or_else(|| {
                anyhow::anyhow!("Failed to compute screenshot transform for OCR target_text")
            })?;
            self.set_last_transform(Some(tf));
            let raw_bytes = BASE64.decode(&shot.data_base64)?;
            let ocr =
                tokio::task::spawn_blocking(move || crate::tools::ocr::ocr_image_lines(&raw_bytes))
                    .await??;
            let matched_line = ocr
                .lines
                .iter()
                .find(|l| l.text.trim().to_lowercase() == needle)
                .or_else(|| {
                    ocr.lines
                        .iter()
                        .find(|l| l.text.to_lowercase().contains(&needle))
                })
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "target_text '{raw_target}' not found in Accessibility tree or OS OCR"
                    )
                })?;
            let cx = tf.origin_x as f64
                + (matched_line.x as f64 + matched_line.width as f64 / 2.0)
                    * tf.logical_width as f64;
            let cy = tf.origin_y as f64
                + (matched_line.y as f64 + matched_line.height as f64 / 2.0)
                    * tf.logical_height as f64;
            return Ok((cx, cy, None));
        }
        self.resolve_point_or_node(arguments, action_name)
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
                if let Ok(marked) = crate::tools::image_utils::render_action_crosshair_receipt(
                    &raw_bytes, scaled_x, scaled_y, badge, "jpeg",
                ) {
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
        "Automate native desktop windows and applications on macOS and Windows with Cua Driver 2.0 / Antigravity background Computer-Use parity (background=true avoids stealing focus or moving the physical cursor). \
         Supports actions: permissions, list_windows, get_window_state (structured AX/UIA snapshot issuing fail-closed element_token handles like s00000001:1 plus optional window screenshot and degraded-canvas detection), \
         focus_app, launch_app, ui_tree, screenshot (full screen, region, or single-window capture with Set-of-Mark annotate=true), \
         zoom (1:1 Retina magnification), ocr (Apple Vision / Windows.Media.Ocr), click (supports element_token, node_id, target_text, or x/y), \
         set_value (direct AXValue / UIValuePattern write with readback ActuatorReceipt), invoke_menu (native menu bar path traversal without cursor movement), \
         hover, scroll, drag, type_text, hotkey, wait_for, verify_state (post-action state assertion), virtual_cursor, and batch / run_steps (1-10 sequential steps)."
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
                        "get_window_state",
                        "focus_app",
                        "launch_app",
                        "ui_tree",
                        "screenshot",
                        "zoom",
                        "ocr",
                        "click",
                        "set_value",
                        "invoke_menu",
                        "hover",
                        "scroll",
                        "drag",
                        "type_text",
                        "hotkey",
                        "wait_for",
                        "verify_state",
                        "virtual_cursor",
                        "batch",
                        "run_steps"
                    ],
                    "description": "Desktop automation action to run"
                },
                "steps": {
                    "type": "array",
                    "items": { "type": "object" },
                    "description": "For action='batch' or 'run_steps': 1..=10 sequential desktop action objects (inheriting top-level app/pid/background/coord_space defaults; run_steps defaults background=true)"
                },
                "coord_space": {
                    "type": "string",
                    "enum": ["screen", "screenshot", "ui_tars", "normalized"],
                    "description": "Coordinate space for x/y/to_x/to_y when element_token/node_id is omitted: 'screen' (OS logical pixels, default), 'screenshot' (pixels on last captured screenshot), 'ui_tars' (ByteDance UI-TARS 0..1000 space), or 'normalized' (0.0..1.0)",
                    "default": "screen"
                },
                "app": {
                    "type": "string",
                    "description": "Application/window name or executable path for get_window_state, focus_app, launch_app, ui_tree, set_value, invoke_menu, verify_state, wait_for, ocr, screenshot, or background actions"
                },
                "pid": {
                    "type": "integer",
                    "description": "Target process ID from list_windows (Cua Driver pid target selector)"
                },
                "window_id": {
                    "type": "integer",
                    "description": "Optional window index from list_windows when disambiguating multiple windows of the same pid/app"
                },
                "element_token": {
                    "type": "string",
                    "description": "Snapshot-bound element handle from get_window_state or ui_tree (e.g. 's00000001:3'); stale tokens from older snapshots fail closed"
                },
                "to_element_token": {
                    "type": "string",
                    "description": "Destination snapshot-bound element_token for drag"
                },
                "include_screenshot": {
                    "type": "boolean",
                    "description": "For get_window_state: attach a single-window screenshot alongside the structured AX/UIA tree (default false for low token latency)",
                    "default": false
                },
                "value": {
                    "type": "string",
                    "description": "Value string to write for action='set_value' (or expected value for verify_state)"
                },
                "path": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Menu hierarchy path for action='invoke_menu', e.g. [\"File\", \"New Window\"]"
                },
                "menu_path": {
                    "type": "string",
                    "description": "Alternative '>' separated menu path for invoke_menu, e.g. \"File > Save As...\""
                },
                "expected_text": {
                    "type": "string",
                    "description": "Substring expected to appear in UI tree for action='verify_state'"
                },
                "absent_text": {
                    "type": "string",
                    "description": "Substring expected to be absent from UI tree for action='verify_state'"
                },
                "expected_value": {
                    "type": "string",
                    "description": "Expected control value substring for action='verify_state'"
                },
                "window_title": {
                    "type": "string",
                    "description": "Expected window title substring for action='verify_state'"
                },
                "background": {
                    "type": "boolean",
                    "description": "When true on macOS or Windows, actuate the target app in the background (AX actions / PID events on macOS; PostMessageW on Windows) without moving the physical cursor or stealing focus (default false)",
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
                    "description": "Optional screen region for screenshot or ocr"
                },
                "save_path": {
                    "type": "string",
                    "description": "Optional workspace-relative path to save screenshot bytes"
                },
                "node_id": {
                    "type": "string",
                    "description": "Cached UI node ID from ui_tree/annotated screenshot (e.g. 'u1') for click/hover/scroll/drag or background type_text"
                },
                "target_text": {
                    "type": "string",
                    "description": "Visible label/text to locate via L1 Accessibility tree or L2 OS-native offline OCR bounding box for click/hover/scroll"
                },
                "radius": {
                    "type": "integer",
                    "description": "Logical pixel half-width/half-height around (x, y) for action='zoom' (default 256 -> 512x512 native high-DPI crop)",
                    "default": 256
                },
                "x": {
                    "type": "number",
                    "description": "X coordinate for click/hover/scroll/drag/zoom (interpreted via coord_space when node_id/target_text is not used)"
                },
                "y": {
                    "type": "number",
                    "description": "Y coordinate for click/hover/scroll/drag/zoom (interpreted via coord_space when node_id/target_text is not used)"
                },
                "to_node_id": {
                    "type": "string",
                    "description": "Destination UI node ID for drag"
                },
                "to_x": {
                    "type": "number",
                    "description": "Destination X coordinate for drag (interpreted via coord_space)"
                },
                "to_y": {
                    "type": "number",
                    "description": "Destination Y coordinate for drag (interpreted via coord_space)"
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
        if is_global_abort_hotkey_pressed() {
            bail!(
                "Desktop automation aborted by global kill-switch hotkey ({})",
                abort_hotkey_label()
            );
        }
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Missing required 'action' argument"))?;

        if action == "batch" || action == "run_steps" {
            let is_run_steps = action == "run_steps";
            let steps = arguments
                .get("steps")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    anyhow::anyhow!("desktop {action} requires a non-empty 'steps' array")
                })?;
            if steps.is_empty() || steps.len() > 10 {
                bail!(
                    "desktop {action} supports 1..=10 steps per call (got {})",
                    steps.len()
                );
            }
            let total = steps.len();
            let mut summaries = Vec::with_capacity(total);
            let mut images = Vec::new();
            let inherited_keys = [
                "app",
                "pid",
                "window_id",
                "background",
                "coord_space",
                "allow_self",
            ];

            for (idx, raw_step) in steps.iter().enumerate() {
                if is_global_abort_hotkey_pressed() {
                    bail!(
                        "Desktop {action} aborted before step {}/{total} by kill-switch hotkey ({})",
                        idx + 1,
                        abort_hotkey_label()
                    );
                }
                let mut step_obj = raw_step.as_object().cloned().ok_or_else(|| {
                    anyhow::anyhow!("{action} step {} must be a JSON object", idx + 1)
                })?;
                let step_action = step_obj
                    .get("action")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("{action} step {} missing 'action'", idx + 1))?
                    .to_string();
                if step_action == "batch" || step_action == "run_steps" {
                    bail!("Nested '{step_action}' inside desktop {action} is not allowed");
                }
                for key in inherited_keys {
                    if !step_obj.contains_key(key) {
                        if let Some(parent_val) = arguments.get(key) {
                            step_obj.insert(key.to_string(), parent_val.clone());
                        }
                    }
                }
                if is_run_steps && !step_obj.contains_key("background") {
                    step_obj.insert("background".to_string(), Value::Bool(true));
                }
                let out = self
                    .execute_single_action(Value::Object(step_obj))
                    .await
                    .map_err(|err| {
                        anyhow::anyhow!(
                            "Desktop {action} step {}/{total} ('{step_action}') failed: {err:#}",
                            idx + 1
                        )
                    })?;
                summaries.push(format!("[{}/{total} {step_action}] {}", idx + 1, out.text));
                images.extend(out.images);
            }

            let combined = summaries.join("\n");
            let batch_app = self
                .resolve_effective_app_or_pid(&arguments, true)
                .await
                .ok()
                .flatten();
            let mut final_out = self
                .maybe_attach_visual_receipt(combined, &arguments, batch_app.as_deref(), None, "B")
                .await?;
            if !images.is_empty() {
                images.extend(final_out.images);
                final_out.images = images;
            }
            return Ok(final_out);
        }

        self.execute_single_action(arguments).await
    }
}

impl DesktopTool {
    async fn execute_single_action(&self, arguments: Value) -> Result<ToolExecutionOutput> {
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
                self.set_last_app(app);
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
                self.set_last_app(app);
                Ok(ToolExecutionOutput::text(
                    self.backend.launch_app(app, &args).await?,
                ))
            }
            "ui_tree" => {
                let resolved_app = self.resolve_effective_app_or_pid(&arguments, false).await?;
                let app = resolved_app.as_deref();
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
                let pruned = prune_ui_tree(raw_nodes);
                let (_, nodes) = self.cache_nodes(&pruned, app);
                let text = if format.eq_ignore_ascii_case("json") {
                    serde_json::to_string_pretty(&nodes)?
                } else {
                    format_compact_ui_tree(&nodes)
                };
                Ok(ToolExecutionOutput::text(text))
            }
            "get_window_state" => {
                let resolved_app = self.resolve_effective_app_or_pid(&arguments, true).await?;
                let max_depth = arguments
                    .get("max_depth")
                    .and_then(Value::as_u64)
                    .unwrap_or(5) as usize;
                let max_nodes = arguments
                    .get("max_nodes")
                    .and_then(Value::as_u64)
                    .unwrap_or(160) as usize;
                let include_screenshot = arguments
                    .get("include_screenshot")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let windows = self.backend.list_windows().await.unwrap_or_default();
                let requested_pid = arguments
                    .get("pid")
                    .and_then(Value::as_u64)
                    .filter(|&p| p > 0)
                    .map(|p| p as u32);
                let matched_win = if let Some(pid) = requested_pid {
                    windows.iter().find(|w| w.pid == pid).cloned()
                } else if let Some(ref target) = resolved_app {
                    let needle = target.to_ascii_lowercase();
                    windows
                        .iter()
                        .find(|w| {
                            w.app.to_ascii_lowercase().contains(&needle)
                                || w.title.to_ascii_lowercase().contains(&needle)
                        })
                        .cloned()
                } else {
                    windows.iter().find(|w| w.is_focused).cloned()
                };
                let effective_app = resolved_app
                    .or_else(|| matched_win.as_ref().map(|w| w.app.clone()))
                    .filter(|s| !s.trim().is_empty());
                let raw_nodes = self
                    .backend
                    .ui_tree(effective_app.as_deref(), max_depth, max_nodes)
                    .await
                    .unwrap_or_default();
                let pruned = prune_ui_tree(raw_nodes);
                let (gen, stamped) = self.cache_nodes(&pruned, effective_app.as_deref());
                let snapshot_id = format!("s{gen:08}");
                let degraded = stamped.is_empty();
                let escalation_hint = degraded.then_some(
                    "Accessibility tree returned 0 actionable elements (custom GPU canvas or unexposed renderer). Re-call get_window_state with include_screenshot=true or run action='ocr' / action='screenshot' with annotate=true.",
                );
                let mut images = Vec::new();
                let mut screenshot_meta = Value::Null;
                if include_screenshot {
                    if let Ok(shot) = self
                        .backend
                        .screenshot(
                            None,
                            None,
                            DesktopScreenshotOptions {
                                format: "jpeg".into(),
                                max_edge: DEFAULT_MAX_IMAGE_EDGE,
                                annotate_nodes: Vec::new(),
                                app: effective_app.clone(),
                            },
                        )
                        .await
                    {
                        self.set_last_transform(shot.transform());
                        screenshot_meta = serde_json::json!({
                            "width": shot.width,
                            "height": shot.height,
                            "logical_width": shot.logical_width,
                            "logical_height": shot.logical_height,
                            "origin_x": shot.origin_x,
                            "origin_y": shot.origin_y,
                        });
                        images.push(ImageAttachment {
                            mime_type: shot.mime_type,
                            data_base64: shot.data_base64,
                            width: shot.width,
                            height: shot.height,
                        });
                    }
                }
                let payload = serde_json::json!({
                    "snapshot_id": snapshot_id,
                    "target_app": effective_app,
                    "window": matched_win,
                    "node_count": stamped.len(),
                    "degraded": degraded,
                    "escalation_hint": escalation_hint,
                    "screenshot": screenshot_meta,
                    "compact_tree": format_compact_ui_tree(&stamped),
                    "nodes": stamped,
                });
                let text = serde_json::to_string_pretty(&payload)?;
                if images.is_empty() {
                    Ok(ToolExecutionOutput::text(text))
                } else {
                    Ok(ToolExecutionOutput::with_images(text, images))
                }
            }
            "wait_for" => {
                let app = self.resolve_effective_app_or_pid(&arguments, true).await?;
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
                        if let Some(pos) = nodes.iter().position(|n| {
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
                            let (_, stamped) = self.cache_nodes(&nodes, app.as_deref());
                            let matched = &stamped[pos];
                            let tok_suffix = matched
                                .element_token
                                .as_deref()
                                .map(|t| format!(" token={t}"))
                                .unwrap_or_default();
                            return Ok(ToolExecutionOutput::text(format!(
                                "Matched [{}] {} \"{}\" @({},{},{}x{}){tok_suffix}",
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
                let resolved_app = self.resolve_effective_app_or_pid(&arguments, false).await?;
                let app = resolved_app.as_deref();

                let annotate_nodes = if annotate {
                    let cached = self.cached_nodes_vec();
                    if cached.is_empty() || app.is_some() {
                        if let Ok(raw) = self.backend.ui_tree(app, 4, 80).await {
                            let pruned = prune_ui_tree(raw);
                            let (_, stamped) = self.cache_nodes(&pruned, app);
                            stamped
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
                        self.set_last_app(target_app);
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
                self.set_last_transform(shot.transform());
                let meta = serde_json::to_string_pretty(&serde_json::json!({
                    "mime_type": shot.mime_type,
                    "width": shot.width,
                    "height": shot.height,
                    "original_width": shot.original_width,
                    "original_height": shot.original_height,
                    "logical_width": shot.logical_width,
                    "logical_height": shot.logical_height,
                    "origin_x": shot.origin_x,
                    "origin_y": shot.origin_y,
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
            "zoom" => {
                let zoom_region =
                    if let Some(val) = arguments.get("region").filter(|v| !v.is_null()) {
                        let parsed: ScreenshotRegion = serde_json::from_value(val.clone())?;
                        if parsed.width <= 0 || parsed.height <= 0 {
                            bail!("zoom region width and height must be positive");
                        }
                        parsed
                    } else {
                        let (cx, cy, _) = self.resolve_point_or_node(&arguments, "zoom")?;
                        let radius = arguments
                            .get("radius")
                            .and_then(Value::as_i64)
                            .unwrap_or(256)
                            .clamp(32, 1024) as i32;
                        ScreenshotRegion {
                            x: (cx.round() as i32).saturating_sub(radius),
                            y: (cy.round() as i32).saturating_sub(radius),
                            width: radius.saturating_mul(2),
                            height: radius.saturating_mul(2),
                        }
                    };
                let shot = self
                    .backend
                    .screenshot(
                        Some(zoom_region),
                        None,
                        DesktopScreenshotOptions {
                            format: "png".into(),
                            max_edge: 0,
                            annotate_nodes: Vec::new(),
                            app: None,
                        },
                    )
                    .await?;
                self.set_last_transform(shot.transform());
                let meta = serde_json::to_string_pretty(&serde_json::json!({
                    "action": "zoom",
                    "mime_type": shot.mime_type,
                    "width": shot.width,
                    "height": shot.height,
                    "logical_width": shot.logical_width,
                    "logical_height": shot.logical_height,
                    "origin_x": shot.origin_x,
                    "origin_y": shot.origin_y,
                    "hint": "Pass coord_space='screenshot' with pixel (x, y) on this zoomed image to click with 1:1 Retina precision.",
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
            "ocr" => {
                let region = match arguments.get("region") {
                    Some(val) if !val.is_null() => {
                        let parsed: ScreenshotRegion = serde_json::from_value(val.clone())?;
                        if parsed.width <= 0 || parsed.height <= 0 {
                            bail!("ocr region width and height must be positive");
                        }
                        Some(parsed)
                    }
                    _ => None,
                };
                let app = arguments
                    .get("app")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(target_app) = app {
                    self.set_last_app(target_app);
                }
                let max_edge = arguments
                    .get("max_edge")
                    .and_then(Value::as_u64)
                    .map(|v| v as u32)
                    .unwrap_or(2048);
                let shot = self
                    .backend
                    .screenshot(
                        region,
                        None,
                        DesktopScreenshotOptions {
                            format: "png".into(),
                            max_edge,
                            annotate_nodes: Vec::new(),
                            app: app.map(str::to_string),
                        },
                    )
                    .await?;
                let tf = shot.transform();
                self.set_last_transform(tf);
                let raw_bytes = BASE64.decode(&shot.data_base64)?;
                let ocr = tokio::task::spawn_blocking(move || {
                    crate::tools::ocr::ocr_image_lines(&raw_bytes)
                })
                .await??;
                let ox = tf.map(|t| t.origin_x as f64).unwrap_or(0.0);
                let oy = tf.map(|t| t.origin_y as f64).unwrap_or(0.0);
                let lw = tf.map(|t| t.logical_width as f64).unwrap_or(1.0);
                let lh = tf.map(|t| t.logical_height as f64).unwrap_or(1.0);
                let screen_lines: Vec<Value> = ocr
                    .lines
                    .iter()
                    .map(|l| {
                        let sx = ox + (l.x as f64) * lw;
                        let sy = oy + (l.y as f64) * lh;
                        let sw = (l.width as f64) * lw;
                        let sh = (l.height as f64) * lh;
                        serde_json::json!({
                            "text": l.text,
                            "x": sx.round() as i32,
                            "y": sy.round() as i32,
                            "width": sw.round() as i32,
                            "height": sh.round() as i32,
                            "center_x": (sx + sw / 2.0).round() as i32,
                            "center_y": (sy + sh / 2.0).round() as i32,
                            "confidence": l.confidence,
                        })
                    })
                    .collect();
                let payload = serde_json::json!({
                    "backend": ocr.backend,
                    "text": ocr.text,
                    "lines": screen_lines,
                    "width": shot.width,
                    "height": shot.height,
                    "logical_width": shot.logical_width,
                    "logical_height": shot.logical_height,
                    "origin_x": shot.origin_x,
                    "origin_y": shot.origin_y,
                    "target_app": app,
                });
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &payload,
                )?))
            }
            "click" => {
                let background = arguments
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let app = self
                    .resolve_effective_app_or_pid(&arguments, background)
                    .await?;
                let (x, y, target_node) = self
                    .resolve_point_node_or_text(&arguments, app.as_deref(), "click")
                    .await?;
                self.check_target_safety(app.as_deref(), Some((x, y)), allow_self)
                    .await?;
                self.record_virtual_cursor(
                    arguments.get("session_id").and_then(Value::as_str),
                    x,
                    y,
                    MouseButton::Left,
                    app.clone(),
                    background,
                );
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
                let app = self
                    .resolve_effective_app_or_pid(&arguments, background)
                    .await?;
                let (x, y, _) = self
                    .resolve_point_node_or_text(&arguments, app.as_deref(), "hover")
                    .await?;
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
                let app = self
                    .resolve_effective_app_or_pid(&arguments, background)
                    .await?;
                let (x, y, _) = if arguments.get("element_token").is_some()
                    || arguments.get("node_id").is_some()
                    || arguments.get("target_text").is_some()
                    || (arguments.get("x").is_some() && arguments.get("y").is_some())
                {
                    self.resolve_point_node_or_text(&arguments, app.as_deref(), "scroll")
                        .await?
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
                let app = self.resolve_effective_app_or_pid(&arguments, false).await?;
                let (from_x, from_y, _) = self.resolve_point_or_node(&arguments, "drag")?;
                let (to_x, to_y) = if let Some(to_tok) = arguments
                    .get("to_element_token")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let cached = self.resolve_element_token(to_tok)?;
                    (
                        cached.x as f64 + cached.width as f64 / 2.0,
                        cached.y as f64 + cached.height as f64 / 2.0,
                    )
                } else if let Some(to_nid) = arguments.get("to_node_id").and_then(Value::as_str) {
                    let cached = self.cached_node(to_nid).ok_or_else(|| {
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
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "drag requires 'to_element_token', 'to_node_id', or 'to_x'"
                            )
                        })?;
                    let ty = arguments
                        .get("to_y")
                        .and_then(Value::as_f64)
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "drag requires 'to_element_token', 'to_node_id', or 'to_y'"
                            )
                        })?;
                    let coord_space = arguments
                        .get("coord_space")
                        .and_then(Value::as_str)
                        .unwrap_or("screen");
                    project_point_to_screen(tx, ty, coord_space, self.last_transform())?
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
                let app = self
                    .resolve_effective_app_or_pid(&arguments, background)
                    .await?;
                let target_node = self.resolve_optional_target_node(&arguments)?;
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
            "set_value" => {
                let val = arguments
                    .get("value")
                    .or_else(|| arguments.get("text"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("set_value requires 'value' (or 'text')"))?;
                let background = arguments
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let app = self
                    .resolve_effective_app_or_pid(&arguments, background)
                    .await?;
                let target_node = self.resolve_optional_target_node(&arguments)?;
                let pt = target_node.as_ref().map(|n| {
                    (
                        n.x as f64 + n.width as f64 / 2.0,
                        n.y as f64 + n.height as f64 / 2.0,
                    )
                });
                self.check_target_safety(app.as_deref(), pt, allow_self)
                    .await?;
                let receipt = self
                    .backend
                    .set_value(val, app.as_deref(), target_node.as_ref(), background)
                    .await?;
                let json_msg = serde_json::to_string_pretty(&receipt)?;
                self.maybe_attach_visual_receipt(json_msg, &arguments, app.as_deref(), pt, "V")
                    .await
            }
            "invoke_menu" => {
                let menu_path: Vec<String> =
                    if let Some(arr) = arguments.get("path").and_then(Value::as_array) {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    } else if let Some(raw) = arguments.get("menu_path").and_then(Value::as_str) {
                        raw.split('>')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    } else {
                        Vec::new()
                    };
                if menu_path.is_empty() {
                    bail!("invoke_menu requires a non-empty 'path' array (e.g. [\"File\", \"New Window\"]) or 'menu_path' string");
                }
                let app = self.resolve_effective_app_or_pid(&arguments, true).await?;
                self.check_target_safety(app.as_deref(), None, allow_self)
                    .await?;
                let receipt = self.backend.invoke_menu(&menu_path, app.as_deref()).await?;
                let json_msg = serde_json::to_string_pretty(&receipt)?;
                self.maybe_attach_visual_receipt(json_msg, &arguments, app.as_deref(), None, "M")
                    .await
            }
            "verify_state" => {
                let app = self.resolve_effective_app_or_pid(&arguments, true).await?;
                let expected_text = arguments
                    .get("expected_text")
                    .or_else(|| arguments.get("text"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
                let absent_text = arguments
                    .get("absent_text")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
                let role_needle = arguments
                    .get("role")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
                let expected_value = arguments
                    .get("expected_value")
                    .or_else(|| arguments.get("value"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
                let expected_title = arguments
                    .get("window_title")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
                let prior_target = self.resolve_optional_target_node(&arguments)?;
                let timeout_ms = arguments
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(1_500)
                    .min(15_000);
                let deadline = Instant::now() + Duration::from_millis(timeout_ms);
                loop {
                    let wins = self.backend.list_windows().await.unwrap_or_default();
                    let matched_win = if let Some(ref target) = app {
                        let needle = target.to_ascii_lowercase();
                        wins.iter()
                            .find(|w| {
                                w.app.to_ascii_lowercase().contains(&needle)
                                    || w.title.to_ascii_lowercase().contains(&needle)
                            })
                            .cloned()
                    } else {
                        wins.iter().find(|w| w.is_focused).cloned()
                    };
                    let raw = self
                        .backend
                        .ui_tree(app.as_deref(), 5, 160)
                        .await
                        .unwrap_or_default();
                    let pruned = prune_ui_tree(raw);
                    let (gen, stamped) = self.cache_nodes(&pruned, app.as_deref());
                    let title_ok = expected_title.as_ref().is_none_or(|t| {
                        matched_win
                            .as_ref()
                            .is_some_and(|w| w.title.to_lowercase().contains(t))
                    });
                    let absent_ok = absent_text.as_ref().is_none_or(|abs| {
                        !stamped.iter().any(|n| {
                            n.name.to_lowercase().contains(abs)
                                || n.value
                                    .as_deref()
                                    .is_some_and(|v| v.to_lowercase().contains(abs))
                        })
                    });
                    let has_node_pred = expected_text.is_some()
                        || role_needle.is_some()
                        || expected_value.is_some()
                        || prior_target.is_some();
                    let matched_node = if has_node_pred {
                        stamped
                            .iter()
                            .find(|n| {
                                let prior_ok = prior_target.as_ref().is_none_or(|pt| {
                                    n.role == pt.role && (pt.name.is_empty() || n.name == pt.name)
                                });
                                let role_ok = role_needle
                                    .as_ref()
                                    .is_none_or(|r| n.role.to_lowercase().contains(r));
                                let text_ok = expected_text.as_ref().is_none_or(|t| {
                                    n.name.to_lowercase().contains(t)
                                        || n.value
                                            .as_deref()
                                            .is_some_and(|v| v.to_lowercase().contains(t))
                                });
                                let val_ok = expected_value.as_ref().is_none_or(|ev| {
                                    n.value
                                        .as_deref()
                                        .is_some_and(|v| v.to_lowercase().contains(ev))
                                        || n.name.to_lowercase().contains(ev)
                                });
                                prior_ok && role_ok && text_ok && val_ok
                            })
                            .cloned()
                    } else {
                        None
                    };
                    let verified =
                        title_ok && absent_ok && (!has_node_pred || matched_node.is_some());
                    if verified || Instant::now() >= deadline {
                        let status = if verified {
                            ActuatorEffectStatus::Confirmed
                        } else {
                            ActuatorEffectStatus::SuspectedNoop
                        };
                        let payload = serde_json::json!({
                            "verified": verified,
                            "status": status,
                            "snapshot_id": format!("s{gen:08}"),
                            "target_app": app,
                            "window": matched_win,
                            "matched_node": matched_node,
                            "node_count": stamped.len(),
                        });
                        return Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                            &payload,
                        )?));
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            }
            "virtual_cursor" => {
                let sid = arguments
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&self.session_id);
                if arguments
                    .get("clear")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    clear_session_virtual_cursor(sid);
                }
                let cursor = if sid == self.session_id {
                    self.state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .virtual_cursor
                        .clone()
                } else {
                    inspect_session_virtual_cursor(sid)
                };
                Ok(ToolExecutionOutput::text(serde_json::to_string_pretty(
                    &serde_json::json!({
                        "session_id": sid,
                        "virtual_cursor": cursor,
                    }),
                )?))
            }
            "hotkey" => {
                let keys = parse_hotkey_tokens(&arguments)?;
                let background = arguments
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let app = self
                    .resolve_effective_app_or_pid(&arguments, background)
                    .await?;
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
                value: Some("ready".into()),
                x: 50,
                y: 60,
                width: 80,
                height: 24,
                depth: 1,
                element_token: None,
            }])
        }

        async fn set_value(
            &self,
            text: &str,
            app: Option<&str>,
            target_node: Option<&UiNode>,
            _background: bool,
        ) -> Result<ActuatorReceipt> {
            Ok(ActuatorReceipt {
                status: ActuatorEffectStatus::Confirmed,
                action: "set_value".into(),
                app: app.map(str::to_string),
                element_token: target_node.and_then(|n| n.element_token.clone()),
                readback_value: Some(text.to_string()),
                detail: format!("AXValue confirmed '{text}'"),
            })
        }

        async fn invoke_menu(&self, path: &[String], app: Option<&str>) -> Result<ActuatorReceipt> {
            Ok(ActuatorReceipt {
                status: ActuatorEffectStatus::Confirmed,
                action: "invoke_menu".into(),
                app: app.map(str::to_string),
                element_token: None,
                readback_value: None,
                detail: format!("invoked menu {}", path.join(" > ")),
            })
        }

        async fn screenshot(
            &self,
            region: Option<ScreenshotRegion>,
            save_path: Option<PathBuf>,
            options: DesktopScreenshotOptions,
        ) -> Result<DesktopScreenshot> {
            let img = image::RgbaImage::from_pixel(120, 80, image::Rgba([230, 235, 240, 255]));
            let (mime, raw) =
                crate::tools::image_utils::encode_rgba_image(&img, &options.format, 80).unwrap();
            let (ox, oy, lw, lh) = match region {
                Some(r) => (r.x, r.y, r.width.max(1) as u32, r.height.max(1) as u32),
                None => (0, 0, 240, 160),
            };
            Ok(DesktopScreenshot {
                mime_type: mime,
                data_base64: BASE64.encode(&raw),
                width: Some(120),
                height: Some(80),
                original_width: Some(lw),
                original_height: Some(lh),
                scale_factor: 1.0,
                origin_x: Some(ox),
                origin_y: Some(oy),
                logical_width: Some(lw),
                logical_height: Some(lh),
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

        // VLM coordinate projection: screenshot (120x80) -> logical (240x160), and ByteDance UI-TARS 0..1000
        let shot_click = tool
            .execute_rich(json!({"action": "click", "x": 60, "y": 40, "coord_space": "screenshot"}))
            .await
            .unwrap();
        assert!(shot_click.text.contains("click Left 120,80"));

        let uitars_click = tool
            .execute_rich(json!({"action": "click", "x": 500, "y": 500, "coord_space": "ui_tars"}))
            .await
            .unwrap();
        assert!(uitars_click.text.contains("click Left 120,80"));

        // L1/L2 target_text resolution without coordinates or node_id
        let text_click = tool
            .execute_rich(json!({"action": "click", "target_text": "Save", "background": true}))
            .await
            .unwrap();
        assert!(text_click.text.contains("bg-click Left 90,72"));

        // 2026 single-model native zoom crop + zoomed sub-region click backprojection
        let zoomed = tool
            .execute_rich(json!({"action": "zoom", "region": {"x": 400, "y": 300, "width": 60, "height": 40}}))
            .await
            .unwrap();
        assert_eq!(zoomed.images.len(), 1);
        let zoomed_click = tool
            .execute_rich(json!({"action": "click", "x": 60, "y": 40, "coord_space": "screenshot"}))
            .await
            .unwrap();
        assert!(zoomed_click.text.contains("click Left 430,320"));

        // Multi-step desktop micro-batching inheriting top-level app & background
        let batched = tool
            .execute_rich(json!({
                "action": "batch",
                "app": "Notes",
                "background": true,
                "verify_screenshot": true,
                "steps": [
                    {"action": "click", "node_id": "u1"},
                    {"action": "type_text", "node_id": "u1", "text": "batch-ok"},
                    {"action": "hotkey", "hotkey": "Cmd+S"}
                ]
            }))
            .await
            .unwrap();
        assert!(batched.text.contains("[1/3 click] bg-click"));
        assert!(batched.text.contains("[2/3 type_text] bg-typed batch-ok"));
        assert!(batched.text.contains("[3/3 hotkey] bg-hotkey Cmd+S"));
        assert_eq!(batched.images.len(), 1);
    }

    #[test]
    fn project_point_to_screen_handles_retina_negative_monitor_and_ui_tars_spaces() {
        let tf = ScreenshotTransform {
            origin_x: -1512,
            origin_y: 0,
            logical_width: 1512,
            logical_height: 982,
            image_width: 1280,
            image_height: 831,
        };
        let (sx, sy) = project_point_to_screen(640.0, 415.5, "screenshot", Some(tf)).unwrap();
        assert!((sx - (-756.0)).abs() < 0.01);
        assert!((sy - 491.0).abs() < 0.01);

        let (tx, ty) = project_point_to_screen(500.0, 500.0, "ui_tars", Some(tf)).unwrap();
        assert!((tx - (-756.0)).abs() < 0.01);
        assert!((ty - 491.0).abs() < 0.01);

        let (nx, ny) = project_point_to_screen(0.5, 0.5, "normalized", Some(tf)).unwrap();
        assert!((nx - (-756.0)).abs() < 0.01);
        assert!((ny - 491.0).abs() < 0.01);

        assert!(project_point_to_screen(100.0, 100.0, "ui_tars", None).is_err());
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
                element_token: None,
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
                element_token: None,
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
                element_token: None,
            },
        ]);
        assert_eq!(pruned.len(), 1);
        assert_eq!(pruned[0].id, "u1");
        assert_eq!(pruned[0].name, "OK");
        let compact = format_compact_ui_tree(&pruned);
        assert!(compact.contains("[u1] AXButton \"OK\" @(100,120,80x30)"));
    }

    #[tokio::test]
    async fn cua_driver_2_primitives_enforce_snapshot_tokens_and_actuator_receipts() {
        let dir = tempfile::tempdir().unwrap();
        let tool = DesktopTool::with_backend(dir.path(), Arc::new(MockDesktopBackend));

        let snap1 = tool
            .execute_rich(json!({"action": "get_window_state", "pid": 42}))
            .await
            .unwrap();
        let parsed1: Value = serde_json::from_str(&snap1.text).unwrap();
        assert_eq!(parsed1["snapshot_id"], "s00000001");
        assert_eq!(parsed1["degraded"], false);
        assert_eq!(parsed1["nodes"][0]["element_token"], "s00000001:1");

        let set_val = tool
            .execute_rich(json!({
                "action": "set_value",
                "pid": 42,
                "element_token": "s00000001:1",
                "value": "quarterly-report"
            }))
            .await
            .unwrap();
        let receipt: ActuatorReceipt = serde_json::from_str(&set_val.text).unwrap();
        assert_eq!(receipt.status, ActuatorEffectStatus::Confirmed);
        assert_eq!(receipt.readback_value.as_deref(), Some("quarterly-report"));

        let menu_out = tool
            .execute_rich(json!({
                "action": "invoke_menu",
                "pid": 42,
                "path": ["File", "Save"]
            }))
            .await
            .unwrap();
        let menu_receipt: ActuatorReceipt = serde_json::from_str(&menu_out.text).unwrap();
        assert_eq!(menu_receipt.status, ActuatorEffectStatus::Confirmed);
        assert!(menu_receipt.detail.contains("File > Save"));

        // Refreshing window state rotates snapshot generation to s00000002 and invalidates s00000001:1.
        let snap2 = tool
            .execute_rich(json!({"action": "get_window_state", "pid": 42}))
            .await
            .unwrap();
        let parsed2: Value = serde_json::from_str(&snap2.text).unwrap();
        assert_eq!(parsed2["snapshot_id"], "s00000002");

        let stale_err = tool
            .execute_rich(json!({
                "action": "click",
                "pid": 42,
                "element_token": "s00000001:1",
                "background": true
            }))
            .await
            .unwrap_err();
        assert!(stale_err.to_string().contains("Stale element_token"));

        let steps_out = tool
            .execute_rich(json!({
                "action": "run_steps",
                "pid": 42,
                "steps": [
                    {"action": "click", "element_token": "s00000002:1"},
                    {"action": "verify_state", "expected_text": "Save", "expected_value": "ready"}
                ]
            }))
            .await
            .unwrap();
        assert!(steps_out.text.contains("bg-click Left 90,72"));
        assert!(steps_out.text.contains("\"verified\": true"));

        let vcursor = tool
            .execute_rich(json!({"action": "virtual_cursor"}))
            .await
            .unwrap();
        assert!(vcursor.text.contains("\"background\": true"));
    }
}
