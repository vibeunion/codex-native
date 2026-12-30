use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const MAX_DEV_SERVER_LOGS: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevServerPreset {
    pub name: String,
    pub command: String,
    pub default_port: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevServerSnapshot {
    pub running: bool,
    pub command: String,
    pub detected_url: Option<String>,
    pub logs: Vec<String>,
}

pub fn detect_dev_server_presets(workspace: &Path) -> Vec<DevServerPreset> {
    let mut presets = Vec::new();
    let pkg_path = workspace.join("package.json");
    if let Ok(raw) = std::fs::read_to_string(&pkg_path) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(scripts) = val.get("scripts").and_then(|s| s.as_object()) {
                let runner = if workspace.join("pnpm-lock.yaml").exists() {
                    "pnpm"
                } else if workspace.join("yarn.lock").exists() {
                    "yarn"
                } else if workspace.join("bun.lockb").exists()
                    || workspace.join("bun.lock").exists()
                {
                    "bun"
                } else {
                    "npm run"
                };
                for (script_key, default_port) in
                    [("dev", 5173u16), ("start", 3000u16), ("preview", 4173u16)]
                {
                    if scripts.contains_key(script_key) {
                        presets.push(DevServerPreset {
                            name: format!("Node ({script_key})"),
                            command: format!("{runner} {script_key}"),
                            default_port,
                        });
                    }
                }
            }
        }
    }
    if workspace.join("Cargo.toml").exists() {
        presets.push(DevServerPreset {
            name: "Cargo Run".into(),
            command: "cargo run".into(),
            default_port: 8080,
        });
    }
    if workspace.join("manage.py").exists() {
        presets.push(DevServerPreset {
            name: "Django Server".into(),
            command: "python3 manage.py runserver".into(),
            default_port: 8000,
        });
    } else if workspace.join("pyproject.toml").exists() {
        presets.push(DevServerPreset {
            name: "Python FastAPI/Uvicorn".into(),
            command: "python3 -m uvicorn main:app --reload --port 8000".into(),
            default_port: 8000,
        });
    }
    if let Ok(makefile) = std::fs::read_to_string(workspace.join("Makefile")) {
        for target in ["dev", "serve"] {
            if makefile
                .lines()
                .any(|l| l.starts_with(&format!("{target}:")))
            {
                presets.push(DevServerPreset {
                    name: format!("Make ({target})"),
                    command: format!("make {target}"),
                    default_port: 8080,
                });
            }
        }
    }
    if workspace.join("index.html").exists() && presets.is_empty() {
        presets.push(DevServerPreset {
            name: "Static HTTP Server".into(),
            command: "python3 -m http.server 8000".into(),
            default_port: 8000,
        });
    }
    presets
}

pub fn detect_listening_url_in_output(line: &str) -> Option<String> {
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    let re = URL_RE.get_or_init(|| {
        Regex::new(r"https?://(?:localhost|127\.0\.0\.1|0\.0\.0\.0):\d{2,5}(?:/[^\s\x1b]*)?")
            .expect("valid dev server url regex")
    });
    let m = re.find(line)?.as_str();
    Some(m.replace("0.0.0.0", "localhost"))
}

#[derive(Default)]
struct InnerState {
    child: Option<Child>,
    command: String,
    detected_url: Option<String>,
    logs: VecDeque<String>,
    generation: u64,
}

pub struct DevServerManager {
    inner: Arc<Mutex<InnerState>>,
    version: Arc<AtomicU64>,
}

