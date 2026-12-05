use crate::{
    agent::PiAgent,
    types::{AgentEvent, Message, ToolCall},
    workflow::{FileChange, Node, NodeKind, Stage, StageProgress, Status, WorkflowSnapshot},
};
use anyhow::{bail, Context, Result};
use futures::{stream::FuturesUnordered, StreamExt};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc;

pub const TOOL_NAME: &str = "delegate_agents";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DelegationMode {
    ReadOnly,
    WorktreeWrite,
}

impl DelegationMode {
    fn from_raw(raw: Option<&str>) -> Result<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("read_only") => Ok(Self::ReadOnly),
            Some("worktree_write") => Ok(Self::WorktreeWrite),
            Some(other) => bail!("Unsupported delegate_agents mode '{other}'; expected 'read_only' or 'worktree_write'"),
        }
    }
}

pub fn schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": TOOL_NAME,
            "description": "Run up to five independent tasks in parallel. Default mode 'read_only' runs read-only specialists; mode 'worktree_write' spawns isolated Git worktrees per worker where each subagent can edit files, apply patches, run optional verification commands, and report diffs back for merge.",
            "parameters": {
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "Short workflow title"},
                    "mode": {
                        "type": "string",
                        "enum": ["read_only", "worktree_write"],
                        "description": "Execution isolation mode: read_only (default) or worktree_write (isolated Git worktree per worker)"
                    },
                    "tasks": {
                        "type": "array", "minItems": 1, "maxItems": 5,
                        "items": {"type": "object", "properties": {
                            "label": {"type": "string"},
                            "prompt": {"type": "string"},
                            "profile": {"type": "string", "description": "Optional discovered subagent profile name"},
                            "verify_cmd": {"type": "string", "description": "Optional shell verification command to run inside the worker worktree after completion (worktree_write mode only)"}
                        }, "required": ["label", "prompt"]}
                    }
                },
                "required": ["tasks"]
            }
        }
    })
}

struct TaskSpec {
    label: String,
    prompt: String,
    profile: Option<String>,
    verify_cmd: Option<String>,
}

struct WorkerOutcome {
    report: String,
    worktree_path: Option<String>,
    branch_name: Option<String>,
    diff_stat: Option<String>,
    patch_preview: Option<String>,
    test_summary: Option<String>,
    changes: Vec<FileChange>,
}

