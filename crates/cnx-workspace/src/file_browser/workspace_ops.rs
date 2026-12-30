use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyItem {
    pub ecosystem: String,
    pub name: String,
    pub version_req: String,
    pub dev: bool,
    pub latest: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceDependencyReport {
    pub items: Vec<DependencyItem>,
    pub manifests_found: Vec<String>,
}

pub fn parse_cargo_toml_dependencies(raw: &str) -> Vec<DependencyItem> {
    let mut out = Vec::new();
    let mut section = String::new();
    for raw_line in raw.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        let is_dev = section == "dev-dependencies" || section.ends_with(".dev-dependencies");
        let is_dep = section == "dependencies"
            || section == "workspace.dependencies"
            || section == "build-dependencies"
            || section.ends_with(".dependencies")
            || is_dev;
        if !is_dep {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let name = k.trim().trim_matches('"').trim_matches('\'');
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        let val = v.trim();
        let ver = if val.starts_with('"') {
            val.trim_matches('"').to_string()
        } else if let Some(idx) = val.find("version") {
            let after = &val[idx + "version".len()..];
            if let Some((_, rhs)) = after.split_once('=') {
                let q = rhs.trim();
                if let Some(stripped) = q.strip_prefix('"') {
                    stripped.split('"').next().unwrap_or("*").to_string()
                } else {
                    "*".to_string()
                }
            } else {
                "*".to_string()
            }
        } else if val.contains("workspace") {
            "workspace".to_string()
        } else if val.contains("path") {
            "path".to_string()
        } else {
            val.chars().take(24).collect()
        };
        out.push(DependencyItem {
            ecosystem: "Cargo".to_string(),
            name: name.to_string(),
            version_req: ver,
            dev: is_dev,
            latest: None,
        });
    }
    out
}

pub fn parse_package_json_dependencies(raw: &str) -> Vec<DependencyItem> {
    let mut out = Vec::new();
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return out;
    };
    for (field, dev) in [("dependencies", false), ("devDependencies", true)] {
        if let Some(obj) = val.get(field).and_then(|v| v.as_object()) {
            for (name, ver) in obj {
                out.push(DependencyItem {
                    ecosystem: "npm".to_string(),
                    name: name.clone(),
                    version_req: ver.as_str().unwrap_or("*").to_string(),
                    dev,
                    latest: None,
                });
            }
        }
    }
    out
}

pub fn parse_pyproject_dependencies(raw: &str) -> Vec<DependencyItem> {
    let mut out = Vec::new();
    let mut in_project = false;
    let mut in_deps_array = false;
    for raw_line in raw.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_project = line == "[project]";
            in_deps_array = false;
            continue;
        }
        if !in_project {
            continue;
        }
        if !in_deps_array && line.starts_with("dependencies") && line.contains('[') {
            in_deps_array = !line.contains(']');
            let inside = line.split_once('[').map(|(_, r)| r).unwrap_or("");
            collect_pyproject_dep_strings(inside, &mut out);
            continue;
        }
        if in_deps_array {
            collect_pyproject_dep_strings(line, &mut out);
            if line.contains(']') {
                in_deps_array = false;
            }
        }
    }
    out
}

fn collect_pyproject_dep_strings(segment: &str, out: &mut Vec<DependencyItem>) {
    let mut rest = segment;
    while let Some(q1) = rest.find('"').or_else(|| rest.find('\'')) {
        let quote = rest.as_bytes()[q1] as char;
        let after = &rest[q1 + 1..];
        let Some(q2) = after.find(quote) else {
            break;
        };
        let entry = after[..q2].trim();
        if !entry.is_empty() {
            let split_idx = entry
                .find(['>', '<', '=', '~', '!', '[', ';', ' '])
                .unwrap_or(entry.len());
            let name = entry[..split_idx].trim();
            let req = entry[split_idx..].trim();
            if !name.is_empty() {
                out.push(DependencyItem {
                    ecosystem: "Python".to_string(),
                    name: name.to_string(),
                    version_req: if req.is_empty() {
                        "*".to_string()
                    } else {
                        req.to_string()
                    },
                    dev: false,
                    latest: None,
                });
            }
        }
        rest = &after[q2 + 1..];
    }
}

