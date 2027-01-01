//! Cross-platform window viewport helpers and Win32 live HWND geometry reconciliation.
//!
//! Works around asynchronous `ShowWindowAsync` / `IsIconic` restore races in `gpui-fast-windows`
//! where a coalesced or early `WM_SIZE` during taskbar restore or maximize leaves GPUI's cached
//! logical viewport and Direct3D 11 swapchain out of sync with the live Win32 client area.

use std::time::Duration;

use gpui_kit::gpui::{px, size, Pixels, Size, Window};

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) const WM_SIZE_RESTORED: usize = 0;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) const WM_SIZE_MAXIMIZED: usize = 2;

const DISPLAY_WORK_AREA_MARGIN_PX: f32 = 32.0;
const MIN_CLAMPED_INITIAL_DIMENSION_PX: f32 = 480.0;

/// Clamps desired initial window size and minimum window size so high-DPI displays
/// (such as 1920x1080 at 150% scale -> 1280x672 logical work area) never open or
/// restore taller or wider than the visible work area.
pub(crate) fn clamp_initial_window_size(
    desired: Size<Pixels>,
    min_size: Size<Pixels>,
    visible_display_size: Option<Size<Pixels>>,
) -> (Size<Pixels>, Size<Pixels>) {
    let Some(vis) = visible_display_size else {
        return (desired, min_size);
    };
    let vis_w = f32::from(vis.width);
    let vis_h = f32::from(vis.height);
    if !(vis_w.is_finite() && vis_h.is_finite() && vis_w > 160.0 && vis_h > 160.0) {
        return (desired, min_size);
    }

    let max_w = (vis_w - DISPLAY_WORK_AREA_MARGIN_PX).max(MIN_CLAMPED_INITIAL_DIMENSION_PX);
    let max_h = (vis_h - DISPLAY_WORK_AREA_MARGIN_PX).max(MIN_CLAMPED_INITIAL_DIMENSION_PX);
    let clamped_w = f32::from(desired.width)
        .min(max_w)
        .max(MIN_CLAMPED_INITIAL_DIMENSION_PX)
        .round();
    let clamped_h = f32::from(desired.height)
        .min(max_h)
        .max(MIN_CLAMPED_INITIAL_DIMENSION_PX)
        .round();
    let clamped_min_w = f32::from(min_size.width).min(clamped_w).max(320.0).round();
    let clamped_min_h = f32::from(min_size.height).min(clamped_h).max(320.0).round();

    (
        size(px(clamped_w), px(clamped_h)),
        size(px(clamped_min_w), px(clamped_min_h)),
    )
}