pub async fn execute(
    parent: &PiAgent,
    call: &ToolCall,
    messages: &[Message],
    event_tx: &mpsc::Sender<AgentEvent>,
) -> Result<String> {
    let mode = DelegationMode::from_raw(call.arguments.get("mode").and_then(Value::as_str))?;
    let tasks = call
        .arguments
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("delegate_agents requires a tasks array"))?;
    if tasks.is_empty() || tasks.len() > 5 {
        bail!("delegate_agents accepts between 1 and 5 tasks");
    }
    if mode == DelegationMode::WorktreeWrite && !crate::worktree::is_git_repo(&parent.workspace_dir) {
        bail!("delegate_agents mode='worktree_write' requires a Git repository workspace");
    }

    let task_data: Vec<TaskSpec> = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| {
            let label = task
                .get("label")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(if index == 0 { "Analysis" } else { "Worker" })
                .trim()
                .chars()
                .take(80)
                .collect::<String>();
            let prompt = task
                .get("prompt")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("delegate_agents task {index} is missing prompt"))?
                .trim()
                .to_string();
            if prompt.is_empty() {
                bail!("delegate_agents task {index} has an empty prompt");
            }
            let profile = task
                .get("profile")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let verify_cmd = task
                .get("verify_cmd")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            Ok(TaskSpec {
                label,
                prompt,
                profile,
                verify_cmd,
            })
        })
        .collect::<Result<_>>()?;

    let parent_message_id = messages
        .iter()
        .rev()
        .find(|message| message.role == crate::types::Role::User)
        .map(|message| message.id.clone())
        .ok_or_else(|| anyhow::anyhow!("delegate_agents requires a user message"))?;
    let workflow_id = format!("workflow-{}", unique_suffix());
    let default_title = match mode {
        DelegationMode::ReadOnly => "Parallel analysis",
        DelegationMode::WorktreeWrite => "Parallel worktree swarm",
    };
    let title = call
        .arguments
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(default_title)
        .trim()
        .chars()
        .take(120)
        .collect::<String>();
    let mut snapshot = WorkflowSnapshot {
        id: workflow_id.clone(),
        revision: 1,
        parent_message_id,
        title,
        model: parent.model_config.model.clone(),
        status: Status::Running,
        stages: vec![Stage {
            id: "analysis".into(),
            label: default_title.into(),
            status: Status::Running,
            progress: Some(StageProgress {
                settled: 0,
                observed: task_data.len() as u64,
            }),
            nodes: task_data
                .iter()
                .enumerate()
                .map(|(index, spec)| Node {
                    id: format!("agent-{index}"),
                    label: spec.label.clone(),
                    kind: NodeKind::Agent,
                    avatar_index: Some(index as i32),
                    status: Status::Running,
                    detail: String::new(),
                    worktree_path: None,
                    branch_name: None,
                    diff_stat: None,
                    patch_preview: None,
                    test_summary: None,
                })
                .collect(),
        }],
        delivery: String::new(),
        changes: Vec::new(),
    };
    let (_registration, mut cancellation) = parent.workflow_controls.register(snapshot.id.clone());
    emit(event_tx, &snapshot).await;

    let home_dir = crate::workspace_context::user_home_dir();
    let (discovered_profiles, _) = crate::workspace_context::discover_subagent_profiles_with_extra_dirs(
        &parent.workspace_dir,
        home_dir.as_deref(),
        &parent.extra_agent_dirs,
    );

    // Futures are owned by this invocation. Dropping the parent's run drops
    // every in-flight request; no detached worker or channel-drain survives it.
    let mut children = FuturesUnordered::new();
    let (updates_tx, mut updates_rx) = mpsc::channel(64);
    for (index, spec) in task_data.iter().enumerate() {
        let profile = spec.profile.as_deref().and_then(|target| {
            discovered_profiles
                .iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(target))
        });
        let mut child = parent.clone();
        child.tool_checkpoints = None;
        child.steer_queue = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
        let max_iters = profile
            .and_then(|p| p.max_turns)
            .map(|turns| parent.max_iterations.min(turns.max(1)))
            .unwrap_or_else(|| {
                if mode == DelegationMode::WorktreeWrite {
                    parent.max_iterations.min(12)
                } else {
                    parent.max_iterations.min(6)
                }
            });
        child.max_iterations = max_iters;

        let mut wt_info: Option<crate::worktree::WorktreeInfo> = None;
        if mode == DelegationMode::WorktreeWrite {
            let wt_slug = format!("swarm-{workflow_id}-w{index}");
            let info = crate::worktree::create_thread_worktree(&parent.workspace_dir, &wt_slug)?;
            snapshot.stages[0].nodes[index].worktree_path =
                Some(info.path.to_string_lossy().to_string());
            snapshot.stages[0].nodes[index].branch_name = Some(info.branch.clone());
            child.workspace_dir = info.path.clone();
            child.tools = writable_tools_for_worktree(&info.path, parent, profile);
            wt_info = Some(info);
        } else {
            child.tools = read_only_tools_for_profile(parent, profile);
        }

        let prompt = spec.prompt.clone();
        let verify_cmd = spec.verify_cmd.clone();
        let base_role_hint = match mode {
            DelegationMode::ReadOnly => {
                "You are a read-only specialist working for a parent coding agent. Inspect and reason about the workspace, but never edit files, run destructive commands, or delegate further. Return concise evidence and recommendations to the parent."
            }
            DelegationMode::WorktreeWrite => {
                "You are an autonomous implementation worker running inside your own isolated Git worktree. Edit only files relevant to your slice using apply_patch / edit_file / write_file, run focused tests with bash if helpful, never delegate further, and summarize the changes and verification status clearly."
            }
        };
        let system_prompt = match profile.filter(|p| !p.system_prompt.is_empty()) {
            Some(p) => format!("{}\n\n{base_role_hint}", p.system_prompt),
            None => base_role_hint.to_string(),
        };
        let updates_tx = updates_tx.clone();
        let (node_reg, mut node_cancel, mut node_steer_rx) = parent
            .workflow_controls
            .register_node(snapshot.id.clone(), format!("agent-{index}"));
        let child_steer_queue = child.steer_queue.clone();
        let child_sandbox = child.sandbox_config.clone();
        children.push(async move {
            let _node_reg = node_reg;
            let mut child_messages = vec![Message::system(system_prompt), Message::user(prompt)];
            let (child_tx, mut child_rx) = mpsc::channel(32);
            let mut node_interrupted = false;
            let run_result = {
                let mut run = child.run_turn_inner(&mut child_messages, child_tx, false);
                let deadline = tokio::time::sleep(parent.delegation_timeout);
                tokio::pin!(deadline);
                loop {
                    tokio::select! {
                        result = &mut run => break result,
                        _ = &mut deadline => break Err(anyhow::anyhow!("specialist exceeded {:?}", parent.delegation_timeout)),
                        _ = node_cancel.changed(), if *node_cancel.borrow() => {
                            node_interrupted = true;
                            break Err(anyhow::anyhow!("Subagent stopped by user"));
                        }
                        Some(steer_msg) = node_steer_rx.recv() => {
                            if let Ok(mut q) = child_steer_queue.lock() {
                                q.push_back(steer_msg.clone());
                            }
                            let _ = updates_tx
                                .send((index, AgentEvent::SteerInjected { content: steer_msg }))
                                .await;
                        }
                        Some(event) = child_rx.recv() => {
                            if matches!(&event, AgentEvent::TextDelta(_) | AgentEvent::ToolCallStarted { .. }) {
                                let _ = updates_tx.send((index, event)).await;
                            }
                        }
                    }
                }
            };
            let outcome = match run_result {
                Ok(()) => {
                    let mut reply = child_messages
                        .iter()
                        .rev()
                        .find(|message| message.role == crate::types::Role::Assistant)
                        .map(|message| message.content.clone())
                        .unwrap_or_else(|| "No conclusion returned.".into());
                    if let Some(info) = wt_info {
                        let test_summary = if let Some(cmd) = verify_cmd {
                            let summary = run_verify_command(&info.path, &cmd, child_sandbox).await;
                            reply.push_str(&format!("\n\n[Verify: {cmd}]\n{summary}"));
                            Some(summary)
                        } else {
                            None
                        };
                        let (diff_stat, patch_preview, changes) =
                            collect_worktree_diff_summary(&info.path).await;
                        if let Some(stat) = &diff_stat {
                            reply.push_str(&format!("\n\n[Worktree Diff ({})]\n{stat}", info.branch));
                        }
                        Ok(WorkerOutcome {
                            report: reply,
                            worktree_path: Some(info.path.to_string_lossy().to_string()),
                            branch_name: Some(info.branch),
                            diff_stat,
                            patch_preview,
                            test_summary,
                            changes,
                        })
                    } else {
                        Ok(WorkerOutcome {
                            report: reply,
                            worktree_path: None,
                            branch_name: None,
                            diff_stat: None,
                            patch_preview: None,
                            test_summary: None,
                            changes: Vec::new(),
                        })
                    }
                }
                Err(err) => Err(err),
            };
            (index, node_interrupted, outcome)
        });
    }
    drop(updates_tx);

    let mut reports = vec![String::new(); task_data.len()];
    let mut failed = false;
    let mut interrupted = false;
    while !children.is_empty() {
        let (index, node_interrupted, result) = tokio::select! {
            biased;
            _ = cancellation.changed() => {
                // Drop in-flight HTTP/tool futures before publishing interruption.
                children.clear();
                snapshot.interrupt();
                for (index, node) in snapshot.stages[0].nodes.iter().enumerate() {
                    if node.status == Status::Interrupted {
                        reports[index] = "Stopped by user; no final result was produced.".into();
                    }
                }
                interrupted = true;
                break;
            }
            Some(update) = children.next() => update,
            Some((index, event)) = updates_rx.recv() => {
                let node = &mut snapshot.stages[0].nodes[index];
                if node.status == Status::Running {
                    match event {
                        AgentEvent::TextDelta(text) => {
                            node.detail.push_str(&text);
                            node.detail = preview(&node.detail);
                        }
                        AgentEvent::ToolCallStarted { name, .. } => {
                            node.detail.push_str(&format!("\nUsing {name}\n"));
                            node.detail = preview(&node.detail);
                        }
                        AgentEvent::SteerInjected { content } => {
                            node.detail.push_str(&format!("\n[Steered: {content}]\n"));
                            node.detail = preview(&node.detail);
                        }
                        _ => {}
                    }
                    snapshot.revision += 1;
                    emit(event_tx, &snapshot).await;
                }
                continue;
            }
        };
        match result {
            Ok(outcome) => {
                reports[index] = outcome.report.clone();
                let node = &mut snapshot.stages[0].nodes[index];
                node.status = Status::Completed;
                node.detail = preview(&outcome.report);
                if outcome.worktree_path.is_some() {
                    node.worktree_path = outcome.worktree_path;
                    node.branch_name = outcome.branch_name;
                }
                node.diff_stat = outcome.diff_stat;
                node.patch_preview = outcome.patch_preview;
                node.test_summary = outcome.test_summary;
                snapshot.changes.extend(outcome.changes);
            }
            Err(_) if node_interrupted => {
                reports[index] = "Stopped by user; no final result was produced.".into();
                snapshot.stages[0].nodes[index].status = Status::Interrupted;
                snapshot.stages[0].nodes[index].detail = reports[index].clone();
            }
            Err(error) => {
                failed = true;
                reports[index] = format!("Worker failed: {error:#}");
                snapshot.stages[0].nodes[index].status = Status::Failed;
                snapshot.stages[0].nodes[index].detail = preview(&reports[index]);
            }
        }
        snapshot.stages[0].progress.as_mut().unwrap().settled += 1;
        snapshot.revision += 1;
        emit(event_tx, &snapshot).await;
    }

    snapshot.status = if interrupted {
        Status::Interrupted
    } else if failed {
        Status::Failed
    } else {
        Status::Completed
    };
    snapshot.stages[0].status = snapshot.status;
    snapshot.revision += 1;
    let report = task_data
        .iter()
        .enumerate()
        .map(|(index, spec)| format!("## {}\n{}", spec.label, reports[index]))
        .collect::<Vec<_>>()
        .join("\n\n");
    snapshot.delivery = preview(&report);
    emit(event_tx, &snapshot).await;
    Ok(report)
}

