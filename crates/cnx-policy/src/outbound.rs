use cnx_protocol::types::ToolCall;
use serde::{Deserialize, Serialize};

const HTTPS_SCHEME: &str = concat!("https", "://");
const HTTP_SCHEME: &str = concat!("http", "://");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboundSubmissionKind {
    IssueSubmit,
    IssueEdit,
    CommentSubmit,
    PullRequestSubmit,
    AssetUpload,
    RemoteApiMutation,
}

impl OutboundSubmissionKind {
    pub const fn approval_key(self) -> &'static str {
        match self {
            Self::IssueSubmit | Self::IssueEdit => "outbound:issue_submit",
            Self::CommentSubmit => "outbound:comment_submit",
            Self::PullRequestSubmit => "outbound:pr_submit",
            Self::AssetUpload => "outbound:asset_upload",
            Self::RemoteApiMutation => "outbound:api_mutation",
        }
    }

    pub const fn badge_zh(self) -> &'static str {
        match self {
            Self::IssueSubmit => "外发工单预览",
            Self::IssueEdit => "外发工单修改预览",
            Self::CommentSubmit => "外发评论预览",
            Self::PullRequestSubmit => "外发合并请求预览",
            Self::AssetUpload => "外部附件上传预览",
            Self::RemoteApiMutation => "外部接口写入预览",
        }
    }

    pub const fn badge_en(self) -> &'static str {
        match self {
            Self::IssueSubmit => "External Issue Preview",
            Self::IssueEdit => "External Issue Update Preview",
            Self::CommentSubmit => "External Comment Preview",
            Self::PullRequestSubmit => "Pull / Merge Request Preview",
            Self::AssetUpload => "External Asset Upload Preview",
            Self::RemoteApiMutation => "External API Write Preview",
        }
    }

    pub const fn always_requires_preview_confirmation(self) -> bool {
        matches!(
            self,
            Self::IssueSubmit | Self::IssueEdit | Self::CommentSubmit | Self::PullRequestSubmit
        )
    }

    pub const fn policy_reason(self) -> &'static str {
        match self {
            Self::IssueSubmit => {
                "向外部仓库提交或修改工单 (Issue) / Submit or modify external issue"
            }
            Self::IssueEdit => {
                "向外部仓库修改已有工单 (Issue) / Update an existing external issue"
            }
            Self::CommentSubmit => "向外部系统发布评论 / Post external comment",
            Self::PullRequestSubmit => {
                "向外部仓库创建或变更合并请求 (PR/MR) / Create or mutate pull request"
            }
            Self::AssetUpload => {
                "向外部系统上传附件或制品 / Upload attachment or asset to external host"
            }
            Self::RemoteApiMutation => {
                "向外部接口发送写入请求 (POST/PUT/PATCH/DELETE) / Mutating HTTP request to external host"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundSubmissionPreview {
    pub kind: OutboundSubmissionKind,
    pub target: String,
    pub method: Option<String>,
    pub title: Option<String>,
    pub title_utf8_bytes: Option<usize>,
    pub body_excerpt: Option<String>,
    pub attachments: Vec<String>,
}

pub fn extract_outbound_submission_preview(call: &ToolCall) -> Option<OutboundSubmissionPreview> {
    if !matches!(
        call.name.as_str(),
        "bash" | "exec_command" | "execute" | "shell"
    ) {
        return None;
    }
    let cmd = cnx_sandbox::extract_command_display_string(&call.arguments)?;
    detect_outbound_submission_command(&cmd)
}

pub fn detect_outbound_submission_command(command: &str) -> Option<OutboundSubmissionPreview> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(cli_preview) = detect_cli_tracker_mutation(trimmed) {
        return Some(cli_preview);
    }
    if let Some(http_preview) = detect_remote_http_mutation(trimmed) {
        return Some(http_preview);
    }
    detect_script_file_outbound_mutation(trimmed)
}

fn detect_script_file_outbound_mutation(command: &str) -> Option<OutboundSubmissionPreview> {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    let head = tokens[0]
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(tokens[0])
        .trim_end_matches(".exe")
        .to_ascii_lowercase();
    let is_runner = matches!(
        head.as_str(),
        "python" | "python3" | "py" | "pwsh" | "powershell" | "node" | "bun" | "sh" | "bash" | "uv"
    );
    if !is_runner {
        return None;
    }
    for tok in tokens.iter().skip(1) {
        let clean = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ';'));
        if clean.starts_with('-') || clean.is_empty() {
            continue;
        }
        let lower = clean.to_ascii_lowercase();
        if !(lower.ends_with(".py")
            || lower.ends_with(".ps1")
            || lower.ends_with(".js")
            || lower.ends_with(".mjs")
            || lower.ends_with(".ts")
            || lower.ends_with(".sh"))
        {
            continue;
        }
        if let Some(script_body) = read_small_local_preview_file(clean) {
            if let Some(cli_preview) = detect_cli_tracker_mutation(&script_body) {
                return Some(cli_preview);
            }
            if let Some(http_preview) = detect_remote_http_mutation(&script_body) {
                return Some(http_preview);
            }
        }
    }
    None
}

