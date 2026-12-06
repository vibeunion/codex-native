use super::run_gh;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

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
pub struct GhIssueComment {
    pub id: u64,
    pub author: String,
    pub body: String,
    pub created_at: String,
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

pub fn list_open_issues(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhIssueSummary>> {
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

pub fn create_github_issue(
    workspace: &Path,
    title: &str,
    body: &str,
    labels: &[String],
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_title = title.trim();
    anyhow::ensure!(!clean_title.is_empty(), "Issue title must not be empty");
    let mut args = vec![
        "issue".to_string(),
        "create".to_string(),
        "--title".to_string(),
        clean_title.to_string(),
        "--body".to_string(),
        body.trim().to_string(),
    ];
    for lbl in labels {
        let t = lbl.trim();
        if !t.is_empty() {
            args.push("--label".to_string());
            args.push(t.to_string());
        }
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_gh(workspace, &arg_refs, proxy)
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

pub fn parse_gh_issue_comments_json(raw: &str) -> Result<Vec<GhIssueComment>> {
    let val: serde_json::Value =
        serde_json::from_str(raw).context("Invalid gh issue view comments JSON")?;
    let arr = val
        .get("comments")
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for item in arr {
        let id = item.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        let author = item
            .get("author")
            .and_then(|a| a.get("login"))
            .and_then(|v| v.as_str())
            .or_else(|| {
                item.get("user")
                    .and_then(|u| u.get("login"))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("unknown")
            .to_string();
        let body = item
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let created_at = item
            .get("createdAt")
            .or_else(|| item.get("created_at"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !body.trim().is_empty() {
            out.push(GhIssueComment {
                id,
                author,
                body,
                created_at,
            });
        }
    }
    Ok(out)
}

pub fn fetch_issue_comments(
    workspace: &Path,
    issue_number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhIssueComment>> {
    let num = issue_number.to_string();
    let raw = run_gh(
        workspace,
        &["issue", "view", &num, "--json", "comments"],
        proxy,
    )?;
    parse_gh_issue_comments_json(&raw)
}

pub fn comment_on_issue(
    workspace: &Path,
    issue_number: u64,
    body: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    anyhow::ensure!(!body.trim().is_empty(), "Issue comment cannot be empty");
    let num = issue_number.to_string();
    run_gh(
        workspace,
        &["issue", "comment", &num, "--body", body],
        proxy,
    )
}

pub fn set_issue_state(
    workspace: &Path,
    issue_number: u64,
    closed: bool,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let num = issue_number.to_string();
    let verb = if closed { "close" } else { "reopen" };
    run_gh(workspace, &["issue", verb, &num], proxy)
}

pub fn build_issue_edit_args(
    issue_number: u64,
    add_labels: &[String],
    add_assignees: &[String],
) -> Result<Vec<String>> {
    let labels: Vec<String> = add_labels
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let assignees: Vec<String> = add_assignees
        .iter()
        .map(|s| s.trim().trim_start_matches('@').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    anyhow::ensure!(
        !labels.is_empty() || !assignees.is_empty(),
        "Provide at least one label or assignee"
    );
    let mut args = vec![
        "issue".to_string(),
        "edit".to_string(),
        issue_number.to_string(),
    ];
    if !labels.is_empty() {
        args.push("--add-label".to_string());
        args.push(labels.join(","));
    }
    if !assignees.is_empty() {
        args.push("--add-assignee".to_string());
        args.push(assignees.join(","));
    }
    Ok(args)
}

pub fn edit_issue_metadata(
    workspace: &Path,
    issue_number: u64,
    add_labels: &[String],
    add_assignees: &[String],
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let owned = build_issue_edit_args(issue_number, add_labels, add_assignees)?;
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    run_gh(workspace, &refs, proxy)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhIssueTemplate {
    pub file_name: String,
    pub name: String,
    pub default_title: String,
    pub labels: Vec<String>,
    pub body: String,
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let t = raw.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

pub fn parse_issue_template_markdown(file_name: &str, raw: &str) -> GhIssueTemplate {
    let normalized = raw.replace("\r\n", "\n");
    let stem = file_name
        .strip_suffix(".md")
        .or_else(|| file_name.strip_suffix(".markdown"))
        .unwrap_or(file_name)
        .to_string();
    let mut name = stem;
    let mut default_title = String::new();
    let mut labels = Vec::new();
    let mut body = normalized.trim().to_string();

    if let Some(after_start) = normalized.strip_prefix("---\n") {
        if let Some(end_idx) = after_start.find("\n---") {
            let fm = &after_start[..end_idx];
            let rest = &after_start[end_idx + 4..];
            body = rest.trim_start_matches('\n').trim().to_string();
            let mut in_labels_list = false;
            for line in fm.lines() {
                let trimmed = line.trim();
                if in_labels_list {
                    if let Some(item) = trimmed.strip_prefix("- ") {
                        let lbl = unquote_yaml_scalar(item);
                        if !lbl.is_empty() {
                            labels.push(lbl);
                        }
                        continue;
                    } else {
                        in_labels_list = false;
                    }
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    let key = k.trim();
                    let val = v.trim();
                    match key {
                        "name" => {
                            let parsed = unquote_yaml_scalar(val);
                            if !parsed.is_empty() {
                                name = parsed;
                            }
                        }
                        "title" => {
                            default_title = unquote_yaml_scalar(val);
                        }
                        "labels" => {
                            if val.is_empty() {
                                in_labels_list = true;
                            } else {
                                let clean = val.trim_start_matches('[').trim_end_matches(']');
                                for part in clean.split(',') {
                                    let lbl = unquote_yaml_scalar(part);
                                    if !lbl.is_empty() {
                                        labels.push(lbl);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    GhIssueTemplate {
        file_name: file_name.to_string(),
        name,
        default_title,
        labels,
        body,
    }
}

pub fn discover_issue_templates(workspace: &Path) -> Vec<GhIssueTemplate> {
    let dir = workspace.join(".github").join("ISSUE_TEMPLATE");
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut templates = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !fname.ends_with(".md") && !fname.ends_with(".markdown") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&p) {
            templates.push(parse_issue_template_markdown(fname, &raw));
        }
    }
    templates.sort_by_key(|a| a.name.to_lowercase());
    templates
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhMilestoneSummary {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub open_issues: u64,
    pub closed_issues: u64,
    pub due_on: String,
    pub html_url: String,
}

pub fn parse_gh_milestones_json(raw: &str) -> Vec<GhMilestoneSummary> {
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|m| {
            let number = m.get("number")?.as_u64()?;
            let title = m.get("title")?.as_str()?.trim().to_string();
            if title.is_empty() {
                return None;
            }
            Some(GhMilestoneSummary {
                number,
                title,
                state: m
                    .get("state")
                    .and_then(|s| s.as_str())
                    .unwrap_or("open")
                    .to_string(),
                open_issues: m.get("open_issues").and_then(|n| n.as_u64()).unwrap_or(0),
                closed_issues: m.get("closed_issues").and_then(|n| n.as_u64()).unwrap_or(0),
                due_on: m
                    .get("due_on")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect(),
                html_url: m
                    .get("html_url")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

pub fn list_repo_milestones(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhMilestoneSummary>> {
    let raw = run_gh(
        workspace,
        &[
            "api",
            "repos/{owner}/{repo}/milestones?state=open&per_page=20",
        ],
        proxy,
    )?;
    Ok(parse_gh_milestones_json(&raw))
}

pub fn create_repo_milestone(
    workspace: &Path,
    title: &str,
    due_on: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_title = title.trim();
    anyhow::ensure!(!clean_title.is_empty(), "Milestone title cannot be empty");
    let title_field = format!("title={clean_title}");
    let clean_due = due_on.trim();
    let due_iso = if clean_due.len() == 10 && !clean_due.contains('T') {
        format!("due_on={clean_due}T23:59:59Z")
    } else if !clean_due.is_empty() {
        format!("due_on={clean_due}")
    } else {
        String::new()
    };
    let mut args = vec![
        "api",
        "-X",
        "POST",
        "repos/{owner}/{repo}/milestones",
        "-f",
        &title_field,
    ];
    if !due_iso.is_empty() {
        args.push("-f");
        args.push(&due_iso);
    }
    run_gh(workspace, &args, proxy)?;
    Ok(format!("Created milestone: {clean_title}"))
}

pub fn close_repo_milestone(
    workspace: &Path,
    number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let endpoint = format!("repos/{{owner}}/{{repo}}/milestones/{number}");
    run_gh(
        workspace,
        &["api", "-X", "PATCH", &endpoint, "-f", "state=closed"],
        proxy,
    )?;
    Ok(format!("Closed milestone #{number}"))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GhRepoLabel {
    pub name: String,
    pub color: String,
    pub description: String,
}

pub fn parse_repo_labels_json(raw: &str) -> Vec<GhRepoLabel> {
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|v| {
            let name = v.get("name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let color = v
                .get("color")
                .and_then(|c| c.as_str())
                .unwrap_or("0e8a16")
                .trim_start_matches('#')
                .to_string();
            let description = v
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            Some(GhRepoLabel {
                name,
                color,
                description,
            })
        })
        .collect()
}

pub fn list_repo_labels(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhRepoLabel>> {
    let raw = run_gh(
        workspace,
        &[
            "label",
            "list",
            "--json",
            "name,color,description",
            "--limit",
            "100",
        ],
        proxy,
    )?;
    Ok(parse_repo_labels_json(&raw))
}

pub fn create_repo_label(
    workspace: &Path,
    name: &str,
    color: &str,
    description: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_name = name.trim();
    anyhow::ensure!(
        !clean_name.is_empty() && !clean_name.starts_with('-'),
        "Invalid label name"
    );
    let hex_candidate = color.trim().trim_start_matches('#');
    let clean_color =
        if hex_candidate.len() == 6 && hex_candidate.bytes().all(|b| b.is_ascii_hexdigit()) {
            hex_candidate.to_ascii_lowercase()
        } else {
            "0e8a16".to_string()
        };
    let clean_desc = description.trim();
    run_gh(
        workspace,
        &[
            "label",
            "create",
            clean_name,
            "--color",
            &clean_color,
            "--description",
            clean_desc,
            "--force",
        ],
        proxy,
    )?;
    Ok(format!("Saved label `{clean_name}`"))
}

pub fn delete_repo_label(
    workspace: &Path,
    name: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_name = name.trim();
    anyhow::ensure!(
        !clean_name.is_empty() && !clean_name.starts_with('-'),
        "Invalid label name"
    );
    run_gh(workspace, &["label", "delete", clean_name, "--yes"], proxy)?;
    Ok(format!("Deleted label `{clean_name}`"))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GhDiscussionComment {
    pub author: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GhDiscussionSummary {
    pub id: String,
    pub number: u64,
    pub title: String,
    pub category: String,
    pub author: String,
    pub answer_chosen: bool,
    pub comment_count: u64,
    pub url: String,
    pub body: String,
    pub comments: Vec<GhDiscussionComment>,
}

pub fn parse_discussions_graphql_json(raw: &str) -> Vec<GhDiscussionSummary> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(nodes) = val
        .pointer("/data/repository/discussions/nodes")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    nodes
        .iter()
        .filter_map(|n| {
            let id = n.get("id")?.as_str()?.trim().to_string();
            let number = n.get("number")?.as_u64()?;
            let title = n.get("title")?.as_str()?.trim().to_string();
            let category = n
                .pointer("/category/name")
                .and_then(|v| v.as_str())
                .unwrap_or("General")
                .to_string();
            let author = n
                .pointer("/author/login")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let answer_chosen = n
                .get("answerChosenAt")
                .map(|v| !v.is_null())
                .unwrap_or(false);
            let comment_count = n
                .pointer("/comments/totalCount")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let url = n
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let body = n
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let comments = n
                .pointer("/comments/nodes")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .take(8)
                        .filter_map(|c| {
                            let cbody = c.get("body")?.as_str()?.trim().to_string();
                            if cbody.is_empty() {
                                return None;
                            }
                            Some(GhDiscussionComment {
                                author: c
                                    .pointer("/author/login")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("unknown")
                                    .to_string(),
                                body: cbody,
                                created_at: c
                                    .get("createdAt")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .chars()
                                    .take(10)
                                    .collect(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(GhDiscussionSummary {
                id,
                number,
                title,
                category,
                author,
                answer_chosen,
                comment_count,
                url,
                body,
                comments,
            })
        })
        .collect()
}

pub fn list_repo_discussions(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhDiscussionSummary>> {
    let nwo = run_gh(
        workspace,
        &[
            "repo",
            "view",
            "--json",
            "nameWithOwner",
            "-q",
            ".nameWithOwner",
        ],
        proxy,
    )?;
    let trimmed = nwo.trim();
    let (owner, name) = trimmed
        .split_once('/')
        .context("Repository nameWithOwner unavailable")?;
    let owner_arg = format!("owner={}", owner.trim());
    let name_arg = format!("name={}", name.trim());
    let query = "query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { discussions(first: 15, orderBy: {field: UPDATED_AT, direction: DESC}) { nodes { id number title url answerChosenAt body category { name } author { login } comments(first: 8) { totalCount nodes { body createdAt author { login } } } } } } }";
    let query_arg = format!("query={query}");
    let raw = run_gh(
        workspace,
        &[
            "api", "graphql", "-F", &owner_arg, "-F", &name_arg, "-f", &query_arg,
        ],
        proxy,
    )?;
    Ok(parse_discussions_graphql_json(&raw))
}

pub fn add_discussion_comment(
    workspace: &Path,
    discussion_id: &str,
    body: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_id = discussion_id.trim();
    let clean_body = body.trim();
    anyhow::ensure!(!clean_id.is_empty(), "Missing discussion node id");
    anyhow::ensure!(!clean_body.is_empty(), "Reply body is empty");
    let id_arg = format!("discussionId={clean_id}");
    let body_arg = format!("body={clean_body}");
    let mutation = "mutation($discussionId: ID!, $body: String!) { addDiscussionComment(input: {discussionId: $discussionId, body: $body}) { comment { id } } }";
    let query_arg = format!("query={mutation}");
    run_gh(
        workspace,
        &[
            "api", "graphql", "-f", &id_arg, "-f", &body_arg, "-f", &query_arg,
        ],
        proxy,
    )?;
    Ok("Posted discussion reply".into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhTimelineEvent {
    pub event: String,
    pub actor: String,
    pub created_at: String,
    pub detail: String,
}

pub fn parse_issue_timeline_json(raw: &str) -> Result<Vec<GhTimelineEvent>> {
    let arr: Vec<serde_json::Value> = serde_json::from_str(raw).context("Invalid timeline JSON")?;
    let mut out = Vec::new();
    for item in arr {
        let Some(event) = item.get("event").and_then(|v| v.as_str()) else {
            continue;
        };
        let actor = item
            .get("actor")
            .and_then(|a| a.get("login"))
            .and_then(|l| l.as_str())
            .or_else(|| {
                item.get("user")
                    .and_then(|u| u.get("login"))
                    .and_then(|l| l.as_str())
            })
            .unwrap_or("system")
            .to_string();
        let created_at = item
            .get("created_at")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let detail = match event {
            "cross-referenced" => {
                let src_num = item
                    .get("source")
                    .and_then(|s| s.get("issue"))
                    .and_then(|i| i.get("number"))
                    .and_then(|n| n.as_u64());
                let src_title = item
                    .get("source")
                    .and_then(|s| s.get("issue"))
                    .and_then(|i| i.get("title"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("");
                if let Some(n) = src_num {
                    format!("#{n} {src_title}").trim().to_string()
                } else {
                    "cross-reference".to_string()
                }
            }
            "referenced" => item
                .get("commit_id")
                .and_then(|v| v.as_str())
                .map(|c| format!("commit {}", c.chars().take(7).collect::<String>()))
                .unwrap_or_else(|| "commit ref".to_string()),
            "labeled" | "unlabeled" => item
                .get("label")
                .and_then(|l| l.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string(),
            "assigned" | "unassigned" => item
                .get("assignee")
                .and_then(|a| a.get("login"))
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string(),
            "review_requested" | "review_request_removed" => item
                .get("requested_reviewer")
                .and_then(|r| r.get("login"))
                .and_then(|n| n.as_str())
                .unwrap_or("reviewer")
                .to_string(),
            "renamed" => item
                .get("rename")
                .and_then(|r| r.get("to"))
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string(),
            "commented" => "comment".to_string(),
            _ => String::new(),
        };
        out.push(GhTimelineEvent {
            event: event.to_string(),
            actor,
            created_at,
            detail,
        });
    }
    if out.len() > 40 {
        out = out.split_off(out.len() - 40);
    }
    Ok(out)
}

pub fn fetch_issue_timeline(
    workspace: &Path,
    number: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhTimelineEvent>> {
    let (owner, repo) = super::fetch_owner_repo(workspace, proxy)?;
    let ep = format!("repos/{owner}/{repo}/issues/{number}/timeline?per_page=50");
    let raw = run_gh(workspace, &["api", &ep], proxy)?;
    parse_issue_timeline_json(&raw)
}