fn writable_tools_for_worktree(
    wt_path: &Path,
    parent: &PiAgent,
    profile: Option<&crate::workspace_context::SubagentProfile>,
) -> crate::tools::ToolRegistry {
    let mut tools = crate::tools::ToolRegistry::new();
    let allow: Option<Vec<String>> = profile.and_then(|p| {
        p.tools
            .as_ref()
            .map(|list| list.iter().map(|s| s.trim().to_ascii_lowercase()).collect())
    });
    let deny: Vec<String> = profile
        .and_then(|p| p.disallowed_tools.as_ref())
        .map(|list| list.iter().map(|s| s.trim().to_ascii_lowercase()).collect())
        .unwrap_or_default();

    let mut register_if_allowed = |tool: Arc<dyn crate::tools::Tool>| {
        let name_lower = tool.name().to_ascii_lowercase();
        if deny.iter().any(|d| d == &name_lower) {
            return;
        }
        if let Some(allowed) = &allow {
            if !allowed.iter().any(|a| a == &name_lower) {
                return;
            }
        }
        tools.register(tool);
    };

    let lsp_mgr = Arc::new(crate::lsp::LspManager::new(wt_path));
    let read_tracker = Arc::new(crate::tools::file_guard::FileReadTracker::new());
    register_if_allowed(Arc::new(
        crate::tools::fs::ReadFileTool::new(wt_path.to_path_buf())
            .with_read_tracker(Arc::clone(&read_tracker)),
    ));
    register_if_allowed(Arc::new(
        crate::tools::fs::WriteFileTool::new(wt_path.to_path_buf())
            .with_read_tracker(Arc::clone(&read_tracker))
            .with_lsp(Arc::clone(&lsp_mgr)),
    ));
    register_if_allowed(Arc::new(
        crate::tools::fs::EditFileTool::new(wt_path.to_path_buf())
            .with_read_tracker(Arc::clone(&read_tracker))
            .with_lsp(Arc::clone(&lsp_mgr)),
    ));
    register_if_allowed(Arc::new(
        crate::tools::apply_patch::ApplyPatchTool::new(wt_path)
            .with_read_tracker(read_tracker)
            .with_lsp(Arc::clone(&lsp_mgr)),
    ));
    register_if_allowed(Arc::new(crate::tools::search::GrepTool::new(wt_path.to_path_buf())));
    register_if_allowed(Arc::new(crate::tools::search::FindTool::new(wt_path.to_path_buf())));
    register_if_allowed(Arc::new(crate::tools::bash::BashTool::new(wt_path.to_path_buf())));
    register_if_allowed(Arc::new(crate::tools::lsp::LspDefinitionTool::new(Arc::clone(&lsp_mgr))));
    register_if_allowed(Arc::new(crate::tools::lsp::LspReferencesTool::new(Arc::clone(&lsp_mgr))));
    register_if_allowed(Arc::new(crate::tools::lsp::LspHoverTool::new(Arc::clone(&lsp_mgr))));
    register_if_allowed(Arc::new(crate::tools::lsp::LspDiagnosticsTool::new(lsp_mgr)));
    attach_parent_mcp_tools(&mut tools, parent, profile, false);
    tools
}

