use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_CONCURRENT_NOTIFICATION_REAPERS: usize = 4;
const NOTIFICATION_REAPER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
static ACTIVE_NOTIFICATION_REAPERS: AtomicUsize = AtomicUsize::new(0);

struct NotificationReaperSlot;
impl Drop for NotificationReaperSlot {
    fn drop(&mut self) {
        ACTIVE_NOTIFICATION_REAPERS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn spawn_reaped_with_timeout(mut cmd: Command, timeout: std::time::Duration) -> bool {
    let prev = ACTIVE_NOTIFICATION_REAPERS.fetch_add(1, Ordering::AcqRel);
    if prev >= MAX_CONCURRENT_NOTIFICATION_REAPERS {
        ACTIVE_NOTIFICATION_REAPERS.fetch_sub(1, Ordering::AcqRel);
        return false;
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match cmd.spawn() {
        Ok(mut child) => {
            if std::thread::Builder::new()
                .name("notif-reap".into())
                .spawn(move || {
                    let _slot = NotificationReaperSlot;
                    let deadline = std::time::Instant::now() + timeout;
                    while std::time::Instant::now() < deadline {
                        match child.try_wait() {
                            Ok(Some(_)) | Err(_) => return,
                            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                        }
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                })
                .is_err()
            {
                ACTIVE_NOTIFICATION_REAPERS.fetch_sub(1, Ordering::AcqRel);
                return false;
            }
            true
        }
        Err(_) => {
            ACTIVE_NOTIFICATION_REAPERS.fetch_sub(1, Ordering::AcqRel);
            false
        }
    }
}

fn spawn_reaped(cmd: Command) -> bool {
    spawn_reaped_with_timeout(cmd, NOTIFICATION_REAPER_TIMEOUT)
}

#[cfg(test)]
pub fn escape_applescript_string(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .collect();
    let truncated: String = cleaned.trim().chars().take(240).collect();
    truncated.replace('\\', "\\\\").replace('"', "\\\"")
}

fn sanitize_notification_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .collect::<String>()
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

pub fn send_desktop_notification(title: &str, body: &str) {
    if cfg!(test) {
        return;
    }
    let clean_title = sanitize_notification_text(title, 240);
    let clean_body = sanitize_notification_text(body, 240);
    if clean_title.is_empty() && clean_body.is_empty() {
        return;
    }

    #[cfg(target_os = "macos")]
    {
        let script =
            "on run argv\n  display notification (item 2 of argv) with title (item 1 of argv)\nend run";
        let mut cmd = Command::new("osascript");
        cmd.args(["-e", script, "--", &clean_title, &clean_body]);
        spawn_reaped(cmd);
    }

    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("notify-send");
        cmd.args(["--", clean_title.as_str(), clean_body.as_str()]);
        spawn_reaped(cmd);
    }

    #[cfg(target_os = "windows")]
    {
        let script = "Add-Type -AssemblyName System.Windows.Forms; \
             $n = New-Object System.Windows.Forms.NotifyIcon; \
             $n.Icon = [System.Drawing.SystemIcons]::Information; \
             $n.Visible = $true; \
             $n.ShowBalloonTip(4000, $env:CN_NOTIFY_TITLE, $env:CN_NOTIFY_BODY, [System.Windows.Forms.ToolTipIcon]::Info)";
        let mut cmd = Command::new("powershell");
        cnx_protocol::hide_std_console_window(&mut cmd);
        cmd.env("CN_NOTIFY_TITLE", &clean_title)
            .env("CN_NOTIFY_BODY", &clean_body)
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", script]);
        spawn_reaped(cmd);
    }
}

pub fn speak_completion_summary(text: &str) {
    speak_text_aloud_bounded(text, 160, NOTIFICATION_REAPER_TIMEOUT);
}

pub fn speak_text_aloud(text: &str) {
    let stripped: String = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("```"))
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['*', '`', '#', '_'], "");
    speak_text_aloud_bounded(&stripped, 1400, std::time::Duration::from_secs(75));
}

#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    allow(clippy::needless_return)
)]
pub fn stop_speaking_aloud() {
    if cfg!(test) {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("killall");
        cmd.arg("say");
        spawn_reaped_with_timeout(cmd, std::time::Duration::from_secs(2));
    }
    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("spd-say");
        cmd.arg("-S");
        spawn_reaped_with_timeout(cmd, std::time::Duration::from_secs(2));
    }
}

