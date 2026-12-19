//! One-click Session-to-Skill crystallization (`SKILL.md` synthesizer).
//!
//! Converts a verified coding session trajectory (user intents, tool workflow sequence,
//! shell verification commands, touched file patterns, and assistant delivery summary)
//! into a DLP-redacted, reusable `SKILL.md` file stored either globally for the user or
//! inside `<workspace>/.codex/skills/<slug>/SKILL.md` for repository team sharing.

use anyhow::{bail, Context, Result};
use cnx_policy::dlp::{redact_outbound_text, DlpConfig};
use cnx_protocol::session::Session;
use cnx_protocol::types::Role;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillSaveScope {
    PersonalGlobal,
    WorkspaceShared,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrystallizedSkillArtifact {
    pub slug: String,
    pub title: String,
    pub description: String,
    pub markdown: String,
    pub tool_chain: Vec<String>,
    pub verification_commands: Vec<String>,
    pub touched_paths: Vec<String>,
}

pub fn sanitize_crystallized_skill_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "session-workflow".into()
    } else {
        trimmed
    }
}

fn is_verification_shell_command(cmd: &str) -> bool {
    let lower = cmd.trim().to_ascii_lowercase();
    [
        "cargo test",
        "cargo check",
        "cargo clippy",
        "pnpm test",
        "pnpm check",
        "pnpm lint",
        "pnpm typecheck",
        "npm test",
        "npm run lint",
        "npm run build",
        "yarn test",
        "bun test",
        "pytest",
        "ruff check",
        "mypy",
        "go test",
        "node --check",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn yaml_single_line(raw: &str, max_chars: usize) -> String {
    let compact: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect();
    compact.replace('"', "'")
}

/// Synthesizes a DLP-redacted `SKILL.md` workflow specification from a `Session` transcript.
pub fn crystallize_session_to_skill(
    session: &Session,
    custom_name: Option<&str>,
    dlp: &DlpConfig,
) -> Result<CrystallizedSkillArtifact> {
    let user_prompts: Vec<String> = session
        .messages
        .iter()
        .filter(|m| m.role == Role::User && !m.content.trim().is_empty())
        .map(|m| redact_outbound_text(m.content.trim(), dlp).0)
        .collect();
    if user_prompts.is_empty() {
        bail!("Cannot crystallize an empty session without user instructions.");
    }

    let raw_title = custom_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let t = session.title.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("New session") {
                user_prompts[0].chars().take(48).collect()
            } else {
                t.to_string()
            }
        });
    let redacted_title = redact_outbound_text(&raw_title, dlp).0;
    let slug = sanitize_crystallized_skill_slug(&redacted_title);

    let mut tool_chain = Vec::new();
    let mut seen_tools = BTreeSet::new();
    let mut verification_commands = Vec::new();
    let mut seen_verify = BTreeSet::new();
    let mut touched_paths = Vec::new();
    let mut seen_paths = BTreeSet::new();

    for msg in &session.messages {
        if let Some(calls) = msg.tool_calls.as_ref() {
            for call in calls {
                if seen_tools.insert(call.name.clone()) {
                    tool_chain.push(call.name.clone());
                }
                if matches!(call.name.as_str(), "bash" | "exec_command") {
                    if let Some(cmd) = call
                        .arguments
                        .get("command")
                        .or_else(|| call.arguments.get("cmd"))
                        .and_then(|v| v.as_str())
                    {
                        let clean_cmd = redact_outbound_text(cmd.trim(), dlp).0;
                        if is_verification_shell_command(&clean_cmd)
                            && seen_verify.insert(clean_cmd.clone())
                            && verification_commands.len() < 8
                        {
                            verification_commands.push(clean_cmd);
                        }
                    }
                }
                for key in ["path", "file_path", "target_file"] {
                    if let Some(p) = call.arguments.get(key).and_then(|v| v.as_str()) {
                        let clean_p = redact_outbound_text(p.trim(), dlp).0;
                        if !clean_p.is_empty()
                            && seen_paths.insert(clean_p.clone())
                            && touched_paths.len() < 12
                        {
                            touched_paths.push(clean_p);
                        }
                    }
                }
            }
        }
    }

    let final_summary = session
        .messages
        .iter()
        .rev()
        .find(|m| m.role == Role::Assistant && !m.content.trim().is_empty())
        .map(|m| redact_outbound_text(m.content.trim(), dlp).0)
        .unwrap_or_else(|| "Execute the workflow steps and verify clean exit status.".into());

    let description = yaml_single_line(&user_prompts[0], 140);
    let title_clean = yaml_single_line(&redacted_title, 72);

    let mut md = String::with_capacity(2048);
    md.push_str("---\n");
    md.push_str(&format!("name: {slug}\n"));
    md.push_str(&format!("description: \"{description}\"\n"));
    md.push_str("---\n\n");
    md.push_str(&format!("# {title_clean}\n\n"));
    md.push_str("## When to Use\n");
    for (idx, prompt) in user_prompts.iter().take(3).enumerate() {
        let one_line = yaml_single_line(prompt, 180);
        md.push_str(&format!("{}. {}\n", idx + 1, one_line));
    }

    md.push_str("\n## Workflow Steps\n");
    if tool_chain.is_empty() {
        md.push_str("1. Inspect relevant project files and constraints before making edits.\n");
        md.push_str(
            "2. Apply minimal, targeted changes matching existing architecture boundaries.\n",
        );
    } else {
        md.push_str(&format!(
            "1. Follow the verified tool sequence: `{}`.\n",
            tool_chain.join("` -> `")
        ));
    }
    if !touched_paths.is_empty() {
        md.push_str("2. Primary reference paths touched in the reference run:\n");
        for p in &touched_paths {
            md.push_str(&format!("   - `{p}`\n"));
        }
    }
    let summary_preview: String = final_summary.chars().take(600).collect();
    md.push_str(&format!(
        "\n## Reference Resolution Notes\n{summary_preview}\n"
    ));

    md.push_str("\n## Verification Gate\n");
    if verification_commands.is_empty() {
        md.push_str(
            "- Run the project's standard build, lint, and test commands before finishing.\n",
        );
    } else {
        for cmd in &verification_commands {
            md.push_str(&format!("- `{cmd}`\n"));
        }
    }

    Ok(CrystallizedSkillArtifact {
        slug,
        title: title_clean,
        description,
        markdown: md,
        tool_chain,
        verification_commands,
        touched_paths,
    })
}