async fn run_verify_command(
    wt_path: &Path,
    cmd_str: &str,
    sandbox_config: crate::sandbox::SandboxConfig,
) -> String {
    let mut cmd = crate::sandbox::build_sandboxed_shell_command(wt_path, cmd_str, sandbox_config);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    match tokio::time::timeout(std::time::Duration::from_secs(60), cmd.output()).await {
        Ok(Ok(out)) => {
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let tail: Vec<&str> = combined.lines().rev().take(8).collect();
            let tail_str = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
            if out.status.success() {
                format!("PASS: {tail_str}")
            } else {
                format!("FAIL ({}): {tail_str}", out.status)
            }
        }
        Ok(Err(err)) => format!("FAIL: {err}"),
        Err(_) => "FAIL: verification timed out (60s)".into(),
    }
}

async fn collect_worktree_diff_summary(
    wt_path: &Path,
) -> (Option<String>, Option<String>, Vec<FileChange>) {
    let _ = Command::new("git")
        .args(["add", "-N", "."])
        .current_dir(wt_path)
        .output()
        .await;

    let stat_out = Command::new("git")
        .args(["diff", "--stat", "HEAD"])
        .current_dir(wt_path)
        .output()
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let diff_out = Command::new("git")
        .args(["diff", "HEAD"])
        .current_dir(wt_path)
        .output()
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).chars().take(32_768).collect::<String>())
        .filter(|s| !s.trim().is_empty());

    let numstat_raw = Command::new("git")
        .args(["diff", "--numstat", "HEAD"])
        .current_dir(wt_path)
        .output()
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();

    let mut changes = Vec::new();
    for line in numstat_raw.lines() {
        let mut parts = line.split('\t');
        let (Some(a), Some(r), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        changes.push(FileChange {
            path: path.trim().to_string(),
            added: a.trim().parse::<u64>().ok(),
            removed: r.trim().parse::<u64>().ok(),
        });
    }

    (stat_out, diff_out, changes)
}