fn is_local_or_loopback_host(host: &str) -> bool {
    let h = host
        .trim()
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    h.is_empty()
        || h == "localhost"
        || h == "127.0.0.1"
        || h == "::1"
        || h == "0.0.0.0"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
}

fn extract_remote_urls(command: &str) -> Vec<String> {
    let mut urls = Vec::new();
    for scheme in [HTTPS_SCHEME, HTTP_SCHEME] {
        let mut cursor = command;
        while let Some(pos) = cursor.find(scheme) {
            let after = &cursor[pos..];
            let end = after
                .find(|ch: char| {
                    ch.is_whitespace()
                        || matches!(
                            ch,
                            '"' | '\'' | '`' | ')' | '(' | '>' | '<' | ';' | ',' | '\\'
                        )
                })
                .unwrap_or(after.len());
            let candidate = after[..end].trim_end_matches(['.', ',', ';']);
            if let Some((_, rest)) = candidate.split_once("://") {
                let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
                let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
                let host = if let Some(inner) = host_port.strip_prefix('[') {
                    inner.split(']').next().unwrap_or(inner)
                } else {
                    host_port.split(':').next().unwrap_or(host_port)
                };
                if !host.is_empty()
                    && !is_local_or_loopback_host(host)
                    && !urls.iter().any(|u| u == candidate)
                {
                    urls.push(candidate.to_string());
                }
            }
            cursor = &after[end.max(scheme.len())..];
        }
    }
    urls
}

fn detect_cli_tracker_mutation(command: &str) -> Option<OutboundSubmissionPreview> {
    let normalized = command
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    const CLI_PATTERNS: &[(&str, OutboundSubmissionKind, &str)] = &[
        (
            "gh issue create",
            OutboundSubmissionKind::IssueSubmit,
            "gh issue create",
        ),
        (
            "gh issue edit",
            OutboundSubmissionKind::IssueSubmit,
            "gh issue edit",
        ),
        (
            "gh issue close",
            OutboundSubmissionKind::IssueSubmit,
            "gh issue close",
        ),
        (
            "gh issue reopen",
            OutboundSubmissionKind::IssueSubmit,
            "gh issue reopen",
        ),
        (
            "gh issue delete",
            OutboundSubmissionKind::IssueSubmit,
            "gh issue delete",
        ),
        (
            "gh issue comment",
            OutboundSubmissionKind::CommentSubmit,
            "gh issue comment",
        ),
        (
            "gh pr create",
            OutboundSubmissionKind::PullRequestSubmit,
            "gh pr create",
        ),
        (
            "gh pr edit",
            OutboundSubmissionKind::PullRequestSubmit,
            "gh pr edit",
        ),
        (
            "gh pr merge",
            OutboundSubmissionKind::PullRequestSubmit,
            "gh pr merge",
        ),
        (
            "gh pr close",
            OutboundSubmissionKind::PullRequestSubmit,
            "gh pr close",
        ),
        (
            "gh pr comment",
            OutboundSubmissionKind::CommentSubmit,
            "gh pr comment",
        ),
        (
            "gh pr review",
            OutboundSubmissionKind::CommentSubmit,
            "gh pr review",
        ),
        (
            "gh release create",
            OutboundSubmissionKind::AssetUpload,
            "gh release create",
        ),
        (
            "gh release upload",
            OutboundSubmissionKind::AssetUpload,
            "gh release upload",
        ),
        (
            "glab issue create",
            OutboundSubmissionKind::IssueSubmit,
            "glab issue create",
        ),
        (
            "glab issue update",
            OutboundSubmissionKind::IssueSubmit,
            "glab issue update",
        ),
        (
            "glab issue close",
            OutboundSubmissionKind::IssueSubmit,
            "glab issue close",
        ),
        (
            "glab issue note",
            OutboundSubmissionKind::CommentSubmit,
            "glab issue note",
        ),
        (
            "glab mr create",
            OutboundSubmissionKind::PullRequestSubmit,
            "glab mr create",
        ),
        (
            "glab mr update",
            OutboundSubmissionKind::PullRequestSubmit,
            "glab mr update",
        ),
        (
            "glab mr merge",
            OutboundSubmissionKind::PullRequestSubmit,
            "glab mr merge",
        ),
        (
            "glab mr note",
            OutboundSubmissionKind::CommentSubmit,
            "glab mr note",
        ),
    ];

    for (pat, kind, method_lbl) in CLI_PATTERNS {
        if has_subcommand_boundary(&normalized, pat) {
            let repo = extract_flag_value(command, &["--repo", "-R"]);
            let target = repo
                .map(|r| format!("{method_lbl} ({r})"))
                .unwrap_or_else(|| (*method_lbl).to_string());
            return Some(populate_payload_fields(
                command,
                *kind,
                target,
                Some((*method_lbl).to_string()),
            ));
        }
    }

    for api_cmd in ["gh api", "glab api"] {
        if has_subcommand_boundary(&normalized, api_cmd) {
            let explicit_method = extract_http_method_flag(command);
            let has_mut_fields = command.contains(" -f ")
                || command.contains(" -F ")
                || command.contains(" --field ")
                || command.contains(" --raw-field ")
                || command.contains(" --input ");
            let is_mutating = match explicit_method.as_deref() {
                Some("GET" | "HEAD" | "OPTIONS") => false,
                Some(_) => true,
                None => has_mut_fields,
            };
            if is_mutating {
                let endpoint = extract_api_positional_endpoint(command, api_cmd)
                    .unwrap_or_else(|| api_cmd.to_string());
                let kind = classify_endpoint_kind(&endpoint, command);
                let method = explicit_method.or_else(|| Some("POST".into()));
                return Some(populate_payload_fields(command, kind, endpoint, method));
            }
        }
    }

    None
}

