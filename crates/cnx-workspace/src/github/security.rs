use super::prs::{parse_gh_pr_list_json, GhPrSummary};
use super::run_gh;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhReleaseSummary {
    pub tag_name: String,
    pub name: String,
    pub is_draft: bool,
    pub is_prerelease: bool,
    pub published_at: String,
    pub url: String,
}

fn sanitize_gist_filename(filename: &str) -> String {
    let trimmed = filename.trim();
    if let Some(base) = Path::new(trimmed).file_name().and_then(|s| s.to_str()) {
        let clean: String = base
            .chars()
            .filter(|c| *c != '/' && *c != '\\' && *c != '\0' && !c.is_control())
            .collect();
        if !clean.is_empty() && clean != "." && clean != ".." {
            return clean;
        }
    }
    "snippet.txt".to_string()
}

pub fn create_github_gist(
    workspace: &Path,
    filename: &str,
    content: &str,
    public: bool,
    description: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    use std::io::Write as _;
    let safe_name = sanitize_gist_filename(filename);
    let tmp_dir = tempfile::Builder::new().prefix("codex-gist-").tempdir()?;
    let tmp = tmp_dir.path().join(&safe_name);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
    drop(file);

    let mut args = vec!["gist", "create", "--desc", description];
    if public {
        args.push("--public");
    }
    let tmp_str = tmp
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Invalid temp gist path"))?;
    args.push(tmp_str);
    let res = run_gh(workspace, &args, proxy);
    drop(tmp_dir);
    res.map(|s| s.trim().to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhSecurityAlert {
    pub number: u64,
    pub source: String,
    pub severity: String,
    pub title: String,
    pub package_or_rule: String,
    pub path: Option<String>,
    pub html_url: String,
}

pub fn parse_dependabot_alerts_json(raw: &str) -> Vec<GhSecurityAlert> {
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| {
            let number = v.get("number").and_then(|x| x.as_u64())?;
            let severity = v
                .pointer("/security_advisory/severity")
                .and_then(|x| x.as_str())
                .unwrap_or("medium")
                .to_lowercase();
            let title = v
                .pointer("/security_advisory/summary")
                .and_then(|x| x.as_str())
                .unwrap_or("Dependabot Alert")
                .trim()
                .to_string();
            let pkg = v
                .pointer("/dependency/package/name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let manifest = v
                .pointer("/dependency/manifest_path")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            let html_url = v
                .get("html_url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            Some(GhSecurityAlert {
                number,
                source: "Dependabot".to_string(),
                severity,
                title,
                package_or_rule: pkg,
                path: manifest,
                html_url,
            })
        })
        .collect()
}

pub fn parse_code_scanning_alerts_json(raw: &str) -> Vec<GhSecurityAlert> {
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| {
            let number = v.get("number").and_then(|x| x.as_u64())?;
            let severity = v
                .pointer("/rule/security_severity_level")
                .or_else(|| v.pointer("/rule/severity"))
                .and_then(|x| x.as_str())
                .unwrap_or("warning")
                .to_lowercase();
            let title = v
                .pointer("/rule/description")
                .or_else(|| v.pointer("/most_recent_instance/message/text"))
                .and_then(|x| x.as_str())
                .unwrap_or("Code Scanning Alert")
                .trim()
                .to_string();
            let rule_id = v
                .pointer("/rule/id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let path = v
                .pointer("/most_recent_instance/location/path")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            let html_url = v
                .get("html_url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            Some(GhSecurityAlert {
                number,
                source: "CodeQL".to_string(),
                severity,
                title,
                package_or_rule: rule_id,
                path,
                html_url,
            })
        })
        .collect()
}

