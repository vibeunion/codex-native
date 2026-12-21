//! Multi-window geometry snapshots and idle-time update scheduling rules.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometrySnapshot {
    pub window_id: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

/// Clamps a restored window rectangle so it remains visible inside the target screen bounds.
pub fn clamp_geometry_to_screen(
    snap: &WindowGeometrySnapshot,
    screen_w: f32,
    screen_h: f32,
    min_w: f32,
    min_h: f32,
) -> WindowGeometrySnapshot {
    let w = snap.width.max(min_w).min(screen_w.max(min_w));
    let h = snap.height.max(min_h).min(screen_h.max(min_h));
    let x = snap.x.clamp(0.0, (screen_w - w).max(0.0));
    let y = snap.y.clamp(0.0, (screen_h - h).max(0.0));
    WindowGeometrySnapshot {
        window_id: snap.window_id.clone(),
        x,
        y,
        width: w,
        height: h,
        maximized: snap.maximized,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdleUpdateSchedule {
    pub enabled: bool,
    pub idle_threshold_secs: u64,
    pub check_interval_secs: u64,
}

impl Default for IdleUpdateSchedule {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_threshold_secs: 600,
            check_interval_secs: 21_600,
        }
    }
}

impl IdleUpdateSchedule {
    /// Returns true only when idle updates are enabled, no turn is active, and thresholds elapsed.
    pub const fn should_trigger(
        &self,
        idle_secs: u64,
        since_last_check_secs: u64,
        turn_in_progress: bool,
    ) -> bool {
        self.enabled
            && !turn_in_progress
            && idle_secs >= self.idle_threshold_secs
            && since_last_check_secs >= self.check_interval_secs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_offscreen_window_geometry() {
        let snap = WindowGeometrySnapshot {
            window_id: "terminal-detached".into(),
            x: 2400.0,
            y: -50.0,
            width: 900.0,
            height: 600.0,
            maximized: false,
        };
        let clamped = clamp_geometry_to_screen(&snap, 1440.0, 900.0, 400.0, 300.0);
        assert_eq!(clamped.x, 540.0);
        assert_eq!(clamped.y, 0.0);
        assert_eq!(clamped.width, 900.0);
        assert_eq!(clamped.height, 600.0);
    }

    #[test]
    fn gates_idle_update_when_busy_or_recent() {
        let sched = IdleUpdateSchedule::default();
        assert!(!sched.should_trigger(700, 30_000, true));
        assert!(!sched.should_trigger(120, 30_000, false));
        assert!(!sched.should_trigger(700, 600, false));
        assert!(sched.should_trigger(700, 30_000, false));
    }
}