/// Stable quantized viewport key `(width_half_px, height_half_px, scale_pct, is_maximized)`
/// used to detect host geometry transitions across render passes and window observers.
pub(crate) fn viewport_geometry_key(
    viewport: Size<Pixels>,
    scale_factor: f32,
    is_maximized: bool,
) -> (u32, u32, u32, bool) {
    let w_half = (f32::from(viewport.width).max(0.0) * 2.0).round() as u32;
    let h_half = (f32::from(viewport.height).max(0.0) * 2.0).round() as u32;
    let scale_pct = (scale_factor.max(0.1) * 100.0).round() as u32;
    (w_half, h_half, scale_pct, is_maximized)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn pack_wm_size_lparam(width_px: u32, height_px: u32) -> isize {
    let w = (width_px.min(u32::from(u16::MAX))) as usize;
    let h = (height_px.min(u32::from(u16::MAX))) as usize;
    ((h << 16) | w) as isize
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn wm_size_wparam(is_zoomed: bool) -> usize {
    if is_zoomed {
        WM_SIZE_MAXIMIZED
    } else {
        WM_SIZE_RESTORED
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn needs_native_geometry_reconcile(
    gpui_viewport: Size<Pixels>,
    gpui_scale: f32,
    gpui_maximized: bool,
    live_client_px: (u32, u32),
    live_scale: f32,
    is_iconic: bool,
    is_zoomed: bool,
) -> bool {
    if is_iconic || live_client_px.0 == 0 || live_client_px.1 == 0 {
        return false;
    }
    let scale = if live_scale.is_finite() && live_scale > 0.05 {
        live_scale
    } else if gpui_scale.is_finite() && gpui_scale > 0.05 {
        gpui_scale
    } else {
        1.0
    };
    let live_logical_w = live_client_px.0 as f32 / scale;
    let live_logical_h = live_client_px.1 as f32 / scale;
    let gpui_w = f32::from(gpui_viewport.width);
    let gpui_h = f32::from(gpui_viewport.height);

    gpui_maximized != is_zoomed
        || (gpui_scale - scale).abs() > 0.01
        || (gpui_w - live_logical_w).abs() > 0.5
        || (gpui_h - live_logical_h).abs() > 0.5
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn should_emit_wm_size_post(
    last_post: Option<(usize, isize, u32, u32, Duration)>,
    candidate: (usize, isize, u32, u32),
    now_since_epoch: Duration,
    dedup_window: Duration,
) -> bool {
    let Some((prev_wparam, prev_lparam, prev_gw, prev_gh, prev_at)) = last_post else {
        return true;
    };
    if (prev_wparam, prev_lparam, prev_gw, prev_gh) != candidate {
        return true;
    }
    now_since_epoch.saturating_sub(prev_at) >= dedup_window
}

/// Returns the authoritative logical viewport size for layout decisions.
///
/// On Windows, queries `GetClientRect` + `GetDpiForWindow` directly when the HWND is
/// non-iconic so layout immediately fits the real client area even before a queued
/// `WM_SIZE` message completes swapchain resizing.
pub(crate) fn effective_viewport_size(window: &Window) -> Size<Pixels> {
    #[cfg(target_os = "windows")]
    {
        if let Some(live) = win32::live_logical_viewport_size(window) {
            return live;
        }
    }
    window.viewport_size()
}

/// Reconciles GPUI's cached window state and Direct3D 11 swapchain with the live
/// Win32 HWND client rect when an async minimize/restore or maximize transition
/// dropped or coalesced `WM_SIZE`. Returns `true` if a corrective `WM_SIZE` was posted.
pub(crate) fn reconcile_native_window_geometry(window: &mut Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        win32::reconcile_hwnd_geometry(window)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        false
    }
}

/// Restores a minimized window synchronously on Windows before activating it so
/// tray wakeups and single-instance CLI activations never race `IsIconic`.
pub(crate) fn restore_and_activate_native_window(window: &mut Window) {
    #[cfg(target_os = "windows")]
    {
        win32::restore_if_iconic(window);
    }
    window.activate_window();
    let _ = reconcile_native_window_geometry(window);
}

#[cfg(target_os = "windows")]
mod win32 {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use gpui_kit::gpui::{px, size, Pixels, Size, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{
        needs_native_geometry_reconcile, pack_wm_size_lparam, should_emit_wm_size_post,
        wm_size_wparam,
    };

    const WM_SIZE: u32 = 0x0005;
    const SW_RESTORE: i32 = 9;
    const POST_DEDUP_WINDOW: Duration = Duration::from_millis(24);

    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn IsWindow(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn IsZoomed(hwnd: isize) -> i32;
        fn GetClientRect(hwnd: isize, rect: *mut Rect) -> i32;
        fn GetDpiForWindow(hwnd: isize) -> u32;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn ShowWindow(hwnd: isize, cmd_show: i32) -> i32;
    }

    #[derive(Clone, Copy)]
    struct HwndLiveMetrics {
        hwnd: isize,
        client_w: u32,
        client_h: u32,
        scale: f32,
        is_iconic: bool,
        is_zoomed: bool,
    }

    #[derive(Default)]
    struct HwndReconcileTracker {
        epoch: Option<Instant>,
        states: HashMap<isize, HwndTrackEntry>,
    }

    #[derive(Clone, Copy, Default)]
    struct HwndTrackEntry {
        was_iconic: bool,
        last_post: Option<(usize, isize, u32, u32, Duration)>,
    }

    thread_local! {
        static HWND_TRACKER: RefCell<HwndReconcileTracker> = RefCell::new(HwndReconcileTracker::default());
    }

    fn extract_hwnd(window: &Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(win32_handle) => {
                let raw = win32_handle.hwnd.get();
                // SAFETY: `IsWindow` is a read-only Win32 handle validity check.
                if raw != 0 && unsafe { IsWindow(raw) } != 0 {
                    Some(raw)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn query_live_metrics(window: &Window) -> Option<HwndLiveMetrics> {
        let hwnd = extract_hwnd(window)?;
        // SAFETY: `hwnd` was validated by `IsWindow` on the UI thread owning the window.
        unsafe {
            let is_iconic = IsIconic(hwnd) != 0;
            let is_zoomed = IsZoomed(hwnd) != 0;
            let mut rect = Rect::default();
            if GetClientRect(hwnd, &mut rect) == 0 {
                return None;
            }
            let client_w = rect.right.saturating_sub(rect.left).max(0) as u32;
            let client_h = rect.bottom.saturating_sub(rect.top).max(0) as u32;
            let dpi = GetDpiForWindow(hwnd);
            let fallback_scale = window.scale_factor();
            let scale = if dpi > 0 {
                dpi as f32 / 96.0
            } else if fallback_scale.is_finite() && fallback_scale > 0.05 {
                fallback_scale
            } else {
                1.0
            };
            Some(HwndLiveMetrics {
                hwnd,
                client_w,
                client_h,
                scale,
                is_iconic,
                is_zoomed,
            })
        }
    }

    pub(super) fn live_logical_viewport_size(window: &Window) -> Option<Size<Pixels>> {
        let m = query_live_metrics(window)?;
        if m.is_iconic || m.client_w == 0 || m.client_h == 0 {
            HWND_TRACKER.with(|cell| {
                if m.is_iconic {
                    let mut tracker = cell.borrow_mut();
                    tracker.states.entry(m.hwnd).or_default().was_iconic = true;
                }
            });
            return None;
        }
        Some(size(
            px(m.client_w as f32 / m.scale),
            px(m.client_h as f32 / m.scale),
        ))
    }

    pub(super) fn restore_if_iconic(window: &Window) {
        let Some(hwnd) = extract_hwnd(window) else {
            return;
        };
        // SAFETY: `hwnd` was validated with `IsWindow`; `ShowWindow(SW_RESTORE)` synchronously
        // un-minimizes iconic top-level windows on the owning thread.
        unsafe {
            if IsIconic(hwnd) != 0 {
                HWND_TRACKER.with(|cell| {
                    cell.borrow_mut().states.entry(hwnd).or_default().was_iconic = true;
                });
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        }
    }

    pub(super) fn reconcile_hwnd_geometry(window: &mut Window) -> bool {
        let Some(m) = query_live_metrics(window) else {
            return false;
        };
        let gpui_vp = window.viewport_size();
        let gpui_scale = window.scale_factor();
        let gpui_max = window.is_maximized();

        let should_post = HWND_TRACKER.with(|cell| {
            let mut tracker = cell.borrow_mut();
            let base_epoch = *tracker.epoch.get_or_insert_with(Instant::now);
            let now_dur = Instant::now().saturating_duration_since(base_epoch);
            if tracker.states.len() > 32 {
                tracker.states.clear();
            }
            let entry = tracker.states.entry(m.hwnd).or_default();
            if m.is_iconic || m.client_w == 0 || m.client_h == 0 {
                if m.is_iconic {
                    entry.was_iconic = true;
                }
                return None;
            }

            let restored_from_iconic = entry.was_iconic;
            let desynced = needs_native_geometry_reconcile(
                gpui_vp,
                gpui_scale,
                gpui_max,
                (m.client_w, m.client_h),
                m.scale,
                m.is_iconic,
                m.is_zoomed,
            );
            if !restored_from_iconic && !desynced {
                return None;
            }

            let wparam = wm_size_wparam(m.is_zoomed);
            let lparam = pack_wm_size_lparam(m.client_w, m.client_h);
            let gw_half = (f32::from(gpui_vp.width).max(0.0) * 2.0).round() as u32;
            let gh_half = (f32::from(gpui_vp.height).max(0.0) * 2.0).round() as u32;
            let candidate = (wparam, lparam, gw_half, gh_half);

            if !restored_from_iconic
                && !should_emit_wm_size_post(entry.last_post, candidate, now_dur, POST_DEDUP_WINDOW)
            {
                return None;
            }

            entry.was_iconic = false;
            entry.last_post = Some((wparam, lparam, gw_half, gh_half, now_dur));
            Some((wparam, lparam))
        });

        let Some((wparam, lparam)) = should_post else {
            return false;
        };

        // SAFETY: `m.hwnd` is a valid non-iconic Win32 window handle; `PostMessageW(WM_SIZE, ...)`
        // enqueues a standard resize notification to the window procedure so GPUI updates
        // `logical_size`, resizes the D3D11 swapchain/viewport, and resumes frame callbacks.
        if unsafe { IsWindow(m.hwnd) == 0 } {
            return false;
        }
        let posted = unsafe { PostMessageW(m.hwnd, WM_SIZE, wparam, lparam) != 0 };
        if posted {
            tracing::debug!(
                hwnd = m.hwnd,
                client_w = m.client_w,
                client_h = m.client_h,
                scale = m.scale,
                is_zoomed = m.is_zoomed,
                gpui_w = f32::from(gpui_vp.width),
                gpui_h = f32::from(gpui_vp.height),
                "Posted corrective WM_SIZE to reconcile Win32 HWND client rect with GPUI viewport"
            );
        }
        posted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_initial_and_min_window_sizes_to_high_dpi_work_area() {
        // 1920x1080 @ 150% DPI with 48px logical taskbar -> 1280x672 visible work area.
        let (initial, min_sz) = clamp_initial_window_size(
            size(px(1200.), px(800.)),
            size(px(480.), px(520.)),
            Some(size(px(1280.), px(672.))),
        );
        assert_eq!(initial, size(px(1200.), px(640.)));
        assert_eq!(min_sz, size(px(480.), px(520.)));

        // Compact 1366x768 @ 150% DPI -> 910x480 visible work area.
        let (small_init, small_min) = clamp_initial_window_size(
            size(px(1200.), px(800.)),
            size(px(480.), px(520.)),
            Some(size(px(910.), px(480.))),
        );
        assert_eq!(small_init, size(px(878.), px(480.)));
        assert_eq!(small_min, size(px(480.), px(480.)));

        // Large 2560x1440 display preserves desired 1200x800 geometry verbatim.
        let (wide_init, wide_min) = clamp_initial_window_size(
            size(px(1200.), px(800.)),
            size(px(480.), px(520.)),
            Some(size(px(2560.), px(1400.))),
        );
        assert_eq!(wide_init, size(px(1200.), px(800.)));
        assert_eq!(wide_min, size(px(480.), px(520.)));

        // Headless / unknown display returns desired sizes untouched.
        let (headless_init, headless_min) =
            clamp_initial_window_size(size(px(1200.), px(800.)), size(px(480.), px(520.)), None);
        assert_eq!(headless_init, size(px(1200.), px(800.)));
        assert_eq!(headless_min, size(px(480.), px(520.)));
    }

    #[test]
    fn packs_wm_size_wparam_and_lparam_correctly() {
        assert_eq!(wm_size_wparam(false), WM_SIZE_RESTORED);
        assert_eq!(wm_size_wparam(true), WM_SIZE_MAXIMIZED);

        let packed = pack_wm_size_lparam(1215, 807);
        assert_eq!((packed as usize) & 0xFFFF, 1215);
        assert_eq!(((packed as usize) >> 16) & 0xFFFF, 807);
    }

    #[test]
    fn detects_post_restore_and_maximize_geometry_desync_without_false_positives() {
        // Exact Issue #464 scenario: GPUI stuck at 1200x800 @ 1.5x while restored HWND is 1215x807 px (810x538 logical).
        assert!(needs_native_geometry_reconcile(
            size(px(1200.), px(800.)),
            1.5,
            false,
            (1215, 807),
            1.5,
            false,
            false,
        ));

        // Maximized HWND (1920x1008 px @ 1.5x = 1280x672 logical) while GPUI still thinks 810x538 windowed.
        assert!(needs_native_geometry_reconcile(
            size(px(810.), px(538.)),
            1.5,
            false,
            (1920, 1008),
            1.5,
            false,
            true,
        ));

        // Iconic (minimized) or 0x0 client area must never trigger a synthetic WM_SIZE reconcile.
        assert!(!needs_native_geometry_reconcile(
            size(px(1200.), px(800.)),
            1.5,
            false,
            (0, 0),
            1.5,
            true,
            false,
        ));
        assert!(!needs_native_geometry_reconcile(
            size(px(1200.), px(800.)),
            1.5,
            false,
            (160, 28),
            1.5,
            true,
            false,
        ));

        // Synchronized viewport within sub-pixel rounding tolerance (<= 0.5px) stays quiet.
        assert!(!needs_native_geometry_reconcile(
            size(px(810.), px(538.)),
            1.5,
            false,
            (1215, 807),
            1.5,
            false,
            false,
        ));
    }

    #[test]
    fn suppresses_identical_wm_size_posts_within_cooldown_window() {
        let candidate = (WM_SIZE_RESTORED, pack_wm_size_lparam(1215, 807), 2400, 1600);
        let window = Duration::from_millis(24);
        assert!(should_emit_wm_size_post(
            None,
            candidate,
            Duration::from_millis(10),
            window
        ));

        let last = Some((
            candidate.0,
            candidate.1,
            candidate.2,
            candidate.3,
            Duration::from_millis(10),
        ));
        assert!(!should_emit_wm_size_post(
            last,
            candidate,
            Duration::from_millis(20),
            window
        ));
        assert!(should_emit_wm_size_post(
            last,
            candidate,
            Duration::from_millis(35),
            window
        ));

        let maximized_candidate = (
            WM_SIZE_MAXIMIZED,
            pack_wm_size_lparam(1920, 1008),
            2400,
            1600,
        );
        assert!(should_emit_wm_size_post(
            last,
            maximized_candidate,
            Duration::from_millis(12),
            window,
        ));
    }

    #[test]
    fn viewport_geometry_key_tracks_half_pixel_scale_and_maximize_transitions() {
        let k1 = viewport_geometry_key(size(px(810.), px(538.)), 1.5, false);
        let k2 = viewport_geometry_key(size(px(810.), px(538.)), 1.5, true);
        let k3 = viewport_geometry_key(size(px(1280.), px(672.)), 1.5, true);
        assert_ne!(k1, k2);
        assert_ne!(k2, k3);
    }
}
