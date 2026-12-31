use super::{
    ClickRequest, DesktopBackend, DesktopPermissionsReport, DesktopScreenshot,
    DesktopScreenshotOptions, PermissionItem, PermissionState, ScreenshotRegion, UiNode,
    WindowInfo,
};
use crate::tools::browser::discover_browser_binaries;
use anyhow::{bail, Result};
use async_trait::async_trait;
use std::path::PathBuf;

pub struct FallbackDesktopBackend;

pub fn check_permissions() -> DesktopPermissionsReport {
    let browsers = discover_browser_binaries();
    DesktopPermissionsReport {
        platform: std::env::consts::OS.into(),
        abort_hotkey: super::abort_hotkey_label().into(),
        items: vec![
            PermissionItem {
                id: "desktop_native".into(),
                name_zh: "原生桌面自动化".into(),
                name_en: "Native Desktop Automation".into(),
                state: PermissionState::Info,
                detail_zh: "原生桌面控件树与键鼠注入目前仅支持 macOS 与 Windows。".into(),
                detail_en: "Native desktop automation currently targets macOS and Windows.".into(),
                can_request: false,
                can_open_settings: false,
            },
            PermissionItem {
                id: "browser_cdp".into(),
                name_zh: "浏览器 CDP 引擎".into(),
                name_en: "Browser CDP Engine".into(),
                state: if browsers.is_empty() {
                    PermissionState::Unknown
                } else {
                    PermissionState::Granted
                },
                detail_zh: if browsers.is_empty() {
                    "未检测到本地 Chromium/Chrome/Edge。".into()
                } else {
                    format!("已检测到 {} 个浏览器。", browsers.len())
                },
                detail_en: if browsers.is_empty() {
                    "No local Chromium/Chrome/Edge found.".into()
                } else {
                    format!("Detected {} browser(s).", browsers.len())
                },
                can_request: false,
                can_open_settings: false,
            },
            super::cua_driver_permission_item(),
        ],
    }
}

pub fn request_permission(permission_id: &str) -> Result<DesktopPermissionsReport> {
    if permission_id == "cua_driver" {
        super::request_cua_driver_permission()?;
    }
    Ok(check_permissions())
}

pub fn open_permission_settings(_permission_id: &str) -> Result<()> {
    Ok(())
}

pub fn is_global_abort_hotkey_pressed() -> bool {
    false
}

#[async_trait]
impl DesktopBackend for FallbackDesktopBackend {
    fn permissions_report(&self) -> DesktopPermissionsReport {
        check_permissions()
    }

    fn request_permission(&self, permission_id: &str) -> Result<DesktopPermissionsReport> {
        request_permission(permission_id)
    }

    fn open_permission_settings(&self, permission_id: &str) -> Result<()> {
        open_permission_settings(permission_id)
    }

    async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn focus_app(&self, _app: &str) -> Result<String> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn launch_app(&self, _app: &str, _args: &[String]) -> Result<String> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn ui_tree(
        &self,
        _app: Option<&str>,
        _max_depth: usize,
        _max_nodes: usize,
    ) -> Result<Vec<UiNode>> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn screenshot(
        &self,
        _region: Option<ScreenshotRegion>,
        _save_path: Option<PathBuf>,
        _options: DesktopScreenshotOptions,
    ) -> Result<DesktopScreenshot> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn click(&self, _req: ClickRequest) -> Result<String> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn type_text(&self, _text: &str) -> Result<String> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn hotkey(&self, _keys: &[String]) -> Result<String> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn hover(&self, _req: super::HoverRequest) -> Result<String> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn scroll(&self, _req: super::ScrollRequest) -> Result<String> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }

    async fn drag(&self, _req: super::DragRequest) -> Result<String> {
        bail!("Native desktop automation is supported on macOS and Windows")
    }
}