pub fn inspect_workspace_dependencies(workspace: &Path) -> WorkspaceDependencyReport {
    let mut report = WorkspaceDependencyReport::default();
    let cargo_path = workspace.join("Cargo.toml");
    if let Ok(raw) = std::fs::read_to_string(&cargo_path) {
        report.manifests_found.push("Cargo.toml".to_string());
        report.items.extend(parse_cargo_toml_dependencies(&raw));
    }
    let pkg_path = workspace.join("package.json");
    if let Ok(raw) = std::fs::read_to_string(&pkg_path) {
        report.manifests_found.push("package.json".to_string());
        report.items.extend(parse_package_json_dependencies(&raw));
    }
    let py_path = workspace.join("pyproject.toml");
    if let Ok(raw) = std::fs::read_to_string(&py_path) {
        report.manifests_found.push("pyproject.toml".to_string());
        report.items.extend(parse_pyproject_dependencies(&raw));
    }
    report
}

pub fn check_outdated_dependencies(
    workspace: &Path,
) -> anyhow::Result<Vec<(String, String, String)>> {
    let mut outdated = Vec::new();
    if workspace.join("package.json").is_file() {
        if let Ok(out) = super::run_command_bounded(
            "npm",
            &["outdated", "--json"],
            Some(workspace),
            std::time::Duration::from_secs(30),
            512 * 1024,
        ) {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Ok(serde_json::Value::Object(map)) =
                serde_json::from_str::<serde_json::Value>(text.trim())
            {
                for (pkg, info) in map {
                    let cur = info
                        .get("current")
                        .and_then(|v| v.as_str())
                        .unwrap_or("?")
                        .to_string();
                    let lat = info
                        .get("latest")
                        .and_then(|v| v.as_str())
                        .unwrap_or("?")
                        .to_string();
                    outdated.push((pkg, cur, lat));
                }
            }
        }
    }
    if workspace.join("Cargo.toml").is_file() {
        if let Ok(out) = super::run_command_bounded(
            "cargo",
            &["outdated", "--format", "json"],
            Some(workspace),
            std::time::Duration::from_secs(30),
            512 * 1024,
        ) {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(text.trim()) {
                    if let Some(arr) = val.get("dependencies").and_then(|v| v.as_array()) {
                        for dep in arr {
                            let name = dep.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            let cur = dep.get("project").and_then(|v| v.as_str()).unwrap_or("?");
                            let lat = dep.get("latest").and_then(|v| v.as_str()).unwrap_or("?");
                            if !name.is_empty() {
                                outdated.push((name.to_string(), cur.to_string(), lat.to_string()));
                            }
                        }
                    }
                }
            }
        }
    }
    if workspace.join("pyproject.toml").is_file() {
        if let Ok(out) = super::run_command_bounded(
            "pip",
            &["list", "--outdated", "--format", "json"],
            Some(workspace),
            std::time::Duration::from_secs(30),
            512 * 1024,
        ) {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Ok(serde_json::Value::Array(arr)) =
                    serde_json::from_str::<serde_json::Value>(text.trim())
                {
                    for dep in arr {
                        let name = dep.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let cur = dep.get("version").and_then(|v| v.as_str()).unwrap_or("?");
                        let lat = dep
                            .get("latest_version")
                            .and_then(|v| v.as_str())
                            .unwrap_or("?");
                        if !name.is_empty() {
                            outdated.push((name.to_string(), cur.to_string(), lat.to_string()));
                        }
                    }
                }
            }
        }
    }
    Ok(outdated)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildCacheEntry {
    pub rel_path: String,
    pub kind: String,
    pub size_bytes: u64,
}

const BUILD_CACHE_WHITELIST: &[&str] = &[
    "target",
    "node_modules",
    ".next",
    "dist",
    "build",
    ".turbo",
    ".nuxt",
    ".parcel-cache",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".venv",
];

