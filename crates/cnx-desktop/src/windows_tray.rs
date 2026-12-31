//! Pure-Rust Win32 system tray companion (`--windows-tray-helper`).
//!
//! Replaces the legacy PowerShell WinForms `NotifyIcon` script with a direct Win32
//! `Shell_NotifyIconW` + `TrackPopupMenu` loop, eliminating runtime PowerShell spawns
//! and keeping tray memory footprint minimal.

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

pub fn format_tray_status_label(running: usize, pending_approvals: usize) -> String {
    if pending_approvals > 0 {
        format!("Running: {running} · Approvals: {pending_approvals}")
    } else if running > 0 {
        format!("Running threads: {running}")
    } else {
        "Codex Native · Idle".to_string()
    }
}

pub fn parse_tray_status_json(line: &str) -> Option<(usize, usize)> {
    let val: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let running = val.get("running").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let pending = val
        .get("pending_approvals")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    Some((running, pending))
}

#[cfg(target_os = "windows")]
pub fn run_windows_tray_daemon() -> anyhow::Result<()> {
    imp::run()
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{format_tray_status_label, parse_tray_status_json};
    use anyhow::{bail, Result};
    use core::ffi::c_void;
    use std::io::{BufRead, BufReader, Write};
    use std::ptr::null;
    use std::sync::{Mutex, OnceLock};

    type Hwnd = isize;
    type Hinstance = isize;
    type Hicon = isize;
    type Hmenu = isize;
    type Hbrush = isize;
    type Hcursor = isize;
    type Wparam = usize;
    type Lparam = isize;
    type Lresult = isize;
    type Bool = i32;
    type Dword = u32;
    type Uint = u32;

    const WM_DESTROY: Uint = 0x0002;
    const WM_CLOSE: Uint = 0x0010;
    const WM_NULL: Uint = 0x0000;
    const WM_CONTEXTMENU: Uint = 0x007B;
    const WM_LBUTTONUP: Uint = 0x0202;
    const WM_LBUTTONDBLCLK: Uint = 0x0203;
    const WM_RBUTTONUP: Uint = 0x0205;
    const WM_APP: Uint = 0x8000;
    const WM_TRAY_CALLBACK: Uint = WM_APP + 1;
    const WM_TRAY_STATUS_UPDATE: Uint = WM_APP + 2;

    const NIM_ADD: Dword = 0x0000_0000;
    const NIM_MODIFY: Dword = 0x0000_0001;
    const NIM_DELETE: Dword = 0x0000_0002;

    const NIF_MESSAGE: Uint = 0x0000_0001;
    const NIF_ICON: Uint = 0x0000_0002;
    const NIF_TIP: Uint = 0x0000_0004;

    const MF_STRING: Uint = 0x0000_0000;
    const MF_GRAYED: Uint = 0x0000_0001;
    const MF_SEPARATOR: Uint = 0x0000_0800;

    const TPM_RIGHTBUTTON: Uint = 0x0002;
    const TPM_NONOTIFY: Uint = 0x0080;
    const TPM_RETURNCMD: Uint = 0x0100;

    const IDI_APPLICATION_RES: *const u16 = 32512usize as *const u16;
    const IDI_INFORMATION_RES: *const u16 = 32516usize as *const u16;

    const TRAY_ICON_UID: Uint = 1;

    const CMD_SHOW_MAIN: Uint = 1001;
    const CMD_QUICK_ASK: Uint = 1002;
    const CMD_APPROVALS: Uint = 1003;
    const CMD_TOGGLE_VOICE: Uint = 1004;
    const CMD_QUIT: Uint = 1005;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct Msg {
        hwnd: Hwnd,
        message: Uint,
        w_param: Wparam,
        l_param: Lparam,
        time: Dword,
        pt: Point,
        l_private: Dword,
    }

    type WndProc = unsafe extern "system" fn(Hwnd, Uint, Wparam, Lparam) -> Lresult;

    #[repr(C)]
    struct WndClassExW {
        cb_size: Uint,
        style: Uint,
        lpfn_wnd_proc: WndProc,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Hinstance,
        h_icon: Hicon,
        h_cursor: Hcursor,
        hbr_background: Hbrush,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: Hicon,
    }

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: Dword,
        h_wnd: Hwnd,
        u_id: Uint,
        u_flags: Uint,
        u_callback_message: Uint,
        h_icon: Hicon,
        sz_tip: [u16; 128],
        dw_state: Dword,
        dw_state_mask: Dword,
        sz_info: [u16; 256],
        u_timeout_or_version: Uint,
        sz_info_title: [u16; 64],
        dw_info_flags: Dword,
        guid_item: Guid,
        h_balloon_icon: Hicon,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> Hinstance;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: Dword,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: Dword,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: Hwnd,
            h_menu: Hmenu,
            h_instance: Hinstance,
            lp_param: *const c_void,
        ) -> Hwnd;
        fn DestroyWindow(h_wnd: Hwnd) -> Bool;
        fn DefWindowProcW(h_wnd: Hwnd, msg: Uint, w_param: Wparam, l_param: Lparam) -> Lresult;
        fn GetMessageW(
            lp_msg: *mut Msg,
            h_wnd: Hwnd,
            w_msg_filter_min: Uint,
            w_msg_filter_max: Uint,
        ) -> Bool;
        fn TranslateMessage(lp_msg: *const Msg) -> Bool;
        fn DispatchMessageW(lp_msg: *const Msg) -> Lresult;
        fn PostMessageW(h_wnd: Hwnd, msg: Uint, w_param: Wparam, l_param: Lparam) -> Bool;
        fn PostQuitMessage(n_exit_code: i32);
        fn LoadIconW(h_instance: Hinstance, lp_icon_name: *const u16) -> Hicon;
        fn DestroyIcon(h_icon: Hicon) -> Bool;
        fn CreatePopupMenu() -> Hmenu;
        fn AppendMenuW(
            h_menu: Hmenu,
            u_flags: Uint,
            u_id_new_item: usize,
            lp_new_item: *const u16,
        ) -> Bool;
        fn DestroyMenu(h_menu: Hmenu) -> Bool;
        fn GetCursorPos(lp_point: *mut Point) -> Bool;
        fn SetForegroundWindow(h_wnd: Hwnd) -> Bool;
        fn TrackPopupMenu(
            h_menu: Hmenu,
            u_flags: Uint,
            x: i32,
            y: i32,
            n_reserved: i32,
            h_wnd: Hwnd,
            prc_rect: *const c_void,
        ) -> Bool;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(dw_message: Dword, lp_data: *mut NotifyIconDataW) -> Bool;
        fn ExtractIconW(
            h_inst: Hinstance,
            psz_exe_file_name: *const u16,
            n_icon_index: Uint,
        ) -> Hicon;
    }

    struct TraySharedState {
        status_label: String,
        h_icon: Hicon,
    }

    static TRAY_STATE: OnceLock<Mutex<TraySharedState>> = OnceLock::new();

    fn shared_state() -> &'static Mutex<TraySharedState> {
        TRAY_STATE.get_or_init(|| {
            Mutex::new(TraySharedState {
                status_label: format_tray_status_label(0, 0),
                h_icon: 0,
            })
        })
    }

    fn to_wide_nul(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_tip_buf(buf: &mut [u16; 128], text: &str) {
        buf.fill(0);
        for (slot, code_unit) in buf.iter_mut().take(127).zip(text.encode_utf16()) {
            *slot = code_unit;
        }
    }

    fn build_nid(hwnd: Hwnd, h_icon: Hicon, tip: &str) -> NotifyIconDataW {
        let mut nid = NotifyIconDataW {
            cb_size: std::mem::size_of::<NotifyIconDataW>() as Dword,
            h_wnd: hwnd,
            u_id: TRAY_ICON_UID,
            u_flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            u_callback_message: WM_TRAY_CALLBACK,
            h_icon,
            sz_tip: [0; 128],
            dw_state: 0,
            dw_state_mask: 0,
            sz_info: [0; 256],
            u_timeout_or_version: 0,
            sz_info_title: [0; 64],
            dw_info_flags: 0,
            guid_item: Guid::default(),
            h_balloon_icon: 0,
        };
        write_tip_buf(&mut nid.sz_tip, tip);
        nid
    }

    fn emit_action(action: &str) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{{\"action\":\"{action}\"}}");
        let _ = out.flush();
    }

    unsafe fn show_context_menu(hwnd: Hwnd) {
        let menu = CreatePopupMenu();
        if menu == 0 {
            return;
        }
        let status_label = shared_state()
            .lock()
            .map(|g| g.status_label.clone())
            .unwrap_or_else(|_| "Codex Native · Idle".to_string());
        let status_w = to_wide_nul(&status_label);
        let show_w = to_wide_nul("Show Codex Native");
        let quick_w = to_wide_nul("Quick Ask");
        let approvals_w = to_wide_nul("Pending Approvals");
        let voice_w = to_wide_nul("Voice Dictation");
        let quit_w = to_wide_nul("Quit Companion");

        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, status_w.as_ptr());
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_SHOW_MAIN as usize, show_w.as_ptr());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUICK_ASK as usize, quick_w.as_ptr());
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_APPROVALS as usize,
            approvals_w.as_ptr(),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_VOICE as usize, voice_w.as_ptr());
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, quit_w.as_ptr());

        let mut pt = Point { x: 0, y: 0 };
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        ) as Uint;
        let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
        let _ = DestroyMenu(menu);

        match selected {
            CMD_SHOW_MAIN => emit_action("show_main_window"),
            CMD_QUICK_ASK => emit_action("open_quick_ask"),
            CMD_APPROVALS => emit_action("open_approvals"),
            CMD_TOGGLE_VOICE => emit_action("toggle_voice"),
            CMD_QUIT => {
                emit_action("quit");
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: Hwnd,
        msg: Uint,
        w_param: Wparam,
        l_param: Lparam,
    ) -> Lresult {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
            WM_TRAY_CALLBACK => {
                let event = (l_param as u32) & 0xFFFF;
                if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                    emit_action("show_main_window");
                } else if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                    show_context_menu(hwnd);
                }
                0
            }
            WM_TRAY_STATUS_UPDATE => {
                if let Ok(guard) = shared_state().lock() {
                    let mut nid = build_nid(hwnd, guard.h_icon, &guard.status_label);
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &mut nid);
                }
                0
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                let h_icon = shared_state().lock().map(|g| g.h_icon).unwrap_or(0);
                let mut nid = build_nid(hwnd, h_icon, "");
                let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w_param, l_param),
        }))
        .unwrap_or(0)
    }

    fn load_tray_icon(h_inst: Hinstance) -> (Hicon, bool) {
        if let Ok(exe) = std::env::current_exe() {
            let exe_w = to_wide_nul(&exe.to_string_lossy());
            // SAFETY: `exe_w` is NUL-terminated UTF-16; `ExtractIconW` returns >1 on valid icon handle.
            let extracted = unsafe { ExtractIconW(h_inst, exe_w.as_ptr(), 0) };
            if extracted > 1 {
                return (extracted, true);
            }
        }
        // SAFETY: Standard system shared icon fallback (`hInstance = 0`).
        let app_icon = unsafe { LoadIconW(0, IDI_APPLICATION_RES) };
        if app_icon != 0 {
            return (app_icon, false);
        }
        let info_icon = unsafe { LoadIconW(0, IDI_INFORMATION_RES) };
        (info_icon, false)
    }

    pub(super) fn run() -> Result<()> {
        let class_w = to_wide_nul("CodexNativeWin32TrayHost");
        let title_w = to_wide_nul("Codex Native Tray Companion");

        // SAFETY: Standard Win32 window registration, notification icon setup, and message pump.
        unsafe {
            let h_inst = GetModuleHandleW(null());
            let (h_icon, owns_extracted_icon) = load_tray_icon(h_inst);
            if let Ok(mut guard) = shared_state().lock() {
                guard.h_icon = h_icon;
            }

            let wc = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as Uint,
                style: 0,
                lpfn_wnd_proc: tray_wnd_proc,
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: h_inst,
                h_icon,
                h_cursor: 0,
                hbr_background: 0,
                lpsz_menu_name: null(),
                lpsz_class_name: class_w.as_ptr(),
                h_icon_sm: h_icon,
            };
            if RegisterClassExW(&wc) == 0 {
                if owns_extracted_icon {
                    let _ = DestroyIcon(h_icon);
                }
                bail!("RegisterClassExW failed for Windows tray helper");
            }

            let hwnd = CreateWindowExW(
                0,
                class_w.as_ptr(),
                title_w.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                h_inst,
                null(),
            );
            if hwnd == 0 {
                if owns_extracted_icon {
                    let _ = DestroyIcon(h_icon);
                }
                bail!("CreateWindowExW failed for Windows tray helper");
            }

            let initial_tip = format_tray_status_label(0, 0);
            let mut nid = build_nid(hwnd, h_icon, &initial_tip);
            if Shell_NotifyIconW(NIM_ADD, &mut nid) == 0 {
                let _ = DestroyWindow(hwnd);
                if owns_extracted_icon {
                    let _ = DestroyIcon(h_icon);
                }
                bail!("Shell_NotifyIconW(NIM_ADD) failed");
            }

            std::thread::spawn(move || {
                let stdin = std::io::stdin();
                let reader = BufReader::new(stdin.lock());
                for line in reader.lines().map_while(Result::ok) {
                    if let Some((running, pending)) = parse_tray_status_json(&line) {
                        let next_label = format_tray_status_label(running, pending);
                        if let Ok(mut guard) = shared_state().lock() {
                            if guard.status_label != next_label {
                                guard.status_label = next_label;
                                let _ = PostMessageW(hwnd, WM_TRAY_STATUS_UPDATE, 0, 0);
                            }
                        }
                    }
                }
                let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
            });

            let mut msg = std::mem::zeroed::<Msg>();
            while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }

            if owns_extracted_icon {
                let _ = DestroyIcon(h_icon);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_parses_tray_status_updates() {
        assert_eq!(format_tray_status_label(0, 0), "Codex Native · Idle");
        assert_eq!(format_tray_status_label(3, 0), "Running threads: 3");
        assert_eq!(format_tray_status_label(2, 1), "Running: 2 · Approvals: 1");

        assert_eq!(
            parse_tray_status_json(r#"{"running":4,"pending_approvals":2}"#),
            Some((4, 2))
        );
        assert_eq!(parse_tray_status_json(r#"{"running":1}"#), Some((1, 0)));
        assert_eq!(parse_tray_status_json("not-json"), None);
    }
}
