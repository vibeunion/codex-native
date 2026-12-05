use anyhow::{bail, Context, Result};
use pi_agent_core::{Role, Session};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhPrSummary {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub head_ref: String,
    pub base_ref: String,
    pub state: String,
    pub is_draft: bool,
    pub url: String,
    pub review_decision: String,
    pub checks_summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhIssueSummary {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub labels: Vec<String>,
    pub state: String,
    pub url: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhPrReviewComment {
    pub id: u64,
    pub author: String,
    pub path: String,
    pub line: Option<usize>,
    pub body: String,
}

fn run_gh(workspace: &Path, args: &[&str], proxy: &pi_agent_core::ProxyConfig) -> Result<String> {
    let mut cmd = Command::new("gh");
    cmd.args(args).current_dir(workspace);
    proxy.apply_to_command(&mut cmd);
    let out = cmd
        .output()
        .context("Failed to launch `gh` CLI (ensure GitHub CLI is installed and authenticated)")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "gh {} failed: {}",
            args.join(" "),
            if stderr.is_empty() {
                "unknown error"
            } else {
                &stderr
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn parse_gh_pr_list_json(raw: &str) -> Result<Vec<GhPrSummary>> {
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(raw).context("Invalid gh pr list JSON")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let number = item.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
        if number == 0 {
            continue;
        }
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let author = item
            .get("author")
            .and_then(|a| a.get("login"))
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let head_ref = item
            .get("headRefName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let base_ref = item
            .get("baseRefName")
            .and_then(|v| v.as_str())
            .unwrap_or("main")
            .to_string();
        let state = item
            .get("state")
            .and_then(|v| v.as_str())
            .unwrap_or("OPEN")
            .to_string();
        let is_draft = item
            .get("isDraft")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let review_decision = item
            .get("reviewDecision")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let checks_summary = match item.get("statusCheckRollup").and_then(|v| v.as_array()) {
            Some(checks) if !checks.is_empty() => {
                let total = checks.len();
                let failed = checks
                    .iter()
                    .filter(|c| {
                        let conc = c
                            .get("conclusion")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_uppercase();
                        let st = c
                            .get("state")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_uppercase();
                        matches!(conc.as_str(), "FAILURE" | "ERROR" | "TIMED_OUT")
                            || matches!(st.as_str(), "FAILURE" | "ERROR")
                    })
                    .count();
                let pending = checks
                    .iter()
                    .filter(|c| {
                        let conc = c
                            .get("conclusion")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let st = c
                            .get("status")
                            .or_else(|| c.get("state"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_uppercase();
                        conc.is_empty() && matches!(st.as_str(), "IN_PROGRESS" | "QUEUED" | "PENDING")
                    })
                    .count();
                if failed > 0 {
                    format!("{failed}/{total} failed")
                } else if pending > 0 {
                    format!("{pending}/{total} running")
                } else {
                    format!("{total}/{total} passed")
                }
            }
            _ => "no checks".into(),
        };

        out.push(GhPrSummary {
            number,
            title,
            author,
            head_ref,
            base_ref,
            state,
            is_draft,
            url,
            review_decision,
            checks_summary,
        });
    }
    Ok(out)
}

pub fn parse_gh_issue_list_json(raw: &str) -> Result<Vec<GhIssueSummary>> {
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(raw).context("Invalid gh issue list JSON")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let number = item.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
        if number == 0 {
            continue;
        }
        let labels = item
            .get("labels")
            .and_then(|v| v.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|l| l.get("name").and_then(|n| n.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        out.push(GhIssueSummary {
            number,
            title: item
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            author: item
                .get("author")
                .and_then(|a| a.get("login"))
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            labels,
            state: item
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("OPEN")
                .to_string(),
            url: item
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            body: item
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .chars()
                .take(4000)
                .collect(),
        });
    }
    Ok(out)
}

pub fn parse_gh_review_comments_json(raw: &str) -> Result<Vec<GhPrReviewComment>> {
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(raw).context("Invalid gh pull comments JSON")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let id = item.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        let author = item
            .get("user")
            .and_then(|u| u.get("login"))
            .and_then(|v| v.as_str())
            .unwrap_or("reviewer")
            .to_string();
        let path = item
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let line = item
            .get("line")
            .or_else(|| item.get("original_line"))
            .and_then(|v| v.as_u64())
            .map(|n| n as usize);
        let body = item
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if body.trim().is_empty() {
            continue;
        }
        out.push(GhPrReviewComment {
            id,
            author,
            path,
            line,
            body,
        });
    }
    Ok(out)
}

pub fn list_open_prs(workspace: &Path, proxy: &pi_agent_core::ProxyConfig) -> Result<Vec<GhPrSummary>> {
    let raw = run_gh(
        workspace,
        &[
            "pr",
            "list",
            "--state",
            "open",
            "--limit",
            "25",
            "--json",
            "number,title,author,headRefName,baseRefName,state,isDraft,url,reviewDecision,statusCheckRollup",
        ],
        proxy,
    )?;
    parse_gh_pr_list_json(&raw)
}

pub fn list_open_issues(workspace: &Path, proxy: &pi_agent_core::ProxyConfig) -> Result<Vec<GhIssueSummary>> {
    let raw = run_gh(
        workspace,
        &[
            "issue",
            "list",
            "--state",
            "open",
            "--limit",
            "25",
            "--json",
            "number,title,author,labels,state,url,body",
        ],
        proxy,
    )?;
    parse_gh_issue_list_json(&raw)
}

pub fn fetch_pr_review_comments(
    workspace: &Path,
    pr_number: u64,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<Vec<GhPrReviewComment>> {
    let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{pr_number}/comments");
    let raw = run_gh(workspace, &["api", &endpoint, "--paginate"], proxy)?;
    parse_gh_review_comments_json(&raw)
}

pub fn fetch_failed_ci_logs(
    workspace: &Path,
    branch: &str,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    let runs_raw = run_gh(
        workspace,
        &[
            "run",
            "list",
            "--branch",
            branch,
            "--status",
            "failure",
            "--limit",
            "1",
            "--json",
            "databaseId,name,conclusion",
        ],
        proxy,
    )?;
    let runs: Vec<serde_json::Value> = serde_json::from_str(&runs_raw).unwrap_or_default();
    let Some(run_id) = runs.first().and_then(|r| r.get("databaseId")).and_then(|v| v.as_u64()) else {
        return Ok(String::new());
    };
    let id_str = run_id.to_string();
    let logs = run_gh(workspace, &["run", "view", &id_str, "--log-failed"], proxy)?;
    let trimmed: String = logs.chars().take(12_000).collect();
    Ok(trimmed)
}

pub fn post_pr_review_comment(
    workspace: &Path,
    pr_number: u64,
    body: &str,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    let pr_str = pr_number.to_string();
    run_gh(workspace, &["pr", "comment", &pr_str, "--body", body], proxy)
}

pub fn export_session_markdown(session: &Session) -> String {
    let mut out = format!("# {}\n\n- Session ID: `{}`\n\n---\n\n", session.title, session.id);
    for msg in &session.messages {
        let heading = match msg.role {
            Role::System => "System",
            Role::User => "User",
            Role::Assistant => "Assistant",
            Role::Tool => "Tool",
        };
        if msg.role == Role::System {
            continue;
        }
        out.push_str(&format!("## {heading}\n\n"));
        if let Some(reasoning) = &msg.reasoning {
            if !reasoning.trim().is_empty() {
                out.push_str("<details><summary>Reasoning</summary>\n\n```\n");
                out.push_str(reasoning.trim());
                out.push_str("\n```\n</details>\n\n");
            }
        }
        if !msg.content.trim().is_empty() {
            out.push_str(msg.content.trim());
            out.push_str("\n\n");
        }
        if let Some(calls) = &msg.tool_calls {
            for tc in calls {
                out.push_str(&format!(
                    "- Tool Call `{}`: `{}`\n",
                    tc.name,
                    tc.arguments.to_string().chars().take(300).collect::<String>()
                ));
            }
        }
        if let Some(tr) = &msg.tool_result {
            out.push_str(&format!(
                "```text\n{}\n```\n\n",
                tr.output.chars().take(1200).collect::<String>()
            ));
        }
    }
    out
}

pub fn export_session_json(session: &Session) -> Result<String> {
    Ok(serde_json::to_string_pretty(session)?)
}

pub fn create_github_gist(
    workspace: &Path,
    filename: &str,
    content: &str,
    public: bool,
    description: &str,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    let tmp = std::env::temp_dir().join(filename);
    std::fs::write(&tmp, content)?;
    let mut args = vec!["gist", "create", "--desc", description];
    if public {
        args.push("--public");
    }
    let tmp_str = tmp
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Invalid temp gist path"))?;
    args.push(tmp_str);
    let res = run_gh(workspace, &args, proxy);
    let _ = std::fs::remove_file(&tmp);
    res.map(|s| s.trim().to_string())
}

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
    proxy: &pi_agent_core::ProxyConfig,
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

pub fn trigger_workflow_dispatch(
    workspace: &Path,
    workflow_name: &str,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    run_gh(workspace, &["workflow", "run", workflow_name.trim()], proxy)
}

pub fn fetch_workflow_run_failed_logs(
    workspace: &Path,
    run_id: u64,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    let id_str = run_id.to_string();
    let raw = run_gh(workspace, &["run", "view", &id_str, "--log-failed"], proxy)?;
    Ok(raw.chars().take(10_000).collect())
}

pub fn normalize_github_clone_url(input: &str) -> Result<(String, String)> {
    let trimmed = input.trim().trim_end_matches('/');
    anyhow::ensure!(!trimmed.is_empty(), "Repository URL or owner/repo must not be empty");
    let full_url = if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("git@")
    {
        trimmed.to_string()
    } else if trimmed.split('/').count() == 2 && !trimmed.contains(' ') {
        format!("https://github.com/{trimmed}.git")
    } else {
        bail!("Invalid GitHub repo specifier (use owner/repo or https://...): {trimmed}");
    };
    let tail = full_url
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("repo")
        .trim_end_matches(".git");
    let clean_name: String = tail
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
        .collect();
    let repo_name = if clean_name.is_empty() {
        "cloned-repo".into()
    } else {
        clean_name
    };
    Ok((full_url, repo_name))
}

pub fn clone_github_repo_with_proxy(
    repo_input: &str,
    dest_parent: &Path,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<std::path::PathBuf> {
    let (raw_url, repo_name) = normalize_github_clone_url(repo_input)?;
    let target_url = proxy.rewrite_github_url(&raw_url);
    std::fs::create_dir_all(dest_parent)?;
    let dest = dest_parent.join(&repo_name);
    if dest.exists() {
        bail!("Target directory already exists: {}", dest.display());
    }
    let mut cmd = Command::new("git");
    cmd.args(["clone", "--depth", "1", &target_url])
        .arg(&dest);
    proxy.apply_to_command(&mut cmd);
    let out = cmd.output().context("Failed to execute git clone")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("git clone failed: {stderr}");
    }
    Ok(dest)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PrReviewEvent {
    #[default]
    Comment,
    Approve,
    RequestChanges,
}

impl PrReviewEvent {
    pub const ALL: [Self; 3] = [Self::Comment, Self::Approve, Self::RequestChanges];

    pub const fn as_api_str(self) -> &'static str {
        match self {
            Self::Comment => "COMMENT",
            Self::Approve => "APPROVE",
            Self::RequestChanges => "REQUEST_CHANGES",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Comment => "Comment",
            Self::Approve => "Approve",
            Self::RequestChanges => "Request Changes",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftPrReviewComment {
    pub path: String,
    pub line: usize,
    pub body: String,
}

pub fn fetch_pr_diff(
    workspace: &Path,
    pr_number: u64,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    run_gh(workspace, &["pr", "diff", &num], proxy)
}

pub fn build_pr_review_payload(
    event: PrReviewEvent,
    body: &str,
    comments: &[DraftPrReviewComment],
) -> serde_json::Value {
    let inline: Vec<serde_json::Value> = comments
        .iter()
        .filter(|c| !c.path.trim().is_empty() && c.line > 0 && !c.body.trim().is_empty())
        .map(|c| {
            serde_json::json!({
                "path": c.path.trim(),
                "line": c.line,
                "side": "RIGHT",
                "body": c.body.trim(),
            })
        })
        .collect();
    serde_json::json!({
        "event": event.as_api_str(),
        "body": body.trim(),
        "comments": inline,
    })
}

pub fn submit_pr_review(
    workspace: &Path,
    pr_number: u64,
    event: PrReviewEvent,
    body: &str,
    comments: &[DraftPrReviewComment],
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    let payload = build_pr_review_payload(event, body, comments);
    if body.trim().is_empty() && comments.is_empty() {
        bail!("PR review requires either a summary body or inline review comments");
    }
    let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{pr_number}/reviews");
    let json_bytes = serde_json::to_vec(&payload)?;
    let mut cmd = Command::new("gh");
    cmd.args(["api", "--method", "POST", &endpoint, "--input", "-"])
        .current_dir(workspace)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    proxy.apply_to_command(&mut cmd);
    let mut child = cmd
        .spawn()
        .context("Failed to launch `gh api` for submitting PR review")?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write as _;
        let _ = stdin.write_all(&json_bytes);
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("gh api PR review submission failed: {stderr}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn format_issue_task_prompt(issue: &GhIssueSummary) -> String {
    let labels = if issue.labels.is_empty() {
        String::new()
    } else {
        format!("\nLabels: {}", issue.labels.join(", "))
    };
    let body = issue.body.trim();
    format!(
        "Resolve GitHub Issue #{}: {}\nURL: {}{}\n\nIssue Description:\n{}\n\nPlease inspect the codebase, implement the fix/feature, run relevant tests, and prepare the changes cleanly for a PR that includes `Closes #{}`.",
        issue.number,
        issue.title,
        issue.url,
        labels,
        if body.is_empty() { "(no description)" } else { body },
        issue.number
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PrMergeStrategy {
    #[default]
    Squash,
    Merge,
    Rebase,
}

impl PrMergeStrategy {
    pub const ALL: [Self; 3] = [Self::Squash, Self::Merge, Self::Rebase];

    pub const fn cli_flag(self) -> &'static str {
        match self {
            Self::Squash => "--squash",
            Self::Merge => "--merge",
            Self::Rebase => "--rebase",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Squash => "Squash",
            Self::Merge => "Merge",
            Self::Rebase => "Rebase",
        }
    }
}

pub fn push_and_create_pr(
    workspace: &Path,
    base_branch: &str,
    title: &str,
    body: &str,
    draft: bool,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    let clean_title = title.trim();
    anyhow::ensure!(!clean_title.is_empty(), "PR title must not be empty");
    let mut push_cmd = Command::new("git");
    push_cmd.args(["push", "-u", "origin", "HEAD"]).current_dir(workspace);
    proxy.apply_to_command(&mut push_cmd);
    let push_out = push_cmd.output().context("Failed to execute git push")?;
    if !push_out.status.success() {
        let stderr = String::from_utf8_lossy(&push_out.stderr);
        bail!("git push failed: {}", stderr.trim());
    }

    let base = if base_branch.trim().is_empty() {
        "main"
    } else {
        base_branch.trim()
    };
    let mut args = vec![
        "pr",
        "create",
        "--base",
        base,
        "--title",
        clean_title,
        "--body",
        body.trim(),
    ];
    if draft {
        args.push("--draft");
    }
    run_gh(workspace, &args, proxy)
}

pub fn merge_pr(
    workspace: &Path,
    pr_number: u64,
    strategy: PrMergeStrategy,
    delete_branch: bool,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    let mut args = vec!["pr", "merge", &num, strategy.cli_flag()];
    if delete_branch {
        args.push("--delete-branch");
    }
    run_gh(workspace, &args, proxy)
}

/// Polls GitHub events via local `gh` CLI and returns `(new_cursor, event_context_prompt)` if new activity appeared.
pub fn poll_github_automation_event(
    workspace: &Path,
    trigger_kind: crate::desktop_state::AutomationTriggerKind,
    filter: &str,
    prev_cursor: &str,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<Option<(String, String)>> {
    use crate::desktop_state::AutomationTriggerKind;
    let f = filter.trim().to_ascii_lowercase();
    match trigger_kind {
        AutomationTriggerKind::GitHubIssues => {
            let issues = list_open_issues(workspace, proxy)?;
            let matched = issues
                .into_iter()
                .find(|iss| f.is_empty() || iss.title.to_ascii_lowercase().contains(&f) || iss.labels.iter().any(|l| l.to_ascii_lowercase().contains(&f)));
            if let Some(iss) = matched {
                let cursor = format!("issue:{}", iss.number);
                if cursor != prev_cursor {
                    return Ok(Some((cursor, format_issue_task_prompt(&iss))));
                }
            }
            Ok(None)
        }
        AutomationTriggerKind::GitHubPrComments => {
            let prs = list_open_prs(workspace, proxy)?;
            for pr in prs.into_iter().take(5) {
                if !f.is_empty() && !pr.title.to_ascii_lowercase().contains(&f) && !pr.head_ref.to_ascii_lowercase().contains(&f) {
                    continue;
                }
                let comments = fetch_pr_review_comments(workspace, pr.number, proxy).unwrap_or_default();
                if let Some(latest) = comments.last() {
                    let cursor = format!("pr-comment:{}:{}", pr.number, comments.len());
                    if cursor != prev_cursor {
                        let ctx = format!(
                            "[PR_NUMBER:{}][HEAD_REF:{}]\nNew PR comment on #{} ({}) at {}:{} by @{}:\n{}",
                            pr.number,
                            pr.head_ref,
                            pr.number,
                            pr.title,
                            latest.path,
                            latest.line.unwrap_or(0),
                            latest.author,
                            latest.body
                        );
                        return Ok(Some((cursor, ctx)));
                    }
                }
            }
            Ok(None)
        }
        AutomationTriggerKind::GitHubCiFailed => {
            let prs = list_open_prs(workspace, proxy)?;
            if let Some(pr) = prs.into_iter().find(|p| p.checks_summary.contains("fail") && (f.is_empty() || p.head_ref.to_ascii_lowercase().contains(&f))) {
                let cursor = format!("ci-fail:{}:{}", pr.number, pr.checks_summary);
                if cursor != prev_cursor {
                    let logs = fetch_failed_ci_logs(workspace, &pr.head_ref, proxy).unwrap_or_default();
                    let ctx = format!(
                        "[PR_NUMBER:{}][HEAD_REF:{}]\nCI checks failing on PR #{} ({}, {}):\n```text\n{}\n```",
                        pr.number, pr.head_ref, pr.number, pr.title, pr.checks_summary, logs
                    );
                    return Ok(Some((cursor, ctx)));
                }
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

pub fn push_worktree_branch(
    worktree_path: &Path,
    branch: Option<&str>,
    proxy: &pi_agent_core::ProxyConfig,
) -> Result<String> {
    if !worktree_path.exists() {
        bail!("Worktree path does not exist: {}", worktree_path.display());
    }
    let resolved_branch = match branch.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => b.to_string(),
        None => {
            let out = Command::new("git")
                .args(["rev-parse", "--abbrev-ref", "HEAD"])
                .current_dir(worktree_path)
                .output()
                .context("Failed to detect current branch in worktree")?;
            let b = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if b.is_empty() || b == "HEAD" {
                bail!("Worktree is on detached HEAD; specify a branch to push");
            }
            b
        }
    };
    let mut cmd = Command::new("git");
    cmd.args(["push", "-u", "origin", &resolved_branch])
        .current_dir(worktree_path);
    proxy.apply_to_command(&mut cmd);
    let out = cmd.output().context("Failed to execute git push")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("git push -u origin {resolved_branch} failed: {stderr}");
    }
    Ok(format!("Pushed branch `{resolved_branch}` to origin."))
}

pub fn checkout_pr_into_worktree(
    repo_dir: &Path,
    pr_number: u64,
    _head_ref: &str,
) -> Result<pi_agent_core::worktree::WorktreeInfo> {
    pi_agent_core::worktree::create_worktree_for_pr(repo_dir, pr_number)
}

#[cfg(test)]
pub fn build_ai_pr_draft_prompt(branch: &str, base_branch: &str, commits_and_diff: &str) -> String {
    let clipped: String = commits_and_diff.chars().take(12_000).collect();
    format!(
        "Draft a concise GitHub Pull Request title and markdown body for branch `{branch}` merging into `{base_branch}`.\n\
         Return a JSON object: {{\"title\": \"...\", \"body\": \"...\"}}\n\n\
         Changes:\n```\n{clipped}\n```"
    )
}

pub fn format_pr_ai_review_prompt(pr: &GhPrSummary, diff: &str) -> String {
    const MAX_DIFF_CHARS: usize = 40_000;
    let total_chars = diff.chars().count();
    let snippet = if total_chars > MAX_DIFF_CHARS {
        let head: String = diff.chars().take(MAX_DIFF_CHARS).collect();
        format!("{head}\n\n... [truncated {total_chars} -> {MAX_DIFF_CHARS} chars]")
    } else {
        diff.to_string()
    };
    format!(
        "Perform a thorough automated code review for PR #{}: {}\nBranch: {} -> {}\nURL: {}\n\nFocus on:\n1. Correctness bugs, edge cases, and race conditions\n2. Backward compatibility and security boundaries\n3. Missing test coverage\n\nOutput actionable findings citing exact file paths and line numbers.\n\n```diff\n{}\n```",
        pr.number, pr.title, pr.head_ref, pr.base_ref, pr.url, snippet
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_agent_core::Message;

    #[test]
    fn parses_gh_pr_issue_and_comments_json() {
        let prs_raw = r#"[{
            "number": 42,
            "title": "Fix sandbox rules",
            "author": {"login": "alice"},
            "headRefName": "fix/sandbox",
            "baseRefName": "main",
            "state": "OPEN",
            "isDraft": false,
            "url": "https://github.com/org/repo/pull/42",
            "reviewDecision": "CHANGES_REQUESTED",
            "statusCheckRollup": [{"conclusion": "FAILURE"}]
        }]"#;
        let prs = parse_gh_pr_list_json(prs_raw).unwrap();
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0].number, 42);
        assert_eq!(prs[0].checks_summary, "1/1 failed");

        let issues_raw = r#"[{
            "number": 9,
            "title": "Add dark mode",
            "author": {"login": "bob"},
            "labels": [{"name": "enhancement"}],
            "state": "OPEN",
            "url": "https://github.com/org/repo/issues/9",
            "body": "Details"
        }]"#;
        let issues = parse_gh_issue_list_json(issues_raw).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].labels, vec!["enhancement"]);

        let comments_raw = r#"[{
            "id": 1001,
            "user": {"login": "reviewer"},
            "path": "src/main.rs",
            "line": 12,
            "body": "Handle None here"
        }]"#;
        let comments = parse_gh_review_comments_json(comments_raw).unwrap();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].line, Some(12));

        let runs_raw = r#"[{
            "databaseId": 99123,
            "workflowName": "Nightly Check",
            "displayTitle": "chore: nightly check",
            "headBranch": "main",
            "status": "completed",
            "conclusion": "failure",
            "url": "https://github.com/org/repo/actions/runs/99123",
            "createdAt": "2026-12-05T10:00:00Z"
        }]"#;
        let runs = parse_gh_workflow_runs_json(runs_raw).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].database_id, 99123);
        assert_eq!(runs[0].conclusion, "failure");

        let (url, name) = normalize_github_clone_url("openai/codex").unwrap();
        assert_eq!(url, "https://github.com/openai/codex.git");
        assert_eq!(name, "codex");
        let (url2, name2) = normalize_github_clone_url("https://github.com/rust-lang/rust.git").unwrap();
        assert_eq!(name2, "rust");
        assert!(url2.contains("rust-lang/rust"));
    }

    #[test]
    fn exports_session_markdown_and_json() {
        let mut s = Session::new("s-exp", "Export Test");
        s.messages.push(Message::user("Explain diff"));
        s.messages.push(Message::assistant("Here is the summary."));
        let md = export_session_markdown(&s);
        assert!(md.contains("# Export Test"));
        assert!(md.contains("## User\n\nExplain diff"));
        assert!(md.contains("## Assistant\n\nHere is the summary."));
        let json = export_session_json(&s).unwrap();
        assert!(json.contains("s-exp"));
    }

    #[test]
    fn builds_pr_review_payload_and_issue_review_prompts() {
        let payload = build_pr_review_payload(
            PrReviewEvent::RequestChanges,
            "Please add edge-case tests.",
            &[DraftPrReviewComment {
                path: "src/lib.rs".into(),
                line: 42,
                body: "Missing empty-input guard".into(),
            }],
        );
        assert_eq!(payload["event"], "REQUEST_CHANGES");
        assert_eq!(payload["comments"][0]["line"], 42);

        let issue = GhIssueSummary {
            number: 88,
            title: "Fix proxy clone".into(),
            author: "alice".into(),
            labels: vec!["bug".into()],
            state: "OPEN".into(),
            url: "https://github.com/org/repo/issues/88".into(),
            body: "Clone should use proxy config.".into(),
        };
        let prompt = format_issue_task_prompt(&issue);
        assert!(prompt.contains("Closes #88"));
        assert!(prompt.contains("Fix proxy clone"));
        assert_eq!(PrMergeStrategy::Squash.cli_flag(), "--squash");
        assert!(build_ai_pr_draft_prompt("feat/x", "main", "+foo").contains("feat/x"));
    }
}