pub fn list_security_alerts(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhSecurityAlert>> {
    let mut alerts = Vec::new();
    let dep = run_gh(
        workspace,
        &[
            "api",
            "repos/{owner}/{repo}/dependabot/alerts?state=open&per_page=15",
        ],
        proxy,
    );
    let cs = run_gh(
        workspace,
        &[
            "api",
            "repos/{owner}/{repo}/code-scanning/alerts?state=open&per_page=15",
        ],
        proxy,
    );
    let ss = run_gh(
        workspace,
        &[
            "api",
            "repos/{owner}/{repo}/secret-scanning/alerts?state=open&per_page=15",
        ],
        proxy,
    );
    let mut non_perm_err: Option<anyhow::Error> = None;
    match dep {
        Ok(raw) => alerts.extend(parse_dependabot_alerts_json(&raw)),
        Err(e) => {
            let msg = e.to_string();
            if !msg.contains("403") && !msg.contains("404") && !msg.contains("disabled") {
                non_perm_err = Some(e);
            }
        }
    }
    match cs {
        Ok(raw) => alerts.extend(parse_code_scanning_alerts_json(&raw)),
        Err(e) => {
            let msg = e.to_string();
            if !msg.contains("403")
                && !msg.contains("404")
                && !msg.contains("no analysis")
                && non_perm_err.is_none()
            {
                non_perm_err = Some(e);
            }
        }
    }
    if let Ok(raw) = ss {
        alerts.extend(parse_secret_scanning_alerts_json(&raw));
    }
    if alerts.is_empty() {
        if let Some(err) = non_perm_err {
            return Err(err);
        }
    }
    Ok(alerts)
}

pub fn parse_secret_scanning_alerts_json(raw: &str) -> Vec<GhSecurityAlert> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| {
            let number = v.get("number")?.as_u64()?;
            let secret_type = v
                .get("secret_type")
                .and_then(|s| s.as_str())
                .unwrap_or("secret")
                .to_string();
            let title = v
                .get("secret_type_display_name")
                .and_then(|s| s.as_str())
                .unwrap_or(&secret_type)
                .to_string();
            let html_url = v
                .get("html_url")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            Some(GhSecurityAlert {
                source: "secret-scanning".to_string(),
                number,
                severity: "critical".to_string(),
                title,
                package_or_rule: secret_type,
                path: None,
                html_url,
            })
        })
        .collect()
}

