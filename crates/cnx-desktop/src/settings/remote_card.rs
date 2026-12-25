use super::*;
use cnx_protocol::format_relay_bytes;
use cnx_runtime::{RelayConnectionState, RemoteQrChannel};

impl PiDesktopApp {
    pub(super) fn mobile_remote_control_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let cfg = &self.preferences.remote_control;
        let enabled = cfg.enabled;
        let allow_lan = cfg.allow_lan_or_tailscale;
        let active_channel = cfg.qr_channel;
        let keep_awake = self.preferences.keep_awake_enabled;
        let urls = cfg.reachable_urls();
        let relay_snap = self.native_ui.remote_gateway.relay_status();
        let qr_bundle =
            self.native_ui
                .remote_gateway
                .active_pairing_qr_for_channel(active_channel, cfg, &urls);
        let paired_devices = self.native_ui.remote_gateway.paired_devices();

        let preview_base_url = match active_channel {
            RemoteQrChannel::Lan | RemoteQrChannel::Tailscale | RemoteQrChannel::Custom => urls
                .direct_url_for_channel(active_channel)
                .unwrap_or(&urls.loopback_url)
                .to_string(),
            RemoteQrChannel::RelayPro => {
                cnx_runtime::remote_control::e2ee::normalize_relay_web_origin(&cfg.relay_endpoint)
                    .unwrap_or_else(|| urls.loopback_url.clone())
            }
        };

