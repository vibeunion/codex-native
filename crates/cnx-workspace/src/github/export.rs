use anyhow::{Context as _, Result};
use cnx_protocol::{Role, Session};
use serde::{Deserialize, Serialize};

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_bearer_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'~' | b'+' | b'/' | b'=')
}

fn redact_prefixed_tokens(input: &str) -> (String, usize) {
    const PREFIXES: &[(&str, usize, &str)] = &[
        ("github_pat_", 16, "github_pat_[REDACTED]"),
        ("sk-ant-", 14, "sk-ant-[REDACTED]"),
        ("sk-proj-", 14, "sk-proj-[REDACTED]"),
        ("sk-", 16, "sk-[REDACTED]"),
        ("ghp_", 16, "ghp_[REDACTED]"),
        ("gho_", 16, "gho_[REDACTED]"),
        ("ghu_", 16, "ghu_[REDACTED]"),
        ("ghs_", 16, "ghs_[REDACTED]"),
        ("ghr_", 16, "ghr_[REDACTED]"),
        ("xoxb-", 14, "xoxb-[REDACTED]"),
        ("xoxp-", 14, "xoxp-[REDACTED]"),
        ("gsk_", 16, "gsk_[REDACTED]"),
        ("hf_", 16, "hf_[REDACTED]"),
        ("pplx-", 16, "pplx-[REDACTED]"),
        ("AIza", 28, "AIza[REDACTED]"),
    ];

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut i = 0usize;
    let mut last_copied = 0usize;

    while i < bytes.len() {
        let at_boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if at_boundary {
            // Check AWS Access Key ID: AKIA / ASIA + 16 uppercase alphanumeric chars
            if i + 20 <= bytes.len()
                && (&bytes[i..i + 4] == b"AKIA" || &bytes[i..i + 4] == b"ASIA")
                && bytes[i + 4..i + 20]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && (i + 20 == bytes.len() || !is_token_char(bytes[i + 20]))
            {
                out.push_str(&input[last_copied..i]);
                out.push_str(&input[i..i + 4]);
                out.push_str("[REDACTED]");
                count += 1;
                i += 20;
                last_copied = i;
                continue;
            }

            // Check Bearer <token>. Byte-index checks only: `i` walks bytes and may
            // sit inside a multi-byte UTF-8 character, so never slice `input` here.
            if i + 7 < bytes.len()
                && bytes[i..i + 6].eq_ignore_ascii_case(b"bearer")
                && bytes[i + 6].is_ascii_whitespace()
            {
                let mut j = i + 6;
                while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    j += 1;
                }
                if !input[j..].starts_with("[REDACTED") {
                    let tok_start = j;
                    while j < bytes.len() && is_bearer_token_char(bytes[j]) {
                        j += 1;
                    }
                    if j - tok_start >= 16 {
                        out.push_str(&input[last_copied..i + 6]);
                        out.push_str(" [REDACTED]");
                        count += 1;
                        i = j;
                        last_copied = i;
                        continue;
                    }
                }
            }

            // Check known API token prefixes
            let mut matched_prefix = false;
            for &(prefix, min_tail, replacement) in PREFIXES {
                let plen = prefix.len();
                if i + plen < bytes.len() && &bytes[i..i + plen] == prefix.as_bytes() {
                    if input[i + plen..].starts_with("[REDACTED") {
                        break;
                    }
                    let mut j = i + plen;
                    while j < bytes.len() && is_token_char(bytes[j]) {
                        j += 1;
                    }
                    if j - (i + plen) >= min_tail {
                        out.push_str(&input[last_copied..i]);
                        out.push_str(replacement);
                        count += 1;
                        i = j;
                        last_copied = i;
                        matched_prefix = true;
                        break;
                    }
                }
            }
            if matched_prefix {
                continue;
            }
        }
        i += 1;
    }

    if last_copied == 0 {
        (input.to_string(), 0)
    } else {
        out.push_str(&input[last_copied..]);
        (out, count)
    }
}

