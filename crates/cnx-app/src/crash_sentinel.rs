use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const CRASH_LOOP_SAFE_MODE_THRESHOLD: u32 = 1;
pub const MAX_RECENT_UNCLEAN_EXITS: usize = 10;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UncleanExitRecord {
    pub started_at_epoch_secs: u64,
    pub detected_at_epoch_secs: u64,
    pub last_seen_at_epoch_secs: u64,
    pub pid: Option<u32>,
    pub app_version: Option<String>,
    pub workspace: Option<String>,
    pub session_id: Option<String>,
    pub session_title: Option<String>,
    pub was_executing: bool,
    pub reason_code: String,
    pub reason_summary: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UncleanExitHint {
    pub reason_code: Option<String>,
    pub reason_summary: Option<String>,
    pub has_fresh_crash_log: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrashSentinelState {
    pub consecutive_unclean_starts: u32,
    pub in_progress: bool,
    pub safe_mode_recommended: bool,
    pub safe_mode_active: bool,
    pub last_started_at_epoch_secs: u64,
    pub last_clean_exit_at_epoch_secs: Option<u64>,
    pub last_pid: Option<u32>,
    pub app_version: Option<String>,
    pub active_workspace: Option<String>,
    pub active_session_id: Option<String>,
    pub active_session_title: Option<String>,
    pub active_turn_running: bool,
    pub last_heartbeat_epoch_secs: u64,
    pub pending_signal_reason: Option<String>,
    pub recent_unclean_exits: Vec<UncleanExitRecord>,
}

impl CrashSentinelState {
    pub fn should_skip_heavy_startup_integrations(&self) -> bool {
        self.safe_mode_active
    }

    /// Number of consecutive prior unclean exits in the current unbroken streak.
    pub fn unclean_exit_streak(&self) -> u32 {
        self.consecutive_unclean_starts
    }
}

/// Formats a Unix epoch timestamp (seconds) as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn format_epoch_utc(epoch_secs: u64) -> String {
    if epoch_secs == 0 {
        return "unknown".to_string();
    }
    let days = (epoch_secs / 86_400) as i64;
    let secs_of_day = epoch_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Civil-from-days algorithm (Howard Hinnant, proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{minute:02}:{second:02} UTC")
}

fn process_marked_roots() -> &'static Mutex<HashSet<PathBuf>> {
    static ROOTS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    ROOTS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn normalized_root_key(state_root: &Path) -> PathBuf {
    state_root
        .canonicalize()
        .unwrap_or_else(|_| state_root.to_path_buf())
}

pub fn sentinel_file_path(state_root: &Path) -> PathBuf {
    state_root.join("startup_sentinel.json")
}

fn normalize_loaded_sentinel(mut state: CrashSentinelState) -> CrashSentinelState {
    if state.consecutive_unclean_starts > 0 && state.recent_unclean_exits.is_empty() {
        if state.in_progress
            && state.consecutive_unclean_starts == 1
            && !state.safe_mode_recommended
        {
            // Migrate legacy 1-based clean-running sentinel counter to 0-based unclean exit count.
            state.consecutive_unclean_starts = 0;
        } else {
            let last_seen = if state.last_heartbeat_epoch_secs >= state.last_started_at_epoch_secs {
                state.last_heartbeat_epoch_secs
            } else {
                state.last_started_at_epoch_secs
            };
            let (reason_code, reason_summary) =
                resolve_unclean_reason(&state, &UncleanExitHint::default());
            state.recent_unclean_exits.push(UncleanExitRecord {
                started_at_epoch_secs: state.last_started_at_epoch_secs,
                detected_at_epoch_secs: last_seen,
                last_seen_at_epoch_secs: last_seen,
                pid: state.last_pid,
                app_version: state.app_version.clone(),
                workspace: state.active_workspace.clone(),
                session_id: state.active_session_id.clone(),
                session_title: state.active_session_title.clone(),
                was_executing: state.active_turn_running,
                reason_code,
                reason_summary,
            });
        }
    }
    state
}

pub fn load_crash_sentinel_in_root(state_root: &Path) -> CrashSentinelState {
    let path = sentinel_file_path(state_root);
    let Ok(raw) = fs::read_to_string(&path) else {
        return CrashSentinelState::default();
    };
    let parsed = serde_json::from_str::<CrashSentinelState>(&raw).unwrap_or_default();
    normalize_loaded_sentinel(parsed)
}

fn save_crash_sentinel_in_root(state_root: &Path, state: &CrashSentinelState) {
    let _ = fs::create_dir_all(state_root);
    let path = sentinel_file_path(state_root);
    if let Ok(bytes) = serde_json::to_vec_pretty(state) {
        let _ = cnx_protocol::paths::write_atomic_file_secure(&path, &bytes, false)
            .or_else(|_| fs::write(&path, bytes));
    }
}

fn resolve_unclean_reason(prev: &CrashSentinelState, hint: &UncleanExitHint) -> (String, String) {
    if let (Some(code), Some(summary)) = (
        hint.reason_code.as_deref().filter(|s| !s.trim().is_empty()),
        hint.reason_summary
            .as_deref()
            .filter(|s| !s.trim().is_empty()),
    ) {
        return (code.to_string(), summary.to_string());
    }
    if let Some(sig) = prev
        .pending_signal_reason
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        if let Some(rest) = sig.strip_prefix("rust_panic@") {
            return (
                "rust_panic".to_string(),
                format!("Unhandled Rust panic at {rest}"),
            );
        }
        return (
            "system_or_console_signal".to_string(),
            format!(
                "Terminated after OS/console close signal ({sig}) before clean shutdown finished"
            ),
        );
    }
    (
        "unlogged_forced_termination".to_string(),
        "Process exited without running clean shutdown or crash trap (external TerminateProcess / Task Manager kill / OS force-close / power loss)".to_string(),
    )
}

/// Records process startup with optional forensic hint about any prior abnormal exit.
pub fn mark_startup_begin_with_hint_in_root(
    state_root: &Path,
    now_secs: u64,
    pid: Option<u32>,
    app_version: Option<&str>,
    hint: &UncleanExitHint,
) -> (CrashSentinelState, Option<UncleanExitRecord>) {
    let mut cur = load_crash_sentinel_in_root(state_root);
    let mut recorded_incident = None;

    let had_pending_fatal = cur.pending_signal_reason.is_some();
    let had_post_shutdown_crash =
        !cur.in_progress && hint.has_fresh_crash_log && cur.last_started_at_epoch_secs > 0;
    if cur.in_progress || had_pending_fatal || had_post_shutdown_crash {
        cur.consecutive_unclean_starts = cur.consecutive_unclean_starts.saturating_add(1);
        let (reason_code, reason_summary) = resolve_unclean_reason(&cur, hint);
        let last_seen = if cur.last_heartbeat_epoch_secs >= cur.last_started_at_epoch_secs {
            cur.last_heartbeat_epoch_secs
        } else {
            cur.last_started_at_epoch_secs
        };
        let incident = UncleanExitRecord {
            started_at_epoch_secs: cur.last_started_at_epoch_secs,
            detected_at_epoch_secs: now_secs,
            last_seen_at_epoch_secs: last_seen,
            pid: cur.last_pid,
            app_version: cur.app_version.clone(),
            workspace: cur.active_workspace.clone(),
            session_id: cur.active_session_id.clone(),
            session_title: cur.active_session_title.clone(),
            was_executing: cur.active_turn_running,
            reason_code,
            reason_summary,
        };
        cur.recent_unclean_exits.insert(0, incident.clone());
        if cur.recent_unclean_exits.len() > MAX_RECENT_UNCLEAN_EXITS {
            cur.recent_unclean_exits.truncate(MAX_RECENT_UNCLEAN_EXITS);
        }
        recorded_incident = Some(incident);
    } else {
        cur.consecutive_unclean_starts = 0;
    }

    cur.in_progress = true;
    cur.last_started_at_epoch_secs = now_secs;
    cur.last_heartbeat_epoch_secs = now_secs;
    cur.last_pid = pid;
    if let Some(ver) = app_version.filter(|s| !s.trim().is_empty()) {
        cur.app_version = Some(ver.to_string());
    }
    cur.active_turn_running = false;
    cur.pending_signal_reason = None;
    if cur.consecutive_unclean_starts >= CRASH_LOOP_SAFE_MODE_THRESHOLD {
        cur.safe_mode_recommended = true;
    }
    save_crash_sentinel_in_root(state_root, &cur);
    (cur, recorded_incident)
}

/// Records early process startup. If `consecutive_unclean_starts` reaches
/// `CRASH_LOOP_SAFE_MODE_THRESHOLD`, flags `safe_mode_recommended = true`.
pub fn mark_startup_begin_in_root(state_root: &Path, now_secs: u64) -> CrashSentinelState {
    mark_startup_begin_with_hint_in_root(
        state_root,
        now_secs,
        None,
        None,
        &UncleanExitHint::default(),
    )
    .0
}

/// Marks startup at most once per OS process for `state_root` so switching or opening
/// additional workspaces inside the same live `DesktopShell` never falsely increments
/// `consecutive_unclean_starts`.
pub fn ensure_process_startup_marked_in_root(
    state_root: &Path,
    now_secs: u64,
    pid: u32,
    app_version: &str,
    hint: &UncleanExitHint,
) -> (CrashSentinelState, Option<UncleanExitRecord>) {
    let _ = fs::create_dir_all(state_root);
    let key = normalized_root_key(state_root);
    let first_time_in_process = {
        let mut guard = process_marked_roots()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.insert(key)
    };
    if first_time_in_process {
        mark_startup_begin_with_hint_in_root(
            state_root,
            now_secs,
            Some(pid),
            Some(app_version),
            hint,
        )
    } else {
        (load_crash_sentinel_in_root(state_root), None)
    }
}

/// Updates the active workspace/conversation context and heartbeat timestamp in the sentinel
/// so if the OS forcefully terminates the process later, the next startup can attribute the
/// interrupted workspace, session, and turn state accurately.
pub fn update_active_context_in_root(
    state_root: &Path,
    workspace: Option<&Path>,
    session_id: Option<&str>,
    session_title: Option<&str>,
    turn_running: bool,
    now_secs: u64,
) {
    let mut cur = load_crash_sentinel_in_root(state_root);
    if !cur.in_progress {
        return;
    }
    let next_ws = workspace.map(|p| p.display().to_string());
    let next_sid = session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let next_title = session_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let context_changed = cur.active_workspace != next_ws
        || cur.active_session_id != next_sid
        || cur.active_session_title != next_title
        || cur.active_turn_running != turn_running;
    let heartbeat_due = now_secs.saturating_sub(cur.last_heartbeat_epoch_secs) >= 15;
    if !context_changed && !heartbeat_due {
        return;
    }
    cur.active_workspace = next_ws;
    cur.active_session_id = next_sid;
    cur.active_session_title = next_title;
    cur.active_turn_running = turn_running;
    cur.last_heartbeat_epoch_secs = now_secs;
    save_crash_sentinel_in_root(state_root, &cur);
}

/// Records an OS/console termination signal breadcrumb before shutdown completes.
pub fn record_signal_breadcrumb_in_root(state_root: &Path, signal_reason: &str, now_secs: u64) {
    let mut cur = load_crash_sentinel_in_root(state_root);
    cur.pending_signal_reason = Some(signal_reason.to_string());
    cur.last_heartbeat_epoch_secs = now_secs;
    if signal_reason.starts_with("rust_panic") {
        cur.in_progress = true;
        if cur
            .last_clean_exit_at_epoch_secs
            .is_some_and(|clean_ts| clean_ts >= cur.last_started_at_epoch_secs)
        {
            cur.last_clean_exit_at_epoch_secs = None;
        }
    }
    save_crash_sentinel_in_root(state_root, &cur);
}

/// Records a clean application shutdown, resetting the crash-loop counter while preserving
/// `recent_unclean_exits` history for diagnostic inspection.
pub fn mark_clean_shutdown_in_root(state_root: &Path, now_secs: u64) -> CrashSentinelState {
    {
        let key = normalized_root_key(state_root);
        let mut guard = process_marked_roots()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.remove(&key);
    }
    let mut cur = load_crash_sentinel_in_root(state_root);
    cur.in_progress = false;
    cur.consecutive_unclean_starts = 0;
    cur.safe_mode_recommended = false;
    cur.safe_mode_active = false;
    cur.active_turn_running = false;
    cur.pending_signal_reason = None;
    cur.last_heartbeat_epoch_secs = now_secs;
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
        assert_eq!(s1.consecutive_unclean_starts, 0);
        assert_eq!(s1.unclean_exit_streak(), 0);
        assert!(!s1.safe_mode_recommended);
        assert!(s1.recent_unclean_exits.is_empty());

        update_active_context_in_root(
            dir.path(),
            Some(Path::new("/projects/failure-analysis")),
            Some("sess-438"),
            Some("Failure Analysis Task"),
            true,
            145,
        );

        // Simulate crash (no clean shutdown before next start).
        let s2 = mark_startup_begin_in_root(dir.path(), 200);
        assert_eq!(s2.consecutive_unclean_starts, 1);
        assert!(s2.safe_mode_recommended);
        assert_eq!(s2.unclean_exit_streak(), 1);
        assert_eq!(s2.recent_unclean_exits.len(), 1);
        let inc = &s2.recent_unclean_exits[0];
        assert_eq!(inc.started_at_epoch_secs, 100);
        assert_eq!(inc.last_seen_at_epoch_secs, 145);
        assert_eq!(inc.detected_at_epoch_secs, 200);
        assert_eq!(inc.workspace.as_deref(), Some("/projects/failure-analysis"));
        assert_eq!(inc.session_id.as_deref(), Some("sess-438"));
        assert_eq!(inc.session_title.as_deref(), Some("Failure Analysis Task"));
        assert!(inc.was_executing);
        assert_eq!(inc.reason_code, "unlogged_forced_termination");

        let safe = enter_safe_mode_in_root(dir.path());
        assert!(safe.safe_mode_active);
        assert!(safe.should_skip_heavy_startup_integrations());

        let clean = mark_clean_shutdown_in_root(dir.path(), 300);
        assert_eq!(clean.consecutive_unclean_starts, 0);
        assert!(!clean.safe_mode_active);
        assert!(!clean.safe_mode_recommended);
        assert_eq!(clean.recent_unclean_exits.len(), 1);
    }

    #[test]
    fn ensure_process_startup_marked_is_idempotent_across_workspace_switches() {
        let dir = tempfile::tempdir().unwrap();
        let hint = UncleanExitHint::default();
        let (first, inc1) =
            ensure_process_startup_marked_in_root(dir.path(), 1_000, 4242, "0.40.17", &hint);
        assert_eq!(first.consecutive_unclean_starts, 0);
        assert!(!first.safe_mode_recommended);
        assert!(inc1.is_none());

        // Switching to a second or third workspace in the same running process must NOT
        // treat `in_progress = true` as a crash.
        let (second, inc2) =
            ensure_process_startup_marked_in_root(dir.path(), 1_030, 4242, "0.40.17", &hint);
        assert_eq!(second.consecutive_unclean_starts, 0);
        assert!(!second.safe_mode_recommended);
        assert!(inc2.is_none());

        // Clean shutdown resets the process guard so a subsequent process cycle starts fresh.
        let clean = mark_clean_shutdown_in_root(dir.path(), 1_100);
        assert!(!clean.in_progress);
        assert_eq!(clean.consecutive_unclean_starts, 0);
    }

    #[test]
    fn legacy_one_based_or_unbackfilled_sentinels_never_expose_nonzero_count_with_empty_exits() {
        let dir = tempfile::tempdir().unwrap();
        let path = sentinel_file_path(dir.path());

        fs::write(
            &path,
            r#"{"consecutive_unclean_starts":1,"in_progress":true,"last_started_at_epoch_secs":500,"recent_unclean_exits":[]}"#,
        )
        .unwrap();
        let migrated_clean = load_crash_sentinel_in_root(dir.path());
        assert_eq!(migrated_clean.consecutive_unclean_starts, 0);
        assert!(migrated_clean.recent_unclean_exits.is_empty());

        fs::write(
            &path,
            r#"{"consecutive_unclean_starts":1,"in_progress":false,"last_started_at_epoch_secs":500,"last_heartbeat_epoch_secs":540,"recent_unclean_exits":[]}"#,
        )
        .unwrap();
        let backfilled = load_crash_sentinel_in_root(dir.path());
        assert_eq!(backfilled.consecutive_unclean_starts, 1);
        assert_eq!(backfilled.recent_unclean_exits.len(), 1);
        assert_eq!(
            backfilled.recent_unclean_exits[0].reason_code,
            "unlogged_forced_termination"
        );
    }

    #[test]
    fn format_epoch_utc_formats_civil_timestamps_accurately() {
        assert_eq!(format_epoch_utc(0), "unknown");
        assert_eq!(format_epoch_utc(1_798_103_309), "2026-12-24 09:08:29 UTC");
    }
}