fn dir_size_bounded(root: &Path, max_entries: usize) -> u64 {
    let mut total = 0u64;
    let mut count = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            count += 1;
            if count > max_entries {
                return total;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

pub fn scan_workspace_build_caches(workspace: &Path) -> Vec<BuildCacheEntry> {
    let mut found = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    queue.push_back((workspace.to_path_buf(), 0usize));

    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = rd
            .flatten()
            .filter_map(|e| {
                let ft = e.file_type().ok()?;
                if ft.is_symlink() || !ft.is_dir() {
                    return None;
                }
                let p = e.path();
                let name = p.file_name().and_then(|s| s.to_str())?;
                if name == ".git" {
                    return None;
                }
                Some(p)
            })
            .collect();
        children.sort();
        for p in children {
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if BUILD_CACHE_WHITELIST.contains(&name) {
                if let Ok(rel) = p.strip_prefix(workspace) {
                    let size_bytes = dir_size_bounded(&p, 50_000);
                    found.push(BuildCacheEntry {
                        rel_path: rel.to_string_lossy().replace('\\', "/"),
                        kind: name.to_string(),
                        size_bytes,
                    });
                }
            } else if depth < 3 {
                queue.push_back((p, depth + 1));
            }
        }
    }
    found.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });
    found
}

pub fn clean_workspace_build_cache(workspace: &Path, rel_path: &str) -> anyhow::Result<u64> {
    let clean = rel_path.trim().trim_matches('/');
    anyhow::ensure!(!clean.is_empty(), "Empty cache path");
    let rel = Path::new(clean);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => anyhow::bail!("Invalid cache path: {rel_path}"),
        }
    }
    let base_name = rel
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("Invalid cache directory name"))?;
    anyhow::ensure!(
        BUILD_CACHE_WHITELIST.contains(&base_name),
        "Directory '{base_name}' is not in build-cache clean whitelist"
    );
    let candidate = workspace.join(rel);
    let sym_meta = std::fs::symlink_metadata(&candidate)?;
    anyhow::ensure!(
        !sym_meta.file_type().is_symlink() && sym_meta.is_dir(),
        "Cache path must be a real directory"
    );
    let canon_ws = std::fs::canonicalize(workspace)?;
    let canon_target = std::fs::canonicalize(&candidate)?;
    anyhow::ensure!(
        canon_target.starts_with(&canon_ws) && canon_target != canon_ws,
        "Refusing to delete outside workspace"
    );
    let reclaimed = dir_size_bounded(&canon_target, 50_000);
    std::fs::remove_dir_all(&canon_target)?;
    Ok(reclaimed)
}

pub fn format_bytes_human(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceQualityTool {
    pub id: String,
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QualityRunResult {
    pub tool_label: String,
    pub success: bool,
    pub exit_code: i32,
    pub output: String,
}

pub fn detect_workspace_quality_tools(workspace: &Path) -> Vec<WorkspaceQualityTool> {
    let mut tools = Vec::new();
    if workspace.join("Cargo.toml").is_file() {
        tools.push(WorkspaceQualityTool {
            id: "cargo-clippy".to_string(),
            label: "Clippy".to_string(),
            program: "cargo".to_string(),
            args: vec!["clippy".to_string(), "--all-targets".to_string()],
        });
        tools.push(WorkspaceQualityTool {
            id: "cargo-fmt-check".to_string(),
            label: "Fmt Check".to_string(),
            program: "cargo".to_string(),
            args: vec![
                "fmt".to_string(),
                "--all".to_string(),
                "--".to_string(),
                "--check".to_string(),
            ],
        });
    }
    if let Ok(raw) = std::fs::read_to_string(workspace.join("package.json")) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(scripts) = val.get("scripts").and_then(|v| v.as_object()) {
                for (script_name, label) in [
                    ("lint", "npm lint"),
                    ("typecheck", "Typecheck"),
                    ("format:check", "Format Check"),
                ] {
                    if scripts.contains_key(script_name) {
                        tools.push(WorkspaceQualityTool {
                            id: format!("npm-{script_name}"),
                            label: label.to_string(),
                            program: "npm".to_string(),
                            args: vec!["run".to_string(), script_name.to_string()],
                        });
                    }
                }
            }
        }
    }
    if workspace.join("pyproject.toml").is_file() || workspace.join("ruff.toml").is_file() {
        tools.push(WorkspaceQualityTool {
            id: "ruff-check".to_string(),
            label: "Ruff".to_string(),
            program: "ruff".to_string(),
            args: vec!["check".to_string(), ".".to_string()],
        });
    }
    tools
}

