//! Closed-loop integration tests for bidirectional IM bot transport/routing (`im_bot`)
//! and cross-platform unattended background automation scheduler descriptors (`bg_scheduler`).

use cnx_integrations::bg_scheduler::{
    inspect_os_background_scheduler_status_in, linux_systemd_paths_in, macos_plist_path_in,
    remove_os_background_scheduler_descriptors_in, resolve_automation_runner_executable_from,
    windows_schtask_manifest_path_in, write_os_background_scheduler_descriptors_in,
    TargetSchedulerOs, LINUX_SYSTEMD_UNIT_NAME, MACOS_LAUNCH_AGENT_LABEL, WINDOWS_SCHTASK_NAME,
};
use cnx_integrations::im_bot::{
    generate_bot_bind_code, poll_telegram_updates_once, send_feishu_webhook_card,
    send_telegram_bot_message, verify_or_parse_feishu_event, FeishuBotChannelConfig,
    ImBotGatewayConfig, InboundBotAction, TelegramBotChannelConfig,
};
use cnx_providers::proxy::ProxyConfig;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn loopback_no_proxy_config() -> ProxyConfig {
    ProxyConfig {
        no_proxy: "127.0.0.1,localhost".into(),
        ..Default::default()
    }
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Option<(String, String)> {
    let mut buf = Vec::with_capacity(16 * 1024);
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

struct MockTelegramState {
    update_batches: VecDeque<Value>,
    observed_offsets: Vec<String>,
    delivered_messages: Vec<(i64, String)>,
}

async fn spawn_mock_telegram_server(
    batches: Vec<Value>,
) -> (
    String,
    Arc<Mutex<MockTelegramState>>,
    tokio::sync::oneshot::Sender<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(MockTelegramState {
        update_batches: VecDeque::from(batches),
        observed_offsets: Vec::new(),
        delivered_messages: Vec::new(),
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
                        let path_and_query = req_line.split_whitespace().nth(1).unwrap_or("");
                        let resp_json = if path_and_query.contains("/getUpdates") {
                            let offset_val = path_and_query
                                .split('?')
                                .nth(1)
                                .unwrap_or("")
                                .split('&')
                                .find_map(|kv| kv.strip_prefix("offset="))
                                .unwrap_or("missing")
                                .to_string();
                            let mut guard = st.lock().unwrap();
                            guard.observed_offsets.push(offset_val);
                            guard
                                .update_batches
                                .pop_front()
                                .unwrap_or_else(|| json!({"ok": true, "result": []}))
                        } else if path_and_query.ends_with("/sendMessage") {
                            if let Ok(parsed) = serde_json::from_str::<Value>(&body) {
                                let cid = parsed["chat_id"].as_i64().unwrap_or(0);
                                let txt = parsed["text"].as_str().unwrap_or("").to_string();
                                st.lock().unwrap().delivered_messages.push((cid, txt));
                            }
                            json!({"ok": true, "result": {"message_id": 9001}})
                        } else {
                            json!({"ok": false, "description": "unknown route"})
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

    (format!("http://127.0.0.1:{}", addr.port()), state, stop_tx)
}

#[tokio::test]
async fn telegram_long_poll_and_send_message_closed_loop_over_loopback_http() {
    let ws_root = tempfile::tempdir().unwrap();
    let allowed_repo = ws_root.path().join("allowed-repo");
    let allowed_nested = allowed_repo.join("crates").join("service");
    let forbidden_repo = ws_root.path().join("forbidden-repo");
    std::fs::create_dir_all(&allowed_nested).unwrap();
    std::fs::create_dir_all(&forbidden_repo).unwrap();

    let bind_code = generate_bot_bind_code();
    assert_eq!(bind_code.len(), 6);
    assert!(bind_code.chars().all(|c| c.is_ascii_digit()));

    let batch_1 = json!({
        "ok": true,
        "result": [
            {
                "update_id": 100,
                "message": {
                    "message_id": 1,
                    "from": { "username": "intruder" },
                    "chat": { "id": 9999 },
                    "text": "run unauthorized prompt"
                }
            },
            {
                "update_id": 101,
                "message": {
                    "message_id": 2,
                    "from": { "username": "intruder" },
                    "chat": { "id": 9999 },
                    "text": "/bind 000000"
                }
            },
            {
                "update_id": 102,
                "message": {
                    "message_id": 3,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": format!("/bind {bind_code}")
                }
            },
            {
                "update_id": 103,
                "message": {
                    "message_id": 4,
                    "from": { "username": "intruder" },
                    "chat": { "id": 9999 },
                    "text": format!("/bind {bind_code}")
                }
            }
        ]
    });

    let batch_2 = json!({
        "ok": true,
        "result": [
            {
                "update_id": 104,
                "message": {
                    "message_id": 5,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": format!("/use {}", forbidden_repo.display())
                }
            },
            {
                "update_id": 105,
                "message": {
                    "message_id": 6,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": format!("/use {}", allowed_nested.display())
                }
            },
            {
                "update_id": 106,
                "message": {
                    "message_id": 7,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": "/model"
                }
            },
            {
                "update_id": 107,
                "message": {
                    "message_id": 8,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": "/model glm-5.2"
                }
            },
            {
                "update_id": 108,
                "message": {
                    "message_id": 9,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": "/think invalid_level"
                }
            },
            {
                "update_id": 109,
                "message": {
                    "message_id": 10,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": "/think xhigh"
                }
            },
            {
                "update_id": 110,
                "message": {
                    "message_id": 11,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": "/approve"
                }
            },
            {
                "update_id": 111,
                "message": {
                    "message_id": 12,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": "/deny"
                }
            },
            {
                "update_id": 112,
                "message": {
                    "message_id": 13,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": "/stop"
                }
            },
            {
                "update_id": 113,
                "message": {
                    "message_id": 14,
                    "from": { "username": "lead_dev" },
                    "chat": { "id": 4242 },
                    "text": "Run integration regression checks"
                }
            }
        ]
    });

    let (base_url, mock_state, stop_tx) = spawn_mock_telegram_server(vec![batch_1, batch_2]).await;
    let proxy = loopback_no_proxy_config();
    let mut cfg = ImBotGatewayConfig {
        enabled: true,
        pending_bind_code: bind_code,
        allowed_workspaces: vec![allowed_repo.to_string_lossy().into_owned()],
        telegram: TelegramBotChannelConfig {
            enabled: true,
            bot_token: "123456:TEST_LOOPBACK_TOKEN".into(),
            ..Default::default()
        },
        ..Default::default()
    };

    // Poll tick 1: pairing lifecycle & one-time bind code consumption.
    let tick1 = poll_telegram_updates_once(&mut cfg, &proxy, Some(&base_url))
        .await
        .unwrap();
    assert_eq!(cfg.telegram.last_update_offset, 104);
    assert_eq!(cfg.telegram.bound_chat_id, Some(4242));
    assert_eq!(cfg.telegram.bound_username, "lead_dev");
    assert!(cfg.pending_bind_code.is_empty());
    assert_eq!(tick1.len(), 4);
    assert!(matches!(
        tick1[0],
        (9999, InboundBotAction::UnauthorizedReply { .. })
    ));
    assert!(matches!(
        tick1[1],
        (9999, InboundBotAction::UnauthorizedReply { .. })
    ));
    assert_eq!(
        tick1[2],
        (
            4242,
            InboundBotAction::BoundSuccess {
                channel: "telegram",
                chat_label: "lead_dev".into(),
            }
        )
    );
    // Replay of the consumed bind code from another chat must fail without hijacking binding.
    assert!(matches!(
        tick1[3],
        (9999, InboundBotAction::UnauthorizedReply { .. })
    ));
    assert_eq!(cfg.telegram.bound_chat_id, Some(4242));

    send_telegram_bot_message(
        &cfg.telegram.bot_token,
        4242,
        "Paired lead_dev successfully.",
        &proxy,
        Some(&base_url),
    )
    .await
    .unwrap();

    // Poll tick 2: offset advances to 104, routing all slash commands and task submission.
    let tick2 = poll_telegram_updates_once(&mut cfg, &proxy, Some(&base_url))
        .await
        .unwrap();
    assert_eq!(cfg.telegram.last_update_offset, 114);
    assert_eq!(tick2.len(), 10);
    assert!(matches!(
        tick2[0].1,
        InboundBotAction::UnauthorizedReply { .. }
    ));
    assert_eq!(
        tick2[1].1,
        InboundBotAction::SwitchWorkspace {
            workspace: allowed_nested.to_string_lossy().into_owned()
        }
    );
    assert!(matches!(
        tick2[2].1,
        InboundBotAction::UnauthorizedReply { ref message } if message.contains("Usage: /model")
    ));
    assert_eq!(
        tick2[3].1,
        InboundBotAction::SwitchModel {
            model: "glm-5.2".into()
        }
    );
    assert!(matches!(
        tick2[4].1,
        InboundBotAction::UnauthorizedReply { ref message } if message.contains("Usage: /think")
    ));
    assert_eq!(
        tick2[5].1,
        InboundBotAction::SwitchThinkingEffort {
            effort: "xhigh".into()
        }
    );
    assert_eq!(tick2[6].1, InboundBotAction::ApprovePending { allow: true });
    assert_eq!(
        tick2[7].1,
        InboundBotAction::ApprovePending { allow: false }
    );
    assert_eq!(tick2[8].1, InboundBotAction::StopActiveTurn);
    assert_eq!(
        tick2[9].1,
        InboundBotAction::SubmitPrompt {
            request_id: "bot-telegram-14".into(),
            prompt: "Run integration regression checks".into(),
            workspace_override: Some(allowed_nested.to_string_lossy().into_owned()),
        }
    );

    // Outbound message > 3900 chars is safely clipped to Telegram's limit.
    let oversized = "X".repeat(4500);
    send_telegram_bot_message(
        &cfg.telegram.bot_token,
        4242,
        &oversized,
        &proxy,
        Some(&base_url),
    )
    .await
    .unwrap();

    let recorded = mock_state.lock().unwrap();
    assert_eq!(recorded.observed_offsets, vec!["0", "104"]);
    assert_eq!(recorded.delivered_messages.len(), 2);
    assert_eq!(
        recorded.delivered_messages[0],
        (4242, "Paired lead_dev successfully.".into())
    );
    assert_eq!(recorded.delivered_messages[1].0, 4242);
    assert_eq!(recorded.delivered_messages[1].1.chars().count(), 3900);
    drop(recorded);
    let _ = stop_tx.send(());
}

#[tokio::test]
async fn feishu_v2_challenge_group_mention_pairing_and_interactive_card_webhook_closed_loop() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let cards: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let cards_clone = Arc::clone(&cards);
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let store = Arc::clone(&cards_clone);
                    tokio::spawn(async move {
                        if let Some((_, body)) = read_http_request(&mut stream).await {
                            if let Ok(val) = serde_json::from_str::<Value>(&body) {
                                store.lock().unwrap().push(val);
                            }
                        }
                        let resp = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"code\":0}\n";
                        let _ = stream.write_all(resp).await;
                        let _ = stream.shutdown().await;
                    });
                }
            }
        }
    });

    let webhook_url = format!(
        "http://127.0.0.1:{}/open-apis/bot/v2/hook/test",
        addr.port()
    );
    let mut cfg = ImBotGatewayConfig {
        enabled: true,
        pending_bind_code: "739184".into(),
        feishu: FeishuBotChannelConfig {
            enabled: true,
            webhook_url,
            ..Default::default()
        },
        ..Default::default()
    };

    // 1. Handshake URL verification challenge
    let (challenge, act0) =
        verify_or_parse_feishu_event(&mut cfg, r#"{"challenge":"feishu_handshake_token"}"#)
            .unwrap();
    assert_eq!(
        challenge,
        Some(json!({"challenge": "feishu_handshake_token"}))
    );
    assert!(act0.is_none());

    // 2. Unbound group message rejected
    let unbound_ev = json!({
        "event": {
            "sender": { "sender_id": { "open_id": "ou_alpha" } },
            "message": {
                "message_id": "om_10",
                "chat_id": "oc_team_room",
                "content": "{\"text\":\"@_user_1 /status\"}"
            }
        }
    });
    let (_, act1) = verify_or_parse_feishu_event(&mut cfg, &unbound_ev.to_string()).unwrap();
    assert!(matches!(
        act1,
        Some((_, InboundBotAction::UnauthorizedReply { .. }))
    ));

    // 3. Group @mention `/bind` pairs `oc_team_room` and strips `@_user_1`
    let bind_ev = json!({
        "event": {
            "sender": { "sender_id": { "open_id": "ou_alpha" } },
            "message": {
                "message_id": "om_11",
                "chat_id": "oc_team_room",
                "content": "{\"text\":\"@_user_1   @_user_2 /bind 739184\"}"
            }
        }
    });
    let (_, act2) = verify_or_parse_feishu_event(&mut cfg, &bind_ev.to_string()).unwrap();
    assert_eq!(
        act2,
        Some((
            "oc_team_room".into(),
            InboundBotAction::BoundSuccess {
                channel: "feishu",
                chat_label: "ou_alpha".into(),
            }
        ))
    );
    assert_eq!(cfg.feishu.bound_open_chat_id, "oc_team_room");

    // 4. Subsequent prompt from bound group routes cleanly
    let prompt_ev = json!({
        "event": {
            "sender": { "sender_id": { "open_id": "ou_alpha" } },
            "message": {
                "message_id": "om_12",
                "chat_id": "oc_team_room",
                "content": "{\"text\":\"@_user_1 Check workspace build health\"}"
            }
        }
    });
    let (_, act3) = verify_or_parse_feishu_event(&mut cfg, &prompt_ev.to_string()).unwrap();
    assert_eq!(
        act3,
        Some((
            "oc_team_room".into(),
            InboundBotAction::SubmitPrompt {
                request_id: "bot-feishu-om_12".into(),
                prompt: "Check workspace build health".into(),
                workspace_override: None,
            }
        ))
    );

    // 5. Deliver approval (orange), completion (green), and failure (red) interactive cards
    let proxy = loopback_no_proxy_config();
    send_feishu_webhook_card(
        &cfg.feishu,
        "Approval Needed",
        "approval",
        "Tool `write_file` requests write permission.",
        &proxy,
    )
    .await
    .unwrap();
    send_feishu_webhook_card(
        &cfg.feishu,
        "Task Completed",
        "completed",
        "All checks passed.",
        &proxy,
    )
    .await
    .unwrap();
    send_feishu_webhook_card(
        &cfg.feishu,
        "Task Failed",
        "failed",
        "Sandbox command exited 1.",
        &proxy,
    )
    .await
    .unwrap();

    let captured = cards.lock().unwrap();
    assert_eq!(captured.len(), 3);
    assert_eq!(captured[0]["card"]["header"]["template"], "orange");
    assert_eq!(captured[1]["card"]["header"]["template"], "green");
    assert_eq!(captured[2]["card"]["header"]["template"], "red");
    assert_eq!(
        captured[1]["card"]["header"]["title"]["content"],
        "Task Completed"
    );
    drop(captured);
    let _ = stop_tx.send(());
}

