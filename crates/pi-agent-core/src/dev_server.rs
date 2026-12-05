use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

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
                } else if workspace.join("bun.lockb").exists() || workspace.join("bun.lock").exists() {
                    "bun"
                } else {
                    "npm run"
                };
                for (script_key, default_port) in [("dev", 5173u16), ("start", 3000u16), ("preview", 4173u16)] {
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
    let re = Regex::new(r"https?://(?:localhost|127\.0\.0\.1|0\.0\.0\.0):\d{2,5}(?:/[^\s\x1b]*)?").ok()?;
    let m = re.find(line)?.as_str();
    Some(m.replace("0.0.0.0", "localhost"))
}

#[derive(Default)]
struct InnerState {
    child: Option<Child>,
    command: String,
    detected_url: Option<String>,
    logs: VecDeque<String>,
}

pub struct DevServerManager {
    inner: Arc<Mutex<InnerState>>,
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
        }
    }

    fn spawn_log_reader<R: std::io::Read + Send + 'static>(
        reader: R,
        state: Arc<Mutex<InnerState>>,
    ) {
        std::thread::Builder::new()
            .name("dev-server-logs".into())
            .spawn(move || {
                let buf = BufReader::new(reader);
                for line in buf.lines().map_while(Result::ok) {
                    if let Ok(mut guard) = state.lock() {
                        if guard.detected_url.is_none() {
                            if let Some(url) = detect_listening_url_in_output(&line) {
                                guard.detected_url = Some(url);
                            }
                        }
                        if guard.logs.len() >= MAX_DEV_SERVER_LOGS {
                            guard.logs.pop_front();
                        }
                        guard.logs.push_back(line);
                    }
                }
            })
            .ok();
    }

    pub fn start(&self, workspace: &Path, command: &str) -> Result<()> {
        let cmd_str = command.trim();
        anyhow::ensure!(!cmd_str.is_empty(), "Dev server command must not be empty");
        self.stop();

        #[cfg(target_os = "windows")]
        let mut child = Command::new("cmd")
            .args(["/C", cmd_str])
            .current_dir(workspace)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Failed to start `{cmd_str}`"))?;

        #[cfg(not(target_os = "windows"))]
        let mut child = Command::new("sh")
            .args(["-lc", cmd_str])
            .current_dir(workspace)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Failed to start `{cmd_str}`"))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        {
            let mut guard = self.inner.lock().unwrap();
            guard.child = Some(child);
            guard.command = cmd_str.to_string();
            guard.detected_url = detect_listening_url_in_output(cmd_str);
            guard.logs.clear();
            guard
                .logs
                .push_back(format!("$ {cmd_str} (in {})", workspace.display()));
        }

        if let Some(out) = stdout {
            Self::spawn_log_reader(out, self.inner.clone());
        }
        if let Some(err) = stderr {
            Self::spawn_log_reader(err, self.inner.clone());
        }
        Ok(())
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(mut child) = guard.child.take() {
                let _ = child.kill();
                let _ = child.wait();
                guard.logs.push_back("[dev server stopped]".into());
            }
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
        assert!(presets.iter().any(|p| p.command == "pnpm dev" && p.default_port == 5173));
        assert!(presets.iter().any(|p| p.command == "cargo run"));

        assert_eq!(
            detect_listening_url_in_output("  ➜  Local:   http://127.0.0.1:5173/app").as_deref(),
            Some("http://127.0.0.1:5173/app")
        );
        assert_eq!(
            detect_listening_url_in_output("Listening on http://0.0.0.0:3000").as_deref(),
            Some("http://localhost:3000")
        );
    }
}
