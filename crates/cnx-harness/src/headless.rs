//! Non-interactive CLI execution, JSON Schema output validation, and structured AI code review.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

pub use cnx_workspace::review::{
    build_structured_review_prompt, collect_git_diff_for_review, parse_ai_review_findings,
    AiReviewFinding, ReviewSeverity,
};

pub use cnx_protocol::util::validate_json_against_schema;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadlessCommand {
    Exec {
        prompt: String,
    },
    Resume {
        target: String,
        prompt: String,
    },
    Fork {
        target: String,
        prompt: String,
    },
    Review {
        base: Option<String>,
        staged: bool,
        post_pr_comment: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessArgs {
    pub command: HeadlessCommand,
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub api_base: Option<String>,
    pub api_key: Option<String>,
    pub json: bool,
    pub output_schema: Option<PathBuf>,
    pub sandbox: String,
    pub max_turns: usize,
    pub images: Vec<PathBuf>,
    pub output_last_message: Option<PathBuf>,
    pub profile: Option<String>,
    pub ephemeral: bool,
    pub read_stdin: bool,
    pub trust: bool,
}

/// Reads an image file and encodes it into an `ImageAttachment` with inferred MIME type.
pub fn load_image_attachment_from_path(path: &Path) -> Result<cnx_protocol::ImageAttachment> {
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    let bytes = std::fs::read(path)
        .with_context(|| format!("Failed to read image file {}", path.display()))?;
    anyhow::ensure!(
        bytes.len() <= 20 * 1024 * 1024,
        "Image file {} exceeds 20 MB limit",
        path.display()
    );
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let mime_type = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/png",
    }
    .to_string();
    Ok(cnx_protocol::ImageAttachment {
        mime_type,
        data_base64: B64.encode(bytes),
        width: None,
        height: None,
    })
}

/// Parses `cnx-exec` CLI arguments supporting `exec`/`resume`/`fork`/`review`, `--json`, `--output-schema`, `--base`, `--staged`, `--cwd`, etc.
pub fn parse_headless_args<I: IntoIterator<Item = String>>(args: I) -> Result<HeadlessArgs> {
    let mut raw: Vec<String> = args.into_iter().collect();
    if raw.is_empty() {
        bail!("Usage: cnx-exec [review --base main | resume <id|last> [prompt] | fork <id|last> [prompt] | \"<prompt>\"] [--json] [--output-schema <file>] [--cwd <dir>]");
    }

    if raw.first().map(String::as_str) == Some("exec") {
        raw.remove(0);
    }
    let mut sub_mode = "exec";
    match raw.first().map(String::as_str) {
        Some("review") => {
            sub_mode = "review";
            raw.remove(0);
        }
        Some("resume") => {
            sub_mode = "resume";
            raw.remove(0);
        }
        Some("fork") => {
            sub_mode = "fork";
            raw.remove(0);
        }
        _ => {}
    }

    let mut cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut model = None;
    let mut api_base = None;
    let mut api_key = None;
    let mut json = false;
    let mut output_schema = None;
    let mut sandbox = "workspace_write".to_string();
    let mut max_turns = 0usize;
    let mut base = None;
    let mut staged = false;
    let mut post_pr_comment = None;
    let mut images = Vec::new();
    let mut output_last_message = None;
    let mut profile = None;
    let mut ephemeral = false;
    let mut read_stdin = false;
    let mut trust = false;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < raw.len() {
        let arg = &raw[i];
        match arg.as_str() {
            "--json" => json = true,
            "--staged" => staged = true,
            "--ephemeral" => ephemeral = true,
            "--trust" => trust = true,
            "--last" => positional.insert(0, "last".to_string()),
            "-" => read_stdin = true,
            "--cwd" | "-C" => {
                i += 1;
                cwd = PathBuf::from(raw.get(i).context("--cwd requires a path")?);
            }
            "--model" | "-m" => {
                i += 1;
                model = Some(raw.get(i).context("--model requires a value")?.clone());
            }
            "--api-base" => {
                i += 1;
                api_base = Some(raw.get(i).context("--api-base requires a URL")?.clone());
            }
            "--api-key" => {
                i += 1;
                api_key = Some(raw.get(i).context("--api-key requires a key")?.clone());
            }
            "--output-schema" => {
                i += 1;
                output_schema = Some(PathBuf::from(
                    raw.get(i).context("--output-schema requires a file path")?,
                ));
            }
            "--output-last-message" | "-o" => {
                i += 1;
                output_last_message = Some(PathBuf::from(
                    raw.get(i)
                        .context("--output-last-message requires a file path")?,
                ));
            }
            "--image" | "-i" => {
                i += 1;
                images.push(PathBuf::from(
                    raw.get(i).context("--image requires a file path")?,
                ));
            }
            "--profile" | "-p" => {
                i += 1;
                profile = Some(
                    raw.get(i)
                        .context("--profile requires a profile name")?
                        .clone(),
                );
            }
            "--sandbox" => {
                i += 1;
                sandbox = raw.get(i).context("--sandbox requires a mode")?.clone();
            }
            "--base" => {
                i += 1;
                base = Some(raw.get(i).context("--base requires a git ref")?.clone());
            }
            "--max-turns" => {
                i += 1;
                max_turns = raw
                    .get(i)
                    .context("--max-turns requires a number")?
                    .parse::<usize>()
                    .context("--max-turns must be a non-negative integer")?;
            }
            "--post-pr-comment" => {
                i += 1;
                let pr = raw
                    .get(i)
                    .context("--post-pr-comment requires a PR number")?
                    .parse::<u64>()
                    .context("PR number must be an unsigned integer")?;
                post_pr_comment = Some(pr);
            }
            other if other.starts_with("--") => {
                bail!("Unknown flag: {other}");
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }

    let command = match sub_mode {
        "review" => HeadlessCommand::Review {
            base,
            staged,
            post_pr_comment,
        },
        "resume" | "fork" => {
            let target = if positional.is_empty() {
                "last".to_string()
            } else {
                positional.remove(0)
            };
            let prompt = positional.join(" ").trim().to_string();
            if sub_mode == "resume" {
                HeadlessCommand::Resume { target, prompt }
            } else {
                HeadlessCommand::Fork { target, prompt }
            }
        }
        _ => {
            let prompt = positional.join(" ").trim().to_string();
            if prompt.is_empty() && !read_stdin {
                bail!("Missing task prompt for headless execution (pass prompt or `-` for stdin)");
            }
            HeadlessCommand::Exec { prompt }
        }
    };

    Ok(HeadlessArgs {
        command,
        cwd,
        model,
        api_base,
        api_key,
        json,
        output_schema,
        sandbox,
        max_turns,
        images,
        output_last_message,
        profile,
        ephemeral,
        read_stdin,
        trust,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_review_resume_fork_and_exec_cli_flags() {
        let exec = parse_headless_args([
            "Fix bug".into(),
            "--json".into(),
            "--output-schema".into(),
            "schema.json".into(),
            "--max-turns".into(),
            "8".into(),
        ])
        .unwrap();
        assert!(exec.json);
        assert_eq!(exec.max_turns, 8);
        assert_eq!(exec.output_schema, Some(PathBuf::from("schema.json")));
        assert_eq!(
            exec.command,
            HeadlessCommand::Exec {
                prompt: "Fix bug".into()
            }
        );

        let resumed = parse_headless_args([
            "exec".into(),
            "resume".into(),
            "sess-123".into(),
            "Continue".into(),
            "tests".into(),
        ])
        .unwrap();
        assert_eq!(
            resumed.command,
            HeadlessCommand::Resume {
                target: "sess-123".into(),
                prompt: "Continue tests".into(),
            }
        );

        let forked = parse_headless_args([
            "fork".into(),
            "--last".into(),
            "Try".into(),
            "alternative".into(),
        ])
        .unwrap();
        assert_eq!(
            forked.command,
            HeadlessCommand::Fork {
                target: "last".into(),
                prompt: "Try alternative".into(),
            }
        );

        let rev = parse_headless_args([
            "review".into(),
            "--base".into(),
            "main".into(),
            "--post-pr-comment".into(),
            "42".into(),
        ])
        .unwrap();
        assert_eq!(
            rev.command,
            HeadlessCommand::Review {
                base: Some("main".into()),
                staged: false,
                post_pr_comment: Some(42),
            }
        );
        assert_eq!(rev.max_turns, 0);
    }

    #[test]
    fn validates_json_against_schema_subset() {
        let schema = json!({
            "type": "object",
            "required": ["ok", "items"],
            "additionalProperties": false,
            "properties": {
                "ok": { "type": "boolean" },
                "items": {
                    "type": "array",
                    "items": { "type": "string" }
                }
            }
        });
        assert!(
            validate_json_against_schema(&json!({"ok": true, "items": ["a"]}), &schema).is_ok()
        );
        assert!(validate_json_against_schema(&json!({"ok": "yes"}), &schema).is_err());
        assert!(validate_json_against_schema(
            &json!({"ok": true, "items": [], "extra": 1}),
            &schema
        )
        .is_err());
    }

    #[test]
    fn parses_fenced_ai_review_findings_cleanly() {
        let raw = "Summary looks fine overall.\n```json\n{\"findings\":[{\"severity\":\"P0\",\"file\":\"src/main.rs\",\"line\":42,\"title\":\"Panic on empty\",\"body\":\"unwrap fails\",\"suggestion\":\"use ?\"}]}\n```";
        let list = parse_ai_review_findings(raw);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].severity, ReviewSeverity::P0);
        assert_eq!(list[0].file, "src/main.rs");
        assert_eq!(list[0].line, 42);
    }

    #[test]
    fn parses_stdin_image_profile_and_output_last_message_flags() {
        let parsed = parse_headless_args(
            [
                "-",
                "-i",
                "screenshot.png",
                "--output-last-message",
                "out.txt",
                "--profile",
                "fast-dev",
                "--ephemeral",
                "--trust",
            ]
            .map(str::to_string),
        )
        .unwrap();
        assert!(parsed.read_stdin);
        assert!(parsed.ephemeral);
        assert!(parsed.trust);
        assert_eq!(parsed.images, vec![PathBuf::from("screenshot.png")]);
        assert_eq!(parsed.output_last_message, Some(PathBuf::from("out.txt")));
        assert_eq!(parsed.profile.as_deref(), Some("fast-dev"));
        assert_eq!(
            parsed.command,
            HeadlessCommand::Exec {
                prompt: String::new()
            }
        );
    }
}