        let channel_hint: String = match active_channel {
            RemoteQrChannel::Lan => match &urls.lan_url {
                Some(u) => {
                    let extra = if urls.probe.lan_ipv4s.len() > 1 {
                        format!(" ({})", urls.probe.lan_ipv4s.join(", "))
                    } else {
                        String::new()
                    };
                    if is_zh {
                        format!("已自动识别活跃物理局域网地址: {u}{extra}（手机与电脑连同一 Wi-Fi 即可直连）")
                    } else {
                        format!("Auto-detected active LAN address: {u}{extra}")
                    }
                }
                None => self
                    .tr(
                        "未检测到活跃局域网 IPv4（或已关闭局域网访问）；可连接 Wi-Fi 后点「重新嗅探网卡」，或切换至 Tailscale / Pro 云中继。",
                        "No active LAN IPv4 detected; connect to Wi-Fi and click Rescan NICs, or switch to Tailscale / Pro Cloud Relay.",
                    )
                    .into(),
            },
            RemoteQrChannel::Tailscale => match &urls.tailscale_url {
                Some(u) => {
                    let magic = urls
                        .probe
                        .tailscale_magic_dns
                        .as_deref()
                        .unwrap_or("100.64.0.0/10");
                    if is_zh {
                        format!("已自动识别 Tailscale 虚拟组网: {u} (节点: {magic}，跨网免费点对点直连)")
                    } else {
                        format!("Auto-detected Tailscale mesh endpoint: {u} ({magic})")
                    }
                }
                None => {
                    if urls.probe.tailscale_cli_found {
                        self.tr(
                            "已检测到本机安装了 Tailscale CLI，但当前未处于登录组网状态；启动 Tailscale 后点「重新嗅探网卡」即可生成二维码。",
                            "Tailscale CLI found, but mesh is currently stopped or logged out. Start Tailscale and click Rescan NICs.",
                        )
                        .into()
                    } else {
                        self.tr(
                            "未检测到 100.64.0.0/10 Tailscale 虚拟网卡；安装并登录 Tailscale（手机与电脑同账号）可免费跨网直连，或直接使用右侧「Pro 云中继」免装组网。",
                            "No Tailscale 100.64.0.0/10 interface detected. Install Tailscale on desktop & phone, or use Pro Cloud Relay.",
                        )
                        .into()
                    }
                }
            },
            RemoteQrChannel::RelayPro => {
                if relay_snap.state == RelayConnectionState::Connected {
                    let room = relay_snap
                        .quota
                        .as_ref()
                        .map(|q| q.room_slug.as_str())
                        .unwrap_or("-");
                    if is_zh {
                        format!(
                            "🔒 零信任端到端加密已在线 (房间: {room} · 密钥指纹: {}) — # 号后 256-bit 主密钥永不发往服务端，云中继全程零明文",
                            relay_snap.e2ee_fingerprint
                        )
                    } else {
                        format!(
                            "🔒 Zero-knowledge E2EE connected (room: {room} · key fp: {}) — # fragment key never touches relay server",
                            relay_snap.e2ee_fingerprint
                        )
                    }
                } else {
                    self.tr(
                        "🔒 填入下方 cnx-relayd 云中继节点与 cnxp_ 激活码并点击「激活并连接」，手机免装任何组网 App 即可跨 4G/5G 端到端加密扫码控制。",
                        "🔒 Enter your cnx-relayd endpoint and cnxp_ license key below and click Activate & Connect for zero-app 4G/5G E2EE mobile control.",
                    )
                    .into()
                }
            }
            RemoteQrChannel::Custom => match &urls.custom_url {
                Some(u) => {
                    if is_zh {
                        format!("自定义域名 / 反向代理入口: {u}")
                    } else {
                        format!("Custom domain / reverse proxy URL: {u}")
                    }
                }
                None => self
                    .tr(
                        "请在下方「自定义域名 / 反代地址」填入你的公网反代域名或 DDNS 地址并保存，二维码将自动刷新。",
                        "Enter your custom domain or reverse-proxy URL below and click Save to generate the QR code.",
                    )
                    .into(),
            },
        };

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "手机端远程会话控制 (自动组网嗅探 + Pro 端到端加密云中继)",
                                        "Mobile Remote Control (Auto NIC/Tailscale Probe + Pro E2EE Cloud Relay)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "自动嗅探物理局域网与 Tailscale 虚拟网卡实现零手填扫码；亦可通过 cnxp_ 激活码接入零信任 AES-256-GCM 盲中继跨 4G/5G 远程审批、传图与语音派单。",
                                        "Zero-config LAN & Tailscale NIC sniffer plus optional cnxp_ zero-knowledge AES-256-GCM cloud relay for 4G/5G multimodal control.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("局域网/组网监听", "LAN / Mesh")),
                                    )
                                    .child(SettingsSwitch::new(
                                        "remote-ctrl-lan-switch",
                                        allow_lan,
                                        self.preferences.reduced_motion,
                                        self.tr("允许局域网或组网访问", "Allow LAN or mesh access")
                                            .into(),
                                        cx.listener(|this, checked: &bool, _, cx| {
                                            this.toggle_remote_control_lan_access(*checked, cx);
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr("启用", "Enable")),
                                    )
                                    .child(SettingsSwitch::new(
                                        "remote-ctrl-enable-switch",
                                        enabled,
                                        self.preferences.reduced_motion,
                                        self.tr("启用手机远程控制", "Enable Mobile Remote Control")
                                            .into(),
                                        cx.listener(|this, checked: &bool, _, cx| {
                                            this.toggle_remote_control_enabled(*checked, cx);
                                        }),
                                    )),
                            ),
                    ),
            )
            .when(enabled, |col| {
                let latest_seq = self.native_ui.remote_gateway.latest_seq();
                let remote_snap = self.native_ui.remote_gateway.latest_snapshot();
                let remote_msg_cnt = remote_snap
                    .transcripts
                    .get(&self.session.id)
                    .map(|v| v.len())
                    .unwrap_or(self.session.messages.len());
                let remote_running = remote_snap
                    .threads
                    .iter()
                    .any(|t| t.id == self.session.id && t.running)
                    || self.is_executing;
                let continuity_cmp = crate::extension_slots::build_continuity_comparison(
                    &self.session.id,
                    &self.session.title,
                    self.session.messages.len(),
                    remote_msg_cnt,
                    remote_running,
                    remote_snap.pending_approvals.len(),
                    remote_snap.pending_questions.len(),
                    latest_seq,
                    paired_devices.len(),
                );
                let sem_health = if active_channel == RemoteQrChannel::RelayPro {
                    match relay_snap.state {
                        RelayConnectionState::Connected => {
                            if remote_running {
                                crate::extension_slots::SemanticConnectionHealth::SyncingProgress
                            } else {
                                crate::extension_slots::SemanticConnectionHealth::Connected
                            }
                        }
                        RelayConnectionState::Connecting => {
                            crate::extension_slots::SemanticConnectionHealth::Connecting
                        }
                        RelayConnectionState::QuotaExceeded
                        | RelayConnectionState::LicenseExpired
                        | RelayConnectionState::ConcurrencyExceeded
                        | RelayConnectionState::AuthFailed => {
                            crate::extension_slots::SemanticConnectionHealth::DegradedWarning
                        }
                        RelayConnectionState::Disabled | RelayConnectionState::Disconnected => {
                            crate::extension_slots::SemanticConnectionHealth::Disconnected
                        }
                    }
                } else if urls.direct_url_for_channel(active_channel).is_some() {
                    if remote_running {
                        crate::extension_slots::SemanticConnectionHealth::SyncingProgress
                    } else {
                        crate::extension_slots::SemanticConnectionHealth::Connected
                    }
                } else {
                    crate::extension_slots::SemanticConnectionHealth::DegradedWarning
                };
                let (health_zh, health_en) = sem_health.label_zh_en();
                let health_lbl = if is_zh { health_zh } else { health_en };
                let (health_bg, health_fg) = match sem_health {
                    crate::extension_slots::SemanticConnectionHealth::Connected => {
                        (rgba(c.interaction_confirmation_surface), rgb(c.accent_green))
                    }
                    crate::extension_slots::SemanticConnectionHealth::Connecting
                    | crate::extension_slots::SemanticConnectionHealth::SyncingProgress => {
                        (rgba(c.progress_surface), rgb(c.progress_foreground))
                    }
                    crate::extension_slots::SemanticConnectionHealth::DegradedWarning => {
                        (rgba(c.destructive_surface), rgb(c.workflow_active))
                    }
                    crate::extension_slots::SemanticConnectionHealth::Disconnected => {
                        (rgba(c.card_user_bg), rgba(c.foreground_subtle))
                    }
                };
                let transport_badge = match active_channel {
                    RemoteQrChannel::Lan => "TRANSPORT: LAN",
                    RemoteQrChannel::Tailscale => "TRANSPORT: TAILSCALE",
                    RemoteQrChannel::RelayPro => "TRANSPORT: E2EE RELAY",
                    RemoteQrChannel::Custom => "TRANSPORT: CUSTOM",
                };

                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .pt(px(10.))
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(rgba(c.settings_border))
                                            .bg(rgba(c.card_user_bg))
                                            .text_size(px(10.5))
                                            .font_medium()
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(transport_badge),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .bg(health_bg)
                                            .text_size(px(11.))
                                            .font_semibold()
                                            .text_color(health_fg)
                                            .child(format!("{health_lbl} · seq #{latest_seq}")),
                                    ),
                            ),
                    )
                    .when_some(continuity_cmp, |col, cmp| {
                        let takeover_sid = cmp.session_id.clone();
                        let run_tag = if cmp.remote_running {
                            self.tr("运行中", "Running")
                        } else {
                            self.tr("待命", "Idle")
                        };
                        let status_line = if is_zh {
                            format!(
                                "本地 {} / 远程 {} 条 (+{}) · 帧 #{} · 设备 {} 台 · 待处理审批 {} / 提问 {}",
                                cmp.local_message_count,
                                cmp.remote_message_count,
                                cmp.missed_messages_delta,
                                cmp.latest_seq,
                                cmp.paired_device_count,
                                cmp.remote_pending_approvals,
                                cmp.remote_pending_questions
                            )
                        } else {
                            format!(
                                "Local {} / Remote {} msgs (+{}) · seq #{} · {} device(s) · approvals {} / questions {}",
                                cmp.local_message_count,
                                cmp.remote_message_count,
                                cmp.missed_messages_delta,
                                cmp.latest_seq,
                                cmp.paired_device_count,
                                cmp.remote_pending_approvals,
                                cmp.remote_pending_questions
                            )
                        };
                        col.child(
                            div()
                                .mx(px(16.))
                                .mt(px(8.))
                                .p(px(12.))
                                .rounded(px(10.))
                                .bg(rgb(c.remote_continuity_bg))
                                .border_1()
                                .border_color(rgba(c.remote_continuity_border))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.5))
                                                        .font_semibold()
                                                        .text_color(rgb(c.remote_continuity_fg))
                                                        .child(if is_zh {
                                                            format!(
                                                                "远程会话续接面板 · {}",
                                                                cmp.session_title
                                                            )
                                                        } else {
                                                            format!(
                                                                "Remote Continuity · {}",
                                                                cmp.session_title
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgb(c.remote_continuity_surface))
                                                        .text_size(px(10.))
                                                        .text_color(rgb(c.remote_continuity_fg))
                                                        .child(run_tag),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(self.ui_text(11.))
                                                .text_color(rgb(c.remote_continuity_subtle))
                                                .child(status_line),
                                        ),
                                )
                                .child(
                                    Button::new("remote-continuity-takeover-btn")
                                        .secondary()
                                        .small()
                                        .child(self.tr("一键无缝接管", "Take Over Here"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.takeover_remote_continuity_session(
                                                takeover_sid.clone(),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                    })
                    .child(
                        div()
                            .px(px(16.))
                            .pt(px(12.))
                            .pb(px(6.))
                            .v_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .children(RemoteQrChannel::ALL.into_iter().map(|ch| {
                                                let is_sel = active_channel == ch;
                                                let tab_label = if is_zh {
                                                    ch.label_zh()
                                                } else {
                                                    ch.label_en()
                                                };
                                                let ready_dot = match ch {
                                                    RemoteQrChannel::Lan => urls.lan_url.is_some(),
                                                    RemoteQrChannel::Tailscale => {
                                                        urls.tailscale_url.is_some()
                                                    }
                                                    RemoteQrChannel::RelayPro => {
                                                        relay_snap.state
                                                            == RelayConnectionState::Connected
                                                    }
                                                    RemoteQrChannel::Custom => {
                                                        urls.custom_url.is_some()
                                                    }
                                                };
                                                let display = if ready_dot {
                                                    format!("● {tab_label}")
                                                } else {
                                                    tab_label.to_string()
                                                };
                                                super::chip_button(
                                                    format!("remote-qr-tab-{ch:?}"),
                                                    is_sel,
                                                    display,
                                                    self.ui_text(12.),
                                                    cx.theme().primary,
                                                    c,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.select_remote_qr_channel(ch, cx);
                                                }))
                                            })),
                                    )
                                    .child(
                                        Button::new("remote-rescan-nics-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("重新嗅探网卡", "Rescan NICs"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.rescan_remote_network_interfaces(cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(channel_hint),
                            ),
                    )
                    .child(
                        div()
                            .px(px(16.))
                            .pb(px(12.))
                            .h_flex()
                            .flex_wrap()
                            .items_start()
                            .gap(px(16.))
                            .child(match qr_bundle.as_ref() {
                                Some((_, _, matrix)) => {
                                    let dim = matrix.size;
                                    div()
                                        .p(px(10.))
                                        .rounded(px(8.))
                                        .bg(rgb(0xffffff))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .v_flex()
                                        .gap_0()
                                        .children((0..dim).map(|r| {
                                            div().h_flex().gap_0().children((0..dim).map(
                                                |col_idx| {
                                                    let dark = matrix.get(r, col_idx);
                                                    div().size(px(4.)).bg(rgb(if dark {
                                                        0x0f172a
                                                    } else {
                                                        0xffffff
                                                    }))
                                                },
                                            ))
                                        }))
                                        .into_any_element()
                                }
                                None => div()
                                    .w(px(148.))
                                    .h(px(148.))
                                    .p(px(12.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                                    .bg(rgba(c.card_user_bg))
                                    .v_flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "当前标签通道未就绪\n请切换可用标签或完成下方激活",
                                        "Channel not ready.\nSwitch tab or activate below.",
                                    ))
                                    .into_any_element(),
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(220.))
                                    .v_flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .px(px(8.))
                                                    .py(px(3.))
                                                    .rounded(px(6.))
                                                    .bg(rgba(c.card_user_bg))
                                                    .text_size(self.ui_text(13.))
                                                    .font_semibold()
                                                    .text_color(rgb(if qr_bundle.is_some() {
                                                        c.accent_green
                                                    } else {
                                                        c.workflow_active
                                                    }))
                                                    .child(match &qr_bundle {
                                                        Some((_, ch, _)) => {
                                                            format!("PIN: {}", ch.pin_code)
                                                        }
                                                        None => match self
                                                            .native_ui
                                                            .remote_gateway
                                                            .active_pairing_challenge()
                                                        {
                                                            Some(ch) => {
                                                                format!("PIN: {}", ch.pin_code)
                                                            }
                                                            None => self
                                                                .tr(
                                                                    "配对码已消费或过期",
                                                                    "Code used or expired",
                                                                )
                                                                .into(),
                                                        },
                                                    }),
                                            )
                                            .child(
                                                Button::new("remote-ctrl-refresh-qr-btn")
                                                    .secondary()
                                                    .small()
                                                    .child(self.tr("刷新一次性二维码", "Refresh QR"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.refresh_remote_pairing_qr(cx);
                                                    })),
                                            )
                                            .when(
                                                active_channel == RemoteQrChannel::RelayPro,
                                                |row| {
                                                    row.child(
                                                        Button::new("remote-rotate-e2ee-key-btn")
                                                            .ghost()
                                                            .small()
                                                            .child(self.tr(
                                                                "轮换 E2EE 主密钥",
                                                                "Rotate E2EE Key",
                                                            ))
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.rotate_remote_relay_e2ee_key_action(cx);
                                                                },
                                                            )),
                                                    )
                                                },
                                            )
                                            .child({
                                                let open_url = preview_base_url;
                                                Button::new("remote-ctrl-open-browser-btn")
                                                    .ghost()
                                                    .small()
                                                    .child(self.tr("本机预览控制台", "Preview PWA"))
                                                    .on_click(move |_, _, _| {
                                                        let _ =
                                                            crate::open_external::open_external_url(
                                                                &open_url,
                                                            );
                                                    })
                                            }),
                                    )
                                    .when_some(qr_bundle, |info, (pair_url, _, _)| {
                                        let copy_url = pair_url.clone();
                                        let masked_preview =
                                            if active_channel == RemoteQrChannel::RelayPro {
                                                mask_fragment_secret_for_display(&pair_url)
                                            } else {
                                                pair_url
                                            };
                                        info.child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .truncate()
                                                        .child(masked_preview),
                                                )
                                                .child(
                                                    Button::new("remote-ctrl-copy-pair-url")
                                                        .ghost()
                                                        .xsmall()
                                                        .child(self.tr("复制配对链接", "Copy Link"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        copy_url.clone(),
                                                                    ),
                                                                );
                                                                this.sync_remote
                                                                    .remote_ctrl_notice = this
                                                                    .tr(
                                                                        "已复制含端到端密钥的一次性配对链接",
                                                                        "Copied single-use pairing URL",
                                                                    )
                                                                    .into();
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .pt(px(2.))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(self.tr(
                                                        "合盖或离开工位前建议开启常驻防休眠（任务运行期亦会自动保活）。",
                                                        "Enable Prevent System Sleep when away from desk (active runs also inhibit idle sleep).",
                                                    )),
                                            )
                                            .child(SettingsSwitch::new(
                                                "remote-ctrl-keep-awake-inline",
                                                keep_awake,
                                                self.preferences.reduced_motion,
                                                self.tr("常驻防休眠", "Prevent system sleep").into(),
                                                cx.listener(|this, checked: &bool, _, cx| {
                                                    this.toggle_keep_awake_enabled(*checked, cx);
                                                }),
                                            )),
                                    ),
                            ),
                    )
            })
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(self.render_pro_cloud_relay_section(&relay_snap, c, cx))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(self.render_remote_network_and_devices_section(&urls, paired_devices, c, cx))
            .into_any_element()
    }

    fn render_pro_cloud_relay_section(
        &self,
        relay_snap: &cnx_runtime::RelayClientSnapshot,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_zh = self.language == Language::Chinese;
        let cfg = &self.preferences.remote_control;
        let relay_on = cfg.relay_enabled;
        let needs_billing = relay_snap.state.needs_billing_action();
        let status_color = match relay_snap.state {
            RelayConnectionState::Connected => rgb(c.accent_green),
            RelayConnectionState::QuotaExceeded
            | RelayConnectionState::LicenseExpired
            | RelayConnectionState::AuthFailed => rgb(c.workflow_error),
            RelayConnectionState::Connecting
            | RelayConnectionState::ConcurrencyExceeded
            | RelayConnectionState::Disconnected => rgb(c.workflow_active),
            RelayConnectionState::Disabled => rgba(c.foreground_subtle),
        };

        div()
            .px(px(16.))
            .py(px(12.))
            .v_flex()
            .gap(px(8.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "Pro 零信任云中继 (cnx-relayd · 免装组网跨 4G/5G 端到端加密)",
                                        "Pro Zero-Knowledge Cloud Relay (cnx-relayd · E2EE 4G/5G Access)",
                                    )),
                            )
                            .child(
                                div()
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .text_size(px(11.))
                                    .text_color(status_color)
                                    .child(relay_snap.state.label_zh()),
                            ),
                    )
                    .child(SettingsSwitch::new(
                        "remote-relay-pro-enable-switch",
                        relay_on,
                        self.preferences.reduced_motion,
                        self.tr("启用 Pro 云中继", "Enable Pro Cloud Relay").into(),
                        cx.listener(|this, checked: &bool, _, cx| {
                            this.toggle_remote_relay_enabled(*checked, cx);
                        }),
                    )),
            )
            .when(needs_billing, |col| {
                let alert_msg = match relay_snap.state {
                    RelayConnectionState::QuotaExceeded => self.tr(
                        "⚠ 当前 cnxp_ 套餐月度流量已耗尽或单帧大小超限 (关闭码 4002)，升级 Pro/Team 或续费重置流量后即刻恢复连接。",
                        "⚠ Monthly relay traffic quota or single-frame cap exceeded (4002). Upgrade or renew your plan to resume.",
                    ),
                    _ => self.tr(
                        "⚠ 当前 cnxp_ 激活码订阅已到期 (关闭码 4003)，完成续费后点击「续费后重连」即可在 1 秒内恢复。",
                        "⚠ Your cnxp_ relay subscription has expired (4003). Renew and click Reconnect to resume immediately.",
                    ),
                };
                col.child(
                    div()
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(c.workflow_error))
                        .bg(rgba(c.destructive_surface))
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.))
                                .text_size(px(12.))
                                .text_color(rgb(c.text_primary))
                                .child(alert_msg),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .child(
                                    Button::new("relay-open-upgrade-btn")
                                        .primary()
                                        .small()
                                        .child(self.tr("立即续费 / 升级套餐", "Renew / Upgrade"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_remote_relay_upgrade_url_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("relay-reconnect-after-renew-btn")
                                        .secondary()
                                        .small()
                                        .child(self.tr("续费后重连", "Reconnect"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_remote_relay_license_and_connect(cx);
                                        })),
                                ),
                        ),
                )
            })
            .when_some(relay_snap.quota.as_ref(), |col, quota| {
                let used_str = format_relay_bytes(quota.used_bytes);
                let total_str = format_relay_bytes(quota.monthly_quota_bytes);
                let frame_cap_str = format_relay_bytes(quota.max_frame_bytes as u64);
                let pct = (quota.usage_ratio() * 100.0).round() as u32;
                let now_secs = cnx_protocol::unix_timestamp_now();
                let remain_days = quota.expires_at.saturating_sub(now_secs) / 86_400;
                let bar_fill_color = if pct >= 90 {
                    rgb(c.workflow_error)
                } else if pct >= 75 {
                    rgb(c.workflow_active)
                } else {
                    rgb(c.accent_green)
                };

                col.child(
                    div()
                        .p(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgba(c.card_user_bg))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(if is_zh {
                                            format!(
                                                "{} · 固定房间 `{}` · 单帧上限 {frame_cap_str}",
                                                quota.tier.display_label(),
                                                quota.room_slug
                                            )
                                        } else {
                                            format!(
                                                "{} · Room `{}` · Frame cap {frame_cap_str}",
                                                quota.tier.as_str().to_ascii_uppercase(),
                                                quota.room_slug
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(if is_zh {
                                            format!(
                                                "已用 {used_str} / {total_str} ({pct}%) · 剩余 {remain_days} 天"
                                            )
                                        } else {
                                            format!(
                                                "{used_str} / {total_str} ({pct}%) · {remain_days}d left"
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(rgba(c.settings_border))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(quota.usage_ratio()))
                                        .bg(bar_fill_color),
                                ),
                        ),
                )
            })
            .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                col.child(
                    div()
                        .h_flex()
                        .gap(px(8.))
                        .child(div().flex_1().child(labeled_input(
                            self.tr("云中继节点地址 (wss:// 或 https://)", "Relay Endpoint URL"),
                            &sr_inputs.remote_ctrl_relay_url_input,
                            self.ui_text(14.),
                            self.ui_text(12.),
                            c,
                            self.preferences.reduced_motion,
                        )))
                        .child(div().flex_1().child(labeled_input(
                            self.tr("Pro 激活码 (cnxp_...，加密存入钥匙串)", "License Key (cnxp_...)"),
                            &sr_inputs.remote_ctrl_relay_key_input,
                            self.ui_text(14.),
                            self.ui_text(12.),
                            c,
                            self.preferences.reduced_motion,
                        ))),
                )
                .child(
                    div()
                        .h_flex()
                        .gap(px(8.))
                        .items_end()
                        .child(div().flex_1().child(labeled_input(
                            self.tr(
                                "发卡/续费购买页地址 (可选，超额或到期时一键跳转)",
                                "Renewal / Upgrade Page URL (optional)",
                            ),
                            &sr_inputs.remote_ctrl_relay_upgrade_input,
                            self.ui_text(14.),
                            self.ui_text(12.),
                            c,
                            self.preferences.reduced_motion,
                        )))
                        .child(
                            Button::new("relay-activate-connect-btn")
                                .primary()
                                .small()
                                .h(px(32.))
                                .child(self.tr("激活并连接云中继", "Activate & Connect"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_remote_relay_license_and_connect(cx);
                                })),
                        ),
                )
            })
            .when_some(
                relay_snap
                    .last_error
                    .as_ref()
                    .filter(|_| !needs_billing && relay_on),
                |col, err_msg| {
                    col.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.workflow_active))
                            .child(err_msg.clone()),
                    )
                },
            )
    }

    fn render_remote_network_and_devices_section(
        &self,
        urls: &cnx_runtime::ReachableRemoteUrls,
        paired_devices: Vec<cnx_runtime::PairedRemoteDevice>,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_zh = self.language == Language::Chinese;
        let cfg = &self.preferences.remote_control;
        let enabled = cfg.enabled;
        let allow_lan = cfg.allow_lan_or_tailscale;

        div()
            .px(px(16.))
            .py(px(12.))
            .v_flex()
            .gap(px(8.))
            .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                col.child(
                    div()
                        .h_flex()
                        .gap(px(8.))
                        .child(div().w(px(100.)).child(labeled_input(
                            self.tr("本地监听端口", "Bind Port"),
                            &sr_inputs.remote_ctrl_port_input,
                            self.ui_text(14.),
                            self.ui_text(12.),
                            c,
                            self.preferences.reduced_motion,
                        )))
                        .child(div().flex_1().child(labeled_input(
                            self.tr(
                                "自定义域名 / 反代地址 (仅供「自定义域名」标签使用，局域网与 Tailscale 已自动识别)",
                                "Custom Domain / Reverse Proxy Host (optional; LAN & Tailscale are auto-probed)",
                            ),
                            &sr_inputs.remote_ctrl_host_input,
                            self.ui_text(14.),
                            self.ui_text(12.),
                            c,
                            self.preferences.reduced_motion,
                        ))),
                )
                .child(
                    div()
                        .h_flex()
                        .gap(px(8.))
                        .items_end()
                        .child(div().flex_1().child(labeled_input(
                            self.tr(
                                "锁屏审批与完成推送地址 (Webhook URL，支持飞书/钉钉/通用 JSON)",
                                "Approval & Completion Push Endpoint (Webhook URL, optional)",
                            ),
                            &sr_inputs.remote_ctrl_webhook_input,
                            self.ui_text(14.),
                            self.ui_text(12.),
                            c,
                            self.preferences.reduced_motion,
                        )))
                        .child(
                            Button::new("remote-ctrl-save-btn")
                                .secondary()
                                .small()
                                .h(px(32.))
                                .child(self.tr("保存配置", "Save"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_remote_control_settings(cx);
                                })),
                        )
                        .child(
                            Button::new("remote-ctrl-test-push-btn")
                                .ghost()
                                .small()
                                .h(px(32.))
                                .child(self.tr("测试推送", "Test Push"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.test_remote_webhook_push_action(cx);
                                })),
                        ),
                )
            })
            .when(!paired_devices.is_empty(), |col| {
                col.child(
                    div()
                        .pt(px(4.))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(format!(
                                    "{} ({})",
                                    self.tr("已配对的远程设备", "Paired Mobile Devices"),
                                    paired_devices.len()
                                )),
                        )
                        .children(paired_devices.into_iter().map(|dev| {
                            let revoke_id = dev.device_id.clone();
                            let ip_tag = dev.last_ip.as_deref().unwrap_or("e2ee-relay");
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.))
                                        .text_color(rgb(c.text_primary))
                                        .truncate()
                                        .child(format!(
                                            "{} · {} ({ip_tag})",
                                            dev.device_name, dev.device_id
                                        )),
                                )
                                .child(
                                    Button::new(format!("revoke-dev-{}", dev.device_id))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("吊销令牌", "Revoke"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.revoke_paired_remote_device(&revoke_id, cx);
                                        })),
                                )
                        })),
                )
            })
            .child({
                let listen_addr = self.native_ui.remote_gateway.listening_addr();
                let whisper_ready = crate::voice_input::is_offline_transcription_ready(
                    &self.effective_voice_config(),
                );
                let sleep_active = self.native_ui.keep_awake.is_active();
                let relay_snap = self.native_ui.remote_gateway.relay_status();

                let (gw_ok, gw_text) = match (enabled, listen_addr) {
                    (true, Some(addr)) => (
                        true,
                        if is_zh {
                            format!("本地网关: {addr}")
                        } else {
                            format!("Gateway: {addr}")
                        },
                    ),
                    (true, None) => (
                        false,
                        self.tr("本地网关: 绑定中或端口占用", "Gateway: Pending / Port busy")
                            .into(),
                    ),
                    (false, _) => (
                        false,
                        self.tr("本地网关: 未启用", "Gateway: Disabled").into(),
                    ),
                };

                let lan_ok = urls.lan_url.is_some();
                let lan_text = match &urls.lan_url {
                    Some(u) => {
                        if is_zh {
                            format!("局域网嗅探: {u}")
                        } else {
                            format!("LAN Probe: {u}")
                        }
                    }
                    None => self
                        .tr("局域网嗅探: 未连接", "LAN Probe: None")
                        .into(),
                };

                let ts_ok = urls.tailscale_url.is_some();
                let ts_text = match &urls.tailscale_url {
                    Some(u) => format!("Tailscale: {u}"),
                    None => self
                        .tr("Tailscale: 未组网", "Tailscale: Inactive")
                        .into(),
                };

                let relay_ok = relay_snap.state == RelayConnectionState::Connected;
                let relay_text = if cfg.relay_enabled {
                    format!("Pro 云中继: {}", relay_snap.state.label_zh())
                } else {
                    self.tr("Pro 云中继: 未开启", "Pro Relay: Off").into()
                };

                let wh_text: String = if whisper_ready {
                    self.tr("离线 Whisper: 就绪", "Offline Whisper: Ready")
                        .into()
                } else {
                    self.tr("离线 Whisper: 未配置", "Offline Whisper: Missing")
                        .into()
                };
                let sl_text: String = if sleep_active {
                    self.tr("防休眠: 守护中", "Sleep Guard: Active").into()
                } else {
                    self.tr("防休眠: 任务期保活", "Sleep Guard: Auto on run")
                        .into()
                };

                let make_pill = |ok: bool, warn_when_false: bool, text: String| {
                    let fg = if ok {
                        rgb(c.accent_green)
                    } else if warn_when_false {
                        rgb(c.workflow_active)
                    } else {
                        rgba(c.foreground_subtle)
                    };
                    div()
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgba(c.card_user_bg))
                        .text_size(px(11.))
                        .text_color(fg)
                        .child(text)
                };

                div()
                    .pt(px(6.))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "多通道网络与多模态自检 (Self-Check)",
                                        "Multi-Channel Network & Multimodal Self-Check",
                                    )),
                            )
                            .child(
                                Button::new("remote-ctrl-run-doctor-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("运行完整诊断 (/doctor)", "Run /doctor"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_doctor_command(true, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(make_pill(gw_ok, enabled, gw_text))
                            .child(make_pill(lan_ok, enabled && allow_lan && !ts_ok && !relay_ok, lan_text))
                            .child(make_pill(ts_ok, false, ts_text))
                            .child(make_pill(relay_ok, cfg.relay_enabled, relay_text))
                            .child(make_pill(whisper_ready, true, wh_text))
                            .child(make_pill(sleep_active, false, sl_text)),
                    )
            })
            .when(!self.sync_remote.remote_ctrl_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.sync_remote.remote_ctrl_notice.clone()),
                )
            })
    }

    pub(super) fn im_bot_gateway_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let cfg = &self.preferences.im_bots;
        let bind_hint = self
            .native_ui
            .im_bot_bind_code
            .as_ref()
            .filter(|(_, exp)| *exp > cnx_app::desktop_state::now())
            .map(|(code, _)| code.clone());
        let tg_paired = usize::from(cfg.telegram.bound_chat_id.is_some());
        let fs_paired = usize::from(!cfg.feishu.bound_open_chat_id.trim().is_empty());
        let (gran_zh, gran_en) = cfg.reply_granularity.label_zh_en();
        let gran_label = if is_zh { gran_zh } else { gran_en };

        div()
            .id("im-bot-gateway-card")
            .w_full()
            .p_4()
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.card_bg))
            .v_flex()
            .gap(px(10.))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.5))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "双向 IM 机器人协作网关（飞书 / Telegram）",
                                        "Bidirectional IM Bot Gateway (Feishu / Telegram)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "纯出站长轮询免公网端口映射；通过 /bind 一次性配对码绑定聊天，远程下发任务、切换工作区与审批工具。",
                                        "Outbound-only long-polling without public port exposure; pair via one-time /bind code to run tasks, switch workspaces, and approve tools.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Button::new("im-bot-gen-bind-code")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr("生成 /bind 配对码", "New /bind Code"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.generate_im_bot_bind_code_action(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("im-bot-toggle-enabled")
                                    .primary()
                                    .xsmall()
                                    .selected(cfg.enabled)
                                    .child(if cfg.enabled {
                                        self.tr("✓ 网关运行中", "✓ Gateway Active")
                                    } else {
                                        self.tr("启动 IM 网关", "Enable Gateway")
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_im_bot_gateway_action(window, cx);
                                    })),
                            ),
                    ),
            )
            .when_some(bind_hint, |card, code| {
                let copy_cmd = format!("/bind {code}");
                card.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(c.link))
                        .bg(rgba(c.card_user_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(12.))
                                .text_color(rgb(c.link))
                                .child(if is_zh {
                                    format!("请在机器人私聊发送：/bind {code} （10 分钟内有效）")
                                } else {
                                    format!("Send in bot DM: /bind {code} (valid for 10 min)")
                                }),
                        )
                        .child(
                            Button::new("im-bot-copy-bind-cmd")
                                .ghost()
                                .xsmall()
                                .child(self.tr("复制指令", "Copy"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        copy_cmd.clone(),
                                    ));
                                    this.native_ui.im_bot_notice = this
                                        .tr("已复制 /bind 配对指令", "Copied /bind command")
                                        .into();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Button::new("im-bot-tg-toggle")
                            .ghost()
                            .xsmall()
                            .selected(cfg.telegram.enabled)
                            .child(if is_zh {
                                format!("Telegram 长轮询（已配对 {tg_paired}）")
                            } else {
                                format!("Telegram Long-Poll ({tg_paired} paired)")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.ensure_im_bot_inputs(window, cx);
                                this.preferences.im_bots.telegram.enabled =
                                    !this.preferences.im_bots.telegram.enabled;
                                this.persist_active_session();
                                this.sync_im_bot_gateway_poller(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("im-bot-feishu-toggle")
                            .ghost()
                            .xsmall()
                            .selected(cfg.feishu.enabled)
                            .child(if is_zh {
                                format!("飞书卡片通道（已配对 {fs_paired}）")
                            } else {
                                format!("Feishu Card Channel ({fs_paired} paired)")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.ensure_im_bot_inputs(window, cx);
                                this.preferences.im_bots.feishu.enabled =
                                    !this.preferences.im_bots.feishu.enabled;
                                this.persist_active_session();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("im-bot-cycle-granularity")
                            .ghost()
                            .xsmall()
                            .child(format!(
                                "{}: {gran_label}",
                                self.tr("回推粒度", "Reply Detail")
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preferences.im_bots.reply_granularity =
                                    this.preferences.im_bots.reply_granularity.next();
                                this.persist_active_session();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("im-bot-allowlist-active-ws")
                            .ghost()
                            .xsmall()
                            .child(if is_zh {
                                format!(
                                    "授权当前工作区（白名单 {}）",
                                    cfg.allowed_workspaces.len()
                                )
                            } else {
                                format!(
                                    "Allow Active Workspace ({} allowed)",
                                    cfg.allowed_workspaces.len()
                                )
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let ws = this.workspace_dir.to_string_lossy().into_owned();
                                if !this
                                    .preferences
                                    .im_bots
                                    .allowed_workspaces
                                    .iter()
                                    .any(|p| p == &ws)
                                {
                                    this.preferences.im_bots.allowed_workspaces.push(ws);
                                    this.persist_active_session();
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when_some(self.native_ui.im_bot_tg_token_input.as_ref(), |card, tg_inp| {
                card.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(130.))
                                .text_size(px(11.5))
                                .text_color(rgba(c.foreground_subtle))
                                .child("Telegram Bot Token"),
                        )
                        .child(div().flex_1().child(self.settings_field(tg_inp, c))),
                )
            })
            .when_some(
                self.native_ui.im_bot_feishu_webhook_input.as_ref(),
                |card, fs_inp| {
                    card.child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(130.))
                                    .text_size(px(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("飞书机器人 Webhook", "Feishu Bot Webhook")),
                            )
                            .child(div().flex_1().child(self.settings_field(fs_inp, c)))
                            .child(
                                Button::new("im-bot-save-creds")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr("保存凭证", "Save Keys"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_im_bot_credentials_action(cx);
                                    })),
                            ),
                    )
                },
            )
            .when(self.native_ui.im_bot_tg_token_input.is_none(), |card| {
                card.child(
                    div().h_flex().justify_end().child(
                        Button::new("im-bot-open-cred-inputs")
                            .ghost()
                            .xsmall()
                            .child(self.tr(
                                "配置 Telegram Token / 飞书 Webhook 密钥…",
                                "Configure Telegram Token / Feishu Webhook…",
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.ensure_im_bot_inputs(window, cx);
                                cx.notify();
                            })),
                    ),
                )
            })
            .when(!self.native_ui.im_bot_notice.is_empty(), |card| {
                card.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.native_ui.im_bot_notice.clone()),
                )
            })
            .into_any_element()
    }
}

/// Masks the 256-bit `k=...` Base64URL secret when displaying the pairing link on screen
/// (clipboard copy still copies the full scannable URL).
pub(super) fn mask_fragment_secret_for_display(url: &str) -> String {
    let Some((prefix, rest)) = url.split_once("&k=") else {
        return url.to_string();
    };
    match rest.split_once('&') {
        Some((k_val, tail)) => {
            let short: String = k_val.chars().take(6).collect();
            format!("{prefix}&k={short}...&{tail}")
        }
        None => {
            let short: String = rest.chars().take(6).collect();
            format!("{prefix}&k={short}...")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mask_fragment_secret_for_display;

    #[test]
    fn masks_e2ee_fragment_secret_in_onscreen_preview_without_touching_room_or_pair() {
        let raw = "http://localhost:8790/#room=rm-demo&k=ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890abcdef&pair=998877";
        let masked = mask_fragment_secret_for_display(raw);
        assert_eq!(
            masked,
            "http://localhost:8790/#room=rm-demo&k=ABCDEF...&pair=998877"
        );
    }
}