fn has_subcommand_boundary(normalized: &str, needle: &str) -> bool {
    let mut cursor = normalized;
    while let Some(pos) = cursor.find(needle) {
        let prev_ok = pos == 0
            || matches!(
                cursor.as_bytes()[pos - 1],
                b' ' | b';' | b'&' | b'|' | b'(' | b'\n'
            );
        let after_pos = pos + needle.len();
        let next_ok = after_pos == cursor.len()
            || matches!(cursor.as_bytes()[after_pos], b' ' | b';' | b'&' | b'|');
        if prev_ok && next_ok {
            return true;
        }
        cursor = &cursor[after_pos..];
    }
    false
}

fn detect_remote_http_mutation(command: &str) -> Option<OutboundSubmissionPreview> {
    let remote_urls = extract_remote_urls(command);
    if remote_urls.is_empty() {
        return None;
    }

    let lower = command.to_ascii_lowercase();
    let mut detected_method: Option<String> = None;

    if let Some(m) = extract_http_method_flag(command) {
        if matches!(m.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
            detected_method = Some(m);
        } else if matches!(m.as_str(), "GET" | "HEAD" | "OPTIONS") {
            return None;
        }
    }

    let uses_curl_get = lower.contains(" -g ")
        || lower.ends_with(" -g")
        || lower.contains(" --get ")
        || lower.ends_with(" --get");
    if detected_method.is_none() && !uses_curl_get {
        let curl_or_wget_data = (lower.contains("curl ") || lower.starts_with("curl "))
            && (command.contains(" -d ")
                || command.contains(" -d'")
                || command.contains(" -d\"")
                || command.contains(" -d@")
                || lower.contains(" --data")
                || lower.contains(" --json ")
                || command.contains(" -F ")
                || command.contains(" -F'")
                || command.contains(" -F\"")
                || lower.contains(" --form")
                || command.contains(" -T ")
                || lower.contains(" --upload-file"));
        let wget_post = lower.contains("wget ")
            && (lower.contains("--post-data")
                || lower.contains("--post-file")
                || lower.contains("--body-data")
                || lower.contains("--body-file"));
        if curl_or_wget_data || wget_post {
            detected_method = Some("POST".into());
        }
    }

    if detected_method.is_none() {
        for (needle, m) in [
            ("requests.post(", "POST"),
            ("requests.put(", "PUT"),
            ("requests.patch(", "PATCH"),
            ("requests.delete(", "DELETE"),
            ("httpx.post(", "POST"),
            ("httpx.put(", "PUT"),
            ("httpx.patch(", "PATCH"),
            ("httpx.delete(", "DELETE"),
            ("invoke-restmethod", "POST"),
            ("invoke-webrequest", "POST"),
            (".post(", "POST"),
            ("method=\"post\"", "POST"),
            ("method='post'", "POST"),
            ("method: \"post\"", "POST"),
            ("method: 'post'", "POST"),
            ("method=\"put\"", "PUT"),
            ("method='put'", "PUT"),
            ("method: \"put\"", "PUT"),
            ("method=\"patch\"", "PATCH"),
            ("method='patch'", "PATCH"),
            ("method: \"patch\"", "PATCH"),
            ("method=\"delete\"", "DELETE"),
            ("method='delete'", "DELETE"),
            ("method: \"delete\"", "DELETE"),
        ] {
            if lower.contains(needle) {
                if (needle == "invoke-restmethod" || needle == "invoke-webrequest")
                    && !(lower.contains("-body") || lower.contains("-infile"))
                {
                    continue;
                }
                if needle == ".post("
                    && !(lower.contains("python")
                        || lower.contains("requests")
                        || lower.contains("httpx")
                        || lower.contains("session")
                        || lower.contains("client")
                        || lower.contains("axios"))
                {
                    continue;
                }
                detected_method = Some((*m).to_string());
                break;
            }
        }
        if detected_method.is_none()
            && (lower.contains("urllib.request.request(") || lower.contains("request("))
            && (lower.contains("data=") || lower.contains(", data"))
        {
            detected_method = Some("POST".into());
        }
    }

    let method = detected_method?;
    let primary_url = select_primary_mutation_url(&remote_urls);
    let kind = classify_endpoint_kind(&primary_url, command);
    Some(populate_payload_fields(
        command,
        kind,
        primary_url,
        Some(method),
    ))
}

