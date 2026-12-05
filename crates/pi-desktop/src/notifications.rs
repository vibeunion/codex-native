use std::process::{Command, Stdio};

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

pub fn send_desktop_notification(title: &str, body: &str) {
    if cfg!(test) {
        return;
    }
    let clean_title = escape_applescript_string(title);
    let clean_body = escape_applescript_string(body);
    if clean_title.is_empty() && clean_body.is_empty() {
        return;
    }

    #[cfg(target_os = "macos")]
    {
        let script = format!("display notification \"{clean_body}\" with title \"{clean_title}\"");
        let _ = Command::new("osascript")
            .args(["-e", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }

    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("notify-send")
            .args([clean_title.as_str(), clean_body.as_str()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }

    #[cfg(target_os = "windows")]
    {
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $n = New-Object System.Windows.Forms.NotifyIcon; \
             $n.Icon = [System.Drawing.SystemIcons]::Information; \
             $n.Visible = $true; \
             $n.ShowBalloonTip(4000, '{}', '{}', [System.Windows.Forms.ToolTipIcon]::Info)",
            clean_title.replace('\'', "''"),
            clean_body.replace('\'', "''"),
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

pub fn speak_completion_summary(text: &str) {
    if cfg!(test) {
        return;
    }
    let clean: String = text
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .collect::<String>()
        .trim()
        .chars()
        .take(160)
        .collect();
    if clean.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("say")
            .arg(&clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("spd-say")
            .arg(&clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let script = format!(
            "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak('{}')",
            clean.replace('\'', "''")
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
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
            let _ = Command::new("afplay")
                .arg(sound_file)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
    #[cfg(target_os = "linux")]
    {
        let event = match kind {
            NotificationSoundKind::Completed => "complete",
            NotificationSoundKind::NeedsApproval => "dialog-information",
            NotificationSoundKind::Error => "dialog-error",
        };
        let _ = Command::new("canberra-gtk-play")
            .args(["-i", event])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let ps_sound = match kind {
            NotificationSoundKind::Completed => "Asterisk",
            NotificationSoundKind::NeedsApproval => "Exclamation",
            NotificationSoundKind::Error => "Hand",
        };
        let cmd = format!("[System.Media.SystemSounds]::{ps_sound}.Play()");
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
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
}