#[test]
fn cross_platform_bg_scheduler_descriptors_and_due_automations_subprocess_closed_loop() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home & profile");
    let bin_dir = temp.path().join("app bundle").join("MacOS");
    std::fs::create_dir_all(&bin_dir).unwrap();

    // Verify `resolve_automation_runner_executable_from` prefers sibling `cnx-cli` over GUI binary.
    let gui_bin = bin_dir.join("codex-native");
    std::fs::write(&gui_bin, b"stub-gui").unwrap();
    assert_eq!(resolve_automation_runner_executable_from(&gui_bin), gui_bin);

    let sibling_cli = bin_dir.join("cnx-cli");
    #[cfg(unix)]
    let marker_file = temp.path().join("due-automations-ran.txt");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = format!(
            "#!/bin/sh\nprintf '%s' \"$1\" > \"{}\"\n",
            marker_file.display()
        );
        std::fs::write(&sibling_cli, script).unwrap();
        std::fs::set_permissions(&sibling_cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&sibling_cli, b"stub-cli").unwrap();
    }

    let resolved_runner = resolve_automation_runner_executable_from(&gui_bin);
    assert_eq!(resolved_runner, sibling_cli);

    // 1. macOS LaunchAgent lifecycle
    assert!(!inspect_os_background_scheduler_status_in(&home, TargetSchedulerOs::MacOs).installed);
    let mac_installed = write_os_background_scheduler_descriptors_in(
        &home,
        &resolved_runner,
        TargetSchedulerOs::MacOs,
    )
    .unwrap();
    assert!(mac_installed.installed);
    let plist_path = macos_plist_path_in(&home);
    assert!(plist_path.is_file());
    let plist_xml = std::fs::read_to_string(&plist_path).unwrap();
    assert!(plist_xml.contains(MACOS_LAUNCH_AGENT_LABEL));
    assert!(plist_xml.contains("home &amp; profile"));
    assert!(plist_xml.contains("<string>--run-due-automations</string>"));

    // 2. Linux systemd --user service + timer lifecycle
    assert!(!inspect_os_background_scheduler_status_in(&home, TargetSchedulerOs::Linux).installed);
    let linux_installed = write_os_background_scheduler_descriptors_in(
        &home,
        &resolved_runner,
        TargetSchedulerOs::Linux,
    )
    .unwrap();
    assert!(linux_installed.installed);
    let (svc_path, timer_path) = linux_systemd_paths_in(&home);
    let svc_text = std::fs::read_to_string(&svc_path).unwrap();
    let timer_text = std::fs::read_to_string(&timer_path).unwrap();
    assert!(svc_text.contains("--run-due-automations"));
    assert!(timer_text.contains(&format!("Unit={LINUX_SYSTEMD_UNIT_NAME}.service")));

    // 3. Windows Task Scheduler descriptor lifecycle
    assert!(
        !inspect_os_background_scheduler_status_in(&home, TargetSchedulerOs::Windows).installed
    );
    let win_installed = write_os_background_scheduler_descriptors_in(
        &home,
        &resolved_runner,
        TargetSchedulerOs::Windows,
    )
    .unwrap();
    assert!(win_installed.installed);
    let win_manifest = windows_schtask_manifest_path_in(&home);
    let win_args: Vec<String> =
        serde_json::from_slice(&std::fs::read(&win_manifest).unwrap()).unwrap();
    assert!(win_args.contains(&WINDOWS_SCHTASK_NAME.to_string()));
    assert!(win_args
        .iter()
        .any(|a| a.ends_with("--run-due-automations")));

    // 4. Execute the resolved runner binary with the scheduled `--run-due-automations` argument
    // extracted from the systemd ExecStart line on Unix to verify closed-loop invocation.
    #[cfg(unix)]
    {
        let exec_line = svc_text
            .lines()
            .find_map(|l| l.strip_prefix("ExecStart="))
            .expect("ExecStart line in systemd unit");
        let (quoted_bin, flag) = exec_line.rsplit_once(' ').expect("quoted binary and flag");
        let unquoted_bin = std::path::PathBuf::from(quoted_bin.trim_matches('"'));
        assert_eq!(unquoted_bin, resolved_runner);
        assert_eq!(flag, "--run-due-automations");
        let status = std::process::Command::new(&unquoted_bin)
            .arg(flag)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read_to_string(&marker_file).unwrap(),
            "--run-due-automations"
        );
    }

    // 5. Clean removal across all 3 target OS descriptors
    for os in [
        TargetSchedulerOs::MacOs,
        TargetSchedulerOs::Linux,
        TargetSchedulerOs::Windows,
    ] {
        let after_rm = remove_os_background_scheduler_descriptors_in(&home, os).unwrap();
        assert!(!after_rm.installed);
    }
    assert!(!plist_path.exists());
    assert!(!svc_path.exists());
    assert!(!timer_path.exists());
    assert!(!win_manifest.exists());
}
