use super::{
    ActuatorEffectStatus, ActuatorReceipt, ClickRequest, DesktopBackend, DesktopPermissionsReport,
    DesktopScreenshot, DesktopScreenshotOptions, DragRequest, HoverRequest, MouseButton,
    PermissionItem, PermissionState, ScreenshotRegion, ScrollRequest, UiNode, WindowInfo,
};
use crate::tools::browser::discover_browser_binaries;
use accessibility_sys::{
    kAXChildrenAttribute, kAXDescriptionAttribute, kAXErrorSuccess, kAXPositionAttribute,
    kAXRaiseAction, kAXRoleAttribute, kAXSizeAttribute, kAXTitleAttribute,
    kAXTrustedCheckOptionPrompt, kAXValueAttribute, kAXValueTypeCGPoint, kAXValueTypeCGSize,
    kAXWindowsAttribute, AXIsProcessTrusted, AXIsProcessTrustedWithOptions,
    AXUIElementCopyAttributeValue, AXUIElementCreateApplication, AXUIElementCreateSystemWide,
    AXUIElementGetTypeID, AXUIElementPerformAction, AXUIElementRef, AXUIElementSetAttributeValue,
    AXUIElementSetMessagingTimeout, AXValueGetValue, AXValueRef,
};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use core_foundation_sys::{
    array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef},
    base::{CFGetTypeID, CFRelease, CFRetain, CFTypeRef},
    dictionary::{
        kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks, CFDictionaryCreate,
    },
    number::{kCFBooleanTrue, CFBooleanGetTypeID, CFBooleanGetValue, CFNumberGetTypeID},
    string::{
        kCFStringEncodingUTF8, CFStringCreateWithCString, CFStringGetCString, CFStringGetLength,
        CFStringGetMaximumSizeForEncoding, CFStringGetTypeID, CFStringRef,
    },
};
use std::collections::VecDeque;
use std::ffi::{c_void, CStr, CString};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_MOUSE_BUTTON_LEFT: u32 = 0;
const K_CG_MOUSE_BUTTON_RIGHT: u32 = 1;
const K_CG_MOUSE_BUTTON_CENTER: u32 = 2;

const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
const K_CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
const K_CG_EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
const K_CG_EVENT_RIGHT_MOUSE_UP: u32 = 4;
const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
const K_CG_EVENT_LEFT_MOUSE_DRAGGED: u32 = 6;
const K_CG_EVENT_RIGHT_MOUSE_DRAGGED: u32 = 7;
const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;
const K_CG_EVENT_OTHER_MOUSE_UP: u32 = 26;
const K_CG_EVENT_OTHER_MOUSE_DRAGGED: u32 = 27;
const K_CG_SCROLL_EVENT_UNIT_PIXEL: u32 = 0;

const K_CG_MOUSE_EVENT_CLICK_STATE: u32 = 1;

