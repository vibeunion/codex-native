use crate::i18n::Language;
use crate::theme::ThemeColors;
use cnx_runtime::tools::desktop::abort_hotkey_label;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{Icon, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct HudSnapshot {
    pub tool_name: String,
    pub action: String,
    pub target_detail: String,
    pub started_at: Instant,
    pub language: Language,
    pub dark: bool,
}

pub struct FloatingHudView {
    state: Arc<Mutex<HudSnapshot>>,
    stop_tx: tokio::sync::mpsc::UnboundedSender<()>,
    _ticker: Task<()>,
}

fn next_hud_second_tick_delay(elapsed: Duration) -> Duration {
    let next_whole_sec = Duration::from_secs(elapsed.as_secs().saturating_add(1));
    next_whole_sec
        .saturating_sub(elapsed)
        .max(Duration::from_millis(25))
}

impl FloatingHudView {
    pub fn new(
        state: Arc<Mutex<HudSnapshot>>,
        stop_tx: tokio::sync::mpsc::UnboundedSender<()>,
        cx: &mut Context<Self>,
    ) -> Self {
        let ticker_state = Arc::clone(&state);
        let mut last_rendered = {
            let snap = ticker_state.lock().unwrap_or_else(|e| e.into_inner());
            (snap.started_at, snap.started_at.elapsed().as_secs())
        };
        let ticker = cx.spawn(async move |this, cx| loop {
            let elapsed = ticker_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .started_at
                .elapsed();
            let delay = next_hud_second_tick_delay(elapsed);
            cx.background_executor().timer(delay).await;
            let current = {
                let snap = ticker_state.lock().unwrap_or_else(|e| e.into_inner());
                (snap.started_at, snap.started_at.elapsed().as_secs())
            };
            let should_notify = current != last_rendered;
            last_rendered = current;
            let alive = this
                .update(cx, |_, cx| {
                    if should_notify {
                        cx.notify();
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        });
        Self {
            state,
            stop_tx,
            _ticker: ticker,
        }
    }
}

impl Render for FloatingHudView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let c = if snap.dark {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let is_zh = snap.language == Language::Chinese;
        let tool_label = if snap.tool_name == "browser" {
            if is_zh {
                "浏览器自动化"
            } else {
                "Browser automation"
            }
        } else if is_zh {
            "桌面自动化"
        } else {
            "Desktop automation"
        };
        let stop_label = if is_zh { "立即停止" } else { "Stop Now" };
        let elapsed = snap.started_at.elapsed().as_secs();
        let stop_tx = self.stop_tx.clone();

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(4.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(7.))
                    .rounded(px(999.))
                    .border_1()
                    .border_color(rgba(c.destructive_border))
                    .bg(rgb(c.panel_bg))
                    .shadow_lg()
                    .child(
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .rounded_full()
                            .bg(rgb(c.workflow_error)),
                    )
                    .child(
                        div()
                            .max_w(px(330.))
                            .truncate()
                            .text_size(px(13.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(if snap.target_detail.trim().is_empty() {
                                format!("{tool_label} · {} ({elapsed}s)", snap.action)
                            } else {
                                format!(
                                    "{tool_label} · {} · {} ({elapsed}s)",
                                    snap.action,
                                    snap.target_detail.trim()
                                )
                            }),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(6.))
                            .bg(rgb(c.shortcut_bg))
                            .text_color(rgb(c.shortcut_foreground))
                            .text_size(px(11.))
                            .font_medium()
                            .child(abort_hotkey_label()),
                    )
                    .child(
                        div()
                            .id("os-floating-emergency-stop")
                            .h_flex()
                            .items_center()
                            .gap(px(5.))
                            .h(px(26.))
                            .px(px(10.))
                            .rounded(px(999.))
                            .bg(rgb(c.workflow_error))
                            .hover(|s| s.opacity(0.88))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_medium()
                            .text_color(rgb(0xffffff))
                            .child(Icon::new(Glyph::Square).size(px(11.)).flex_shrink_0())
                            .child(stop_label)
                            .on_click(move |_, _, _| {
                                let _ = stop_tx.send(());
                            }),
                    ),
            )
    }
}

pub struct ClickHighlightView {
    label: String,
}

impl Render for ClickHighlightView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(40.))
                    .h(px(40.))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(0xe53935))
                    .bg(rgba(0xe5393533))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(8.)).h(px(8.)).rounded_full().bg(rgb(0xe53935))),
            )
            .when(!self.label.is_empty(), |col| {
                col.child(
                    div()
                        .mt(px(2.))
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(rgb(0xe53935))
                        .text_color(rgb(0xffffff))
                        .text_size(px(10.))
                        .font_medium()
                        .child(self.label.clone()),
                )
            })
    }
}

pub fn open_floating_hud(
    state: Arc<Mutex<HudSnapshot>>,
    stop_tx: tokio::sync::mpsc::UnboundedSender<()>,
    cx: &mut App,
) -> Task<anyhow::Result<WindowHandle<FloatingHudView>>> {
    let hud_width = 560.0_f32;
    let hud_height = 54.0_f32;
    let (origin_x, origin_y) = if let Some(display) = cx.primary_display() {
        let b = display.bounds();
        let dx: f32 = b.origin.x.into();
        let dy: f32 = b.origin.y.into();
        let dw: f32 = b.size.width.into();
        let dh: f32 = b.size.height.into();
        (
            dx + ((dw - hud_width) * 0.5).max(16.0),
            dy + (dh - hud_height - 72.0).max(40.0),
        )
    } else {
        (380.0, 680.0)
    };

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(origin_x), px(origin_y)),
            size(px(hud_width), px(hud_height)),
        ))),
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: true,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };

    cx.open_window(options, move |window, cx| {
        configure_overlay_window(window, false);
        cx.new(|cx| FloatingHudView::new(state, stop_tx, cx))
    })
}

