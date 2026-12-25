use super::*;
use cnx_runtime::{
    ApprovalRiskLevel, RemoteApprovalAction, RemoteHostSnapshot, RemoteInboundCommand,
    RemoteMessageView, RemotePendingApprovalView, RemotePendingQuestionView,
    RemoteQuestionOptionView, RemoteQuestionPromptView, RemoteThreadSummary, Role, SshHostEntry,
    ToolApprovalDecision, UserQuestionResponse,
};

impl PiDesktopApp {
    /// Synchronizes the OS idle-sleep prevention guard (`caffeinate -i -w <pid>` on macOS).
    pub(crate) fn sync_keep_awake_state(&self) {
        let should_keep_awake = self.preferences.keep_awake_enabled
            || (self.preferences.remote_control.enabled && !self.active_runs.is_empty());
        let _ = self.native_ui.keep_awake.set_active(should_keep_awake);
    }

    pub(crate) fn toggle_keep_awake_enabled(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.preferences.keep_awake_enabled = checked;
        self.sync_keep_awake_state();
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn toggle_ssh_multiplex(&mut self, checked: bool, cx: &mut Context<Self>) {
        let prev_cfg = self.effective_direct_remote().clone();
        self.effective_direct_remote_mut().ssh_multiplex = checked;
        if !checked && prev_cfg.ssh_multiplex {
            self.runtime.spawn(async move {
                cnx_runtime::close_ssh_control_master(&prev_cfg).await;
            });
        }
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn refresh_discovered_ssh_hosts(&mut self, cx: &mut Context<Self>) {
        let worker = cx
            .background_executor()
            .spawn(async move { cnx_runtime::discover_default_ssh_config_hosts() });
        cx.spawn(async move |this, cx| {
            let hosts = worker.await;
            let _ = this.update(cx, |this, cx| {
                let count = hosts.len();
                this.sync_remote.ssh_discovered_hosts = hosts;
                this.sync_remote.direct_remote_notice = if this.language == Language::Chinese {
                    format!("已从 ~/.ssh/config 读取 {count} 个主机别名")
                } else {
                    format!("Discovered {count} host alias(es) from ~/.ssh/config")
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn apply_discovered_ssh_host(
        &mut self,
        entry: SshHostEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_sync_remote_inputs(window, cx);
        {
            let dst = self.effective_direct_remote_mut();
            dst.mode = cnx_runtime::DirectRemoteMode::Ssh;
            dst.target = entry.target_spec();
            if let Some(port) = entry.port {
                dst.ssh_port = port;
            }
            if let Some(ref key) = entry.identity_file {
                dst.identity_file = key.clone();
            }
        }
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            let (t_in, p_in, k_in) = (
                sr.direct_remote_target_input.clone(),
                sr.direct_remote_port_input.clone(),
                sr.direct_remote_key_input.clone(),
            );
            let eff = self.effective_direct_remote();
            let target_val = eff.target.clone();
            let port_val = eff.ssh_port.to_string();
            let key_val = eff.identity_file.clone();
            t_in.update(cx, |i, cx| i.set_value(target_val, window, cx));
            p_in.update(cx, |i, cx| i.set_value(port_val, window, cx));
            k_in.update(cx, |i, cx| i.set_value(key_val, window, cx));
        }
        self.sync_remote.direct_remote_notice = if self.language == Language::Chinese {
            format!("已选用 SSH 主机别名 `{}`", entry.alias)
        } else {
            format!("Selected SSH host alias `{}`", entry.alias)
        };
        self.schedule_save(cx);
        cx.notify();
    }

    // ── Mobile Remote Control Gateway Lifecycle & Inbound Command Bridge ────

    pub(crate) fn toggle_remote_control_enabled(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.preferences.remote_control.enabled = checked;
        self.sync_keep_awake_state();
        self.sync_remote_control_gateway(cx);
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn toggle_remote_control_lan_access(
        &mut self,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        self.preferences.remote_control.allow_lan_or_tailscale = checked;
        if self.preferences.remote_control.enabled {
            self.sync_remote_control_gateway(cx);
        }
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn select_remote_qr_channel(
        &mut self,
        channel: cnx_runtime::RemoteQrChannel,
        cx: &mut Context<Self>,
    ) {
        self.preferences.remote_control.qr_channel = channel;
        if self
            .native_ui
            .remote_gateway
            .active_pairing_challenge()
            .is_none()
        {
            let _ = self.native_ui.remote_gateway.issue_pairing_challenge();
        }
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn rescan_remote_network_interfaces(&mut self, cx: &mut Context<Self>) {
        let worker = cx
            .background_executor()
            .spawn(async move { cnx_runtime::refresh_network_probe_cache() });
        cx.spawn(async move |this, cx| {
            let snap = worker.await;
            let _ = this.update(cx, |this, cx| {
                let lan_summary = snap
                    .lan_ipv4s
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "none".into());
                let ts_summary = snap
                    .tailscale_magic_dns
                    .clone()
                    .or_else(|| snap.tailscale_ipv4s.first().cloned())
                    .unwrap_or_else(|| "none".into());
                this.sync_remote.remote_ctrl_notice = if this.language == Language::Chinese {
                    format!("网卡嗅探完成 — 局域网: {lan_summary} · Tailscale: {ts_summary}")
                } else {
                    format!(
                        "Network probe refreshed — LAN: {lan_summary} · Tailscale: {ts_summary}"
                    )
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_remote_relay_enabled(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.preferences.remote_control.relay_enabled = checked;
        if checked {
            self.preferences.remote_control.qr_channel = cnx_runtime::RemoteQrChannel::RelayPro;
        }
        self.sync_remote_relay_tunnel_from_store(false, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn save_remote_relay_license_and_connect(&mut self, cx: &mut Context<Self>) {
        let mut typed_key = None;
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            self.preferences.remote_control.relay_endpoint = sr
                .remote_ctrl_relay_url_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            self.preferences.remote_control.relay_upgrade_url = sr
                .remote_ctrl_relay_upgrade_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            typed_key = Some(
                sr.remote_ctrl_relay_key_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_string(),
            );
        }
        self.preferences.remote_control.relay_enabled = true;
        self.preferences.remote_control.qr_channel = cnx_runtime::RemoteQrChannel::RelayPro;
        if !self.preferences.remote_control.enabled {
            self.preferences.remote_control.enabled = true;
        }

        if let Some(key_str) = typed_key {
            let key_for_save = key_str.clone();
            cx.background_executor()
                .spawn(async move {
                    let store = CredentialStore::new(CredentialStore::default_path());
                    let _ = store.save_named_secret("remote_relay_license_key", &key_for_save);
                })
                .detach();
            let gw = self.native_ui.remote_gateway.clone();
            let cfg = self.preferences.remote_control.clone();
            self.runtime.spawn(async move {
                gw.force_reconnect_relay(&cfg, Some(&key_str));
            });
        } else {
            self.sync_remote_relay_tunnel_from_store(true, cx);
        }

        self.sync_remote_control_gateway(cx);
        self.spawn_relay_status_ui_watcher(cx);
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn rotate_remote_relay_e2ee_key_action(&mut self, cx: &mut Context<Self>) {
        match self.native_ui.remote_gateway.rotate_e2ee_key() {
            Ok(new_key) => {
                let fp = new_key.fingerprint_short();
                self.sync_remote.remote_ctrl_notice = if self.language == Language::Chinese {
                    format!("已轮换本地 256-bit E2EE 主密钥 (新指纹: {fp})，旧配对链接已失效")
                } else {
                    format!("Rotated local 256-bit E2EE master key (fingerprint: {fp})")
                };
            }
            Err(err) => {
                self.sync_remote.remote_ctrl_notice = format!("E2EE key rotation error: {err}");
            }
        }
        cx.notify();
    }

    pub(crate) fn open_remote_relay_upgrade_url_action(&mut self, cx: &mut Context<Self>) {
        let custom_upgrade = self
            .preferences
            .remote_control
            .relay_upgrade_url
            .trim()
            .to_string();
        let target = if !custom_upgrade.is_empty() {
            Some(custom_upgrade)
        } else {
            cnx_runtime::remote_control::e2ee::normalize_relay_web_origin(
                &self.preferences.remote_control.relay_endpoint,
            )
        };
        if let Some(url) = target {
            let _ = crate::open_external::open_external_url(&url);
        } else {
            self.sync_remote.remote_ctrl_notice = self
                .tr(
                    "请先配置 Pro 云中继节点或续费页面地址",
                    "Configure the Pro Cloud Relay endpoint or renewal URL first",
                )
                .into();
            cx.notify();
        }
    }

    fn sync_remote_relay_tunnel_from_store(&self, force_reconnect: bool, cx: &mut Context<Self>) {
        if !self.preferences.remote_control.enabled
            || !self.preferences.remote_control.relay_enabled
        {
            self.native_ui.remote_gateway.stop_relay_tunnel();
            return;
        }
        let inline_key = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|sr| {
                sr.remote_ctrl_relay_key_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_string()
            })
            .filter(|s| !s.is_empty());
        let gw = self.native_ui.remote_gateway.clone();
        let cfg = self.preferences.remote_control.clone();
        let rt = self.runtime;
        cx.spawn(async move |this, cx| {
            let key_opt = match inline_key {
                Some(k) => Some(k),
                None => {
                    cx.background_executor()
                        .spawn(async move {
                            CredentialStore::new(CredentialStore::default_path())
                                .get_named_secret("remote_relay_license_key")
                                .ok()
                                .flatten()
                        })
                        .await
                }
            };
            rt.spawn(async move {
                if force_reconnect {
                    gw.force_reconnect_relay(&cfg, key_opt.as_deref());
                } else {
                    gw.sync_relay_tunnel(&cfg, key_opt.as_deref());
                }
            });
            let _ = this.update(cx, |this, cx| {
                this.spawn_relay_status_ui_watcher(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn spawn_relay_status_ui_watcher(&self, cx: &mut Context<Self>) {
        let gw = self.native_ui.remote_gateway.clone();
        cx.spawn(async move |this, cx| {
            let mut prev = gw.relay_status();
            for _ in 0..25 {
                cx.background_executor()
                    .timer(Duration::from_millis(240))
                    .await;
                let cur = gw.relay_status();
                if cur != prev {
                    prev = cur;
                    let ok = this.update(cx, |_, cx| cx.notify()).is_ok();
                    if !ok {
                        return;
                    }
                }
            }
        })
        .detach();
    }

    pub(crate) fn save_remote_control_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(sr) = self.sync_remote.inputs.as_ref() {
            if let Ok(port) = sr
                .remote_ctrl_port_input
                .read(cx)
                .value()
                .trim()
                .parse::<u16>()
            {
                if port > 0 {
                    self.preferences.remote_control.bind_port = port;
                }
            }
            self.preferences.remote_control.advertise_host = sr
                .remote_ctrl_host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            self.preferences.remote_control.push_webhook_url = sr
                .remote_ctrl_webhook_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            self.preferences.remote_control.relay_endpoint = sr
                .remote_ctrl_relay_url_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            self.preferences.remote_control.relay_upgrade_url = sr
                .remote_ctrl_relay_upgrade_input
                .read(cx)
                .value()
                .trim()
                .to_string();
        }
        if self.preferences.remote_control.enabled {
            self.sync_remote_control_gateway(cx);
        } else {
            self.sync_remote.remote_ctrl_notice = self
                .tr("远程控制配置已保存", "Remote Control settings saved")
                .into();
        }
        self.schedule_save(cx);
        cx.notify();
    }

    pub(crate) fn refresh_remote_pairing_qr(&mut self, cx: &mut Context<Self>) {
        let challenge = self.native_ui.remote_gateway.issue_pairing_challenge();
        self.sync_remote.remote_ctrl_notice = if self.language == Language::Chinese {
            format!(
                "已刷新一次性配对码（PIN: {}，有效期 5 分钟）",
                challenge.pin_code
            )
        } else {
            format!(
                "Refreshed single-use pairing code (PIN: {}, valid for 5m)",
                challenge.pin_code
            )
        };
        cx.notify();
    }

    pub(crate) fn revoke_paired_remote_device(&mut self, device_id: &str, cx: &mut Context<Self>) {
        if self.native_ui.remote_gateway.revoke_device(device_id) {
            self.sync_remote.remote_ctrl_notice = self
                .tr(
                    "已吊销设备令牌并断开其实时会话",
                    "Revoked device token and closed active session",
                )
                .into();
            cx.notify();
        }
    }

    pub(crate) fn test_remote_webhook_push_action(&mut self, cx: &mut Context<Self>) {
        self.save_remote_control_settings(cx);
        let url = self
            .preferences
            .remote_control
            .push_webhook_url
            .trim()
            .to_string();
        if url.is_empty() {
            self.sync_remote.remote_ctrl_notice = self
                .tr(
                    "请先填写推送 Webhook URL",
                    "Enter a push notification URL first",
                )
                .into();
            cx.notify();
            return;
        }
        let proxy = self.preferences.proxy.clone();
        let console_url = self
            .preferences
            .remote_control
            .reachable_urls()
            .preferred_qr_base_url()
            .to_string();
        let title = self
            .tr(
                "Codex Native 远程推送测试",
                "Codex Native Remote Alert Test",
            )
            .to_string();
        let body = format!("Workspace: {}", self.workspace_name());
        let worker = self.runtime.spawn(async move {
            cnx_runtime::send_remote_webhook_notification(
                &url,
                &proxy,
                "test_ping",
                &title,
                &body,
                Some(&console_url),
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_remote.remote_ctrl_notice = match res {
                    Ok(Ok(())) => this
                        .tr("测试推送已送达", "Test notification delivered")
                        .into(),
                    Ok(Err(err)) => format!("Push failed: {err}"),
                    Err(err) => format!("Push task error: {err}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn sync_remote_control_gateway(&mut self, cx: &mut Context<Self>) {
        if !self.preferences.remote_control.enabled {
            self.native_ui.remote_gateway.stop();
            self.native_ui.remote_cmd_poller = None;
            self.sync_keep_awake_state();
            self.sync_remote.remote_ctrl_notice = self
                .tr("远程控制网关已停止", "Remote Control gateway stopped")
                .into();
            return;
        }

        if self
            .native_ui
            .remote_gateway
            .active_pairing_challenge()
            .is_none()
        {
            let _ = self.native_ui.remote_gateway.issue_pairing_challenge();
        }
        let voice_cfg = self.effective_voice_config();
        self.sync_remote_audio_transcriber(&voice_cfg);
        self.publish_remote_host_snapshot();
        self.ensure_remote_command_poller(cx);
        self.sync_remote_relay_tunnel_from_store(false, cx);

        let gw = self.native_ui.remote_gateway.clone();
        let cfg = self.preferences.remote_control.clone();
        let bind_task = self
            .runtime
            .spawn(async move { gw.start_or_rebind(&cfg).await });
        cx.spawn(async move |this, cx| {
            let res = bind_task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(addr)) => {
                        this.publish_remote_host_snapshot();
                        this.sync_remote.remote_ctrl_notice = if this.language == Language::Chinese
                        {
                            format!("远程控制网关运行中 ({addr})")
                        } else {
                            format!("Remote Control gateway listening on {addr}")
                        };
                    }
                    Ok(Err(err)) => {
                        this.sync_remote.remote_ctrl_notice = format!("Gateway bind error: {err}");
                    }
                    Err(err) => {
                        this.sync_remote.remote_ctrl_notice = format!("Gateway task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_remote_command_poller(&mut self, cx: &mut Context<Self>) {
        if self.native_ui.remote_cmd_poller.is_some() {
            return;
        }
        let gw = self.native_ui.remote_gateway.clone();
        self.native_ui.remote_cmd_poller = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(160))
                .await;
            let batch = gw.drain_inbound_commands();
            if batch.is_empty() {
                continue;
            }
            let ok = this
                .update(cx, |this, cx| {
                    for item in batch {
                        this.handle_remote_inbound_command(item.command, cx);
                    }
                    this.publish_remote_host_snapshot();
                })
                .is_ok();
            if !ok {
                break;
            }
        }));
    }

    fn sync_remote_audio_transcriber(&self, voice_cfg: &crate::voice_input::VoiceInputConfig) {
        self.native_ui.voice_input.update_config(voice_cfg.clone());
        if !self.native_ui.remote_gateway.has_audio_transcriber() {
            let voice_ctrl = Arc::clone(&self.native_ui.voice_input);
            self.native_ui
                .remote_gateway
                .set_audio_transcriber(Some(Arc::new(move |bytes: &[u8], hint: &str| {
                    let cfg = voice_ctrl.current_config();
                    crate::voice_input::transcribe_audio_bytes_temp(&cfg, bytes, hint)
                })));
        }
    }

    fn handle_remote_inbound_command(&mut self, cmd: RemoteInboundCommand, cx: &mut Context<Self>) {
        match cmd {
            RemoteInboundCommand::StartTurn {
                session_id,
                prompt,
                images,
            } => {
                let normalized_images =
                    match cnx_runtime::normalize_remote_image_attachments(&images) {
                        Ok(imgs) => imgs,
                        Err(err) => {
                            self.sync_remote.remote_ctrl_notice =
                                format!("Remote image attachment rejected: {err}");
                            cx.notify();
                            return;
                        }
                    };
                let trimmed = prompt.trim().to_string();
                if trimmed.is_empty() && normalized_images.is_empty() {
                    return;
                }
                let target_sid = match session_id.filter(|s| !s.trim().is_empty()) {
                    Some(sid)
                        if self.session.id == sid
                            || self.session_history.contains_key(&sid)
                            || self.session_summaries.contains_key(&sid) =>
                    {
                        sid
                    }
                    _ => {
                        let new_id = desktop_state::new_id();
                        let title: String = if trimmed.is_empty() {
                            self.tr("图片分析", "Image analysis").into()
                        } else {
                            trimmed.chars().take(42).collect()
                        };
                        let mut fresh = Session::new(new_id.clone(), title.clone());
                        fresh.set_engine(self.preferences.engine);
                        fresh.initiator = cnx_protocol::SessionInitiator::AgentDelegated;
                        fresh.initiator_label = Some("Remote".into());
                        self.session_summaries.insert(
                            new_id.clone(),
                            desktop_state::SessionSummary::from_session(&fresh),
                        );
                        self.session_history.insert(new_id.clone(), fresh);
                        self.conversations.insert(
                            0,
                            ConversationItem {
                                id: new_id.clone(),
                                title,
                                is_active: false,
                            },
                        );
                        new_id
                    }
                };
                self.submit_prompt_for_session(
                    target_sid,
                    trimmed,
                    Vec::new(),
                    Vec::new(),
                    normalized_images,
                    cx,
                );
            }
            RemoteInboundCommand::SteerTurn {
                session_id,
                instruction,
            } => {
                let clean = instruction.trim().to_string();
                if clean.is_empty() {
                    return;
                }
                if let Some(run) = self.active_runs.get(&session_id) {
                    if let Ok(mut q) = run.steer_queue.lock() {
                        q.push_back(clean);
                    }
                }
            }
            RemoteInboundCommand::StopTurn { session_id } => {
                self.stop_session_run(&session_id, cx);
            }
            RemoteInboundCommand::ResolveApproval {
                session_id,
                decision,
            } => {
                let mapped = match decision {
                    RemoteApprovalAction::AllowOnce => ToolApprovalDecision::AllowOnce,
                    RemoteApprovalAction::AllowForSession => ToolApprovalDecision::AllowForSession,
                    RemoteApprovalAction::Deny => ToolApprovalDecision::Deny {
                        reason: Some("Denied via Mobile Remote Control".into()),
                    },
                };
                self.resolve_tool_approval(&session_id, mapped, cx);
            }
            RemoteInboundCommand::AnswerQuestion {
                session_id,
                answers,
                cancelled,
            } => {
                let working_label: String = self.tr("正在执行", "Working").into();
                if let Some(run) = self.active_runs.get_mut(&session_id) {
                    if let Some(mut pending) = run.pending_question.take() {
                        if let Some(tx) = pending.responder.take() {
                            let _ = tx.send(UserQuestionResponse { answers, cancelled });
                        }
                    }
                    run.status_message = working_label;
                }
                self.sync_active_run_view();
                cx.notify();
            }
            RemoteInboundCommand::SelectModel { session_id, model } => {
                let m = model.trim().to_string();
                if m.is_empty() {
                    return;
                }
                if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
                    let _ = self.ensure_session_loaded(&sid);
                    if let Some(sess) = self.session_mut(&sid) {
                        sess.model = Some(m.clone());
                    }
                }
                self.model_identifier = m;
                self.schedule_save(cx);
                cx.notify();
            }
            RemoteInboundCommand::RequestDiff { .. } => {
                let ws = self.active_workspace_dir();
                let worker = self.runtime.spawn(async move {
                    let mut cmd = tokio::process::Command::new("git");
                    cmd.args(["-c", "core.quotePath=false", "diff", "HEAD"])
                        .current_dir(&ws);
                    let (status, out, _) = run_tokio_command_bounded(
                        &mut cmd,
                        "git diff HEAD",
                        Duration::from_secs(10),
                        256 * 1024,
                    )
                    .await?;
                    if status.success() {
                        Ok::<_, anyhow::Error>(String::from_utf8_lossy(&out).into_owned())
                    } else {
                        Ok(String::new())
                    }
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(diff_str)) = worker.await {
                        let _ = this.update(cx, |this, _| {
                            this.sync_remote.remote_full_diff_cache = diff_str;
                            this.publish_remote_host_snapshot();
                        });
                    }
                })
                .detach();
            }
        }
    }

    pub(crate) fn publish_remote_host_snapshot_throttled(&self, min_interval: std::time::Duration) {
        if !self.preferences.remote_control.enabled && !self.native_ui.remote_gateway.is_running() {
            return;
        }
        if let Some(prev) = self.caches.last_remote_snapshot_at.get() {
            if prev.elapsed() < min_interval {
                return;
            }
        }
        self.publish_remote_host_snapshot();
    }

    pub(crate) fn publish_remote_host_snapshot(&self) {
        if !self.preferences.remote_control.enabled && !self.native_ui.remote_gateway.is_running() {
            return;
        }
        self.caches
            .last_remote_snapshot_at
            .set(Some(std::time::Instant::now()));
        let voice_cfg = self.effective_voice_config();
        self.sync_remote_audio_transcriber(&voice_cfg);
        let voice_transcribe_available = match self.caches.cached_voice_ready.get() {
            Some((checked_at, ready))
                if checked_at.elapsed() < std::time::Duration::from_secs(5) =>
            {
                ready
            }
            _ => {
                let ready = crate::voice_input::is_offline_transcription_ready(&voice_cfg);
                self.caches
                    .cached_voice_ready
                    .set(Some((std::time::Instant::now(), ready)));
                ready
            }
        };
        let is_zh = self.language == Language::Chinese;
        let mut threads: Vec<RemoteThreadSummary> = Vec::new();
        let mut transcripts: HashMap<String, Vec<RemoteMessageView>> = HashMap::new();

        let push_thread =
            |s: &Session,
             threads: &mut Vec<RemoteThreadSummary>,
             transcripts: &mut HashMap<String, Vec<RemoteMessageView>>| {
                if threads.iter().any(|t| t.id == s.id) {
                    return;
                }
                let run_opt = self.active_runs.get(&s.id);
                threads.push(RemoteThreadSummary {
                    id: s.id.clone(),
                    title: s.title.clone(),
                    running: run_opt.is_some(),
                    needs_approval: run_opt.is_some_and(|r| r.pending_approval.is_some()),
                    needs_question: run_opt.is_some_and(|r| r.pending_question.is_some()),
                    updated_at: (s.updated_at.max(0) as u64) / 1000,
                });
                let start_idx = s.messages.len().saturating_sub(40);
                let slice = &s.messages[start_idx..];
                let include_thumbs =
                    s.id == self.session.id || run_opt.is_some() || threads.len() <= 4;
                let mut thumb_budget = 6usize;
                let mut thumb_indices = std::collections::HashSet::new();
                if include_thumbs {
                    for (idx, msg) in slice.iter().enumerate().rev() {
                        if thumb_budget == 0 {
                            break;
                        }
                        if !collect_message_remote_images(msg).is_empty() {
                            thumb_indices.insert(idx);
                            thumb_budget -= 1;
                        }
                    }
                }
                let views: Vec<RemoteMessageView> = slice
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.role != Role::System)
                    .map(|(idx, m)| {
                        let (role_str, tool_name, content) = match m.role {
                            Role::User => ("user".to_string(), None, m.content.clone()),
                            Role::Tool => {
                                let name = m
                                    .tool_result
                                    .as_ref()
                                    .map(|r| r.name.clone())
                                    .unwrap_or_else(|| "tool".into());
                                let preview: String = m
                                    .tool_result
                                    .as_ref()
                                    .map(|r| r.output.as_str())
                                    .unwrap_or(m.content.as_str())
                                    .chars()
                                    .take(600)
                                    .collect();
                                ("tool".to_string(), Some(name), preview)
                            }
                            Role::Assistant => {
                                if m.content.trim().is_empty() {
                                    if let Some(calls) =
                                        m.tool_calls.as_ref().filter(|c| !c.is_empty())
                                    {
                                        let names: Vec<&str> =
                                            calls.iter().map(|c| c.name.as_str()).collect();
                                        (
                                            "tool".to_string(),
                                            Some(names.join(", ")),
                                            "Calling tool...".to_string(),
                                        )
                                    } else {
                                        ("assistant".to_string(), None, String::new())
                                    }
                                } else {
                                    ("assistant".to_string(), None, m.content.clone())
                                }
                            }
                            Role::System => ("system".to_string(), None, String::new()),
                        };
                        let all_imgs = collect_message_remote_images(m);
                        let image_count = all_imgs.len();
                        let thumb_edge = if m.role == Role::Tool { 480 } else { 320 };
                        let images = if thumb_indices.contains(&idx) {
                            all_imgs
                                .into_iter()
                                .take(cnx_runtime::MAX_REMOTE_IMAGES_PER_TURN)
                                .filter_map(|att| {
                                    cnx_runtime::build_remote_image_thumbnail(att, thumb_edge)
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        RemoteMessageView {
                            role: role_str,
                            content,
                            reasoning: m
                                .reasoning
                                .as_ref()
                                .map(|r| r.chars().take(500).collect::<String>()),
                            tool_name,
                            image_count,
                            images,
                        }
                    })
                    .filter(|v| !v.content.is_empty() || v.reasoning.is_some() || v.image_count > 0)
                    .collect();
                transcripts.insert(s.id.clone(), views);
            };

        push_thread(&self.session, &mut threads, &mut transcripts);
        let mut recent_sessions: Vec<&Session> = self.session_history.values().collect();
        recent_sessions.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
        for s in recent_sessions {
            if threads.len() >= 16 {
                break;
            }
            push_thread(s, &mut threads, &mut transcripts);
        }
        threads.sort_by(|a, b| {
            b.needs_approval
                .cmp(&a.needs_approval)
                .then_with(|| b.running.cmp(&a.running))
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });

        let mut pending_approvals = Vec::new();
        let mut pending_questions = Vec::new();
        for (sid, run) in &self.active_runs {
            let thread_title = self
                .session_ref(sid)
                .map(|s| s.title.clone())
                .unwrap_or_else(|| sid.clone());
            if let Some(ap) = run.pending_approval.as_ref() {
                let risk = cnx_runtime::assess_tool_approval_risk(&ap.call, &ap.approval_key);
                let risk_level_slug = match risk.level {
                    ApprovalRiskLevel::Low => "low",
                    ApprovalRiskLevel::Medium => "medium",
                    ApprovalRiskLevel::High => "high",
                    ApprovalRiskLevel::Critical => "critical",
                };
                let args_preview = serde_json::to_string_pretty(&ap.call.arguments)
                    .unwrap_or_else(|_| ap.call.arguments.to_string())
                    .chars()
                    .take(1200)
                    .collect::<String>();
                let preview_image_data_url = self
                    .session_ref(sid)
                    .and_then(|sess| {
                        sess.messages.iter().rev().take(10).find_map(|m| {
                            collect_message_remote_images(m)
                                .into_iter()
                                .next_back()
                                .and_then(|att| cnx_runtime::build_remote_image_thumbnail(att, 420))
                                .map(|thumb| thumb.data_url)
                        })
                    })
                    .or_else(|| {
                        self.dev_preview
                            .preview_snapshot_bytes
                            .as_ref()
                            .filter(|b| !b.is_empty() && b.len() <= 200_000)
                            .map(|bytes| {
                                use base64::Engine as _;
                                format!(
                                    "data:image/png;base64,{}",
                                    base64::engine::general_purpose::STANDARD.encode(bytes)
                                )
                            })
                    });
                pending_approvals.push(RemotePendingApprovalView {
                    session_id: sid.clone(),
                    thread_title: thread_title.clone(),
                    tool_name: ap.call.name.clone(),
                    arguments_preview: args_preview,
                    reason: ap.reason.clone(),
                    risk_level: risk_level_slug.into(),
                    risk_label: if is_zh {
                        risk.level.label_zh()
                    } else {
                        risk.level.label_en()
                    }
                    .into(),
                    risk_summary: if is_zh {
                        risk.summary_zh
                    } else {
                        risk.summary_en
                    },
                    preview_image_data_url,
                });
            }
            if let Some(pq) = run.pending_question.as_ref() {
                let q_views = pq
                    .questions
                    .iter()
                    .map(|q| RemoteQuestionPromptView {
                        question: q.question.clone(),
                        options: q
                            .options
                            .iter()
                            .map(|o| RemoteQuestionOptionView {
                                label: o.label.clone(),
                                description: o.description.clone().unwrap_or_default(),
                            })
                            .collect(),
                    })
                    .collect();
                pending_questions.push(RemotePendingQuestionView {
                    session_id: sid.clone(),
                    thread_title,
                    questions: q_views,
                });
            }
        }

        let mut available_models: Vec<String> = self
            .provider_ui
            .provider_registry
            .enabled_models()
            .into_iter()
            .map(|m| m.key.clone())
            .collect();
        let active_model = self.effective_model_id();
        if !active_model.is_empty() && !available_models.contains(&active_model) {
            available_models.insert(0, active_model.clone());
        }

        let snapshot = RemoteHostSnapshot {
            host_name: "Codex Native".into(),
            workspace_name: self.workspace_name(),
            active_session_id: Some(self.session.id.clone()),
            active_model,
            available_models,
            threads,
            transcripts,
            pending_approvals,
            pending_questions,
            latest_diff: self.sync_remote.remote_full_diff_cache.clone(),
            voice_transcribe_available,
            updated_at: 0,
        };
        self.native_ui.remote_gateway.publish_snapshot(snapshot);
    }

    pub(crate) fn notify_remote_alert_if_configured(
        &self,
        is_approval_or_question: bool,
        event_kind: &'static str,
        title: String,
        body: String,
    ) {
        let cfg = &self.preferences.remote_control;
        let url = cfg.push_webhook_url.trim();
        let allow_webhook = if is_approval_or_question {
            cfg.push_on_approval
        } else {
            cfg.push_on_completion
        };
        if !url.is_empty() && allow_webhook {
            let endpoint = url.to_string();
            let proxy = self.preferences.proxy.clone();
            let console_url = cfg
                .enabled
                .then(|| cfg.reachable_urls().preferred_qr_base_url().to_string());
            let t_wh = title.clone();
            let b_wh = body.clone();
            self.runtime.spawn(async move {
                let _ = cnx_runtime::send_remote_webhook_notification(
                    &endpoint,
                    &proxy,
                    event_kind,
                    &t_wh,
                    &b_wh,
                    console_url.as_deref(),
                )
                .await;
            });
        }
        if self.preferences.im_bots.enabled && self.preferences.im_bots.feishu.enabled {
            let mut feishu_cfg = self.preferences.im_bots.feishu.clone();
            if feishu_cfg.webhook_url.trim().is_empty() {
                if let Some(wh) = CredentialStore::new(CredentialStore::default_path())
                    .get_named_secret("im_bot_feishu_webhook")
                    .ok()
                    .flatten()
                {
                    feishu_cfg.webhook_url = wh;
                }
            }
            if !feishu_cfg.webhook_url.trim().is_empty() {
                let proxy = self.preferences.proxy.clone();
                let t_copy = title.clone();
                let b_copy = body.clone();
                let status_tag = if is_approval_or_question {
                    "approval"
                } else {
                    "completed"
                };
                self.runtime.spawn(async move {
                    let _ = cnx_runtime::im_bot::send_feishu_webhook_card(
                        &feishu_cfg,
                        &t_copy,
                        status_tag,
                        &b_copy,
                        &proxy,
                    )
                    .await;
                });
            }
        }
        if self.preferences.im_bots.enabled && self.preferences.im_bots.telegram.enabled {
            if let Some(cid) = self.preferences.im_bots.telegram.bound_chat_id {
                let tok_opt = (!self
                    .preferences
                    .im_bots
                    .telegram
                    .bot_token
                    .trim()
                    .is_empty())
                .then(|| self.preferences.im_bots.telegram.bot_token.clone())
                .or_else(|| {
                    CredentialStore::new(CredentialStore::default_path())
                        .get_named_secret("im_bot_telegram_token")
                        .ok()
                        .flatten()
                });
                if let Some(tg_token) = tok_opt {
                    let proxy = self.preferences.proxy.clone();
                    let msg_txt = format!("{title}\n\n{body}");
                    self.runtime.spawn(async move {
                        let _ = cnx_runtime::im_bot::send_telegram_bot_message(
                            &tg_token, cid, &msg_txt, &proxy, None,
                        )
                        .await;
                    });
                }
            }
        }
    }

    pub(crate) fn build_remote_doctor_input(&self) -> cnx_runtime::doctor::RemoteDoctorInput {
        let voice_cfg = self.effective_voice_config();
        cnx_runtime::doctor::RemoteDoctorInput {
            remote_config: Some(self.preferences.remote_control.clone()),
            gateway_listening_addr: self.native_ui.remote_gateway.listening_addr(),
            paired_device_count: Some(self.native_ui.remote_gateway.paired_devices().len()),
            keep_awake_active: Some(self.native_ui.keep_awake.is_active()),
            relay_snapshot: Some(self.native_ui.remote_gateway.relay_status()),
            whisper_cli_path: Some(voice_cfg.binary_path),
            whisper_model_path: voice_cfg.model_path,
            direct_remote: Some(self.effective_direct_remote().clone()),
        }
    }

    pub(crate) fn ensure_im_bot_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.native_ui.im_bot_tg_token_input.is_some() {
            return;
        }
        let tg_inp = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("123456789:AAH...")
        });
        let fs_inp = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("https://open.feishu.cn/open-apis/bot/v2/hook/...")
        });
        let creds = CredentialStore::new(CredentialStore::default_path());
        if let Some(tok) = creds
            .get_named_secret("im_bot_telegram_token")
            .ok()
            .flatten()
            .or_else(|| {
                (!self
                    .preferences
                    .im_bots
                    .telegram
                    .bot_token
                    .trim()
                    .is_empty())
                .then(|| self.preferences.im_bots.telegram.bot_token.clone())
            })
        {
            tg_inp.update(cx, |s, cx| s.set_value(tok, window, cx));
        }
        if let Some(wh) = creds
            .get_named_secret("im_bot_feishu_webhook")
            .ok()
            .flatten()
            .or_else(|| {
                (!self
                    .preferences
                    .im_bots
                    .feishu
                    .webhook_url
                    .trim()
                    .is_empty())
                .then(|| self.preferences.im_bots.feishu.webhook_url.clone())
            })
        {
            fs_inp.update(cx, |s, cx| s.set_value(wh, window, cx));
        }
        self.native_ui.im_bot_tg_token_input = Some(tg_inp);
        self.native_ui.im_bot_feishu_webhook_input = Some(fs_inp);
    }

    pub(crate) fn generate_im_bot_bind_code_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_im_bot_inputs(window, cx);
        let code = cnx_runtime::im_bot::generate_bot_bind_code();
        let expires_at = cnx_app::desktop_state::now() + 600;
        self.preferences.im_bots.pending_bind_code = code.clone();
        self.native_ui.im_bot_bind_code = Some((code, expires_at));
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn toggle_im_bot_gateway_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_im_bot_inputs(window, cx);
        self.preferences.im_bots.enabled = !self.preferences.im_bots.enabled;
        if self.preferences.im_bots.enabled
            && !self.preferences.im_bots.telegram.enabled
            && !self.preferences.im_bots.feishu.enabled
        {
            self.preferences.im_bots.telegram.enabled = true;
        }
        self.persist_active_session();
        self.sync_im_bot_gateway_poller(cx);
        cx.notify();
    }

    pub(crate) fn save_im_bot_credentials_action(&mut self, cx: &mut Context<Self>) {
        let store = CredentialStore::new(CredentialStore::default_path());
        if let Some(ref tg_inp) = self.native_ui.im_bot_tg_token_input {
            let val = tg_inp.read(cx).value().trim().to_string();
            let _ = if val.is_empty() {
                store.remove_named_secret("im_bot_telegram_token")
            } else {
                store.save_named_secret("im_bot_telegram_token", &val)
            };
        }
        if let Some(ref fs_inp) = self.native_ui.im_bot_feishu_webhook_input {
            let val = fs_inp.read(cx).value().trim().to_string();
            let _ = if val.is_empty() {
                store.remove_named_secret("im_bot_feishu_webhook")
            } else {
                store.save_named_secret("im_bot_feishu_webhook", &val)
            };
        }
        self.native_ui.im_bot_notice = self
            .tr(
                "已安全保存 IM 机器人凭证至系统密钥库。",
                "Saved IM bot credentials securely.",
            )
            .into();
        self.sync_im_bot_gateway_poller(cx);
        cx.notify();
    }

    pub(crate) fn sync_im_bot_gateway_poller(&mut self, cx: &mut Context<Self>) {
        self.native_ui.im_bot_poller = None;
        if !self.preferences.im_bots.enabled || !self.preferences.im_bots.telegram.enabled {
            return;
        }
        let Some(token) = CredentialStore::new(CredentialStore::default_path())
            .get_named_secret("im_bot_telegram_token")
            .ok()
            .flatten()
            .or_else(|| {
                (!self
                    .preferences
                    .im_bots
                    .telegram
                    .bot_token
                    .trim()
                    .is_empty())
                .then(|| self.preferences.im_bots.telegram.bot_token.clone())
            })
            .filter(|s| !s.trim().is_empty())
        else {
            return;
        };
        let proxy = self.preferences.proxy.clone();
        let mut live_cfg = self.preferences.im_bots.clone();
        live_cfg.telegram.bot_token = token.clone();
        let rt = self.runtime;
        self.native_ui.im_bot_poller = Some(cx.spawn(async move |this, cx| loop {
            let proxy_req = proxy.clone();
            let mut cfg_req = live_cfg.clone();
            let poll_res = rt
                .spawn(async move {
                    let res = cnx_runtime::im_bot::poll_telegram_updates_once(
                        &mut cfg_req,
                        &proxy_req,
                        None,
                    )
                    .await;
                    (cfg_req, res)
                })
                .await;
            match poll_res {
                Ok((updated_cfg, Ok(actions))) => {
                    live_cfg = updated_cfg;
                    if !actions.is_empty() {
                        let tok_reply = token.clone();
                        let proxy_reply = proxy.clone();
                        let snap_cfg = live_cfg.clone();
                        let ok = this
                            .update(cx, |this, cx| {
                                this.preferences.im_bots.telegram.last_update_offset =
                                    snap_cfg.telegram.last_update_offset;
                                this.preferences.im_bots.telegram.bound_chat_id =
                                    snap_cfg.telegram.bound_chat_id;
                                this.preferences.im_bots.telegram.bound_username =
                                    snap_cfg.telegram.bound_username.clone();
                                this.preferences.im_bots.pending_bind_code =
                                    snap_cfg.pending_bind_code.clone();
                                for (chat_id, act) in actions {
                                    if let Some(reply_text) =
                                        this.handle_inbound_im_bot_action(act, cx)
                                    {
                                        let t = tok_reply.clone();
                                        let p = proxy_reply.clone();
                                        this.runtime.spawn(async move {
                                            let _ = cnx_runtime::im_bot::send_telegram_bot_message(
                                                &t,
                                                chat_id,
                                                &reply_text,
                                                &p,
                                                None,
                                            )
                                            .await;
                                        });
                                    }
                                }
                                this.persist_active_session();
                            })
                            .is_ok();
                        if !ok {
                            break;
                        }
                    }
                }
                _ => {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(5))
                        .await;
                }
            }
        }));
    }

    fn handle_inbound_im_bot_action(
        &mut self,
        action: cnx_runtime::im_bot::InboundBotAction,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let sid = self.session.id.clone();
        let fallback_model = self.effective_model_id();
        let is_exec = self.is_session_executing(&sid);
        let outcome = cnx_app::im_bot_router::apply_inbound_im_bot_action(
            action,
            &self.preferences.im_bots,
            &mut self.workspace_dir,
            &mut self.session.model,
            &fallback_model,
            &mut self.preferences.reasoning_effort,
            self.active_runs.len(),
            is_exec,
            self.language,
        );
        match outcome.effect {
            cnx_app::im_bot_router::ImBotRouteEffect::None => {}
            cnx_app::im_bot_router::ImBotRouteEffect::BindCompleted => {
                self.native_ui.im_bot_bind_code = None;
                cx.notify();
            }
            cnx_app::im_bot_router::ImBotRouteEffect::StateMutated => {
                self.persist_active_session();
                cx.notify();
            }
            cnx_app::im_bot_router::ImBotRouteEffect::ResolvePendingApproval { allow } => {
                let dec = if allow {
                    cnx_runtime::ToolApprovalDecision::AllowOnce
                } else {
                    cnx_runtime::ToolApprovalDecision::Deny {
                        reason: Some("Denied from IM Bot".into()),
                    }
                };
                self.resolve_tool_approval(&sid, dec, cx);
            }
            cnx_app::im_bot_router::ImBotRouteEffect::StopActiveTurn => {
                self.stop_run(cx);
            }
            cnx_app::im_bot_router::ImBotRouteEffect::SteerActiveTurn { instruction } => {
                if let Some(run) = self.active_runs.get(&sid) {
                    if let Ok(mut q) = run.steer_queue.lock() {
                        q.push_back(instruction);
                    }
                }
            }
            cnx_app::im_bot_router::ImBotRouteEffect::StartTurn { prompt, .. } => {
                if self.session.messages.is_empty() {
                    self.session.initiator = cnx_protocol::SessionInitiator::AgentDelegated;
                    self.session.initiator_label = Some("IM Bot".into());
                }
                self.submit_prompt_for_session(sid, prompt, Vec::new(), Vec::new(), Vec::new(), cx);
            }
        }
        Some(outcome.reply_text)
    }
}

pub(crate) fn collect_message_remote_images(
    msg: &cnx_runtime::Message,
) -> Vec<&cnx_runtime::ImageAttachment> {
    let mut out = Vec::new();
    if let Some(imgs) = msg.images.as_deref() {
        out.extend(imgs.iter());
    }
    if let Some(tr) = msg.tool_result.as_ref() {
        out.extend(tr.images.iter());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::collect_message_remote_images;

    #[test]
    fn collect_message_remote_images_extracts_both_user_and_tool_result_screenshots() {
        let sample_att = cnx_runtime::ImageAttachment {
            mime_type: "image/png".into(),
            data_base64: "iVBORw0KGgo=".into(),
            width: Some(800),
            height: Some(600),
        };
        let user_msg = cnx_runtime::Message::user_with_attachments(
            "Check this screenshot",
            Vec::new(),
            Vec::new(),
            vec![sample_att.clone()],
        );
        assert_eq!(collect_message_remote_images(&user_msg).len(), 1);

        let tool_msg = cnx_runtime::Message::tool_result_with_images(
            "call-1",
            "browser_preview",
            "Captured viewport 1280x720",
            vec![sample_att],
            false,
        );
        let collected = collect_message_remote_images(&tool_msg);
        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].width, Some(800));
    }
}
