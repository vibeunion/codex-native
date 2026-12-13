use base64::Engine as _;
use cnx_integrations::remote_control::{
    e2ee::RelayE2eeKey,
    relay_client::{encode_client_ws_frame, run_single_relay_session_over_transport},
    ws_http::{read_ws_frame, WsOpcode},
    ReachableRemoteUrls, RelayConnectionState, RemoteControlConfig, RemoteControlGateway,
    RemoteHostSnapshot, RemoteInboundCommand, RemoteQrChannel,
};
use cnx_protocol::relay_api::{
    IssueLicenseResponse, RelayQuotaSnapshot, RelayTier, RenewLicenseResponse,
    WS_CLOSE_LICENSE_EXPIRED, WS_CLOSE_QUOTA_EXCEEDED,
};
use cnx_relayd::{ledger::LicenseLedger, serve_relay_connection, RelayState};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};

async fn duplex_http_json(
    state: &Arc<RelayState>,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (u16, Value) {
    let (mut client, server) = tokio::io::duplex(65536);
    let st = Arc::clone(state);
    let srv_task = tokio::spawn(async move { serve_relay_connection(server, st).await });

    let body_bytes = body
        .map(|v| serde_json::to_vec(&v).unwrap())
        .unwrap_or_default();
    let auth_line = bearer
        .map(|b| format!("Authorization: Bearer {b}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\n\
         Host: localhost\r\n\
         {auth_line}\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body_bytes.len()
    );
    client.write_all(req.as_bytes()).await.unwrap();
    if !body_bytes.is_empty() {
        client.write_all(&body_bytes).await.unwrap();
    }
    srv_task.await.unwrap().unwrap();
    let mut resp = Vec::new();
    client.read_to_end(&mut resp).await.unwrap();
    let resp_str = String::from_utf8_lossy(&resp);
    let (head, json_body) = resp_str.split_once("\r\n\r\n").unwrap();
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let parsed: Value = serde_json::from_str(json_body).unwrap_or_else(|_| json!({}));
    (status, parsed)
}

async fn connect_mobile_duplex_ws(
    state: &Arc<RelayState>,
    room_slug: &str,
) -> (DuplexStream, tokio::task::JoinHandle<anyhow::Result<()>>) {
    let (mut client, server) = tokio::io::duplex(256 * 1024);
    let st = Arc::clone(state);
    let srv_task = tokio::spawn(async move { serve_relay_connection(server, st).await });

    let req = format!(
        "GET /v1/client?room={room_slug} HTTP/1.1\r\n\
         Host: localhost\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    client.write_all(req.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    loop {
        let n = client.read(&mut b).await.unwrap();
        assert!(n > 0);
        head.push(b[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    assert!(String::from_utf8_lossy(&head).contains("101 Switching Protocols"));
    (client, srv_task)
}

#[tokio::test]
async fn e2ee_blind_relay_full_lifecycle_pairing_command_voice_wal_flush_and_4002_4003_cutoffs() {
    let dir = tempfile::tempdir().unwrap();
    let admin_secret = "adm_test_webhook_secret_2026";
    let ledger = LicenseLedger::open(&dir.path().join("relayd.db")).unwrap();
    let state = RelayState::new(Arc::clone(&ledger), admin_secret.into());

    // 0. Verify Mobile PWA served at GET / includes WebCrypto AES-GCM E2EE support
    {
        let (mut c, s) = tokio::io::duplex(131072);
        let st = Arc::clone(&state);
        let t = tokio::spawn(async move { serve_relay_connection(s, st).await });
        c.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        t.await.unwrap().unwrap();
        let mut pwa_bytes = Vec::new();
        c.read_to_end(&mut pwa_bytes).await.unwrap();
        let pwa_html = String::from_utf8_lossy(&pwa_bytes);
        assert!(pwa_html.contains("HTTP/1.1 200 OK"));
        assert!(pwa_html.contains("AES-GCM"));
        assert!(pwa_html.contains("/v1/client?room="));
    }

    // 1. Unauthorized webhook call must return 401
    let (unauth_code, _) = duplex_http_json(
        &state,
        "POST",
        "/admin/v1/licenses/issue",
        Some("wrong"),
        Some(json!({"tier": "trial"})),
    )
    .await;
    assert_eq!(unauth_code, 401);

    // 2. Issue a Trial license with tight max_frame_bytes (4096B) and monthly_quota_bytes (12_000B)
    let (code, issue_json) = duplex_http_json(
        &state,
        "POST",
        "/admin/v1/licenses/issue",
        Some(admin_secret),
        Some(json!({
            "tier": "trial",
            "duration_days": 7,
            "monthly_quota_bytes": 12000,
            "max_frame_bytes": 4096,
            "external_ref": "stripe_sub_e2e_01"
        })),
    )
    .await;
    assert_eq!(code, 201);
    let issued: IssueLicenseResponse = serde_json::from_value(issue_json).unwrap();
    assert!(issued.license_key.starts_with("cnxp_"));
    let room_slug = issued.quota.room_slug.clone();

    // 3. Boot Desktop Host RemoteControlGateway + outbound E2EE Relay session over duplex stream
    let gw = Arc::new(RemoteControlGateway::new(dir.path().join("devices.json")));
    gw.set_audio_transcriber(Some(Arc::new(|bytes: &[u8], hint: &str| {
        Ok(format!("whisper_ok:{}:{hint}", bytes.len()))
    })));
    gw.publish_snapshot(RemoteHostSnapshot {
        host_name: "MacStudio".into(),
        workspace_name: "codex-native".into(),
        voice_transcribe_available: true,
        ..Default::default()
    });
    let rc_cfg = RemoteControlConfig {
        enabled: true,
        relay_enabled: true,
        relay_endpoint: "ws://localhost:8790".into(),
        qr_channel: RemoteQrChannel::RelayPro,
        ..Default::default()
    };
    gw.issue_pairing_challenge();

    let (host_client_io, host_server_io) = tokio::io::duplex(256 * 1024);
    let st_host = Arc::clone(&state);
    let _host_srv_task = tokio::spawn(async move {
        let _ = serve_relay_connection(host_server_io, st_host).await;
    });
    let gw_host = Arc::clone(&gw);
    let lic_host = issued.license_key.clone();
    let host_client_task = tokio::spawn(async move {
        run_single_relay_session_over_transport(host_client_io, gw_host, lic_host).await;
    });

    // Wait for Host tunnel to connect & receive RelayWelcome quota
    let mut connected = false;
    for _ in 0..50 {
        let st = gw.relay_status();
        if st.state == RelayConnectionState::Connected && st.quota.is_some() {
            connected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(connected, "Host failed to connect to cnx-relayd");

    // 4. Generate the RelayPro QR URL and extract #room=...&k=...&pair=... like Mobile PWA
    let (qr_url, _, _) = gw
        .active_pairing_qr_for_channel(
            RemoteQrChannel::RelayPro,
            &rc_cfg,
            &ReachableRemoteUrls::default(),
        )
        .expect("RelayPro QR");
    let (_, fragment) = qr_url.split_once('#').expect("fragment");
    let mut frag_room = String::new();
    let mut frag_k = String::new();
    let mut frag_pair = String::new();
    for kv in fragment.split('&') {
        if let Some((k, v)) = kv.split_once('=') {
            match k {
                "room" => frag_room = v.to_string(),
                "k" => frag_k = v.to_string(),
                "pair" => frag_pair = v.to_string(),
                _ => {}
            }
        }
    }
    assert_eq!(frag_room, room_slug);
    let mobile_key = RelayE2eeKey::from_base64url(&frag_k).unwrap();

    // 5. Connect Mobile client to /v1/client?room=... and execute E2EE pairing
    let (mut mobile_ws, _mob_srv_task) = connect_mobile_duplex_ws(&state, &frag_room).await;
    let pair_plain = serde_json::to_vec(&json!({
        "req_id": "1",
        "op": "pair",
        "code": frag_pair,
        "device_name": "iPhone 17 Pro"
    }))
    .unwrap();
    let pair_cipher = mobile_key.encrypt_frame(&pair_plain).unwrap();
    mobile_ws
        .write_all(&encode_client_ws_frame(WsOpcode::Binary, &pair_cipher))
        .await
        .unwrap();

    let pair_reply_frame =
        tokio::time::timeout(Duration::from_secs(5), read_ws_frame(&mut mobile_ws))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    assert_eq!(pair_reply_frame.opcode, WsOpcode::Binary);
    let pair_reply_plain = mobile_key.decrypt_frame(&pair_reply_frame.payload).unwrap();
    let pair_reply_val: Value = serde_json::from_slice(&pair_reply_plain).unwrap();
    assert_eq!(pair_reply_val["ok"], true);
    assert_eq!(pair_reply_val["snapshot"]["workspace_name"], "codex-native");
    let device_token = pair_reply_val["token"].as_str().unwrap().to_string();
    assert!(device_token.starts_with("cnxr_"));

    // 6. Send encrypted StartTurn command and encrypted voice transcription RPC
    let cmd_plain = serde_json::to_vec(&json!({
        "req_id": "2",
        "op": "command",
        "token": device_token,
        "command": {
            "action": "start_turn",
            "session_id": "s-pro",
            "prompt": "Run full workspace tests",
            "images": []
        }
    }))
    .unwrap();
    mobile_ws
        .write_all(&encode_client_ws_frame(
            WsOpcode::Binary,
            &mobile_key.encrypt_frame(&cmd_plain).unwrap(),
        ))
        .await
        .unwrap();
    let cmd_reply_frame = read_ws_frame(&mut mobile_ws).await.unwrap().unwrap();
    let cmd_reply: Value =
        serde_json::from_slice(&mobile_key.decrypt_frame(&cmd_reply_frame.payload).unwrap())
            .unwrap();
    assert_eq!(cmd_reply["ok"], true);

    let drained = gw.drain_inbound_commands();
    assert_eq!(drained.len(), 1);
    match &drained[0].command {
        RemoteInboundCommand::StartTurn { prompt, .. } => {
            assert_eq!(prompt, "Run full workspace tests");
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let voice_plain = serde_json::to_vec(&json!({
        "req_id": "3",
        "op": "transcribe",
        "token": device_token,
        "mime_type": "audio/m4a",
        "file_name": "note.m4a",
        "data_base64": base64::engine::general_purpose::STANDARD.encode(b"fake-m4a-voice-data")
    }))
    .unwrap();
    mobile_ws
        .write_all(&encode_client_ws_frame(
            WsOpcode::Binary,
            &mobile_key.encrypt_frame(&voice_plain).unwrap(),
        ))
        .await
        .unwrap();
    let voice_reply_frame = read_ws_frame(&mut mobile_ws).await.unwrap().unwrap();
    let voice_reply: Value = serde_json::from_slice(
        &mobile_key
            .decrypt_frame(&voice_reply_frame.payload)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(voice_reply["ok"], true);
    assert_eq!(voice_reply["text"], "whisper_ok:19:note.m4a|audio/m4a");

    // 7. Live Host snapshot broadcast arrives encrypted on Mobile client
    gw.publish_snapshot(RemoteHostSnapshot {
        host_name: "MacStudio".into(),
        workspace_name: "live-updated-repo".into(),
        ..Default::default()
    });
    let push_frame = tokio::time::timeout(Duration::from_secs(5), read_ws_frame(&mut mobile_ws))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let push_val: Value =
        serde_json::from_slice(&mobile_key.decrypt_frame(&push_frame.payload).unwrap()).unwrap();
    assert_eq!(push_val["type"], "snapshot");
    assert_eq!(push_val["snapshot"]["workspace_name"], "live-updated-repo");

    // 8. Verify atomic byte metering flushes to SQLite WAL and is visible via GET /v1/quota
    assert_eq!(ledger.flush_dirty_deltas_to_sqlite().unwrap(), 1);
    let (q_code, q_val) =
        duplex_http_json(&state, "GET", "/v1/quota", Some(&issued.license_key), None).await;
    assert_eq!(q_code, 200);
    let quota_snap: RelayQuotaSnapshot = serde_json::from_value(q_val).unwrap();
    assert!(quota_snap.used_bytes > 500);
    let db_used = ledger
        .persisted_used_bytes_in_db(&issued.quota.key_id)
        .unwrap();
    assert_eq!(db_used, quota_snap.used_bytes);

    // 9. Oversized frame (> 4096B Trial max_frame_bytes) triggers structured 4002 Quota Exceeded
    let big_frame = vec![0x55u8; 5000];
    mobile_ws
        .write_all(&encode_client_ws_frame(WsOpcode::Binary, &big_frame))
        .await
        .unwrap();
    let close_4002 = tokio::time::timeout(Duration::from_secs(5), read_ws_frame(&mut mobile_ws))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(close_4002.opcode, WsOpcode::Close);
    let close_code = u16::from_be_bytes([close_4002.payload[0], close_4002.payload[1]]);
    assert_eq!(close_code, WS_CLOSE_QUOTA_EXCEEDED);

    host_client_task.await.unwrap();
    assert_eq!(gw.relay_status().state, RelayConnectionState::QuotaExceeded);

    // 10. Payment webhook POST /admin/v1/licenses/renew upgrades Trial -> Pro;
    //     setting expires_at in the past triggers 4003 License Expired on Host & Client!
    let (r_code, r_val) = duplex_http_json(
        &state,
        "POST",
        "/admin/v1/licenses/renew",
        Some(admin_secret),
        Some(json!({
            "external_ref": "stripe_sub_e2e_01",
            "tier": "pro",
            "reset_used_bytes": true,
            "expires_at": 100
        })),
    )
    .await;
    assert_eq!(r_code, 200);
    let renewed: RenewLicenseResponse = serde_json::from_value(r_val).unwrap();
    assert_eq!(renewed.quota.tier, RelayTier::Pro);
    assert_eq!(renewed.quota.used_bytes, 0);

    let (host_exp_client, host_exp_server) = tokio::io::duplex(65536);
    let st_exp = Arc::clone(&state);
    let _exp_srv = tokio::spawn(async move {
        let _ = serve_relay_connection(host_exp_server, st_exp).await;
    });
    run_single_relay_session_over_transport(
        host_exp_client,
        Arc::clone(&gw),
        issued.license_key.clone(),
    )
    .await;
    assert_eq!(
        gw.relay_status().state,
        RelayConnectionState::LicenseExpired
    );

    let (mut exp_mobile, _) = connect_mobile_duplex_ws(&state, &room_slug).await;
    let close_4003 = read_ws_frame(&mut exp_mobile).await.unwrap().unwrap();
    assert_eq!(close_4003.opcode, WsOpcode::Close);
    assert_eq!(
        u16::from_be_bytes([close_4003.payload[0], close_4003.payload[1]]),
        WS_CLOSE_LICENSE_EXPIRED
    );
}