fn speak_text_aloud_bounded(text: &str, max_chars: usize, timeout: std::time::Duration) {
    if cfg!(test) {
        return;
    }
    let clean = sanitize_notification_text(text, max_chars);
    if clean.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("say");
        cmd.args(["--", &clean]);
        spawn_reaped_with_timeout(cmd, timeout);
    }
    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("spd-say");
        cmd.args(["--", &clean]);
        spawn_reaped_with_timeout(cmd, timeout);
    }
    #[cfg(target_os = "windows")]
    {
        let script = "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak($env:CN_SPEAK_TEXT)";
        let mut cmd = Command::new("powershell");
        cnx_protocol::hide_std_console_window(&mut cmd);
        cmd.env("CN_SPEAK_TEXT", &clean).args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ]);
        spawn_reaped_with_timeout(cmd, timeout);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationSoundKind {
    Completed,
    NeedsApproval,
    Error,
}

pub fn play_notification_chime(kind: NotificationSoundKind) {
    if cfg!(test) {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let sound_file = match kind {
            NotificationSoundKind::Completed => "/System/Library/Sounds/Glass.aiff",
            NotificationSoundKind::NeedsApproval => "/System/Library/Sounds/Ping.aiff",
            NotificationSoundKind::Error => "/System/Library/Sounds/Basso.aiff",
        };
        if std::path::Path::new(sound_file).is_file() {
            let mut cmd = Command::new("afplay");
            cmd.arg(sound_file);
            spawn_reaped(cmd);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let event = match kind {
            NotificationSoundKind::Completed => "complete",
            NotificationSoundKind::NeedsApproval => "dialog-information",
            NotificationSoundKind::Error => "dialog-error",
        };
        let mut cmd = Command::new("canberra-gtk-play");
        cmd.args(["-i", event]);
        spawn_reaped(cmd);
    }
    #[cfg(target_os = "windows")]
    {
        let ps_sound = match kind {
            NotificationSoundKind::Completed => "Asterisk",
            NotificationSoundKind::NeedsApproval => "Exclamation",
            NotificationSoundKind::Error => "Hand",
        };
        let cmd_arg = format!("[System.Media.SystemSounds]::{ps_sound}.Play()");
        let mut cmd = Command::new("powershell");
        cnx_protocol::hide_std_console_window(&mut cmd);
        cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &cmd_arg]);
        spawn_reaped(cmd);
    }
}

/// Writes an atomic JSON snapshot (`~/.codex-native/tray-status.json`) for OS menubar/tray companions.
pub fn write_tray_status_snapshot(
    running_threads: usize,
    pending_approvals: usize,
    failed_automations: usize,
    latest_update: Option<&str>,
) {
    if cfg!(test) {
        return;
    }
    let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
    else {
        return;
    };
    let dir = home.join(".codex-native");
    let _ = std::fs::create_dir_all(&dir);
    let payload = serde_json::json!({
        "running_threads": running_threads,
        "pending_approvals": pending_approvals,
        "failed_automations": failed_automations,
        "latest_update": latest_update,
        "updated_at": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    });
    let _ = std::fs::write(
        dir.join("tray-status.json"),
        serde_json::to_string_pretty(&payload).unwrap_or_default(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_applescript_string_handles_quotes_backslashes_and_newlines() {
        let escaped = escape_applescript_string("Done: \"src\\main.rs\"\nNext line\r\tOK");
        assert_eq!(escaped, "Done: \\\"src\\\\main.rs\\\" Next line  OK");
    }

    #[test]
    fn escape_applescript_string_truncates_utf8_safely() {
        let long = "中".repeat(300);
        let escaped = escape_applescript_string(&long);
        assert_eq!(escaped.chars().count(), 240);
    }

    #[test]
    fn spawn_reaped_reaps_children_and_resets_counter() {
        let cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "echo ok"]);
            c
        } else {
            Command::new("true")
        };
        assert!(spawn_reaped(cmd));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while ACTIVE_NOTIFICATION_REAPERS.load(Ordering::Acquire) > 0
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(ACTIVE_NOTIFICATION_REAPERS.load(Ordering::Acquire), 0);
    }

    #[cfg(unix)]
    #[test]
    fn spawn_reaped_with_timeout_kills_stalled_child_and_releases_slot() {
        let mut cmd = Command::new("sleep");
        cmd.arg("5");
        assert!(spawn_reaped_with_timeout(
            cmd,
            std::time::Duration::from_millis(120)
        ));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while ACTIVE_NOTIFICATION_REAPERS.load(Ordering::Acquire) > 0
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(ACTIVE_NOTIFICATION_REAPERS.load(Ordering::Acquire), 0);
    }
}
