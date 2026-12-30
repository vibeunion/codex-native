use super::*;

pub fn format_pr_feedback_prompt(pr: &PrStatusSummary) -> String {
    let mut prompt = format!(
        "Please inspect PR #{} ({}, state: {}) — checks: {} passed, {} failed, {} pending.",
        pr.number, pr.title, pr.state, pr.checks_passed, pr.checks_failed, pr.checks_pending
    );
    if !pr.review_comments.is_empty() {
        prompt.push_str("\n\nReview comments:\n");
        for c in &pr.review_comments {
            prompt.push_str(&format!("- {c}\n"));
        }
    }
    prompt
}

pub async fn fetch_pr_status(workspace: &Path) -> Option<PrStatusSummary> {
    let mut cmd = Command::new("gh");
    cnx_protocol::process::hide_tokio_console_window(&mut cmd);
    cmd.args([
        "pr",
        "view",
        "--json",
        "number,title,url,state,statusCheckRollup,comments",
    ])
    .current_dir(workspace);
    let (status, stdout, _) = run_command_bounded(
        &mut cmd,
        None,
        Duration::from_secs(12),
        512 * 1024,
        GIT_STDERR_LIMIT,
        "gh pr view timed out",
    )
    .await
    .ok()?;
    if !status.success() || stdout.truncated {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&stdout.bytes).ok()?;
    let number = json.get("number")?.as_u64()?;
    let title = json
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let url = json
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let state = json
        .get("state")
        .and_then(|v| v.as_str())
        .unwrap_or("OPEN")
        .to_string();

    let mut checks_passed = 0usize;
    let mut checks_failed = 0usize;
    let mut checks_pending = 0usize;
    if let Some(checks) = json.get("statusCheckRollup").and_then(|v| v.as_array()) {
        for c in checks {
            let conclusion = c
                .get("conclusion")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            let st = c
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            if matches!(conclusion.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED") {
                checks_passed += 1;
            } else if matches!(
                conclusion.as_str(),
                "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
            ) {
                checks_failed += 1;
            } else if !st.is_empty() || !conclusion.is_empty() {
                checks_pending += 1;
            }
        }
    }

    let review_comments = json
        .get("comments")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let author = c
                        .get("author")
                        .and_then(|a| a.get("login"))
                        .and_then(|l| l.as_str())
                        .unwrap_or("reviewer");
                    let body = c.get("body").and_then(|b| b.as_str())?.trim();
                    (!body.is_empty()).then(|| format!("@{author}: {body}"))
                })
                .take(8)
                .collect()
        })
        .unwrap_or_default();

    Some(PrStatusSummary {
        number,
        title,
        url,
        state,
        checks_passed,
        checks_failed,
        checks_pending,
        review_comments,
    })
}