/// Writes a `CrystallizedSkillArtifact` to disk under either `<personal_skills_root>/<slug>/SKILL.md`
/// or `<workspace_dir>/.codex/skills/<slug>/SKILL.md`.
pub fn save_crystallized_skill(
    artifact: &CrystallizedSkillArtifact,
    scope: SkillSaveScope,
    workspace_dir: &Path,
    personal_skills_root: &Path,
) -> Result<PathBuf> {
    let base_root = match scope {
        SkillSaveScope::PersonalGlobal => personal_skills_root.to_path_buf(),
        SkillSaveScope::WorkspaceShared => workspace_dir.join(".codex").join("skills"),
    };
    let skill_dir = base_root.join(&artifact.slug);
    std::fs::create_dir_all(&skill_dir)
        .with_context(|| format!("Failed creating skill directory {}", skill_dir.display()))?;
    let target = skill_dir.join("SKILL.md");
    std::fs::write(&target, artifact.markdown.as_bytes())
        .with_context(|| format!("Failed writing {}", target.display()))?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::types::{Message, ToolCall};
    use serde_json::json;

    #[test]
    fn crystallizes_session_trajectory_redacts_secrets_and_saves_to_workspace_and_global() {
        let mut session = Session::new("s-crys-1", "Fix Database Pool Leak");
        session.messages.push(Message::user(
            "Diagnose connection leak using token sk-proj-SecretCredential9988776655443322 and run cargo test",
        ));
        let mut assistant_tc = Message::assistant("");
        assistant_tc.tool_calls = Some(vec![
            ToolCall {
                id: "c1".into(),
                name: "grep".into(),
                arguments: json!({"path": "crates/db/src/pool.rs", "pattern": "acquire"}),
            },
            ToolCall {
                id: "c2".into(),
                name: "edit_file".into(),
                arguments: json!({"path": "crates/db/src/pool.rs"}),
            },
            ToolCall {
                id: "c3".into(),
                name: "bash".into(),
                arguments: json!({"command": "cargo test -p db -- --nocapture"}),
            },
        ]);
        session.messages.push(assistant_tc);
        session.messages.push(Message::assistant(
            "Bounded idle connections and verified `cargo test -p db` passes.",
        ));

        let dlp = DlpConfig::default();
        let artifact = crystallize_session_to_skill(&session, None, &dlp).unwrap();
        assert_eq!(artifact.slug, "fix-database-pool-leak");
        assert_eq!(artifact.tool_chain, vec!["grep", "edit_file", "bash"]);
        assert_eq!(
            artifact.verification_commands,
            vec!["cargo test -p db -- --nocapture"]
        );
        assert_eq!(artifact.touched_paths, vec!["crates/db/src/pool.rs"]);
        assert!(!artifact
            .markdown
            .contains("sk-proj-SecretCredential9988776655443322"));
        assert!(artifact.markdown.contains("name: fix-database-pool-leak"));

        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("repo");
        let global = tmp.path().join("global-skills");
        std::fs::create_dir_all(&ws).unwrap();

        let ws_saved =
            save_crystallized_skill(&artifact, SkillSaveScope::WorkspaceShared, &ws, &global)
                .unwrap();
        assert_eq!(
            ws_saved,
            ws.join(".codex/skills/fix-database-pool-leak/SKILL.md")
        );
        assert!(ws_saved.is_file());

        let global_saved =
            save_crystallized_skill(&artifact, SkillSaveScope::PersonalGlobal, &ws, &global)
                .unwrap();
        assert_eq!(global_saved, global.join("fix-database-pool-leak/SKILL.md"));
        assert!(global_saved.is_file());
    }
}
