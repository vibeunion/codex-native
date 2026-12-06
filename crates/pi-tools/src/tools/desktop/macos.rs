use super::{
    ClickRequest, DesktopBackend, DesktopPermissionsReport, DesktopScreenshot,
    DesktopScreenshotOptions, MouseButton, PermissionItem, PermissionState, ScreenshotRegion,
    UiNode, WindowInfo,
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
const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;
const K_CG_EVENT_OTHER_MOUSE_UP: u32 = 26;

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
    fn CGEventSourceKeyState(state_id: u32, key: u16) -> bool;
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
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let char_count = text.chars().count();
        tokio::task::spawn_blocking(move || -> Result<String> {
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
        let keys = keys.to_vec();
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
                CGEventPost(K_CG_HID_EVENT_TAP, down);
                CGEventPost(K_CG_HID_EVENT_TAP, up);
                CFRelease(down);
                CFRelease(up);
            }
            Ok(format!("Sent hotkey {}", keys.join("+")))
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
