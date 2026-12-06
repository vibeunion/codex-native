use anyhow::{Context as _, Result};
use cnx_protocol::{Role, Session};
use serde::{Deserialize, Serialize};

pub fn export_session_markdown(session: &Session) -> String {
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

pub fn export_session_html(session: &Session) -> String {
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
body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; background: var(--bg); color: var(--fg); max-width: 920px; margin: 2rem auto; padding: 0 1rem; line-height: 1.55; }}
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