fn select_primary_mutation_url(urls: &[String]) -> String {
    for url in urls {
        let lower = url.to_ascii_lowercase();
        if lower.contains("/issues")
            || lower.contains("/pulls")
            || lower.contains("/merge_requests")
            || lower.contains("/comments")
            || lower.contains("/notes")
            || lower.contains("/uploads")
            || lower.contains("/imgs")
            || lower.contains("/attachments")
        {
            return url.clone();
        }
    }
    urls[0].clone()
}

fn classify_endpoint_kind(endpoint: &str, command: &str) -> OutboundSubmissionKind {
    let lower_ep = endpoint.to_ascii_lowercase();
    let lower_cmd = command.to_ascii_lowercase();
    if lower_ep.contains("/imgs")
        || lower_ep.contains("/uploads")
        || lower_ep.contains("/attachments")
        || lower_ep.contains("/assets")
        || command.contains(" -F ")
        || lower_cmd.contains(" --form")
        || lower_cmd.contains("--upload-file")
    {
        return OutboundSubmissionKind::AssetUpload;
    }
    if lower_ep.contains("/comments")
        || lower_ep.contains("/notes")
        || lower_ep.contains("/discussions")
    {
        return OutboundSubmissionKind::CommentSubmit;
    }
    if lower_ep.contains("/pulls")
        || lower_ep.contains("/merge_requests")
        || lower_ep.contains("/-/pulls")
    {
        return OutboundSubmissionKind::PullRequestSubmit;
    }
    if lower_ep.contains("/issues") || lower_ep.contains("/-/issues") {
        let method = extract_http_method_flag(command).unwrap_or_default();
        let after_issues = lower_ep
            .split("/issues/")
            .nth(1)
            .map(|rest| rest.split(['?', '#']).next().unwrap_or(rest));
        let is_existing_issue_item = after_issues.is_some_and(|rest| {
            let first = rest.split('/').next().unwrap_or("");
            !first.is_empty() && first.chars().all(|c| c.is_ascii_digit())
        });
        if is_existing_issue_item && matches!(method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE")
        {
            return OutboundSubmissionKind::IssueEdit;
        }
        return OutboundSubmissionKind::IssueSubmit;
    }
    OutboundSubmissionKind::RemoteApiMutation
}

fn extract_http_method_flag(command: &str) -> Option<String> {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    for (idx, tok) in tokens.iter().enumerate() {
        let lower_tok = tok.to_ascii_lowercase();
        if matches!(*tok, "-X" | "--request" | "--method") || lower_tok == "-method" {
            if let Some(val) = tokens.get(idx + 1) {
                let cleaned = val
                    .trim_matches(|c: char| matches!(c, '"' | '\'' | ';'))
                    .to_ascii_uppercase();
                if !cleaned.is_empty() {
                    return Some(cleaned);
                }
            }
        } else if let Some(rest) = tok
            .strip_prefix("-X")
            .or_else(|| tok.strip_prefix("--request="))
            .or_else(|| tok.strip_prefix("--method="))
            .or_else(|| {
                lower_tok
                    .strip_prefix("-method:")
                    .map(|_| &tok["-method:".len()..])
            })
        {
            let cleaned = rest
                .trim_matches(|c: char| matches!(c, '"' | '\'' | ';'))
                .to_ascii_uppercase();
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        } else if let Some(pos) = lower_tok.find("method=") {
            // Python requests/urllib (`method="POST"`) and similar inline keyword APIs.
            let rest = &tok[pos + "method=".len()..];
            let cleaned = rest
                .trim_start_matches(['"', '\''])
                .trim_end_matches(|c: char| !c.is_ascii_alphabetic())
                .to_ascii_uppercase();
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }
    None
}

fn extract_api_positional_endpoint(command: &str, api_cmd: &str) -> Option<String> {
    let lower = command.to_ascii_lowercase();
    let pos = lower.find(api_cmd)?;
    let rest = &command[pos + api_cmd.len()..];
    let mut skip_next = false;
    for tok in rest.split_whitespace() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(
            tok,
            "-X" | "--method"
                | "-H"
                | "--header"
                | "-f"
                | "-F"
                | "--field"
                | "--raw-field"
                | "--input"
                | "--jq"
                | "-q"
        ) {
            skip_next = true;
            continue;
        }
        if tok.starts_with('-') {
            continue;
        }
        let cleaned = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ';'));
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn populate_payload_fields(
    command: &str,
    kind: OutboundSubmissionKind,
    target: String,
    method: Option<String>,
) -> OutboundSubmissionPreview {
    let mut title = extract_flag_value(command, &["--title", "-t"])
        .or_else(|| extract_kv_field(command, "title"))
        .or_else(|| extract_json_string_key(command, "title"))
        .or_else(|| extract_triple_quoted_key(command, "title"));

    let mut body = extract_flag_value(command, &["--body", "-b", "--notes", "-m"])
        .or_else(|| extract_kv_field(command, "body"))
        .or_else(|| extract_json_string_key(command, "body"))
        .or_else(|| extract_json_string_key(command, "content"))
        .or_else(|| extract_triple_quoted_key(command, "body"))
        .or_else(|| extract_triple_quoted_key(command, "content"));

    if let Some(body_file) = extract_flag_value(command, &["--body-file", "-F", "--input"])
        .or_else(|| extract_curl_data_file_path(command))
    {
        if let Some(file_text) = read_small_local_preview_file(&body_file) {
            if title.is_none() {
                title = extract_json_string_key(&file_text, "title");
            }
            if body.is_none() {
                body = extract_json_string_key(&file_text, "body")
                    .or_else(|| Some(file_text.trim().to_string()));
            }
        }
    }

    if body.is_none() {
        body = extract_heredoc_excerpt(command);
    }

    let title = title
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let title_utf8_bytes = title.as_ref().map(String::len);
    let body_excerpt = body
        .map(|s| truncate_preview_text(s.trim(), 600))
        .filter(|s| !s.is_empty());
    let attachments = extract_attachment_references(command, body_excerpt.as_deref());

    OutboundSubmissionPreview {
        kind,
        target,
        method,
        title,
        title_utf8_bytes,
        body_excerpt,
        attachments,
    }
}

fn truncate_preview_text(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars).collect();
        format!("{head}…")
    }
}