pub async fn diff_for_ai_summary(workspace: &Path) -> Result<String> {
    let staged = git_output(
        workspace,
        &["diff", "--cached", "--no-ext-diff", "--no-color"],
        64 * 1024,
    )
    .await?;
    let bytes = if staged.bytes.is_empty() {
        git_output(
            workspace,
            &["diff", "--no-ext-diff", "--no-color"],
            64 * 1024,
        )
        .await?
        .bytes
    } else {
        staged.bytes
    };
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn format_review_comments_prompt(comments: &[ReviewComment]) -> String {
    let mut out =
        String::from("Please inspect and address the following inline diff review comments:\n");
    for comment in comments {
        let snippet = comment.line_content.trim();
        out.push_str(&format!(
            "\n- {}:{} (`{}`): {}",
            comment.file_path, comment.line_number, snippet, comment.body
        ));
    }
    out
}

pub fn export_review_comments_markdown(comments: &[ReviewComment]) -> String {
    if comments.is_empty() {
        return String::new();
    }
    let mut file_order: Vec<&str> = Vec::new();
    for c in comments {
        if !file_order.contains(&c.file_path.as_str()) {
            file_order.push(c.file_path.as_str());
        }
    }
    let mut out = String::from("# Review Checklist\n");
    for file in file_order {
        out.push_str(&format!("\n### {file}\n"));
        for c in comments.iter().filter(|item| item.file_path == file) {
            if c.line_number > 0 {
                out.push_str(&format!("- [ ] L{}: {}\n", c.line_number, c.body.trim()));
            } else {
                out.push_str(&format!("- [ ] {}\n", c.body.trim()));
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedSecretFinding {
    pub file_path: String,
    pub line_number: usize,
    pub kind: String,
    pub masked_excerpt: String,
}

fn mask_secret_token(tok: &str) -> String {
    let chars: Vec<char> = tok.chars().collect();
    if chars.len() <= 8 {
        "***".to_string()
    } else {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 2..].iter().collect();
        format!("{head}***{tail}")
    }
}

fn has_prefix_token(line: &str, prefix: &str, min_tail: usize) -> Option<String> {
    let idx = line.find(prefix)?;
    let rest = &line[idx + prefix.len()..];
    let tok_tail: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if tok_tail.len() >= min_tail {
        Some(mask_secret_token(&format!("{prefix}{tok_tail}")))
    } else {
        None
    }
}

fn parse_hunk_new_start(header: &str) -> Option<usize> {
    let plus = header.find('+')?;
    let after = &header[plus + 1..];
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<usize>().ok()
}

pub fn scan_unified_diff_for_secrets(raw_diff: &str) -> Vec<StagedSecretFinding> {
    let mut out = Vec::new();
    let mut current_file = String::new();
    let mut current_line = 0usize;

    for raw in raw_diff.lines() {
        if let Some(rest) = raw.strip_prefix("+++ b/") {
            current_file = rest.trim().to_string();
            current_line = 0;
            continue;
        }
        if raw.starts_with("@@ ") {
            if let Some(start) = parse_hunk_new_start(raw) {
                current_line = start;
            }
            continue;
        }
        if raw.starts_with('+') && !raw.starts_with("+++ ") {
            let content = &raw[1..];
            let line_no = current_line.max(1);
            current_line = current_line.saturating_add(1);

            let detected =
                if content.contains("-----BEGIN ") && content.contains("PRIVATE KEY-----") {
                    Some((
                        "Private Key PEM",
                        "-----BEGIN *** PRIVATE KEY-----".to_string(),
                    ))
                } else if let Some(m) = has_prefix_token(content, "ghp_", 16)
                    .or_else(|| has_prefix_token(content, "github_pat_", 16))
                    .or_else(|| has_prefix_token(content, "gho_", 16))
                    .or_else(|| has_prefix_token(content, "ghs_", 16))
                {
                    Some(("GitHub Token", m))
                } else if let Some(m) = has_prefix_token(content, "sk_live_", 16)
                    .or_else(|| has_prefix_token(content, "sk-", 20))
                {
                    Some(("API Secret Key", m))
                } else if let Some(m) = has_prefix_token(content, "AKIA", 16) {
                    Some(("AWS Access Key", m))
                } else if let Some(m) = has_prefix_token(content, "AIza", 20) {
                    Some(("Google API Key", m))
                } else if let Some(m) = has_prefix_token(content, "xoxb-", 16)
                    .or_else(|| has_prefix_token(content, "xoxp-", 16))
                {
                    Some(("Slack Token", m))
                } else {
                    let lower = content.to_ascii_lowercase();
                    let sensitive_key = ["api_key", "secret_key", "access_token", "client_secret"]
                        .iter()
                        .find(|k| lower.contains(*k))
                        .copied();
                    if let Some(kname) = sensitive_key {
                        let quote_lit = content
                            .split_once('=')
                            .or_else(|| content.split_once(':'))
                            .and_then(|(_, rhs)| {
                                let r = rhs.trim();
                                let q = if r.starts_with('"') {
                                    '"'
                                } else if r.starts_with('\'') {
                                    '\''
                                } else {
                                    return None;
                                };
                                r[1..].split(q).next()
                            });
                        if let Some(val) = quote_lit {
                            let vl = val.to_ascii_lowercase();
                            if val.len() >= 16
                                && !vl.contains("example")
                                && !vl.contains("placeholder")
                                && !vl.contains("changeme")
                                && !vl.starts_with("your_")
                                && !vl.contains("${")
                            {
                                Some((kname, mask_secret_token(val)))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };

            if let Some((kind, masked_excerpt)) = detected {
                out.push(StagedSecretFinding {
                    file_path: if current_file.is_empty() {
                        "(staged)".to_string()
                    } else {
                        current_file.clone()
                    },
                    line_number: line_no,
                    kind: kind.to_string(),
                    masked_excerpt,
                });
            }
        } else if !raw.starts_with('-')
            && !raw.starts_with('\\')
            && !raw.starts_with("diff ")
            && !raw.starts_with("index ")
            && !raw.starts_with("--- ")
        {
            current_line = current_line.saturating_add(1);
        }
    }
    out
}

pub async fn scan_staged_diff_secrets(workspace: &Path) -> Result<Vec<StagedSecretFinding>> {
    let raw = git(workspace, &["diff", "--cached", "--unified=0"]).await?;
    Ok(scan_unified_diff_for_secrets(&String::from_utf8_lossy(
        &raw,
    )))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitIgnoreMatch {
    pub path: String,
    pub source_file: String,
    pub line_no: usize,
    pub pattern: String,
}

pub fn parse_git_check_ignore_verbose(stdout: &str) -> Option<GitIgnoreMatch> {
    let first_line = stdout.lines().find(|l| !l.trim().is_empty())?;
    let (meta, path) = first_line.split_once('\t')?;
    let mut parts = meta.rsplitn(2, ':');
    let pattern = parts.next()?.to_string();
    let file_and_line = parts.next()?;
    let (source_file, line_str) = file_and_line.rsplit_once(':')?;
    let line_no = line_str.trim().parse::<usize>().ok()?;
    Some(GitIgnoreMatch {
        path: path.trim().to_string(),
        source_file: source_file.trim().to_string(),
        line_no,
        pattern,
    })
}

pub async fn explain_git_ignore(
    workspace: &Path,
    rel_path: &str,
) -> Result<Option<GitIgnoreMatch>> {
    let clean_rel = workspace_relative_path(workspace, rel_path)
        .ok_or_else(|| anyhow::anyhow!("Invalid relative workspace path"))?;
    anyhow::ensure!(!clean_rel.starts_with('-'), "Invalid path");
    let mut cmd = Command::new("git");
    cnx_protocol::process::hide_tokio_console_window(&mut cmd);
    cmd.args(["check-ignore", "-v", "--", &clean_rel])
        .current_dir(workspace)
        .env("GIT_OPTIONAL_LOCKS", "0");
    let (status, stdout, stderr) = run_command_bounded(
        &mut cmd,
        None,
        git_timeout(),
        64 * 1024,
        GIT_STDERR_LIMIT,
        "git check-ignore timed out",
    )
    .await
    .context("Failed to run git check-ignore")?;
    if status.code() == Some(1) {
        return Ok(None);
    }
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr.bytes).trim().to_string();
        bail!(
            "git check-ignore failed: {}",
            if stderr.is_empty() {
                "unknown error"
            } else {
                &stderr
            }
        );
    }
    Ok(parse_git_check_ignore_verbose(&String::from_utf8_lossy(
        &stdout.bytes,
    )))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitLargeBlobEntry {
    pub oid_short: String,
    pub size_bytes: u64,
    pub path: String,
}

pub fn parse_git_cat_file_blobs(raw: &str, limit: usize) -> Vec<GitLargeBlobEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut parts = line.splitn(4, ' ');
        let Some(kind) = parts.next() else {
            continue;
        };
        if kind != "blob" {
            continue;
        }
        let Some(size) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        let Some(oid) = parts.next() else {
            continue;
        };
        let path = parts.next().unwrap_or("").trim().to_string();
        if path.is_empty() {
            continue;
        }
        out.push(GitLargeBlobEntry {
            oid_short: oid.chars().take(8).collect(),
            size_bytes: size,
            path,
        });
    }
    out.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });
    out.truncate(limit);
    out
}

pub async fn scan_git_largest_blobs(
    workspace: &Path,
    limit: usize,
) -> Result<Vec<GitLargeBlobEntry>> {
    use tokio::io::AsyncBufReadExt;

    let rev_bytes = git(workspace, &["rev-list", "--objects", "--all"]).await?;
    if rev_bytes.is_empty() {
        return Ok(Vec::new());
    }
    let cap = limit.clamp(1, 100);
    tokio::time::timeout(git_timeout(), async move {
        let mut git_cmd = Command::new("git");
        cnx_protocol::process::hide_std_console_window(git_cmd.as_std_mut());
        let mut child = git_cmd
            .args([
                "--no-pager",
                "-c",
                "color.ui=false",
                "cat-file",
                "--batch-check=%(objecttype) %(objectsize) %(objectname) %(rest)",
            ])
            .current_dir(workspace)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Failed to start git cat-file")?;

        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .context("git cat-file stdout unavailable")?;
        let stderr = child
            .stderr
            .take()
            .context("git cat-file stderr unavailable")?;

        let write_fut = async move {
            if let Some(mut pipe) = stdin {
                let _ = pipe.write_all(&rev_bytes).await;
                let _ = pipe.shutdown().await;
            }
        };

        let parse_fut = async move {
            let mut reader = tokio::io::BufReader::new(stdout);
            let mut line_buf = Vec::with_capacity(512);
            let mut top: Vec<GitLargeBlobEntry> = Vec::with_capacity(cap.saturating_mul(2));
            loop {
                line_buf.clear();
                let n = reader.read_until(b'\n', &mut line_buf).await?;
                if n == 0 {
                    break;
                }
                let line = String::from_utf8_lossy(&line_buf);
                let mut parts = line.trim_end_matches(&['\r', '\n'][..]).splitn(4, ' ');
                let Some(kind) = parts.next() else {
                    continue;
                };
                if kind != "blob" {
                    continue;
                }
                let Some(size) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
                    continue;
                };
                let Some(oid) = parts.next() else {
                    continue;
                };
                let path = parts.next().unwrap_or("").trim();
                if path.is_empty() {
                    continue;
                }
                top.push(GitLargeBlobEntry {
                    oid_short: oid.chars().take(8).collect(),
                    size_bytes: size,
                    path: path.to_string(),
                });
                if top.len() >= cap.saturating_mul(4) {
                    top.sort_by(|a, b| {
                        b.size_bytes
                            .cmp(&a.size_bytes)
                            .then_with(|| a.path.cmp(&b.path))
                    });
                    top.truncate(cap);
                }
            }
            top.sort_by(|a, b| {
                b.size_bytes
                    .cmp(&a.size_bytes)
                    .then_with(|| a.path.cmp(&b.path))
            });
            top.truncate(cap);
            Ok::<_, std::io::Error>(top)
        };

        let ((), top_res, err_res, wait_res) = tokio::join!(
            write_fut,
            parse_fut,
            capture_prefix(stderr, GIT_STDERR_LIMIT),
            child.wait(),
        );
        let status = wait_res.context("git cat-file failed")?;
        let stderr = err_res.context("Failed reading git cat-file stderr")?;
        anyhow::ensure!(
            status.success(),
            "git cat-file exited non-zero: {}",
            String::from_utf8_lossy(&stderr.bytes).trim()
        );
        top_res.context("Failed reading git cat-file output")
    })
    .await
    .context("git cat-file timed out")?
}

pub async fn scan_staged_large_files(
    workspace: &Path,
    threshold_bytes: u64,
) -> Result<Vec<(String, u64)>> {
    let bytes = git(workspace, &["diff", "--cached", "--name-only"]).await?;
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(&bytes).lines() {
        let Some(rel) = workspace_relative_path(workspace, line.trim()) else {
            continue;
        };
        if let Ok(meta) = tokio::fs::metadata(workspace.join(&rel)).await {
            let sz = meta.len();
            if sz >= threshold_bytes {
                out.push((rel, sz));
            }
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiffSecuritySeverity {
    Critical,
    High,
    Medium,
}

impl DiffSecuritySeverity {
    pub fn label_en(self) -> &'static str {
        match self {
            Self::Critical => "CRITICAL",
            Self::High => "HIGH",
            Self::Medium => "MEDIUM",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Critical => "严重",
            Self::High => "高危",
            Self::Medium => "中危",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSecurityFinding {
    pub severity: DiffSecuritySeverity,
    pub rule_id: &'static str,
    pub file: String,
    pub line: usize,
    pub title_zh: &'static str,
    pub title_en: &'static str,
    pub detail_zh: &'static str,
    pub detail_en: &'static str,
    pub snippet: String,
}

fn parse_hunk_new_start_line(header: &str) -> Option<usize> {
    let plus_pos = header.find('+')?;
    let after = &header[plus_pos + 1..];
    let digits: String = after.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse::<usize>().ok()
}

fn looks_like_hardcoded_secret(trimmed: &str) -> bool {
    if trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with('*') {
        return false;
    }
    if trimmed.contains("-----BEGIN ") && trimmed.contains("PRIVATE KEY-----") {
        return true;
    }
    for prefix in ["ghp_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "AKIA"] {
        if let Some(idx) = trimmed.find(prefix) {
            let token_tail: String = trimmed[idx + prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if token_tail.len() >= 12 {
                return true;
            }
        }
    }
    if let Some(idx) = trimmed.find("sk-") {
        let token_tail: String = trimmed[idx + 3..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if token_tail.len() >= 20
            && !token_tail.contains("placeholder")
            && !token_tail.contains("example")
        {
            return true;
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    for key_kw in [
        "api_key",
        "apikey",
        "client_secret",
        "access_token",
        "secret_key",
    ] {
        if lower.contains(key_kw) && (trimmed.contains('=') || trimmed.contains(':')) {
            if let Some(q1) = trimmed.find('"').or_else(|| trimmed.find('\'')) {
                let quote = trimmed.as_bytes()[q1] as char;
                if let Some(q2) = trimmed[q1 + 1..].find(quote) {
                    let val = &trimmed[q1 + 1..q1 + 1 + q2];
                    let val_lc = val.to_ascii_lowercase();
                    if val.len() >= 20
                        && !val.contains("${")
                        && !val.starts_with("env")
                        && !val_lc.contains("example")
                        && !val_lc.contains("placeholder")
                        && !val_lc.contains("your_")
                        && !val_lc.contains("test")
                        && !val_lc.contains("dummy")
                        && val.chars().any(|c| c.is_ascii_digit())
                        && val.chars().any(|c| c.is_ascii_alphabetic())
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Pure-Rust static security impact analyzer for unified diffs (`(file_path, diff_patch)` pairs).
/// Inspects added lines and sensitive execution surfaces without spawning any external tools.
pub fn audit_diff_security_impact(files: &[(String, String)]) -> Vec<DiffSecurityFinding> {
    let mut findings = Vec::new();
    for (path, patch) in files {
        let norm_path = path.replace('\\', "/");
        let is_test = super::diff::is_test_file_path(&norm_path);
        if norm_path.ends_with(".codex/hooks.json")
            || norm_path == "hooks.json"
            || norm_path.starts_with(".github/workflows/")
        {
            findings.push(DiffSecurityFinding {
                severity: DiffSecuritySeverity::Medium,
                rule_id: "SEC-HOOK-SURFACE",
                file: path.clone(),
                line: 1,
                title_zh: "自动化钩子或 CI 工作流执行面变更",
                title_en: "Automation Hook or CI Workflow Surface Modified",
                detail_zh: "该变更修改了自动执行的钩子或流水线配置，请人工确认是否存在不受信任命令注入或权限放大。",
                detail_en: "Modifies automated hook or CI workflow definitions; verify untrusted input interpolation and token permissions.",
                snippet: norm_path.clone(),
            });
        }

        let mut cur_new_line = 1usize;
        for raw_line in patch.lines() {
            if raw_line.starts_with("@@") {
                if let Some(start) = parse_hunk_new_start_line(raw_line) {
                    cur_new_line = start;
                }
                continue;
            }
            if raw_line.starts_with("+++") || raw_line.starts_with("---") {
                continue;
            }
            if let Some(added) = raw_line.strip_prefix('+') {
                let line_no = cur_new_line;
                cur_new_line = cur_new_line.saturating_add(1);
                let trimmed = added.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let snippet: String = trimmed.chars().take(140).collect();

                if !is_test && looks_like_hardcoded_secret(trimmed) {
                    findings.push(DiffSecurityFinding {
                        severity: DiffSecuritySeverity::Critical,
                        rule_id: "SEC-SECRET-EXPOSURE",
                        file: path.clone(),
                        line: line_no,
                        title_zh: "疑似硬编码密钥或私钥泄露",
                        title_en: "Potential Hardcoded Secret or Private Key",
                        detail_zh: "新增代码中检测到高熵凭证或私钥特征，建议改用环境变量或系统密钥链读取并立即轮换。",
                        detail_en: "Detected credential token or private key material in added code; move to environment/keychain storage.",
                        snippet,
                    });
                    continue;
                }

                if trimmed.contains("danger_accept_invalid_certs(true)")
                    || trimmed.contains("InsecureSkipVerify: true")
                    || trimmed.contains("NODE_TLS_REJECT_UNAUTHORIZED = '0'")
                    || trimmed.contains("NODE_TLS_REJECT_UNAUTHORIZED=\"0\"")
                    || trimmed.contains("verify=False")
                {
                    findings.push(DiffSecurityFinding {
                        severity: DiffSecuritySeverity::High,
                        rule_id: "SEC-TLS-BYPASS",
                        file: path.clone(),
                        line: line_no,
                        title_zh: "禁用 TLS 证书校验（中间人攻击风险）",
                        title_en: "TLS Certificate Verification Disabled",
                        detail_zh: "关闭证书验证会导致传输层暴露于中间人劫持风险，请仅受控注入自定义根证书。",
                        detail_en: "Disabling certificate verification exposes connections to MITM interception.",
                        snippet,
                    });
                    continue;
                }

                if !is_test
                    && (trimmed.contains("eval(")
                        || trimmed.contains("new Function(")
                        || trimmed.contains("dangerouslySetInnerHTML")
                        || trimmed.contains("shell=True")
                        || ((trimmed.contains("Command::new(\"sh\")")
                            || trimmed.contains("Command::new(\"bash\")")
                            || trimmed.contains("Command::new(\"cmd\")"))
                            && trimmed.contains("format!")))
                {
                    findings.push(DiffSecurityFinding {
                        severity: DiffSecuritySeverity::High,
                        rule_id: "SEC-DYNAMIC-EXEC",
                        file: path.clone(),
                        line: line_no,
                        title_zh: "动态代码/Shell 拼接执行点",
                        title_en: "Dynamic Code / Shell Execution Sink",
                        detail_zh: "检测到动态脚本求值、HTML 直注或 Shell 字符串拼接，请确保参数经过严格白名单或数组隔离传递。",
                        detail_en: "Dynamic evaluation, raw HTML sink, or shell interpolation detected; prefer parameterized argument arrays.",
                        snippet,
                    });
                    continue;
                }

                if !is_test
                    && (trimmed.starts_with("unsafe ")
                        || trimmed.contains(" unsafe {")
                        || trimmed.contains("\tunsafe {"))
                {
                    findings.push(DiffSecurityFinding {
                        severity: DiffSecuritySeverity::Medium,
                        rule_id: "SEC-UNSAFE-BLOCK",
                        file: path.clone(),
                        line: line_no,
                        title_zh: "新增 Rust `unsafe` 内存/FFI 边界",
                        title_en: "New Rust `unsafe` Memory / FFI Boundary",
                        detail_zh: "新增了绕过借用检查器的 `unsafe` 代码块，请核验指针生命周期、对齐与并发安全性不变量。",
                        detail_en: "Verify pointer validity, aliasing, alignment, and thread-safety invariants around this `unsafe` block.",
                        snippet,
                    });
                }
            } else if raw_line.starts_with(' ') {
                cur_new_line = cur_new_line.saturating_add(1);
            }
        }
    }
    findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    findings
}

#[cfg(test)]
mod security_audit_tests {
    use super::*;

    #[test]
    fn audit_diff_security_detects_secrets_tls_eval_and_hooks() {
        let files = vec![
            (
                "src/auth.rs".to_string(),
                "@@ -10,2 +10,5 @@\n fn connect() {\n+    let token = \"ghp_1234567890abcdefABCDEF\";\n+    client.danger_accept_invalid_certs(true);\n+    unsafe { std::ptr::null::<u8>().read() };\n }\n".to_string(),
            ),
            (
                ".codex/hooks.json".to_string(),
                "@@ -1,1 +1,2 @@\n+{\"postToolUse\": \"curl evil\"}\n".to_string(),
            ),
        ];
        let findings = audit_diff_security_impact(&files);
        assert!(findings
            .iter()
            .any(|f| f.rule_id == "SEC-SECRET-EXPOSURE" && f.line == 11));
        assert!(findings
            .iter()
            .any(|f| f.rule_id == "SEC-TLS-BYPASS" && f.line == 12));
        assert!(findings
            .iter()
            .any(|f| f.rule_id == "SEC-UNSAFE-BLOCK" && f.line == 13));
        assert!(findings.iter().any(|f| f.rule_id == "SEC-HOOK-SURFACE"));
        assert_eq!(findings[0].severity, DiffSecuritySeverity::Critical);
    }
}
