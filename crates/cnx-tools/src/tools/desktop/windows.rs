#![allow(clippy::upper_case_acronyms)] // Win32 FFI struct names mirror the Windows API.

use super::{
    normalize_absolute_mouse_coord, ActuatorEffectStatus, ActuatorReceipt, ClickRequest,
    DesktopBackend, DesktopPermissionsReport, DesktopScreenshot, DesktopScreenshotOptions,
    DragRequest, HoverRequest, MouseButton, PermissionItem, PermissionState, ScreenshotRegion,
    ScrollRequest, UiNode, WindowInfo,
};
use crate::tools::browser::discover_browser_binaries;
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Once;
use uiautomation::patterns::{UIExpandCollapsePattern, UIInvokePattern, UIValuePattern};
use uiautomation::types::Point as UiaPoint;
use uiautomation::{UIAutomation, UIElement};

const SM_XVIRTUALSCREEN: i32 = 76;
const SM_YVIRTUALSCREEN: i32 = 77;
const SM_CXVIRTUALSCREEN: i32 = 78;
const SM_CYVIRTUALSCREEN: i32 = 79;

const INPUT_MOUSE: u32 = 0;
const INPUT_KEYBOARD: u32 = 1;

const MOUSEEVENTF_MOVE: u32 = 0x0001;
const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
const MOUSEEVENTF_WHEEL: u32 = 0x0800;
const MOUSEEVENTF_HWHEEL: u32 = 0x1000;
const MOUSEEVENTF_VIRTUALDESK: u32 = 0x4000;
const MOUSEEVENTF_ABSOLUTE: u32 = 0x8000;

const KEYEVENTF_KEYUP: u32 = 0x0002;
const KEYEVENTF_UNICODE: u32 = 0x0004;

const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_ELEVATION_CLASS: u32 = 20;
const SW_RESTORE: i32 = 9;
const SW_SHOWNORMAL: i32 = 1;

#[repr(C)]
#[derive(Default)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct MOUSEINPUT {
    dx: i32,
    dy: i32,
    mouse_data: u32,
    dw_flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct KEYBDINPUT {
    w_vk: u16,
    w_scan: u16,
    dw_flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct HARDWAREINPUT {
    u_msg: u32,
    w_param_l: u16,
    w_param_h: u16,
}

#[repr(C)]
#[derive(Copy, Clone)]
union InputUnion {
    mi: MOUSEINPUT,
    ki: KEYBDINPUT,
    hi: HARDWAREINPUT,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct INPUT {
    r#type: u32,
    u: InputUnion,
}

#[repr(C)]
struct TOKEN_ELEVATION {
    token_is_elevated: u32,
}

type EnumWindowsProc = unsafe extern "system" fn(hwnd: isize, lparam: isize) -> i32;

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct POINT {
    x: i32,
    y: i32,
}

const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MBUTTONUP: u32 = 0x0208;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSEHWHEEL: u32 = 0x020E;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_MBUTTON: usize = 0x0010;

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(lp_enum_func: EnumWindowsProc, l_param: isize) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn GetWindowTextW(hwnd: isize, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn GetWindowTextLengthW(hwnd: isize) -> i32;
    fn GetWindowRect(hwnd: isize, lp_rect: *mut RECT) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn GetForegroundWindow() -> isize;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
    fn GetSystemMetrics(n_index: i32) -> i32;
    fn SendInput(c_inputs: u32, p_inputs: *const INPUT, cb_size: i32) -> u32;
    fn GetAsyncKeyState(v_key: i32) -> i16;
    fn WindowFromPoint(point: POINT) -> isize;
    fn ScreenToClient(hwnd: isize, lp_point: *mut POINT) -> i32;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
}

fn pack_lparam_point(x: i32, y: i32) -> isize {
    let lx = (x as i16 as u16) as usize;
    let ly = (y as i16 as u16) as usize;
    (lx | (ly << 16)) as isize
}

fn resolve_background_hwnd(
    app: Option<&str>,
    point: Option<(f64, f64)>,
) -> Result<(isize, String)> {
    ensure_per_monitor_dpi();
    let windows = enumerate_windows_with_handles();
    if let Some(needle_raw) = app.map(str::trim).filter(|s| !s.is_empty()) {
        let needle = needle_raw.to_ascii_lowercase();
        if let Some((top_hwnd, info)) = windows.into_iter().find(|(_, w)| {
            w.app.to_ascii_lowercase().contains(&needle)
                || w.title.to_ascii_lowercase().contains(&needle)
        }) {
            if !is_process_elevated() && is_pid_elevated_or_protected(info.pid) {
                bail!(
                    "Blocked by Windows UIPI: target window '{}' (pid {}) is elevated",
                    info.app,
                    info.pid
                );
            }
            if let Some((px, py)) = point {
                let pt = POINT {
                    x: px.round() as i32,
                    y: py.round() as i32,
                };
                let hit = unsafe { WindowFromPoint(pt) };
                if hit != 0 {
                    let mut hit_pid = 0u32;
                    unsafe { GetWindowThreadProcessId(hit, &mut hit_pid) };
                    if hit_pid == info.pid {
                        return Ok((hit, info.app));
                    }
                }
            }
            return Ok((top_hwnd, info.app));
        }
        bail!("No visible Windows window matching '{needle_raw}' for background action");
    }
    if let Some((px, py)) = point {
        let pt = POINT {
            x: px.round() as i32,
            y: py.round() as i32,
        };
        let hit = unsafe { WindowFromPoint(pt) };
        if hit != 0 {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hit, &mut pid) };
            if !is_process_elevated() && is_pid_elevated_or_protected(pid) {
                bail!("Blocked by Windows UIPI: target window (pid {pid}) is elevated");
            }
            let app_name =
                unsafe { process_name_for_pid(pid) }.unwrap_or_else(|| format!("pid:{pid}"));
            return Ok((hit, app_name));
        }
    }
    bail!("Windows background mode requires 'app' or a coordinate inside a visible window")
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
    fn CloseHandle(h_object: isize) -> i32;
    fn QueryFullProcessImageNameW(
        h_process: isize,
        dw_flags: u32,
        lp_exe_name: *mut u16,
        lpdw_size: *mut u32,
    ) -> i32;
    fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
    fn GetProcAddress(h_module: isize, lp_proc_name: *const i8) -> *const c_void;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(
        process_handle: isize,
        desired_access: u32,
        token_handle: *mut isize,
    ) -> i32;
    fn GetTokenInformation(
        token_handle: isize,
        token_information_class: u32,
        token_information: *mut c_void,
        token_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: isize,
        lp_operation: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show_cmd: i32,
    ) -> isize;
}