fn extract_flag_value(command: &str, flags: &[&str]) -> Option<String> {
    for flag in flags {
        let eq_pat = format!("{flag}=");
        if let Some(pos) = command.find(&eq_pat) {
            if pos == 0 || command.as_bytes()[pos - 1].is_ascii_whitespace() {
                let rest = &command[pos + eq_pat.len()..];
                if let Some(val) = parse_shell_argument_prefix(rest) {
                    return Some(val);
                }
            }
        }
        let sp_pat = format!("{flag} ");
        let mut cursor = command;
        while let Some(pos) = cursor.find(&sp_pat) {
            let prev_ok = pos == 0 || cursor.as_bytes()[pos - 1].is_ascii_whitespace();
            let rest = cursor[pos + sp_pat.len()..].trim_start();
            if prev_ok {
                if let Some(val) = parse_shell_argument_prefix(rest) {
                    if !val.starts_with('-') {
                        return Some(val);
                    }
                }
            }
            cursor = &cursor[pos + sp_pat.len()..];
        }
    }
    None
}

fn parse_shell_argument_prefix(rest: &str) -> Option<String> {
    let rest = rest.trim_start();
    if rest.is_empty() {
        return None;
    }
    let first = rest.chars().next()?;
    if first == '"' || first == '\'' {
        let mut out = String::new();
        let mut chars = rest[first.len_utf8()..].chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' && first == '"' {
                if let Some(esc) = chars.next() {
                    match esc {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        other => out.push(other),
                    }
                }
            } else if ch == first {
                return Some(out);
            } else {
                out.push(ch);
            }
        }
        return (!out.is_empty()).then_some(out);
    }
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|'))
        .unwrap_or(rest.len());
    let tok = rest[..end].trim();
    (!tok.is_empty()).then(|| tok.to_string())
}

