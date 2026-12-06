use super::run_gh;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhWorkflowRun {
    pub database_id: u64,
    pub workflow_name: String,
    pub display_title: String,
    pub head_branch: String,
    pub status: String,
    pub conclusion: String,
    pub url: String,
    pub created_at: String,
}

pub fn parse_gh_workflow_runs_json(raw: &str) -> Result<Vec<GhWorkflowRun>> {
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(raw).context("Invalid gh run list JSON")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(GhWorkflowRun {
            database_id: item.get("databaseId").and_then(|v| v.as_u64()).unwrap_or(0),
            workflow_name: item
                .get("workflowName")
                .and_then(|v| v.as_str())
                .unwrap_or("workflow")
                .to_string(),
            display_title: item
                .get("displayTitle")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            head_branch: item
                .get("headBranch")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            status: item
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            conclusion: item
                .get("conclusion")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            url: item
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            created_at: item
                .get("createdAt")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        });
    }
    Ok(out)
}

pub fn list_workflow_runs(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhWorkflowRun>> {
    let raw = run_gh(
        workspace,
        &[
            "run",
            "list",
            "--limit",
            "15",
            "--json",
            "databaseId,workflowName,displayTitle,headBranch,status,conclusion,url,createdAt",
        ],
        proxy,
    )?;
    parse_gh_workflow_runs_json(&raw)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalWorkflowSpec {
    pub file_name: String,
    pub name: String,
    pub has_dispatch: bool,
    pub inputs: Vec<(String, String)>,
}

pub fn parse_workflow_dispatch_yaml(file_name: &str, raw: &str) -> LocalWorkflowSpec {
    let mut name = file_name.to_string();
    let mut has_dispatch = false;
    let mut inputs: Vec<(String, String)> = Vec::new();
    let mut in_dispatch = false;
    let mut dispatch_indent = 0usize;
    let mut in_inputs = false;
    let mut inputs_indent = 0usize;
    let mut current_input_idx: Option<usize> = None;
    let mut input_key_indent = 0usize;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 {
            if let Some(rest) = trimmed.strip_prefix("name:") {
                let cleaned = rest.trim().trim_matches('"').trim_matches('\'').trim();
                if !cleaned.is_empty() {
                    name = cleaned.to_string();
                }
            }
            in_dispatch = false;
            in_inputs = false;
            current_input_idx = None;
        }
        if trimmed == "workflow_dispatch:" || trimmed.starts_with("workflow_dispatch:") {
            has_dispatch = true;
            in_dispatch = true;
            dispatch_indent = indent;
            in_inputs = false;
            current_input_idx = None;
            continue;
        }
        if in_dispatch && indent <= dispatch_indent {
            in_dispatch = false;
            in_inputs = false;
            current_input_idx = None;
        }
        if in_dispatch && trimmed == "inputs:" {
            in_inputs = true;
            inputs_indent = indent;
            current_input_idx = None;
            continue;
        }
        if in_inputs && indent <= inputs_indent {
            in_inputs = false;
            current_input_idx = None;
        }
        if in_inputs {
            if current_input_idx.is_none() || indent <= input_key_indent {
                if let Some((k, _)) = trimmed.split_once(':') {
                    let key = k.trim().to_string();
                    if !key.is_empty() {
                        input_key_indent = indent;
                        inputs.push((key, String::new()));
                        current_input_idx = Some(inputs.len() - 1);
                    }
                }
            } else if let Some(idx) = current_input_idx {
                if let Some(rest) = trimmed.strip_prefix("default:") {
                    let def = rest.trim().trim_matches('"').trim_matches('\'').trim();
                    inputs[idx].1 = def.to_string();
                }
            }
        }
    }

    LocalWorkflowSpec {
        file_name: file_name.to_string(),
        name,
        has_dispatch,
        inputs,
    }
}

pub fn discover_local_github_workflows(workspace: &Path) -> Vec<LocalWorkflowSpec> {
    let dir = workspace.join(".github").join("workflows");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut specs = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !ext.eq_ignore_ascii_case("yml") && !ext.eq_ignore_ascii_case("yaml") {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Ok(raw) = std::fs::read_to_string(&path) {
            let spec = parse_workflow_dispatch_yaml(fname, &raw);
            if spec.has_dispatch {
                specs.push(spec);
            }
        }
    }
    specs.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    specs
}

pub fn parse_workflow_input_pairs(raw: &str) -> Vec<(String, String)> {
    raw.split([',', ';', '\n'])
        .filter_map(|chunk| {
            let trimmed = chunk.trim();
            let (k, v) = trimmed.split_once('=')?;
            let key = k.trim();
            if key.is_empty() {
                None
            } else {
                Some((key.to_string(), v.trim().to_string()))
            }
        })
        .collect()
}

pub fn trigger_workflow_dispatch(
    workspace: &Path,
    workflow_name: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    run_gh(workspace, &["workflow", "run", workflow_name.trim()], proxy)
}

pub fn trigger_workflow_dispatch_with_inputs(
    workspace: &Path,
    workflow_file: &str,
    git_ref: Option<&str>,
    inputs: &[(String, String)],
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let wf = workflow_file.trim();
    anyhow::ensure!(!wf.is_empty(), "Workflow file name required");
    let mut owned_args: Vec<String> = vec!["workflow".into(), "run".into(), wf.into()];
    if let Some(r) = git_ref.map(str::trim).filter(|s| !s.is_empty()) {
        owned_args.push("--ref".into());
        owned_args.push(r.into());
    }
    for (k, v) in inputs {
        let key = k.trim();
        if !key.is_empty() {
            owned_args.push("-f".into());
            owned_args.push(format!("{key}={v}"));
        }
    }
    let arg_refs: Vec<&str> = owned_args.iter().map(String::as_str).collect();
    run_gh(workspace, &arg_refs, proxy)
}

pub fn fetch_workflow_run_failed_logs(
    workspace: &Path,
    run_id: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let id_str = run_id.to_string();
    let raw = run_gh(workspace, &["run", "view", &id_str, "--log-failed"], proxy)?;
    Ok(raw.chars().take(10_000).collect())
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GhCheckAnnotation {
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub annotation_level: String,
    pub title: String,
    pub message: String,
}

pub fn parse_check_annotations_json(raw: &str) -> Result<Vec<GhCheckAnnotation>> {
    let items: Vec<serde_json::Value> = serde_json::from_str(raw.trim())
        .context("Invalid check-run annotations JSON from `gh api`")?;
    let mut out = Vec::new();
    for item in items {
        let path = item
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let start_line = item.get("start_line").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
        let end_line = item
            .get("end_line")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(start_line);
        let annotation_level = item
            .get("annotation_level")
            .and_then(|v| v.as_str())
            .unwrap_or("notice")
            .to_string();
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let message = item
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if path.is_empty() && message.is_empty() {
            continue;
        }
        out.push(GhCheckAnnotation {
            path,
            start_line,
            end_line,
            annotation_level,
            title,
            message,
        });
    }
    Ok(out)
}

pub fn fetch_pr_check_annotations(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhCheckAnnotation>> {
    let pr_num = pr_number.to_string();
    let head_sha = run_gh(
        workspace,
        &[
            "pr",
            "view",
            &pr_num,
            "--json",
            "headRefOid",
            "-q",
            ".headRefOid",
        ],
        proxy,
    )?;
    let sha = head_sha.trim();
    anyhow::ensure!(!sha.is_empty(), "Empty headRefOid for PR #{pr_number}");
    let runs_endpoint = format!("repos/{{owner}}/{{repo}}/commits/{sha}/check-runs");
    let runs_raw = run_gh(workspace, &["api", &runs_endpoint], proxy)?;
    let parsed: serde_json::Value =
        serde_json::from_str(runs_raw.trim()).context("Invalid check-runs JSON from `gh api`")?;
    let mut all = Vec::new();
    let runs = parsed
        .get("check_runs")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for run in runs
        .into_iter()
        .filter(|r| {
            r.get("output")
                .and_then(|o| o.get("annotations_count"))
                .and_then(|c| c.as_u64())
                .unwrap_or(0)
                > 0
        })
        .take(5)
    {
        let Some(check_run_id) = run.get("id").and_then(|v| v.as_u64()) else {
            continue;
        };
        let ann_endpoint =
            format!("repos/{{owner}}/{{repo}}/check-runs/{check_run_id}/annotations");
        if let Ok(ann_raw) = run_gh(workspace, &["api", &ann_endpoint], proxy) {
            if let Ok(mut list) = parse_check_annotations_json(&ann_raw) {
                all.append(&mut list);
            }
        }
    }
    Ok(all)
}

pub fn rerun_failed_workflow(
    workspace: &Path,
    run_id: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let id_str = run_id.to_string();
    run_gh(workspace, &["run", "rerun", &id_str, "--failed"], proxy)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhWorkflowStep {
    pub name: String,
    pub status: String,
    pub conclusion: String,
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhWorkflowJob {
    pub name: String,
    pub status: String,
    pub conclusion: String,
    pub steps: Vec<GhWorkflowStep>,
}

pub fn parse_workflow_run_jobs_json(raw: &str) -> Vec<GhWorkflowJob> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(jobs) = root.get("jobs").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    jobs.iter()
        .filter_map(|job| {
            let name = job.get("name").and_then(|x| x.as_str())?.to_string();
            let status = job
                .get("status")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let conclusion = job
                .get("conclusion")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let steps = job
                .get("steps")
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|st| {
                            let sname = st.get("name").and_then(|x| x.as_str())?.to_string();
                            Some(GhWorkflowStep {
                                name: sname,
                                status: st
                                    .get("status")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                conclusion: st
                                    .get("conclusion")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                number: st.get("number").and_then(|x| x.as_u64()).unwrap_or(0),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(GhWorkflowJob {
                name,
                status,
                conclusion,
                steps,
            })
        })
        .collect()
}

pub fn fetch_workflow_run_jobs(
    workspace: &Path,
    run_id: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhWorkflowJob>> {
    let id = run_id.to_string();
    let raw = run_gh(workspace, &["run", "view", &id, "--json", "jobs"], proxy)?;
    Ok(parse_workflow_run_jobs_json(&raw))
}

pub fn cancel_workflow_run(
    workspace: &Path,
    run_id: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let id = run_id.to_string();
    run_gh(workspace, &["run", "cancel", &id], proxy)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhWorkflowArtifact {
    pub id: u64,
    pub name: String,
    pub size_in_bytes: u64,
    pub expired: bool,
    pub created_at: String,
}

pub fn parse_workflow_artifacts_json(raw: &str) -> Vec<GhWorkflowArtifact> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(arr) = val.get("artifacts").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            Some(GhWorkflowArtifact {
                id: item.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
                name,
                size_in_bytes: item
                    .get("size_in_bytes")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                expired: item
                    .get("expired")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                created_at: item
                    .get("created_at")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

pub fn list_workflow_run_artifacts(
    workspace: &Path,
    run_id: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhWorkflowArtifact>> {
    let endpoint = format!("repos/{{owner}}/{{repo}}/actions/runs/{run_id}/artifacts");
    let raw = run_gh(workspace, &["api", &endpoint], proxy)?;
    Ok(parse_workflow_artifacts_json(&raw))
}

pub fn download_workflow_artifact(
    workspace: &Path,
    run_id: u64,
    artifact_name: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<PathBuf> {
    let clean_name = artifact_name.trim();
    anyhow::ensure!(
        !clean_name.is_empty() && !clean_name.contains("..") && !clean_name.contains('/'),
        "Invalid artifact name: {artifact_name}"
    );
    let dest = workspace
        .join(".codex-artifacts")
        .join(format!("run-{run_id}"));
    std::fs::create_dir_all(&dest)?;
    let run_str = run_id.to_string();
    let dest_str = dest.to_string_lossy().into_owned();
    let _ = run_gh(
        workspace,
        &[
            "run", "download", &run_str, "-n", clean_name, "-D", &dest_str,
        ],
        proxy,
    )?;
    Ok(dest)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhRepoVariable {
    pub name: String,
    pub value: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhRepoSecretMeta {
    pub name: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhRepoEnvironment {
    pub name: String,
    pub html_url: String,
}

pub fn parse_gh_variables_json(raw: &str) -> Vec<GhRepoVariable> {
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|v| {
            let name = v.get("name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            Some(GhRepoVariable {
                name,
                value: v
                    .get("value")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                updated_at: v
                    .get("updatedAt")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

pub fn parse_gh_secrets_json(raw: &str) -> Vec<GhRepoSecretMeta> {
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|v| {
            let name = v.get("name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            Some(GhRepoSecretMeta {
                name,
                updated_at: v
                    .get("updatedAt")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

pub fn parse_gh_environments_json(raw: &str) -> Vec<GhRepoEnvironment> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(arr) = val.get("environments").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| {
            let name = v.get("name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            Some(GhRepoEnvironment {
                name,
                html_url: v
                    .get("html_url")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

pub fn list_repo_variables(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhRepoVariable>> {
    let raw = run_gh(
        workspace,
        &["variable", "list", "--json", "name,value,updatedAt"],
        proxy,
    )?;
    Ok(parse_gh_variables_json(&raw))
}

pub fn set_repo_variable(
    workspace: &Path,
    name: &str,
    value: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_name = name.trim();
    anyhow::ensure!(
        !clean_name.is_empty() && !clean_name.chars().any(char::is_whitespace),
        "Invalid variable name: {name}"
    );
    run_gh(
        workspace,
        &["variable", "set", clean_name, "--body", value],
        proxy,
    )?;
    Ok(format!("Saved variable {clean_name}"))
}

pub fn delete_repo_variable(
    workspace: &Path,
    name: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_name = name.trim();
    anyhow::ensure!(!clean_name.is_empty(), "Empty variable name");
    run_gh(workspace, &["variable", "delete", clean_name], proxy)?;
    Ok(format!("Deleted variable {clean_name}"))
}

pub fn list_repo_secret_names(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhRepoSecretMeta>> {
    let raw = run_gh(
        workspace,
        &["secret", "list", "--json", "name,updatedAt"],
        proxy,
    )?;
    Ok(parse_gh_secrets_json(&raw))
}

pub fn list_repo_environments(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhRepoEnvironment>> {
    let raw = run_gh(
        workspace,
        &["api", "repos/{owner}/{repo}/environments"],
        proxy,
    )?;
    Ok(parse_gh_environments_json(&raw))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowAuditFinding {
    pub file: String,
    pub line: usize,
    pub severity: &'static str,
    pub rule_id: &'static str,
    pub message: String,
}

fn is_forty_hex_sha(s: &str) -> bool {
    let clean = s.split_whitespace().next().unwrap_or("");
    clean.len() == 40 && clean.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn audit_workflow_yaml(rel_file: &str, content: &str) -> Vec<WorkflowAuditFinding> {
    let mut findings = Vec::new();
    let lines: Vec<&str> = content.lines().collect();
    let has_checkout = content.contains("actions/checkout");
    let mut has_permissions = false;
    let mut has_concurrency = false;
    let mut pr_target_line: Option<usize> = None;

    const UNTRUSTED_EXPRS: &[&str] = &[
        "github.event.issue.title",
        "github.event.issue.body",
        "github.event.pull_request.title",
        "github.event.pull_request.body",
        "github.event.comment.body",
        "github.event.head_commit.message",
        "github.event.review.body",
    ];

    let mut in_run_block = false;
    let mut run_indent = 0usize;

    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw.chars().take_while(|c| *c == ' ').count();
        if in_run_block && indent <= run_indent {
            in_run_block = false;
        }
        if trimmed.starts_with("permissions:") {
            has_permissions = true;
        }
        if trimmed.starts_with("concurrency:") {
            has_concurrency = true;
        }
        if pr_target_line.is_none() && trimmed.contains("pull_request_target") {
            pr_target_line = Some(line_no);
        }

        let clean_uses_line = trimmed.strip_prefix("- ").unwrap_or(trimmed).trim();
        if let Some(rest) = clean_uses_line.strip_prefix("uses:") {
            let target = rest
                .split('#')
                .next()
                .unwrap_or(rest)
                .trim()
                .trim_matches(['"', '\'']);
            if !target.is_empty() && !target.starts_with("./") && !target.starts_with("docker://") {
                if let Some((_, ver)) = target.rsplit_once('@') {
                    if !is_forty_hex_sha(ver) {
                        findings.push(WorkflowAuditFinding {
                            file: rel_file.to_string(),
                            line: line_no,
                            severity: "medium",
                            rule_id: "W003",
                            message: format!(
                                "Action `{target}` is not pinned to a full 40-char commit SHA"
                            ),
                        });
                    }
                }
            }
        }

        let after_dash = trimmed.strip_prefix("- ").unwrap_or(trimmed).trim();
        let starts_run = after_dash.starts_with("run:");
        if starts_run {
            let after_run = after_dash.strip_prefix("run:").unwrap_or("").trim();
            if after_run == "|" || after_run == "|-" || after_run == ">" || after_run == ">-" {
                in_run_block = true;
                run_indent = indent;
            }
        }
        if (starts_run || in_run_block) && trimmed.contains("${{") {
            for expr in UNTRUSTED_EXPRS {
                if trimmed.contains(expr) {
                    findings.push(WorkflowAuditFinding {
                        file: rel_file.to_string(),
                        line: line_no,
                        severity: "high",
                        rule_id: "W002",
                        message: format!(
                            "Untrusted `{expr}` interpolated directly in `run:` script (use env var indirection)"
                        ),
                    });
                    break;
                }
            }
        }
    }

    if let (Some(line_no), true) = (pr_target_line, has_checkout) {
        findings.push(WorkflowAuditFinding {
            file: rel_file.to_string(),
            line: line_no,
            severity: "high",
            rule_id: "W001",
            message:
                "`pull_request_target` combined with `actions/checkout` risks pwn-request execution"
                    .into(),
        });
    }
    if !has_permissions {
        findings.push(WorkflowAuditFinding {
            file: rel_file.to_string(),
            line: 1,
            severity: "medium",
            rule_id: "W004",
            message: "Missing explicit top-level `permissions:` block (prefer least privilege)"
                .into(),
        });
    }
    if !has_concurrency {
        findings.push(WorkflowAuditFinding {
            file: rel_file.to_string(),
            line: 1,
            severity: "low",
            rule_id: "W005",
            message: "Missing `concurrency:` group to cancel superseded CI runs".into(),
        });
    }

    findings
}

pub fn audit_local_workflows(workspace: &Path) -> Vec<WorkflowAuditFinding> {
    let wf_dir = workspace.join(".github").join("workflows");
    let Ok(entries) = std::fs::read_dir(&wf_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml"))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    let mut all = Vec::new();
    for p in files.into_iter().take(20) {
        if let Ok(content) = std::fs::read_to_string(&p) {
            let rel = format!(
                ".github/workflows/{}",
                p.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("workflow.yml")
            );
            all.extend(audit_workflow_yaml(&rel, &content));
        }
    }
    all
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GhActionsCacheItem {
    pub id: u64,
    pub key: String,
    pub ref_name: String,
    pub size_in_bytes: u64,
    pub last_accessed_at: String,
}

pub fn parse_gh_caches_json(raw: &str) -> Vec<GhActionsCacheItem> {
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|v| {
            Some(GhActionsCacheItem {
                id: v.get("id")?.as_u64()?,
                key: v.get("key")?.as_str()?.to_string(),
                ref_name: v
                    .get("ref")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                size_in_bytes: v.get("sizeInBytes").and_then(|x| x.as_u64()).unwrap_or(0),
                last_accessed_at: v
                    .get("lastAccessedAt")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect(),
            })
        })
        .collect()
}

pub fn list_actions_caches(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhActionsCacheItem>> {
    let raw = run_gh(
        workspace,
        &[
            "cache",
            "list",
            "--limit",
            "30",
            "--json",
            "id,key,ref,sizeInBytes,lastAccessedAt",
        ],
        proxy,
    )?;
    Ok(parse_gh_caches_json(&raw))
}

pub fn delete_actions_cache(
    workspace: &Path,
    id: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let id_str = id.to_string();
    run_gh(workspace, &["cache", "delete", &id_str], proxy)?;
    Ok(format!("Deleted cache #{id}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhDeploymentSummary {
    pub id: u64,
    pub environment: String,
    pub ref_name: String,
    pub sha_short: String,
    pub state: String,
    pub target_url: String,
    pub log_url: String,
    pub created_at: String,
}

pub fn parse_deployments_json(raw: &str) -> Result<Vec<GhDeploymentSummary>> {
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(raw).context("Invalid deployments JSON")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let id = item.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        if id == 0 {
            continue;
        }
        let sha_short: String = item
            .get("sha")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(7)
            .collect();
        out.push(GhDeploymentSummary {
            id,
            environment: item
                .get("environment")
                .and_then(|v| v.as_str())
                .unwrap_or("default")
                .to_string(),
            ref_name: item
                .get("ref")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            sha_short,
            state: "pending".to_string(),
            target_url: String::new(),
            log_url: String::new(),
            created_at: item
                .get("created_at")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        });
    }
    Ok(out)
}

pub fn apply_deployment_status_json(dep: &mut GhDeploymentSummary, status_raw: &str) {
    let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(status_raw) else {
        return;
    };
    let Some(first) = arr.first() else {
        return;
    };
    if let Some(st) = first.get("state").and_then(|v| v.as_str()) {
        dep.state = st.to_string();
    }
    let env_url = first
        .get("environment_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);
    let tgt_url = first
        .get("target_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);
    dep.target_url = env_url.or(tgt_url).unwrap_or_default();
    dep.log_url = first
        .get("log_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
}

pub fn list_repo_deployments(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhDeploymentSummary>> {
    let (owner, repo) = super::fetch_owner_repo(workspace, proxy)?;
    let ep = format!("repos/{owner}/{repo}/deployments?per_page=10");
    let raw = run_gh(workspace, &["api", &ep], proxy)?;
    let mut deps = parse_deployments_json(&raw)?;
    for dep in deps.iter_mut().take(6) {
        let st_ep = format!(
            "repos/{owner}/{repo}/deployments/{}/statuses?per_page=1",
            dep.id
        );
        if let Ok(st_raw) = run_gh(workspace, &["api", &st_ep], proxy) {
            apply_deployment_status_json(dep, &st_raw);
        }
    }
    Ok(deps)
}