pub fn run_workspace_quality_tool(
    workspace: &Path,
    tool: &WorkspaceQualityTool,
) -> anyhow::Result<QualityRunResult> {
    let arg_refs: Vec<&str> = tool.args.iter().map(String::as_str).collect();
    let out = super::run_command_bounded(
        &tool.program,
        &arg_refs,
        Some(workspace),
        std::time::Duration::from_secs(120),
        256 * 1024,
    )?;
    let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !stderr.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&stderr);
    }
    let mut end = combined.len().min(16 * 1024);
    while end > 0 && !combined.is_char_boundary(end) {
        end -= 1;
    }
    let truncated = combined.len() > end || out.stdout_truncated || out.stderr_truncated;
    let clipped = if truncated {
        format!("{}\n... (truncated)", &combined[..end])
    } else if combined.trim().is_empty() {
        "(no output)".to_string()
    } else {
        combined
    };
    Ok(QualityRunResult {
        tool_label: tool.label.clone(),
        success: out.status.success(),
        exit_code: out.status.code().unwrap_or(-1),
        output: clipped,
    })
}

pub fn redact_diagnostic_text(raw: &str) -> String {
    let mut out = raw.to_string();
    for marker in ["/Users/", "/home/", "C:\\Users\\"] {
        while let Some(pos) = out.find(marker) {
            let after = &out[pos + marker.len()..];
            let sep = if marker.contains('\\') { '\\' } else { '/' };
            if let Some(next_sep) = after.find(sep) {
                let replace_end = pos + marker.len() + next_sep;
                out.replace_range(pos..replace_end, "~");
            } else {
                break;
            }
        }
    }
    for prefix in ["ghp_", "github_pat_", "sk-", "AKIA"] {
        let mut offset = 0usize;
        while let Some(rel) = out[offset..].find(prefix) {
            let start = offset + rel;
            let tail = &out[start + prefix.len()..];
            let tok_len: usize = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .map(char::len_utf8)
                .sum();
            if tok_len >= 12 {
                let end = start + prefix.len() + tok_len;
                let replacement = format!("{prefix}***REDACTED***");
                out.replace_range(start..end, &replacement);
                offset = start + replacement.len();
            } else {
                offset = start + prefix.len();
            }
        }
    }
    out
}

fn probe_tool_version(program: &str, arg: &str) -> String {
    match super::run_command_bounded(
        program,
        &[arg],
        None,
        std::time::Duration::from_secs(5),
        64 * 1024,
    ) {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .unwrap_or("ok")
            .trim()
            .to_string(),
        _ => "not installed".to_string(),
    }
}

