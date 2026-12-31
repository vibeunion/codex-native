//! Interactive terminal REPL & subcommands (`cnx-cli`) sharing credentials & sessions with `codex-native`.

#[cfg(all(target_os = "linux", not(target_env = "musl")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use anyhow::Result;
use cnx_runtime::auth::CredentialStore;
use cnx_runtime::cli_handoff::{
    append_cli_history, colorize_unified_diff, default_cli_history_path,
    default_shared_sessions_dir, generate_shell_completion, list_shared_sessions, load_cli_history,
    load_shared_session, parse_cli_args, save_shared_session, CliCommand,
};
use cnx_runtime::session::Session;
use cnx_runtime::types::{AgentEvent, Message, Role};
use cnx_runtime::{
    connect_user_codex_mcp_servers, load_default_codex_approval_rules, parse_sandbox_and_policy,
    resolve_runtime_target_with_profile, run_turn_with_failover, AgentAssembler, AgentAssemblySpec,
    PiAgent, PolicyProfile, ResolvedRuntimeTarget, SandboxConfig, SandboxMode, SkillRegistry,
    ToolApprovalDecision, DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD,
};
use std::collections::HashSet;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

async fn run_single_turn_with_failover(
    agent: PiAgent,
    messages: &mut Vec<Message>,
    resolved_target: &ResolvedRuntimeTarget,
) -> Result<()> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<AgentEvent>(128);
    let printer = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            match ev {
                AgentEvent::TextDelta(chunk) => {
                    print!("{chunk}");
                    let _ = io::stdout().flush();
                }
                AgentEvent::ToolCallStarted(ev) => {
                    eprintln!("\n[tool: {}]", ev.name);
                }
                AgentEvent::ToolOutputDelta(ev) => {
                    eprint!("{}", ev.chunk);
                    let _ = io::stderr().flush();
                }
                AgentEvent::DlpRedacted(ev) => {
                    eprintln!(
                        "\n[DLP] redacted {} secret(s): {}",
                        ev.count,
                        ev.categories.join(", ")
                    );
                }
                AgentEvent::ProviderRetry(ev) => {
                    eprintln!(
                        "\n[retry {}/{}, {}ms] {}",
                        ev.attempt, ev.max_retries, ev.delay_ms, ev.reason
                    );
                }
                AgentEvent::Error(err) => {
                    eprintln!("\n[error] {err}");
                }
                _ => {}
            }
        }
        println!();
    });

    let failover = resolved_target.failover_options_for_client(&agent.client);
    let creds = CredentialStore::new(CredentialStore::default_path());
    let initial = std::mem::take(messages);
    let (res, updated) = run_turn_with_failover(agent, initial, tx, creds, failover).await;
    *messages = updated;
    let _ = printer.await;
    res
}

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(exit_code) = cnx_runtime::maybe_run_windows_sandbox_helper_from_args() {
        std::process::exit(exit_code);
    }
    if let Some(exit_code) = cnx_runtime::multicall::maybe_run_multicall_from_env() {
        std::process::exit(exit_code);
    }
    let raw_cli_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_cli_args
        .first()
        .is_some_and(|a| a == "run-due-automations" || a == "--run-due-automations")
    {
        let dry_run = raw_cli_args.iter().any(|a| a == "--dry-run");
        let count = cnx_app::desktop_state::run_due_scheduled_automations_headless(dry_run).await?;
        println!("Executed {count} due background automation(s).");
        return Ok(());
    }
    if raw_cli_args
        .first()
        .is_some_and(|a| a == "swarm-bench" || a == "--swarm-bench")
    {
        let mut cfg = cnx_runtime::SwarmBenchConfig::default();
        if raw_cli_args.iter().any(|a| a == "--worktree") {
            cfg.use_worktree_write = true;
        }
        let report = cnx_runtime::run_deterministic_swarm_stress_benchmark(cfg).await?;
        if raw_cli_args.iter().any(|a| a == "--json") {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            print!("{}", report.to_markdown());
        }
        return Ok(());
    }
    cnx_runtime::prepend_bundled_windows_coreutils_to_process_path(&[]);
    let parsed = parse_cli_args(raw_cli_args)?;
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
            let mut servers = cnx_runtime::mcp::builtin_presets();
            let codex_home = cnx_runtime::codex_config::default_codex_dir();
            for s in cnx_runtime::mcp::discover_all_mcp_servers(&parsed.cwd, codex_home.as_deref())
                .servers
            {
                if !servers
                    .iter()
                    .any(|existing| existing.id == s.id || existing.name == s.name)
                {
                    servers.push(s);
                }
            }
            if let Some(gemini_home) =
                cnx_runtime::workspace_context::user_home_dir().map(|h| h.join(".gemini"))
            {
                for s in cnx_runtime::mcp::discover_antigravity_mcp_servers(&gemini_home).servers {
                    if !servers
                        .iter()
                        .any(|existing| existing.id == s.id || existing.name == s.name)
                    {
                        servers.push(s);
                    }
                }
            }
            println!("Configured MCP servers ({}):", servers.len());
            for s in &servers {
                let target = if !s.url.trim().is_empty() {
                    s.url.as_str()
                } else if !s.command.trim().is_empty() {
                    s.command.as_str()
                } else {
                    "-"
                };
                let src = s.source.as_deref().unwrap_or("preset");
                println!(
                    "- {} [{}] source={} enabled={} target={}",
                    s.name, s.id, src, s.enabled, target
                );
            }
            if action.eq_ignore_ascii_case("test") {
                let mgr = connect_user_codex_mcp_servers(Duration::from_secs(5)).await;
                let summaries = mgr.server_summaries();
                let connected = summaries.iter().filter(|(_, _, _, ok)| *ok).count();
                let tool_total: usize = summaries.iter().map(|(_, _, cnt, _)| *cnt).sum();
                println!(
                    "MCP health check: {} enabled entry(ies), {} user MCP server(s) connected ({} tool(s)).",
                    servers.iter().filter(|s| s.enabled).count(),
                    connected,
                    tool_total
                );
            }
            return Ok(());
        }
        CliCommand::Lsp { path } => {
            let mgr = cnx_runtime::lsp::LspManager::new(&parsed.cwd);
            let diags = mgr.diagnostics(path.as_deref()).await?;
            if diags.is_empty() {
                println!("No LSP diagnostics reported.");
            } else {
                for d in diags {
                    println!("{}:{} [{}] {}", d.file, d.line, d.severity, d.message);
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
                let msg =
                    cnx_runtime::apply_swarm_worktree_patch(&parsed.cwd, std::path::Path::new(wt))
                        .await?;
                println!("{msg}");
            } else {
                let mut patch_count = 0usize;
                for msg in &session.messages {
                    if let Some(calls) = &msg.tool_calls {
                        for tc in calls {
                            if matches!(
                                tc.name.as_str(),
                                "apply_patch" | "edit_file" | "write_file"
                            ) {
                                patch_count += 1;
                                println!(
                                    "Tool edit #{patch_count}: {} -> {}",
                                    tc.name, tc.arguments
                                );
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
        CliCommand::Doctor { clean } => {
            if *clean {
                let data_dir = cnx_runtime::default_managed_data_dir().ok_or_else(|| {
                    anyhow::anyhow!(
                        "Cannot resolve managed data directory (HOME/USERPROFILE unset); refusing to clean temp directory"
                    )
                })?;
                let res = cnx_runtime::doctor::cleanup_managed_caches(&data_dir, 7)?;
                if !parsed.json {
                    println!(
                        "Cleaned {} old cache file(s), reclaimed {:.2} MB.",
                        res.removed_files,
                        res.reclaimed_bytes as f64 / (1024.0 * 1024.0)
                    );
                }
            }
            let report = cnx_runtime::doctor::run_environment_doctor(Some(&parsed.cwd), None);
            if parsed.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "{}",
                    cnx_runtime::doctor::format_doctor_markdown_localized(&report, parsed.zh)
                );
            }
            return Ok(());
        }
        _ => {}
    }

    let resolved_target =
        resolve_runtime_target_with_profile(parsed.model, parsed.api_base, parsed.api_key, None);
    let cfg = resolved_target.model_config.clone();
    let (ws_trusted, risk_files) = cnx_runtime::is_cli_workspace_trusted(&parsed.cwd, parsed.trust);
    if !ws_trusted && !risk_files.is_empty() {
        eprintln!(
            "[trust] Skipping project-local config ({}) in untrusted workspace `{}`; pass `--trust` to enable.",
            risk_files.join(", "),
            parsed.cwd.display()
        );
    }

    if let CliCommand::Review { base } = &parsed.command {
        let diff = cnx_harness::collect_git_diff_for_review(
            &parsed.cwd,
            (base != "HEAD").then_some(base.as_str()),
            false,
        )?;
        if diff.trim().is_empty() {
            println!("Working tree is clean relative to `{base}`.");
            return Ok(());
        }
        print!(
            "{}",
            colorize_unified_diff(&diff.chars().take(4000).collect::<String>())
        );
        let mut review_spec = AgentAssemblySpec::new(&parsed.cwd, cfg);
        review_spec.apply_project_codex_defaults = ws_trusted;
        review_spec.extra_headers = resolved_target.extra_headers.clone();
        review_spec.policy_options.profile = PolicyProfile::CodexStrict;
        review_spec.policy_options.workspace_trusted = ws_trusted;
        review_spec.policy_options.sandbox_config = SandboxConfig {
            mode: SandboxMode::ReadOnly,
            allow_network: false,
            ..Default::default()
        };
        review_spec.skills = Some(SkillRegistry::with_workspace_skills(&parsed.cwd));
        let agent = AgentAssembler::assemble(review_spec);
        let prompt = cnx_harness::build_structured_review_prompt(&diff);
        let mut msgs = vec![Message::user(prompt)];
        run_single_turn_with_failover(agent, &mut msgs, &resolved_target).await?;
        return Ok(());
    }

    let mut session = match &parsed.command {
        CliCommand::Resume { id: Some(sid) } => load_shared_session(&shared_dir, sid)?,
        CliCommand::Resume { id: None } => list_shared_sessions(&shared_dir)
            .into_iter()
            .next()
            .unwrap_or_else(|| {
                Session::new(
                    format!("cli-{}", cnx_runtime::audit_log::now_unix_secs()),
                    "CLI Session",
                )
            }),
        CliCommand::Fork { id } => {
            let parent = load_shared_session(&shared_dir, id)?;
            let new_id = format!("fork-{}", cnx_runtime::audit_log::now_unix_secs());
            parent.fork(new_id, parent.engine)
        }
        _ => Session::new(
            format!("cli-{}", cnx_runtime::audit_log::now_unix_secs()),
            "CLI Session",
        ),
    };

    let (sandbox_mode, policy) = parse_sandbox_and_policy(&parsed.sandbox);
    if matches!(parsed.command, CliCommand::McpServer) {
        let sb_cfg = SandboxConfig {
            mode: sandbox_mode,
            allow_network: sandbox_mode != SandboxMode::ReadOnly,
            ..Default::default()
        };
        return cnx_harness::mcp_server::run_mcp_stdio_server(parsed.cwd, cfg, sb_cfg, policy)
            .await;
    }

    println!(
        "cnx-cli session={} ({}) model={} cwd={}",
        session.id,
        session.title,
        cfg.model,
        parsed.cwd.display()
    );
    println!(
        "Type prompt (or `\"\"\"` for multi-line), :history, /diff, /status, /doctor, /cua, /compact, /exit."
    );

    let stdin_lines = Arc::new(tokio::sync::Mutex::new(
        BufReader::new(tokio::io::stdin()).lines(),
    ));
    let session_preapproved_keys = Arc::new(Mutex::new(HashSet::<String>::new()));
    let (approval_tx, mut approval_rx) =
        tokio::sync::mpsc::channel::<cnx_runtime::ToolApprovalRequest>(8);
    let approval_stdin = Arc::clone(&stdin_lines);
    let approval_keys_store = Arc::clone(&session_preapproved_keys);
    tokio::spawn(async move {
        while let Some(req) = approval_rx.recv().await {
            eprintln!(
                "\n[Approval Required] tool={} key={} — {}",
                req.call.name, req.approval_key, req.reason
            );
            eprint!("Allow? [y=once / s=session / n=deny]: ");
            let _ = io::stderr().flush();
            let answer = approval_stdin
                .lock()
                .await
                .next_line()
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
            let decision = match answer.trim().to_ascii_lowercase().as_str() {
                "s" | "session" | "a" | "always" => {
                    if let Ok(mut guard) = approval_keys_store.lock() {
                        guard.insert(req.approval_key.clone());
                    }
                    ToolApprovalDecision::AllowForSession
                }
                "y" | "yes" => ToolApprovalDecision::AllowOnce,
                _ => ToolApprovalDecision::Deny {
                    reason: Some("Denied in CLI REPL".into()),
                },
            };
            let _ = req.decision.send(decision);
        }
    });

    let mcp_manager = connect_user_codex_mcp_servers(Duration::from_secs(3)).await;
    let default_approval_rules = load_default_codex_approval_rules();
    let workspace_skills = SkillRegistry::with_workspace_skills(&parsed.cwd);
    let audit_log_path = Some(cnx_runtime::default_audit_log_path());

    let history_path = default_cli_history_path();
    loop {
        print!("\n> ");
        io::stdout().flush()?;
        let Some(line) = stdin_lines.lock().await.next_line().await? else {
            break;
        };
        let mut prompt = line.trim().to_string();
        if prompt == "\"\"\"" {
            let mut block = Vec::new();
            loop {
                print!("... ");
                io::stdout().flush()?;
                let Some(sub) = stdin_lines.lock().await.next_line().await? else {
                    break;
                };
                if sub.trim() == "\"\"\"" {
                    break;
                }
                block.push(sub);
                block.push("\n".into());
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
            let diff = cnx_harness::collect_git_diff_for_review(&parsed.cwd, None, false)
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
        if prompt == "/doctor" || prompt.starts_with("/doctor ") {
            let args_tail = prompt.strip_prefix("/doctor").unwrap_or("").trim();
            let want_json = args_tail.split_whitespace().any(|t| t == "--json") || parsed.json;
            let want_zh = args_tail.split_whitespace().any(|t| t == "--zh") || parsed.zh;
            let report = cnx_runtime::doctor::run_environment_doctor(Some(&parsed.cwd), None);
            if want_json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "{}",
                    cnx_runtime::doctor::format_doctor_markdown_localized(&report, want_zh)
                );
            }
            continue;
        }
        if prompt == "/compact" {
            let r = cnx_runtime::compact::compact_conversation(
                &mut session.messages,
                &cnx_runtime::compact::ManualCompactOptions::default(),
            );
            let _ = save_shared_session(&shared_dir, &session);
            println!("Compacted: {} -> {} tokens", r.pre_tokens, r.post_tokens);
            continue;
        }
        if prompt == "/cua" || prompt.starts_with("/cua ") {
            let raw = prompt.strip_prefix("/cua").unwrap_or("").trim();
            if raw.is_empty()
                || raw.eq_ignore_ascii_case("list")
                || raw.eq_ignore_ascii_case("help")
            {
                println!(
                    "{}",
                    cnx_runtime::format_cua_templates_catalog_markdown(parsed.zh)
                );
                continue;
            }
            if matches!(
                raw.to_ascii_lowercase().as_str(),
                "install" | "export" | "init"
            ) {
                let written = cnx_runtime::install_builtin_cua_prompts(&parsed.cwd)?;
                if written.is_empty() {
                    println!(".codex/prompts/cua-*.md already present; preserved existing files.");
                } else {
                    println!(
                        "Exported {} Cua 2.0 slash template(s) to .codex/prompts/",
                        written.len()
                    );
                }
                continue;
            }
            let (sub_tok, sub_args) = raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
            if let Some(slug) = cnx_runtime::resolve_cua_subcommand_slug(sub_tok) {
                prompt = format!("/{slug} {sub_args}").trim().to_string();
            } else {
                println!(
                    "{}",
                    cnx_runtime::format_cua_templates_catalog_markdown(parsed.zh)
                );
                continue;
            }
        }

        append_cli_history(&history_path, &prompt);
        if let Some(rest_cmd) = prompt.trim_start().strip_prefix('/') {
            let (name_tok, args) = rest_cmd
                .split_once(char::is_whitespace)
                .unwrap_or((rest_cmd, ""));
            let home = cnx_runtime::workspace_context::user_home_dir();
            let templates =
                cnx_runtime::discover_custom_prompts_with_builtins(&parsed.cwd, home.as_deref());
            if let Some(tmpl) = templates
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(name_tok.trim()))
            {
                prompt = cnx_runtime::custom_prompts::expand_prompt_template(&tmpl.body, args);
            }
        }
        if session.messages.iter().all(|m| m.role != Role::User) {
            session.title = prompt.chars().take(48).collect();
        }
        session.messages.push(Message::user(prompt));

        // All engines share the embedded Rust PiAgent execution path with
        // OAuth refresh, multi-account failover, and persisted session approvals.
        let preapproved = session_preapproved_keys
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let mut spec = AgentAssemblySpec::new(&parsed.cwd, cfg.clone());
        spec.apply_project_codex_defaults = ws_trusted;
        spec.extra_headers = resolved_target.extra_headers.clone();
        spec.prompt_cache_key = Some(session.id.clone());
        spec.policy_options.profile = policy;
        spec.policy_options.workspace_trusted = ws_trusted;
        spec.policy_options.sandbox_config = SandboxConfig {
            mode: sandbox_mode,
            allow_network: sandbox_mode != SandboxMode::ReadOnly,
            ..Default::default()
        };
        spec.policy_options.approval_rules = default_approval_rules.clone();
        spec.policy_options.preapproved_keys = preapproved;
        spec.policy_options.audit_log_path = audit_log_path.clone();
        spec.policy_options.audit_session_id = session.id.clone();
        spec.skills = Some(workspace_skills.clone());
        spec.mcp_manager = Some(Arc::clone(&mcp_manager));
        spec.register_mcp_deferred_threshold = Some(Some(DEFAULT_DEFERRED_MCP_TOOL_THRESHOLD));
        spec.tool_approvals = Some(approval_tx.clone());
        let agent = AgentAssembler::assemble(spec);

        if let Err(err) =
            run_single_turn_with_failover(agent, &mut session.messages, &resolved_target).await
        {
            eprintln!("Turn error: {err:#}");
        }
        session.updated_at = (cnx_runtime::audit_log::now_unix_secs() as i64) * 1000;
        let _ = save_shared_session(&shared_dir, &session);
    }

    Ok(())
}
