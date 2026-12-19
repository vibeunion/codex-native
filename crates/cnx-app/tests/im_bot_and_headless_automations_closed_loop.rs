//! Closed-loop integration tests for `cnx-app`:
//! 1. Bidirectional IM bot routing (`ImBotRuntimeBridge` + `SessionRuntime` + `Store`) over live
//!    loopback HTTP Telegram/Feishu endpoints and a live loopback SSE model server, covering
//!    pairing, workspace allowlists, model/effort switching, policy-gated tool approval (`/approve`
//!    and `/deny`), mid-flight `Steer` injection, active stream `/stop` interruption, and
//!    `BotReplyGranularity` milestone + summary notifications.
//! 2. Cross-platform unattended headless due-automation execution (`--run-due-automations` via
//!    `run_due_scheduled_automations_for_state_root(..., false)` and
//!    `run_due_scheduled_automations_for_store_at_hour`) covering multi-workspace `ProjectRegistry`
//!    discovery, FNV-1a workspace deduplication, live SSE turn execution inside an isolated
//!    detached Git worktree, persistent `codex_memory_path` prompt injection & disk writeback,
//!    non-Git Scratchpad Cron fallback, quiet-hours windows, and `automations_paused_all` guards.

use cnx_app::desktop_state::{
    run_due_scheduled_automations_for_state_root, run_due_scheduled_automations_for_store_at_hour,
    Automation, AutomationScheduleKind, AutomationTriggerKind, ProjectRegistryStore, SavedDesktop,
    Store,
};
use cnx_app::im_bot_router::{ImBotRouteEffect, ImBotRuntimeBridge, ImBotTurnPauseOrFinish};
use cnx_app::Language;
use cnx_providers::proxy::ProxyConfig;
use cnx_runtime::im_bot::{
    BotReplyGranularity, FeishuBotChannelConfig, ImBotGatewayConfig, TelegramBotChannelConfig,
};
use cnx_runtime::{ModelConfig, PolicyProfile, ReasoningEffort, Role, SandboxMode};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn loopback_no_proxy() -> ProxyConfig {
    ProxyConfig {
        no_proxy: "127.0.0.1,localhost".into(),
        ..Default::default()
    }
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Option<(String, String)> {
    let mut buf = Vec::with_capacity(32 * 1024);
    let mut chunk = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_len = 0usize;
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let end = pos + 4;
                        header_end = Some(end);
                        let hdr = String::from_utf8_lossy(&buf[..end]);
                        for line in hdr.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse::<usize>().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if buf.len() >= end.saturating_add(content_len) {
                        break;
                    }
                }
            }
        }
    }
    let end = header_end?;
    let head = String::from_utf8_lossy(&buf[..end]);
    let request_line = head.lines().next()?.to_string();
    let body = String::from_utf8_lossy(&buf[end..end.saturating_add(content_len).min(buf.len())])
        .into_owned();
    Some((request_line, body))
}

#[derive(Clone)]
enum MockSseScript {
    Text(String),
    ToolCall {
        id: String,
        name: String,
        args_json: String,
    },
    SlowStream {
        chunk_text: String,
        chunks: usize,
        delay_ms: u64,
    },
}

struct MockLlmServerState {
    scripts: VecDeque<MockSseScript>,
    captured_requests: Vec<Value>,
}