pub fn collect_local_environment_report(
    workspace: &Path,
    active_branch: &str,
    last_error: Option<&str>,
) -> String {
    let git_ver = match cnx_protocol::git_env::probe_host_git_status() {
        cnx_protocol::git_env::HostGitStatus::Installed { version, .. } => version,
        cnx_protocol::git_env::HostGitStatus::NotInstalled => format!(
            "not installed (install: `{}`)",
            cnx_protocol::git_env::git_install_command_for_current_os()
        ),
    };
    let gh_ver = probe_tool_version("gh", "--version");
    let rust_ver = probe_tool_version("rustc", "--version");
    let node_ver = probe_tool_version("node", "--version");
    let py_ver = probe_tool_version("python3", "--version");

    let ws_redacted = redact_diagnostic_text(&workspace.display().to_string());
    let mut md = format!(
        "## Local Diagnostic Report\n\
         - **OS / Arch**: {} / {}\n\
         - **Workspace**: `{}`\n\
         - **Active Branch**: `{}`\n\
         - **Git**: {}\n\
         - **GitHub CLI**: {}\n\
         - **Rust**: {}\n\
         - **Node**: {}\n\
         - **Python**: {}\n",
        std::env::consts::OS,
        std::env::consts::ARCH,
        ws_redacted,
        if active_branch.trim().is_empty() {
            "(unknown)"
        } else {
            active_branch.trim()
        },
        git_ver,
        gh_ver,
        rust_ver,
        node_ver,
        py_ver
    );
    if let Some(err) = last_error.map(str::trim).filter(|s| !s.is_empty()) {
        let clipped: String = redact_diagnostic_text(err).chars().take(1200).collect();
        md.push_str(&format!("\n### Recent Error\n```\n{clipped}\n```\n"));
    }
    md
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepeatRunIteration {
    pub run_index: usize,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub output_tail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepeatRunReport {
    pub command: String,
    pub total_runs: usize,
    pub passed: usize,
    pub failed: usize,
    pub min_ms: u64,
    pub avg_ms: u64,
    pub max_ms: u64,
    pub first_failure_output: String,
    pub iterations: Vec<RepeatRunIteration>,
}

pub fn summarize_repeat_runs(
    command: String,
    iterations: Vec<RepeatRunIteration>,
) -> RepeatRunReport {
    let total_runs = iterations.len();
    if total_runs == 0 {
        return RepeatRunReport {
            command,
            ..Default::default()
        };
    }
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut min_ms = u64::MAX;
    let mut max_ms = 0u64;
    let mut sum_ms = 0u64;
    let mut first_failure_output = String::new();
    for it in &iterations {
        if it.exit_code == 0 {
            passed += 1;
        } else {
            failed += 1;
            if first_failure_output.is_empty() {
                first_failure_output = it.output_tail.clone();
            }
        }
        min_ms = min_ms.min(it.duration_ms);
        max_ms = max_ms.max(it.duration_ms);
        sum_ms = sum_ms.saturating_add(it.duration_ms);
    }
    RepeatRunReport {
        command,
        total_runs,
        passed,
        failed,
        min_ms: if min_ms == u64::MAX { 0 } else { min_ms },
        avg_ms: sum_ms / total_runs as u64,
        max_ms,
        first_failure_output,
        iterations,
    }
}

async fn read_tail_bounded(
    mut stream: impl tokio::io::AsyncRead + Unpin,
    max_tail_bytes: usize,
) -> std::io::Result<Vec<u8>> {
    use std::collections::VecDeque;
    use tokio::io::AsyncReadExt;

    let mut ring = VecDeque::with_capacity(max_tail_bytes.min(8192));
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if max_tail_bytes == 0 {
            continue;
        }
        if n >= max_tail_bytes {
            ring.clear();
            ring.extend(&buf[n - max_tail_bytes..n]);
            truncated = true;
        } else {
            let overflow = ring.len().saturating_add(n).saturating_sub(max_tail_bytes);
            if overflow > 0 {
                ring.drain(..overflow);
                truncated = true;
            }
            ring.extend(&buf[..n]);
        }
    }
    if truncated {
        while ring
            .front()
            .is_some_and(|b| (b & 0b1100_0000) == 0b1000_0000)
        {
            ring.pop_front();
        }
    }
    Ok(ring.into_iter().collect())
}

pub async fn run_command_repeatedly(
    workspace: PathBuf,
    command: String,
    count: usize,
) -> anyhow::Result<RepeatRunReport> {
    const MAX_REPEAT_STREAM_TAIL_BYTES: usize = 64 * 1024;
    let cmd_str = command.trim().to_string();
    anyhow::ensure!(!cmd_str.is_empty(), "Command is empty");
    let runs = count.clamp(1, 20);
    let mut iterations = Vec::with_capacity(runs);

    for run_idx in 1..=runs {
        let start = std::time::Instant::now();
        let mut proc = {
            #[cfg(target_os = "windows")]
            {
                let mut c = tokio::process::Command::new("cmd.exe");
                cnx_protocol::process::hide_tokio_console_window(&mut c);
                cnx_sandbox::sandbox::apply_windows_cmd_invocation(c.as_std_mut(), &cmd_str);
                c
            }
            #[cfg(not(target_os = "windows"))]
            {
                let mut c = tokio::process::Command::new("sh");
                c.args(["-lc", &cmd_str]);
                c
            }
        };
        proc.current_dir(&workspace)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let timed = tokio::time::timeout(std::time::Duration::from_secs(60), async {
            let mut child = proc.spawn()?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| std::io::Error::other("stdout unavailable"))?;
            let stderr = child
                .stderr
                .take()
                .ok_or_else(|| std::io::Error::other("stderr unavailable"))?;
            let (out_res, err_res, wait_res) = tokio::join!(
                read_tail_bounded(stdout, MAX_REPEAT_STREAM_TAIL_BYTES),
                read_tail_bounded(stderr, MAX_REPEAT_STREAM_TAIL_BYTES),
                child.wait(),
            );
            let status = wait_res?;
            let out_bytes = out_res?;
            let err_bytes = err_res?;
            Ok::<_, std::io::Error>((status, out_bytes, err_bytes))
        })
        .await;
        let duration_ms = start.elapsed().as_millis() as u64;
        match timed {
            Ok(Ok((status, out_bytes, err_bytes))) => {
                let code = status.code().unwrap_or(-1);
                let combined = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out_bytes),
                    String::from_utf8_lossy(&err_bytes)
                );
                let tail_slice = combined
                    .char_indices()
                    .rev()
                    .nth(1499)
                    .map(|(idx, _)| &combined[idx..])
                    .unwrap_or(&combined);
                iterations.push(RepeatRunIteration {
                    run_index: run_idx,
                    exit_code: code,
                    duration_ms,
                    output_tail: tail_slice.trim().to_string(),
                });
            }
            Ok(Err(err)) => {
                iterations.push(RepeatRunIteration {
                    run_index: run_idx,
                    exit_code: -1,
                    duration_ms,
                    output_tail: format!("Spawn failed: {err}"),
                });
            }
            Err(_) => {
                iterations.push(RepeatRunIteration {
                    run_index: run_idx,
                    exit_code: -1,
                    duration_ms,
                    output_tail: "Timed out after 60s".into(),
                });
            }
        }
    }

    Ok(summarize_repeat_runs(cmd_str, iterations))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceTaskItem {
    pub id: String,
    pub source: &'static str,
    pub name: String,
    pub command: String,
    pub description: String,
}

