//! Non-interactive CLI execution, JSON Schema output validation, and structured AI code review.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewSeverity {
    P0,
    P1,
    #[default]
    P2,
    Nit,
}

impl ReviewSeverity {
    pub const fn label(self) -> &'static str {
        match self {
            Self::P0 => "P0",
            Self::P1 => "P1",
            Self::P2 => "P2",
            Self::Nit => "Nit",
        }
    }

    pub fn from_str_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "p0" | "critical" | "blocker" | "high" => Self::P0,
            "p1" | "major" | "warning" | "medium" => Self::P1,
            "nit" | "minor" | "info" | "style" => Self::Nit,
            _ => Self::P2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiReviewFinding {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub severity: ReviewSeverity,
    pub file: String,
    #[serde(default = "default_line_one")]
    pub line: usize,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub suggestion: String,
    #[serde(default)]
    pub dismissed: bool,
}

fn default_line_one() -> usize {
    1
}

/// Builds a review prompt asking the agent to return structured JSON findings.
pub fn build_structured_review_prompt(diff: &str) -> String {
    const MAX_DIFF_CHARS: usize = 45_000;
    let total = diff.chars().count();
    let clipped = if total > MAX_DIFF_CHARS {
        let head: String = diff.chars().take(MAX_DIFF_CHARS).collect();
        format!("{head}\n\n... [truncated {total} -> {MAX_DIFF_CHARS} chars]")
    } else {
        diff.to_string()
    };
    format!(
        "Perform a rigorous code review of the diff below.\n\
         Return a JSON object (in a ```json code block) with schema:\n\
         {{\"findings\": [{{\"severity\": \"P0|P1|P2|Nit\", \"file\": \"path/to/file\", \"line\": 12, \"title\": \"Short title\", \"body\": \"Why this is an issue\", \"suggestion\": \"Concrete fix\"}}]}}\n\
         Use exact repository-relative file paths and positive 1-based line numbers from the new side of the diff.\n\
         If there are no issues, return {{\"findings\": []}}.\n\n\
         ```diff\n{clipped}\n```"
    )
}

fn extract_json_candidates(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = raw;
    while let Some(start) = rest.find("```json") {
        let after = &rest[start + 7..];
        if let Some(end) = after.find("```") {
            out.push(after[..end].trim());
            rest = &after[end + 3..];
        } else {
            break;
        }
    }
    if out.is_empty() {
        let trimmed = raw.trim();
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            out.push(trimmed);
        } else if let (Some(a), Some(b)) = (raw.find('{'), raw.rfind('}')) {
            if b > a {
                out.push(raw[a..=b].trim());
            }
        } else if let (Some(a), Some(b)) = (raw.find('['), raw.rfind(']')) {
            if b > a {
                out.push(raw[a..=b].trim());
            }
        }
    }
    out
}

/// Parses structured AI code review findings from raw markdown/JSON output.
pub fn parse_ai_review_findings(raw: &str) -> Vec<AiReviewFinding> {
    for candidate in extract_json_candidates(raw) {
        let Ok(val) = serde_json::from_str::<Value>(candidate) else {
            continue;
        };
        let arr_opt = val
            .as_array()
            .cloned()
            .or_else(|| val.get("findings").and_then(Value::as_array).cloned());
        let Some(arr) = arr_opt else {
            continue;
        };
        let mut parsed = Vec::new();
        for (idx, item) in arr.into_iter().enumerate() {
            let file = item
                .get("file")
                .or_else(|| item.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            if file.is_empty() && title.is_empty() {
                continue;
            }
            let sev_raw = item
                .get("severity")
                .and_then(Value::as_str)
                .unwrap_or("p2");
            let line = item
                .get("line")
                .and_then(Value::as_u64)
                .map(|n| (n as usize).max(1))
                .unwrap_or(1);
            let body = item
                .get("body")
                .or_else(|| item.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let suggestion = item
                .get("suggestion")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("finding-{}", idx + 1));
            parsed.push(AiReviewFinding {
                id,
                severity: ReviewSeverity::from_str_loose(sev_raw),
                file,
                line,
                title: if title.is_empty() {
                    body.chars().take(64).collect()
                } else {
                    title
                },
                body,
                suggestion,
                dismissed: false,
            });
        }
        if !parsed.is_empty() || candidate.contains("findings") {
            return parsed;
        }
    }
    Vec::new()
}

/// Collects a git diff in `workspace` against `base` (or working tree / `--cached`).
pub fn collect_git_diff_for_review(
    workspace: &Path,
    base: Option<&str>,
    staged: bool,
) -> Result<String> {
    let mut args = vec!["diff".to_string()];
    if staged {
        args.push("--cached".into());
    } else if let Some(b) = base.map(str::trim).filter(|s| !s.is_empty()) {
        args.push(format!("{b}...HEAD"));
    }
    let output = std::process::Command::new("git")
        .args(&args)
        .current_dir(workspace)
        .output()
        .context("Failed to execute git diff")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("git diff failed: {}", stderr.trim());
    }
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    if text.trim().is_empty() && base.is_none() && !staged {
        // Fallback to staged diff if working tree is clean
        let cached = std::process::Command::new("git")
            .args(["diff", "--cached"])
            .current_dir(workspace)
            .output()
            .context("Failed to execute git diff --cached")?;
        if cached.status.success() {
            text = String::from_utf8_lossy(&cached.stdout).to_string();
        }
    }
    Ok(text)
}

