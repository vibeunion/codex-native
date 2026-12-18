//! Code Review Workbench host abstraction (GitHub `gh` + GitLab `glab`), Inbox categories,
//! and per-file + head-revision viewed state tracking (`viewed_pr_revision_key`).

use super::prs::{GhPrReviewComment, GhPrSummary};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeReviewHost {
    #[default]
    GitHub,
    GitLab,
}

impl CodeReviewHost {
    pub const fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub PR",
            Self::GitLab => "GitLab MR",
        }
    }

    pub const fn item_prefix(self) -> &'static str {
        match self {
            Self::GitHub => "#",
            Self::GitLab => "!",
        }
    }

    pub const fn cli_name(self) -> &'static str {
        match self {
            Self::GitHub => "gh",
            Self::GitLab => "glab",
        }
    }

    /// GitLab MR line comments posted through `glab mr note` are regular notes with
    /// a path/line reference; GitHub supports native inline review comments.
    pub const fn supports_native_inline_comments(self) -> bool {
        matches!(self, Self::GitHub)
    }

    /// Failing-check log retrieval is currently implemented for GitHub Actions only.
    pub const fn supports_ci_logs(self) -> bool {
        matches!(self, Self::GitHub)
    }

    /// Label editing and basic MR/PR note posting are available on both hosts.
    pub const fn supports_labels(self) -> bool {
        matches!(self, Self::GitHub | Self::GitLab)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrInboxSection {
    #[default]
    Assigned,
    TeamReview,
    Authored,
    Pinned,
    Stack,
    Recents,
}

impl PrInboxSection {
    pub const ALL: [Self; 6] = [
        Self::Assigned,
        Self::TeamReview,
        Self::Authored,
        Self::Pinned,
        Self::Stack,
        Self::Recents,
    ];

    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Assigned => ("指派给我", "Assigned"),
            Self::TeamReview => ("待我评审", "Team / Review"),
            Self::Authored => ("我发起的", "Authored"),
            Self::Pinned => ("已置顶", "Pinned"),
            Self::Stack => ("依赖栈", "Stack"),
            Self::Recents => ("最近访问", "Recents"),
        }
    }
}

/// Detects a GitHub or GitLab remote for the workspace, returning `None` when the
/// workspace has no recognizable remote configured.
pub fn detect_code_review_host_opt(workspace: &Path) -> Option<CodeReviewHost> {
    let git_cfg = workspace.join(".git").join("config");
    let raw = if git_cfg.is_file() {
        std::fs::read_to_string(&git_cfg).unwrap_or_default()
    } else {
        let mut cmd = Command::new("git");
        cmd.args(["remote", "-v"]).current_dir(workspace);
        crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "git remote -v",
            std::time::Duration::from_secs(3),
            16 * 1024,
        )
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
    };
    let lower = raw.to_ascii_lowercase();
    if (lower.contains("gitlab.") || lower.contains("gitlab.com")) && !lower.contains("github.com")
    {
        Some(CodeReviewHost::GitLab)
    } else if lower.contains("github.com") || lower.contains("github.") {
        Some(CodeReviewHost::GitHub)
    } else {
        None
    }
}

/// Detects whether a Git repository remote points to GitLab or defaults to GitHub.
pub fn detect_code_review_host(workspace: &Path) -> CodeReviewHost {
    detect_code_review_host_opt(workspace).unwrap_or(CodeReviewHost::GitHub)
}

/// Computes a deterministic revision-scoped viewed key so pushing new commits to `head_ref`
/// or updating a diff automatically resets outdated viewed checkmarks when revision changes.
pub fn viewed_pr_revision_key(
    host: CodeReviewHost,
    workspace_key: &str,
    number: u64,
    revision_token: &str,
    file_path: &str,
) -> String {
    let h = match host {
        CodeReviewHost::GitHub => "gh",
        CodeReviewHost::GitLab => "gl",
    };
    format!(
        "{h}:{}:{number}:{}:{}",
        workspace_key.trim(),
        revision_token.trim(),
        file_path.trim()
    )
}

