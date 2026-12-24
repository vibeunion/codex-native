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
    const PREFIXES: &[(&[u8], usize, &[u8])] = &[
        (b"github_pat_", 16, b"github_pat_[REDACTED]"),
        (b"sk-ant-", 14, b"sk-ant-[REDACTED]"),
        (b"sk-proj-", 14, b"sk-proj-[REDACTED]"),
        (b"sk-", 16, b"sk-[REDACTED]"),
        (b"ghp_", 16, b"ghp_[REDACTED]"),
        (b"gho_", 16, b"gho_[REDACTED]"),
        (b"ghu_", 16, b"ghu_[REDACTED]"),
        (b"ghs_", 16, b"ghs_[REDACTED]"),
        (b"ghr_", 16, b"ghr_[REDACTED]"),
        (b"xoxb-", 14, b"xoxb-[REDACTED]"),
        (b"xoxp-", 14, b"xoxp-[REDACTED]"),
        (b"gsk_", 16, b"gsk_[REDACTED]"),
        (b"hf_", 16, b"hf_[REDACTED]"),
        (b"pplx-", 16, b"pplx-[REDACTED]"),
        (b"AIza", 28, b"AIza[REDACTED]"),
    ];

    // Operate purely on byte slices so scanning never slices `&str` at an unverified boundary.
    let bytes = input.as_bytes();
    let mut out = Vec::<u8>::with_capacity(bytes.len());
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
                out.extend_from_slice(&bytes[last_copied..i]);
                out.extend_from_slice(&bytes[i..i + 4]);
                out.extend_from_slice(b"[REDACTED]");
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
                if !bytes[j..].starts_with(b"[REDACTED") {
                    let tok_start = j;
                    while j < bytes.len() && is_bearer_token_char(bytes[j]) {
                        j += 1;
                    }
                    if j - tok_start >= 16 {
                        out.extend_from_slice(&bytes[last_copied..i + 6]);
                        out.extend_from_slice(b" [REDACTED]");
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
                if i + plen < bytes.len() && &bytes[i..i + plen] == prefix {
                    if bytes[i + plen..].starts_with(b"[REDACTED") {
                        break;
                    }
                    let mut j = i + plen;
                    while j < bytes.len() && is_token_char(bytes[j]) {
                        j += 1;
                    }
                    if j - (i + plen) >= min_tail {
                        out.extend_from_slice(&bytes[last_copied..i]);
                        out.extend_from_slice(replacement);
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
        out.extend_from_slice(&bytes[last_copied..]);
        // Only valid ASCII token spans were replaced, so `out` remains valid UTF-8.
        let text = String::from_utf8(out)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        (text, count)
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
    let mut out = String::with_capacity(line.len());
    let mut count = 0usize;
    let mut cursor = line;

    while let Some(pos) = cursor.find(['=', ':']) {
        let sep_char = cursor.as_bytes()[pos] as char;
        let lhs = &cursor[..pos];
        let key_candidate = lhs
            .rsplit(['{', ',', ';', '(', ' '])
            .find(|seg| !seg.trim().is_empty())
            .unwrap_or(lhs);

        if !is_sensitive_key_name(key_candidate) {
            out.push_str(&cursor[..pos + 1]);
            cursor = &cursor[pos + 1..];
            continue;
        }

        let rhs = &cursor[pos + 1..];
        let ws_len = rhs.len() - rhs.trim_start().len();
        let val_part = &rhs[ws_len..];
        if val_part.is_empty()
            || val_part.starts_with("[REDACTED")
            || val_part.starts_with("\"[REDACTED")
            || val_part.starts_with("'[REDACTED")
            || val_part.starts_with('$')
        {
            out.push_str(&cursor[..pos + 1 + ws_len]);
            cursor = val_part;
            continue;
        }

        let first = val_part.as_bytes()[0];
        if first == b'"' || first == b'\'' {
            let quote = first as char;
            if let Some(end_rel) = val_part[1..].find(quote) {
                let inner = &val_part[1..1 + end_rel];
                if inner.trim().len() >= 6 && !inner.contains("[REDACTED") {
                    out.push_str(&cursor[..pos + 1 + ws_len]);
                    out.push(quote);
                    out.push_str("[REDACTED]");
                    out.push(quote);
                    count += 1;
                    cursor = &val_part[1 + end_rel + 1..];
                    continue;
                }
                out.push_str(&cursor[..pos + 1 + ws_len + 1 + end_rel + 1]);
                cursor = &val_part[1 + end_rel + 1..];
                continue;
            }
            out.push_str(&cursor[..pos + 1 + ws_len]);
            cursor = val_part;
            continue;
        }

        // Unquoted `.env` / YAML value (ignore `key:value` without space to avoid URLs/ports)
        if sep_char == ':' && ws_len == 0 {
            out.push_str(&cursor[..pos + 1]);
            cursor = rhs;
            continue;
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
            out.push_str(&cursor[..pos + 1 + ws_len + val_end]);
            cursor = &val_part[val_end..];
            continue;
        }

        out.push_str(&cursor[..pos + 1 + ws_len]);
        out.push_str("[REDACTED]");
        count += 1;
        cursor = &val_part[val_end..];
    }

    if count == 0 {
        (line.to_string(), 0)
    } else {
        out.push_str(cursor);
        (out, count)
    }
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
        let header_end = after_begin[5..]
            .find("-----")
            .map(|rel| 5 + rel + 5)
            .unwrap_or(0);
        let header = if header_end > 10 && header_end <= 80 {
            &after_begin[..header_end]
        } else {
            ""
        };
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

/// Builds a readable, filesystem-safe filename for exporting `session` (e.g. `fix-auth-a1b2c3d4.html`).
pub fn build_session_export_filename(session: &Session, ext: &str) -> String {
    let clean_ext = ext.trim().trim_start_matches('.');
    let slug = if session.title.chars().any(|c| c.is_ascii_alphanumeric()) {
        cnx_protocol::util::slugify(&session.title)
    } else {
        String::new()
    };
    let short_id: String = session
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(12)
        .collect();
    let id_part = if short_id.is_empty() {
        "session"
    } else {
        short_id.as_str()
    };
    if slug.is_empty() {
        format!("{id_part}.{clean_ext}")
    } else {
        let capped_slug: String = slug.chars().take(48).collect();
        let trimmed_slug = capped_slug.trim_matches('-');
        if trimmed_slug.is_empty() {
            format!("{id_part}.{clean_ext}")
        } else {
            format!("{trimmed_slug}-{id_part}.{clean_ext}")
        }
    }
}

/// Renders an already-redacted `session` to Markdown without running secret redaction again.
pub fn render_session_markdown(session: &Session) -> String {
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

/// Redacts secrets once and exports `session` to Markdown along with the redaction count.
pub fn export_session_markdown_with_count(session: &Session) -> (String, usize) {
    let (redacted, count) = redact_session_for_sharing(session);
    (render_session_markdown(&redacted), count)
}

pub fn export_session_markdown(session: &Session) -> String {
    export_session_markdown_with_count(session).0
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

fn is_safe_link_url(url: &str) -> bool {
    let trimmed = url.trim().to_ascii_lowercase();
    trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with('#')
}

fn render_inline_markdown(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    let mut rest = input;

    while !rest.is_empty() {
        // Inline code: `...`
        if let Some(after_tick) = rest.strip_prefix('`') {
            if let Some(end) = after_tick.find('`') {
                out.push_str("<code>");
                out.push_str(&escape_html(&after_tick[..end]));
                out.push_str("</code>");
                rest = &after_tick[end + 1..];
                continue;
            }
        }
        // Strong: **...**
        if let Some(after_open) = rest.strip_prefix("**") {
            if let Some(end) = after_open.find("**") {
                if end > 0 {
                    out.push_str("<strong>");
                    out.push_str(&render_inline_markdown(&after_open[..end]));
                    out.push_str("</strong>");
                    rest = &after_open[end + 2..];
                    continue;
                }
            }
        }
        // Emphasis: *...*
        if rest.starts_with('*') && !rest.starts_with("**") {
            let after_open = &rest[1..];
            if let Some(end) = after_open.find('*') {
                if end > 0 && !after_open.starts_with(' ') {
                    out.push_str("<em>");
                    out.push_str(&render_inline_markdown(&after_open[..end]));
                    out.push_str("</em>");
                    rest = &after_open[end + 1..];
                    continue;
                }
            }
        }
        // Link: [label](url)
        if let Some(after_bracket) = rest.strip_prefix('[') {
            if let Some(mid) = after_bracket.find("](") {
                let label = &after_bracket[..mid];
                let after_mid = &after_bracket[mid + 2..];
                if let Some(end_paren) = after_mid.find(')') {
                    let url = after_mid[..end_paren].trim();
                    if is_safe_link_url(url) {
                        out.push_str("<a href=\"");
                        out.push_str(&escape_html(url));
                        out.push_str("\" target=\"_blank\" rel=\"noopener noreferrer\">");
                        out.push_str(&render_inline_markdown(label));
                        out.push_str("</a>");
                    } else {
                        out.push_str(&escape_html(&rest[..1 + mid + 2 + end_paren + 1]));
                    }
                    rest = &after_mid[end_paren + 1..];
                    continue;
                }
            }
        }
        // Copy one character with HTML escaping.
        let ch = rest.chars().next().unwrap();
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
        rest = &rest[ch.len_utf8()..];
    }

    out
}

fn split_table_row(line: &str) -> Vec<&str> {
    let trimmed = line.trim().trim_matches('|');
    trimmed.split('|').map(str::trim).collect()
}

fn is_table_separator(line: &str) -> bool {
    let cells = split_table_row(line);
    !cells.is_empty()
        && cells.iter().all(|c| {
            let s = c.trim_matches(':');
            !s.is_empty() && s.bytes().all(|b| b == b'-')
        })
}

fn render_code_block(lang: &str, code: &str) -> String {
    let safe_lang = escape_html(lang.trim());
    let lang_badge = if safe_lang.is_empty() {
        String::new()
    } else {
        format!("<span class=\"code-lang\">{safe_lang}</span>")
    };
    format!(
        "<div class=\"code-wrap\"><div class=\"code-bar\">{lang_badge}<button type=\"button\" class=\"copy-btn\" onclick=\"copyCode(this)\">Copy</button></div><pre><code>{}</code></pre></div>",
        escape_html(code)
    )
}

/// Renders Markdown into safe, semantic HTML with strict escaping of raw HTML and unsafe URLs.
fn render_markdown_to_html(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut html = String::with_capacity(content.len() + 64);
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();

        // Fenced code block
        if let Some(after) = trimmed.strip_prefix("```") {
            let lang = after.trim();
            let mut code_lines = Vec::new();
            i += 1;
            while i < lines.len() {
                if lines[i].trim().starts_with("```") {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            html.push_str(&render_code_block(lang, &code_lines.join("\n")));
            continue;
        }

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Horizontal rule
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            html.push_str("<hr />");
            i += 1;
            continue;
        }

        // Headings
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            let text = trimmed[hashes + 1..].trim();
            html.push_str(&format!(
                "<h{hashes}>{}</h{hashes}>",
                render_inline_markdown(text)
            ));
            i += 1;
            continue;
        }

        // GFM Table
        if trimmed.contains('|')
            && i + 1 < lines.len()
            && lines[i + 1].trim().contains('|')
            && is_table_separator(lines[i + 1])
        {
            let headers = split_table_row(trimmed);
            html.push_str("<div class=\"table-wrap\"><table><thead><tr>");
            for h in &headers {
                html.push_str(&format!("<th>{}</th>", render_inline_markdown(h)));
            }
            html.push_str("</tr></thead><tbody>");
            i += 2;
            while i < lines.len() {
                let row_line = lines[i].trim();
                if row_line.is_empty() || !row_line.contains('|') {
                    break;
                }
                let cells = split_table_row(row_line);
                html.push_str("<tr>");
                for col in 0..headers.len() {
                    let cell = cells.get(col).copied().unwrap_or("");
                    html.push_str(&format!("<td>{}</td>", render_inline_markdown(cell)));
                }
                html.push_str("</tr>");
                i += 1;
            }
            html.push_str("</tbody></table></div>");
            continue;
        }

        // Blockquote
        if trimmed.starts_with("> ") || trimmed == ">" {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim();
                if let Some(q) = qt.strip_prefix("> ") {
                    quote_lines.push(render_inline_markdown(q));
                    i += 1;
                } else if qt == ">" {
                    quote_lines.push(String::new());
                    i += 1;
                } else {
                    break;
                }
            }
            html.push_str("<blockquote>");
            html.push_str(&quote_lines.join("<br />"));
            html.push_str("</blockquote>");
            continue;
        }

        // Unordered / Task list
        if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
            html.push_str("<ul>");
            while i < lines.len() {
                let lt = lines[i].trim();
                if let Some(rest) = lt
                    .strip_prefix("- [x] ")
                    .or_else(|| lt.strip_prefix("- [X] "))
                    .or_else(|| lt.strip_prefix("* [x] "))
                    .or_else(|| lt.strip_prefix("* [X] "))
                {
                    html.push_str(&format!(
                        "<li class=\"task\"><input type=\"checkbox\" checked disabled /> {}</li>",
                        render_inline_markdown(rest.trim())
                    ));
                    i += 1;
                } else if let Some(rest) = lt
                    .strip_prefix("- [ ] ")
                    .or_else(|| lt.strip_prefix("* [ ] "))
                {
                    html.push_str(&format!(
                        "<li class=\"task\"><input type=\"checkbox\" disabled /> {}</li>",
                        render_inline_markdown(rest.trim())
                    ));
                    i += 1;
                } else if let Some(rest) = lt.strip_prefix("- ").or_else(|| lt.strip_prefix("* ")) {
                    html.push_str(&format!("<li>{}</li>", render_inline_markdown(rest.trim())));
                    i += 1;
                } else {
                    break;
                }
            }
            html.push_str("</ul>");
            continue;
        }

        // Ordered list
        if let Some((num, _)) = trimmed.split_once(". ") {
            if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                html.push_str("<ol>");
                while i < lines.len() {
                    let lt = lines[i].trim();
                    if let Some((n, rest)) = lt.split_once(". ") {
                        if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
                            html.push_str(&format!(
                                "<li>{}</li>",
                                render_inline_markdown(rest.trim())
                            ));
                            i += 1;
                            continue;
                        }
                    }
                    break;
                }
                html.push_str("</ol>");
                continue;
            }
        }

        // Paragraph (preserve soft line breaks inside a paragraph block)
        let mut para_lines = Vec::new();
        while i < lines.len() {
            let pt = lines[i].trim();
            if pt.is_empty()
                || pt.starts_with("```")
                || pt.starts_with("> ")
                || pt.starts_with("- ")
                || pt.starts_with("* ")
                || pt == "---"
                || pt == "***"
                || pt == "___"
            {
                break;
            }
            let h = pt.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&h) && pt.as_bytes().get(h) == Some(&b' ') {
                break;
            }
            if pt.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1]) {
                break;
            }
            para_lines.push(render_inline_markdown(lines[i].trim_end()));
            i += 1;
        }
        if !para_lines.is_empty() {
            html.push_str("<p>");
            html.push_str(&para_lines.join("<br />"));
            html.push_str("</p>");
        }
    }

    html
}

