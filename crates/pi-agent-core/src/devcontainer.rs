//! Local DevContainer discovery (`.devcontainer/devcontainer.json`) and lifecycle helpers.

use crate::ssh_bridge::{DirectRemoteConfig, DirectRemoteMode};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevContainerSpec {
    pub config_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dockerfile: Option<String>,
    pub workspace_folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_user: Option<String>,
    #[serde(default)]
    pub forward_ports: Vec<u16>,
    #[serde(default)]
    pub container_env: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_create_command: Option<String>,
}

pub fn strip_jsonc_comments(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < chars.len() {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

pub fn discover_devcontainer(workspace: &Path) -> Option<DevContainerSpec> {
    let candidates = [
        workspace.join(".devcontainer").join("devcontainer.json"),
        workspace.join(".devcontainer.json"),
    ];
    let config_path = candidates.into_iter().find(|p| p.is_file())?;
    let raw = std::fs::read_to_string(&config_path).ok()?;
    let stripped = strip_jsonc_comments(&raw);
    let val: Value = serde_json::from_str(&stripped).ok()?;

    let name = val
        .get("name")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let image = val
        .get("image")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let dockerfile = val
        .get("dockerFile")
        .or_else(|| val.get("dockerfile"))
        .or_else(|| val.pointer("/build/dockerfile"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let workspace_folder = val
        .get("workspaceFolder")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/workspace".into());
    let remote_user = val
        .get("remoteUser")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let forward_ports = val
        .get("forwardPorts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_u64().and_then(|n| u16::try_from(n).ok()))
                .collect()
        })
        .unwrap_or_default();
    let mut container_env = HashMap::new();
    if let Some(obj) = val.get("containerEnv").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                container_env.insert(k.clone(), s.to_string());
            }
        }
    }
    let post_create_command = match val.get("postCreateCommand") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Array(arr)) => Some(
            arr.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => None,
    };

    Some(DevContainerSpec {
        config_path,
        name,
        image,
        dockerfile,
        workspace_folder,
        remote_user,
        forward_ports,
        container_env,
        post_create_command,
    })
}

pub fn detect_container_runtime() -> Option<&'static str> {
    let paths = std::env::var_os("PATH")?;
    for bin in ["docker", "podman"] {
        if std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file()) {
            return Some(bin);
        }
    }
    None
}

pub fn container_name_for_workspace(workspace: &Path) -> String {
    let base = workspace
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("workspace");
    let slug: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("codex-devc-{}", slug.trim_matches('-'))
}

pub async fn start_or_attach_devcontainer(
    workspace: &Path,
    spec: &DevContainerSpec,
) -> Result<DirectRemoteConfig> {
    let runtime = detect_container_runtime()
        .context("Neither 'docker' nor 'podman' was found in PATH to run DevContainer")?;
    let container_name = container_name_for_workspace(workspace);

    // Check if already running.
    let inspect = Command::new(runtime)
        .args(["inspect", "-f", "{{.State.Running}}", &container_name])
        .output()
        .await;
    let already_running = inspect
        .as_ref()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true");

    if !already_running {
        let image = if let Some(img) = &spec.image {
            img.clone()
        } else if let Some(df) = &spec.dockerfile {
            let tag = format!("{container_name}:latest");
            let df_dir = spec.config_path.parent().unwrap_or(workspace);
            let build_out = Command::new(runtime)
                .args(["build", "-t", &tag, "-f", df, "."])
                .current_dir(df_dir)
                .output()
                .await
                .context("Failed to build DevContainer image from Dockerfile")?;
            if !build_out.status.success() {
                bail!(
                    "DevContainer image build failed: {}",
                    String::from_utf8_lossy(&build_out.stderr).trim()
                );
            }
            tag
        } else {
            "mcr.microsoft.com/devcontainers/base:ubuntu".to_string()
        };

        let _ = Command::new(runtime)
            .args(["rm", "-f", &container_name])
            .output()
            .await;

        let mount = format!("{}:{}", workspace.display(), spec.workspace_folder);
        let mut args = vec![
            "run".to_string(),
            "-d".into(),
            "--name".into(),
            container_name.clone(),
            "-v".into(),
            mount,
            "-w".into(),
            spec.workspace_folder.clone(),
        ];
        for (k, v) in &spec.container_env {
            args.push("-e".into());
            args.push(format!("{k}={v}"));
        }
        for port in &spec.forward_ports {
            args.push("-p".into());
            args.push(format!("{port}:{port}"));
        }
        args.push(image);
        args.extend(["sleep".into(), "infinity".into()]);

        let run_out = Command::new(runtime)
            .args(&args)
            .output()
            .await
            .context("Failed to start DevContainer")?;
        if !run_out.status.success() {
            bail!(
                "Failed to launch DevContainer: {}",
                String::from_utf8_lossy(&run_out.stderr).trim()
            );
        }

        if let Some(post_cmd) = spec.post_create_command.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let _ = Command::new(runtime)
                .args(["exec", &container_name, "sh", "-lc", post_cmd])
                .output()
                .await;
        }
    }

    Ok(DirectRemoteConfig {
        enabled: true,
        mode: DirectRemoteMode::DockerExec,
        target: container_name,
        remote_workdir: spec.workspace_folder.clone(),
        ssh_port: 22,
        identity_file: String::new(),
    })
}

pub async fn stop_devcontainer(workspace: &Path) -> Result<()> {
    let runtime = detect_container_runtime()
        .context("Neither 'docker' nor 'podman' found in PATH")?;
    let name = container_name_for_workspace(workspace);
    let out = Command::new(runtime)
        .args(["rm", "-f", &name])
        .output()
        .await?;
    if !out.status.success() {
        bail!(
            "Failed to stop DevContainer '{name}': {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_jsonc_devcontainer_spec() {
        let dir = tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".devcontainer")).unwrap();
        std::fs::write(
            dir.path().join(".devcontainer/devcontainer.json"),
            r#"{
              // Single line comment
              "name": "Rust Env",
              /* Multi-line
                 comment */
              "image": "mcr.microsoft.com/devcontainers/rust:1",
              "workspaceFolder": "/workspaces/app",
              "forwardPorts": [3000, 8080],
              "containerEnv": { "RUST_LOG": "info" },
              "postCreateCommand": "cargo --version"
            }"#,
        )
        .unwrap();

        let spec = discover_devcontainer(dir.path()).unwrap();
        assert_eq!(spec.name.as_deref(), Some("Rust Env"));
        assert_eq!(
            spec.image.as_deref(),
            Some("mcr.microsoft.com/devcontainers/rust:1")
        );
        assert_eq!(spec.workspace_folder, "/workspaces/app");
        assert_eq!(spec.forward_ports, vec![3000, 8080]);
        assert_eq!(spec.container_env.get("RUST_LOG").map(String::as_str), Some("info"));
        assert_eq!(spec.post_create_command.as_deref(), Some("cargo --version"));
    }
}
