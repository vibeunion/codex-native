use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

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
            let sev_raw = item.get("severity").and_then(Value::as_str).unwrap_or("p2");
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

fn run_git_diff_sync_bounded(
    workspace: &Path,
    args: &[&str],
    max_bytes: usize,
) -> Result<(bool, String, String)> {
    use std::io::Read;
    let mut cmd = std::process::Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.args(args)
        .current_dir(workspace)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().context("Failed to execute git diff")?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_h = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(mut p) = stdout_pipe {
            let mut buf = [0u8; 8192];
            while let Ok(n) = p.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if out.len() < max_bytes {
                    let keep = n.min(max_bytes - out.len());
                    out.extend_from_slice(&buf[..keep]);
                }
            }
        }
        out
    });
    let err_h = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(mut p) = stderr_pipe {
            let mut buf = [0u8; 4096];
            while let Ok(n) = p.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if out.len() < 64 * 1024 {
                    let keep = n.min(64 * 1024 - out.len());
                    out.extend_from_slice(&buf[..keep]);
                }
            }
        }
        out
    });
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if started.elapsed() >= std::time::Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("git diff timed out after 15s");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let stdout = String::from_utf8_lossy(&out_h.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&err_h.join().unwrap_or_default()).into_owned();
    Ok((status.success(), stdout, stderr))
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
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (ok, mut text, stderr) = run_git_diff_sync_bounded(workspace, &arg_refs, 4 * 1024 * 1024)?;
    if !ok {
        bail!("git diff failed: {}", stderr.trim());
    }
    if text.trim().is_empty() && base.is_none() && !staged {
        // Fallback to staged diff if working tree is clean
        if let Ok((true, cached_out, _)) =
            run_git_diff_sync_bounded(workspace, &["diff", "--cached"], 4 * 1024 * 1024)
        {
            text = cached_out;
        }
    }
    Ok(text)
}