static DPI_INIT: Once = Once::new();

fn ensure_per_monitor_dpi() {
    DPI_INIT.call_once(|| unsafe {
        let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let module = GetModuleHandleW(user32.as_ptr());
        if module != 0 {
            let proc = GetProcAddress(module, c"SetProcessDpiAwarenessContext".as_ptr().cast());
            if !proc.is_null() {
                let func: extern "system" fn(isize) -> i32 = std::mem::transmute(proc);
                let _ = func(-4);
            }
        }
    });
}

fn is_process_elevated() -> bool {
    unsafe {
        let mut token: isize = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 || token == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION {
            token_is_elevated: 0,
        };
        let mut out_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut out_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.token_is_elevated != 0
    }
}

fn is_pid_elevated_or_protected(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle == 0 {
            return true;
        }
        let mut token: isize = 0;
        let token_ok = OpenProcessToken(handle, TOKEN_QUERY, &mut token);
        if token_ok == 0 || token == 0 {
            CloseHandle(handle);
            return true;
        }
        let mut elevation = TOKEN_ELEVATION {
            token_is_elevated: 0,
        };
        let mut out_len = 0u32;
        let info_ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut out_len,
        );
        CloseHandle(token);
        CloseHandle(handle);
        info_ok == 0 || elevation.token_is_elevated != 0
    }
}

fn ensure_uipi_allows_foreground_input() -> Result<()> {
    if is_process_elevated() {
        return Ok(());
    }
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd == 0 {
            return Ok(());
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != 0 && is_pid_elevated_or_protected(pid) {
            bail!(
                "Blocked by Windows UIPI: foreground window (pid {pid}) is running elevated/protected, while Codex Native is running as a standard user. Re-launch Codex Native as Administrator to automate elevated windows."
            );
        }
    }
    Ok(())
}

pub struct WindowsDesktopBackend;

