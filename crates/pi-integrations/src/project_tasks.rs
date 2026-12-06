//! Zero-config project task scanner for `package.json`, `Cargo.toml`,
//! `Makefile`, `pyproject.toml`, and `justfile`.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectTaskKind {
    Test,
    Build,
    Lint,
    Dev,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTaskSpec {
    pub id: String,
    pub label: String,
    pub command: String,
    pub kind: ProjectTaskKind,
    pub source: String,
}

fn classify_task_kind(name: &str) -> ProjectTaskKind {
    let lower = name.to_ascii_lowercase();
    if lower.contains("test") || lower.contains("spec") || lower.contains("pytest") {
        ProjectTaskKind::Test
    } else if lower.contains("build") || lower.contains("check") || lower.contains("compile") {
        ProjectTaskKind::Build
    } else if lower.contains("lint")
        || lower.contains("clippy")
        || lower.contains("fmt")
        || lower.contains("format")
        || lower.contains("typecheck")
        || lower.contains("ruff")
        || lower.contains("mypy")
    {
        ProjectTaskKind::Lint
    } else if lower == "dev" || lower == "start" || lower == "serve" || lower == "run" {
        ProjectTaskKind::Dev
    } else {
        ProjectTaskKind::Custom
    }
}

fn detect_node_runner(workspace: &Path) -> &'static str {
    if workspace.join("pnpm-lock.yaml").exists() {
        "pnpm"
    } else if workspace.join("yarn.lock").exists() {
        "yarn"
    } else if workspace.join("bun.lockb").exists() || workspace.join("bun.lock").exists() {
        "bun run"
    } else {
        "npm run"
    }
}

