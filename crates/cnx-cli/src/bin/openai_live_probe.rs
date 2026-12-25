use anyhow::{ensure, Context as _, Result};
use cnx_runtime::{AgentEvent, Message, ModelConfig, PiAgent};
use tokio::sync::mpsc;

const EXPECTED_OUTPUT: &str = "CodexNative-LiveProbe-Integration-Success";

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== Testing OpenAI-Compatible Live Agent Integration ===");

    let api_key = std::env::var("OPENAI_API_KEY")
        .ok()
        .filter(|key| !key.trim().is_empty())
        .context("Live probe requires a non-empty OPENAI_API_KEY")?;

    let model = std::env::var("OPENAI_MODEL")
        .ok()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "gpt-5.4".to_string());

    let config = ModelConfig {
        provider: "openai-compatible".to_string(),
        model,
        api_base: Some(
            std::env::var("OPENAI_BASE_URL")
                .ok()
                .map(|b| b.trim().to_string())
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| "https://api.openai.com/v1".into()),
        ),
        api_key: Some(api_key),
        temperature: 0.1,
        max_tokens: Some(1024),
    };

    let workspace = std::env::current_dir()?;
    let agent = PiAgent::new(workspace, config);

    let mut messages = vec![Message::user(
        "请使用 bash 工具执行命令 `echo 'CodexNative-LiveProbe-Integration-Success'` 并输出结果。",
    )];

    let (tx, mut rx) = mpsc::channel::<AgentEvent>(100);

    let agent_handle = tokio::spawn(async move { agent.run_turn(&mut messages, tx).await });
    let mut verified_tool_output = false;
    let mut tool_failed = false;
    let mut provider_failed = false;
    let mut model_completed = false;

    while let Some(event) = rx.recv().await {
        match event {
            AgentEvent::WorkflowUpdated(snapshot) => {
                println!("[WORKFLOW] {} {:?}", snapshot.id, snapshot.status);
            }
            AgentEvent::Thought(thought) => {
                print!("[THOUGHT] {}", thought);
            }
            AgentEvent::TextDelta(delta) => {
                print!("{}", delta);
            }
            AgentEvent::ToolCallStarted(ev) => {
                println!(
                    "\n>>> [TOOL CALL START] {} (id: {}): {}",
                    ev.name, ev.id, ev.arguments
                );
            }
            AgentEvent::ToolOutputDelta(_) => {}
            AgentEvent::ToolCallFinished(ev) => {
                tool_failed |= ev.is_error;
                verified_tool_output |=
                    !ev.is_error && ev.name == "bash" && ev.output.trim() == EXPECTED_OUTPUT;
                println!(
                    "<<< [TOOL CALL FINISHED] {} (id: {}, err: {}):\n{}",
                    ev.name, ev.id, ev.is_error, ev.output
                );
            }
            AgentEvent::SteerInjected { content } => {
                println!("\n[STEER] {}", content);
            }
            AgentEvent::AutoCompacted {
                pre_tokens,
                post_tokens,
            } => {
                println!("\n[AUTO-COMPACT] {} -> {}", pre_tokens, post_tokens);
            }
            AgentEvent::HookExecuted(ev) => {
                println!("\n[HOOK {}:{}] ok={}", ev.event, ev.name, ev.ok);
            }
            AgentEvent::ProviderTelemetry(info) => {
                if let Some(rem) = info.requests_remaining {
                    println!("\n[TELEMETRY] requests_remaining={rem}");
                }
            }
            AgentEvent::ProviderRetry(ev) => {
                eprintln!(
                    "\n[RETRY {}/{}] {} (waiting {}ms)",
                    ev.attempt, ev.max_retries, ev.reason, ev.delay_ms
                );
            }
            AgentEvent::DlpRedacted(ev) => {
                eprintln!(
                    "\n[DLP] redacted {} secret(s): {}",
                    ev.count,
                    ev.categories.join(", ")
                );
            }
            AgentEvent::LoopGuardTriggered(ev) => {
                eprintln!(
                    "\n[LOOP GUARD] {} failed {}x: {}",
                    ev.tool_name, ev.repeat_count, ev.summary
                );
            }
            AgentEvent::BudgetLimitReached {
                spent_usd,
                limit_usd,
            } => {
                eprintln!("\n[BUDGET] reached ${spent_usd:.4} / ${limit_usd:.2}");
            }
            AgentEvent::Completed { total_tokens } => {
                model_completed = true;
                println!("\n[COMPLETED] Total tokens: {:?}", total_tokens);
            }
            AgentEvent::Error(err) => {
                provider_failed = true;
                eprintln!("\n[ERROR] {}", err);
            }
        }
    }

    agent_handle.await??;
    ensure!(
        !tool_failed && !provider_failed,
        "Live probe reported a failure"
    );
    ensure!(
        model_completed,
        "Live probe did not complete a model response"
    );
    ensure!(
        verified_tool_output,
        "Live probe did not execute bash successfully with the exact requested output"
    );
    println!("\n=== OpenAI-Compatible Live Agent Integration Probe PASSED! ===");
    Ok(())
}