fn run_glab(workspace: &Path, args: &[&str], proxy: &cnx_providers::ProxyConfig) -> Result<String> {
    let mut cmd = Command::new("glab");
    cmd.args(args).current_dir(workspace);
    proxy.apply_to_command(&mut cmd);
    let out = crate::file_browser::run_std_command_bounded(
        &mut cmd,
        "glab",
        std::time::Duration::from_secs(30),
        4 * 1024 * 1024,
    )
    .context("Failed to launch `glab` CLI (ensure GitLab CLI is installed and authenticated)")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "glab {} failed: {}",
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

pub fn parse_glab_mr_list_json(raw: &str) -> Result<Vec<GhPrSummary>> {
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(raw).context("Invalid glab mr list JSON")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let number = item
            .get("iid")
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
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
            .and_then(|a| a.get("username").or_else(|| a.get("name")))
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let head_ref = item
            .get("source_branch")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let base_ref = item
            .get("target_branch")
            .and_then(|v| v.as_str())
            .unwrap_or("main")
            .to_string();
        let state = item
            .get("state")
            .and_then(|v| v.as_str())
            .unwrap_or("opened")
            .to_ascii_uppercase();
        let is_draft = item
            .get("draft")
            .or_else(|| item.get("work_in_progress"))
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| title.starts_with("Draft:"));
        let url = item
            .get("web_url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let pipeline_status = item
            .get("head_pipeline")
            .or_else(|| item.get("pipeline"))
            .and_then(|p| p.get("status"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let checks_summary = match pipeline_status {
            "failed" | "canceled" => "pipeline failed".to_string(),
            "running" | "pending" => "pipeline running".to_string(),
            "success" => "pipeline passed".to_string(),
            _ => "no checks".to_string(),
        };
        let approved = item
            .get("approved")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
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
            review_decision: if approved {
                "APPROVED".into()
            } else {
                String::new()
            },
            checks_summary,
            labels,
        });
    }
    Ok(out)
}

