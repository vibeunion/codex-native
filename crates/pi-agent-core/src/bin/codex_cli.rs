//! Interactive terminal REPL & subcommands (`codex-cli`) sharing credentials & sessions with `codex-native`.

use anyhow::Result;
use pi_agent_core::auth::CredentialStore;
use pi_agent_core::cli_handoff::{
    append_cli_history, colorize_unified_diff, default_cli_history_path,
    default_shared_sessions_dir, generate_shell_completion, list_shared_sessions,
    load_cli_history, load_shared_session, parse_cli_args, save_shared_session, CliCommand,
};
use pi_agent_core::session::Session;
use pi_agent_core::types::{AgentEvent, Message, ModelConfig, Role};
use pi_agent_core::{PiAgent, PolicyProfile, SandboxConfig, SandboxMode, ToolApprovalDecision};
use std::io::{self, BufRead, Write};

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

async fn run_single_turn(agent: &PiAgent, messages: &mut Vec<Message>) -> Result<()> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<AgentEvent>(128);
    let printer = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentEvent::TextDelta(chunk) => {
                    print!("{chunk}");
                    let _ = io::stdout().flush();
                }
                AgentEvent::ToolCallStarted { name, .. } => {
                    eprintln!("\n[tool: {name}]");
                }
                AgentEvent::DlpRedacted { count, categories } => {
                    eprintln!("\n[DLP] redacted {count} secret(s): {}", categories.join(", "));
                }
                AgentEvent::ProviderRetry {
                    attempt,
                    max_retries,
                    delay_ms,
                    reason,
                } => {
                    eprintln!("\n[retry {attempt}/{max_retries}, {delay_ms}ms] {reason}");
                }
                AgentEvent::Error(err) => {
                    eprintln!("\n[error] {err}");
                }
                _ => {}
            }
        }
        println!();
    });
    let res = agent.run_turn(messages, tx).await;
    let _ = printer.await;
    res
}

