//! Non-interactive headless CLI runner (`codex-exec`) for local scripts and CI pipelines.

use anyhow::{bail, Context, Result};
use pi_agent_core::auth::CredentialStore;
use pi_agent_core::headless::{
    build_structured_review_prompt, collect_git_diff_for_review, parse_ai_review_findings,
    parse_headless_args, validate_json_against_schema, HeadlessCommand,
};
use pi_agent_core::types::{AgentEvent, Message, ModelConfig, Role};
use pi_agent_core::{PiAgent, PolicyProfile, SandboxConfig, SandboxMode};
use serde_json::{json, Value};

fn resolve_model_config(
    model: Option<String>,
    api_base: Option<String>,
    api_key: Option<String>,
) -> ModelConfig {
    let mut cfg = ModelConfig::default();
    let store = CredentialStore::new(CredentialStore::default_path());
    if let Ok(Some(saved)) = store.load_api_key() {
        if !saved.api_key.trim().is_empty() {
            cfg.api_key = Some(saved.api_key);
        }
        if saved.api_base.is_some() {
            cfg.api_base = saved.api_base;
        }
    }
    if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
        cfg.model = m;
    }
    if let Some(b) = api_base.filter(|s| !s.trim().is_empty()) {
        cfg.api_base = Some(b);
    }
    if let Some(k) = api_key.filter(|s| !s.trim().is_empty()) {
        cfg.api_key = Some(k);
    }
    cfg
}

#[tokio::main]
async fn main() -> Result<()> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = parse_headless_args(raw_args)?;

    let cfg = resolve_model_config(parsed.model.clone(), parsed.api_base.clone(), parsed.api_key.clone());
    let policy = match parsed.sandbox.trim().to_ascii_lowercase().as_str() {
        "read_only" | "readonly" => PolicyProfile::CodexStrict,
        "danger_full_access" | "full_access" | "full" => PolicyProfile::PiUnrestricted,
        _ => PolicyProfile::PiBalanced,
    };
    let sandbox_mode = match parsed.sandbox.trim().to_ascii_lowercase().as_str() {
        "read_only" | "readonly" => SandboxMode::ReadOnly,
        "danger_full_access" | "full_access" | "full" => SandboxMode::FullAccess,
        _ => SandboxMode::WorkspaceWrite,
    };

    let (prompt, pr_comment_target) = match &parsed.command {
        HeadlessCommand::Exec { prompt } => (prompt.clone(), None),
        HeadlessCommand::Review {
            base,
            staged,
            post_pr_comment,
        } => {
            let diff = collect_git_diff_for_review(&parsed.cwd, base.as_deref(), *staged)?;
            if diff.trim().is_empty() {
                let empty = json!({ "findings": [], "summary": "No diff changes to review." });
                if parsed.json {
                    println!("{empty}");
                } else {
                    println!("No diff changes to review.");
                }
                return Ok(());
            }
            (build_structured_review_prompt(&diff), *post_pr_comment)
        }
    };

    let mut agent = PiAgent::with_profile(&parsed.cwd, cfg, policy);
    agent.max_iterations = parsed.max_turns;
    agent.sandbox_config = SandboxConfig {
        mode: sandbox_mode,
        allow_network: true,
        ..Default::default()
    };

    let mut messages = vec![Message::user(prompt)];
    let (tx, mut rx) = tokio::sync::mpsc::channel::<AgentEvent>(128);
    let emit_json = parsed.json;

    let printer = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            if emit_json {
                if let Ok(line) = serde_json::to_string(&ev) {
                    println!("{line}");
                }
            }
        }
    });

    let outcome = agent.run_turn(&mut messages, tx).await;
    let _ = printer.await;
    outcome?;

    let final_text = messages
        .iter()
        .rev()
        .find(|m| m.role == Role::Assistant && !m.content.trim().is_empty())
        .map(|m| m.content.clone())
        .unwrap_or_default();

    if let Some(schema_path) = &parsed.output_schema {
        let schema_raw = std::fs::read_to_string(schema_path)
            .with_context(|| format!("Failed to read schema file {}", schema_path.display()))?;
        let schema: Value =
            serde_json::from_str(&schema_raw).context("Invalid JSON in --output-schema file")?;
        let candidate_str = if let Some(s) = final_text.find("```json").and_then(|start| {
            let after = &final_text[start + 7..];
            after.find("```").map(|end| after[..end].trim())
        }) {
            s
        } else {
            final_text.trim()
        };
        let value: Value = serde_json::from_str(candidate_str)
            .context("Final model response is not valid JSON required by --output-schema")?;
        if let Err(errs) = validate_json_against_schema(&value, &schema) {
            bail!("Output schema validation failed: {}", errs.join("; "));
        }
    }

    if let Some(pr_num) = pr_comment_target {
        let findings = parse_ai_review_findings(&final_text);
        let comment_body = if findings.is_empty() {
            final_text.clone()
        } else {
            let mut buf = String::from("### Automated AI Code Review (`codex-exec`)\n\n");
            for f in &findings {
                buf.push_str(&format!(
                    "- **[{}]** `{}:{}` — **{}**: {}\n",
                    f.severity.label(),
                    f.file,
                    f.line,
                    f.title,
                    f.body
                ));
            }
            buf
        };
        let status = std::process::Command::new("gh")
            .args([
                "pr",
                "comment",
                &pr_num.to_string(),
                "--body",
                &comment_body,
            ])
            .current_dir(&parsed.cwd)
            .status()
            .context("Failed to execute `gh pr comment`")?;
        if !status.success() {
            bail!("`gh pr comment #{pr_num}` exited with non-zero status");
        }
    }

    if parsed.json {
        println!(
            "{}",
            json!({
                "type": "final_response",
                "text": final_text,
            })
        );
    } else {
        println!("{final_text}");
    }
    Ok(())
}
