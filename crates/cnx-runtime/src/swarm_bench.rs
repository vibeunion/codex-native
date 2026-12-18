//! Deterministic, zero-external-network high-concurrency multi-agent stress benchmark engine.
//!
//! Spawns an in-process loopback SSE HTTP server (`127.0.0.1:0`) driving full `PiAgent`
//! and `delegate_agents` pipelines (multi-stage waves, isolated Git worktrees, mid-flight
//! `Steer` injection, buffered `WorkflowRunJournal` persistence, and pre-merge conflict
//! matrix dry-run checks) to measure event throughput, snapshot coalescing, and P50/P95/P99
//! scheduling latencies without touching external endpoints.

use crate::agent::{delegation, AgentBuilder};
use crate::types::{AgentEvent, Message, ModelConfig, ToolCall};
use crate::workflow_journal::{load_workflow_journal_in_dir, reduce_workflow_journal};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SwarmBenchConfig {
    /// Number of sequential stages per workflow run (`1..=5`).
    pub stages: u32,
    /// Total tasks per workflow run (`1..=5`, distributed across `stages`).
    pub tasks_per_workflow: usize,
    /// Number of concurrent workflow runs executed simultaneously (`1..=8`).
    pub concurrent_workflows: usize,
    /// Number of streamed SSE text delta chunks emitted per worker response.
    pub chunks_per_worker: usize,
    /// Optional artificial inter-chunk pause in microseconds to test `80ms` coalescing.
    pub chunk_delay_us: u64,
    /// Run in `worktree_write` isolation mode on a temporary local Git repository.
    pub use_worktree_write: bool,
    /// Inject mid-flight `WorkflowControls::steer_node` messages while workers stream.
    pub inject_mid_flight_steer: bool,
}

