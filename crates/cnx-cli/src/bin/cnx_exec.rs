//! Non-interactive headless CLI runner (`cnx-exec`) for local scripts and CI pipelines.

#[cfg(all(target_os = "linux", not(target_env = "musl")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use anyhow::{bail, Context, Result};
use cnx_harness::headless::{
    build_structured_review_prompt, collect_git_diff_for_review, load_image_attachment_from_path,
    parse_ai_review_findings, parse_headless_args, validate_json_against_schema, HeadlessCommand,
};
use cnx_runtime::auth::CredentialStore;
use cnx_runtime::types::{AgentEvent, Message, Role};
use cnx_runtime::{
    connect_user_codex_mcp_servers, default_shared_sessions_dir, drain_scheduled_followups,
    list_shared_sessions, load_default_codex_approval_rules, load_shared_session,
    parse_sandbox_and_policy, resolve_runtime_target_with_profile, run_turn_with_failover,
    save_shared_session, AgentAssembler, AgentAssemblySpec, SandboxConfig, SandboxMode, Session,
    SkillRegistry, DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD,
};
use serde_json::{json, Value};
use std::time::Duration;

fn resolve_prior_session(target: &str) -> Result<Session> {
    let dir = default_shared_sessions_dir();
    if target.eq_ignore_ascii_case("last") || target.trim().is_empty() {
        let list = list_shared_sessions(&dir);
        let latest = list
            .first()
            .context("No saved sessions found in shared session store to resume/fork")?;
        return load_shared_session(&dir, &latest.id)
            .with_context(|| format!("Failed loading latest session `{}`", latest.id));
    }
    if let Ok(exact) = load_shared_session(&dir, target) {
        return Ok(exact);
    }
    let list = list_shared_sessions(&dir);
    if let Some(prefix_hit) = list.iter().find(|s| s.id.starts_with(target)) {
        return load_shared_session(&dir, &prefix_hit.id);
    }
    bail!("Saved session `{target}` not found in {}", dir.display())
}

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(exit_code) = cnx_runtime::maybe_run_windows_sandbox_helper_from_args() {
        std::process::exit(exit_code);
    }
    cnx_runtime::prepend_bundled_windows_coreutils_to_process_path(&[]);
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = parse_headless_args(raw_args)?;

    let mut base_session: Option<Session> = None;
    let mut is_fork = false;
    let (mut prompt, pr_comment_target) = match &parsed.command {
        HeadlessCommand::Exec { prompt } => (prompt.clone(), None),
        HeadlessCommand::Resume { target, prompt } => {
            base_session = Some(resolve_prior_session(target)?);
            (prompt.clone(), None)
        }
        HeadlessCommand::Fork { target, prompt } => {
            is_fork = true;
            base_session = Some(resolve_prior_session(target)?);
            (prompt.clone(), None)
        }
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

    // Append piped stdin to explicit prompt when non-TTY (`#67523`).
    if parsed.read_stdin || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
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
    }
    if prompt.trim().is_empty() {
        bail!("No task prompt provided (pass an explicit prompt or pipe input via stdin)");
    }

    // Retain saved model & provider on resume/fork unless explicitly overridden (`#66960`).
    let effective_model_arg = parsed.model.clone().or_else(|| {
        base_session
            .as_ref()
            .and_then(|s| s.model.clone())
            .filter(|m| !m.trim().is_empty())
    });
    let effective_base_arg = parsed.api_base.clone().or_else(|| {
        base_session
            .as_ref()
            .and_then(|s| s.model_provider.clone())
            .filter(|b| b.starts_with("http://") || b.starts_with("https://"))
    });

    let resolved_target = resolve_runtime_target_with_profile(
        effective_model_arg,
        effective_base_arg,
        parsed.api_key.clone(),
        parsed.profile.as_deref(),
    );
    let (sandbox_mode, policy) = parse_sandbox_and_policy(&parsed.sandbox);

    let mcp_manager = connect_user_codex_mcp_servers(Duration::from_secs(3)).await;
    let now_secs = cnx_runtime::audit_log::now_unix_secs();
    let mut active_session = match base_session {
        Some(prior) if is_fork => prior.fork(format!("exec-fork-{now_secs}"), prior.engine),
        Some(prior) => prior,
        None => {
            let mut s = Session::new(format!("exec-{now_secs}"), "CLI Exec");
            s.cwd = Some(parsed.cwd.to_string_lossy().into_owned());
            s
        }
    };
    active_session.model = Some(resolved_target.model_config.model.clone());
    if active_session.model_provider.is_none() {
        active_session.model_provider = resolved_target.model_config.api_base.clone();
    }
    let exec_session_id = active_session.id.clone();

    let (ws_trusted, risk_files) = cnx_runtime::is_cli_workspace_trusted(&parsed.cwd, parsed.trust);
    if !ws_trusted && !risk_files.is_empty() {
        eprintln!(
            "[trust] Skipping project-local config ({}) in untrusted workspace `{}`; pass `--trust` to enable.",
            risk_files.join(", "),
            parsed.cwd.display()
        );
    }

    let build_agent =
        |mcp_mgr: &std::sync::Arc<cnx_runtime::mcp::McpManager>| -> Result<cnx_runtime::PiAgent> {
            let mut spec =
                AgentAssemblySpec::new(&parsed.cwd, resolved_target.model_config.clone());
            spec.apply_project_codex_defaults = ws_trusted;
            spec.extra_headers = resolved_target.extra_headers.clone();
            spec.prompt_cache_key = Some(exec_session_id.clone());
            spec.max_iterations = Some(parsed.max_turns);
            spec.policy_options.profile = policy;
            spec.policy_options.workspace_trusted = ws_trusted;
            spec.policy_options.approval_rules = load_default_codex_approval_rules();
            spec.policy_options.audit_log_path =
                (!parsed.ephemeral).then(cnx_runtime::default_audit_log_path);
            spec.policy_options.audit_session_id = exec_session_id.clone();
            spec.policy_options.sandbox_config = SandboxConfig {
                mode: sandbox_mode,
                allow_network: sandbox_mode != SandboxMode::ReadOnly,
                ..Default::default()
            };
            spec.skills = Some(SkillRegistry::with_workspace_skills(&parsed.cwd));
            spec.mcp_manager = Some(std::sync::Arc::clone(mcp_mgr));
            spec.register_mcp_deferred_threshold = Some(Some(DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD));
            if let Some(schema_path) = &parsed.output_schema {
                let schema_raw = std::fs::read_to_string(schema_path).with_context(|| {
                    format!("Failed to read schema file {}", schema_path.display())
                })?;
                let schema: Value = serde_json::from_str(&schema_raw)
                    .context("Invalid JSON in --output-schema file")?;
                spec.output_schema = Some(schema);
            }
            Ok(AgentAssembler::assemble(spec))
        };

    let mut first_msg = Message::user(prompt);
    if !parsed.images.is_empty() {
        let mut attachments = Vec::with_capacity(parsed.images.len());
        for img_path in &parsed.images {
            attachments.push(load_image_attachment_from_path(img_path)?);
        }
        first_msg.images = Some(attachments);
    }
    let mut messages = std::mem::take(&mut active_session.messages);
    messages.push(first_msg);

    // Clear stale followups before starting and drain active goal follow-up turns (`#66928`).
    let _ = drain_scheduled_followups();
    let emit_json = parsed.json;
    for _followup_round in 0..=4usize {
        let agent = build_agent(&mcp_manager)?;
        let failover_opts = resolved_target.failover_options_for_client(&agent.client);
        let creds = CredentialStore::new(CredentialStore::default_path());
        let (tx, mut rx) = tokio::sync::mpsc::channel::<AgentEvent>(128);
        let printer = tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                if emit_json {
                    if let Ok(line) = serde_json::to_string(&ev) {
                        println!("{line}");
                    }
                }
            }
        });
        let (outcome, next_messages) =
            run_turn_with_failover(agent, messages, tx, creds, failover_opts).await;
        let _ = printer.await;
        outcome?;
        messages = next_messages;

        let followups = drain_scheduled_followups();
        let immediate: Vec<String> = followups
            .into_iter()
            .filter(|f| f.delay_minutes == 0 && !f.prompt.trim().is_empty())
            .map(|f| f.prompt)
            .collect();
        if immediate.is_empty() {
            break;
        }
        messages.push(Message::user(immediate.join("\n\n")));
    }

    active_session.messages = messages.clone();
    active_session.updated_at = (cnx_runtime::audit_log::now_unix_secs() as i64) * 1000;
    if !parsed.ephemeral {
        let _ = save_shared_session(&default_shared_sessions_dir(), &active_session);
    }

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
            let mut buf = String::from("### Automated AI Code Review (`cnx-exec`)\n\n");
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
                "session_id": exec_session_id,
                "text": final_text,
            })
        );
    } else {
        println!("{final_text}");
    }
    Ok(())
}