/// Validates a JSON value against a practical JSON Schema subset (`type`, `required`, `properties`, `items`, `enum`, `additionalProperties`).
pub fn validate_json_against_schema(value: &Value, schema: &Value) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    validate_node("$", value, schema, &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn json_type_matches(expected: &str, value: &Value) -> bool {
    match expected {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn validate_node(path: &str, value: &Value, schema: &Value, errors: &mut Vec<String>) {
    if let Some(expected_type) = schema.get("type") {
        let valid = match expected_type {
            Value::String(s) => json_type_matches(s, value),
            Value::Array(arr) => arr
                .iter()
                .filter_map(Value::as_str)
                .any(|t| json_type_matches(t, value)),
            _ => true,
        };
        if !valid {
            errors.push(format!("{path}: type mismatch (expected {expected_type})"));
            return;
        }
    }
    if let Some(enum_vals) = schema.get("enum").and_then(Value::as_array) {
        if !enum_vals.iter().any(|candidate| candidate == value) {
            errors.push(format!("{path}: value not in schema enum"));
        }
    }
    if let Some(obj) = value.as_object() {
        if let Some(req) = schema.get("required").and_then(Value::as_array) {
            for key in req.iter().filter_map(Value::as_str) {
                if !obj.contains_key(key) {
                    errors.push(format!("{path}: missing required key '{key}'"));
                }
            }
        }
        let props = schema.get("properties").and_then(Value::as_object);
        let forbid_additional = schema
            .get("additionalProperties")
            .and_then(Value::as_bool)
            == Some(false);
        for (k, v) in obj {
            if let Some(prop_schema) = props.and_then(|p| p.get(k)) {
                validate_node(&format!("{path}.{k}"), v, prop_schema, errors);
            } else if forbid_additional {
                errors.push(format!("{path}: unexpected additional property '{k}'"));
            }
        }
    }
    if let Some(arr) = value.as_array() {
        if let Some(item_schema) = schema.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                validate_node(&format!("{path}[{idx}]"), item, item_schema, errors);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadlessCommand {
    Exec { prompt: String },
    Review { base: Option<String>, staged: bool, post_pr_comment: Option<u64> },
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
}

/// Parses `codex-exec` CLI arguments supporting `exec`/`review`, `--json`, `--output-schema`, `--base`, `--staged`, `--cwd`, etc.
pub fn parse_headless_args<I: IntoIterator<Item = String>>(args: I) -> Result<HeadlessArgs> {
    let mut raw: Vec<String> = args.into_iter().collect();
    if raw.is_empty() {
        bail!("Usage: codex-exec [review --base main | \"<prompt>\"] [--json] [--output-schema <file>] [--cwd <dir>]");
    }

    let mut is_review = false;
    if raw.first().map(String::as_str) == Some("review") {
        is_review = true;
        raw.remove(0);
    } else if raw.first().map(String::as_str) == Some("exec") {
        raw.remove(0);
    }

    let mut cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut model = None;
    let mut api_base = None;
    let mut api_key = None;
    let mut json = false;
    let mut output_schema = None;
    let mut sandbox = "workspace_write".to_string();
    let mut max_turns = 15usize;
    let mut base = None;
    let mut staged = false;
    let mut post_pr_comment = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < raw.len() {
        let arg = &raw[i];
        match arg.as_str() {
            "--json" => json = true,
            "--staged" => staged = true,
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
                    .context("--max-turns must be an integer")?
                    .max(1);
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

    let command = if is_review {
        HeadlessCommand::Review {
            base,
            staged,
            post_pr_comment,
        }
    } else {
        let prompt = positional.join(" ").trim().to_string();
        if prompt.is_empty() {
            bail!("Missing task prompt for headless execution");
        }
        HeadlessCommand::Exec { prompt }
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_review_and_exec_cli_flags() {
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
        assert!(validate_json_against_schema(&json!({"ok": true, "items": ["a"]}), &schema).is_ok());
        assert!(validate_json_against_schema(&json!({"ok": "yes"}), &schema).is_err());
        assert!(
            validate_json_against_schema(&json!({"ok": true, "items": [], "extra": 1}), &schema)
                .is_err()
        );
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
}
