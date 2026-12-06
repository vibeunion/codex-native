//! Non-interactive headless CLI runner (`codex-exec`) for local scripts and CI pipelines.

use anyhow::{bail, Context, Result};
use pi_agent_core::types::{AgentEvent, Message, Role};
use pi_agent_core::{
    parse_sandbox_and_policy, resolve_model_config_with_profile, AgentAssembler, AgentAssemblySpec,
    SandboxConfig,
};
use pi_harness::headless::{
    build_structured_review_prompt, collect_git_diff_for_review, load_image_attachment_from_path,
    parse_ai_review_findings, parse_headless_args, validate_json_against_schema, HeadlessCommand,
};
use serde_json::{json, Value};

#[tokio::main]
async fn main() -> Result<()> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = parse_headless_args(raw_args)?;

    let cfg = resolve_model_config_with_profile(
        parsed.model.clone(),
        parsed.api_base.clone(),
        parsed.api_key.clone(),
        parsed.profile.as_deref(),
    );
    let (sandbox_mode, policy) = parse_sandbox_and_policy(&parsed.sandbox);

    let (mut prompt, pr_comment_target) = match &parsed.command {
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

    if parsed.read_stdin
        || (!std::io::IsTerminal::is_terminal(&std::io::stdin()) && prompt.is_empty())
    {
        use std::io::Read;
        let mut stdin_buf = String::new();
        std::io::stdin()
            .read_to_string(&mut stdin_buf)
            .context("Failed reading prompt from stdin")?;
        let trimmed = stdin_buf.trim();
        if !trimmed.is_empty() {
            if prompt.is_empty() {
                prompt = trimmed.to_string();
            } else {
                prompt = format!("{prompt}\n\n{trimmed}");
            }
        }
        if prompt.trim().is_empty() {
            bail!("No prompt received on stdin");
        }
    }

    let mut spec = AgentAssemblySpec::new(&parsed.cwd, cfg);
    spec.max_iterations = Some(parsed.max_turns);
    spec.policy_options.profile = policy;
    if parsed.ephemeral {
        spec.policy_options.audit_log_path = None;
    }
    spec.policy_options.sandbox_config = SandboxConfig {
        mode: sandbox_mode,
        allow_network: true,
        ..Default::default()
    };
    if let Some(schema_path) = &parsed.output_schema {
        let schema_raw = std::fs::read_to_string(schema_path)
            .with_context(|| format!("Failed to read schema file {}", schema_path.display()))?;
        let schema: Value =
            serde_json::from_str(&schema_raw).context("Invalid JSON in --output-schema file")?;
        spec.output_schema = Some(schema);
    }
    let agent = AgentAssembler::assemble(spec);

    let mut first_msg = Message::user(prompt);
    if !parsed.images.is_empty() {
        let mut attachments = Vec::with_capacity(parsed.images.len());
        for img_path in &parsed.images {
            attachments.push(load_image_attachment_from_path(img_path)?);
        }
        first_msg.images = Some(attachments);
    }
    let mut messages = vec![first_msg];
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
        use tokio::io::AsyncWriteExt as _;
        let mut child = tokio::process::Command::new("gh")
            .args(["pr", "comment", &pr_num.to_string(), "--body-file", "-"])
            .current_dir(&parsed.cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Failed to execute `gh pr comment`")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(comment_body.as_bytes()).await?;
            stdin.shutdown().await?;
        }
        let out =
            tokio::time::timeout(std::time::Duration::from_secs(30), child.wait_with_output())
                .await
                .context("`gh pr comment` timed out after 30s")?
                .context("Failed waiting for `gh pr comment`")?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            bail!(
                "`gh pr comment #{pr_num}` exited with non-zero status: {}",
                stderr.trim()
            );
        }
    }

    if let Some(out_path) = &parsed.output_last_message {
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(out_path, &final_text).with_context(|| {
            format!(
                "Failed writing --output-last-message to {}",
                out_path.display()
            )
        })?;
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