pub fn check_permissions() -> DesktopPermissionsReport {
    ensure_per_monitor_dpi();
    let elevated = is_process_elevated();
    let browsers = discover_browser_binaries();
    let browser_detail_zh = if browsers.is_empty() {
        "未在默认目录检测到 Chrome/Edge，可设置 CODEX_BROWSER_PATH 或传入 executable_path。"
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
        "No Chrome/Edge found in default folders; set CODEX_BROWSER_PATH or pass executable_path."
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
        platform: "Windows".into(),
        abort_hotkey: super::abort_hotkey_label().into(),
        items: vec![
            PermissionItem {
                id: "uipi".into(),
                name_zh: "UI 特权隔离 (UIPI)".into(),
                name_en: "UI Privilege Isolation (UIPI)".into(),
                state: if elevated {
                    PermissionState::Granted
                } else {
                    PermissionState::Info
                },
                detail_zh: if elevated {
                    "当前以管理员权限运行：可向提权窗口发送键鼠与 UIA 控制。".into()
                } else {
                    "当前为标准用户权限：普通窗口可正常操作；若需控制以管理员运行的程序，请右键「以管理员身份运行」。".into()
                },
                detail_en: if elevated {
                    "Running elevated: can control standard and elevated windows.".into()
                } else {
                    "Running as standard user: standard apps work; run as Administrator to automate elevated apps.".into()
                },
                can_request: false,
                can_open_settings: true,
            },
            PermissionItem {
                id: "dpi".into(),
                name_zh: "Per-Monitor V2 DPI 感知".into(),
                name_en: "Per-Monitor V2 DPI Awareness".into(),
                state: PermissionState::Granted,
                detail_zh: "已启用虚拟桌面坐标归一化，支持多屏及高分屏缩放。".into(),
                detail_en: "Per-Monitor V2 DPI and virtual desktop coordinate mapping enabled."
                    .into(),
                can_request: false,
                can_open_settings: false,
            },
            PermissionItem {
                id: "uiautomation".into(),
                name_zh: "原生 COM UIAutomation & xcap 截屏".into(),
                name_en: "Native COM UIAutomation & xcap Capture".into(),
                state: PermissionState::Granted,
                detail_zh:
                    "已启用原生 COM IUIAutomation 控件树、xcap 零子进程截屏与 Win32 SendInput。"
                        .into(),
                detail_en:
                    "Native COM IUIAutomation, xcap screenshot capture, and Win32 SendInput ready."
                        .into(),
                can_request: false,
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
    if permission_id == "cua_driver" {
        super::request_cua_driver_permission()?;
    }
    Ok(check_permissions())
}

pub fn open_permission_settings(permission_id: &str) -> Result<()> {
    let uri = match permission_id {
        "uipi" => "ms-settings:developers",
        _ => "ms-settings:privacy",
    };
    shell_execute_open(uri, None)?;
    Ok(())
}

pub fn is_global_abort_hotkey_pressed() -> bool {
    unsafe {
        (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0
            && (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0
            && (GetAsyncKeyState(0x1B) as u16 & 0x8000) != 0
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn shell_execute_open(file: &str, params: Option<&str>) -> Result<()> {
    let verb = to_wide("open");
    let file_w = to_wide(file);
    let params_w = params.map(to_wide);
    let params_ptr = params_w.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
    let ret = unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            file_w.as_ptr(),
            params_ptr,
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if ret <= 32 {
        bail!("ShellExecuteW failed to open '{file}' (code {ret})");
    }
    Ok(())
}

struct WindowCollectState {
    foreground: isize,
    items: Vec<(isize, WindowInfo)>,
}

unsafe fn read_hwnd_title(hwnd: isize) -> Option<String> {
    if hwnd == 0 {
        return None;
    }
    let title_len = GetWindowTextLengthW(hwnd);
    if title_len <= 0 {
        return None;
    }
    let mut title_buf = vec![0u16; (title_len as usize) + 1];
    let read_len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
    if read_len <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&title_buf[..read_len as usize]))
}

unsafe extern "system" fn collect_window_proc(hwnd: isize, lparam: isize) -> i32 {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let Some(title) = read_hwnd_title(hwnd) else {
        return 1;
    };

    let mut rect = RECT::default();
    let _ = GetWindowRect(hwnd, &mut rect);

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let app = process_name_for_pid(pid).unwrap_or_else(|| format!("pid:{pid}"));

    let state = &mut *(lparam as *mut WindowCollectState);
    state.items.push((
        hwnd,
        WindowInfo {
            app,
            title,
            pid,
            x: rect.left,
            y: rect.top,
            width: (rect.right - rect.left).max(0),
            height: (rect.bottom - rect.top).max(0),
            is_focused: hwnd == state.foreground,
        },
    ));
    1
}

unsafe fn process_name_for_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle == 0 {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(handle);
    if ok == 0 || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    std::path::Path::new(&full)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
}

fn enumerate_windows_with_handles() -> Vec<(isize, WindowInfo)> {
    ensure_per_monitor_dpi();
    let mut state = WindowCollectState {
        foreground: unsafe { GetForegroundWindow() },
        items: Vec::new(),
    };
    unsafe {
        EnumWindows(
            collect_window_proc,
            (&mut state as *mut WindowCollectState) as isize,
        );
    }
    state.items
}

#[async_trait]
impl DesktopBackend for WindowsDesktopBackend {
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
        tokio::task::spawn_blocking(|| {
            Ok(enumerate_windows_with_handles()
                .into_iter()
                .map(|(_, info)| info)
                .collect())
        })
        .await?
    }

    async fn focus_app(&self, app: &str) -> Result<String> {
        let needle = app.trim().to_ascii_lowercase();
        if needle.is_empty() {
            bail!("app name or window title must not be empty");
        }
        tokio::task::spawn_blocking(move || -> Result<String> {
            let windows = enumerate_windows_with_handles();
            let target = windows
                .into_iter()
                .find(|(_, w)| {
                    w.app.to_ascii_lowercase().contains(&needle)
                        || w.title.to_ascii_lowercase().contains(&needle)
                })
                .ok_or_else(|| anyhow::anyhow!("No visible window matching '{needle}'"))?;
            unsafe {
                ShowWindow(target.0, SW_RESTORE);
                SetForegroundWindow(target.0);
            }
            Ok(format!(
                "Focused window '{}' ({})",
                target.1.title, target.1.app
            ))
        })
        .await?
    }

    async fn launch_app(&self, app: &str, args: &[String]) -> Result<String> {
        let target = app.trim().to_string();
        if target.is_empty() {
            bail!("app name or path must not be empty");
        }
        let joined_args = if args.is_empty() {
            None
        } else {
            Some(
                args.iter()
                    .map(|a| {
                        if a.contains(' ') || a.contains('"') {
                            format!("\"{}\"", a.replace('"', "\\\""))
                        } else {
                            a.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        };
        tokio::task::spawn_blocking(move || -> Result<String> {
            shell_execute_open(&target, joined_args.as_deref())?;
            Ok(format!("Launched '{target}'"))
        })
        .await?
    }

    async fn ui_tree(
        &self,
        app: Option<&str>,
        max_depth: usize,
        max_nodes: usize,
    ) -> Result<Vec<UiNode>> {
        let target_app = app
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let max_depth = max_depth.clamp(1, 10);
        let max_nodes = max_nodes.clamp(1, 300);

        tokio::task::spawn_blocking(move || -> Result<Vec<UiNode>> {
            ensure_per_monitor_dpi();
            let automation =
                UIAutomation::new().context("Failed to initialize Windows COM UIAutomation")?;
            let walker = automation
                .get_control_view_walker()
                .context("Failed to create UIAutomation control view walker")?;
            let root = automation
                .get_root_element()
                .context("Failed to acquire UIAutomation root element")?;

            let (fg_pid, fg_title) = if target_app.is_none() {
                let fg_hwnd = unsafe { GetForegroundWindow() };
                let mut pid = 0u32;
                if fg_hwnd != 0 {
                    unsafe { GetWindowThreadProcessId(fg_hwnd, &mut pid) };
                }
                let title = unsafe { read_hwnd_title(fg_hwnd) }.unwrap_or_default();
                (pid, title)
            } else {
                (0, String::new())
            };

            let mut target_window: Option<UIElement> = None;
            let mut fg_pid_fallback: Option<UIElement> = None;
            let mut non_shell_fallback: Option<UIElement> = None;
            let mut any_named_fallback: Option<UIElement> = None;
            let mut child = walker.get_first_child(&root).ok();
            while let Some(el) = child {
                let next = walker.get_next_sibling(&el).ok();
                let name = el.get_name().unwrap_or_default();
                let pid = el.get_process_id().unwrap_or(0);
                let proc_name = unsafe { process_name_for_pid(pid) }.unwrap_or_default();
                match &target_app {
                    Some(needle)
                        if name.to_ascii_lowercase().contains(needle)
                            || proc_name.to_ascii_lowercase().contains(needle) =>
                    {
                        target_window = Some(el);
                        break;
                    }
                    Some(_) => {}
                    None => {
                        if fg_pid > 0 && pid == fg_pid {
                            if !fg_title.is_empty() && name == fg_title {
                                target_window = Some(el);
                                break;
                            }
                            if fg_pid_fallback.is_none() || !name.trim().is_empty() {
                                fg_pid_fallback = Some(el);
                                child = next;
                                continue;
                            }
                        }
                        if !name.trim().is_empty() {
                            let is_shell_bar = proc_name.eq_ignore_ascii_case("explorer")
                                && (name.eq_ignore_ascii_case("taskbar")
                                    || name.contains("任务栏"));
                            if !is_shell_bar && non_shell_fallback.is_none() {
                                non_shell_fallback = Some(el);
                            } else if any_named_fallback.is_none() {
                                any_named_fallback = Some(el);
                            }
                        }
                    }
                }
                child = next;
            }
            if target_window.is_none() && target_app.is_none() {
                target_window = fg_pid_fallback
                    .or(non_shell_fallback)
                    .or(any_named_fallback);
            }

            let Some(window_el) = target_window else {
                return Ok(Vec::new());
            };

            let mut queue: VecDeque<(UIElement, usize)> = VecDeque::new();
            queue.push_back((window_el, 0));
            let mut nodes = Vec::new();
            let mut counter = 1usize;

            while let Some((el, depth)) = queue.pop_front() {
                if nodes.len() >= max_nodes {
                    break;
                }
                let role = el
                    .get_control_type()
                    .map(|ct| format!("{ct:?}"))
                    .unwrap_or_else(|_| "Unknown".into());
                let name: String = el
                    .get_name()
                    .unwrap_or_default()
                    .chars()
                    .take(120)
                    .collect();
                let rect = el.get_bounding_rectangle().ok();
                let (x, y, width, height) = match rect {
                    Some(r) => (
                        r.get_left(),
                        r.get_top(),
                        r.get_width().max(0),
                        r.get_height().max(0),
                    ),
                    None => (0, 0, 0, 0),
                };
                let value = el
                    .get_pattern::<UIValuePattern>()
                    .ok()
                    .and_then(|vp| vp.get_value().ok())
                    .map(|v| v.chars().take(120).collect());

                nodes.push(UiNode {
                    id: format!("u{counter}"),
                    role,
                    name,
                    value,
                    x,
                    y,
                    width,
                    height,
                    depth,
                    element_token: None,
                });
                counter += 1;

                if depth < max_depth {
                    let mut sub = walker.get_first_child(&el).ok();
                    while let Some(sub_el) = sub {
                        if nodes.len() + queue.len() >= max_nodes * 2 {
                            break;
                        }
                        let next = walker.get_next_sibling(&sub_el).ok();
                        queue.push_back((sub_el, depth + 1));
                        sub = next;
                    }
                }
            }

            Ok(nodes)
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
            ensure_per_monitor_dpi();
            if req.background {
                let (hwnd, app_name) =
                    resolve_background_hwnd(req.app.as_deref(), Some((req.x, req.y)))?;
                let mut client_pt = POINT {
                    x: req.x.round() as i32,
                    y: req.y.round() as i32,
                };
                unsafe { ScreenToClient(hwnd, &mut client_pt) };
                let lparam = pack_lparam_point(client_pt.x, client_pt.y);
                let (down_msg, up_msg, mk) = match req.button {
                    MouseButton::Left => (WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON),
                    MouseButton::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, MK_RBUTTON),
                    MouseButton::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, MK_MBUTTON),
                };
                unsafe {
                    let _ = PostMessageW(hwnd, WM_MOUSEMOVE, 0, lparam);
                    let _ = PostMessageW(hwnd, down_msg, mk, lparam);
                    let _ = PostMessageW(hwnd, up_msg, 0, lparam);
                    if req.double_click && req.button == MouseButton::Left {
                        let _ = PostMessageW(hwnd, WM_LBUTTONDBLCLK, mk, lparam);
                        let _ = PostMessageW(hwnd, WM_LBUTTONUP, 0, lparam);
                    }
                }
                return Ok(format!(
                    "Background-clicked {:?} button at ({:.1}, {:.1}) in '{}' via PostMessageW without stealing focus",
                    req.button, req.x, req.y, app_name
                ));
            }

            ensure_uipi_allows_foreground_input()?;
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            let dx = normalize_absolute_mouse_coord(req.x.round() as i32, vx, vw)?;
            let dy = normalize_absolute_mouse_coord(req.y.round() as i32, vy, vh)?;

            let (down_flag, up_flag) = match req.button {
                MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
            };

            let mut inputs = vec![mouse_input(
                dx,
                dy,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            )];
            let clicks = if req.double_click { 2 } else { 1 };
            for _ in 0..clicks {
                inputs.push(mouse_input(
                    dx,
                    dy,
                    down_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ));
                inputs.push(mouse_input(
                    dx,
                    dy,
                    up_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ));
            }
            send_inputs(&inputs)?;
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
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let char_count = text.chars().count();
        let app_opt = app.map(str::to_string);
        let pt = target_node.map(|n| {
            (
                n.x as f64 + n.width as f64 / 2.0,
                n.y as f64 + n.height as f64 / 2.0,
            )
        });
        tokio::task::spawn_blocking(move || -> Result<String> {
            if background {
                let (hwnd, app_name) = resolve_background_hwnd(app_opt.as_deref(), pt)?;
                unsafe {
                    for unit in utf16 {
                        let _ = PostMessageW(hwnd, WM_CHAR, unit as usize, 1);
                    }
                }
                return Ok(format!(
                    "Background-typed {char_count} character(s) into '{}' via WM_CHAR without stealing focus",
                    app_name
                ));
            }
            ensure_uipi_allows_foreground_input()?;
            let mut inputs = Vec::with_capacity(utf16.len() * 2);
            for unit in utf16 {
                inputs.push(unicode_key_input(unit, 0));
                inputs.push(unicode_key_input(unit, KEYEVENTF_KEYUP));
            }
            if !inputs.is_empty() {
                send_inputs(&inputs)?;
            }
            Ok(format!(
                "Typed {char_count} character(s) via Win32 SendInput"
            ))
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
            let mut vks = Vec::with_capacity(keys.len());
            for key in &keys {
                let vk = windows_vk(key)
                    .ok_or_else(|| anyhow::anyhow!("Unsupported Windows virtual key '{key}'"))?;
                vks.push(vk);
            }
            if vks.is_empty() {
                bail!("hotkey requires at least one key");
            }
            if background {
                let (hwnd, app_name) = resolve_background_hwnd(app_opt.as_deref(), None)?;
                let has_alt = vks.contains(&0x12) && !vks.contains(&0x11);
                let down_msg = if has_alt { WM_SYSKEYDOWN } else { WM_KEYDOWN };
                let up_msg = if has_alt { WM_SYSKEYUP } else { WM_KEYUP };
                let down_lparam: isize = if has_alt { (1 << 29) | 1 } else { 1 };
                let up_lparam: isize = ((1usize << 30) | (1usize << 31) | 1) as isize;
                unsafe {
                    for &vk in &vks {
                        let _ = PostMessageW(hwnd, down_msg, vk as usize, down_lparam);
                    }
                    for &vk in vks.iter().rev() {
                        let _ = PostMessageW(hwnd, up_msg, vk as usize, up_lparam);
                    }
                }
                return Ok(format!(
                    "Background-sent hotkey {} to '{}' via PostMessageW without stealing focus",
                    keys.join("+"),
                    app_name
                ));
            }
            ensure_uipi_allows_foreground_input()?;
            let mut inputs = Vec::with_capacity(vks.len() * 2);
            for &vk in &vks {
                inputs.push(vk_input(vk, 0));
            }
            for &vk in vks.iter().rev() {
                inputs.push(vk_input(vk, KEYEVENTF_KEYUP));
            }
            send_inputs(&inputs)?;
            Ok(format!("Sent hotkey {}", keys.join("+")))
        })
        .await?
    }

    async fn hover(&self, req: HoverRequest) -> Result<String> {
        tokio::task::spawn_blocking(move || -> Result<String> {
            ensure_per_monitor_dpi();
            if req.background {
                let (hwnd, app_name) =
                    resolve_background_hwnd(req.app.as_deref(), Some((req.x, req.y)))?;
                let mut client_pt = POINT {
                    x: req.x.round() as i32,
                    y: req.y.round() as i32,
                };
                unsafe {
                    ScreenToClient(hwnd, &mut client_pt);
                    let _ = PostMessageW(
                        hwnd,
                        WM_MOUSEMOVE,
                        0,
                        pack_lparam_point(client_pt.x, client_pt.y),
                    );
                }
                return Ok(format!(
                    "Background-hovered at ({:.1}, {:.1}) in '{}' without stealing focus",
                    req.x, req.y, app_name
                ));
            }
            ensure_uipi_allows_foreground_input()?;
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            let dx = normalize_absolute_mouse_coord(req.x.round() as i32, vx, vw)?;
            let dy = normalize_absolute_mouse_coord(req.y.round() as i32, vy, vh)?;
            send_inputs(&[mouse_input(
                dx,
                dy,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            )])?;
            Ok(format!("Hovered at ({:.1}, {:.1})", req.x, req.y))
        })
        .await?
    }

    async fn scroll(&self, req: ScrollRequest) -> Result<String> {
        tokio::task::spawn_blocking(move || -> Result<String> {
            ensure_per_monitor_dpi();
            if req.background {
                let (hwnd, app_name) =
                    resolve_background_hwnd(req.app.as_deref(), Some((req.x, req.y)))?;
                let lparam = pack_lparam_point(req.x.round() as i32, req.y.round() as i32);
                let wheel_y = (-req.delta_y.round()) as i16;
                if wheel_y != 0 {
                    let wparam = (wheel_y as u16 as usize) << 16;
                    unsafe {
                        let _ = PostMessageW(hwnd, WM_MOUSEWHEEL, wparam, lparam);
                    };
                }
                let wheel_x = req.delta_x.round() as i16;
                if wheel_x != 0 {
                    let wparam = (wheel_x as u16 as usize) << 16;
                    unsafe {
                        let _ = PostMessageW(hwnd, WM_MOUSEHWHEEL, wparam, lparam);
                    };
                }
                return Ok(format!(
                    "Background-scrolled (dx={:.0}, dy={:.0}) at ({:.1}, {:.1}) in '{}' without stealing focus",
                    req.delta_x, req.delta_y, req.x, req.y, app_name
                ));
            }
            ensure_uipi_allows_foreground_input()?;
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            let dx = normalize_absolute_mouse_coord(req.x.round() as i32, vx, vw)?;
            let dy = normalize_absolute_mouse_coord(req.y.round() as i32, vy, vh)?;
            let mut inputs = vec![mouse_input(
                dx,
                dy,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            )];
            let wheel_y = (-req.delta_y.round()) as i32;
            if wheel_y != 0 {
                inputs.push(mouse_wheel_input(dx, dy, wheel_y as u32, MOUSEEVENTF_WHEEL));
            }
            let wheel_x = req.delta_x.round() as i32;
            if wheel_x != 0 {
                inputs.push(mouse_wheel_input(
                    dx,
                    dy,
                    wheel_x as u32,
                    MOUSEEVENTF_HWHEEL,
                ));
            }
            send_inputs(&inputs)?;
            Ok(format!(
                "Scrolled (dx={:.0}, dy={:.0}) at ({:.1}, {:.1})",
                req.delta_x, req.delta_y, req.x, req.y
            ))
        })
        .await?
    }

    async fn drag(&self, req: DragRequest) -> Result<String> {
        tokio::task::spawn_blocking(move || -> Result<String> {
            ensure_per_monitor_dpi();
            ensure_uipi_allows_foreground_input()?;
            let (vx, vy, vw, vh) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            let sx = normalize_absolute_mouse_coord(req.from_x.round() as i32, vx, vw)?;
            let sy = normalize_absolute_mouse_coord(req.from_y.round() as i32, vy, vh)?;
            let ex = normalize_absolute_mouse_coord(req.to_x.round() as i32, vx, vw)?;
            let ey = normalize_absolute_mouse_coord(req.to_y.round() as i32, vy, vh)?;
            let (down_flag, up_flag) = match req.button {
                MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
            };
            send_inputs(&[
                mouse_input(
                    sx,
                    sy,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ),
                mouse_input(
                    sx,
                    sy,
                    down_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ),
            ])?;
            for i in 1..=10 {
                let t = i as f64 / 10.0;
                let mx = sx + ((ex - sx) as f64 * t).round() as i32;
                let my = sy + ((ey - sy) as f64 * t).round() as i32;
                send_inputs(&[mouse_input(
                    mx,
                    my,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                )])?;
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            send_inputs(&[mouse_input(
                ex,
                ey,
                up_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            )])?;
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

        let uia_attempt = tokio::task::spawn_blocking(move || -> Option<ActuatorReceipt> {
            ensure_per_monitor_dpi();
            let automation = UIAutomation::new().ok()?;
            let el = if let Some(ref node) = node_opt {
                let cx = node.x + node.width / 2;
                let cy = node.y + node.height / 2;
                automation.element_from_point(UiaPoint::new(cx, cy)).ok()?
            } else {
                automation.get_focused_element().ok()?
            };
            let vp = el.get_pattern::<UIValuePattern>().ok()?;
            vp.set_value(&owned_text).ok()?;
            let readback = vp.get_value().ok();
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
                    "Set UIValuePattern ({} chars) via Windows COM UIAutomation",
                    owned_text.chars().count()
                ),
            })
        })
        .await?;

        if let Some(receipt) = uia_attempt {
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
            ensure_per_monitor_dpi();
            let automation =
                UIAutomation::new().context("Failed to initialize Windows COM UIAutomation")?;
            let walker = automation
                .get_control_view_walker()
                .context("Failed to create UIAutomation walker")?;
            let root = automation
                .get_root_element()
                .context("Failed to acquire UIAutomation root")?;

            let mut target_win: Option<UIElement> = None;
            let mut child = walker.get_first_child(&root).ok();
            let needle_opt = app_opt
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty());
            let fg_hwnd = unsafe { GetForegroundWindow() };
            let mut fg_pid = 0u32;
            if fg_hwnd != 0 {
                unsafe { GetWindowThreadProcessId(fg_hwnd, &mut fg_pid) };
            }
            while let Some(el) = child {
                let next = walker.get_next_sibling(&el).ok();
                let pid = el.get_process_id().unwrap_or(0);
                let title = el.get_name().unwrap_or_default();
                let proc_name = unsafe { process_name_for_pid(pid) }.unwrap_or_default();
                if let Some(ref needle) = needle_opt {
                    if title.to_ascii_lowercase().contains(needle)
                        || proc_name.to_ascii_lowercase().contains(needle)
                    {
                        target_win = Some(el);
                        break;
                    }
                } else if fg_pid > 0 && pid == fg_pid {
                    target_win = Some(el);
                    break;
                }
                child = next;
            }
            let scope_root = target_win.ok_or_else(|| {
                anyhow::anyhow!(
                    "Target Windows window not found for invoke_menu (app={:?})",
                    app_opt
                )
            })?;

            let normalize_label = |s: &str| -> String {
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

            let mut search_anchor = scope_root.clone();
            for (idx, seg) in menu_path.iter().enumerate() {
                let target_norm = normalize_label(seg);
                let find_in_subtree = |start: &UIElement| -> Option<UIElement> {
                    let mut q = VecDeque::new();
                    q.push_back((start.clone(), 0usize));
                    let mut visited = 0usize;
                    let mut fuzzy: Option<UIElement> = None;
                    while let Some((node, depth)) = q.pop_front() {
                        if visited >= 240 {
                            break;
                        }
                        visited += 1;
                        if depth > 0 {
                            let nm = node.get_name().unwrap_or_default();
                            if !nm.trim().is_empty() {
                                let norm = normalize_label(&nm);
                                if norm == target_norm || nm.trim().eq_ignore_ascii_case(seg) {
                                    return Some(node);
                                } else if fuzzy.is_none()
                                    && !target_norm.is_empty()
                                    && norm.starts_with(&target_norm)
                                {
                                    fuzzy = Some(node.clone());
                                }
                            }
                        }
                        if depth < 5 {
                            let mut sub = walker.get_first_child(&node).ok();
                            while let Some(s_el) = sub {
                                let nxt = walker.get_next_sibling(&s_el).ok();
                                q.push_back((s_el, depth + 1));
                                sub = nxt;
                            }
                        }
                    }
                    fuzzy
                };

                let hit = find_in_subtree(&search_anchor)
                    .or_else(|| find_in_subtree(&scope_root))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Windows UIAutomation menu item '{}' not found in path {}",
                            seg,
                            menu_path.join(" > ")
                        )
                    })?;

                if idx + 1 == menu_path.len() {
                    if let Ok(inv) = hit.get_pattern::<UIInvokePattern>() {
                        inv.invoke().context("UIInvokePattern::invoke failed")?;
                    } else if let Ok(ec) = hit.get_pattern::<UIExpandCollapsePattern>() {
                        ec.expand()
                            .context("UIExpandCollapsePattern::expand failed")?;
                    } else {
                        bail!(
                            "Menu item '{}' does not support Invoke or ExpandCollapse pattern",
                            seg
                        );
                    }
                    return Ok(ActuatorReceipt {
                        status: ActuatorEffectStatus::Confirmed,
                        action: "invoke_menu".into(),
                        app: app_opt,
                        element_token: None,
                        readback_value: None,
                        detail: format!(
                            "Invoked Windows UIAutomation menu '{}' without moving cursor",
                            menu_path.join(" > ")
                        ),
                    });
                } else {
                    if let Ok(ec) = hit.get_pattern::<UIExpandCollapsePattern>() {
                        let _ = ec.expand();
                    } else if let Ok(inv) = hit.get_pattern::<UIInvokePattern>() {
                        let _ = inv.invoke();
                    }
                    std::thread::sleep(std::time::Duration::from_millis(45));
                    search_anchor = hit;
                }
            }
            bail!("Menu traversal terminated unexpectedly")
        })
        .await?
    }
}

fn mouse_wheel_input(dx: i32, dy: i32, wheel_data: u32, wheel_flag: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        u: InputUnion {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouse_data: wheel_data,
                dw_flags: wheel_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dw_extra_info: 0,
            },
        },
    }
}

fn mouse_input(dx: i32, dy: i32, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        u: InputUnion {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouse_data: 0,
                dw_flags: flags,
                time: 0,
                dw_extra_info: 0,
            },
        },
    }
}