pub async fn apply_swarm_worktree_patch(main_workspace: &Path, worker_worktree: &Path) -> Result<String> {
    if !worker_worktree.exists() {
        bail!(
            "Worker worktree directory does not exist: {}",
            worker_worktree.display()
        );
    }
    let _ = Command::new("git")
        .args(["add", "-N", "."])
        .current_dir(worker_worktree)
        .output()
        .await;

    let diff_out = Command::new("git")
        .args(["diff", "--binary", "HEAD"])
        .current_dir(worker_worktree)
        .output()
        .await
        .context("Failed to extract worker worktree diff")?;
    if !diff_out.status.success() {
        bail!(
            "git diff in worker worktree failed: {}",
            String::from_utf8_lossy(&diff_out.stderr).trim()
        );
    }
    if diff_out.stdout.is_empty() {
        return Ok("No uncommitted changes in worker worktree to apply.".into());
    }

    let mut child = Command::new("git")
        .args(["apply", "--3way", "--whitespace=nowarn", "-"])
        .current_dir(main_workspace)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn git apply in main workspace")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&diff_out.stdout).await?;
    }
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        bail!(
            "Failed to apply swarm worker patch: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(format!(
        "Applied {} bytes of worker patch cleanly to main workspace.",
        diff_out.stdout.len()
    ))
}

