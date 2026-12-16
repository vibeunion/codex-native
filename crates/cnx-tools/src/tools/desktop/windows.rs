use super::{
    normalize_absolute_mouse_coord, ClickRequest, DesktopBackend, DesktopPermissionsReport,
    DesktopScreenshot, DesktopScreenshotOptions, DragRequest, HoverRequest, MouseButton,
    PermissionItem, PermissionState, ScreenshotRegion, ScrollRequest, UiNode, WindowInfo,
};
use crate::tools::browser::discover_browser_binaries;
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Once;
use uiautomation::patterns::UIValuePattern;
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
            let proc = GetProcAddress(module, b"SetProcessDpiAwarenessContext\0".as_ptr().cast());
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
        ],
    }
}

pub fn request_permission(_permission_id: &str) -> Result<DesktopPermissionsReport> {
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

unsafe extern "system" fn collect_window_proc(hwnd: isize, lparam: isize) -> i32 {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let title_len = GetWindowTextLengthW(hwnd);
    if title_len <= 0 {
        return 1;
    }
    let mut title_buf = vec![0u16; (title_len as usize) + 1];
    let read_len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
    if read_len <= 0 {
        return 1;
    }
    let title = String::from_utf16_lossy(&title_buf[..read_len as usize]);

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

            let mut target_window: Option<UIElement> = None;
            let mut child = walker.get_first_child(&root).ok();
            while let Some(el) = child {
                let name = el.get_name().unwrap_or_default();
                let pid = el.get_process_id().unwrap_or(0) as u32;
                let proc_name = unsafe { process_name_for_pid(pid) }.unwrap_or_default();
                let matched = match &target_app {
                    Some(needle) => {
                        name.to_ascii_lowercase().contains(needle)
                            || proc_name.to_ascii_lowercase().contains(needle)
                    }
                    None => !name.trim().is_empty(),
                };
                if matched {
                    target_window = Some(el);
                    break;
                }
                child = walker.get_next_sibling(&el).ok();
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
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let char_count = text.chars().count();
        tokio::task::spawn_blocking(move || -> Result<String> {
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
        let keys = keys.to_vec();
        tokio::task::spawn_blocking(move || -> Result<String> {
            ensure_uipi_allows_foreground_input()?;
            let mut vks = Vec::with_capacity(keys.len());
            for key in &keys {
                let vk = windows_vk(key)
                    .ok_or_else(|| anyhow::anyhow!("Unsupported Windows virtual key '{key}'"))?;
                vks.push(vk);
            }
            if vks.is_empty() {
                bail!("hotkey requires at least one key");
            }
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
