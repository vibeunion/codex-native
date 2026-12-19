use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const CRASH_LOOP_SAFE_MODE_THRESHOLD: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrashSentinelState {
    pub consecutive_unclean_starts: u32,
    pub in_progress: bool,
    pub safe_mode_recommended: bool,
    pub safe_mode_active: bool,
    pub last_started_at_epoch_secs: u64,
    pub last_clean_exit_at_epoch_secs: Option<u64>,
}

impl CrashSentinelState {
    pub fn should_skip_heavy_startup_integrations(&self) -> bool {
        self.safe_mode_active
    }
}

pub fn sentinel_file_path(state_root: &Path) -> PathBuf {
    state_root.join("startup_sentinel.json")
}

pub fn load_crash_sentinel_in_root(state_root: &Path) -> CrashSentinelState {
    let path = sentinel_file_path(state_root);
    let Ok(raw) = fs::read_to_string(&path) else {
        return CrashSentinelState::default();
    };
    serde_json::from_str::<CrashSentinelState>(&raw).unwrap_or_default()
}

fn save_crash_sentinel_in_root(state_root: &Path, state: &CrashSentinelState) {
    let _ = fs::create_dir_all(state_root);
    let path = sentinel_file_path(state_root);
    if let Ok(bytes) = serde_json::to_vec_pretty(state) {
        let _ = fs::write(path, bytes);
    }
}

/// Records early process startup. If `consecutive_unclean_starts` reaches
/// `CRASH_LOOP_SAFE_MODE_THRESHOLD`, flags `safe_mode_recommended = true`.
pub fn mark_startup_begin_in_root(state_root: &Path, now_secs: u64) -> CrashSentinelState {
    let mut cur = load_crash_sentinel_in_root(state_root);
    if cur.in_progress {
        cur.consecutive_unclean_starts = cur.consecutive_unclean_starts.saturating_add(1);
    } else {
        cur.consecutive_unclean_starts = 1;
    }
    cur.in_progress = true;
    cur.last_started_at_epoch_secs = now_secs;
    if cur.consecutive_unclean_starts >= CRASH_LOOP_SAFE_MODE_THRESHOLD {
        cur.safe_mode_recommended = true;
    }
    save_crash_sentinel_in_root(state_root, &cur);
    cur
}

/// Records a clean application shutdown, resetting the crash-loop counter.
pub fn mark_clean_shutdown_in_root(state_root: &Path, now_secs: u64) -> CrashSentinelState {
    let mut cur = load_crash_sentinel_in_root(state_root);
    cur.in_progress = false;
    cur.consecutive_unclean_starts = 0;
    cur.safe_mode_recommended = false;
    cur.safe_mode_active = false;
    cur.last_clean_exit_at_epoch_secs = Some(now_secs);
    save_crash_sentinel_in_root(state_root, &cur);
    cur
}

/// Enters 1-click Safe Mode recovery (skipping heavy external MCP auto-connect and untrusted hooks).
pub fn enter_safe_mode_in_root(state_root: &Path) -> CrashSentinelState {
    let mut cur = load_crash_sentinel_in_root(state_root);
    cur.safe_mode_active = true;
    cur.safe_mode_recommended = false;
    save_crash_sentinel_in_root(state_root, &cur);
    cur
}

/// Dismisses the crash-recovery notice and resumes normal startup mode.
pub fn acknowledge_safe_mode_recovery_in_root(state_root: &Path) -> CrashSentinelState {
    let mut cur = load_crash_sentinel_in_root(state_root);
    cur.safe_mode_active = false;
    cur.safe_mode_recommended = false;
    cur.consecutive_unclean_starts = 0;
    save_crash_sentinel_in_root(state_root, &cur);
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_sentinel_detects_repeated_unclean_starts_and_recovers_via_safe_mode() {
        let dir = tempfile::tempdir().unwrap();
        let s1 = mark_startup_begin_in_root(dir.path(), 100);
        assert_eq!(s1.consecutive_unclean_starts, 1);
        assert!(!s1.safe_mode_recommended);

        // Simulate crash (no clean shutdown before next start).
        let s2 = mark_startup_begin_in_root(dir.path(), 200);
        assert_eq!(s2.consecutive_unclean_starts, 2);
        assert!(s2.safe_mode_recommended);

        let safe = enter_safe_mode_in_root(dir.path());
        assert!(safe.safe_mode_active);
        assert!(safe.should_skip_heavy_startup_integrations());

        let clean = mark_clean_shutdown_in_root(dir.path(), 300);
        assert_eq!(clean.consecutive_unclean_starts, 0);
        assert!(!clean.safe_mode_active);
        assert!(!clean.safe_mode_recommended);
    }
}