pub async fn cleanup_swarm_worktree(
    main_workspace: &Path,
    worker_worktree: &Path,
    branch_name: Option<&str>,
) -> Result<()> {
    let main = main_workspace.to_path_buf();
    let wt = worker_worktree.to_path_buf();
    let branch = branch_name.map(str::to_string);
    tokio::task::spawn_blocking(move || {
        crate::worktree::remove_thread_worktree(&main, &wt, branch.as_deref(), true)
    })
    .await
    .context("cleanup_swarm_worktree join error")??;
    Ok(())
}

fn normalize_read_only_tool_name(raw: &str) -> &str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read" | "read_file" => "read_file",
        "grep" => "grep",
        "glob" | "find" => "find",
        _ => raw.trim(),
    }
}

fn read_only_tools_for_profile(
    parent: &PiAgent,
    profile: Option<&crate::workspace_context::SubagentProfile>,
) -> crate::tools::ToolRegistry {
    let mut tools = crate::tools::ToolRegistry::new();
    let allow: Option<Vec<&str>> = profile.and_then(|p| {
        p.tools.as_ref().map(|list| {
            list.iter()
                .map(|s| normalize_read_only_tool_name(s))
                .collect()
        })
    });
    let deny: Vec<&str> = profile
        .and_then(|p| p.disallowed_tools.as_ref())
        .map(|list| {
            list.iter()
                .map(|s| normalize_read_only_tool_name(s))
                .collect()
        })
        .unwrap_or_default();

    // Preserve parent-owned wrappers and restrictions; never grant write/bash tools.
    for name in ["read_file", "grep", "find"] {
        if let Some(allowed) = &allow {
            if !allowed.contains(&name) {
                continue;
            }
        }
        if deny.contains(&name) {
            continue;
        }
        if let Some(tool) = parent.tools.get(name) {
            tools.register(tool);
        }
    }
    attach_parent_mcp_tools(&mut tools, parent, profile, true);
    tools
}

fn mcp_rule_matches(pattern: &str, tool_name: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    let t = tool_name.to_ascii_lowercase();
    if p == "*" || p == "mcp" || p == "mcp_*" || p == "mcp__*" {
        return true;
    }
    if let Some(prefix) = p.strip_suffix('*') {
        return t.starts_with(prefix);
    }
    t == p
}

fn is_read_only_mcp_tool(tool_name: &str) -> bool {
    let lower = tool_name.to_ascii_lowercase();
    if lower == "mcp_read_resource" || lower == "mcp_get_prompt" {
        return true;
    }
    ["get", "list", "read", "search", "query", "fetch", "describe", "inspect", "find"]
        .iter()
        .any(|kw| lower.contains(kw))
}

fn attach_parent_mcp_tools(
    tools: &mut crate::tools::ToolRegistry,
    parent: &PiAgent,
    profile: Option<&crate::workspace_context::SubagentProfile>,
    read_only_mode: bool,
) {
    let allow: Option<&Vec<String>> = profile.and_then(|p| p.tools.as_ref());
    let deny: Option<&Vec<String>> = profile.and_then(|p| p.disallowed_tools.as_ref());

    for tool in parent.tools.iter_tools() {
        let name = tool.name();
        let is_mcp = name.starts_with("mcp__")
            || name == "mcp_read_resource"
            || name == "mcp_get_prompt";
        if !is_mcp {
            continue;
        }
        if deny
            .is_some_and(|list| list.iter().any(|pat| mcp_rule_matches(pat, name)))
        {
            continue;
        }
        let explicitly_allowed = allow
            .is_some_and(|list| list.iter().any(|pat| mcp_rule_matches(pat, name)));
        if let Some(allow_list) = allow {
            // If profile specifies an explicit allowlist containing MCP patterns or standard tools,
            // enforce it when any entry targets MCP or non-wildcard tools.
            let _ = allow_list;
            if !explicitly_allowed {
                continue;
            }
        } else if read_only_mode && !is_read_only_mcp_tool(name) {
            continue;
        }
        tools.register(Arc::clone(tool));
    }
}

async fn emit(tx: &mpsc::Sender<AgentEvent>, snapshot: &WorkflowSnapshot) {
    let _ = tx.send(AgentEvent::WorkflowUpdated(snapshot.clone())).await;
}

fn preview(value: &str) -> String {
    let mut chars = value.chars();
    let mut text: String = chars.by_ref().take(16_384).collect();
    if chars.next().is_some() {
        text.push_str("\n… [preview truncated]");
    }
    text
}

fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