/// Renders an already-redacted `session` into a standalone offline HTML report without re-running
/// secret redaction.
pub fn render_session_html(session: &Session) -> String {
    let title = escape_html(&session.title);
    let session_id = escape_html(&session.id);
    let mut body = String::new();
    let mut has_details = false;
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
                has_details = true;
                body.push_str("<details><summary>Reasoning</summary><pre>");
                body.push_str(&escape_html(reasoning.trim()));
                body.push_str("</pre></details>");
            }
        }
        if !msg.content.trim().is_empty() {
            body.push_str("<div class=\"msg-body\">");
            body.push_str(&render_markdown_to_html(msg.content.trim()));
            body.push_str("</div>");
        }
        if let Some(calls) = &msg.tool_calls {
            for tc in calls {
                has_details = true;
                body.push_str(&format!(
                    "<details class=\"tool-card\"><summary>Tool Call: {}</summary><pre>{}</pre></details>",
                    escape_html(&tc.name),
                    escape_html(&tc.arguments.to_string())
                ));
            }
        }
        if let Some(tr) = &msg.tool_result {
            has_details = true;
            let status = if tr.is_error { "error" } else { "ok" };
            body.push_str(&format!(
                "<details class=\"tool-card\"><summary>Tool Result: {} ({status})</summary><pre>{}</pre></details>",
                escape_html(&tr.name),
                escape_html(&tr.output)
            ));
        }
        body.push_str("</article>\n");
    }

    let toggle_btn = if has_details {
        "<button type=\"button\" class=\"meta-btn\" onclick=\"toggleAllDetails(this)\">Expand all tools</button>"
    } else {
        ""
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>{title} — Codex Session</title>
<style>
:root {{ color-scheme: light dark; --bg: #f8fafc; --fg: #0f172a; --card: #ffffff; --border: #e2e8f0; --muted: #64748b; --user: #eef2ff; --tool: #f1f5f9; --code-bg: #0f172a; --code-fg: #e2e8f0; --link: #2563eb; }}
@media (prefers-color-scheme: dark) {{ :root {{ --bg: #0f172a; --fg: #e2e8f0; --card: #1e293b; --border: #334155; --muted: #94a3b8; --user: #1e1b4b; --tool: #0f172a; --code-bg: #020617; --code-fg: #e2e8f0; --link: #60a5fa; }} }}
* {{ box-sizing: border-box; }}
body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Hiragino Sans GB", sans-serif; background: var(--bg); color: var(--fg); max-width: 960px; margin: 2rem auto; padding: 0 1.25rem 3rem; line-height: 1.65; }}
header.doc-head {{ border-bottom: 1px solid var(--border); padding-bottom: 1rem; margin-bottom: 1.5rem; display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 0.75rem; }}
header.doc-head h1 {{ margin: 0; font-size: 1.5rem; }}
.meta-row {{ display: flex; align-items: center; gap: 0.75rem; flex-wrap: wrap; }}
.meta {{ color: var(--muted); font-size: 0.85rem; }}
.meta-btn, .copy-btn {{ font: inherit; font-size: 0.75rem; padding: 0.25rem 0.6rem; border-radius: 6px; border: 1px solid var(--border); background: var(--card); color: var(--fg); cursor: pointer; }}
.meta-btn:hover, .copy-btn:hover {{ opacity: 0.85; }}
.msg {{ background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 1rem 1.25rem; margin-bottom: 1rem; }}
.role-user {{ background: var(--user); }}
.msg-role {{ font-size: 0.72rem; font-weight: 700; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted); margin-bottom: 0.45rem; }}
.msg-body {{ overflow-wrap: anywhere; }}
.msg-body p {{ margin: 0.5rem 0; }}
.msg-body p:first-child {{ margin-top: 0; }}
.msg-body p:last-child {{ margin-bottom: 0; }}
.msg-body h1, .msg-body h2, .msg-body h3, .msg-body h4 {{ margin: 1rem 0 0.4rem; line-height: 1.3; }}
.msg-body ul, .msg-body ol {{ margin: 0.5rem 0; padding-left: 1.4rem; }}
.msg-body li.task {{ list-style: none; margin-left: -1.1rem; }}
.msg-body blockquote {{ margin: 0.6rem 0; padding: 0.35rem 0.85rem; border-left: 3px solid var(--border); color: var(--muted); }}
.msg-body code {{ font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 0.88em; background: var(--tool); padding: 0.1rem 0.35rem; border-radius: 4px; }}
.msg-body a {{ color: var(--link); }}
.msg-body hr {{ border: 0; border-top: 1px solid var(--border); margin: 1rem 0; }}
.code-wrap {{ margin: 0.7rem 0; border-radius: 8px; overflow: hidden; border: 1px solid var(--border); background: var(--code-bg); color: var(--code-fg); }}
.code-bar {{ display: flex; align-items: center; justify-content: space-between; padding: 0.3rem 0.65rem; background: rgba(255,255,255,0.06); font-size: 0.75rem; }}
.code-lang {{ color: #94a3b8; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }}
.code-bar .copy-btn {{ background: rgba(255,255,255,0.1); border-color: rgba(255,255,255,0.2); color: #f8fafc; }}
.code-wrap pre {{ margin: 0; padding: 0.75rem 0.9rem; overflow-x: auto; font-size: 0.84rem; }}
.code-wrap pre code {{ background: transparent; padding: 0; color: inherit; }}
.table-wrap {{ overflow-x: auto; margin: 0.75rem 0; }}
table {{ border-collapse: collapse; width: 100%; font-size: 0.9rem; }}
th, td {{ border: 1px solid var(--border); padding: 0.45rem 0.65rem; text-align: left; vertical-align: top; }}
th {{ background: var(--tool); font-weight: 600; }}
details.tool-card, details {{ margin-top: 0.6rem; background: var(--tool); border: 1px solid var(--border); border-radius: 6px; padding: 0.45rem 0.75rem; }}
summary {{ cursor: pointer; font-weight: 600; font-size: 0.875rem; }}
details pre {{ white-space: pre-wrap; overflow-x: auto; font-size: 0.82rem; margin: 0.5rem 0 0; }}
</style>
</head>
<body>
<header class="doc-head">
  <h1>{title}</h1>
  <div class="meta-row">
    <span class="meta">Session ID: <code>{session_id}</code></span>
    {toggle_btn}
  </div>
</header>
{body}
<script>
function copyCode(btn) {{
  var pre = btn.closest('.code-wrap').querySelector('pre');
  if (!pre || !navigator.clipboard) return;
  navigator.clipboard.writeText(pre.innerText).then(function() {{
    var orig = btn.textContent;
    btn.textContent = 'Copied';
    setTimeout(function() {{ btn.textContent = orig; }}, 1200);
  }});
}}
function toggleAllDetails(btn) {{
  var nodes = document.querySelectorAll('details');
  var expand = false;
  nodes.forEach(function(d) {{ if (!d.open) expand = true; }});
  nodes.forEach(function(d) {{ d.open = expand; }});
  btn.textContent = expand ? 'Collapse all tools' : 'Expand all tools';
}}
</script>
</body>
</html>
"#
    )
}

/// Runs an export or redaction job behind a panic boundary.
///
/// Export code processes untrusted transcript text and must never terminate the GUI
/// process. Under `panic = "unwind"`, any panic is converted into a user-visible error.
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

/// Redacts secrets once and exports `session` to a standalone HTML report along with the count.
pub fn export_session_html_with_count(session: &Session) -> (String, usize) {
    let (redacted, count) = redact_session_for_sharing(session);
    (render_session_html(&redacted), count)
}

pub fn export_session_html(session: &Session) -> String {
    export_session_html_with_count(session).0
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
    fn redacts_multiple_kv_secrets_on_one_line() {
        let line = r#"{"api_key": "first_secret_123", "client_secret": "second_secret_456"}"#;
        let (redacted, count) = redact_secrets_in_text(line);
        assert_eq!(count, 2);
        assert!(!redacted.contains("first_secret_123"));
        assert!(!redacted.contains("second_secret_456"));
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
            "\u{feff}纯中文消息没有任何 ASCII 分隔符，模拟长对话内容。",
            "Mix 中英 emoji 🚀🔥 and combining e\u{301} accents — 测试边界。",
            "العربية والрусский 文本与 JSON {\"api_key\": \"super_secret_value_123\"}",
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
    fn redaction_and_html_export_handle_multibyte_text_without_panicking() {
        let mut session = Session::new("s-zh", "检测委托单：中文标题 sk-1234567890abcdefghijkl");
        session
            .messages
            .push(Message::user("请确认：你是要修改这两处文字，还是按标注给截图添加操作说明？🚀 陕西思瑞电子科技有限公司的检测委托单，包含批次号、文件名、状态、提交人、页码与字段信息。"));
        session.messages.push(Message::assistant(
            "已解析出 51 条字段记录，将拆成 39 条器件明细。读取时遇到 BOM 导致的首列名识别问题，已处理；数据内容未改动。\nAuthorization: Bearer secret_bearer_token_987654321\nTruncated: sk-123",
        ));

        let (redacted, count) = redact_secrets_in_text("中文中文中文中文中文中文中文🚀");
        assert_eq!(count, 0);
        assert_eq!(redacted, "中文中文中文中文中文中文中文🚀");

        let (html, session_redactions) = export_session_html_with_count(&session);
        assert!(session_redactions >= 2);
        assert!(html.contains("陕西思瑞电子科技有限公司"));
        assert!(!html.contains("secret_bearer_token_987654321"));
        assert!(!html.contains("1234567890abcdefghijkl"));
        let (md, md_redactions) = export_session_markdown_with_count(&session);
        assert_eq!(md_redactions, session_redactions);
        assert!(md.contains("陕西思瑞电子科技有限公司"));
    }

    #[test]
    fn export_html_renders_markdown_and_blocks_xss() {
        let mut session = Session::new("s-md", "Report");
        session.messages.push(Message::assistant(
            "# Heading\n\n**Bold** and `inline`\n\n- item 1\n- [x] done\n\n| Col A | Col B |\n| --- | --- |\n| 1 | 2 |\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n\n[Safe](https://example.com) and [Evil](javascript:alert(1))\n\n<script>alert(1)</script>",
        ));
        let html = render_session_html(&session);
        assert!(html.contains("<h1>Heading</h1>"));
        assert!(html.contains("<strong>Bold</strong>"));
        assert!(html.contains("<code>inline</code>"));
        assert!(html.contains("<li>item 1</li>"));
        assert!(html.contains("checked disabled"));
        assert!(html.contains("<th>Col A</th>"));
        assert!(html.contains("<span class=\"code-lang\">rust</span>"));
        assert!(html.contains("href=\"https://example.com\""));
        assert!(!html.contains("href=\"javascript:"));
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    }

    #[test]
    fn builds_readable_export_filenames() {
        let s1 = Session::new("abcdef1234567890", "Fix Auth Pipeline");
        assert_eq!(
            build_session_export_filename(&s1, "html"),
            "fix-auth-pipeline-abcdef123456.html"
        );
        let s2 = Session::new("zh-id-1", "中文标题测试");
        assert_eq!(build_session_export_filename(&s2, ".html"), "zh-id-1.html");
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

        let (md, md_count) = export_session_markdown_with_count(&session);
        let (html, html_count) = export_session_html_with_count(&session);
        assert_eq!(md_count, count);
        assert_eq!(html_count, count);
        for out in [&md, &html] {
            assert!(!out.contains("1234567890abcdefghijkl"));
            assert!(!out.contains("secret_bearer_token_987654321"));
            assert!(!out.contains("top_secret_value_xyz"));
            assert!(!out.contains("99887766554433221100"));
        }
    }
}