fn is_sensitive_key_name(raw_key: &str) -> bool {
    let trimmed = raw_key
        .trim()
        .trim_start_matches("export ")
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`')
        .trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return false;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return false;
    }
    let upper = trimmed.to_ascii_uppercase();
    const SUFFIXES: &[&str] = &[
        "_API_KEY",
        "API_KEY",
        "APIKEY",
        "_SECRET",
        "CLIENT_SECRET",
        "APP_SECRET",
        "_TOKEN",
        "ACCESS_TOKEN",
        "AUTH_TOKEN",
        "REFRESH_TOKEN",
        "_PASSWORD",
        "PASSWORD",
        "PASSWD",
        "PRIVATE_KEY",
        "SECRET_KEY",
    ];
    SUFFIXES.iter().any(|s| upper == *s || upper.ends_with(s))
}

fn redact_kv_secrets_line(line: &str) -> (String, usize) {
    // Match `KEY=value` or `"api_key": "value"` / `api_key: value`
    let sep_pos = line.find('=').or_else(|| line.find(':'));
    let Some(pos) = sep_pos else {
        return (line.to_string(), 0);
    };
    let lhs = &line[..pos];
    // Extract last key token on LHS (supports `export OPENAI_API_KEY=...` and `{"api_key": "..."}`)
    let key_candidate = lhs
        .rsplit(['{', ',', ';', '(', ' '])
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or(lhs);
    if !is_sensitive_key_name(key_candidate) {
        return (line.to_string(), 0);
    }

    let sep_char = line.as_bytes()[pos] as char;
    let rhs = &line[pos + 1..];
    let ws_len = rhs.len() - rhs.trim_start().len();
    let val_part = &rhs[ws_len..];
    if val_part.is_empty()
        || val_part.starts_with("[REDACTED")
        || val_part.starts_with("\"[REDACTED")
        || val_part.starts_with("'[REDACTED")
        || val_part.starts_with('$')
    {
        return (line.to_string(), 0);
    }

    // Quoted value ("..." or '...')
    let first = val_part.as_bytes()[0];
    if first == b'"' || first == b'\'' {
        let quote = first as char;
        if let Some(end_rel) = val_part[1..].find(quote) {
            let inner = &val_part[1..1 + end_rel];
            if inner.trim().len() >= 6 && !inner.contains("[REDACTED") {
                let mut rebuilt = String::with_capacity(line.len());
                rebuilt.push_str(&line[..pos + 1 + ws_len]);
                rebuilt.push(quote);
                rebuilt.push_str("[REDACTED]");
                rebuilt.push(quote);
                rebuilt.push_str(&val_part[1 + end_rel + 1..]);
                return (rebuilt, 1);
            }
        }
        return (line.to_string(), 0);
    }

    // Unquoted `.env` / YAML value (mostly on `=` or `: ` lines)
    if sep_char == ':' && ws_len == 0 {
        return (line.to_string(), 0);
    }
    let val_end = val_part
        .find(|c: char| c.is_whitespace() || matches!(c, ',' | '}' | ';'))
        .unwrap_or(val_part.len());
    let raw_val = &val_part[..val_end];
    if raw_val.len() < 6
        || matches!(
            raw_val.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "none" | "undefined" | "<your_api_key>" | "changeme"
        )
    {
        return (line.to_string(), 0);
    }
    let mut rebuilt = String::with_capacity(line.len());
    rebuilt.push_str(&line[..pos + 1 + ws_len]);
    rebuilt.push_str("[REDACTED]");
    rebuilt.push_str(&val_part[val_end..]);
    (rebuilt, 1)
}

/// Automatically scrubs API keys, GitHub PATs, AWS keys, Bearer tokens, PEM private keys,
/// and `.env` / config `*_KEY` / `*_SECRET` / `*_TOKEN` / `*_PASSWORD` values from text.
pub fn redact_secrets_in_text(input: &str) -> (String, usize) {
    if input.is_empty() {
        return (String::new(), 0);
    }
    let mut total = 0usize;

    // 1. Scrub PEM Private Key blocks first
    let mut after_pem = String::with_capacity(input.len());
    let mut cursor = input;
    while let Some(begin_idx) = cursor.find("-----BEGIN ") {
        let after_begin = &cursor[begin_idx..];
        let header_end = after_begin.find("-----").map(|_| {
            after_begin[5..]
                .find("-----")
                .map(|rel| 5 + rel + 5)
                .unwrap_or(0)
        });
        let header = header_end
            .filter(|&e| e > 10 && e <= 80)
            .map(|e| &after_begin[..e])
            .unwrap_or("");
        if header.contains("PRIVATE KEY-----") {
            after_pem.push_str(&cursor[..begin_idx]);
            after_pem.push_str("[REDACTED_PRIVATE_KEY]");
            total += 1;
            if let Some(end_marker) = after_begin.find("-----END ") {
                let tail = &after_begin[end_marker..];
                if let Some(close_rel) = tail[9..].find("-----") {
                    cursor = &tail[9 + close_rel + 5..];
                    continue;
                }
            }
            cursor = "";
            break;
        } else {
            after_pem.push_str(&cursor[..begin_idx + 11]);
            cursor = &cursor[begin_idx + 11..];
        }
    }
    after_pem.push_str(cursor);

    // 2. Scrub prefixed tokens & Bearer headers
    let (after_tokens, tok_count) = redact_prefixed_tokens(&after_pem);
    total += tok_count;

    // 3. Scrub `.env` / config / JSON sensitive key-value assignments line by line
    let mut final_out = String::with_capacity(after_tokens.len());
    for (idx, line) in after_tokens.split('\n').enumerate() {
        if idx > 0 {
            final_out.push('\n');
        }
        let (clean_line, c) = redact_kv_secrets_line(line);
        total += c;
        final_out.push_str(&clean_line);
    }

    (final_out, total)
}

fn redact_json_value(val: &mut serde_json::Value) -> usize {
    match val {
        serde_json::Value::String(s) => {
            let (clean, c) = redact_secrets_in_text(s);
            if c > 0 {
                *s = clean;
            }
            c
        }
        serde_json::Value::Array(arr) => arr.iter_mut().map(redact_json_value).sum(),
        serde_json::Value::Object(map) => {
            let mut count = 0usize;
            for (k, v) in map.iter_mut() {
                if is_sensitive_key_name(k) {
                    if let serde_json::Value::String(s) = v {
                        if !s.trim().is_empty() && !s.starts_with("[REDACTED") {
                            *s = "[REDACTED]".to_string();
                            count += 1;
                            continue;
                        }
                    }
                }
                count += redact_json_value(v);
            }
            count
        }
        _ => 0,
    }
}

/// Returns a deep-redacted clone of `session` safe for HTML/Markdown export and Gist sharing,
/// along with the total count of scrubbed credentials.
pub fn redact_session_for_sharing(session: &Session) -> (Session, usize) {
    let mut cloned = session.clone();
    let mut total = 0usize;

    let (clean_title, c) = redact_secrets_in_text(&cloned.title);
    cloned.title = clean_title;
    total += c;

    for msg in &mut cloned.messages {
        let (clean_content, c1) = redact_secrets_in_text(&msg.content);
        msg.content = clean_content;
        total += c1;

        if let Some(ref mut reasoning) = msg.reasoning {
            let (clean_r, c2) = redact_secrets_in_text(reasoning);
            *reasoning = clean_r;
            total += c2;
        }
        if let Some(ref mut calls) = msg.tool_calls {
            for tc in calls {
                total += redact_json_value(&mut tc.arguments);
            }
        }
        if let Some(ref mut tr) = msg.tool_result {
            let (clean_out, c3) = redact_secrets_in_text(&tr.output);
            tr.output = clean_out;
            total += c3;
        }
    }

    (cloned, total)
}

pub fn export_session_markdown(session: &Session) -> String {
    let (redacted, _) = redact_session_for_sharing(session);
    let session = &redacted;
    let mut out = format!(
        "# {}\n\n- Session ID: `{}`\n\n---\n\n",
        session.title, session.id
    );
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
                    tc.arguments
                        .to_string()
                        .chars()
                        .take(300)
                        .collect::<String>()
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

pub fn import_session_from_json(raw: &str) -> Result<Session> {
    let mut session: Session =
        serde_json::from_str(raw).context("Invalid exported Session JSON")?;
    if session.id.trim().is_empty() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        session.id = format!("imported-{nanos}");
    }
    if session.title.trim().is_empty() {
        session.title = "Imported Thread".into();
    }
    Ok(session)
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Runs an export/redaction job behind a panic boundary.
///
/// Export code handles untrusted transcript text and must never take the GUI
/// process down. With `panic = "unwind"` builds this converts a panic into a
/// user-visible error instead of propagating to the executor/process boundary.
pub fn guard_export_panic<T>(
    label: &str,
    job: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
        Ok(result) => result,
        Err(payload) => {
            let detail = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            };
            Err(format!(
                "导出任务内部错误（{label}）：{detail} / Export job panicked ({label}): {detail}"
            ))
        }
    }
}

pub fn export_session_html(session: &Session) -> String {
    let (redacted, _) = redact_session_for_sharing(session);
    let session = &redacted;
    let title = escape_html(&session.title);
    let session_id = escape_html(&session.id);
    let mut body = String::new();
    for msg in &session.messages {
        if msg.role == Role::System {
            continue;
        }
        let (role_class, role_label) = match msg.role {
            Role::User => ("role-user", "User"),
            Role::Assistant => ("role-assistant", "Assistant"),
            Role::Tool => ("role-tool", "Tool"),
            Role::System => ("role-system", "System"),
        };
        body.push_str(&format!(
            "<article class=\"msg {role_class}\"><header class=\"msg-role\">{role_label}</header>"
        ));
        if let Some(reasoning) = &msg.reasoning {
            if !reasoning.trim().is_empty() {
                body.push_str("<details><summary>Reasoning</summary><pre>");
                body.push_str(&escape_html(reasoning.trim()));
                body.push_str("</pre></details>");
            }
        }
        if !msg.content.trim().is_empty() {
            body.push_str("<div class=\"msg-body\">");
            body.push_str(&escape_html(msg.content.trim()));
            body.push_str("</div>");
        }
        if let Some(calls) = &msg.tool_calls {
            for tc in calls {
                body.push_str(&format!(
                    "<details class=\"tool-card\"><summary>Tool Call: {}</summary><pre>{}</pre></details>",
                    escape_html(&tc.name),
                    escape_html(&tc.arguments.to_string())
                ));
            }
        }
        if let Some(tr) = &msg.tool_result {
            let status = if tr.is_error { "error" } else { "ok" };
            body.push_str(&format!(
                "<details class=\"tool-card\"><summary>Tool Result: {} ({status})</summary><pre>{}</pre></details>",
                escape_html(&tr.name),
                escape_html(&tr.output)
            ));
        }
        body.push_str("</article>\n");
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{title} — Codex Session</title>
<style>
:root {{ color-scheme: light dark; --bg: #f8fafc; --fg: #0f172a; --card: #ffffff; --border: #e2e8f0; --muted: #64748b; --user: #eef2ff; --tool: #f1f5f9; }}
@media (prefers-color-scheme: dark) {{ :root {{ --bg: #0f172a; --fg: #e2e8f0; --card: #1e293b; --border: #334155; --muted: #94a3b8; --user: #1e1b4b; --tool: #0f172a; }} }}
body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; background: var(--bg); color: var(--fg); max-width: 920px; margin: 2rem auto; padding: 0 1.25rem; line-height: 1.6; }}
header.doc-head {{ border-bottom: 1px solid var(--border); padding-bottom: 1rem; margin-bottom: 1.5rem; }}
.meta {{ color: var(--muted); font-size: 0.875rem; }}
.msg {{ background: var(--card); border: 1px solid var(--border); border-radius: 10px; padding: 1rem 1.2rem; margin-bottom: 1rem; }}
.role-user {{ background: var(--user); }}
.msg-role {{ font-size: 0.75rem; font-weight: 700; text-transform: uppercase; color: var(--muted); margin-bottom: 0.4rem; }}
.msg-body {{ white-space: pre-wrap; overflow-wrap: anywhere; }}
details.tool-card, details {{ margin-top: 0.6rem; background: var(--tool); border: 1px solid var(--border); border-radius: 6px; padding: 0.45rem 0.75rem; }}
summary {{ cursor: pointer; font-weight: 600; font-size: 0.875rem; }}
pre {{ white-space: pre-wrap; overflow-x: auto; font-size: 0.82rem; margin: 0.5rem 0 0; }}
</style>
</head>
<body>
<header class="doc-head">
  <h1>{title}</h1>
  <div class="meta">Session ID: <code>{session_id}</code></div>
</header>
{body}
</body>
</html>
"#
    )
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SessionArchiveBundle {
    pub schema_version: u32,
    pub exported_at: String,
    pub sessions: Vec<Session>,
}

pub fn export_all_sessions_archive_json(sessions: &[Session]) -> Result<String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let bundle = SessionArchiveBundle {
        schema_version: 1,
        exported_at: format!("unix:{ts}"),
        sessions: sessions.to_vec(),
    };
    serde_json::to_string_pretty(&bundle).context("Failed to serialize session archive")
}

pub fn import_sessions_archive_json(raw: &str) -> Result<Vec<Session>> {
    let bundle: SessionArchiveBundle =
        serde_json::from_str(raw).context("Invalid session archive JSON")?;
    anyhow::ensure!(
        bundle.schema_version >= 1,
        "Unsupported archive schema version"
    );
    Ok(bundle
        .sessions
        .into_iter()
        .filter(|s| !s.id.trim().is_empty())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::{Message, ToolCall, ToolResult};

    #[test]
    fn redacts_api_tokens_aws_bearer_pem_and_env_assignments() {
        let sample = concat!(
            "OPENAI_API_KEY=sk-proj-AbCdEfGhIjKlMnOpQrStUv1234\n",
            "GH: ghp_1234567890abcdefghijklmnopqrstuv\n",
            "PAT: github_pat_11ABCDEF0123456789_abcdefghijklmnop\n",
            "AWS: AKIAIOSFODNN7EXAMPLE\n",
            "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload\n",
            "DB_PASSWORD=\"super_secret_pw_2026\"\n",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAA=\n-----END OPENSSH PRIVATE KEY-----\n",
            "Normal code: let task_id = \"step_1\";\n"
        );
        let (redacted, count) = redact_secrets_in_text(sample);
        assert!(
            count >= 7,
            "expected >= 7 redactions, got {count}:\n{redacted}"
        );
        assert!(!redacted.contains("AbCdEfGhIjKlMnOpQrStUv1234"));
        assert!(!redacted.contains("1234567890abcdefghijklmnopqrstuv"));
        assert!(!redacted.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!redacted.contains("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"));
        assert!(!redacted.contains("super_secret_pw_2026"));
        assert!(!redacted.contains("b3BlbnNzaC1rZXktdjEAAAA="));
        assert!(redacted.contains("[REDACTED_PRIVATE_KEY]"));
        assert!(redacted.contains("let task_id = \"step_1\";"));
    }

    #[test]
    fn export_guard_converts_panics_to_errors() {
        let ok = super::guard_export_panic("ok", || Ok::<_, String>(7));
        assert_eq!(ok, Ok(7));
        let panicked =
            super::guard_export_panic::<()>("boom", || panic!("slice not on char boundary"));
        let err = panicked.expect_err("panic must be converted into an error");
        assert!(err.contains("boom"));
        assert!(err.contains("slice not on char boundary"));
    }

    #[test]
    fn redaction_handles_unicode_corpus_and_keeps_secrets_scrubbed() {
        let long_para = "长段落：".repeat(200);
        let corpus = [
            "纯中文消息没有任何 ASCII 分隔符，模拟长对话内容。",
            "Mix 中英 emoji 🚀🔥 and combining e\u{301} accents — 测试边界。",
            "العربية والروسский 文本与 JSON {\"api_key\": \"super_secret_value_123\"}",
            long_para.as_str(),
            "Authorization: Bearer secret_bearer_token_987654321 中文尾巴",
            "-----BEGIN PRIVATE KEY-----\n中文\n-----END PRIVATE KEY-----\n普通文本",
        ];
        for text in corpus {
            let (redacted, _) = redact_secrets_in_text(text);
            assert!(!redacted.contains("super_secret_value_123"));
            assert!(!redacted.contains("secret_bearer_token_987654321"));
        }
    }

    #[test]
    fn export_markdown_and_html_scrub_session_messages_and_tool_payloads() {
        let mut session = Session::new("s-redact", "Debug sk-1234567890abcdefghijkl leak");
        let mut assistant = Message::assistant("Checked config");
        assistant.tool_calls = Some(vec![ToolCall {
            id: "tc-1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({
                "command": "curl -H 'Authorization: Bearer secret_bearer_token_987654321' https://api.example.com",
                "client_secret": "top_secret_value_xyz"
            }),
        }]);
        let mut tool_msg = Message::user("");
        tool_msg.role = Role::Tool;
        tool_msg.tool_result = Some(ToolResult {
            tool_call_id: "tc-1".into(),
            name: "bash".into(),
            output: "STRIPE_SECRET_KEY=sk-live-99887766554433221100".into(),
            is_error: false,
            images: Vec::new(),
        });
        session.messages.push(assistant);
        session.messages.push(tool_msg);

        let (_, count) = redact_session_for_sharing(&session);
        assert!(count >= 4);

        let md = export_session_markdown(&session);
        let html = export_session_html(&session);
        for out in [&md, &html] {
            assert!(!out.contains("1234567890abcdefghijkl"));
            assert!(!out.contains("secret_bearer_token_987654321"));
            assert!(!out.contains("top_secret_value_xyz"));
            assert!(!out.contains("99887766554433221100"));
        }
    }
}
