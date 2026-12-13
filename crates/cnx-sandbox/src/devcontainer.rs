//! Local DevContainer discovery (`.devcontainer/devcontainer.json`) and lifecycle helpers.

use crate::ssh_bridge::{
    run_tokio_cmd_bounded, validate_safe_cli_value, DirectRemoteConfig, DirectRemoteMode,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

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
    let config_path = candidates.into_iter().find(|p| {
        std::fs::symlink_metadata(p)
            .map(|m| {
                !m.file_type().is_symlink() && m.file_type().is_file() && m.len() <= 512 * 1024
            })
            .unwrap_or(false)
    })?;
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

pub use crate::container_runtime::detect_container_runtime;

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

fn validate_devcontainer_dockerfile_path(df: &str) -> Result<()> {
    let trimmed = df.trim();
    anyhow::ensure!(
        !trimmed.is_empty(),
        "DevContainer dockerfile must not be empty"
    );
    validate_safe_cli_value(trimmed, "DevContainer dockerfile", true)?;
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!(
                    "DevContainer dockerfile path cannot escape configuration directory: {trimmed}"
                );
            }
        }
    }
    Ok(())
}

fn validate_devcontainer_spec(spec: &DevContainerSpec) -> Result<()> {
    anyhow::ensure!(
        !spec.workspace_folder.trim().is_empty(),
        "DevContainer workspaceFolder must not be empty"
    );
    validate_safe_cli_value(
        spec.workspace_folder.trim(),
        "DevContainer workspaceFolder",
        true,
    )?;
    if let Some(img) = &spec.image {
        validate_safe_cli_value(img.trim(), "DevContainer image", false)?;
    }
    if let Some(df) = &spec.dockerfile {
        validate_devcontainer_dockerfile_path(df)?;
    }
    for (k, v) in &spec.container_env {
        anyhow::ensure!(
            !k.is_empty()
                && !k.contains('=')
                && !k.contains('\0')
                && !k.contains('\n')
                && !k.contains('\r'),
            "Invalid DevContainer containerEnv key '{k}'"
        );
        anyhow::ensure!(
            !v.contains('\0'),
            "Invalid NUL byte in DevContainer containerEnv value for '{k}'"
        );
    }
    Ok(())
}

