use super::*;

impl PiDesktopApp {
    pub(super) fn managed_deployment_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = cnx_app::global_deployment_store();
        let policy = store.policy();
        let now_ms = cnx_runtime::deployment::policy_now_ms();
        let state = store.effective_state(now_ms);
        let is_zh = self.language == Language::Chinese;
        let pending_audit = store.current_audit_outbox().pending_count();
        let configured = policy.mode != cnx_protocol::DeploymentMode::Standalone
            || store.fatal_error().is_some();
        let state_label: String = match state {
            cnx_runtime::deployment::PolicyEnforcementState::Active => {
                if policy.managed {
                    self.tr("受管 · 已生效", "Managed · Active").into()
                } else {
                    self.tr("个人模式", "Standalone").into()
                }
            }
            cnx_runtime::deployment::PolicyEnforcementState::OfflineGrace => {
                self.tr("离线宽限期", "Offline grace").into()
            }
            cnx_runtime::deployment::PolicyEnforcementState::Locked(_) => {
                self.tr("策略锁定", "Locked").into()
            }
        };
        let detail = if let Some(kind) = store.fatal_error() {
            if is_zh {
                format!("策略校验失败，所有高危操作已按 fail-closed 锁定: {kind:?}")
            } else {
                format!("Policy verification failed and fail-closed lock is active: {kind:?}")
            }
        } else if policy.managed {
            if is_zh {
                format!(
                    "版本 {} · 租户 {} · 网关 {} · 待上传审计 {} 条",
                    policy.policy_version,
                    if policy.tenant_id.is_empty() {
                        "-"
                    } else {
                        &policy.tenant_id
                    },
                    if policy.gateway.base_url.is_empty() {
                        "-"
                    } else {
                        &policy.gateway.base_url
                    },
                    pending_audit
                )
            } else {
                format!(
                    "Version {} · tenant {} · gateway {} · {} pending audit events",
                    policy.policy_version,
                    if policy.tenant_id.is_empty() {
                        "-"
                    } else {
                        &policy.tenant_id
                    },
                    if policy.gateway.base_url.is_empty() {
                        "-"
                    } else {
                        &policy.gateway.base_url
                    },
                    pending_audit
                )
            }
        } else if is_zh {
            format!(
                "未检测到企业托管策略文件（{}）；当前使用个人模式。可通过 CODEX_NATIVE_MANAGED_POLICY 指定策略文件。",
                cnx_app::default_managed_policy_path(&self.identity.slug()).display()
            )
        } else {
            format!(
                "No managed policy file detected ({}); running in standalone mode. Set CODEX_NATIVE_MANAGED_POLICY to a signed policy file to enroll.",
                cnx_app::default_managed_policy_path(&self.identity.slug()).display()
            )
        };
        let network_summary = if policy.managed {
            let hosts = if policy.network.allow_hosts.is_empty() {
                "-".to_string()
            } else {
                policy.network.allow_hosts.join(", ")
            };
            format!(
                "network={:?}, allow_hosts=[{}], allow_cidrs=[{}], public_endpoints={}",
                policy.network.mode,
                hosts,
                policy.network.allow_cidrs.join(", "),
                policy.network.allow_public_endpoints
            )
        } else {
            String::new()
        };
        let refresh_button = Button::new("deployment-policy-refresh")
            .ghost()
            .small()
            .child(self.tr("重新加载策略", "Reload policy"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.refresh_deployment_policy(cx);
            }));

        card(c)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(16.))
                    .py(px(16.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .h_flex()
                            .items_start()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .line_height(relative(1.45))
                                            .text_size(self.ui_text(14.))
                                            .font_semibold()
                                            .child(self.tr(
                                                "企业部署策略 / 网关托管",
                                                "Managed Deployment Policy",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .line_height(relative(1.5))
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(detail),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .when(configured, |row| {
                                        row.child(
                                            div()
                                                .px(px(8.))
                                                .py(px(3.))
                                                .rounded(px(6.))
                                                .bg(rgba(c.card_border))
                                                .text_size(self.ui_text(11.))
                                                .child(state_label.clone()),
                                        )
                                    })
                                    .child(refresh_button),
                            ),
                    )
                    .when(!network_summary.is_empty(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .line_height(relative(1.5))
                                .text_size(self.ui_text(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(network_summary),
                        )
                    })
                    .when(!policy.managed, |col| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .line_height(relative(1.5))
                                .text_size(self.ui_text(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr(
                                    "个人模式不依赖 Elygate；托管模式下模型请求统一经企业网关，策略签名校验失败或过期将 fail-closed。",
                                    "Standalone mode has no gateway dependency; managed mode routes model calls through the enterprise gateway and fails closed on invalid or expired signed policy.",
                                )),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn refresh_deployment_policy(&mut self, cx: &mut Context<Self>) {
        let store = cnx_app::global_deployment_store();
        let now_ms = cnx_runtime::deployment::policy_now_ms();
        self.settings_ui.settings_saved = false;
        self.settings_ui.settings_error.clear();
        let worker = self
            .runtime
            .spawn(async move { store.reload(now_ms).await });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(policy)) => {
                        this.settings_ui.settings_saved = true;
                        this.settings_ui.settings_error.clear();
                        if policy.managed {
                            if policy.security.force_dlp {
                                this.preferences.dlp_guard_enabled = true;
                            }
                            if policy.network.mode == cnx_protocol::NetworkMode::AirGapped {
                                this.preferences.sandbox_allow_network = false;
                            }
                            if policy.network.restrict_to_allow_hosts {
                                this.preferences.sandbox_allowed_domains =
                                    policy.network.allow_hosts.clone();
                            }
                        }
                        this.persist_active_session();
                    }
                    Ok(Err(kind)) => {
                        this.settings_ui.settings_error =
                            format!("Deployment policy refresh failed: {kind:?}");
                    }
                    Err(err) => {
                        this.settings_ui.settings_error =
                            format!("Deployment policy task error: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