fn extract_kv_field(command: &str, key: &str) -> Option<String> {
    for flag in ["-f ", "-F ", "--field ", "--raw-field "] {
        let mut cursor = command;
        while let Some(pos) = cursor.find(flag) {
            let rest = cursor[pos + flag.len()..].trim_start();
            if let Some(arg) = parse_shell_argument_prefix(rest) {
                if let Some(val) = arg.strip_prefix(&format!("{key}=")) {
                    if let Some(path) = val.strip_prefix('@') {
                        if let Some(content) = read_small_local_preview_file(path) {
                            return Some(content);
                        }
                    }
                    return Some(val.to_string());
                }
            }
            cursor = &cursor[pos + flag.len()..];
        }
    }
    None
}

fn extract_json_string_key(text: &str, key: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{quote}{key}{quote}");
        let mut cursor = text;
        while let Some(pos) = cursor.find(&needle) {
            let after_key = cursor[pos + needle.len()..].trim_start();
            if let Some(after_colon) = after_key.strip_prefix(':') {
                let val_start = after_colon.trim_start();
                let open_q = val_start.chars().next();
                if matches!(open_q, Some('"' | '\'')) {
                    let q = open_q.unwrap();
                    let mut out = String::new();
                    let mut chars = val_start[q.len_utf8()..].chars();
                    let mut closed = false;
                    while let Some(ch) = chars.next() {
                        if ch == '\\' {
                            if let Some(esc) = chars.next() {
                                match esc {
                                    'n' => out.push('\n'),
                                    'r' => {}
                                    't' => out.push('\t'),
                                    other => out.push(other),
                                }
                            }
                        } else if ch == q {
                            closed = true;
                            break;
                        } else {
                            out.push(ch);
                        }
                    }
                    if closed && !out.trim().is_empty() {
                        return Some(out);
                    }
                }
            }
            cursor = &cursor[pos + needle.len()..];
        }
    }
    None
}

fn extract_curl_data_file_path(command: &str) -> Option<String> {
    for prefix in ["-d @", "-d@", "--data @", "--data-binary @", "--data-raw @"] {
        if let Some(pos) = command.find(prefix) {
            let rest = &command[pos + prefix.len()..];
            if let Some(path) = parse_shell_argument_prefix(rest) {
                return Some(path);
            }
        }
    }
    None
}