fn is_valid_task_ident(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '/'))
}

pub fn discover_workspace_tasks(workspace: &Path) -> Vec<WorkspaceTaskItem> {
    let mut out = Vec::new();
    let mut push_item = |source: &'static str, name: String, command: String, desc: String| {
        if out.len() >= 80 || name.is_empty() || command.is_empty() {
            return;
        }
        let id = format!("{source}:{name}");
        if !out
            .iter()
            .any(|existing: &WorkspaceTaskItem| existing.id == id)
        {
            out.push(WorkspaceTaskItem {
                id,
                source,
                name,
                command,
                description: desc,
            });
        }
    };

    for mf in ["Makefile", "makefile"] {
        let p = workspace.join(mf);
        if let Ok(content) = std::fs::read_to_string(&p) {
            for raw in content.lines() {
                if raw.starts_with([' ', '\t', '#']) {
                    continue;
                }
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.contains(":=") || trimmed.contains('=') {
                    continue;
                }
                if let Some((left, right)) = trimmed.split_once(':') {
                    let target = left.trim();
                    if is_valid_task_ident(target) {
                        let desc = right
                            .split('#')
                            .nth(1)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        push_item("make", target.into(), format!("make {target}"), desc);
                    }
                }
            }
            break;
        }
    }

    for jf in ["justfile", "Justfile"] {
        let p = workspace.join(jf);
        if let Ok(content) = std::fs::read_to_string(&p) {
            for raw in content.lines() {
                if raw.starts_with([' ', '\t', '#', '@']) {
                    continue;
                }
                let trimmed = raw.trim();
                if trimmed.is_empty()
                    || trimmed.starts_with("set ")
                    || trimmed.starts_with("export ")
                    || trimmed.starts_with("alias ")
                    || trimmed.contains(":=")
                {
                    continue;
                }
                if let Some((head, _)) = trimmed.split_once(':') {
                    let name = head.split_whitespace().next().unwrap_or("");
                    if is_valid_task_ident(name) {
                        push_item("just", name.into(), format!("just {name}"), String::new());
                    }
                }
            }
            break;
        }
    }

    for tf in ["Taskfile.yml", "Taskfile.yaml"] {
        let p = workspace.join(tf);
        if let Ok(content) = std::fs::read_to_string(&p) {
            let mut in_tasks = false;
            for raw in content.lines() {
                let t = raw.trim();
                if t.is_empty() || t.starts_with('#') {
                    continue;
                }
                if !raw.starts_with(' ') && !raw.starts_with('\t') {
                    in_tasks = t.starts_with("tasks:");
                    continue;
                }
                if in_tasks {
                    let indent = raw.chars().take_while(|c| *c == ' ').count();
                    if indent == 2 {
                        if let Some((key, _)) = t.split_once(':') {
                            let name = key.trim().trim_matches(['"', '\'']);
                            if is_valid_task_ident(name) {
                                push_item(
                                    "task",
                                    name.into(),
                                    format!("task {name}"),
                                    String::new(),
                                );
                            }
                        }
                    }
                }
            }
            break;
        }
    }

    let pkg_path = workspace.join("package.json");
    if let Ok(content) = std::fs::read_to_string(&pkg_path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) {
            if let Some(scripts) = val.get("scripts").and_then(|v| v.as_object()) {
                let runner_prefix = if workspace.join("pnpm-lock.yaml").is_file() {
                    "pnpm"
                } else if workspace.join("yarn.lock").is_file() {
                    "yarn"
                } else if workspace.join("bun.lockb").is_file()
                    || workspace.join("bun.lock").is_file()
                {
                    "bun run"
                } else {
                    "npm run"
                };
                for (name, cmd_val) in scripts {
                    if is_valid_task_ident(name) {
                        let desc = cmd_val.as_str().unwrap_or("").to_string();
                        push_item("npm", name.clone(), format!("{runner_prefix} {name}"), desc);
                    }
                }
            }
        }
    }

    let cargo_path = workspace.join("Cargo.toml");
    if let Ok(content) = std::fs::read_to_string(&cargo_path) {
        let mut section = "";
        for raw in content.lines() {
            let t = raw.trim();
            if t.starts_with("[[bin]]") {
                section = "bin";
                continue;
            }
            if t.starts_with("[[example]]") {
                section = "example";
                continue;
            }
            if t.starts_with('[') {
                section = "";
                continue;
            }
            if !section.is_empty() && t.starts_with("name") {
                if let Some((_, val)) = t.split_once('=') {
                    let name = val.trim().trim_matches(['"', '\'']);
                    if is_valid_task_ident(name) {
                        let cmd = if section == "bin" {
                            format!("cargo run --bin {name}")
                        } else {
                            format!("cargo run --example {name}")
                        };
                        push_item("cargo", name.into(), cmd, section.into());
                    }
                }
            }
        }
    }

    out
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct TerminalSnippetStore {
    #[serde(default)]
    pub pinned: Vec<String>,
    #[serde(default)]
    pub history: Vec<String>,
}