impl Default for DevServerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DevServerManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(InnerState::default())),
            version: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    fn spawn_log_reader<R: std::io::Read + Send + 'static>(
        reader: R,
        state: Arc<Mutex<InnerState>>,
        version: Arc<AtomicU64>,
        expected_gen: u64,
    ) {
        std::thread::Builder::new()
            .name("dev-server-logs".into())
            .spawn(move || {
                let buf = BufReader::new(reader);
                for line in buf.lines().map_while(Result::ok) {
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.generation != expected_gen {
                        break;
                    }
                    if guard.detected_url.is_none() {
                        if let Some(url) = detect_listening_url_in_output(&line) {
                            guard.detected_url = Some(url);
                        }
                    }
                    if guard.logs.len() >= MAX_DEV_SERVER_LOGS {
                        guard.logs.pop_front();
                    }
                    guard.logs.push_back(line);
                    version.fetch_add(1, Ordering::Release);
                }
            })
            .ok();
    }

    pub fn start(&self, workspace: &Path, command: &str) -> Result<()> {
        let cmd_str = command.trim();
        anyhow::ensure!(!cmd_str.is_empty(), "Dev server command must not be empty");
        self.stop();

        #[cfg(target_os = "windows")]
        let mut cmd = {
            let mut c = Command::new("cmd.exe");
            cnx_protocol::process::hide_std_console_window(&mut c);
            cnx_sandbox::sandbox::apply_windows_cmd_invocation(&mut c, cmd_str);
            c
        };

        #[cfg(not(target_os = "windows"))]
        let mut cmd = {
            use std::os::unix::process::CommandExt as _;
            let mut c = Command::new("sh");
            c.args(["-lc", cmd_str]);
            c.process_group(0);
            c
        };

        let mut child = cmd
            .current_dir(workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Failed to start `{cmd_str}`"))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let gen = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.generation = guard.generation.wrapping_add(1);
            guard.child = Some(child);
            guard.command = cmd_str.to_string();
            guard.detected_url = detect_listening_url_in_output(cmd_str);
            guard.logs.clear();
            guard
                .logs
                .push_back(format!("$ {cmd_str} (in {})", workspace.display()));
            self.version.fetch_add(1, Ordering::Release);
            guard.generation
        };

        if let Some(out) = stdout {
            Self::spawn_log_reader(out, self.inner.clone(), self.version.clone(), gen);
        }
        if let Some(err) = stderr {
            Self::spawn_log_reader(err, self.inner.clone(), self.version.clone(), gen);
        }
        Ok(())
    }

    pub fn stop(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.generation = guard.generation.wrapping_add(1);
        if let Some(mut child) = guard.child.take() {
            #[cfg(unix)]
            {
                let pid = child.id();
                if pid > 0 {
                    unsafe {
                        libc::kill(-(pid as i32), libc::SIGKILL);
                    }
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            guard.logs.push_back("[dev server stopped]".into());
            self.version.fetch_add(1, Ordering::Release);
        }
    }

    pub fn is_running(&self) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        match guard.child.as_mut() {
            Some(c) => match c.try_wait() {
                Ok(None) => true,
                Ok(Some(status)) => {
                    guard.child = None;
                    guard
                        .logs
                        .push_back(format!("[dev server exited with {status}]"));
                    self.version.fetch_add(1, Ordering::Release);
                    false
                }
                Err(_) => false,
            },
            None => false,
        }
    }

    pub fn restart(&self, workspace: &Path, command: &str) -> Result<()> {
        self.stop();
        self.start(workspace, command)
    }

    pub fn snapshot(&self) -> DevServerSnapshot {
        let Ok(mut guard) = self.inner.lock() else {
            return DevServerSnapshot::default();
        };
        let running = match guard.child.as_mut() {
            Some(c) => match c.try_wait() {
                Ok(None) => true,
                Ok(Some(status)) => {
                    guard.child = None;
                    guard
                        .logs
                        .push_back(format!("[dev server exited with {status}]"));
                    self.version.fetch_add(1, Ordering::Release);
                    false
                }
                Err(_) => false,
            },
            None => false,
        };
        DevServerSnapshot {
            running,
            command: guard.command.clone(),
            detected_url: guard.detected_url.clone(),
            logs: guard.logs.iter().cloned().collect(),
        }
    }

    pub fn is_available_check() -> Result<()> {
        if cfg!(target_os = "windows") || cfg!(unix) {
            Ok(())
        } else {
            bail!("Dev server spawning unsupported on this target")
        }
    }
}

impl Drop for DevServerManager {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_presets_and_listening_urls() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts": {"dev": "vite", "start": "node server.js"}}"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();

        let presets = detect_dev_server_presets(dir.path());
        assert!(presets
            .iter()
            .any(|p| p.command == "pnpm dev" && p.default_port == 5173));
        assert!(presets.iter().any(|p| p.command == "cargo run"));

        assert_eq!(
            detect_listening_url_in_output("  ➜  Local:   http://127.0.0.1:5173/app").as_deref(),
            Some("http://127.0.0.1:5173/app")
        );
        assert_eq!(
            detect_listening_url_in_output("Listening on http://0.0.0.0:3000").as_deref(),
            Some("http://localhost:3000")
        );

        let mgr = DevServerManager::new();
        assert_eq!(mgr.version(), 0);
        assert!(!mgr.is_running());
    }

    #[cfg(unix)]
    #[test]
    fn start_stop_isolates_reader_generations_and_kills_process_group() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("child.pid");
        let mgr = DevServerManager::new();
        let cmd = format!(
            "sleep 30 & echo $! > {}; echo old_line; wait",
            marker.display()
        );
        mgr.start(dir.path(), &cmd).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !marker.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        mgr.stop();
        mgr.start(dir.path(), "echo new_line; sleep 1").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(120));
        let snap = mgr.snapshot();
        assert!(snap.logs.iter().any(|l| l.contains("new_line")));
        assert!(!snap.logs.iter().any(|l| l.contains("old_line")));
        mgr.stop();
    }
}