fn unicode_key_input(unit: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        u: InputUnion {
            ki: KEYBDINPUT {
                w_vk: 0,
                w_scan: unit,
                dw_flags: KEYEVENTF_UNICODE | flags,
                time: 0,
                dw_extra_info: 0,
            },
        },
    }
}

fn vk_input(vk: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        u: InputUnion {
            ki: KEYBDINPUT {
                w_vk: vk,
                w_scan: 0,
                dw_flags: flags,
                time: 0,
                dw_extra_info: 0,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) -> Result<()> {
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        bail!(
            "Win32 SendInput injected {} of {} events (UIPI or desktop lock may block input)",
            sent,
            inputs.len()
        );
    }
    Ok(())
}

fn windows_vk(key: &str) -> Option<u16> {
    let lower = key.trim().to_ascii_lowercase();
    if lower.len() == 1 {
        let ch = lower.bytes().next().unwrap();
        if ch.is_ascii_alphanumeric() {
            return Some(ch.to_ascii_uppercase() as u16);
        }
    }
    Some(match lower.as_str() {
        "ctrl" | "control" => 0x11,
        "alt" | "option" | "opt" => 0x12,
        "shift" => 0x10,
        "win" | "super" | "meta" | "cmd" | "command" => 0x5B,
        "backspace" => 0x08,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "space" => 0x20,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "del" | "delete" => 0x2E,
        "f1" => 0x70,
        "f2" => 0x71,
        "f3" => 0x72,
        "f4" => 0x73,
        "f5" => 0x74,
        "f6" => 0x75,
        "f7" => 0x76,
        "f8" => 0x77,
        "f9" => 0x78,
        "f10" => 0x79,
        "f11" => 0x7A,
        "f12" => 0x7B,
        _ => return None,
    })
}
