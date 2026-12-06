//! Local Record & Replay helper: distill session tool traces into reusable SKILL.md files.

use anyhow::{bail, Context, Result};
use cnx_protocol::session::Session;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedStep {
    pub index: usize,
    pub tool_name: String,
    pub summary: String,
    pub arguments_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRecording {
    pub name: String,
    pub description: String,
    pub steps: Vec<RecordedStep>,
}

/// Sanitizes an arbitrary skill name into a safe single-segment directory slug (`[a-z0-9-]`).
pub fn sanitize_skill_slug(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        let lc = ch.to_ascii_lowercase();
        if lc.is_ascii_alphanumeric() {
            slug.push(lc);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "recorded-skill".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

/// Redacts common API tokens, GitHub PATs, and inline secret env assignments before saving into a Skill.
pub fn redact_sensitive_text(input: &str) -> String {
    static RE_BEARER: OnceLock<Regex> = OnceLock::new();
    static RE_OPENAI: OnceLock<Regex> = OnceLock::new();
    static RE_GH: OnceLock<Regex> = OnceLock::new();
    static RE_ENV: OnceLock<Regex> = OnceLock::new();

    let bearer = RE_BEARER.get_or_init(|| {
        Regex::new(r"(?i)(Bearer\s+)[A-Za-z0-9._\-]{12,}").expect("valid bearer regex")
    });
    let openai =
        RE_OPENAI.get_or_init(|| Regex::new(r"\bsk-[A-Za-z0-9_\-]{16,}").expect("valid sk regex"));
    let gh = RE_GH.get_or_init(|| {
        Regex::new(r"\b(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{16,}|\bgithub_pat_[A-Za-z0-9_]{20,}")
            .expect("valid gh token regex")
    });
    let env_kv = RE_ENV.get_or_init(|| {
        Regex::new(
            r#"(?i)([A-Z0-9_]*(?:KEY|TOKEN|SECRET|PASSWORD)\s*=\s*)['"]?([^\s'"`]{6,})['"]?"#,
        )
        .expect("valid env regex")
    });

    let step1 = bearer.replace_all(input, "${1}<REDACTED>");
    let step2 = openai.replace_all(&step1, "sk-<REDACTED>");
    let step3 = gh.replace_all(&step2, "<REDACTED_GITHUB_TOKEN>");
    env_kv.replace_all(&step3, "${1}<REDACTED>").into_owned()
}

fn summarize_tool_args(tool_name: &str, args: &Value) -> String {
    let pick = |k: &str| args.get(k).and_then(Value::as_str).map(str::trim);
    let raw = match tool_name {
        "bash" => pick("command").map(|c| format!("Run command: `{c}`")),
        "read_file" | "write_file" | "edit_file" => pick("path")
            .or_else(|| pick("file_path"))
            .map(|p| format!("{tool_name} `{p}`")),
        "browser" => {
            let act = pick("action").unwrap_or("step");
            if let Some(url) = pick("url") {
                Some(format!("Browser {act} `{url}`"))
            } else if let Some(sel) = pick("selector").or_else(|| pick("ref_id")) {
                Some(format!("Browser {act} `{sel}`"))
            } else {
                Some(format!("Browser {act}"))
            }
        }
        "desktop" => {
            let act = pick("action").unwrap_or("step");
            Some(format!("Desktop {act}"))
        }
        "generate_image" => pick("prompt").map(|p| format!("Generate image: {p}")),
        _ => None,
    };

    let text = raw.unwrap_or_else(|| {
        let compact = serde_json::to_string(args).unwrap_or_else(|_| "{}".into());
        format!("{tool_name} {compact}")
    });
    let redacted = redact_sensitive_text(&text);
    if redacted.chars().count() > 140 {
        let prefix: String = redacted.chars().take(137).collect();
        format!("{prefix}...")
    } else {
        redacted
    }
}

/// Extracts ordered replayable tool-call steps from a recorded session.
pub fn extract_steps_from_session(session: &Session) -> Vec<RecordedStep> {
    let mut steps = Vec::new();
    for msg in &session.messages {
        let Some(calls) = &msg.tool_calls else {
            continue;
        };
        for call in calls {
            let pretty = serde_json::to_string_pretty(&call.arguments)
                .unwrap_or_else(|_| call.arguments.to_string());
            let redacted_json = redact_sensitive_text(&pretty);
            let clamped_json = if redacted_json.chars().count() > 600 {
                let prefix: String = redacted_json.chars().take(597).collect();
                format!("{prefix}...")
            } else {
                redacted_json
            };
            steps.push(RecordedStep {
                index: steps.len() + 1,
                tool_name: call.name.clone(),
                summary: summarize_tool_args(&call.name, &call.arguments),
                arguments_json: clamped_json,
            });
        }
    }
    steps
}

/// Renders a SkillRecording into standard SKILL.md markdown with YAML frontmatter.
pub fn render_skill_markdown(recording: &SkillRecording) -> String {
    let slug = sanitize_skill_slug(&recording.name);
    let desc = if recording.description.trim().is_empty() {
        "Recorded local workflow skill generated from an interactive session.".to_string()
    } else {
        redact_sensitive_text(recording.description.trim())
    };
    let safe_desc = desc.replace('"', "\\\"");

    let mut out = format!(
        "---\nname: {slug}\ndescription: \"{safe_desc}\"\n---\n\n# {slug}\n\n{desc}\n\n## Replay Steps\n\n"
    );

    if recording.steps.is_empty() {
        out.push_str(
            "1. Describe the goal and inspect the target workspace files before executing.\n",
        );
    } else {
        for (idx, step) in recording.steps.iter().enumerate() {
            out.push_str(&format!(
                "{}. **{}** — {}\n```json\n{}\n```\n\n",
                idx + 1,
                step.tool_name,
                step.summary,
                step.arguments_json
            ));
        }
    }

    out.push_str(
        "## Verification\n\n- Confirm expected output/files match user intent before completing.\n",
    );
    out
}

/// Saves a recorded skill under `<workspace>/.codex/skills/<slug>/SKILL.md`.
pub fn save_recorded_skill(workspace: &Path, recording: &SkillRecording) -> Result<PathBuf> {
    if !workspace.is_dir() {
        bail!(
            "Workspace directory does not exist: {}",
            workspace.display()
        );
    }
    let slug = sanitize_skill_slug(&recording.name);
    let skill_dir = workspace.join(".codex").join("skills").join(&slug);
    std::fs::create_dir_all(&skill_dir)
        .with_context(|| format!("Failed to create skill dir {}", skill_dir.display()))?;
    let skill_path = skill_dir.join("SKILL.md");
    let markdown = render_skill_markdown(recording);
    std::fs::write(&skill_path, markdown)
        .with_context(|| format!("Failed to write {}", skill_path.display()))?;
    Ok(skill_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::types::{Message, ToolCall};
    use serde_json::json;

    #[test]
    fn sanitizes_slugs_and_redacts_secrets() {
        assert_eq!(
            sanitize_skill_slug("Deploy & Smoke Test!"),
            "deploy-smoke-test"
        );
        assert_eq!(sanitize_skill_slug("..//"), "recorded-skill");

        let raw = "curl -H 'Authorization: Bearer secret_token_123456' && API_KEY=my_secret_value sk-abcdef1234567890abcdef";
        let clean = redact_sensitive_text(raw);
        assert!(!clean.contains("secret_token_123456"));
        assert!(!clean.contains("my_secret_value"));
        assert!(!clean.contains("abcdef1234567890abcdef"));
    }

    #[test]
    fn extracts_steps_renders_and_saves_skill_md() {
        let mut session = Session::new("rec-1", "Deploy check");
        let mut assistant = Message::assistant("Running steps");
        assistant.tool_calls = Some(vec![
            ToolCall {
                id: "c1".into(),
                name: "bash".into(),
                arguments: json!({ "command": "API_TOKEN=supersecret123 cargo test" }),
            },
            ToolCall {
                id: "c2".into(),
                name: "browser".into(),
                arguments: json!({ "action": "open", "url": "http://localhost:3000" }),
            },
        ]);
        session.messages.push(assistant);

        let steps = extract_steps_from_session(&session);
        assert_eq!(steps.len(), 2);
        assert!(!steps[0].summary.contains("supersecret123"));
        assert!(steps[1].summary.contains("http://localhost:3000"));

        let dir = tempfile::tempdir().unwrap();
        let saved = save_recorded_skill(
            dir.path(),
            &SkillRecording {
                name: "Smoke Test Flow".into(),
                description: "Run cargo test and inspect local dev UI".into(),
                steps,
            },
        )
        .unwrap();
        assert!(saved.ends_with(".codex/skills/smoke-test-flow/SKILL.md"));
        let content = std::fs::read_to_string(saved).unwrap();
        assert!(content.contains("name: smoke-test-flow"));
        assert!(content.contains("Browser open `http://localhost:3000`"));
    }
}