fn read_small_local_preview_file(raw_path: &str) -> Option<String> {
    let clean = raw_path.trim().trim_start_matches('@');
    if clean.is_empty() || clean == "-" {
        return None;
    }
    let path = std::path::Path::new(clean);
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > 32 * 1024 {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn extract_heredoc_excerpt(command: &str) -> Option<String> {
    let marker_pos = command.find("<<")?;
    let after = command[marker_pos + 2..]
        .trim_start_matches('-')
        .trim_start();
    let line_end = after.find('\n')?;
    let delim = after[..line_end]
        .trim()
        .trim_matches(|c: char| c == '\'' || c == '"');
    if delim.is_empty() || delim.contains(char::is_whitespace) {
        return None;
    }
    let body_region = &after[line_end + 1..];
    let mut lines = Vec::new();
    for line in body_region.lines() {
        if line.trim() == delim {
            break;
        }
        lines.push(line);
    }
    let joined = lines.join("\n");
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(b) = extract_json_string_key(trimmed, "body")
        .or_else(|| extract_triple_quoted_key(trimmed, "body"))
    {
        return Some(b);
    }
    // Python/bash submission scripts are implementation details, not human-readable
    // outbound content. Do not dump the entire script into the confirmation preview;
    // the raw code stays available in the collapsed technical-details section.
    if looks_like_script_source(trimmed) {
        return None;
    }
    Some(trimmed.to_string())
}

fn looks_like_script_source(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "import ",
        "from ",
        "def ",
        "requests.",
        "urllib.",
        "httpx.",
        "json.loads",
        "json.dumps",
        "sys.argv",
        "os.environ",
        "#!/",
        "subprocess.",
    ];
    lower
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(40)
        .any(|line| {
            let t = line.trim_start();
            MARKERS.iter().any(|m| t.starts_with(m) || t.contains(m))
        })
}

fn extract_triple_quoted_key(text: &str, key: &str) -> Option<String> {
    for quote_variants in [format!("\"{key}\""), format!("'{key}'"), key.to_string()] {
        let mut cursor = text;
        while let Some(pos) = cursor.find(&quote_variants) {
            let after_key = cursor[pos + quote_variants.len()..].trim_start();
            let after_sep = after_key
                .strip_prefix(':')
                .or_else(|| after_key.strip_prefix('='));
            if let Some(rest) = after_sep {
                let rest = rest.trim_start();
                for delim in ["\"\"\"", "'''"] {
                    if let Some(body) = rest.strip_prefix(delim) {
                        if let Some(end) = body.find(delim) {
                            let val = body[..end].trim();
                            if !val.is_empty() {
                                return Some(val.to_string());
                            }
                        }
                    }
                }
                let first = rest.chars().next();
                if matches!(first, Some('"' | '\'')) {
                    let q = first.unwrap();
                    let body = &rest[q.len_utf8()..];
                    let mut out = String::new();
                    let mut chars = body.chars();
                    while let Some(ch) = chars.next() {
                        if ch == '\\' {
                            if let Some(esc) = chars.next() {
                                match esc {
                                    'n' => out.push('\n'),
                                    't' => out.push('\t'),
                                    other => out.push(other),
                                }
                            }
                        } else if ch == q {
                            if !out.trim().is_empty() {
                                return Some(out);
                            }
                            break;
                        } else {
                            out.push(ch);
                        }
                    }
                }
            }
            cursor = &cursor[pos + quote_variants.len()..];
        }
    }
    None
}

fn extract_attachment_references(command: &str, body_excerpt: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |item: String| {
        let cleaned = item
            .trim()
            .trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | ',' | ';'));
        if !cleaned.is_empty() && !out.iter().any(|existing| existing == cleaned) {
            out.push(cleaned.to_string());
        }
    };

    for flag in ["-F ", "--form ", "--upload-file ", "-T "] {
        let mut cursor = command;
        while let Some(pos) = cursor.find(flag) {
            let rest = cursor[pos + flag.len()..].trim_start();
            if let Some(arg) = parse_shell_argument_prefix(rest) {
                if let Some((_, rhs)) = arg.split_once("=@") {
                    let path_part = rhs.split(';').next().unwrap_or(rhs);
                    push_unique(path_part.to_string());
                } else if !arg.contains('=') {
                    push_unique(arg);
                }
            }
            cursor = &cursor[pos + flag.len()..];
        }
    }

    for source in [Some(command), body_excerpt].into_iter().flatten() {
        for raw_tok in source.split(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '(' | ')' | '<' | '>' | '`')
        }) {
            let rhs = if !raw_tok.contains("://") {
                raw_tok.split_once('=').map_or(raw_tok, |(_, r)| r)
            } else {
                raw_tok
            };
            let candidate = rhs.split(';').next().unwrap_or(rhs).trim_start_matches('@');
            let lower = candidate.to_ascii_lowercase();
            if lower.ends_with(".png")
                || lower.ends_with(".jpg")
                || lower.ends_with(".jpeg")
                || lower.ends_with(".webp")
                || lower.ends_with(".gif")
                || lower.ends_with(".pdf")
            {
                push_unique(candidate.to_string());
            }
        }
    }
    out.truncate(8);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote_url(host: &str, path: &str) -> String {
        format!("{HTTPS_SCHEME}{host}{path}")
    }

    #[test]
    fn detects_outbound_issue_creation_and_extracts_title_body_and_attachments() {
        let endpoint = remote_url("tracker.example.org", "/acme/project/-/issues");
        let cmd = format!(
            r###"curl -sS -X POST "{endpoint}" -H "Authorization: Bearer $TOKEN" -d '{{"title":"【BUG】导出面板按钮无响应","body":"## 现象\n点击导出后无下载\n![shot](/-/imgs/issues/1/demo.png)"}}'"###
        );
        let preview = detect_outbound_submission_command(&cmd).expect("should detect issue POST");
        assert_eq!(preview.kind, OutboundSubmissionKind::IssueSubmit);
        assert_eq!(preview.kind.approval_key(), "outbound:issue_submit");
        assert_eq!(preview.target, endpoint);
        assert_eq!(preview.method.as_deref(), Some("POST"));
        assert_eq!(preview.title.as_deref(), Some("【BUG】导出面板按钮无响应"));
        assert_eq!(
            preview.title_utf8_bytes,
            Some("【BUG】导出面板按钮无响应".len())
        );
        assert!(preview
            .body_excerpt
            .as_deref()
            .unwrap_or("")
            .contains("点击导出后无下载"));
        assert!(preview.attachments.iter().any(|a| a.ends_with("demo.png")));
    }

    #[test]
    fn detects_gh_cli_and_python_outbound_mutations_while_allowing_reads_and_localhost() {
        let gh_create = r#"gh issue create --repo org/repo --title "Fix crash on startup" --body "Stack trace attached""#;
        let p1 = detect_outbound_submission_command(gh_create).expect("gh issue create");
        assert_eq!(p1.kind, OutboundSubmissionKind::IssueSubmit);
        assert_eq!(p1.title.as_deref(), Some("Fix crash on startup"));
        assert_eq!(p1.body_excerpt.as_deref(), Some("Stack trace attached"));

        let upload_ep = remote_url("tracker.example.org", "/org/repo/-/imgs");
        let upload = format!(r#"curl -F "file=@/tmp/shot1.png" {upload_ep}"#);
        let p2 = detect_outbound_submission_command(&upload).expect("asset upload");
        assert_eq!(p2.kind, OutboundSubmissionKind::AssetUpload);
        assert_eq!(p2.attachments, vec!["/tmp/shot1.png".to_string()]);

        let py_ep = remote_url("api.example.org", "/repos/a/b/issues");
        let py_post = format!(
            r#"python3 -c 'import urllib.request; req = urllib.request.Request("{py_ep}", data=b"{{}}", method="POST")'"#
        );
        let p3 = detect_outbound_submission_command(&py_post).expect("python urllib POST");
        assert_eq!(p3.kind, OutboundSubmissionKind::IssueSubmit);

        let ps_post = format!(
            r#"pwsh -Command 'Invoke-RestMethod -Method Post -Uri "{py_ep}" -Body "{{\"title\":\"PS Issue\"}}"'"#
        );
        let p4 = detect_outbound_submission_command(&ps_post).expect("powershell POST");
        assert_eq!(p4.kind, OutboundSubmissionKind::IssueSubmit);

        let tmp = tempfile::tempdir().unwrap();
        let script_path = tmp.path().join("submit_issues.py");
        std::fs::write(
            &script_path,
            format!(
                "from urllib.request import Request, urlopen\nreq = Request(\"{py_ep}\", data=b'{{\"title\":\"Scripted Issue\",\"body\":\"Detail\"}}')\n"
            ),
        )
        .unwrap();
        let script_cmd = format!("python {}", script_path.display());
        let p5 = detect_outbound_submission_command(&script_cmd).expect("local script issue POST");
        assert_eq!(p5.kind, OutboundSubmissionKind::IssueSubmit);
        assert_eq!(p5.title.as_deref(), Some("Scripted Issue"));

        let existing_ep = remote_url("api.example.org", "/org/repo/-/issues/131");
        let python_heredoc = format!(
            "python3 - <<'PY'\nimport json, urllib.request\ntitle = \"修复导出\"\nbody = \"\"\"## 现象\n导出为空\n\"\"\"\nreq = urllib.request.Request(\"{existing_ep}\", data=json.dumps({{\"title\": title, \"body\": body}}).encode(), method=\"POST\")\nurllib.request.urlopen(req)\nPY"
        );
        let p6 = detect_outbound_submission_command(&python_heredoc)
            .expect("python heredoc issue update");
        assert_eq!(p6.kind, OutboundSubmissionKind::IssueEdit);
        assert_eq!(p6.target, existing_ep);
        assert_eq!(p6.title.as_deref(), Some("修复导出"));
        assert!(p6
            .body_excerpt
            .as_deref()
            .unwrap_or("")
            .contains("导出为空"));
        assert!(!p6
            .body_excerpt
            .as_deref()
            .unwrap_or("")
            .contains("import json"));

        let read_ep = remote_url("tracker.example.org", "/org/repo/-/issues?state=open");
        let local_ip_ep = format!("{HTTP_SCHEME}127.0.0.1:8787/api/test");
        let local_host_ep = format!("{HTTP_SCHEME}localhost:3000/v1/chat");
        for benign in [
            "gh issue list --state open".to_string(),
            "gh pr view 62".to_string(),
            "gh api repos/org/repo/issues".to_string(),
            format!("curl -sL {read_ep}"),
            format!("curl -X POST {local_ip_ep} -d '{{}}'"),
            format!("curl -X POST {local_host_ep} -d '{{}}'"),
            "cargo test --workspace".to_string(),
        ] {
            assert!(
                detect_outbound_submission_command(&benign).is_none(),
                "expected None for benign command: {benign}"
            );
        }
    }
}