pub fn format_security_alert_fix_prompt(alert: &GhSecurityAlert) -> String {
    let loc = alert.path.as_deref().unwrap_or("(repository)");
    format!(
        "Investigate and fix GitHub {} security alert #{} [{}]:\n\
         - Title: {}\n\
         - Package / Rule: {}\n\
         - Location: {}\n\n\
         Please apply a minimal, safe fix, run relevant build/test checks, and explain how the vulnerability or rule violation is resolved.",
        alert.source, alert.number, alert.severity, alert.title, alert.package_or_rule, loc
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhNotificationItem {
    pub id: String,
    pub reason: String,
    pub subject_type: String,
    pub title: String,
    pub repo: String,
    pub number: Option<u64>,
    pub updated_at: String,
    pub unread: bool,
}

pub fn list_review_requested_prs(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhPrSummary>> {
    let raw = run_gh(
        workspace,
        &[
            "pr",
            "list",
            "--search",
            "review-requested:@me",
            "--state",
            "open",
            "--limit",
            "15",
            "--json",
            "number,title,author,headRefName,baseRefName,state,isDraft,url,reviewDecision,statusCheckRollup",
        ],
        proxy,
    )?;
    parse_gh_pr_list_json(&raw)
}

pub fn parse_gh_notifications_json(raw: &str) -> Vec<GhNotificationItem> {
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| {
            let id = v.get("id").and_then(|x| x.as_str())?.to_string();
            let reason = v
                .get("reason")
                .and_then(|x| x.as_str())
                .unwrap_or("subscribed")
                .to_string();
            let subject_type = v
                .pointer("/subject/type")
                .and_then(|x| x.as_str())
                .unwrap_or("Notification")
                .to_string();
            let title = v
                .pointer("/subject/title")
                .and_then(|x| x.as_str())
                .unwrap_or("(untitled)")
                .to_string();
            let repo = v
                .pointer("/repository/full_name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let number = v
                .pointer("/subject/url")
                .and_then(|x| x.as_str())
                .and_then(|u| u.rsplit('/').next())
                .and_then(|seg| seg.parse::<u64>().ok());
            let updated_at = v
                .get("updated_at")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let unread = v.get("unread").and_then(|x| x.as_bool()).unwrap_or(false);
            Some(GhNotificationItem {
                id,
                reason,
                subject_type,
                title,
                repo,
                number,
                updated_at,
                unread,
            })
        })
        .collect()
}

pub fn list_github_notifications(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhNotificationItem>> {
    let raw = run_gh(workspace, &["api", "/notifications?per_page=20"], proxy)?;
    Ok(parse_gh_notifications_json(&raw))
}

pub fn parse_gh_releases_json(raw: &str) -> Result<Vec<GhReleaseSummary>> {
    let arr: Vec<serde_json::Value> =
        serde_json::from_str(raw).context("Invalid gh release list JSON")?;
    let mut out = Vec::new();
    for item in arr {
        let tag_name = item
            .get("tagName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if tag_name.is_empty() {
            continue;
        }
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(&tag_name)
            .to_string();
        let is_draft = item
            .get("isDraft")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let is_prerelease = item
            .get("isPrerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let published_at = item
            .get("publishedAt")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.push(GhReleaseSummary {
            tag_name,
            name,
            is_draft,
            is_prerelease,
            published_at,
            url,
        });
    }
    Ok(out)
}

pub fn list_github_releases(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhReleaseSummary>> {
    let raw = run_gh(
        workspace,
        &[
            "release",
            "list",
            "--limit",
            "12",
            "--json",
            "tagName,name,isDraft,isPrerelease,publishedAt,url",
        ],
        proxy,
    )?;
    parse_gh_releases_json(&raw)
}

pub fn create_github_release(
    workspace: &Path,
    tag: &str,
    title: &str,
    notes: &str,
    draft: bool,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_tag = tag.trim();
    anyhow::ensure!(
        !clean_tag.is_empty() && !clean_tag.chars().any(char::is_whitespace),
        "Invalid release tag: {tag}"
    );
    let clean_title = if title.trim().is_empty() {
        clean_tag
    } else {
        title.trim()
    };
    let mut args = vec![
        "release",
        "create",
        clean_tag,
        "--title",
        clean_title,
        "--notes",
        notes,
    ];
    if draft {
        args.push("--draft");
    }
    run_gh(workspace, &args, proxy)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhGistSummary {
    pub id: String,
    pub description: String,
    pub files_summary: String,
    pub visibility: String,
    pub updated_at: String,
}

pub fn parse_gh_gist_list_output(raw: &str) -> Vec<GhGistSummary> {
    raw.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
            if cols.len() >= 4 {
                let id = cols[0].to_string();
                if id.is_empty() {
                    return None;
                }
                Some(GhGistSummary {
                    id,
                    description: if cols[1].is_empty() {
                        "(no description)".to_string()
                    } else {
                        cols[1].to_string()
                    },
                    files_summary: cols[2].to_string(),
                    visibility: cols[3].to_string(),
                    updated_at: cols.get(4).copied().unwrap_or("").to_string(),
                })
            } else {
                None
            }
        })
        .collect()
}

fn validate_gist_id(gist_id: &str) -> Result<&str> {
    let clean = gist_id.trim();
    anyhow::ensure!(
        !clean.is_empty() && clean.chars().all(|c| c.is_ascii_alphanumeric()),
        "Invalid Gist ID: {gist_id}"
    );
    Ok(clean)
}

pub fn list_my_gists(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhGistSummary>> {
    let raw = run_gh(workspace, &["gist", "list", "--limit", "20"], proxy)?;
    Ok(parse_gh_gist_list_output(&raw))
}

pub fn view_github_gist(
    workspace: &Path,
    gist_id: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean = validate_gist_id(gist_id)?;
    run_gh(workspace, &["gist", "view", clean, "--raw"], proxy)
}

pub fn delete_github_gist(
    workspace: &Path,
    gist_id: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean = validate_gist_id(gist_id)?;
    run_gh(workspace, &["gist", "delete", clean], proxy)?;
    Ok(format!("Deleted Gist {clean}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhBranchProtectionSummary {
    pub branch: String,
    pub required_approvals: u64,
    pub required_checks: Vec<String>,
    pub enforce_admins: bool,
    pub allow_force_pushes: bool,
}

pub fn parse_branch_protection_json(branch: &str, raw: &str) -> Option<GhBranchProtectionSummary> {
    let val = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let required_approvals = val
        .get("required_pull_request_reviews")
        .and_then(|r| r.get("required_approving_review_count"))
        .and_then(|n| n.as_u64())
        .unwrap_or(0);
    let required_checks = val
        .get("required_status_checks")
        .and_then(|sc| sc.get("contexts"))
        .and_then(|arr| arr.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let enforce_admins = val
        .get("enforce_admins")
        .and_then(|e| e.get("enabled"))
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let allow_force_pushes = val
        .get("allow_force_pushes")
        .and_then(|e| e.get("enabled"))
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    Some(GhBranchProtectionSummary {
        branch: branch.to_string(),
        required_approvals,
        required_checks,
        enforce_admins,
        allow_force_pushes,
    })
}

pub fn fetch_branch_protection(
    workspace: &Path,
    branch: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Option<GhBranchProtectionSummary>> {
    let clean = branch.trim();
    anyhow::ensure!(
        !clean.is_empty() && !clean.chars().any(char::is_whitespace),
        "Invalid branch name"
    );
    let encoded = clean.replace('/', "%2F");
    let endpoint = format!("repos/{{owner}}/{{repo}}/branches/{encoded}/protection");
    match run_gh(workspace, &["api", &endpoint], proxy) {
        Ok(raw) => Ok(parse_branch_protection_json(clean, &raw)),
        Err(err) => {
            let msg = err.to_string();
            if msg.contains("404") || msg.contains("Branch not protected") {
                Ok(None)
            } else {
                Err(err)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeOwnersRule {
    pub pattern: String,
    pub owners: Vec<String>,
}

pub fn parse_codeowners(content: &str) -> Vec<CodeOwnersRule> {
    let mut rules = Vec::new();
    for raw in content.lines() {
        let no_comment = raw.split('#').next().unwrap_or(raw).trim();
        if no_comment.is_empty() {
            continue;
        }
        let mut parts = no_comment.split_whitespace();
        let Some(pat) = parts.next() else {
            continue;
        };
        let owners: Vec<String> = parts.map(str::to_string).collect();
        if !owners.is_empty() {
            rules.push(CodeOwnersRule {
                pattern: pat.to_string(),
                owners,
            });
        }
    }
    rules
}

pub fn discover_and_parse_codeowners(workspace: &Path) -> Option<(String, Vec<CodeOwnersRule>)> {
    for rel in [".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"] {
        let p = workspace.join(rel);
        if let Ok(text) = std::fs::read_to_string(&p) {
            return Some((rel.to_string(), parse_codeowners(&text)));
        }
    }
    None
}

fn codeowners_pattern_matches(pattern: &str, rel_file: &str) -> bool {
    let f = rel_file.trim_start_matches("./").trim_start_matches('/');
    let p = pattern.trim();
    if p == "*" || p == "**" {
        return true;
    }
    if let Some(ext) = p.strip_prefix("*.") {
        return f.ends_with(&format!(".{ext}"));
    }
    let clean = p.trim_start_matches('/');
    if clean.ends_with("/**") {
        let dir = clean.trim_end_matches("/**");
        return f == dir || f.starts_with(&format!("{dir}/"));
    }
    if clean.ends_with('/') {
        if p.starts_with('/') {
            return f.starts_with(clean);
        }
        return f.starts_with(clean) || f.contains(&format!("/{clean}"));
    }
    if clean.contains('*') {
        let segs: Vec<&str> = clean.split('*').filter(|s| !s.is_empty()).collect();
        let mut rest = f;
        for seg in segs {
            if let Some(pos) = rest.find(seg) {
                rest = &rest[pos + seg.len()..];
            } else {
                return false;
            }
        }
        return true;
    }
    if p.starts_with('/') || clean.contains('/') {
        f == clean || f.starts_with(&format!("{clean}/"))
    } else {
        let base = f.rsplit('/').next().unwrap_or(f);
        base == clean || f == clean
    }
}

pub fn match_codeowners_for_files(rules: &[CodeOwnersRule], rel_files: &[String]) -> Vec<String> {
    let mut owners = Vec::new();
    for file in rel_files {
        let mut matched_rule: Option<&CodeOwnersRule> = None;
        for rule in rules {
            if codeowners_pattern_matches(&rule.pattern, file) {
                matched_rule = Some(rule);
            }
        }
        if let Some(r) = matched_rule {
            for o in &r.owners {
                if !owners.iter().any(|existing| existing == o) {
                    owners.push(o.clone());
                }
            }
        }
    }
    owners.sort();
    owners
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GhSearchKind {
    #[default]
    Code,
    Issues,
    Prs,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GhSearchHit {
    pub title: String,
    pub repo: String,
    pub url: String,
    pub subtitle: String,
}

pub fn parse_gh_search_json(kind: GhSearchKind, raw: &str) -> Vec<GhSearchHit> {
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|v| {
            let repo = v
                .pointer("/repository/nameWithOwner")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let url = v
                .get("url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            match kind {
                GhSearchKind::Code => {
                    let path = v.get("path")?.as_str()?.to_string();
                    let sha_short: String = v
                        .get("sha")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .chars()
                        .take(7)
                        .collect();
                    Some(GhSearchHit {
                        title: path,
                        repo,
                        url,
                        subtitle: sha_short,
                    })
                }
                GhSearchKind::Issues | GhSearchKind::Prs => {
                    let num = v.get("number")?.as_u64()?;
                    let title = v.get("title")?.as_str()?.to_string();
                    let state = v
                        .get("state")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    Some(GhSearchHit {
                        title: format!("#{num} {title}"),
                        repo,
                        url,
                        subtitle: state,
                    })
                }
            }
        })
        .collect()
}

pub fn run_gh_search(
    workspace: &Path,
    kind: GhSearchKind,
    query: &str,
    current_repo_only: bool,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhSearchHit>> {
    let q = query.trim();
    anyhow::ensure!(!q.is_empty() && !q.starts_with('-'), "Invalid search query");
    let subcmd = match kind {
        GhSearchKind::Code => "code",
        GhSearchKind::Issues => "issues",
        GhSearchKind::Prs => "prs",
    };
    let json_fields = match kind {
        GhSearchKind::Code => "path,repository,sha,url",
        GhSearchKind::Issues | GhSearchKind::Prs => "number,title,state,repository,url",
    };
    let repo_nwo = if current_repo_only {
        Some(
            run_gh(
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
            )?
            .trim()
            .to_string(),
        )
    } else {
        None
    };
    let mut args = vec!["search", subcmd, q, "--limit", "15", "--json", json_fields];
    if let Some(ref r) = repo_nwo {
        if !r.is_empty() {
            args.push("--repo");
            args.push(r.as_str());
        }
    }
    let raw = run_gh(workspace, &args, proxy)?;
    Ok(parse_gh_search_json(kind, &raw))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GhReleaseAsset {
    pub name: String,
    pub size: u64,
    pub download_count: u64,
    pub url: String,
}

pub fn parse_release_assets_json(raw: &str) -> Vec<GhReleaseAsset> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(arr) = val.get("assets").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| {
            Some(GhReleaseAsset {
                name: v.get("name")?.as_str()?.to_string(),
                size: v.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                download_count: v.get("downloadCount").and_then(|x| x.as_u64()).unwrap_or(0),
                url: v
                    .get("url")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

pub fn list_release_assets(
    workspace: &Path,
    tag: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhReleaseAsset>> {
    let clean_tag = tag.trim();
    anyhow::ensure!(
        !clean_tag.is_empty() && !clean_tag.starts_with('-'),
        "Invalid release tag"
    );
    let raw = run_gh(
        workspace,
        &["release", "view", clean_tag, "--json", "assets"],
        proxy,
    )?;
    Ok(parse_release_assets_json(&raw))
}

pub fn download_release_asset(
    workspace: &Path,
    tag: &str,
    asset_name: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<PathBuf> {
    let clean_tag = tag.trim();
    let clean_asset = asset_name.trim();
    anyhow::ensure!(
        !clean_tag.is_empty() && !clean_tag.starts_with('-'),
        "Invalid release tag"
    );
    anyhow::ensure!(
        !clean_asset.is_empty()
            && clean_asset != "."
            && clean_asset != ".."
            && !clean_asset.starts_with('-')
            && !clean_asset.contains('/')
            && !clean_asset.contains('\\')
            && !clean_asset.contains('\0')
            && !clean_asset
                .chars()
                .any(|c| c.is_control() || matches!(c, '*' | '?' | '[' | ']')),
        "Invalid asset filename"
    );
    let safe_dir: String = clean_tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    anyhow::ensure!(
        !safe_dir.is_empty()
            && safe_dir != "."
            && safe_dir != ".."
            && !safe_dir.trim_matches('.').is_empty(),
        "Invalid release tag directory"
    );
    let canon_ws = std::fs::canonicalize(workspace).context("Workspace unavailable")?;
    let downloads_root = canon_ws.join(".codex-native").join("downloads");
    std::fs::create_dir_all(&downloads_root)?;
    let canon_downloads_root = std::fs::canonicalize(&downloads_root)?;
    anyhow::ensure!(
        canon_downloads_root.starts_with(&canon_ws),
        "Downloads root escapes workspace"
    );
    let dest = canon_downloads_root.join(safe_dir);
    std::fs::create_dir_all(&dest)?;
    let canon_dest = std::fs::canonicalize(&dest)?;
    anyhow::ensure!(
        canon_dest.starts_with(&canon_downloads_root),
        "Release download directory escapes downloads root"
    );
    let dest_str = canon_dest.to_string_lossy().into_owned();
    run_gh(
        workspace,
        &[
            "release",
            "download",
            clean_tag,
            "--pattern",
            clean_asset,
            "--dir",
            &dest_str,
            "--clobber",
        ],
        proxy,
    )?;
    Ok(canon_dest.join(clean_asset))
}

pub fn upload_release_asset(
    workspace: &Path,
    tag: &str,
    rel_file: &str,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<String> {
    let clean_tag = tag.trim();
    anyhow::ensure!(
        !clean_tag.is_empty() && !clean_tag.starts_with('-'),
        "Invalid release tag"
    );
    let safe_rel = crate::review::workspace_relative_path(workspace, rel_file)
        .context("Asset path must stay inside workspace")?;
    let canon_ws = std::fs::canonicalize(workspace).context("Workspace unavailable")?;
    let canon_abs = std::fs::canonicalize(canon_ws.join(&safe_rel))
        .with_context(|| format!("Asset file not found: {safe_rel}"))?;
    anyhow::ensure!(
        canon_abs.starts_with(&canon_ws),
        "Asset path resolves outside workspace"
    );
    anyhow::ensure!(canon_abs.is_file(), "Asset file not found: {safe_rel}");
    let abs_str = canon_abs.to_string_lossy().into_owned();
    run_gh(
        workspace,
        &["release", "upload", clean_tag, &abs_str, "--clobber"],
        proxy,
    )?;
    Ok(format!("Uploaded `{safe_rel}` to release `{clean_tag}`"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhRepoRulesetSummary {
    pub id: u64,
    pub name: String,
    pub target: String,
    pub enforcement: String,
    pub rules: Vec<String>,
}

pub fn parse_repo_rulesets_json(raw: &str) -> Result<Vec<GhRepoRulesetSummary>> {
    let arr: Vec<serde_json::Value> = serde_json::from_str(raw).context("Invalid rulesets JSON")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let rules = item
            .get("rules")
            .and_then(|v| v.as_array())
            .map(|r| {
                r.iter()
                    .filter_map(|entry| {
                        entry
                            .get("type")
                            .and_then(|t| t.as_str())
                            .map(ToString::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(GhRepoRulesetSummary {
            id: item.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
            name: item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("ruleset")
                .to_string(),
            target: item
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or("branch")
                .to_string(),
            enforcement: item
                .get("enforcement")
                .and_then(|v| v.as_str())
                .unwrap_or("active")
                .to_string(),
            rules,
        });
    }
    Ok(out)
}

pub fn list_repo_rulesets(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<Vec<GhRepoRulesetSummary>> {
    let (owner, repo) = super::fetch_owner_repo(workspace, proxy)?;
    let ep = format!("repos/{owner}/{repo}/rulesets?includes_parents=true");
    match run_gh(workspace, &["api", &ep], proxy) {
        Ok(raw) => parse_repo_rulesets_json(&raw),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("404") || msg.contains("Not Found") {
                Ok(Vec::new())
            } else {
                Err(e)
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepoHealthReport {
    pub checks: Vec<(String, bool)>,
    pub score_pct: u8,
    pub languages: Vec<(String, f32)>,
    pub top_contributors: Vec<(String, u64)>,
}

pub fn inspect_local_repo_health(workspace: &Path) -> RepoHealthReport {
    let any_exists = |candidates: &[&str]| candidates.iter().any(|c| workspace.join(c).is_file());
    let has_issue_templates = workspace.join(".github/ISSUE_TEMPLATE.md").is_file()
        || std::fs::read_dir(workspace.join(".github/ISSUE_TEMPLATE"))
            .map(|mut rd| rd.next().is_some())
            .unwrap_or(false);
    let has_workflows = std::fs::read_dir(workspace.join(".github/workflows"))
        .map(|rd| {
            rd.flatten().any(|e| {
                e.path()
                    .extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.eq_ignore_ascii_case("yml") || x.eq_ignore_ascii_case("yaml"))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);

    let checks = vec![
        ("README".to_string(), any_exists(&["README.md", "README"])),
        (
            "LICENSE".to_string(),
            any_exists(&["LICENSE", "LICENSE.md", "LICENSE-MIT", "LICENSE-APACHE"]),
        ),
        (
            "CONTRIBUTING".to_string(),
            any_exists(&["CONTRIBUTING.md", ".github/CONTRIBUTING.md"]),
        ),
        (
            "SECURITY".to_string(),
            any_exists(&["SECURITY.md", ".github/SECURITY.md"]),
        ),
        (
            "CODEOWNERS".to_string(),
            any_exists(&[".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"]),
        ),
        (
            "PR Template".to_string(),
            any_exists(&[
                ".github/PULL_REQUEST_TEMPLATE.md",
                ".github/pull_request_template.md",
                "PULL_REQUEST_TEMPLATE.md",
            ]),
        ),
        ("Issue Templates".to_string(), has_issue_templates),
        ("CI Workflows".to_string(), has_workflows),
    ];
    let passed = checks.iter().filter(|(_, ok)| *ok).count();
    let score_pct = ((passed * 100) / checks.len().max(1)) as u8;
    RepoHealthReport {
        checks,
        score_pct,
        languages: Vec::new(),
        top_contributors: Vec::new(),
    }
}

pub fn parse_repo_languages_json(raw: &str) -> Vec<(String, f32)> {
    let Ok(map) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(raw) else {
        return Vec::new();
    };
    let entries: Vec<(String, u64)> = map
        .into_iter()
        .filter_map(|(k, v)| v.as_u64().map(|n| (k, n)))
        .collect();
    let total: u64 = entries.iter().map(|(_, n)| *n).sum();
    if total == 0 {
        return Vec::new();
    }
    let mut out: Vec<(String, f32)> = entries
        .into_iter()
        .map(|(k, n)| (k, (n as f32 / total as f32) * 100.0))
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(6);
    out
}

pub fn parse_repo_contributors_json(raw: &str) -> Vec<(String, u64)> {
    let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(raw) else {
        return Vec::new();
    };
    let mut out: Vec<(String, u64)> = arr
        .into_iter()
        .filter_map(|item| {
            let login = item.get("login")?.as_str()?.to_string();
            let count = item.get("contributions")?.as_u64().unwrap_or(0);
            Some((login, count))
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.1));
    out.truncate(8);
    out
}

pub fn fetch_repo_insights(
    workspace: &Path,
    proxy: &cnx_providers::ProxyConfig,
) -> Result<RepoHealthReport> {
    let mut report = inspect_local_repo_health(workspace);
    if let Ok((owner, repo)) = super::fetch_owner_repo(workspace, proxy) {
        let lang_ep = format!("repos/{owner}/{repo}/languages");
        if let Ok(raw) = run_gh(workspace, &["api", &lang_ep], proxy) {
            report.languages = parse_repo_languages_json(&raw);
        }
        let contrib_ep = format!("repos/{owner}/{repo}/contributors?per_page=8");
        if let Ok(raw) = run_gh(workspace, &["api", &contrib_ep], proxy) {
            report.top_contributors = parse_repo_contributors_json(&raw);
        }
    }
    Ok(report)
}
