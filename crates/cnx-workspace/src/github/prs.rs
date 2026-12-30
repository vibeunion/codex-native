use super::issues::{format_issue_task_prompt, list_open_issues};
use super::{fetch_owner_repo, run_gh};
use anyhow::{bail, Context, Result};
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
    #[serde(default)]
    pub labels: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhPrReviewComment {
    pub id: u64,
    pub author: String,
    pub path: String,
    pub line: Option<usize>,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<usize>,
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
                        let conc = c.get("conclusion").and_then(|v| v.as_str()).unwrap_or("");
                        let st = c
                            .get("status")
                            .or_else(|| c.get("state"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_uppercase();
                        conc.is_empty()
                            && matches!(st.as_str(), "IN_PROGRESS" | "QUEUED" | "PENDING")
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

        let labels: Vec<String> = item
            .get("labels")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|l| {
                        l.as_str()
                            .or_else(|| l.get("name").and_then(|n| n.as_str()))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();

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
            labels,
        });
    }
    Ok(out)
}

pub fn parse_gh_review_comments_json(raw: &str) -> Result<Vec<GhPrReviewComment>> {
    let val: serde_json::Value =
        serde_json::from_str(raw).context("Invalid gh pull comments JSON")?;
    let top = val
        .as_array()
        .context("gh pull comments JSON must be an array")?;
    // `--slurp` with `--paginate` produces an array of arrays (`[[...], [...]]`).
    let mut flat_items: Vec<&serde_json::Value> = Vec::new();
    for entry in top {
        if let Some(page) = entry.as_array() {
            flat_items.extend(page.iter());
        } else {
            flat_items.push(entry);
        }
    }
    let mut out = Vec::with_capacity(flat_items.len());
    for item in flat_items {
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
        let start_line = item
            .get("start_line")
            .or_else(|| item.get("original_start_line"))
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .filter(|n| *n > 0);
        let body = item
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let node_id = item
            .get("node_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if body.trim().is_empty() {
            continue;
        }
        out.push(GhPrReviewComment {
            id,
            author,
            path,
            line,
            body,
            node_id,
            thread_id: None,
            resolved: false,
            start_line,
        });
    }
    Ok(out)
}

pub fn list_open_prs(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhPrSummary>> {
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
            "number,title,author,headRefName,baseRefName,state,isDraft,url,reviewDecision,statusCheckRollup,labels",
        ],
        proxy,
    )?;
    parse_gh_pr_list_json(&raw)
}