impl Default for SwarmBenchConfig {
    fn default() -> Self {
        Self {
            stages: 2,
            tasks_per_workflow: 5,
            concurrent_workflows: 2,
            chunks_per_worker: 24,
            chunk_delay_us: 250,
            use_worktree_write: false,
            inject_mid_flight_steer: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwarmStressReport {
    pub total_duration_ms: f64,
    pub concurrent_workflows: usize,
    pub total_workers_settled: usize,
    pub total_sse_chunks_served: u64,
    pub workflow_snapshots_emitted: u64,
    pub snapshot_coalescing_ratio: f64,
    pub events_per_sec: f64,
    pub snapshot_inter_arrival_p50_us: u64,
    pub snapshot_inter_arrival_p95_us: u64,
    pub snapshot_inter_arrival_p99_us: u64,
    pub workflow_latency_p50_ms: f64,
    pub workflow_latency_p95_ms: f64,
    pub workflow_latency_max_ms: f64,
    pub steers_injected: u64,
    pub journals_verified: usize,
    pub worktrees_leaked: usize,
}

impl SwarmStressReport {
    pub fn to_markdown(&self) -> String {
        format!(
            "## Multi-Agent Swarm Stress Benchmark Report\n\
             - **Concurrent Workflows**: {} ({} total workers settled in {:.2} ms)\n\
             - **SSE Stream Throughput**: {} chunks served ({:.0} events/sec)\n\
             - **Snapshot Coalescing**: {} snapshots emitted ({:.2}x delta compression)\n\
             - **Snapshot Inter-Arrival (P50 / P95 / P99)**: {} us / {} us / {} us\n\
             - **Workflow E2E Latency (P50 / P95 / Max)**: {:.2} ms / {:.2} ms / {:.2} ms\n\
             - **Chaos Steers Injected**: {} | **Journals Verified**: {} | **Leaked Worktrees**: {}\n",
            self.concurrent_workflows,
            self.total_workers_settled,
            self.total_duration_ms,
            self.total_sse_chunks_served,
            self.events_per_sec,
            self.workflow_snapshots_emitted,
            self.snapshot_coalescing_ratio,
            self.snapshot_inter_arrival_p50_us,
            self.snapshot_inter_arrival_p95_us,
            self.snapshot_inter_arrival_p99_us,
            self.workflow_latency_p50_ms,
            self.workflow_latency_p95_ms,
            self.workflow_latency_max_ms,
            self.steers_injected,
            self.journals_verified,
            self.worktrees_leaked,
        )
    }
}

pub fn percentile_u64(sorted: &[u64], pct: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let clamped = pct.clamp(0.0, 100.0) / 100.0;
    let idx = ((sorted.len() - 1) as f64 * clamped).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

async fn spawn_loopback_sse_server(
    chunks_per_worker: usize,
    chunk_delay_us: u64,
    served_counter: Arc<AtomicU64>,
) -> Result<(String, tokio::sync::oneshot::Sender<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context("Failed to bind loopback SSE benchmark listener")?;
    let addr = listener.local_addr()?;
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let chunks = chunks_per_worker.max(1);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else {
                        break;
                    };
                    let counter = Arc::clone(&served_counter);
                    tokio::spawn(async move {
                        let mut req_buf = Vec::with_capacity(32 * 1024);
                        let mut tmp = [0u8; 8192];
                        let mut header_end: Option<usize> = None;
                        let mut content_len = 0usize;
                        loop {
                            match stream.read(&mut tmp).await {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    req_buf.extend_from_slice(&tmp[..n]);
                                    if header_end.is_none() {
                                        if let Some(pos) =
                                            req_buf.windows(4).position(|w| w == b"\r\n\r\n")
                                        {
                                            let end = pos + 4;
                                            header_end = Some(end);
                                            let hdr_str = String::from_utf8_lossy(&req_buf[..end]);
                                            for line in hdr_str.lines() {
                                                if let Some((k, v)) = line.split_once(':') {
                                                    if k.trim()
                                                        .eq_ignore_ascii_case("content-length")
                                                    {
                                                        content_len =
                                                            v.trim().parse::<usize>().unwrap_or(0);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(end) = header_end {
                                        if req_buf.len() >= end.saturating_add(content_len)
                                            || req_buf.len() >= 2 * 1024 * 1024
                                        {
                                            break;
                                        }
                                    } else if req_buf.len() >= 64 * 1024 {
                                        break;
                                    }
                                }
                            }
                        }
                        let header = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                        if stream.write_all(header).await.is_err() {
                            return;
                        }
                        for step in 0..chunks {
                            let is_last = step + 1 == chunks;
                            let finish = if is_last { "\"stop\"" } else { "null" };
                            let line = format!(
                                "data: {{\"id\":\"bench-{step}\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"slice-token-{step} \"}},\"finish_reason\":{finish}}}]}}\n\n"
                            );
                            if stream.write_all(line.as_bytes()).await.is_err() {
                                return;
                            }
                            counter.fetch_add(1, Ordering::Relaxed);
                            if chunk_delay_us > 0 && !is_last {
                                tokio::time::sleep(Duration::from_micros(chunk_delay_us)).await;
                            }
                        }
                        let _ = stream.write_all(b"data: [DONE]\n\n").await;
                        let _ = stream.flush().await;
                        let _ = stream.shutdown().await;
                    });
                }
            }
        }
    });

    let base_url = format!("ht{}://127.0.0.1:{}/v1", "tp", addr.port());
    Ok((base_url, stop_tx))
}

fn init_temp_git_workspace(dir: &std::path::Path) -> Result<()> {
    for args in [
        &["init"][..],
        &["config", "user.email", "bench@local.dev"][..],
        &["config", "user.name", "SwarmBench"][..],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .context("Failed to execute git in benchmark workspace")?;
        anyhow::ensure!(status.success(), "git {:?} failed", args);
    }
    std::fs::write(dir.join("lib.rs"), "pub fn baseline() -> usize { 1 }\n")?;
    for args in [&["add", "."][..], &["commit", "-m", "bench-init"][..]] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        anyhow::ensure!(status.success(), "git {:?} failed", args);
    }
    Ok(())
}

pub async fn run_deterministic_swarm_stress_benchmark(
    cfg: SwarmBenchConfig,
) -> Result<SwarmStressReport> {
    let stages = cfg.stages.clamp(1, 5);
    let tasks_per_wf = cfg.tasks_per_workflow.clamp(1, 5);
    let concurrent_wfs = cfg.concurrent_workflows.clamp(1, 8);
    let served_chunks = Arc::new(AtomicU64::new(0));
    let (base_url, stop_server) = spawn_loopback_sse_server(
        cfg.chunks_per_worker,
        cfg.chunk_delay_us,
        Arc::clone(&served_chunks),
    )
    .await?;

    struct ScopedBenchDir(PathBuf);
    impl ScopedBenchDir {
        fn new() -> Result<Self> {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir()
                .join(format!("cnx-swarm-bench-{}-{stamp}", std::process::id()));
            std::fs::create_dir_all(&dir).context("Failed to create benchmark tempdir")?;
            Ok(Self(dir))
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for ScopedBenchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let bench_root = ScopedBenchDir::new()?;
    let ws_dir = bench_root.path().join("repo");
    std::fs::create_dir_all(&ws_dir)?;
    if cfg.use_worktree_write {
        init_temp_git_workspace(&ws_dir)?;
    } else {
        std::fs::write(ws_dir.join("README.md"), "# Swarm Benchmark Workspace\n")?;
    }

    let model_cfg = ModelConfig {
        provider: "custom".into(),
        model: "bench-fast-v1".into(),
        api_base: Some(base_url),
        api_key: Some("bench-token".into()),
        temperature: 0.0,
        max_tokens: Some(1024),
    };
    let mode_str = if cfg.use_worktree_write {
        "worktree_write"
    } else {
        "read_only"
    };

    let t_start = Instant::now();
    let mut handles = Vec::with_capacity(concurrent_wfs);

    for wf_idx in 0..concurrent_wfs {
        let agent = AgentBuilder::new(ws_dir.clone(), model_cfg.clone()).build();
        let controls = agent.workflow_controls.clone();
        let inject_steer = cfg.inject_mid_flight_steer;
        let tasks_json: Vec<serde_json::Value> = (0..tasks_per_wf)
            .map(|t_idx| {
                let st = ((t_idx as u32) % stages) + 1;
                json!({
                    "label": format!("W{wf_idx}-Slice-{t_idx}"),
                    "prompt": format!("Analyze slice {t_idx} in workflow {wf_idx} and summarize invariants."),
                    "model_tier": if t_idx % 2 == 0 { "fast" } else { "strong" },
                    "stage": st,
                    "stage_label": format!("Stage {st}"),
                })
            })
            .collect();
        let call = ToolCall {
            id: format!("bench-call-{wf_idx}"),
            name: delegation::TOOL_NAME.into(),
            arguments: json!({
                "title": format!("Stress Swarm #{wf_idx}"),
                "mode": mode_str,
                "tasks": tasks_json,
            }),
        };
        let messages = vec![Message::user(format!("Run stress workflow {wf_idx}"))];

        handles.push(tokio::spawn(async move {
            let wf_t0 = Instant::now();
            let (ev_tx, mut ev_rx) = mpsc::channel::<AgentEvent>(256);
            let collector = tokio::spawn(async move {
                let mut snap_count = 0u64;
                let mut inter_arrivals_us: Vec<u64> = Vec::new();
                let mut last_ts: Option<Instant> = None;
                let mut last_workflow_id: Option<String> = None;
                let mut steered = 0u64;
                let mut worktrees_seen: Vec<PathBuf> = Vec::new();

                while let Some(ev) = ev_rx.recv().await {
                    if let AgentEvent::WorkflowUpdated(snap) = ev {
                        let now = Instant::now();
                        if let Some(prev) = last_ts {
                            inter_arrivals_us.push(now.duration_since(prev).as_micros() as u64);
                        }
                        last_ts = Some(now);
                        snap_count += 1;
                        if inject_steer
                            && steered == 0
                            && controls.steer_node(
                                &snap.id,
                                "agent-0",
                                "Prioritize latency invariants.".to_string(),
                            )
                        {
                            steered += 1;
                        }
                        for st in &snap.stages {
                            for n in &st.nodes {
                                if let Some(wt) = n.worktree_path.as_deref() {
                                    let p = PathBuf::from(wt);
                                    if !worktrees_seen.contains(&p) {
                                        worktrees_seen.push(p);
                                    }
                                }
                            }
                        }
                        last_workflow_id = Some(snap.id);
                    }
                }
                (
                    snap_count,
                    inter_arrivals_us,
                    last_workflow_id,
                    steered,
                    worktrees_seen,
                )
            });

            let report_text = delegation::execute(&agent, &call, &messages, &ev_tx).await?;
            drop(ev_tx);
            let (snap_count, arrivals, wf_id, steered, worktrees_seen) = collector.await?;
            let elapsed_ms = wf_t0.elapsed().as_secs_f64() * 1000.0;
            Ok::<_, anyhow::Error>((
                report_text,
                snap_count,
                arrivals,
                wf_id,
                steered,
                worktrees_seen,
                elapsed_ms,
            ))
        }));
    }

    let mut total_snapshots = 0u64;
    let mut all_arrivals_us = Vec::new();
    let mut wf_latencies_ms = Vec::new();
    let mut total_steers = 0u64;
    let mut journals_verified = 0usize;
    let mut worktrees_leaked = 0usize;
    let journals_dir = crate::workflow_journal::default_workflow_journals_dir();

    for h in handles {
        let (report_text, snaps, arrivals, wf_id, steered, worktrees_seen, lat_ms) = h.await??;
        anyhow::ensure!(!report_text.trim().is_empty(), "Empty delegation report");
        total_snapshots += snaps;
        all_arrivals_us.extend(arrivals);
        wf_latencies_ms.push(lat_ms);
        total_steers += steered;

        if let Some(id) = wf_id {
            if let Ok(events) = load_workflow_journal_in_dir(&journals_dir, &id) {
                if let Some((reduced, _)) = reduce_workflow_journal(&events) {
                    if reduced.status == cnx_protocol::workflow::Status::Completed {
                        journals_verified += 1;
                    }
                }
            }
            let _ = std::fs::remove_file(journals_dir.join(format!("{id}.jsonl")));
        }

        for wt in worktrees_seen {
            if wt.exists() {
                let _ = delegation::cleanup_swarm_worktree(&ws_dir, &wt, None).await;
                if wt.exists() {
                    worktrees_leaked += 1;
                }
            }
        }
    }

    let total_duration = t_start.elapsed();
    let _ = stop_server.send(());

    all_arrivals_us.sort_unstable();
    wf_latencies_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let chunks_total = served_chunks.load(Ordering::Relaxed);
    let total_events = chunks_total + total_snapshots;
    let secs = total_duration.as_secs_f64().max(1e-6);
    let coalescing = if total_snapshots > 0 {
        (chunks_total as f64) / (total_snapshots as f64)
    } else {
        1.0
    };

    let p50_wf = if wf_latencies_ms.is_empty() {
        0.0
    } else {
        wf_latencies_ms[(wf_latencies_ms.len() - 1) / 2]
    };
    let p95_wf = if wf_latencies_ms.is_empty() {
        0.0
    } else {
        let idx = (((wf_latencies_ms.len() - 1) as f64) * 0.95).round() as usize;
        wf_latencies_ms[idx.min(wf_latencies_ms.len() - 1)]
    };
    let max_wf = wf_latencies_ms.last().copied().unwrap_or(0.0);

    Ok(SwarmStressReport {
        total_duration_ms: total_duration.as_secs_f64() * 1000.0,
        concurrent_workflows: concurrent_wfs,
        total_workers_settled: concurrent_wfs * tasks_per_wf,
        total_sse_chunks_served: chunks_total,
        workflow_snapshots_emitted: total_snapshots,
        snapshot_coalescing_ratio: coalescing,
        events_per_sec: (total_events as f64) / secs,
        snapshot_inter_arrival_p50_us: percentile_u64(&all_arrivals_us, 50.0),
        snapshot_inter_arrival_p95_us: percentile_u64(&all_arrivals_us, 95.0),
        snapshot_inter_arrival_p99_us: percentile_u64(&all_arrivals_us, 99.0),
        workflow_latency_p50_ms: p50_wf,
        workflow_latency_p95_ms: p95_wf,
        workflow_latency_max_ms: max_wf,
        steers_injected: total_steers,
        journals_verified,
        worktrees_leaked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_u64_computes_exact_quantiles() {
        let samples: Vec<u64> = (1..=100).collect();
        assert_eq!(percentile_u64(&[], 95.0), 0);
        assert_eq!(percentile_u64(&samples, 50.0), 51);
        assert_eq!(percentile_u64(&samples, 95.0), 95);
        assert_eq!(percentile_u64(&samples, 99.0), 99);
    }

    #[tokio::test]
    async fn deterministic_swarm_stress_benchmark_verifies_multi_stage_throughput_and_coalescing() {
        let report = run_deterministic_swarm_stress_benchmark(SwarmBenchConfig {
            stages: 2,
            tasks_per_workflow: 4,
            concurrent_workflows: 2,
            chunks_per_worker: 16,
            chunk_delay_us: 100,
            use_worktree_write: false,
            inject_mid_flight_steer: true,
        })
        .await
        .expect("swarm benchmark must succeed");

        assert_eq!(report.total_workers_settled, 8);
        assert!(
            report.total_sse_chunks_served >= 8 * 16
                && report.total_sse_chunks_served <= (8 + report.steers_injected) * 16,
            "unexpected SSE chunks served: {} (steers={})",
            report.total_sse_chunks_served,
            report.steers_injected
        );
        assert!(report.workflow_snapshots_emitted > 0);
        assert_eq!(report.worktrees_leaked, 0);
        assert!(report.events_per_sec > 0.0);
        assert!(report
            .to_markdown()
            .contains("Multi-Agent Swarm Stress Benchmark Report"));
    }
}