const K_CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x0002_0000;
const K_CG_EVENT_FLAG_MASK_CONTROL: u64 = 0x0004_0000;
const K_CG_EVENT_FLAG_MASK_ALTERNATE: u64 = 0x0008_0000;
const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct CGSize {
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGEventCreateMouseEvent(
        source: *const c_void,
        mouse_type: u32,
        mouse_cursor_position: CGPoint,
        mouse_button: u32,
    ) -> *mut c_void;
    fn CGEventCreateScrollWheelEvent2(
        source: *const c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(
        source: *const c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> *mut c_void;
    fn CGEventKeyboardSetUnicodeString(
        event: *mut c_void,
        string_length: usize,
        unicode_string: *const u16,
    );
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CGEventPostToPid(pid: i32, event: *mut c_void);
    fn CGEventSourceKeyState(state_id: u32, key: u16) -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCopyElementAtPosition(
        application: AXUIElementRef,
        x: f32,
        y: f32,
        element: *mut AXUIElementRef,
    ) -> i32;
}

struct CfOwned(CFTypeRef);

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn cf_str(text: &str) -> Result<CfOwned> {
    let cstr = CString::new(text).context("AX attribute contains NUL byte")?;
    let ptr = unsafe {
        CFStringCreateWithCString(std::ptr::null(), cstr.as_ptr(), kCFStringEncodingUTF8)
    };
    if ptr.is_null() {
        bail!("Failed to allocate CFString for '{text}'");
    }
    Ok(CfOwned(ptr.cast()))
}

unsafe fn ax_copy_attr(element: AXUIElementRef, attr: &str) -> Option<CfOwned> {
    let key = cf_str(attr).ok()?;
    let mut out: CFTypeRef = std::ptr::null();
    let err = AXUIElementCopyAttributeValue(element, key.0.cast(), &mut out);
    if err == kAXErrorSuccess && !out.is_null() {
        Some(CfOwned(out))
    } else {
        None
    }
}

/// Unlocks lazy Accessibility trees in Electron and Chromium desktop apps (VS Code, Feishu/Lark,
/// Slack, Figma, Discord, Notion) without triggering `AXEnhancedUserInterface` window-manager quirks.
unsafe fn enable_manual_accessibility(app_el: AXUIElementRef) {
    if !app_el.is_null() {
        if let Ok(manual_key) = cf_str("AXManualAccessibility") {
            let _ =
                AXUIElementSetAttributeValue(app_el, manual_key.0.cast(), kCFBooleanTrue.cast());
        }
    }
}

unsafe fn cf_string_to_rust(cf_ref: CFTypeRef) -> Option<String> {
    if cf_ref.is_null() || CFGetTypeID(cf_ref) != CFStringGetTypeID() {
        return None;
    }
    let sref: CFStringRef = cf_ref.cast();
    let len = CFStringGetLength(sref);
    let max_size = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
    let mut buf = vec![0u8; max_size.max(1) as usize];
    if CFStringGetCString(
        sref,
        buf.as_mut_ptr().cast(),
        buf.len() as isize,
        kCFStringEncodingUTF8,
    ) != 0
    {
        CStr::from_ptr(buf.as_ptr().cast())
            .to_str()
            .ok()
            .map(str::to_string)
    } else {
        None
    }
}

unsafe fn ax_read_string_attr(element: AXUIElementRef, attr: &str) -> Option<String> {
    let val = ax_copy_attr(element, attr)?;
    cf_string_to_rust(val.0)
}

unsafe fn ax_read_value_preview(element: AXUIElementRef) -> Option<String> {
    let val = ax_copy_attr(element, kAXValueAttribute)?;
    let tid = CFGetTypeID(val.0);
    if tid == CFStringGetTypeID() {
        return cf_string_to_rust(val.0).map(|s| s.chars().take(120).collect());
    }
    if tid == CFBooleanGetTypeID() {
        return Some((CFBooleanGetValue(val.0.cast())).to_string());
    }
    if tid == CFNumberGetTypeID() {
        return Some("<number>".into());
    }
    None
}

unsafe fn ax_read_point(element: AXUIElementRef) -> Option<CGPoint> {
    let val = ax_copy_attr(element, kAXPositionAttribute)?;
    let mut pt = CGPoint::default();
    if AXValueGetValue(
        val.0 as AXValueRef,
        kAXValueTypeCGPoint,
        (&mut pt as *mut CGPoint).cast(),
    ) {
        Some(pt)
    } else {
        None
    }
}

unsafe fn ax_read_size(element: AXUIElementRef) -> Option<CGSize> {
    let val = ax_copy_attr(element, kAXSizeAttribute)?;
    let mut sz = CGSize::default();
    if AXValueGetValue(
        val.0 as AXValueRef,
        kAXValueTypeCGSize,
        (&mut sz as *mut CGSize).cast(),
    ) {
        Some(sz)
    } else {
        None
    }
}

unsafe fn ax_read_elements_array(element: AXUIElementRef, attr: &str) -> Vec<CfOwned> {
    let Some(arr_owned) = ax_copy_attr(element, attr) else {
        return Vec::new();
    };
    let arr: CFArrayRef = arr_owned.0.cast();
    let count = CFArrayGetCount(arr);
    let ax_tid = AXUIElementGetTypeID();
    let mut out = Vec::with_capacity(count.max(0) as usize);
    for i in 0..count {
        let item = CFArrayGetValueAtIndex(arr, i);
        if !item.is_null() && CFGetTypeID(item) == ax_tid {
            CFRetain(item);
            out.push(CfOwned(item));
        }
    }
    out
}

fn resolve_target_pid(app: Option<&str>, point: Option<(f64, f64)>) -> Result<(u32, String)> {
    let windows = super::list_windows_via_xcap()?;
    if let Some(target_app) = app.map(str::trim).filter(|s| !s.is_empty()) {
        let needle = target_app.to_ascii_lowercase();
        if let Some(win) = windows
            .into_iter()
            .filter(|w| {
                w.pid > 0
                    && (w.app.to_ascii_lowercase().contains(&needle)
                        || w.title.to_ascii_lowercase().contains(&needle))
            })
            .max_by_key(|w| (w.width.max(0) as i64) * (w.height.max(0) as i64))
        {
            return Ok((win.pid, win.app));
        }
        bail!("No running window found matching '{target_app}' for background action");
    }
    if let Some((px, py)) = point {
        let ix = px.round() as i32;
        let iy = py.round() as i32;
        if let Some(win) = windows.into_iter().find(|w| {
            w.pid > 0
                && ix >= w.x
                && iy >= w.y
                && ix < w.x.saturating_add(w.width.max(1))
                && iy < w.y.saturating_add(w.height.max(1))
        }) {
            return Ok((win.pid, win.app));
        }
    }
    bail!(
        "Background desktop mode requires 'app' (or a target node/coordinate inside a visible window) so foreground focus is untouched"
    )
}

unsafe fn find_matching_ax_element(
    app_el: AXUIElementRef,
    target_node: Option<&UiNode>,
    x: f64,
    y: f64,
) -> Option<CfOwned> {
    if let Some(target) = target_node {
        let windows = ax_read_elements_array(app_el, kAXWindowsAttribute);
        let mut queue: VecDeque<CfOwned> = VecDeque::new();
        for w in windows {
            queue.push_back(w);
        }
        let mut visited = 0usize;
        let mut role_name_fallback: Option<CfOwned> = None;
        while let Some(el_owned) = queue.pop_front() {
            if visited >= 260 {
                break;
            }
            visited += 1;
            let el = el_owned.0 as AXUIElementRef;
            let role = ax_read_string_attr(el, kAXRoleAttribute).unwrap_or_default();
            let name = ax_read_string_attr(el, kAXTitleAttribute)
                .filter(|s| !s.is_empty())
                .or_else(|| ax_read_string_attr(el, kAXDescriptionAttribute))
                .unwrap_or_default();
            if role == target.role && (target.name.is_empty() || name == target.name) {
                if let Some(pos) = ax_read_point(el) {
                    if (pos.x.round() as i32 - target.x).abs() <= 10
                        && (pos.y.round() as i32 - target.y).abs() <= 10
                    {
                        return Some(el_owned);
                    }
                }
                if role_name_fallback.is_none() && !target.name.is_empty() {
                    CFRetain(el_owned.0);
                    role_name_fallback = Some(CfOwned(el_owned.0));
                }
            }
            for child in ax_read_elements_array(el, kAXChildrenAttribute) {
                if queue.len() < 320 {
                    queue.push_back(child);
                }
            }
        }
        if role_name_fallback.is_some() {
            return role_name_fallback;
        }
    }
    let mut hit: AXUIElementRef = std::ptr::null_mut();
    let err = AXUIElementCopyElementAtPosition(app_el, x as f32, y as f32, &mut hit);
    if err == kAXErrorSuccess && !hit.is_null() {
        Some(CfOwned(hit.cast()))
    } else {
        None
    }
}

unsafe fn perform_ax_background_action(el: AXUIElementRef, button: MouseButton) -> bool {
    let actions: &[&str] = match button {
        MouseButton::Right => &["AXShowMenu", "AXPress"],
        _ => &["AXPress", "AXConfirm", "AXPick"],
    };
    let mut cur = el;
    let mut parent_trail: Vec<CfOwned> = Vec::with_capacity(4);
    for _level in 0..4 {
        for act_name in actions {
            if let Ok(act_cf) = cf_str(act_name) {
                if AXUIElementPerformAction(cur, act_cf.0.cast()) == kAXErrorSuccess {
                    return true;
                }
            }
        }
        let Some(parent) = ax_copy_attr(cur, "AXParent") else {
            break;
        };
        if CFGetTypeID(parent.0) != AXUIElementGetTypeID() {
            break;
        }
        cur = parent.0 as AXUIElementRef;
        parent_trail.push(parent);
    }
    drop(parent_trail);
    false
}

pub struct MacOsDesktopBackend;

pub fn check_permissions() -> DesktopPermissionsReport {
    let ax_trusted = unsafe { AXIsProcessTrusted() };
    let screen_ok = unsafe { CGPreflightScreenCaptureAccess() };
    let browsers = discover_browser_binaries();
    let browser_detail_zh = if browsers.is_empty() {
        "未在 /Applications 检测到 Chrome/Edge，可设置 CODEX_BROWSER_PATH 或传入 executable_path。"
            .to_string()
    } else {
        format!(
            "已检测到可用浏览器：{}",
            browsers
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>()
                .join("、")
        )
    };
    let browser_detail_en = if browsers.is_empty() {
        "No Chrome/Edge found in /Applications; set CODEX_BROWSER_PATH or pass executable_path."
            .to_string()
    } else {
        format!(
            "Detected browsers: {}",
            browsers
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };

    DesktopPermissionsReport {
        platform: "macOS".into(),
        abort_hotkey: super::abort_hotkey_label().into(),
        items: vec![
            PermissionItem {
                id: "accessibility".into(),
                name_zh: "辅助功能 (Accessibility)".into(),
                name_en: "Accessibility".into(),
                state: if ax_trusted {
                    PermissionState::Granted
                } else {
                    PermissionState::Denied
                },
                detail_zh: if ax_trusted {
                    "已授权：原生 AXUIElement 控件树读取与 CGEvent 键鼠注入已就绪。".into()
                } else {
                    "未授权：无法读取应用控件树或发送键鼠操作，请在「系统设置 → 隐私与安全性 → 辅助功能」中勾选本应用。".into()
                },
                detail_en: if ax_trusted {
                    "Granted: Native AXUIElement tree inspection and CGEvent input are ready."
                        .into()
                } else {
                    "Denied: Enable this app in System Settings → Privacy & Security → Accessibility."
                        .into()
                },
                can_request: !ax_trusted,
                can_open_settings: true,
            },
            PermissionItem {
                id: "screen_recording".into(),
                name_zh: "屏幕录制 (Screen Recording)".into(),
                name_en: "Screen Recording".into(),
                state: if screen_ok {
                    PermissionState::Granted
                } else {
                    PermissionState::Denied
                },
                detail_zh: if screen_ok {
                    "已授权：已启用原生 ScreenCaptureKit (xcap) 零子进程截屏与窗口枚举。".into()
                } else {
                    "未授权：截图将只显示桌面壁纸，请在「隐私与安全性 → 屏幕录制」中勾选本应用并重启。".into()
                },
                detail_en: if screen_ok {
                    "Granted: Native ScreenCaptureKit (xcap) capture and window enumeration enabled."
                        .into()
                } else {
                    "Denied: Enable this app in System Settings → Privacy & Security → Screen Recording."
                        .into()
                },
                can_request: !screen_ok,
                can_open_settings: true,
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
                detail_zh: browser_detail_zh,
                detail_en: browser_detail_en,
                can_request: false,
                can_open_settings: false,
            },
            super::cua_driver_permission_item(),
        ],
    }
}

pub fn request_permission(permission_id: &str) -> Result<DesktopPermissionsReport> {
    match permission_id {
        "accessibility" => unsafe {
            let keys = [kAXTrustedCheckOptionPrompt.cast()];
            let values = [kCFBooleanTrue.cast()];
            let dict = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            );
            let _ = AXIsProcessTrustedWithOptions(dict);
            if !dict.is_null() {
                CFRelease(dict.cast());
            }
        },
        "screen_recording" => unsafe {
            let _ = CGRequestScreenCaptureAccess();
        },
        "cua_driver" => {
            super::request_cua_driver_permission()?;
        }
        _ => {}
    }
    Ok(check_permissions())
}

pub fn open_permission_settings(permission_id: &str) -> Result<()> {
    let url = match permission_id {
        "accessibility" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        }
        "screen_recording" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        }
        "automation" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"
        }
        _ => "x-apple.systempreferences:com.apple.preference.security",
    };
    Command::new("open")
        .arg(url)
        .spawn()
        .context("Failed to open macOS System Settings")?;
    Ok(())
}