pub fn fetch_pr_review_comments(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhPrReviewComment>> {
    let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{pr_number}/comments");
    let raw = run_gh(
        workspace,
        &["api", &endpoint, "--paginate", "--slurp"],
        proxy,
    )?;
    let mut comments = parse_gh_review_comments_json(&raw)?;
    if let Ok(thread_map) = fetch_pr_review_thread_map(workspace, pr_number, proxy) {
        for c in &mut comments {
            if let Some((tid, resolved)) = thread_map.get(&c.id) {
                c.thread_id = Some(tid.clone());
                c.resolved = *resolved;
            }
        }
    }
    Ok(comments)
}

pub fn fetch_pr_review_thread_map(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<std::collections::HashMap<u64, (String, bool)>> {
    let (owner, repo) = fetch_owner_repo(workspace, proxy)?;
    let query = r#"
query($owner:String!, $repo:String!, $pr:Int!) {
  repository(owner:$owner, name:$repo) {
    pullRequest(number:$pr) {
      reviewThreads(first:100) {
        nodes {
          id
          isResolved
          comments(first:50) {
            nodes {
              databaseId
            }
          }
        }
      }
    }
  }
}
"#;
    let pr_str = pr_number.to_string();
    let owner_arg = format!("owner={owner}");
    let repo_arg = format!("repo={repo}");
    let query_arg = format!("query={query}");
    let pr_flag = format!("pr={pr_str}");
    let raw = run_gh(
        workspace,
        &[
            "api", "graphql", "-f", &query_arg, "-f", &owner_arg, "-f", &repo_arg, "-F", &pr_flag,
        ],
        proxy,
    )?;
    let doc: serde_json::Value = serde_json::from_str(&raw)?;
    let mut map = std::collections::HashMap::new();
    if let Some(threads) = doc
        .pointer("/data/repository/pullRequest/reviewThreads/nodes")
        .and_then(|v| v.as_array())
    {
        for t in threads {
            let Some(tid) = t.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let resolved = t
                .get("isResolved")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(nodes) = t.pointer("/comments/nodes").and_then(|v| v.as_array()) {
                for c in nodes {
                    if let Some(db_id) = c.get("databaseId").and_then(|v| v.as_u64()) {
                        map.insert(db_id, (tid.to_string(), resolved));
                    }
                }
            }
        }
    }
    Ok(map)
}

pub fn reply_to_pr_review_comment(
    workspace: &Path,
    pr_number: u64,
    comment_id: u64,
    body: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let trimmed = body.trim();
    anyhow::ensure!(!trimmed.is_empty(), "PR reply body cannot be empty");
    let endpoint =
        format!("repos/{{owner}}/{{repo}}/pulls/{pr_number}/comments/{comment_id}/replies");
    let body_arg = format!("body={trimmed}");
    run_gh(workspace, &["api", &endpoint, "-f", &body_arg], proxy)
}

pub fn set_pr_review_thread_resolved(
    workspace: &Path,
    thread_node_id: &str,
    resolved: bool,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<()> {
    let mutation = if resolved {
        r#"mutation($id:ID!) { resolveReviewThread(input:{threadId:$id}) { thread { isResolved } } }"#
    } else {
        r#"mutation($id:ID!) { unresolveReviewThread(input:{threadId:$id}) { thread { isResolved } } }"#
    };
    let query_arg = format!("query={mutation}");
    let id_arg = format!("id={}", thread_node_id.trim());
    run_gh(
        workspace,
        &["api", "graphql", "-f", &query_arg, "-f", &id_arg],
        proxy,
    )?;
    Ok(())
}

pub fn collect_branch_pr_context(workspace: &Path, base_branch: &str) -> Result<(String, String)> {
    let timeout = std::time::Duration::from_secs(10);
    let mut branch_cmd = Command::new("git");
    branch_cmd
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(workspace);
    let branch_out = crate::file_browser::run_std_command_bounded(
        &mut branch_cmd,
        "git rev-parse",
        timeout,
        32 * 1024,
    )?;
    let branch = String::from_utf8_lossy(&branch_out.stdout)
        .trim()
        .to_string();
    let base = if base_branch.trim().is_empty() {
        "main"
    } else {
        base_branch.trim()
    };
    let range = format!("{base}...HEAD");
    let mut log_cmd = Command::new("git");
    log_cmd
        .args(["log", "--oneline", "-n", "25", &range])
        .current_dir(workspace);
    let log_out =
        crate::file_browser::run_std_command_bounded(&mut log_cmd, "git log", timeout, 256 * 1024)?;
    let mut diff_cmd = Command::new("git");
    diff_cmd
        .args(["diff", "--stat", &range])
        .current_dir(workspace);
    let diff_out = crate::file_browser::run_std_command_bounded(
        &mut diff_cmd,
        "git diff --stat",
        timeout,
        256 * 1024,
    )?;
    let combined = format!(
        "Commits:\n{}\n\nDiff Stat:\n{}",
        String::from_utf8_lossy(&log_out.stdout).trim(),
        String::from_utf8_lossy(&diff_out.stdout).trim()
    );
    Ok((branch, combined))
}

pub fn fetch_failed_ci_logs(
    workspace: &Path,
    branch: &str,
    proxy: &cnx_providers::ProxyConfig,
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
    let runs: Vec<serde_json::Value> =
        serde_json::from_str(&runs_raw).context("Invalid gh run list JSON")?;
    let Some(run_id) = runs
        .first()
        .and_then(|r| r.get("databaseId"))
        .and_then(|v| v.as_u64())
    else {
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
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let pr_str = pr_number.to_string();
    run_gh(
        workspace,
        &["pr", "comment", &pr_str, "--body", body],
        proxy,
    )
}

pub fn post_pr_inline_line_comment(
    workspace: &Path,
    pr_number: u64,
    path: &str,
    line: usize,
    body: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let trimmed = body.trim();
    anyhow::ensure!(
        !trimmed.is_empty(),
        "Inline PR comment body cannot be empty"
    );
    let clean_path = path.trim();
    if !clean_path.is_empty() && line > 0 {
        let draft = DraftPrReviewComment {
            path: clean_path.to_string(),
            line,
            body: trimmed.to_string(),
        };
        if let Ok(res) = submit_pr_review(
            workspace,
            pr_number,
            PrReviewEvent::Comment,
            "",
            &[draft],
            proxy,
        ) {
            return Ok(res);
        }
        let fallback = format!("**`{clean_path}:{line}`**\n\n{trimmed}");
        return post_pr_review_comment(workspace, pr_number, &fallback, proxy);
    }
    post_pr_review_comment(workspace, pr_number, trimmed, proxy)
}

pub fn remove_pr_label(
    workspace: &Path,
    pr_number: u64,
    label: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean = label.trim();
    anyhow::ensure!(!clean.is_empty(), "Label name cannot be empty");
    let num = pr_number.to_string();
    run_gh(
        workspace,
        &["pr", "edit", &num, "--remove-label", clean],
        proxy,
    )
}

pub fn mark_pr_ready(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    run_gh(workspace, &["pr", "ready", &num], proxy)
}

fn is_valid_github_ident(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

fn is_reserved_github_owner(owner: &str) -> bool {
    matches!(
        owner.to_ascii_lowercase().as_str(),
        "settings"
            | "notifications"
            | "explore"
            | "marketplace"
            | "issues"
            | "pulls"
            | "login"
            | "signup"
            | "orgs"
            | "topics"
            | "trending"
            | "collections"
            | "events"
            | "sponsors"
            | "about"
            | "pricing"
            | "features"
            | "enterprise"
            | "team"
            | "security"
            | "customer-stories"
            | "search"
            | "new"
            | "account"
            | "sessions"
    )
}

pub fn detect_github_clone_url(input: &str) -> Option<(String, String)> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }

    if let Some(rest) = trimmed.strip_prefix("git@github.com:") {
        let path = rest.trim_end_matches('/');
        let mut parts = path.split('/');
        let owner = parts.next()?;
        let raw_repo = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let repo = raw_repo.strip_suffix(".git").unwrap_or(raw_repo);
        if !is_valid_github_ident(owner)
            || !is_valid_github_ident(repo)
            || is_reserved_github_owner(owner)
        {
            return None;
        }
        return Some((
            format!("git@github.com:{owner}/{repo}.git"),
            format!("{owner}/{repo}"),
        ));
    }

    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let lower = without_scheme.to_ascii_lowercase();
    let rest = if lower.starts_with("www.github.com/") {
        &without_scheme["www.github.com/".len()..]
    } else if lower.starts_with("github.com/") {
        &without_scheme["github.com/".len()..]
    } else {
        return None;
    };

    let path_only = rest.split(['?', '#']).next().unwrap_or("");
    let mut parts = path_only.split('/').filter(|s| !s.is_empty());
    let owner = parts.next()?;
    let raw_repo = parts.next()?;
    let repo = raw_repo.strip_suffix(".git").unwrap_or(raw_repo);
    if !is_valid_github_ident(owner)
        || !is_valid_github_ident(repo)
        || is_reserved_github_owner(owner)
    {
        return None;
    }
    Some((
        format!("https://github.com/{owner}/{repo}.git"),
        format!("{owner}/{repo}"),
    ))
}

pub fn normalize_github_clone_url(input: &str) -> Result<(String, String)> {
    let trimmed = input.trim().trim_end_matches('/');
    anyhow::ensure!(
        !trimmed.is_empty(),
        "Repository URL or owner/repo must not be empty"
    );
    if let Some((clone_url, slug)) = detect_github_clone_url(trimmed) {
        let tail = slug.rsplit('/').next().unwrap_or("repo");
        let clean_name: String = tail
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
            .collect();
        let repo_name = if clean_name.is_empty() {
            "cloned-repo".into()
        } else {
            clean_name
        };
        return Ok((clone_url, repo_name));
    }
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
    proxy: &cnx_providers::ProxyConfig,
) -> Result<std::path::PathBuf> {
    let (raw_url, repo_name) = normalize_github_clone_url(repo_input)?;
    let candidates = proxy.github_url_candidates_prioritized(&raw_url);
    std::fs::create_dir_all(dest_parent)?;
    let dest = dest_parent.join(&repo_name);
    if dest.exists() {
        bail!("Target directory already exists: {}", dest.display());
    }
    let mut errors = Vec::new();
    for target_url in &candidates {
        let _ = std::fs::remove_dir_all(&dest);
        let mut cmd = Command::new("git");
        cmd.args(["clone", "--depth", "1", "--", target_url])
            .arg(&dest)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_HTTP_LOW_SPEED_LIMIT", "1000")
            .env("GIT_HTTP_LOW_SPEED_TIME", "10");
        proxy.apply_to_command(&mut cmd);
        match crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "git clone",
            std::time::Duration::from_secs(120),
            512 * 1024,
        ) {
            Ok(out) if out.status.success() => {
                cnx_providers::proxy::record_candidate_outcome(&raw_url, target_url, true);
                return Ok(dest);
            }
            Ok(out) => {
                let _ = std::fs::remove_dir_all(&dest);
                cnx_providers::proxy::record_candidate_outcome(&raw_url, target_url, false);
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                errors.push(format!("{target_url}: {stderr}"));
            }
            Err(err) => {
                let _ = std::fs::remove_dir_all(&dest);
                cnx_providers::proxy::record_candidate_outcome(&raw_url, target_url, false);
                errors.push(format!("{target_url}: {err}"));
            }
        }
    }
    bail!(
        "git clone failed across {} endpoint(s): {}",
        candidates.len(),
        errors.join(" | ")
    )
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
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    run_gh(workspace, &["pr", "diff", &num], proxy)
}

/// Returns the current head commit SHA so review artifacts can be bound to a revision.
pub fn fetch_pr_head_sha(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    let raw = run_gh(
        workspace,
        &[
            "pr",
            "view",
            &num,
            "--json",
            "headRefOid",
            "--jq",
            ".headRefOid",
        ],
        proxy,
    )?;
    let sha = raw.trim().trim_matches('"').to_string();
    anyhow::ensure!(!sha.is_empty(), "PR head SHA was empty");
    Ok(sha)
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
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let payload = build_pr_review_payload(event, body, comments);
    if body.trim().is_empty() && comments.is_empty() {
        bail!("PR review requires either a summary body or inline review comments");
    }
    let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{pr_number}/reviews");
    let json_bytes = serde_json::to_vec(&payload)?;
    let mut cmd = Command::new("gh");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.args(["api", "--method", "POST", &endpoint, "--input", "-"])
        .current_dir(workspace)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    proxy.apply_to_command(&mut cmd);
    let mut child = cmd
        .spawn()
        .context("Failed to launch `gh api` for submitting PR review")?;
    let stdin_pipe = child.stdin.take();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdin_handle = std::thread::spawn(move || {
        if let Some(mut stdin) = stdin_pipe {
            use std::io::Write as _;
            let _ = stdin.write_all(&json_bytes);
            let _ = stdin.flush();
        }
    });
    let read_capped = |pipe: Option<std::process::ChildStdout>,
                       err_pipe: Option<std::process::ChildStderr>| {
        let cap = 256 * 1024usize;
        let out_handle = std::thread::spawn(move || -> Vec<u8> {
            use std::io::Read as _;
            let Some(mut p) = pipe else {
                return Vec::new();
            };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            while let Ok(n) = p.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if buf.len() < cap {
                    let take = n.min(cap - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
            buf
        });
        let err_handle = std::thread::spawn(move || -> Vec<u8> {
            use std::io::Read as _;
            let Some(mut p) = err_pipe else {
                return Vec::new();
            };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            while let Ok(n) = p.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if buf.len() < cap {
                    let take = n.min(cap - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
            buf
        });
        (out_handle, err_handle)
    };
    let (out_handle, err_handle) = read_capped(stdout_pipe, stderr_pipe);
    let started = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("gh api PR review submission timed out after 30s");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let _ = stdin_handle.join();
    let stdout_bytes = out_handle.join().unwrap_or_default();
    let stderr_bytes = err_handle.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        bail!("gh api PR review submission failed: {stderr}");
    }
    Ok(String::from_utf8_lossy(&stdout_bytes).into_owned())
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
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_title = title.trim();
    anyhow::ensure!(!clean_title.is_empty(), "PR title must not be empty");
    let mut push_cmd = Command::new("git");
    push_cmd
        .args(["push", "-u", "origin", "HEAD"])
        .current_dir(workspace)
        .env("GIT_TERMINAL_PROMPT", "0");
    proxy.apply_to_command(&mut push_cmd);
    let push_out = crate::file_browser::run_std_command_bounded(
        &mut push_cmd,
        "git push",
        std::time::Duration::from_secs(60),
        256 * 1024,
    )
    .context("Failed to execute git push")?;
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

pub fn build_pr_edit_args(
    pr_number: u64,
    add_labels: &[String],
    add_reviewers: &[String],
    add_assignees: &[String],
) -> Result<Vec<String>> {
    let labels: Vec<String> = add_labels
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let reviewers: Vec<String> = add_reviewers
        .iter()
        .map(|s| s.trim().trim_start_matches('@').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let assignees: Vec<String> = add_assignees
        .iter()
        .map(|s| s.trim().trim_start_matches('@').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    anyhow::ensure!(
        !labels.is_empty() || !reviewers.is_empty() || !assignees.is_empty(),
        "Provide at least one label, reviewer, or assignee"
    );
    let mut args = vec!["pr".to_string(), "edit".to_string(), pr_number.to_string()];
    if !labels.is_empty() {
        args.push("--add-label".to_string());
        args.push(labels.join(","));
    }
    if !reviewers.is_empty() {
        args.push("--add-reviewer".to_string());
        args.push(reviewers.join(","));
    }
    if !assignees.is_empty() {
        args.push("--add-assignee".to_string());
        args.push(assignees.join(","));
    }
    Ok(args)
}

pub fn edit_pr_metadata(
    workspace: &Path,
    pr_number: u64,
    add_labels: &[String],
    add_reviewers: &[String],
    add_assignees: &[String],
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let owned = build_pr_edit_args(pr_number, add_labels, add_reviewers, add_assignees)?;
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    run_gh(workspace, &refs, proxy)
}

pub fn convert_pr_to_draft(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    run_gh(workspace, &["pr", "ready", &num, "--undo"], proxy)
}

pub fn set_pr_state(
    workspace: &Path,
    pr_number: u64,
    close: bool,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    let sub = if close { "close" } else { "reopen" };
    run_gh(workspace, &["pr", sub, &num], proxy)
}

pub fn merge_pr(
    workspace: &Path,
    pr_number: u64,
    strategy: PrMergeStrategy,
    delete_branch: bool,
    proxy: &cnx_providers::ProxyConfig,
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
    trigger_kind: cnx_protocol::AutomationTriggerKind,
    filter: &str,
    prev_cursor: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Option<(String, String)>> {
    use cnx_protocol::AutomationTriggerKind;
    let f = filter.trim().to_ascii_lowercase();
    match trigger_kind {
        AutomationTriggerKind::GitHubIssues => {
            let issues = list_open_issues(workspace, proxy)?;
            let matched = issues.into_iter().find(|iss| {
                f.is_empty()
                    || iss.title.to_ascii_lowercase().contains(&f)
                    || iss
                        .labels
                        .iter()
                        .any(|l| l.to_ascii_lowercase().contains(&f))
            });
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
                if !f.is_empty()
                    && !pr.title.to_ascii_lowercase().contains(&f)
                    && !pr.head_ref.to_ascii_lowercase().contains(&f)
                {
                    continue;
                }
                let comments =
                    fetch_pr_review_comments(workspace, pr.number, proxy).unwrap_or_default();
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
            if let Some(pr) = prs.into_iter().find(|p| {
                p.checks_summary.contains("fail")
                    && (f.is_empty() || p.head_ref.to_ascii_lowercase().contains(&f))
            }) {
                let cursor = format!("ci-fail:{}:{}", pr.number, pr.checks_summary);
                if cursor != prev_cursor {
                    let logs =
                        fetch_failed_ci_logs(workspace, &pr.head_ref, proxy).unwrap_or_default();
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
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    if !worktree_path.exists() {
        bail!("Worktree path does not exist: {}", worktree_path.display());
    }
    let resolved_branch = match branch.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => b.to_string(),
        None => {
            let mut branch_cmd = Command::new("git");
            branch_cmd
                .args(["rev-parse", "--abbrev-ref", "HEAD"])
                .current_dir(worktree_path);
            let out = crate::file_browser::run_std_command_bounded(
                &mut branch_cmd,
                "git rev-parse",
                std::time::Duration::from_secs(10),
                32 * 1024,
            )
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
        .current_dir(worktree_path)
        .env("GIT_TERMINAL_PROMPT", "0");
    proxy.apply_to_command(&mut cmd);
    let out = crate::file_browser::run_std_command_bounded(
        &mut cmd,
        "git push",
        std::time::Duration::from_secs(60),
        256 * 1024,
    )
    .context("Failed to execute git push")?;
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
) -> Result<cnx_integrations::worktree::WorktreeInfo> {
    cnx_integrations::worktree::create_worktree_for_pr(repo_dir, pr_number)
}

pub fn build_ai_pr_draft_prompt(branch: &str, base_branch: &str, commits_and_diff: &str) -> String {
    let clipped: String = commits_and_diff.chars().take(12_000).collect();
    format!(
        "Draft a concise GitHub Pull Request title and markdown body for branch `{branch}` merging into `{base_branch}`.\n\
         Return a JSON object: {{\"title\": \"...\", \"body\": \"...\"}}\n\n\
         Changes:\n```\n{clipped}\n```"
    )
}

/// Extracts a fenced ```` ```suggestion ```` replacement block from a GitHub PR review comment body.
pub fn extract_pr_suggestion_block(body: &str) -> Option<String> {
    let mut lines = body.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed
            .strip_prefix("```")
            .is_some_and(|rest| rest.trim().eq_ignore_ascii_case("suggestion"))
        {
            let mut buf = Vec::new();
            for inner in lines.by_ref() {
                if inner.trim().starts_with("```") {
                    return Some(buf.join("\n"));
                }
                buf.push(inner);
            }
        }
    }
    None
}

/// Applies a 1-based line suggestion replacement into a workspace-relative file safely.
///
/// Legacy helper without revision binding. Prefer `apply_pr_suggestion_to_file_verified`
/// when applying suggestions sourced from a remote PR/MR.
pub fn apply_pr_suggestion_to_file(
    workspace: &Path,
    rel_path: &str,
    line: usize,
    suggestion: &str,
) -> Result<()> {
    anyhow::ensure!(line > 0, "Suggestion line must be >= 1");
    apply_pr_suggestion_range(workspace, rel_path, line, line, suggestion, None)
}

/// Applies a suggestion only if the local file still contains the exact lines
/// captured from the remote diff at `start_line..=end_line`.
///
/// This prevents applying a remote suggestion against a different branch,
/// a stale local file, or a shifted line range.
pub fn apply_pr_suggestion_to_file_verified(
    workspace: &Path,
    rel_path: &str,
    start_line: usize,
    end_line: usize,
    suggestion: &str,
    expected_original: &[String],
) -> Result<()> {
    anyhow::ensure!(start_line > 0, "Suggestion start line must be >= 1");
    anyhow::ensure!(
        end_line >= start_line,
        "Suggestion line range is invalid: {start_line}..={end_line}"
    );
    anyhow::ensure!(
        expected_original.len() == end_line.saturating_sub(start_line) + 1,
        "Suggestion original-line snapshot does not match range {start_line}..={end_line}"
    );
    apply_pr_suggestion_range(
        workspace,
        rel_path,
        start_line,
        end_line,
        suggestion,
        Some(expected_original),
    )
}

fn apply_pr_suggestion_range(
    workspace: &Path,
    rel_path: &str,
    start_line: usize,
    end_line: usize,
    suggestion: &str,
    expected_original: Option<&[String]>,
) -> Result<()> {
    use std::io::Write as _;
    let target = crate::file_browser::resolve_safe_workspace_existing_path(workspace, rel_path)
        .with_context(|| format!("Unsafe suggestion target path: {rel_path}"))?;
    let meta = std::fs::symlink_metadata(&target)?;
    anyhow::ensure!(
        meta.file_type().is_file(),
        "Suggestion target is not a regular file: {rel_path}"
    );
    anyhow::ensure!(
        meta.len() <= 4 * 1024 * 1024,
        "Suggestion target file exceeds 4 MiB safety limit: {rel_path}"
    );
    let raw = std::fs::read_to_string(&target)
        .with_context(|| format!("Failed reading {} for suggestion apply", target.display()))?;
    let trailing_nl = raw.ends_with('\n');
    let mut file_lines: Vec<String> = raw.lines().map(str::to_string).collect();
    let start_idx = start_line.saturating_sub(1);
    let end_idx = end_line.saturating_sub(1);
    anyhow::ensure!(
        end_idx < file_lines.len(),
        "Suggestion range {start_line}..={end_line} out of bounds ({} lines)",
        file_lines.len()
    );
    if let Some(expected) = expected_original {
        let actual = file_lines
            .get(start_idx..=end_idx)
            .context("Suggestion range out of bounds")?;
        if actual.len() != expected.len()
            || actual
                .iter()
                .zip(expected.iter())
                .any(|(left, right)| left != right)
        {
            bail!(
                "Local file `{rel_path}` no longer matches the remote diff at lines {start_line}..={end_line}; reload the PR/MR diff or switch to the matching branch before applying this suggestion"
            );
        }
    }
    let repl_lines: Vec<String> = if suggestion.is_empty() {
        Vec::new()
    } else {
        suggestion.lines().map(str::to_string).collect()
    };
    file_lines.splice(start_idx..=end_idx, repl_lines);
    let mut updated = file_lines.join("\n");
    if trailing_nl && !updated.ends_with('\n') {
        updated.push('\n');
    }
    let parent = target
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Missing parent directory"))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(updated.as_bytes())?;
    tmp.flush()?;
    tmp.persist(&target).map_err(|e| e.error)?;
    Ok(())
}

/// Discovers a repository Pull Request template in standard GitHub locations.
pub fn discover_pr_template(workspace: &Path) -> Option<String> {
    let candidates = [
        ".github/pull_request_template.md",
        ".github/PULL_REQUEST_TEMPLATE.md",
        "docs/pull_request_template.md",
        "PULL_REQUEST_TEMPLATE.md",
    ];
    for rel in candidates {
        let path = workspace.join(rel);
        if path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&path) {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.chars().take(16_000).collect());
                }
            }
        }
    }
    None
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

pub fn update_pr_branch(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    run_gh(workspace, &["pr", "update-branch", &num], proxy)
}

pub fn checkout_pr_locally(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let num = pr_number.to_string();
    run_gh(workspace, &["pr", "checkout", &num], proxy)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhPrCommitItem {
    pub oid_short: String,
    pub message_headline: String,
    pub author: String,
    pub committed_date: String,
}

pub fn parse_pr_commits_json(raw: &str) -> Vec<GhPrCommitItem> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(arr) = val.get("commits").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|c| {
            let oid = c.get("oid")?.as_str()?.trim();
            if oid.is_empty() {
                return None;
            }
            let author = c
                .get("authors")
                .and_then(|a| a.as_array())
                .and_then(|arr| arr.first())
                .and_then(|u| u.get("login").or_else(|| u.get("name")))
                .and_then(|s| s.as_str())
                .unwrap_or("author")
                .to_string();
            Some(GhPrCommitItem {
                oid_short: oid.chars().take(7).collect(),
                message_headline: c
                    .get("messageHeadline")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string(),
                author,
                committed_date: c
                    .get("committedDate")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

pub fn fetch_pr_commits(
    workspace: &Path,
    pr_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhPrCommitItem>> {
    let num = pr_number.to_string();
    let raw = run_gh(workspace, &["pr", "view", &num, "--json", "commits"], proxy)?;
    Ok(parse_pr_commits_json(&raw))
}

pub fn build_pr_auto_merge_args(
    pr_number: u64,
    strategy: PrMergeStrategy,
    enable: bool,
) -> Vec<String> {
    if enable {
        vec![
            "pr".to_string(),
            "merge".to_string(),
            pr_number.to_string(),
            "--auto".to_string(),
            strategy.cli_flag().to_string(),
        ]
    } else {
        vec![
            "pr".to_string(),
            "merge".to_string(),
            pr_number.to_string(),
            "--disable-auto".to_string(),
        ]
    }
}

pub fn set_pr_auto_merge(
    workspace: &Path,
    pr_number: u64,
    strategy: PrMergeStrategy,
    enable: bool,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let owned = build_pr_auto_merge_args(pr_number, strategy, enable);
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    run_gh(workspace, &refs, proxy)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackedPrNode {
    pub pr_number: u64,
    pub title: String,
    pub head_ref: String,
    pub base_ref: String,
    pub depth: usize,
    pub parent_pr: Option<u64>,
}

pub fn build_stacked_pr_tree(prs: &[GhPrSummary]) -> Vec<StackedPrNode> {
    use std::collections::{HashMap, HashSet};
    let mut head_to_pr: HashMap<&str, u64> = HashMap::new();
    let mut by_num: HashMap<u64, &GhPrSummary> = HashMap::new();
    for pr in prs {
        head_to_pr.entry(pr.head_ref.as_str()).or_insert(pr.number);
        by_num.insert(pr.number, pr);
    }
    let mut parent_map: HashMap<u64, Option<u64>> = HashMap::new();
    let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut roots: Vec<u64> = Vec::new();
    for pr in prs {
        let p = head_to_pr
            .get(pr.base_ref.as_str())
            .copied()
            .filter(|&pid| pid != pr.number);
        parent_map.insert(pr.number, p);
        if let Some(pid) = p {
            children.entry(pid).or_default().push(pr.number);
        } else {
            roots.push(pr.number);
        }
    }
    roots.sort_unstable();
    for list in children.values_mut() {
        list.sort_unstable();
    }

    let mut out = Vec::with_capacity(prs.len());
    let mut visited: HashSet<u64> = HashSet::new();

    fn dfs(
        num: u64,
        depth: usize,
        parent: Option<u64>,
        by_num: &HashMap<u64, &GhPrSummary>,
        children: &HashMap<u64, Vec<u64>>,
        visited: &mut HashSet<u64>,
        out: &mut Vec<StackedPrNode>,
    ) {
        if !visited.insert(num) {
            return;
        }
        if let Some(pr) = by_num.get(&num) {
            out.push(StackedPrNode {
                pr_number: pr.number,
                title: pr.title.clone(),
                head_ref: pr.head_ref.clone(),
                base_ref: pr.base_ref.clone(),
                depth,
                parent_pr: parent,
            });
        }
        if let Some(kids) = children.get(&num) {
            for &kid in kids {
                dfs(kid, depth + 1, Some(num), by_num, children, visited, out);
            }
        }
    }

    for r in roots {
        dfs(r, 0, None, &by_num, &children, &mut visited, &mut out);
    }
    // Emit any PRs belonging to a branch cycle so nothing disappears
    let mut remaining: Vec<u64> = prs
        .iter()
        .map(|p| p.number)
        .filter(|n| !visited.contains(n))
        .collect();
    remaining.sort_unstable();
    for n in remaining {
        dfs(
            n,
            0,
            parent_map.get(&n).copied().flatten(),
            &by_num,
            &children,
            &mut visited,
            &mut out,
        );
    }
    out
}

pub fn cascade_update_stacked_prs(
    workspace: &Path,
    pr_numbers: &[u64],
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    if pr_numbers.is_empty() {
        bail!("No stacked PRs provided");
    }
    let mut updated = Vec::new();
    for &num in pr_numbers {
        match update_pr_branch(workspace, num, proxy) {
            Ok(_) => updated.push(format!("#{num}")),
            Err(e) => {
                if updated.is_empty() {
                    return Err(e);
                }
                bail!(
                    "Updated {} before PR #{num} failed: {e}",
                    updated.join(", ")
                );
            }
        }
    }
    Ok(format!("Cascade updated PRs: {}", updated.join(" -> ")))
}