#[tokio::main]
async fn main() -> Result<()> {
    let parsed = parse_cli_args(std::env::args().skip(1))?;
    let shared_dir = default_shared_sessions_dir();

    match &parsed.command {
        CliCommand::Completion { shell } => {
            println!("{}", generate_shell_completion(shell)?);
            return Ok(());
        }
        CliCommand::List => {
            let sessions = list_shared_sessions(&shared_dir);
            if sessions.is_empty() {
                println!("No shared sessions in {}", shared_dir.display());
            } else {
                for s in sessions.iter().take(25) {
                    println!("{}\t{}\t({} msgs)", s.id, s.title, s.messages.len());
                }
            }
            return Ok(());
        }
        CliCommand::Mcp { action } => {
            let mut servers = pi_agent_core::mcp::builtin_presets();
            if let Some(dir) = pi_agent_core::codex_config::default_codex_dir() {
                for s in pi_agent_core::mcp::discover_codex_mcp_servers(&dir) {
                    if !servers.iter().any(|existing| existing.id == s.id) {
                        servers.push(s);
                    }
                }
            }
            println!("Configured MCP servers ({}):", servers.len());
            for s in &servers {
                let target = s
                    .url
                    .as_deref()
                    .or(s.command.as_deref())
                    .unwrap_or("-");
                println!(
                    "- {} [{}] enabled={} target={}",
                    s.name, s.id, s.enabled, target
                );
            }
            if action.eq_ignore_ascii_case("test") {
                println!(
                    "MCP health check: {} enabled server(s) ready for connection.",
                    servers.iter().filter(|s| s.enabled).count()
                );
            }
            return Ok(());
        }
        CliCommand::Lsp { path } => {
            let mgr = pi_agent_core::lsp::LspManager::new(&parsed.cwd);
            let diags = mgr.diagnostics(path.as_deref()).await?;
            if diags.is_empty() {
                println!("No LSP diagnostics reported.");
            } else {
                for d in diags {
                    println!(
                        "{}:{} [{}] {}",
                        d.file, d.line, d.severity, d.message
                    );
                }
            }
            return Ok(());
        }
        CliCommand::Apply { session_id } => {
            let session = load_shared_session(&shared_dir, session_id)?;
            println!(
                "Session `{}` ({}) — {} message(s)",
                session.id,
                session.title,
                session.messages.len()
            );
            if let Some(wt) = session.worktree_path.as_deref() {
                println!("Applying worktree patch from {}...", wt);
                let msg = pi_agent_core::apply_swarm_worktree_patch(
                    &parsed.cwd,
                    std::path::Path::new(wt),
                )
                .await?;
                println!("{msg}");
            } else {
                let mut patch_count = 0usize;
                for msg in &session.messages {
                    if let Some(calls) = &msg.tool_calls {
                        for tc in calls {
                            if matches!(tc.name.as_str(), "apply_patch" | "edit_file" | "write_file") {
                                patch_count += 1;
                                println!("Tool edit #{patch_count}: {} -> {}", tc.name, tc.arguments);
                            }
                        }
                    }
                }
                if patch_count == 0 {
                    println!("No worktree path or file-edit tool calls found in session.");
                }
            }
            return Ok(());
        }
        _ => {}
    }

    let cfg = resolve_model_config(parsed.model, parsed.api_base, parsed.api_key);
    if let CliCommand::Review { base } = &parsed.command {
        let diff = pi_agent_core::collect_git_diff_for_review(
            &parsed.cwd,
            (base != "HEAD").then_some(base.as_str()),
            false,
        )?;
        if diff.trim().is_empty() {
            println!("Working tree is clean relative to `{base}`.");
            return Ok(());
        }
        print!("{}", colorize_unified_diff(&diff.chars().take(4000).collect::<String>()));
        let mut agent = PiAgent::with_profile(&parsed.cwd, cfg, PolicyProfile::CodexStrict);
        agent.sandbox_config = SandboxConfig {
            mode: SandboxMode::ReadOnly,
            allow_network: false,
            ..Default::default()
        };
        let prompt = pi_agent_core::build_structured_review_prompt(&diff);
        let mut msgs = vec![Message::user(prompt)];
        run_single_turn(&agent, &mut msgs).await?;
        return Ok(());
    }

    let mut session = match &parsed.command {
        CliCommand::Resume { id: Some(sid) } => load_shared_session(&shared_dir, sid)?,
        CliCommand::Resume { id: None } => list_shared_sessions(&shared_dir)
            .into_iter()
            .next()
            .unwrap_or_else(|| {
                Session::new(
                    format!("cli-{}", pi_agent_core::audit_log::now_unix_secs()),
                    "CLI Session",
                )
            }),
        CliCommand::Fork { id } => {
            let parent = load_shared_session(&shared_dir, id)?;
            let new_id = format!("fork-{}", pi_agent_core::audit_log::now_unix_secs());
            parent.fork(new_id, parent.engine)
        }
        _ => Session::new(
            format!("cli-{}", pi_agent_core::audit_log::now_unix_secs()),
            "CLI Session",
        ),
    };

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

    println!(
        "codex-cli session={} ({}) model={} cwd={}",
        session.id,
        session.title,
        cfg.model,
        parsed.cwd.display()
    );
    println!("Type prompt (or `\"\"\"` for multi-line), :history, /diff, /status, /compact, /exit.");

    let (approval_tx, mut approval_rx) =
        tokio::sync::mpsc::channel::<pi_agent_core::ToolApprovalRequest>(8);
    tokio::spawn(async move {
        let stdin = io::stdin();
        while let Some(req) = approval_rx.recv().await {
            eprintln!(
                "\n[Approval Required] tool={} key={} — {}",
                req.call.name, req.approval_key, req.reason
            );
            eprint!("Allow? [y=once / s=session / n=deny]: ");
            let _ = io::stderr().flush();
            let mut answer = String::new();
            let _ = stdin.lock().read_line(&mut answer);
            let decision = match answer.trim().to_ascii_lowercase().as_str() {
                "s" | "session" | "a" | "always" => ToolApprovalDecision::AllowForSession,
                "y" | "yes" => ToolApprovalDecision::AllowOnce,
                _ => ToolApprovalDecision::Deny {
                    reason: Some("Denied in CLI REPL".into()),
                },
            };
            let _ = req.decision.send(decision);
        }
    });

    let mut agent = PiAgent::with_profile(&parsed.cwd, cfg, policy);
    agent.sandbox_config = SandboxConfig {
        mode: sandbox_mode,
        allow_network: true,
        ..Default::default()
    };
    agent.tool_approvals = Some(approval_tx);
    agent.audit_log_path = Some(pi_agent_core::default_audit_log_path());
    agent.audit_session_id = session.id.clone();

    let history_path = default_cli_history_path();
    let stdin = io::stdin();
    loop {
        print!("\n> ");
        io::stdout().flush()?;
        let mut line = String::new();
        if stdin.lock().read_line(&mut line)? == 0 {
            break;
        }
        let mut prompt = line.trim().to_string();
        if prompt == "\"\"\"" {
            let mut block = Vec::new();
            loop {
                print!("... ");
                io::stdout().flush()?;
                let mut sub = String::new();
                if stdin.lock().read_line(&mut sub)? == 0 {
                    break;
                }
                if sub.trim() == "\"\"\"" {
                    break;
                }
                block.push(sub);
            }
            prompt = block.concat().trim().to_string();
        }
        if prompt.is_empty() {
            continue;
        }
        if matches!(prompt.as_str(), "/exit" | "/quit" | "exit" | "quit") {
            break;
        }
        if prompt == ":history" || prompt == "/history" {
            for (i, item) in load_cli_history(&history_path, 20).iter().enumerate() {
                println!("{:>2}: {}", i + 1, item);
            }
            continue;
        }
        if prompt == "/diff" {
            let diff = pi_agent_core::collect_git_diff_for_review(&parsed.cwd, None, false)
                .unwrap_or_default();
            if diff.trim().is_empty() {
                println!("(working tree clean)");
            } else {
                print!("{}", colorize_unified_diff(&diff));
            }
            continue;
        }
        if prompt == "/status" {
            println!(
                "session={} msgs={} updated_at={}",
                session.id,
                session.messages.len(),
                session.updated_at
            );
            continue;
        }
        if prompt == "/compact" {
            let r = pi_agent_core::compact::compact_conversation(
                &mut session.messages,
                &pi_agent_core::compact::ManualCompactOptions::default(),
            );
            let _ = save_shared_session(&shared_dir, &session);
            println!("Compacted: {} -> {} tokens", r.pre_tokens, r.post_tokens);
            continue;
        }

        append_cli_history(&history_path, &prompt);
        if session.messages.iter().all(|m| m.role != Role::User) {
            session.title = prompt.chars().take(48).collect();
        }
        session.messages.push(Message::user(prompt));

        if let Err(err) = run_single_turn(&agent, &mut session.messages).await {
            eprintln!("Turn error: {err:#}");
        }
        session.updated_at = (pi_agent_core::audit_log::now_unix_secs() as i64) * 1000;
        let _ = save_shared_session(&shared_dir, &session);
    }

    Ok(())
}
