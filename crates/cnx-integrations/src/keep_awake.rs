//! Cross-platform idle sleep prevention (`Keep this Mac awake`) bound to the host PID.
//!
//! On macOS, spawns `/usr/bin/caffeinate -i -w <current_pid>` so the kernel automatically
//! reaps the power assertion if the host process exits or crashes unexpectedly.

use std::process::Child;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::{Command, Stdio};
use std::sync::Mutex;

pub struct KeepAwakeController {
    child: Mutex<Option<Child>>,
}

impl Default for KeepAwakeController {
    fn default() -> Self {
        Self::new()
    }
}

impl KeepAwakeController {
    pub fn new() -> Self {
        Self {
            child: Mutex::new(None),
        }
    }

    pub fn is_supported() -> bool {
        #[cfg(target_os = "macos")]
        {
            std::path::Path::new("/usr/bin/caffeinate").is_file()
        }
        #[cfg(target_os = "linux")]
        {
            std::path::Path::new("/usr/bin/systemd-inhibit").is_file()
                || std::path::Path::new("/bin/systemd-inhibit").is_file()
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            false
        }
    }

    pub fn is_active(&self) -> bool {
        let Ok(mut guard) = self.child.lock() else {
            return false;
        };
        if let Some(child) = guard.as_mut() {
            match child.try_wait() {
                Ok(None) => return true,
                _ => {
                    *guard = None;
                }
            }
        }
        false
    }

    /// Synchronizes the OS idle-sleep assertion with `should_keep_awake`.
    pub fn set_active(&self, should_keep_awake: bool) -> bool {
        if cfg!(test) {
            return false;
        }
        let Ok(mut guard) = self.child.lock() else {
            return false;
        };
        if let Some(existing) = guard.as_mut() {
            if existing.try_wait().ok().flatten().is_some() {
                *guard = None;
            }
        }
        if !should_keep_awake {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return false;
        }
        if guard.is_some() {
            return true;
        }
        if let Some(spawned) = spawn_keep_awake_helper() {
            *guard = Some(spawned);
            true
        } else {
            false
        }
    }
}

impl Drop for KeepAwakeController {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

fn spawn_keep_awake_helper() -> Option<Child> {
    #[cfg(target_os = "macos")]
    {
        let pid = std::process::id().to_string();
        Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    }
    #[cfg(target_os = "linux")]
    {
        let bin = if std::path::Path::new("/usr/bin/systemd-inhibit").is_file() {
            "/usr/bin/systemd-inhibit"
        } else if std::path::Path::new("/bin/systemd-inhibit").is_file() {
            "/bin/systemd-inhibit"
        } else {
            return None;
        };
        Command::new(bin)
            .args([
                "--what=idle",
                "--who=Codex Native",
                "--why=Remote control or background agent run active",
                "sleep",
                "2147483647",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_awake_controller_is_safe_and_idempotent_under_tests() {
        let ctrl = KeepAwakeController::new();
        assert!(!ctrl.is_active());
        // Under cfg!(test), set_active intentionally avoids spawning external daemons.
        assert!(!ctrl.set_active(true));
        assert!(!ctrl.set_active(false));
        let _ = KeepAwakeController::is_supported();
    }
}