pub fn list_gitlab_open_mrs(
    workspace: &Path,
    section: Option<PrInboxSection>,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhPrSummary>> {
    let mut args = vec!["mr", "list", "--output", "json", "--per-page", "25"];
    match section {
        Some(PrInboxSection::Assigned) => args.push("--assignee=@me"),
        Some(PrInboxSection::TeamReview) => args.push("--reviewer=@me"),
        Some(PrInboxSection::Authored) => args.push("--author=@me"),
        _ => {}
    }
    let raw = run_glab(workspace, &args, proxy)?;
    parse_glab_mr_list_json(&raw)
}

pub fn list_github_prs_for_inbox(
    workspace: &Path,
    section: PrInboxSection,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhPrSummary>> {
    let fields = "number,title,author,headRefName,baseRefName,state,isDraft,url,reviewDecision,statusCheckRollup,labels";
    let mut args = vec![
        "pr", "list", "--state", "open", "--limit", "25", "--json", fields,
    ];
    match section {
        PrInboxSection::Assigned => {
            args.extend(["--assignee", "@me"]);
        }
        PrInboxSection::TeamReview => {
            args.extend(["--search", "review-requested:@me"]);
        }
        PrInboxSection::Authored => {
            args.extend(["--author", "@me"]);
        }
        PrInboxSection::Pinned | PrInboxSection::Stack | PrInboxSection::Recents => {}
    }
    let raw = super::run_gh(workspace, &args, proxy)?;
    super::prs::parse_gh_pr_list_json(&raw)
}

pub fn fetch_gitlab_mr_diff(
    workspace: &Path,
    mr_iid: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let iid = mr_iid.to_string();
    run_glab(workspace, &["mr", "diff", &iid, "--color=never"], proxy)
}

pub fn parse_glab_mr_notes_json(raw: &str) -> Result<Vec<GhPrReviewComment>> {
    let val: serde_json::Value = serde_json::from_str(raw).context("Invalid glab mr notes JSON")?;
    let notes = val
        .get("Notes")
        .or_else(|| val.get("notes"))
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
        .context("glab mr notes JSON did not contain a notes array")?;
    let mut out = Vec::with_capacity(notes.len());
    for n in notes {
        if n.get("system").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let Some(body) = n
            .get("body")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        let id = n.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        let author = n
            .get("author")
            .and_then(|a| a.get("username").or_else(|| a.get("name")))
            .and_then(|v| v.as_str())
            .unwrap_or("reviewer")
            .to_string();
        let pos = n.get("position");
        let mut path = pos
            .and_then(|p| p.get("new_path").or_else(|| p.get("old_path")))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let start_line = pos
            .and_then(|p| p.get("line_range"))
            .and_then(|lr| lr.get("start").or_else(|| lr.get("start_line")))
            .and_then(|start| {
                start
                    .get("new_line")
                    .or_else(|| start.get("old_line"))
                    .and_then(|v| v.as_u64())
                    .or_else(|| start.as_u64())
            })
            .map(|l| l as usize)
            .filter(|l| *l > 0);
        let mut line = pos
            .and_then(|p| p.get("new_line").or_else(|| p.get("old_line")))
            .and_then(|v| v.as_u64())
            .map(|l| l as usize)
            .or(start_line);
        // Our GitLab workbench posts regular notes prefixed with **`path:line`**.
        // Recover that anchor so follow-up refreshes keep the discussion attached.
        if path.is_empty() {
            if let Some(rest) = body.strip_prefix("**`") {
                if let Some((loc, _)) = rest.split_once("`**") {
                    if let Some((marker_path, marker_line)) = loc.rsplit_once(':') {
                        if let Ok(parsed_line) = marker_line.parse::<usize>() {
                            if parsed_line > 0 && !marker_path.trim().is_empty() {
                                path = marker_path.trim().to_string();
                                line = Some(parsed_line);
                            }
                        }
                    }
                }
            }
        }
        let resolved = n.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false);
        out.push(GhPrReviewComment {
            id,
            author,
            path,
            line,
            body,
            node_id: None,
            thread_id: None,
            resolved,
            start_line,
        });
    }
    Ok(out)
}

pub fn fetch_gitlab_mr_notes(
    workspace: &Path,
    mr_iid: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhPrReviewComment>> {
    let iid = mr_iid.to_string();
    let raw = run_glab(
        workspace,
        &["mr", "view", &iid, "--comments", "--output", "json"],
        proxy,
    )?;
    parse_glab_mr_notes_json(&raw)
}

/// Parses the current head SHA from `glab mr view --output json`.
pub fn parse_glab_mr_head_sha_json(raw: &str) -> Result<String> {
    let val: serde_json::Value = serde_json::from_str(raw).context("Invalid glab mr view JSON")?;
    let sha = val
        .get("sha")
        .or_else(|| val.get("diff_refs").and_then(|d| d.get("head_sha")))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .context("glab mr view JSON did not contain a head SHA")?;
    Ok(sha.to_string())
}

/// Returns the MR head SHA so review artifacts can be bound to a revision.
pub fn fetch_gitlab_mr_head_sha(
    workspace: &Path,
    mr_iid: u64,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let iid = mr_iid.to_string();
    let raw = run_glab(workspace, &["mr", "view", &iid, "--output", "json"], proxy)?;
    parse_glab_mr_head_sha_json(&raw)
}

pub fn submit_gitlab_mr_note(
    workspace: &Path,
    mr_iid: u64,
    body: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let trimmed = body.trim();
    anyhow::ensure!(!trimmed.is_empty(), "MR comment body cannot be empty");
    let iid = mr_iid.to_string();
    run_glab(workspace, &["mr", "note", &iid, "-m", trimmed], proxy)
}

/// Posts a regular MR note with an explicit path/line reference.
///
/// `glab mr note` does not create a native GitLab inline discussion, so the UI
/// must label this as a general comment rather than an inline comment.
pub fn submit_gitlab_mr_line_note(
    workspace: &Path,
    mr_iid: u64,
    path: &str,
    line: usize,
    body: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    anyhow::ensure!(line > 0, "Comment line must be >= 1");
    let path = path.trim();
    anyhow::ensure!(!path.is_empty(), "Comment path cannot be empty");
    let note = format!("**`{path}:{line}`**\n\n{}", body.trim());
    submit_gitlab_mr_note(workspace, mr_iid, &note, proxy)
}

pub fn toggle_gitlab_mr_label(
    workspace: &Path,
    mr_iid: u64,
    label: &str,
    add: bool,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean = label.trim();
    anyhow::ensure!(!clean.is_empty(), "MR label cannot be empty");
    let iid = mr_iid.to_string();
    let flag = if add { "--label" } else { "--unlabel" };
    run_glab(workspace, &["mr", "update", &iid, flag, clean], proxy)
}

pub fn split_unified_diff_by_file(raw_diff: &str) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = Vec::new();
    let mut current_path: Option<String> = None;
    let mut current_buf = String::new();
    for line in raw_diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(prev) = current_path.take() {
                files.push((prev, std::mem::take(&mut current_buf)));
            }
            let path = rest
                .split_whitespace()
                .last()
                .unwrap_or(rest)
                .trim_start_matches("b/")
                .trim_start_matches("a/")
                .to_string();
            current_path = Some(path);
            current_buf.push_str(line);
            current_buf.push('\n');
        } else if current_path.is_some() {
            current_buf.push_str(line);
            current_buf.push('\n');
        }
    }
    if let Some(prev) = current_path {
        files.push((prev, current_buf));
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_glab_mr_list_and_notes_and_tracks_revision_viewed_keys() {
        let mrs_json = r#"[{
            "iid": 108,
            "title": "feat: pure GPUI code review workbench",
            "author": {"username": "zhd"},
            "source_branch": "feat/code-review",
            "target_branch": "main",
            "state": "opened",
            "draft": false,
            "web_url": "",
            "approved": true,
            "head_pipeline": {"status": "failed"}
        }]"#;
        let mrs = parse_glab_mr_list_json(mrs_json).unwrap();
        assert_eq!(mrs.len(), 1);
        assert_eq!(mrs[0].number, 108);
        assert_eq!(mrs[0].author, "zhd");
        assert_eq!(mrs[0].review_decision, "APPROVED");
        assert_eq!(mrs[0].checks_summary, "pipeline failed");

        let notes_json = r#"{"Notes":[
            {"id":1,"system":true,"body":"assigned to @zhd"},
            {"id":2,"system":false,"author":{"username":"reviewer"},"body":"Consider:\n```suggestion\nlet ok = true;\n```","position":{"new_path":"src/lib.rs","new_line":19},"resolved":false},
            {"id":3,"system":false,"author":{"username":"zhd"},"body":"**`src/lib.rs:24`**\n\nPlease keep this anchored"}
        ]}"#;
        let notes = parse_glab_mr_notes_json(notes_json).unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[1].path, "src/lib.rs");
        assert_eq!(notes[1].line, Some(24));
        assert_eq!(notes[0].path, "src/lib.rs");
        assert_eq!(notes[0].line, Some(19));

        let k1 = viewed_pr_revision_key(
            CodeReviewHost::GitLab,
            "/repo/app",
            108,
            "sha-aaa",
            "src/lib.rs",
        );
        let k2 = viewed_pr_revision_key(
            CodeReviewHost::GitLab,
            "/repo/app",
            108,
            "sha-bbb",
            "src/lib.rs",
        );
        assert_ne!(k1, k2);
    }
    #[test]
    fn rejects_malformed_notes_and_extracts_mr_head_sha() {
        assert!(parse_glab_mr_notes_json("not-json").is_err());
        assert!(parse_glab_mr_notes_json("{}").is_err());
        assert_eq!(
            parse_glab_mr_head_sha_json(r#"{"sha":"abc123","diff_refs":{"head_sha":"def456"}}"#)
                .unwrap(),
            "abc123"
        );
        assert_eq!(
            parse_glab_mr_head_sha_json(r#"{"diff_refs":{"head_sha":"def456"}}"#).unwrap(),
            "def456"
        );
        assert!(parse_glab_mr_head_sha_json("{}").is_err());
    }

    #[test]
    fn capability_flags_distinguish_github_and_gitlab() {
        assert!(CodeReviewHost::GitHub.supports_native_inline_comments());
        assert!(!CodeReviewHost::GitLab.supports_native_inline_comments());
        assert!(CodeReviewHost::GitHub.supports_ci_logs());
        assert!(!CodeReviewHost::GitLab.supports_ci_logs());
    }
}