pub fn show_click_highlight(x: f32, y: f32, label: String, cx: &mut App) {
    let box_w = 72.0_f32;
    let box_h = 72.0_f32;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(
                px((x - box_w * 0.5).max(0.0)),
                px((y - box_h * 0.5).max(0.0)),
            ),
            size(px(box_w), px(box_h)),
        ))),
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };

    let opened = cx.open_window(options, move |window, cx| {
        configure_overlay_window(window, true);
        cx.new(|_| ClickHighlightView { label })
    });
    cx.spawn(async move |cx| {
        let Ok(handle) = opened.await else {
            return;
        };
        cx.background_executor()
            .timer(Duration::from_millis(650))
            .await;
        crate::diagnostics::record_window_lifecycle_event(
            "click_highlight_close",
            Some(format!("{:?}", handle.window_id())),
            "ClickHighlightView timer",
        );
        let _ = handle.update(cx, |_, window, _| {
            window.remove_window();
        });
    })
    .detach();
}

pub fn configure_overlay_window(window: &Window, ignores_mouse_events: bool) {
    let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window) else {
        return;
    };
    match handle.as_raw() {
        #[cfg(target_os = "macos")]
        raw_window_handle::RawWindowHandle::AppKit(appkit) => unsafe {
            configure_macos_overlay(appkit.ns_view.as_ptr(), ignores_mouse_events);
        },
        #[cfg(target_os = "windows")]
        raw_window_handle::RawWindowHandle::Win32(win32) => unsafe {
            configure_windows_overlay(win32.hwnd.get(), ignores_mouse_events);
        },
        _ => {
            let _ = ignores_mouse_events;
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(clippy::missing_transmute_annotations)]
unsafe fn configure_macos_overlay(ns_view: *mut std::ffi::c_void, ignores_mouse_events: bool) {
    use std::ffi::{c_char, c_void};

    #[link(name = "objc")]
    extern "C" {
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_msgSend();
    }

    if ns_view.is_null() {
        return;
    }

    let send_ptr: unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const ());
    let ns_window = send_ptr(ns_view, sel_registerName(c"window".as_ptr()));
    if ns_window.is_null() {
        return;
    }

    let send_usize: unsafe extern "C" fn(*mut c_void, *const c_void, usize) =
        std::mem::transmute(objc_msgSend as *const ());
    let send_isize: unsafe extern "C" fn(*mut c_void, *const c_void, isize) =
        std::mem::transmute(objc_msgSend as *const ());
    let send_bool: unsafe extern "C" fn(*mut c_void, *const c_void, u8) =
        std::mem::transmute(objc_msgSend as *const ());

    // NSWindowSharingNone = 0 -> excluded from screenshots & ScreenCaptureKit
    send_usize(ns_window, sel_registerName(c"setSharingType:".as_ptr()), 0);
    // NSStatusWindowLevel = 25 -> always on top of normal windows
    send_isize(ns_window, sel_registerName(c"setLevel:".as_ptr()), 25);
    // CanJoinAllSpaces (1 << 0) | FullScreenAuxiliary (1 << 8)
    send_usize(
        ns_window,
        sel_registerName(c"setCollectionBehavior:".as_ptr()),
        (1usize << 0) | (1usize << 8),
    );
    send_bool(
        ns_window,
        sel_registerName(c"setHidesOnDeactivate:".as_ptr()),
        0,
    );
    if ignores_mouse_events {
        send_bool(
            ns_window,
            sel_registerName(c"setIgnoresMouseEvents:".as_ptr()),
            1,
        );
    }
}

#[cfg(target_os = "windows")]
unsafe fn configure_windows_overlay(hwnd: isize, ignores_mouse_events: bool) {
    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOPMOST: isize = 0x0000_0008;
    const WS_EX_TRANSPARENT: isize = 0x0000_0020;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WS_EX_LAYERED: isize = 0x0008_0000;
    const WS_EX_NOACTIVATE: isize = 0x0800_0000;
    const LWA_ALPHA: u32 = 0x0000_0002;
    const HWND_TOPMOST: isize = -1;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowDisplayAffinity(hwnd: isize, dw_affinity: u32) -> i32;
        fn GetWindowLongPtrW(hwnd: isize, n_index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, n_index: i32, dw_new_long: isize) -> isize;
        fn SetLayeredWindowAttributes(hwnd: isize, cr_key: u32, b_alpha: u8, dw_flags: u32) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            hwnd_insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
    }

    if hwnd == 0 {
        return;
    }
    let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    let mut ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    ex_style |= WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    if ignores_mouse_events {
        ex_style |= WS_EX_TRANSPARENT | WS_EX_LAYERED;
    } else {
        ex_style &= !WS_EX_TRANSPARENT;
    }
    let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style);
    if (ex_style & WS_EX_LAYERED) != 0 {
        let _ = SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    }
    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
}

#[cfg(test)]
mod tests {
    use super::next_hud_second_tick_delay;
    use std::time::Duration;

    #[test]
    fn hud_second_tick_delay_aligns_to_next_whole_second_with_floor() {
        assert_eq!(
            next_hud_second_tick_delay(Duration::from_millis(0)),
            Duration::from_millis(1000)
        );
        assert_eq!(
            next_hud_second_tick_delay(Duration::from_millis(250)),
            Duration::from_millis(750)
        );
        assert_eq!(
            next_hud_second_tick_delay(Duration::from_millis(1400)),
            Duration::from_millis(600)
        );
        assert_eq!(
            next_hud_second_tick_delay(Duration::from_millis(1990)),
            Duration::from_millis(25)
        );
    }
}