pub fn is_global_abort_hotkey_pressed() -> bool {
    unsafe {
        let cmd = CGEventSourceKeyState(0, 55) || CGEventSourceKeyState(0, 54);
        let shift = CGEventSourceKeyState(0, 56) || CGEventSourceKeyState(0, 60);
        let esc = CGEventSourceKeyState(0, 53);
        cmd && shift && esc
    }
}

#[async_trait]
impl DesktopBackend for MacOsDesktopBackend {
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
        tokio::task::spawn_blocking(super::list_windows_via_xcap).await?
    }

    async fn focus_app(&self, app: &str) -> Result<String> {
        let target = app.trim().to_string();
        if target.is_empty() {
            bail!("app name must not be empty");
        }
        anyhow::ensure!(
            !target.starts_with('-'),
            "Invalid application name '{target}'"
        );
        let needle_target = target.clone();
        let ax_focused = tokio::task::spawn_blocking(move || -> Option<String> {
            let needle = needle_target.to_ascii_lowercase();
            let windows = super::list_windows_via_xcap().unwrap_or_default();
            if let Some(win) = windows.into_iter().find(|w| {
                w.app.to_ascii_lowercase().contains(&needle)
                    || w.title.to_ascii_lowercase().contains(&needle)
            }) {
                if win.pid > 0 {
                    unsafe {
                        let app_el = AXUIElementCreateApplication(win.pid as i32);
                        if !app_el.is_null() {
                            let _owned = CfOwned(app_el.cast());
                            if let Ok(front_key) = cf_str("AXFrontmost") {
                                let _ = AXUIElementSetAttributeValue(
                                    app_el,
                                    front_key.0.cast(),
                                    kCFBooleanTrue.cast(),
                                );
                            }
                            let app_wins = ax_read_elements_array(app_el, kAXWindowsAttribute);
                            if let Some(first_win) = app_wins.first() {
                                if let Ok(raise_action) = cf_str(kAXRaiseAction) {
                                    let _ = AXUIElementPerformAction(
                                        first_win.0 as AXUIElementRef,
                                        raise_action.0.cast(),
                                    );
                                }
                            }
                            return Some(format!(
                                "Focused macOS application '{}' (pid {}) via AXUIElement",
                                win.app, win.pid
                            ));
                        }
                    }
                }
            }
            None
        })
        .await?;
        if let Some(msg) = ax_focused {
            return Ok(msg);
        }

        let mut cmd = tokio::process::Command::new("open");
        cmd.args(["-a", &target])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(10), cmd.output())
            .await
            .context("Timed out waiting for `open -a`")?
            .context("Failed to activate macOS application")?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let msg = err.trim();
            if msg.is_empty() {
                bail!("Failed to focus app '{target}'");
            }
            bail!("Failed to focus app '{target}': {msg}");
        }
        Ok(format!("Focused macOS application '{target}'"))
    }

    async fn launch_app(&self, app: &str, args: &[String]) -> Result<String> {
        let app_name = app.trim().to_string();
        if app_name.is_empty() {
            bail!("app name or path must not be empty");
        }
        let is_path = std::path::Path::new(&app_name).exists();
        if !is_path && app_name.starts_with('-') {
            bail!("Invalid application name '{app_name}'");
        }
        let mut cmd = tokio::process::Command::new("open");
        if is_path {
            cmd.arg("--").arg(&app_name);
        } else {
            cmd.args(["-a", &app_name]);
        }
        if !args.is_empty() {
            cmd.arg("--args");
            cmd.args(args);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(10), cmd.output())
            .await
            .context("Timed out waiting for macOS open")?
            .context("Failed to invoke macOS open")?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            bail!("Failed to launch '{app_name}': {}", err.trim());
        }
        Ok(format!("Launched '{app_name}'"))
    }

    async fn ui_tree(
        &self,
        app: Option<&str>,
        max_depth: usize,
        max_nodes: usize,
    ) -> Result<Vec<UiNode>> {
        let app = app.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let max_depth = max_depth.clamp(1, 10);
        let max_nodes = max_nodes.clamp(1, 300);

        tokio::task::spawn_blocking(move || -> Result<Vec<UiNode>> {
            if !unsafe { AXIsProcessTrusted() } {
                bail!(
                    "macOS Accessibility permission is not granted. Enable this app in System Settings → Privacy & Security → Accessibility."
                );
            }

            unsafe {
                let app_owned: CfOwned = if let Some(target_app) = &app {
                    let needle = target_app.to_ascii_lowercase();
                    let windows = super::list_windows_via_xcap().unwrap_or_default();
                    let pid = windows
                        .into_iter()
                        .find(|w| {
                            w.pid > 0
                                && (w.app.to_ascii_lowercase().contains(&needle)
                                    || w.title.to_ascii_lowercase().contains(&needle))
                        })
                        .map(|w| w.pid)
                        .ok_or_else(|| {
                            anyhow::anyhow!("No running window found matching '{target_app}'")
                        })?;
                    let el = AXUIElementCreateApplication(pid as i32);
                    if el.is_null() {
                        bail!("Failed to create AXUIElement for pid {pid}");
                    }
                    CfOwned(el.cast())
                } else {
                    let system_wide = AXUIElementCreateSystemWide();
                    if system_wide.is_null() {
                        bail!("Failed to create system-wide AXUIElement");
                    }
                    let _sys_owned = CfOwned(system_wide.cast());
                    let Some(focused) = ax_copy_attr(system_wide, "AXFocusedApplication") else {
                        return Ok(Vec::new());
                    };
                    if CFGetTypeID(focused.0) != AXUIElementGetTypeID() {
                        return Ok(Vec::new());
                    }
                    focused
                };

                let app_el: AXUIElementRef = app_owned.0 as AXUIElementRef;
                let _ = AXUIElementSetMessagingTimeout(app_el, 1.0);
                enable_manual_accessibility(app_el);
                let windows = ax_read_elements_array(app_el, kAXWindowsAttribute);
                let mut queue: VecDeque<(CfOwned, usize)> = VecDeque::new();
                if windows.is_empty() {
                    CFRetain(app_owned.0);
                    queue.push_back((CfOwned(app_owned.0), 0));
                } else {
                    for w in windows {
                        queue.push_back((w, 0));
                    }
                }

                let mut nodes = Vec::new();
                let mut counter = 1usize;
                while let Some((el_owned, depth)) = queue.pop_front() {
                    if nodes.len() >= max_nodes {
                        break;
                    }
                    let el = el_owned.0 as AXUIElementRef;
                    let role = ax_read_string_attr(el, kAXRoleAttribute).unwrap_or_default();
                    let name = ax_read_string_attr(el, kAXTitleAttribute)
                        .filter(|s| !s.is_empty())
                        .or_else(|| ax_read_string_attr(el, kAXDescriptionAttribute))
                        .unwrap_or_default();
                    let value = ax_read_value_preview(el);
                    let pos = ax_read_point(el).unwrap_or_default();
                    let sz = ax_read_size(el).unwrap_or_default();

                    nodes.push(UiNode {
                        id: format!("u{counter}"),
                        role,
                        name: name.chars().take(120).collect(),
                        value,
                        x: pos.x.round() as i32,
                        y: pos.y.round() as i32,
                        width: sz.width.round() as i32,
                        height: sz.height.round() as i32,
                        depth,
                        element_token: None,
                    });
                    counter += 1;

                    if depth < max_depth {
                        let children = ax_read_elements_array(el, kAXChildrenAttribute);
                        for child in children {
                            if nodes.len() + queue.len() >= max_nodes * 2 {
                                break;
                            }
                            queue.push_back((child, depth + 1));
                        }
                    }
                }

                Ok(nodes)
            }
        })
        .await?
    }

    async fn screenshot(
        &self,
        region: Option<ScreenshotRegion>,
        save_path: Option<PathBuf>,
        options: DesktopScreenshotOptions,
    ) -> Result<DesktopScreenshot> {
        tokio::task::spawn_blocking(move || {
            super::capture_screenshot_via_xcap(region, save_path, options)
        })
        .await?
    }

    async fn click(&self, req: ClickRequest) -> Result<String> {
        tokio::task::spawn_blocking(move || -> Result<String> {
            let pos = CGPoint { x: req.x, y: req.y };
            let (down_type, up_type, btn) = match req.button {
                MouseButton::Left => (
                    K_CG_EVENT_LEFT_MOUSE_DOWN,
                    K_CG_EVENT_LEFT_MOUSE_UP,
                    K_CG_MOUSE_BUTTON_LEFT,
                ),
                MouseButton::Right => (
                    K_CG_EVENT_RIGHT_MOUSE_DOWN,
                    K_CG_EVENT_RIGHT_MOUSE_UP,
                    K_CG_MOUSE_BUTTON_RIGHT,
                ),
                MouseButton::Middle => (
                    K_CG_EVENT_OTHER_MOUSE_DOWN,
                    K_CG_EVENT_OTHER_MOUSE_UP,
                    K_CG_MOUSE_BUTTON_CENTER,
                ),
            };

            if req.background {
                let (pid, app_name) =
                    resolve_target_pid(req.app.as_deref(), Some((req.x, req.y)))?;
                let clicks = if req.double_click { 2 } else { 1 };
                let mut used_ax = false;
                unsafe {
                    if AXIsProcessTrusted() {
                        let app_el = AXUIElementCreateApplication(pid as i32);
                        if !app_el.is_null() {
                            let _app_owned = CfOwned(app_el.cast());
                            let _ = AXUIElementSetMessagingTimeout(app_el, 1.0);
                            enable_manual_accessibility(app_el);
                            if let Some(el_owned) = find_matching_ax_element(
                                app_el,
                                req.target_node.as_ref(),
                                req.x,
                                req.y,
                            ) {
                                for _ in 0..clicks {
                                    if perform_ax_background_action(
                                        el_owned.0 as AXUIElementRef,
                                        req.button,
                                    ) {
                                        used_ax = true;
                                    }
                                }
                            }
                        }
                    }
                    if !used_ax {
                        for count in 1..=clicks {
                            let down = CGEventCreateMouseEvent(std::ptr::null(), down_type, pos, btn);
                            let up = CGEventCreateMouseEvent(std::ptr::null(), up_type, pos, btn);
                            if down.is_null() || up.is_null() {
                                if !down.is_null() {
                                    CFRelease(down);
                                }
                                if !up.is_null() {
                                    CFRelease(up);
                                }
                                bail!("Failed to create background CoreGraphics mouse click event");
                            }
                            CGEventSetIntegerValueField(
                                down,
                                K_CG_MOUSE_EVENT_CLICK_STATE,
                                count as i64,
                            );
                            CGEventSetIntegerValueField(
                                up,
                                K_CG_MOUSE_EVENT_CLICK_STATE,
                                count as i64,
                            );
                            CGEventPostToPid(pid as i32, down);
                            CGEventPostToPid(pid as i32, up);
                            CFRelease(down);
                            CFRelease(up);
                        }
                    }
                }
                let method = if used_ax { "AXPress" } else { "CGEventPostToPid" };
                return Ok(format!(
                    "Background-clicked {:?} button at ({:.1}, {:.1}) in '{}' (pid {}, via {}) without moving cursor or stealing focus",
                    req.button,
                    req.x,
                    req.y,
                    app_name,
                    pid,
                    method
                ));
            }

            unsafe {
                let move_ev =
                    CGEventCreateMouseEvent(std::ptr::null(), K_CG_EVENT_MOUSE_MOVED, pos, btn);
                if move_ev.is_null() {
                    bail!("Failed to create CoreGraphics mouse move event");
                }
                CGEventPost(K_CG_HID_EVENT_TAP, move_ev);
                CFRelease(move_ev);

                let clicks = if req.double_click { 2 } else { 1 };
                for count in 1..=clicks {
                    let down = CGEventCreateMouseEvent(std::ptr::null(), down_type, pos, btn);
                    let up = CGEventCreateMouseEvent(std::ptr::null(), up_type, pos, btn);
                    if down.is_null() || up.is_null() {
                        if !down.is_null() {
                            CFRelease(down);
                        }
                        if !up.is_null() {
                            CFRelease(up);
                        }
                        bail!("Failed to create CoreGraphics mouse click event");
                    }
                    CGEventSetIntegerValueField(down, K_CG_MOUSE_EVENT_CLICK_STATE, count);
                    CGEventSetIntegerValueField(up, K_CG_MOUSE_EVENT_CLICK_STATE, count);
                    CGEventPost(K_CG_HID_EVENT_TAP, down);
                    CGEventPost(K_CG_HID_EVENT_TAP, up);
                    CFRelease(down);
                    CFRelease(up);
                }
            }

            Ok(format!(
                "Clicked {:?} button at ({:.1}, {:.1}){}",
                req.button,
                req.x,
                req.y,
                if req.double_click { " (double)" } else { "" }
            ))
        })
        .await?
    }

    async fn type_text(&self, text: &str) -> Result<String> {
        self.type_text_with_options(text, None, None, false).await
    }

    async fn type_text_with_options(
        &self,
        text: &str,
        app: Option<&str>,
        target_node: Option<&UiNode>,
        background: bool,
    ) -> Result<String> {
        let owned_text = text.to_string();
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let char_count = text.chars().count();
        let app_opt = app.map(str::to_string);
        let node_opt = target_node.cloned();
        tokio::task::spawn_blocking(move || -> Result<String> {
            if background {
                let pt = node_opt
                    .as_ref()
                    .map(|n| (n.x as f64 + n.width as f64 / 2.0, n.y as f64 + n.height as f64 / 2.0));
                let (pid, app_name) = resolve_target_pid(app_opt.as_deref(), pt)?;
                unsafe {
                    if AXIsProcessTrusted() {
                        let app_el = AXUIElementCreateApplication(pid as i32);
                        if !app_el.is_null() {
                            let _app_owned = CfOwned(app_el.cast());
                            let _ = AXUIElementSetMessagingTimeout(app_el, 1.0);
                            enable_manual_accessibility(app_el);
                            let candidate = if let Some((cx, cy)) = pt {
                                find_matching_ax_element(app_el, node_opt.as_ref(), cx, cy)
                            } else {
                                ax_copy_attr(app_el, "AXFocusedUIElement")
                            };
                            if let Some(el_owned) = candidate {
                                let el = el_owned.0 as AXUIElementRef;
                                let role = ax_read_string_attr(el, kAXRoleAttribute).unwrap_or_default();
                                if matches!(
                                    role.as_str(),
                                    "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
                                ) {
                                    if let (Ok(val_key), Ok(val_cf)) =
                                        (cf_str(kAXValueAttribute), cf_str(&owned_text))
                                    {
                                        if AXUIElementSetAttributeValue(
                                            el,
                                            val_key.0.cast(),
                                            val_cf.0,
                                        ) == kAXErrorSuccess
                                        {
                                            return Ok(format!(
                                                "Background-typed {char_count} character(s) into '{}' (pid {}, via AXValue) without stealing focus",
                                                app_name, pid
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    for chunk in chunk_utf16_surrogate_safe(&utf16, 20) {
                        let down = CGEventCreateKeyboardEvent(std::ptr::null(), 0, true);
                        let up = CGEventCreateKeyboardEvent(std::ptr::null(), 0, false);
                        if down.is_null() || up.is_null() {
                            if !down.is_null() {
                                CFRelease(down);
                            }
                            if !up.is_null() {
                                CFRelease(up);
                            }
                            bail!("Failed to create background CoreGraphics keyboard event");
                        }
                        CGEventKeyboardSetUnicodeString(down, chunk.len(), chunk.as_ptr());
                        CGEventKeyboardSetUnicodeString(up, chunk.len(), chunk.as_ptr());
                        CGEventPostToPid(pid as i32, down);
                        CGEventPostToPid(pid as i32, up);
                        CFRelease(down);
                        CFRelease(up);
                        std::thread::sleep(std::time::Duration::from_millis(8));
                    }
                }
                return Ok(format!(
                    "Background-typed {char_count} character(s) to '{}' (pid {}, via CGEventPostToPid) without stealing focus",
                    app_name, pid
                ));
            }

            unsafe {
                for chunk in chunk_utf16_surrogate_safe(&utf16, 20) {
                    let down = CGEventCreateKeyboardEvent(std::ptr::null(), 0, true);
                    let up = CGEventCreateKeyboardEvent(std::ptr::null(), 0, false);
                    if down.is_null() || up.is_null() {
                        if !down.is_null() {
                            CFRelease(down);
                        }
                        if !up.is_null() {
                            CFRelease(up);
                        }
                        bail!("Failed to create CoreGraphics keyboard event");
                    }
                    CGEventKeyboardSetUnicodeString(down, chunk.len(), chunk.as_ptr());
                    CGEventKeyboardSetUnicodeString(up, chunk.len(), chunk.as_ptr());
                    CGEventPost(K_CG_HID_EVENT_TAP, down);
                    CGEventPost(K_CG_HID_EVENT_TAP, up);
                    CFRelease(down);
                    CFRelease(up);
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            }
            Ok(format!("Typed {char_count} character(s) via CoreGraphics"))
        })
        .await?
    }

    async fn hotkey(&self, keys: &[String]) -> Result<String> {
        self.hotkey_with_options(keys, None, false).await
    }

    async fn hotkey_with_options(
        &self,
        keys: &[String],
        app: Option<&str>,
        background: bool,
    ) -> Result<String> {
        let keys = keys.to_vec();
        let app_opt = app.map(str::to_string);
        tokio::task::spawn_blocking(move || -> Result<String> {
            let mut flags: u64 = 0;
            let mut primary_keycode: Option<u16> = None;

            for key in &keys {
                match key.trim().to_ascii_lowercase().as_str() {
                    "cmd" | "command" | "super" | "meta" | "win" => {
                        flags |= K_CG_EVENT_FLAG_MASK_COMMAND;
                    }
                    "shift" => flags |= K_CG_EVENT_FLAG_MASK_SHIFT,
                    "alt" | "option" | "opt" => flags |= K_CG_EVENT_FLAG_MASK_ALTERNATE,
                    "ctrl" | "control" => flags |= K_CG_EVENT_FLAG_MASK_CONTROL,
                    other => {
                        primary_keycode = Some(macos_keycode(other).ok_or_else(|| {
                            anyhow::anyhow!("Unsupported macOS key name '{key}'")
                        })?);
                    }
                }
            }

            let keycode = primary_keycode
                .ok_or_else(|| anyhow::anyhow!("hotkey requires at least one non-modifier key"))?;
            let bg_target = if background {
                Some(resolve_target_pid(app_opt.as_deref(), None)?)
            } else {
                None
            };
            unsafe {
                let down = CGEventCreateKeyboardEvent(std::ptr::null(), keycode, true);
                let up = CGEventCreateKeyboardEvent(std::ptr::null(), keycode, false);
                if down.is_null() || up.is_null() {
                    if !down.is_null() {
                        CFRelease(down);
                    }
                    if !up.is_null() {
                        CFRelease(up);
                    }
                    bail!("Failed to create CoreGraphics hotkey event");
                }
                CGEventSetFlags(down, flags);
                CGEventSetFlags(up, flags);
                if let Some((pid, app_name)) = bg_target {
                    CGEventPostToPid(pid as i32, down);
                    CGEventPostToPid(pid as i32, up);
                    CFRelease(down);
                    CFRelease(up);
                    return Ok(format!(
                        "Background-sent hotkey {} to '{}' (pid {}) without stealing focus",
                        keys.join("+"),
                        app_name,
                        pid
                    ));
                }
                CGEventPost(K_CG_HID_EVENT_TAP, down);
                CGEventPost(K_CG_HID_EVENT_TAP, up);
                CFRelease(down);
                CFRelease(up);
            }
            Ok(format!("Sent hotkey {}", keys.join("+")))
        })
        .await?
    }

    async fn hover(&self, req: HoverRequest) -> Result<String> {
        tokio::task::spawn_blocking(move || -> Result<String> {
            let pos = CGPoint { x: req.x, y: req.y };
            if req.background {
                let (pid, app_name) = resolve_target_pid(req.app.as_deref(), Some((req.x, req.y)))?;
                unsafe {
                    let ev = CGEventCreateMouseEvent(
                        std::ptr::null(),
                        K_CG_EVENT_MOUSE_MOVED,
                        pos,
                        K_CG_MOUSE_BUTTON_LEFT,
                    );
                    if ev.is_null() {
                        bail!("Failed to create background CoreGraphics mouse move event");
                    }
                    CGEventPostToPid(pid as i32, ev);
                    CFRelease(ev);
                }
                return Ok(format!(
                    "Background-hovered at ({:.1}, {:.1}) in '{}' (pid {})",
                    req.x, req.y, app_name, pid
                ));
            }
            unsafe {
                let ev = CGEventCreateMouseEvent(
                    std::ptr::null(),
                    K_CG_EVENT_MOUSE_MOVED,
                    pos,
                    K_CG_MOUSE_BUTTON_LEFT,
                );
                if ev.is_null() {
                    bail!("Failed to create CoreGraphics mouse move event");
                }
                CGEventPost(K_CG_HID_EVENT_TAP, ev);
                CFRelease(ev);
            }
            Ok(format!("Hovered at ({:.1}, {:.1})", req.x, req.y))
        })
        .await?
    }

    async fn scroll(&self, req: ScrollRequest) -> Result<String> {
        tokio::task::spawn_blocking(move || -> Result<String> {
            let wheel_y = (-req.delta_y.round()) as i32;
            let wheel_x = (-req.delta_x.round()) as i32;
            let pos = CGPoint { x: req.x, y: req.y };

            if req.background {
                let (pid, app_name) =
                    resolve_target_pid(req.app.as_deref(), Some((req.x, req.y)))?;
                unsafe {
                    let move_ev = CGEventCreateMouseEvent(
                        std::ptr::null(),
                        K_CG_EVENT_MOUSE_MOVED,
                        pos,
                        K_CG_MOUSE_BUTTON_LEFT,
                    );
                    if !move_ev.is_null() {
                        CGEventPostToPid(pid as i32, move_ev);
                        CFRelease(move_ev);
                    }
                    let wheel = CGEventCreateScrollWheelEvent2(
                        std::ptr::null(),
                        K_CG_SCROLL_EVENT_UNIT_PIXEL,
                        2,
                        wheel_y,
                        wheel_x,
                        0,
                    );
                    if wheel.is_null() {
                        bail!("Failed to create background CoreGraphics scroll wheel event");
                    }
                    CGEventPostToPid(pid as i32, wheel);
                    CFRelease(wheel);
                }
                return Ok(format!(
                    "Background-scrolled (dx={:.0}, dy={:.0}) at ({:.1}, {:.1}) in '{}' (pid {}) without stealing focus",
                    req.delta_x, req.delta_y, req.x, req.y, app_name, pid
                ));
            }

            unsafe {
                let move_ev = CGEventCreateMouseEvent(
                    std::ptr::null(),
                    K_CG_EVENT_MOUSE_MOVED,
                    pos,
                    K_CG_MOUSE_BUTTON_LEFT,
                );
                if !move_ev.is_null() {
                    CGEventPost(K_CG_HID_EVENT_TAP, move_ev);
                    CFRelease(move_ev);
                }
                let wheel = CGEventCreateScrollWheelEvent2(
                    std::ptr::null(),
                    K_CG_SCROLL_EVENT_UNIT_PIXEL,
                    2,
                    wheel_y,
                    wheel_x,
                    0,
                );
                if wheel.is_null() {
                    bail!("Failed to create CoreGraphics scroll wheel event");
                }
                CGEventPost(K_CG_HID_EVENT_TAP, wheel);
                CFRelease(wheel);
            }
            Ok(format!(
                "Scrolled (dx={:.0}, dy={:.0}) at ({:.1}, {:.1})",
                req.delta_x, req.delta_y, req.x, req.y
            ))
        })
        .await?
    }

    async fn drag(&self, req: DragRequest) -> Result<String> {
        tokio::task::spawn_blocking(move || -> Result<String> {
            let (down_type, drag_type, up_type, btn) = match req.button {
                MouseButton::Left => (
                    K_CG_EVENT_LEFT_MOUSE_DOWN,
                    K_CG_EVENT_LEFT_MOUSE_DRAGGED,
                    K_CG_EVENT_LEFT_MOUSE_UP,
                    K_CG_MOUSE_BUTTON_LEFT,
                ),
                MouseButton::Right => (
                    K_CG_EVENT_RIGHT_MOUSE_DOWN,
                    K_CG_EVENT_RIGHT_MOUSE_DRAGGED,
                    K_CG_EVENT_RIGHT_MOUSE_UP,
                    K_CG_MOUSE_BUTTON_RIGHT,
                ),
                MouseButton::Middle => (
                    K_CG_EVENT_OTHER_MOUSE_DOWN,
                    K_CG_EVENT_OTHER_MOUSE_DRAGGED,
                    K_CG_EVENT_OTHER_MOUSE_UP,
                    K_CG_MOUSE_BUTTON_CENTER,
                ),
            };
            let start = CGPoint {
                x: req.from_x,
                y: req.from_y,
            };
            let end = CGPoint {
                x: req.to_x,
                y: req.to_y,
            };
            unsafe {
                let mv =
                    CGEventCreateMouseEvent(std::ptr::null(), K_CG_EVENT_MOUSE_MOVED, start, btn);
                if !mv.is_null() {
                    CGEventPost(K_CG_HID_EVENT_TAP, mv);
                    CFRelease(mv);
                }
                let down = CGEventCreateMouseEvent(std::ptr::null(), down_type, start, btn);
                if down.is_null() {
                    bail!("Failed to create CoreGraphics drag mouseDown event");
                }
                CGEventPost(K_CG_HID_EVENT_TAP, down);
                CFRelease(down);
                std::thread::sleep(Duration::from_millis(12));

                let steps = 10usize;
                for i in 1..=steps {
                    let t = i as f64 / steps as f64;
                    let pt = CGPoint {
                        x: req.from_x + (req.to_x - req.from_x) * t,
                        y: req.from_y + (req.to_y - req.from_y) * t,
                    };
                    let dg = CGEventCreateMouseEvent(std::ptr::null(), drag_type, pt, btn);
                    if !dg.is_null() {
                        CGEventPost(K_CG_HID_EVENT_TAP, dg);
                        CFRelease(dg);
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }

                let up = CGEventCreateMouseEvent(std::ptr::null(), up_type, end, btn);
                if up.is_null() {
                    bail!("Failed to create CoreGraphics drag mouseUp event");
                }
                CGEventPost(K_CG_HID_EVENT_TAP, up);
                CFRelease(up);
            }
            Ok(format!(
                "Dragged {:?} from ({:.1}, {:.1}) to ({:.1}, {:.1})",
                req.button, req.from_x, req.from_y, req.to_x, req.to_y
            ))
        })
        .await?
    }

    async fn set_value(
        &self,
        text: &str,
        app: Option<&str>,
        target_node: Option<&UiNode>,
        background: bool,
    ) -> Result<ActuatorReceipt> {
        let owned_text = text.to_string();
        let app_opt = app.map(str::to_string);
        let node_opt = target_node.cloned();
        let token_opt = target_node.and_then(|n| n.element_token.clone());

        let ax_attempt = tokio::task::spawn_blocking(move || -> Option<ActuatorReceipt> {
            unsafe {
                if !AXIsProcessTrusted() {
                    return None;
                }
                let pt = node_opt.as_ref().map(|n| {
                    (
                        n.x as f64 + n.width as f64 / 2.0,
                        n.y as f64 + n.height as f64 / 2.0,
                    )
                });
                let (app_owned, resolved_label) =
                    if let Ok((pid, app_name)) = resolve_target_pid(app_opt.as_deref(), pt) {
                        let el = AXUIElementCreateApplication(pid as i32);
                        if el.is_null() {
                            return None;
                        }
                        (CfOwned(el.cast()), format!("{app_name} (pid {pid})"))
                    } else {
                        let sys = AXUIElementCreateSystemWide();
                        if sys.is_null() {
                            return None;
                        }
                        let _sys_owned = CfOwned(sys.cast());
                        let focused = ax_copy_attr(sys, "AXFocusedApplication")?;
                        if CFGetTypeID(focused.0) != AXUIElementGetTypeID() {
                            return None;
                        }
                        (focused, "focused-app".to_string())
                    };
                let app_el = app_owned.0 as AXUIElementRef;
                let _ = AXUIElementSetMessagingTimeout(app_el, 1.0);
                enable_manual_accessibility(app_el);
                let candidate = if let Some((cx, cy)) = pt {
                    find_matching_ax_element(app_el, node_opt.as_ref(), cx, cy)
                } else {
                    ax_copy_attr(app_el, "AXFocusedUIElement")
                }?;
                let el = candidate.0 as AXUIElementRef;
                let (Ok(val_key), Ok(val_cf)) = (cf_str(kAXValueAttribute), cf_str(&owned_text))
                else {
                    return None;
                };
                if AXUIElementSetAttributeValue(el, val_key.0.cast(), val_cf.0) != kAXErrorSuccess {
                    return None;
                }
                let readback = ax_read_value_preview(el);
                let status = match readback.as_deref() {
                    Some(rb) if rb == owned_text => ActuatorEffectStatus::Confirmed,
                    Some(_) => ActuatorEffectStatus::Partial,
                    None => ActuatorEffectStatus::Unverifiable,
                };
                Some(ActuatorReceipt {
                    status,
                    action: "set_value".into(),
                    app: app_opt,
                    element_token: token_opt,
                    readback_value: readback,
                    detail: format!(
                        "Set AXValue ({} chars) on {resolved_label} without stealing focus",
                        owned_text.chars().count()
                    ),
                })
            }
        })
        .await?;

        if let Some(receipt) = ax_attempt {
            return Ok(receipt);
        }

        let fallback_detail = self
            .type_text_with_options(text, app, target_node, background)
            .await?;
        Ok(ActuatorReceipt {
            status: ActuatorEffectStatus::Unverifiable,
            action: "set_value".into(),
            app: app.map(str::to_string),
            element_token: target_node.and_then(|n| n.element_token.clone()),
            readback_value: None,
            detail: fallback_detail,
        })
    }

    async fn invoke_menu(&self, path: &[String], app: Option<&str>) -> Result<ActuatorReceipt> {
        let menu_path: Vec<String> = path
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if menu_path.is_empty() {
            bail!("invoke_menu requires at least one menu segment");
        }
        let app_opt = app.map(str::to_string);
        tokio::task::spawn_blocking(move || -> Result<ActuatorReceipt> {
            if !unsafe { AXIsProcessTrusted() } {
                bail!("macOS Accessibility permission is required for invoke_menu");
            }
            unsafe {
                let (app_owned, app_label) = if let Ok((pid, app_name)) =
                    resolve_target_pid(app_opt.as_deref(), None)
                {
                    let el = AXUIElementCreateApplication(pid as i32);
                    if el.is_null() {
                        bail!("Failed to create AXUIElement for pid {pid}");
                    }
                    (CfOwned(el.cast()), format!("{app_name} (pid {pid})"))
                } else if let Some(ref missing) = app_opt {
                    bail!("No running macOS window matching '{missing}' for invoke_menu");
                } else {
                    let sys = AXUIElementCreateSystemWide();
                    if sys.is_null() {
                        bail!("Failed to create system-wide AXUIElement");
                    }
                    let _sys_owned = CfOwned(sys.cast());
                    let focused = ax_copy_attr(sys, "AXFocusedApplication")
                        .ok_or_else(|| anyhow::anyhow!("No focused application for invoke_menu"))?;
                    (focused, "focused-app".to_string())
                };
                let app_el = app_owned.0 as AXUIElementRef;
                let _ = AXUIElementSetMessagingTimeout(app_el, 1.5);
                enable_manual_accessibility(app_el);
                let mut cur_container = ax_copy_attr(app_el, "AXMenuBar").ok_or_else(|| {
                    anyhow::anyhow!("Application '{app_label}' does not expose an AXMenuBar")
                })?;

                let normalize_menu_label = |s: &str| -> String {
                    let normalized = s
                        .trim()
                        .trim_end_matches("...")
                        .trim_end_matches('…')
                        .trim()
                        .to_lowercase();
                    if normalized.is_empty() {
                        s.trim().to_lowercase()
                    } else {
                        normalized
                    }
                };

                for (idx, seg) in menu_path.iter().enumerate() {
                    let target_norm = normalize_menu_label(seg);
                    let mut candidates = ax_read_elements_array(
                        cur_container.0 as AXUIElementRef,
                        kAXChildrenAttribute,
                    );
                    if candidates.len() == 1 {
                        let first_el = candidates[0].0 as AXUIElementRef;
                        if ax_read_string_attr(first_el, kAXRoleAttribute).as_deref()
                            == Some("AXMenu")
                        {
                            candidates = ax_read_elements_array(first_el, kAXChildrenAttribute);
                        }
                    }
                    let mut exact_hit: Option<CfOwned> = None;
                    let mut fuzzy_hit: Option<CfOwned> = None;
                    for item in candidates {
                        let el = item.0 as AXUIElementRef;
                        let title = ax_read_string_attr(el, kAXTitleAttribute)
                            .filter(|s| !s.is_empty())
                            .or_else(|| ax_read_string_attr(el, kAXDescriptionAttribute))
                            .unwrap_or_default();
                        if title.trim().is_empty() {
                            continue;
                        }
                        let item_norm = normalize_menu_label(&title);
                        if item_norm == target_norm || title.trim().eq_ignore_ascii_case(seg) {
                            exact_hit = Some(item);
                            break;
                        } else if fuzzy_hit.is_none()
                            && !target_norm.is_empty()
                            && item_norm.starts_with(&target_norm)
                        {
                            fuzzy_hit = Some(item);
                        }
                    }
                    let matched = exact_hit.or(fuzzy_hit).ok_or_else(|| {
                        anyhow::anyhow!(
                            "Menu item '{}' not found in '{}' while traversing {}",
                            seg,
                            app_label,
                            menu_path.join(" > ")
                        )
                    })?;
                    let matched_el = matched.0 as AXUIElementRef;
                    if idx + 1 == menu_path.len() {
                        if let Some(enabled_cf) = ax_copy_attr(matched_el, "AXEnabled") {
                            if CFGetTypeID(enabled_cf.0) == CFBooleanGetTypeID()
                                && !CFBooleanGetValue(enabled_cf.0.cast())
                            {
                                return Ok(ActuatorReceipt {
                                    status: ActuatorEffectStatus::Refused,
                                    action: "invoke_menu".into(),
                                    app: app_opt,
                                    element_token: None,
                                    readback_value: None,
                                    detail: format!(
                                        "Menu item '{}' in '{}' is currently disabled",
                                        menu_path.join(" > "),
                                        app_label
                                    ),
                                });
                            }
                        }
                        let press_cf = cf_str("AXPress")?;
                        if AXUIElementPerformAction(matched_el, press_cf.0.cast())
                            != kAXErrorSuccess
                        {
                            bail!(
                                "AXPress failed on menu item '{}' in '{}'",
                                menu_path.join(" > "),
                                app_label
                            );
                        }
                        return Ok(ActuatorReceipt {
                            status: ActuatorEffectStatus::Confirmed,
                            action: "invoke_menu".into(),
                            app: app_opt,
                            element_token: None,
                            readback_value: None,
                            detail: format!(
                                "Invoked macOS AXMenuBar '{}' in {} without moving cursor",
                                menu_path.join(" > "),
                                app_label
                            ),
                        });
                    } else {
                        let mut sub_children =
                            ax_read_elements_array(matched_el, kAXChildrenAttribute);
                        if sub_children.is_empty() {
                            if let Ok(press_cf) = cf_str("AXPress") {
                                let _ = AXUIElementPerformAction(matched_el, press_cf.0.cast());
                            }
                            sub_children = ax_read_elements_array(matched_el, kAXChildrenAttribute);
                        }
                        if let Some(submenu) = sub_children.into_iter().next() {
                            cur_container = submenu;
                        } else {
                            cur_container = matched;
                        }
                    }
                }
                bail!("Menu traversal terminated unexpectedly")
            }
        })
        .await?
    }
}

fn macos_keycode(key: &str) -> Option<u16> {
    Some(match key {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "=" | "equal" => 24,
        "9" => 25,
        "7" => 26,
        "-" | "minus" => 27,
        "8" => 28,
        "0" => 29,
        "]" => 30,
        "o" => 31,
        "u" => 32,
        "[" => 33,
        "i" => 34,
        "p" => 35,
        "enter" | "return" => 36,
        "l" => 37,
        "j" => 38,
        "'" => 39,
        "k" => 40,
        ";" => 41,
        "\\" => 42,
        "," => 43,
        "/" => 44,
        "n" => 45,
        "m" => 46,
        "." => 47,
        "tab" => 48,
        "space" => 49,
        "`" => 50,
        "backspace" | "delete" => 51,
        "esc" | "escape" => 53,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        "home" => 115,
        "pageup" => 116,
        "forwarddelete" | "del" => 117,
        "end" => 119,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        _ => return None,
    })
}

fn is_utf16_high_surrogate(unit: u16) -> bool {
    (0xD800..=0xDBFF).contains(&unit)
}

fn is_utf16_low_surrogate(unit: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&unit)
}

pub(crate) fn chunk_utf16_surrogate_safe(units: &[u16], max_chunk: usize) -> Vec<&[u16]> {
    let cap = max_chunk.max(2);
    let mut chunks = Vec::new();
    let mut idx = 0usize;
    while idx < units.len() {
        let mut end = (idx + cap).min(units.len());
        if end < units.len()
            && end > idx + 1
            && is_utf16_high_surrogate(units[end - 1])
            && is_utf16_low_surrogate(units[end])
        {
            end -= 1;
        }
        chunks.push(&units[idx..end]);
        idx = end;
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::chunk_utf16_surrogate_safe;

    #[test]
    fn utf16_chunking_never_splits_surrogate_pair() {
        let mut text = "a".repeat(19);
        text.push('🚀'); // U+1F680 => surrogate pair at UTF-16 indices 19..21
        text.push('z');
        let units: Vec<u16> = text.encode_utf16().collect();
        let chunks = chunk_utf16_surrogate_safe(&units, 20);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].len(), 19);
        assert_eq!(String::from_utf16(chunks[0]).unwrap(), "a".repeat(19));
        assert_eq!(String::from_utf16(chunks[1]).unwrap(), "🚀z");
    }
}