async fn spawn_scripted_sse_llm_server(
    scripts: Vec<MockSseScript>,
) -> (
    String,
    Arc<Mutex<MockLlmServerState>>,
    tokio::sync::oneshot::Sender<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(MockLlmServerState {
        scripts: VecDeque::from(scripts),
        captured_requests: Vec::new(),
    }));
    let state_clone = Arc::clone(&state);
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let st = Arc::clone(&state_clone);
                    tokio::spawn(async move {
                        let Some((_req_line, body)) = read_http_request(&mut stream).await else {
                            return;
                        };
                        let script = {
                            let mut guard = st.lock().unwrap();
                            if let Ok(val) = serde_json::from_str::<Value>(&body) {
                                guard.captured_requests.push(val);
                            }
                            guard
                                .scripts
                                .pop_front()
                                .unwrap_or_else(|| MockSseScript::Text("Fallback completion.".into()))
                        };

                        let hdr = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                        if stream.write_all(hdr).await.is_err() {
                            return;
                        }
                        match script {
                            MockSseScript::Text(text) => {
                                let payload = json!({
                                    "id": "mock-text-1",
                                    "choices": [{
                                        "index": 0,
                                        "delta": { "content": text },
                                        "finish_reason": "stop"
                                    }]
                                });
                                let frame = format!("data: {payload}\n\ndata: [DONE]\n\n");
                                let _ = stream.write_all(frame.as_bytes()).await;
                            }
                            MockSseScript::ToolCall { id, name, args_json } => {
                                let payload = json!({
                                    "id": "mock-tc-1",
                                    "choices": [{
                                        "index": 0,
                                        "delta": {
                                            "tool_calls": [{
                                                "index": 0,
                                                "id": id,
                                                "type": "function",
                                                "function": {
                                                    "name": name,
                                                    "arguments": args_json
                                                }
                                            }]
                                        },
                                        "finish_reason": "tool_calls"
                                    }]
                                });
                                let frame = format!("data: {payload}\n\ndata: [DONE]\n\n");
                                let _ = stream.write_all(frame.as_bytes()).await;
                            }
                            MockSseScript::SlowStream { chunk_text, chunks, delay_ms } => {
                                for idx in 0..chunks {
                                    let is_last = idx + 1 == chunks;
                                    let payload = json!({
                                        "id": format!("mock-slow-{idx}"),
                                        "choices": [{
                                            "index": 0,
                                            "delta": { "content": chunk_text },
                                            "finish_reason": if is_last { Value::String("stop".into()) } else { Value::Null }
                                        }]
                                    });
                                    let frame = format!("data: {payload}\n\n");
                                    if stream.write_all(frame.as_bytes()).await.is_err() {
                                        return;
                                    }
                                    let _ = stream.flush().await;
                                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                                }
                                let _ = stream.write_all(b"data: [DONE]\n\n").await;
                            }
                        }
                        let _ = stream.flush().await;
                        let _ = stream.shutdown().await;
                    });
                }
            }
        }
    });

    (
        format!("http://127.0.0.1:{}/v1", addr.port()),
        state,
        stop_tx,
    )
}

struct LoopbackImChannels {
    telegram_updates: VecDeque<Value>,
    telegram_sent: Vec<(i64, String)>,
    feishu_cards: Vec<Value>,
}

async fn spawn_loopback_im_server() -> (
    String,
    String,
    Arc<Mutex<LoopbackImChannels>>,
    tokio::sync::oneshot::Sender<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(LoopbackImChannels {
        telegram_updates: VecDeque::new(),
        telegram_sent: Vec::new(),
        feishu_cards: Vec::new(),
    }));
    let state_clone = Arc::clone(&state);
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let st = Arc::clone(&state_clone);
                    tokio::spawn(async move {
                        let Some((req_line, body)) = read_http_request(&mut stream).await else {
                            return;
                        };
                        let path = req_line.split_whitespace().nth(1).unwrap_or("");
                        let resp_json = if path.contains("/getUpdates") {
                            st.lock()
                                .unwrap()
                                .telegram_updates
                                .pop_front()
                                .unwrap_or_else(|| json!({"ok": true, "result": []}))
                        } else if path.ends_with("/sendMessage") {
                            if let Ok(val) = serde_json::from_str::<Value>(&body) {
                                let cid = val["chat_id"].as_i64().unwrap_or(0);
                                let txt = val["text"].as_str().unwrap_or("").to_string();
                                st.lock().unwrap().telegram_sent.push((cid, txt));
                            }
                            json!({"ok": true, "result": {"message_id": 1}})
                        } else if path.contains("/feishu/hook") {
                            if let Ok(val) = serde_json::from_str::<Value>(&body) {
                                st.lock().unwrap().feishu_cards.push(val);
                            }
                            json!({"code": 0})
                        } else {
                            json!({"ok": false})
                        };
                        let encoded = serde_json::to_vec(&resp_json).unwrap();
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            encoded.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes()).await;
                        let _ = stream.write_all(&encoded).await;
                        let _ = stream.shutdown().await;
                    });
                }
            }
        }
    });

    let tg_base = format!("http://127.0.0.1:{}", addr.port());
    let feishu_hook = format!("http://127.0.0.1:{}/feishu/hook", addr.port());
    (tg_base, feishu_hook, state, stop_tx)
}