pub fn discover_project_tasks(workspace: &Path) -> Vec<ProjectTaskSpec> {
    let mut tasks = Vec::new();
    let mut seen = HashSet::<(String, String)>::new();
    let mut push_task = |label: String, command: String, kind: ProjectTaskKind, source: &str| {
        if tasks.len() >= 16 {
            return;
        }
        let key = (label.clone(), command.clone());
        if seen.insert(key) {
            tasks.push(ProjectTaskSpec {
                id: format!("task-{}", tasks.len()),
                label,
                command,
                kind,
                source: source.to_string(),
            });
        }
    };

    fn read_workspace_manifest_bounded(
        workspace: &Path,
        filename: &str,
        max_bytes: u64,
    ) -> Option<String> {
        let root = std::fs::canonicalize(workspace).ok()?;
        let path = root.join(filename);
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > max_bytes {
            return None;
        }
        let canon = std::fs::canonicalize(&path).ok()?;
        if !canon.starts_with(&root) {
            return None;
        }
        std::fs::read_to_string(&canon).ok()
    }

    fn is_safe_package_script_name(name: &str) -> bool {
        !name.is_empty()
            && !name.starts_with('-')
            && name.len() <= 128
            && name.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '@' | '-')
            })
    }

    // 1. Node / TypeScript (`package.json`)
    if let Some(raw) = read_workspace_manifest_bounded(workspace, "package.json", 512 * 1024) {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(scripts) = json.get("scripts").and_then(|v| v.as_object()) {
                let runner = detect_node_runner(workspace);
                let priority = ["test", "build", "lint", "typecheck", "dev", "start"];
                for &name in &priority {
                    if scripts.contains_key(name) {
                        let cmd = if runner == "npm run" && name == "test" {
                            "npm test".to_string()
                        } else if runner == "yarn" {
                            format!("yarn {name}")
                        } else {
                            format!("{runner} {name}")
                        };
                        push_task(
                            name.to_string(),
                            cmd,
                            classify_task_kind(name),
                            "package.json",
                        );
                    }
                }
                for name in scripts.keys() {
                    if !priority.contains(&name.as_str()) && is_safe_package_script_name(name) {
                        let cmd = if runner == "yarn" {
                            format!("yarn {name}")
                        } else {
                            format!("{runner} {name}")
                        };
                        push_task(name.clone(), cmd, classify_task_kind(name), "package.json");
                    }
                }
            }
        }
    }

    // 2. Rust (`Cargo.toml`)
    if workspace.join("Cargo.toml").exists() {
        push_task(
            "cargo check".into(),
            "cargo check".into(),
            ProjectTaskKind::Build,
            "Cargo.toml",
        );
        push_task(
            "cargo test".into(),
            "cargo test".into(),
            ProjectTaskKind::Test,
            "Cargo.toml",
        );
        push_task(
            "cargo clippy".into(),
            "cargo clippy --all-targets".into(),
            ProjectTaskKind::Lint,
            "Cargo.toml",
        );
    }

    // 3. Python (`pyproject.toml`)
    if let Some(raw) = read_workspace_manifest_bounded(workspace, "pyproject.toml", 512 * 1024) {
        let lower = raw.to_ascii_lowercase();
        let runner = if workspace.join("uv.lock").exists() {
            "uv run "
        } else {
            ""
        };
        if lower.contains("pytest") || workspace.join("tests").is_dir() {
            push_task(
                "pytest".into(),
                format!("{runner}pytest"),
                ProjectTaskKind::Test,
                "pyproject.toml",
            );
        }
        if lower.contains("ruff") {
            push_task(
                "ruff check".into(),
                format!("{runner}ruff check ."),
                ProjectTaskKind::Lint,
                "pyproject.toml",
            );
        }
        if lower.contains("mypy") {
            push_task(
                "mypy".into(),
                format!("{runner}mypy ."),
                ProjectTaskKind::Lint,
                "pyproject.toml",
            );
        }
    }

    // 4. `Makefile`
    if let Some(raw) = read_workspace_manifest_bounded(workspace, "Makefile", 512 * 1024) {
        for line in raw.lines() {
            if line.starts_with(char::is_whitespace) || line.trim_start().starts_with('#') {
                continue;
            }
            if let Some((target, _rest)) = line.split_once(':') {
                let name = target.trim();
                if !name.is_empty()
                    && !name.starts_with('.')
                    && !name.contains('=')
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                {
                    push_task(
                        format!("make {name}"),
                        format!("make {name}"),
                        classify_task_kind(name),
                        "Makefile",
                    );
                }
            }
        }
    }

    // 5. `justfile`
    if let Some(raw) = read_workspace_manifest_bounded(workspace, "justfile", 512 * 1024) {
        for line in raw.lines() {
            let trimmed = line.trim();
            if line.starts_with(char::is_whitespace)
                || trimmed.is_empty()
                || trimmed.starts_with('#')
            {
                continue;
            }
            if let Some((head, _)) = trimmed.split_once(':') {
                let name = head.split_whitespace().next().unwrap_or("");
                if !name.is_empty()
                    && !name.contains('=')
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                {
                    push_task(
                        format!("just {name}"),
                        format!("just {name}"),
                        classify_task_kind(name),
                        "justfile",
                    );
                }
            }
        }
    }

    tasks
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn discovers_package_json_cargo_and_makefile_tasks() {
        let dir = tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"test":"vitest","build":"vite build","lint":"eslint ."}}"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "lockfileVersion: '9.0'").unwrap();
        std::fs::write(
            dir.path().join("Makefile"),
            "fmt:\n\techo fmt\n.PHONY: fmt\n",
        )
        .unwrap();

        let found = discover_project_tasks(dir.path());
        assert!(found
            .iter()
            .any(|t| t.command == "pnpm test" && t.kind == ProjectTaskKind::Test));
        assert!(found
            .iter()
            .any(|t| t.command == "pnpm build" && t.kind == ProjectTaskKind::Build));
        assert!(found
            .iter()
            .any(|t| t.command == "make fmt" && t.kind == ProjectTaskKind::Lint));
    }

    #[test]
    fn skips_malicious_package_script_keys() {
        let dir = tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"test":"vitest","build; rm -rf /":"echo pwn","--help":"echo pwn","good:lint":"eslint ."}}"#,
        )
        .unwrap();
        let found = discover_project_tasks(dir.path());
        assert!(found.iter().any(|t| t.command.ends_with("good:lint")));
        assert!(!found.iter().any(|t| t.command.contains("rm -rf")));
        assert!(!found.iter().any(|t| t.command.contains("--help")));
    }
}
