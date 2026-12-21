//! Cross-platform idle sleep prevention bound to the host process lifecycle.
//!
//! - Windows: dedicated background power-assertion thread holding
//!   `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` and releasing it on stop/drop.
//! - macOS: `/usr/bin/caffeinate -i -w <current_pid>` auto-reaped by the kernel on exit.
//! - Linux: `systemd-inhibit --what=idle` child process terminated on stop/drop.

use std::process::Child;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::{Command, Stdio};
use std::sync::Mutex;
#[cfg(target_os = "windows")]
use std::sync::{Arc, Condvar};

#[cfg(target_os = "windows")]
const ES_CONTINUOUS: u32 = 0x8000_0000;
#[cfg(target_os = "windows")]
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

#[cfg(target_os = "windows")]
extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

#[cfg(target_os = "windows")]
struct Win32SleepGuard {
    stop_signal: Arc<(Mutex<bool>, Condvar)>,
    join_handle: Option<std::thread::JoinHandle<()>>,
}

#[cfg(target_os = "windows")]
impl Win32SleepGuard {
    fn spawn() -> Option<Self> {
        let stop_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_signal = Arc::clone(&stop_signal);
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<bool>(1);
        let join_handle = std::thread::Builder::new()
            .name("cnx-keep-awake-win32".to_string())
            .spawn(move || {
                // SAFETY: SetThreadExecutionState is a thread-local Win32 power API taking a bitmask.
                let prev = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                if prev == 0 {
                    let _ = ready_tx.send(false);
                    return;
                }
                let _ = ready_tx.send(true);
                let (lock, cvar) = &*worker_signal;
                let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !*stopped {
                    let (next_guard, _) = cvar
                        .wait_timeout(stopped, std::time::Duration::from_secs(45))
                        .unwrap_or_else(|e| e.into_inner());
                    stopped = next_guard;
                    if !*stopped {
                        // Refresh periodically in case group policy or power state transitions reset assertions.
                        unsafe {
                            let _ = SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
                        }
                    }
                }
                unsafe {
                    let _ = SetThreadExecutionState(ES_CONTINUOUS);
                }
            })
            .ok()?;
        match ready_rx.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(true) => Some(Self {
                stop_signal,
                join_handle: Some(join_handle),
            }),
            _ => {
                let (lock, cvar) = &*stop_signal;
                *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
                cvar.notify_all();
                let _ = join_handle.join();
                None
            }
        }
    }

    fn stop(&mut self) {
        let (lock, cvar) = &*self.stop_signal;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cvar.notify_all();
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for Win32SleepGuard {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct KeepAwakeController {
    child: Mutex<Option<Child>>,
    #[cfg(target_os = "windows")]
    win32_guard: Mutex<Option<Win32SleepGuard>>,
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
            #[cfg(target_os = "windows")]
            win32_guard: Mutex::new(None),
        }
    }

    pub fn is_supported() -> bool {
        #[cfg(target_os = "windows")]
        {
            true
        }
        #[cfg(target_os = "macos")]
        {
            std::path::Path::new("/usr/bin/caffeinate").is_file()
        }
        #[cfg(target_os = "linux")]
        {
            std::path::Path::new("/usr/bin/systemd-inhibit").is_file()
                || std::path::Path::new("/bin/systemd-inhibit").is_file()
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            false
        }
    }

    pub fn backend_mechanism_label() -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "SetThreadExecutionState"
        }
        #[cfg(target_os = "macos")]
        {
            "caffeinate"
        }
        #[cfg(target_os = "linux")]
        {
            "systemd-inhibit"
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            "unsupported"
        }
    }

    pub fn is_active(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            return self
                .win32_guard
                .lock()
                .ok()
                .is_some_and(|guard| guard.is_some());
        }
        #[cfg(not(target_os = "windows"))]
        {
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
    }

    /// Synchronizes the OS idle-sleep assertion with `should_keep_awake`.
    pub fn set_active(&self, should_keep_awake: bool) -> bool {
        if cfg!(test) {
            return false;
        }
        #[cfg(target_os = "windows")]
        {
            let Ok(mut guard) = self.win32_guard.lock() else {
                return false;
            };
            if !should_keep_awake {
                if let Some(mut active) = guard.take() {
                    active.stop();
                }
                return false;
            }
            if guard.is_some() {
                return true;
            }
            if let Some(spawned) = Win32SleepGuard::spawn() {
                *guard = Some(spawned);
                true
            } else {
                false
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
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
}

impl Drop for KeepAwakeController {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if let Ok(mut guard) = self.win32_guard.lock() {
            if let Some(mut active) = guard.take() {
                active.stop();
            }
        }
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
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
        assert!(!KeepAwakeController::backend_mechanism_label().is_empty());
    }
}