fn init_git_repo(dir: &Path) {
    for args in [
        &["init"][..],
        &["config", "user.email", "ci@local.dev"][..],
        &["config", "user.name", "LocalCI"][..],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {:?} failed", args);
    }
    std::fs::write(dir.join("README.md"), "# Test Repo\n").unwrap();
    for args in [&["add", "."][..], &["commit", "-m", "initial"][..]] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {:?} failed", args);
    }
}

#[tokio::test]
async fn im_bot_bidirectional_router_drives_live_approval_steer_deny_stop_and_persistence() {
    let temp = tempfile::tempdir().unwrap();
    let ws_primary = temp.path().join("ws-primary");
    let ws_secondary = temp.path().join("ws-secondary");
    std::fs::create_dir_all(&ws_primary).unwrap();
    std::fs::create_dir_all(&ws_secondary).unwrap();

    // Scripted SSE responses across 3 turns:
    // Turn 1 (approved + steered):
    //   iter 1 -> requests `write_file` on `approved_by_im.txt` (pauses on CodexStrict approval)
    //   iter 2 -> after `/approve yes` + mid-flight steer, emits final delivery summary
    // Turn 2 (denied):
    //   iter 1 -> requests `write_file` on `blocked_by_im.txt`
    //   iter 2 -> after `/deny`, acknowledges denial without creating file
    // Turn 3 (interrupted):
    //   streams slowly so `/stop` from Feishu interrupts mid-flight
    let (llm_base, llm_state, stop_llm) = spawn_scripted_sse_llm_server(vec![
        MockSseScript::ToolCall {
            id: "call-write-1".into(),
            name: "write_file".into(),
            args_json: json!({
                "path": "approved_by_im.txt",
                "content": "verified-im-approval-payload"
            })
            .to_string(),
        },
        MockSseScript::Text("Wrote approved_by_im.txt with concise verification summary.".into()),
        MockSseScript::ToolCall {
            id: "call-write-2".into(),
            name: "write_file".into(),
            args_json: json!({
                "path": "blocked_by_im.txt",
                "content": "should-never-exist"
            })
            .to_string(),
        },
        MockSseScript::Text("Understood, skipped writing blocked_by_im.txt after denial.".into()),
        MockSseScript::SlowStream {
            chunk_text: "long-running-chunk ".into(),
            chunks: 40,
            delay_ms: 80,
        },
    ])
    .await;

    let (tg_base, feishu_hook, im_state, stop_im) = spawn_loopback_im_server().await;
    let store = Store::for_path(temp.path().join("state").join("desktop.json"));
    let mut initial = SavedDesktop::default();
    initial.preferences.proxy = loopback_no_proxy();
    initial.preferences.sandbox_mode = SandboxMode::WorkspaceWrite;
    initial.preferences.im_bots = ImBotGatewayConfig {
        enabled: true,
        pending_bind_code: "518294".into(),
        allowed_workspaces: vec![
            ws_primary.to_string_lossy().into_owned(),
            ws_secondary.to_string_lossy().into_owned(),
        ],
        reply_granularity: BotReplyGranularity::MilestonesAndSummary,
        telegram: TelegramBotChannelConfig {
            enabled: true,
            bot_token: "998877:LOOPBACK_BOT_TOKEN".into(),
            ..Default::default()
        },
        feishu: FeishuBotChannelConfig {
            enabled: true,
            webhook_url: feishu_hook,
            bound_open_chat_id: "oc_bound_ops".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    store.save(&initial).unwrap();

    let base_model = ModelConfig {
        provider: "custom".into(),
        model: "local-default-v1".into(),
        api_base: Some(llm_base),
        api_key: Some("local-key".into()),
        temperature: 0.0,
        max_tokens: Some(512),
    };

    let mut bridge = ImBotRuntimeBridge::new(
        Store::for_path(store.path().to_path_buf()),
        ws_primary.clone(),
        base_model,
        PolicyProfile::CodexStrict,
        Language::English,
    );

    // Batch 1: pair Telegram chat, switch to `ws_secondary`, switch model & thinking effort,
    // query `/status`, and submit Turn 1 prompt.
    im_state.lock().unwrap().telegram_updates.push_back(json!({
        "ok": true,
        "result": [
            {
                "update_id": 200,
                "message": {
                    "message_id": 1,
                    "from": { "username": "ops_owner" },
                    "chat": { "id": 8080 },
                    "text": "/bind 518294"
                }
            },
            {
                "update_id": 201,
                "message": {
                    "message_id": 2,
                    "from": { "username": "ops_owner" },
                    "chat": { "id": 8080 },
                    "text": format!("/use {}", ws_secondary.display())
                }
            },
            {
                "update_id": 202,
                "message": {
                    "message_id": 3,
                    "from": { "username": "ops_owner" },
                    "chat": { "id": 8080 },
                    "text": "/model custom-routed-v2"
                }
            },
            {
                "update_id": 203,
                "message": {
                    "message_id": 4,
                    "from": { "username": "ops_owner" },
                    "chat": { "id": 8080 },
                    "text": "/think high"
                }
            },
            {
                "update_id": 204,
                "message": {
                    "message_id": 5,
                    "from": { "username": "ops_owner" },
                    "chat": { "id": 8080 },
                    "text": "/status"
                }
            },
            {
                "update_id": 205,
                "message": {
                    "message_id": 6,
                    "from": { "username": "ops_owner" },
                    "chat": { "id": 8080 },
                    "text": "Create approved_by_im.txt in the active workspace"
                }
            }
        ]
    }));

    let outcomes_1 = bridge
        .poll_and_route_telegram_once(Some(&tg_base))
        .await
        .unwrap();
    assert_eq!(outcomes_1.len(), 6);
    assert_eq!(outcomes_1[0].effect, ImBotRouteEffect::BindCompleted);
    assert!(outcomes_1[4].reply_text.contains("Model: custom-routed-v2"));
    assert!(matches!(
        outcomes_1[5].effect,
        ImBotRouteEffect::StartTurn { .. }
    ));
    assert_eq!(bridge.workspace_dir(), &ws_secondary);
    assert!(bridge.is_turn_running());

    // Drive Turn 1 until it pauses on `write_file` approval.
    let pause = tokio::time::timeout(
        Duration::from_secs(10),
        bridge.drive_active_turn_until_pause_or_finish(Some(&tg_base)),
    )
    .await
    .expect("turn pause timeout")
    .unwrap();
    assert!(matches!(
        pause,
        ImBotTurnPauseOrFinish::AwaitingApproval {
            ref tool_name,
            ref approval_key,
            ..
        } if tool_name == "write_file" && approval_key == "tool:write_file"
    ));
    assert!(!ws_secondary.join("approved_by_im.txt").exists());

    // While Turn 1 is paused/executing, send a mid-flight prompt (`SteerActiveTurn`)
    // followed by `/approve yes` from Telegram.
    im_state.lock().unwrap().telegram_updates.push_back(json!({
        "ok": true,
        "result": [
            {
                "update_id": 206,
                "message": {
                    "message_id": 7,
                    "from": { "username": "ops_owner" },
                    "chat": { "id": 8080 },
                    "text": "Keep final summary concise"
                }
            },
            {
                "update_id": 207,
                "message": {
                    "message_id": 8,
                    "from": { "username": "ops_owner" },
                    "chat": { "id": 8080 },
                    "text": "/approve yes"
                }
            }
        ]
    }));

    let outcomes_2 = bridge
        .poll_and_route_telegram_once(Some(&tg_base))
        .await
        .unwrap();
    assert_eq!(outcomes_2.len(), 2);
    assert_eq!(
        outcomes_2[0].effect,
        ImBotRouteEffect::SteerActiveTurn {
            instruction: "Keep final summary concise".into()
        }
    );
    assert_eq!(
        outcomes_2[1].effect,
        ImBotRouteEffect::ResolvePendingApproval { allow: true }
    );

    // Drive Turn 1 to completion.
    let finished_1 = tokio::time::timeout(
        Duration::from_secs(10),
        bridge.drive_active_turn_until_pause_or_finish(Some(&tg_base)),
    )
    .await
    .expect("turn completion timeout")
    .unwrap();
    assert!(matches!(
        finished_1,
        ImBotTurnPauseOrFinish::Completed { ref assistant_summary, .. }
            if assistant_summary.contains("approved_by_im.txt")
    ));
    assert_eq!(
        std::fs::read_to_string(ws_secondary.join("approved_by_im.txt")).unwrap(),
        "verified-im-approval-payload"
    );

    // Verify model override (`custom-routed-v2`), reasoning effort (`high`), and `[Steer]:`
    // reached the loopback LLM HTTP server.
    {
        let captured = &llm_state.lock().unwrap().captured_requests;
        assert_eq!(captured.len(), 2);
        assert_eq!(captured[0]["model"], "custom-routed-v2");
        assert_eq!(captured[0]["reasoning_effort"], "high");
        let second_req_str = captured[1].to_string();
        assert!(
            second_req_str.contains("[Steer]: Keep final summary concise"),
            "second LLM request must contain injected mid-flight steer: {second_req_str}"
        );
    }

    // Turn 2 via Feishu: submit write request, receive approval pause, and `/deny` via Feishu.
    let feishu_submit = json!({
        "event": {
            "sender": { "sender_id": { "open_id": "ou_sec" } },
            "message": {
                "message_id": "om_201",
                "chat_id": "oc_bound_ops",
                "content": "{\"text\":\"@_user_1 Attempt writing blocked_by_im.txt\"}"
            }
        }
    });
    let (_, feishu_out1) = bridge
        .route_feishu_event(&feishu_submit.to_string(), Some(&tg_base))
        .await
        .unwrap();
    assert!(matches!(
        feishu_out1,
        Some(ref o) if matches!(o.effect, ImBotRouteEffect::StartTurn { .. })
    ));

    let pause_2 = tokio::time::timeout(
        Duration::from_secs(10),
        bridge.drive_active_turn_until_pause_or_finish(Some(&tg_base)),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(matches!(
        pause_2,
        ImBotTurnPauseOrFinish::AwaitingApproval { .. }
    ));

    let feishu_deny = json!({
        "event": {
            "sender": { "sender_id": { "open_id": "ou_sec" } },
            "message": {
                "message_id": "om_202",
                "chat_id": "oc_bound_ops",
                "content": "{\"text\":\"@_user_1 /deny\"}"
            }
        }
    });
    let (_, feishu_out2) = bridge
        .route_feishu_event(&feishu_deny.to_string(), Some(&tg_base))
        .await
        .unwrap();
    assert_eq!(
        feishu_out2.unwrap().effect,
        ImBotRouteEffect::ResolvePendingApproval { allow: false }
    );

    let finished_2 = tokio::time::timeout(
        Duration::from_secs(10),
        bridge.drive_active_turn_until_pause_or_finish(Some(&tg_base)),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(matches!(
        finished_2,
        ImBotTurnPauseOrFinish::Completed { .. }
    ));
    assert!(!ws_secondary.join("blocked_by_im.txt").exists());

    // Turn 3: start slow stream and send `/stop` via Feishu to verify live interruption.
    let feishu_slow = json!({
        "event": {
            "sender": { "sender_id": { "open_id": "ou_sec" } },
            "message": {
                "message_id": "om_203",
                "chat_id": "oc_bound_ops",
                "content": "{\"text\":\"Start long streaming audit\"}"
            }
        }
    });
    bridge
        .route_feishu_event(&feishu_slow.to_string(), Some(&tg_base))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;

    let feishu_stop = json!({
        "event": {
            "sender": { "sender_id": { "open_id": "ou_sec" } },
            "message": {
                "message_id": "om_204",
                "chat_id": "oc_bound_ops",
                "content": "{\"text\":\"/stop\"}"
            }
        }
    });
    let (_, stop_out) = bridge
        .route_feishu_event(&feishu_stop.to_string(), Some(&tg_base))
        .await
        .unwrap();
    assert_eq!(stop_out.unwrap().effect, ImBotRouteEffect::StopActiveTurn);

    let interrupted = tokio::time::timeout(
        Duration::from_secs(10),
        bridge.drive_active_turn_until_pause_or_finish(Some(&tg_base)),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(matches!(
        interrupted,
        ImBotTurnPauseOrFinish::Interrupted { .. }
    ));

    // Verify persisted `Store` state and bidirectional Telegram + Feishu deliveries.
    let persisted = store.load().unwrap();
    assert_eq!(
        persisted.preferences.im_bots.telegram.bound_chat_id,
        Some(8080)
    );
    assert_eq!(
        persisted.preferences.im_bots.telegram.last_update_offset,
        208
    );
    assert_eq!(
        persisted.preferences.reasoning_effort,
        ReasoningEffort::High
    );
    let active_sess = &persisted.sessions[&persisted.active_id];
    assert_eq!(active_sess.model.as_deref(), Some("custom-routed-v2"));
    assert!(active_sess
        .messages
        .iter()
        .any(|m| m.role == Role::Assistant && m.content.contains("approved_by_im.txt")));

    {
        let channels = im_state.lock().unwrap();
        assert!(channels
            .telegram_sent
            .iter()
            .any(|(cid, txt)| *cid == 8080 && txt.contains("Approval Required")));
        assert!(channels
            .telegram_sent
            .iter()
            .any(|(cid, txt)| *cid == 8080 && txt.contains("Tool Milestone")));
        assert!(channels
            .telegram_sent
            .iter()
            .any(|(cid, txt)| *cid == 8080 && txt.contains("Task Completed")));
        assert!(channels
            .feishu_cards
            .iter()
            .any(|c| c["card"]["header"]["template"] == "orange"));
        assert!(channels
            .feishu_cards
            .iter()
            .any(|c| c["card"]["header"]["template"] == "green"));
    }

    bridge.shutdown().await.unwrap();
    let _ = stop_im.send(());
    let _ = stop_llm.send(());
}

#[tokio::test]
async fn headless_due_automations_executes_live_git_worktree_turn_persists_memory_and_deduplicates_registry(
) {
    let temp = tempfile::tempdir().unwrap();
    let state_root = temp.path().join("state-root");
    let git_ws = temp.path().join("git-project");
    let scratch_ws = temp.path().join("scratch-project");
    std::fs::create_dir_all(&state_root).unwrap();
    std::fs::create_dir_all(&git_ws).unwrap();
    std::fs::create_dir_all(&scratch_ws).unwrap();

    init_git_repo(&git_ws);
    std::fs::write(scratch_ws.join("notes.md"), "# Scratchpad Notes\n").unwrap();

    let memory_file = temp.path().join("auto-memory").join("nightly.md");
    std::fs::create_dir_all(memory_file.parent().unwrap()).unwrap();
    std::fs::write(
        &memory_file,
        "- [01-01 00:00 UTC] (completed) baseline seed note\n",
    )
    .unwrap();

    let (llm_base, llm_state, stop_llm) = spawn_scripted_sse_llm_server(vec![
        MockSseScript::Text("Git worktree audit clean: 0 regressions detected.".into()),
        MockSseScript::Text("Scratchpad cron digest generated cleanly.".into()),
    ])
    .await;

    // Register both workspaces in `ProjectRegistryStore`.
    let reg_store = ProjectRegistryStore::for_root(state_root.clone());
    let mut registry = reg_store.load().unwrap();
    let canon_git_ws = registry.upsert(git_ws.clone(), Some("Git Project".into()), None, 100);
    let canon_scratch_ws = registry.upsert(
        scratch_ws.clone(),
        Some("Scratch Project".into()),
        None,
        200,
    );
    reg_store.save(&registry).unwrap();

    let now_secs = 1_750_000_000u64;

    // Workspace A (`canon_git_ws`):
    // 1. Due `Schedule` job with `use_worktree: true` and `codex_memory_path`
    // 2. Non-schedule `GitCommit` job (must be ignored by scheduled runner)
    // 3. Future `Schedule` job (must be ignored until due)
    let store_a = Store::for_workspace_in_root(&state_root, &canon_git_ws);
    let mut state_a = SavedDesktop::default();
    state_a.preferences.api_base = Some(llm_base.clone());
    state_a.preferences.model = "local-bg-model".into();
    state_a.automations.push(Automation {
        id: "git-due-1".into(),
        name: "Worktree Audit".into(),
        prompt: "Audit repository invariants".into(),
        minutes: 45,
        enabled: true,
        next_run: now_secs - 60,
        schedule_kind: AutomationScheduleKind::Interval,
        trigger_kind: AutomationTriggerKind::Schedule,
        use_worktree: true,
        workspace_dir: Some(canon_git_ws.to_string_lossy().into_owned()),
        codex_memory_path: Some(memory_file.to_string_lossy().into_owned()),
        ..Automation::default()
    });
    state_a.automations.push(Automation {
        id: "git-event-skip".into(),
        name: "Commit Hook".into(),
        prompt: "Review commit".into(),
        enabled: true,
        next_run: 0,
        trigger_kind: AutomationTriggerKind::GitCommit,
        ..Automation::default()
    });
    state_a.automations.push(Automation {
        id: "git-future-skip".into(),
        name: "Tomorrow Job".into(),
        prompt: "Future task".into(),
        minutes: 60,
        enabled: true,
        next_run: now_secs + 86_400,
        schedule_kind: AutomationScheduleKind::Interval,
        trigger_kind: AutomationTriggerKind::Schedule,
        ..Automation::default()
    });
    store_a.save(&state_a).unwrap();

    // Workspace B (`canon_scratch_ws`): non-Git workspace with `use_worktree: true`
    // (must gracefully fall back to direct `base_ws` execution) and a 5-field `Cron` schedule.
    let store_b = Store::for_workspace_in_root(&state_root, &canon_scratch_ws);
    let mut state_b = SavedDesktop::default();
    state_b.preferences.api_base = Some(llm_base);
    state_b.preferences.model = "local-bg-model".into();
    state_b.automations.push(Automation {
        id: "scratch-cron-1".into(),
        name: "Scratch Cron Digest".into(),
        prompt: "Summarize scratchpad notes".into(),
        minutes: 15,
        enabled: true,
        next_run: now_secs - 10,
        schedule_kind: AutomationScheduleKind::Cron,
        cron_expr: "*/15 * * * *".into(),
        trigger_kind: AutomationTriggerKind::Schedule,
        use_worktree: true,
        workspace_dir: Some(canon_scratch_ws.to_string_lossy().into_owned()),
        ..Automation::default()
    });
    store_b.save(&state_b).unwrap();

    // Pass `canon_git_ws` again in `extra_workspaces` to verify FNV-1a `visited_state_dirs`
    // deduplication prevents running Workspace A twice.
    let executed = run_due_scheduled_automations_for_state_root(
        &state_root,
        std::slice::from_ref(&canon_git_ws),
        now_secs,
        false,
    )
    .await
    .unwrap();
    assert_eq!(executed, 2);

    // Verify Workspace A live Git worktree execution, persisted session, inbox, and memory sync.
    let after_a = store_a.load().unwrap();
    assert_eq!(after_a.automation_runs.len(), 1);
    assert!(!after_a.automation_runs[0].dry_run);
    assert_eq!(after_a.automation_runs[0].status, "completed");
    assert_eq!(
        after_a.automation_runs[0].summary,
        "Git worktree audit clean: 0 regressions detected."
    );
    assert!(after_a.automations[0].next_run >= now_secs + 45 * 60);
    assert_eq!(after_a.automations[2].next_run, now_secs + 86_400);

    assert_eq!(after_a.automation_inbox.len(), 1);
    let inbox_a = &after_a.automation_inbox[0];
    assert!(inbox_a.unread);
    let wt_path_str = inbox_a
        .worktree_path
        .as_deref()
        .expect("detached Git worktree path must be recorded");
    let wt_path = std::path::PathBuf::from(wt_path_str);
    assert_ne!(wt_path, canon_git_ws);
    assert!(wt_path.join("README.md").is_file());

    let auto_sess_a = &after_a.sessions[&inbox_a.session_id];
    assert_eq!(auto_sess_a.title, "[Auto] Worktree Audit");
    assert!(auto_sess_a
        .messages
        .iter()
        .any(|m| m.role == Role::Assistant && m.content.contains("Git worktree audit clean")));

    // Clean up detached worktree created during test.
    let _ = cnx_runtime::worktree::remove_thread_worktree(
        &canon_git_ws,
        &wt_path,
        inbox_a.worktree_branch.as_deref(),
        true,
    );

    let updated_memory = std::fs::read_to_string(&memory_file).unwrap();
    assert!(updated_memory.contains("baseline seed note"));
    assert!(updated_memory.contains("(completed) Git worktree audit clean"));

    // Verify `[Automation Memory — Persistent Context Across Runs]` was sent to the LLM.
    {
        let reqs = &llm_state.lock().unwrap().captured_requests;
        assert_eq!(reqs.len(), 2);
        let all_reqs_json = serde_json::to_string(reqs).unwrap();
        assert!(all_reqs_json.contains("Automation Memory"));
        assert!(all_reqs_json.contains("baseline seed note"));
    }

    // Verify Workspace B non-Git fallback and Cron `next_run` alignment (`% 900 == 0`).
    let after_b = store_b.load().unwrap();
    assert_eq!(after_b.automation_runs.len(), 1);
    assert_eq!(after_b.automation_runs[0].status, "completed");
    assert!(after_b.automation_inbox[0].worktree_path.is_none());
    assert!(after_b.automations[0].next_run > now_secs);
    assert_eq!((after_b.automations[0].next_run / 60) % 15, 0);

    let _ = stop_llm.send(());
}

#[tokio::test]
async fn headless_due_automations_respects_quiet_hours_and_global_pause_guards() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::for_path(dir.path().join("desktop.json"));
    let mut state = SavedDesktop::default();
    state.preferences.automations_paused_all = true;
    state.preferences.automation_quiet_hours = Some((23, 7));
    state.automations.push(Automation {
        id: "guarded-job".into(),
        name: "Guarded Audit".into(),
        prompt: "Check health".into(),
        minutes: 30,
        enabled: true,
        next_run: 100,
        schedule_kind: AutomationScheduleKind::Interval,
        trigger_kind: AutomationTriggerKind::Schedule,
        workspace_dir: Some(dir.path().to_string_lossy().into_owned()),
        ..Automation::default()
    });
    store.save(&state).unwrap();

    // 1. Paused globally -> skips even outside quiet hours (12:00).
    assert_eq!(
        run_due_scheduled_automations_for_store_at_hour(&store, 500, 12, true)
            .await
            .unwrap(),
        0
    );
    assert_eq!(store.load().unwrap().automations[0].next_run, 100);

    // 2. Unpause globally, but test inside midnight-wrapping quiet hours (23:00 and 02:00).
    let mut unpaused = store.load().unwrap();
    unpaused.preferences.automations_paused_all = false;
    store.save(&unpaused).unwrap();

    for quiet_hour in [23u8, 2u8] {
        assert_eq!(
            run_due_scheduled_automations_for_store_at_hour(&store, 500, quiet_hour, true)
                .await
                .unwrap(),
            0
        );
    }
    assert_eq!(store.load().unwrap().automations[0].next_run, 100);

    // 3. Outside quiet hours (09:00) -> executes immediately and advances `next_run`.
    assert_eq!(
        run_due_scheduled_automations_for_store_at_hour(&store, 500, 9, true)
            .await
            .unwrap(),
        1
    );
    let after = store.load().unwrap();
    assert!(after.automations[0].next_run > 500);
    assert_eq!(after.automation_runs.len(), 1);
}