fn terminal_snippets_path(workspace: &Path) -> PathBuf {
    workspace
        .join(".codex-native")
        .join("terminal_snippets.json")
}

pub fn load_terminal_snippets(workspace: &Path) -> TerminalSnippetStore {
    let p = terminal_snippets_path(workspace);
    std::fs::read_to_string(p)
        .ok()
        .and_then(|raw| serde_json::from_str::<TerminalSnippetStore>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_terminal_snippets(
    workspace: &Path,
    store: &TerminalSnippetStore,
) -> anyhow::Result<()> {
    let p = terminal_snippets_path(workspace);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(store)?;
    std::fs::write(p, json)?;
    Ok(())
}

pub fn record_terminal_command(store: &mut TerminalSnippetStore, cmd: &str) {
    let clean = cmd.trim().to_string();
    if clean.is_empty() {
        return;
    }
    store.history.retain(|x| x != &clean);
    store.history.insert(0, clean);
    store.history.truncate(60);
}

pub fn filter_terminal_commands<'a>(cmds: &'a [String], query: &str) -> Vec<&'a String> {
    let q = query.trim();
    cmds.iter()
        .filter(|c| q.is_empty() || cnx_protocol::util::contains_ignore_case(c, q))
        .collect()
}

// ---------------------------------------------------------------------------