pub async fn start_or_attach_devcontainer(
    workspace: &Path,
    spec: &DevContainerSpec,
) -> Result<DirectRemoteConfig> {
    validate_devcontainer_spec(spec)?;
    let runtime = detect_container_runtime()
        .context("Neither 'docker' nor 'podman' was found in PATH to run DevContainer")?;
    let container_name = container_name_for_workspace(workspace);

    // Check if already running.
    let inspect_args = vec![
        "inspect".to_string(),
        "-f".to_string(),
        "{{.State.Running}}".to_string(),
        container_name.clone(),
    ];
    let inspect = run_tokio_cmd_bounded(
        runtime,
        &inspect_args,
        None,
        None,
        Duration::from_secs(15),
        64 * 1024,
        64 * 1024,
    )
    .await;
    let already_running = inspect
        .as_ref()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true");

    if !already_running {
        let image = if let Some(img) = &spec.image {
            img.trim().to_string()
        } else if let Some(df) = &spec.dockerfile {
            let tag = format!("{container_name}:latest");
            let canon_ws = std::fs::canonicalize(workspace)
                .context("Failed to canonicalize DevContainer workspace")?;
            let df_dir = spec.config_path.parent().unwrap_or(workspace);
            let canon_df_dir = std::fs::canonicalize(df_dir)
                .context("Failed to canonicalize DevContainer build context")?;
            anyhow::ensure!(
                canon_df_dir.starts_with(&canon_ws),
                "DevContainer build context escapes workspace"
            );
            let df_path = df_dir.join(df.trim());
            let canon_df = std::fs::canonicalize(&df_path)
                .context("DevContainer Dockerfile does not exist")?;
            anyhow::ensure!(
                canon_df.starts_with(&canon_ws),
                "DevContainer Dockerfile escapes workspace"
            );
            let build_args = vec![
                "build".to_string(),
                "-t".to_string(),
                tag.clone(),
                "-f".to_string(),
                canon_df.to_string_lossy().into_owned(),
                ".".to_string(),
            ];
            let build_out = run_tokio_cmd_bounded(
                runtime,
                &build_args,
                Some(&canon_df_dir),
                None,
                Duration::from_secs(300),
                256 * 1024,
                256 * 1024,
            )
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

        let rm_args = vec!["rm".to_string(), "-f".to_string(), container_name.clone()];
        let _ = run_tokio_cmd_bounded(
            runtime,
            &rm_args,
            None,
            None,
            Duration::from_secs(15),
            64 * 1024,
            64 * 1024,
        )
        .await;

        let mount = format!("{}:{}", workspace.display(), spec.workspace_folder.trim());
        let mut args = vec![
            "run".to_string(),
            "-d".into(),
            "--name".into(),
            container_name.clone(),
            "-v".into(),
            mount,
            "-w".into(),
            spec.workspace_folder.trim().to_string(),
        ];
        for (k, v) in &spec.container_env {
            args.push("-e".into());
            args.push(format!("{k}={v}"));
        }
        for port in &spec.forward_ports {
            args.push("-p".into());
            args.push(format!("127.0.0.1:{port}:{port}"));
        }
        args.push(image);
        args.extend(["sleep".into(), "infinity".into()]);

        let run_out = run_tokio_cmd_bounded(
            runtime,
            &args,
            None,
            None,
            Duration::from_secs(60),
            256 * 1024,
            256 * 1024,
        )
        .await
        .context("Failed to start DevContainer")?;
        if !run_out.status.success() {
            bail!(
                "Failed to launch DevContainer: {}",
                String::from_utf8_lossy(&run_out.stderr).trim()
            );
        }

        if let Some(post_cmd) = spec
            .post_create_command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let exec_args = vec![
                "exec".to_string(),
                container_name.clone(),
                "sh".to_string(),
                "-lc".to_string(),
                post_cmd.to_string(),
            ];
            let _ = run_tokio_cmd_bounded(
                runtime,
                &exec_args,
                None,
                None,
                Duration::from_secs(300),
                256 * 1024,
                256 * 1024,
            )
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
        ssh_multiplex: false,
    })
}

pub async fn stop_devcontainer(workspace: &Path) -> Result<()> {
    let runtime =
        detect_container_runtime().context("Neither 'docker' nor 'podman' found in PATH")?;
    let name = container_name_for_workspace(workspace);
    let args = vec!["rm".to_string(), "-f".to_string(), name.clone()];
    let out = run_tokio_cmd_bounded(
        runtime,
        &args,
        None,
        None,
        Duration::from_secs(15),
        64 * 1024,
        64 * 1024,
    )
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
        assert_eq!(
            spec.container_env.get("RUST_LOG").map(String::as_str),
            Some("info")
        );
        assert_eq!(spec.post_create_command.as_deref(), Some("cargo --version"));
    }

    #[test]
    fn rejects_malicious_devcontainer_image_and_escaping_dockerfile() {
        let dir = tempdir().unwrap();
        let bad_img = DevContainerSpec {
            config_path: dir.path().join(".devcontainer/devcontainer.json"),
            name: None,
            image: Some("--privileged".into()),
            dockerfile: None,
            workspace_folder: "/workspace".into(),
            remote_user: None,
            forward_ports: vec![],
            container_env: HashMap::new(),
            post_create_command: None,
        };
        assert!(validate_devcontainer_spec(&bad_img).is_err());

        let bad_df = DevContainerSpec {
            image: None,
            dockerfile: Some("../../etc/passwd".into()),
            ..bad_img.clone()
        };
        assert!(validate_devcontainer_spec(&bad_df).is_err());

        let ok_spec = DevContainerSpec {
            image: Some("rust:1".into()),
            dockerfile: Some("Dockerfile.dev".into()),
            ..bad_img
        };
        assert!(validate_devcontainer_spec(&ok_spec).is_ok());
    }
}
