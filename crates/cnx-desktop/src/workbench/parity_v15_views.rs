//! Pure-Rust GPUI Wave 15 Parity Panel Views (Zero Embedded Browser Views):
//! - Activity Recency Grouping & Scheduled Task Filter Bar (`#activity-grouping-bar`)
//! - Review Test-Only Filter & Hunk Batch Triage Bar (`#review-triage-bar`)
//! - Multi-Model Fallback & Turn Cost Estimate Pill (`#composer-cost-fallback-pill`)
//! - Prompt Template Variable Slot Chips (`#prompt-template-vars-bar`)
//! - Managed Daemon Update Pin & Archive Digest Badge (`#managed-security-badge`)
//! - Opt-In OpenTelemetry Export Status Pill (`#otel-status-pill`)
//! - Command Center Auto-Close Preference Chip (`#cmd-center-autoclose-chip`)

use super::*;

#[allow(dead_code)]
impl PiDesktopApp {
    pub(super) fn render_activity_grouping_bar(
        &self,
        groups: &[cnx_runtime::activity_grouping::ActivityGroup],
        hide_scheduled: bool,
        c: &ThemeColors,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let total_items: usize = groups.iter().map(|g| g.items.len()).sum();
        let summary = if is_zh {
            format!("{} 个分组 · {} 条活动", groups.len(), total_items)
        } else {
            format!("{} group(s) · {} item(s)", groups.len(), total_items)
        };

        div()
            .id("activity-grouping-bar")
            .h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .child(
                div()
                    .h_flex()
                    .min_w_0()
                    .flex_1()
                    .items_center()
                    .gap_1p5()
                    .text_size(self.ui_text(11.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(summary),
            )
            .child(
                Button::new("activity-hide-scheduled-btn")
                    .ghost()
                    .xsmall()
                    .flex_shrink_0()
                    .selected(hide_scheduled)
                    .child(if hide_scheduled {
                        if is_zh {
                            "已隐藏定时任务"
                        } else {
                            "Scheduled hidden"
                        }
                    } else if is_zh {
                        "隐藏定时任务"
                    } else {
                        "Hide scheduled"
                    }),
            )
            .into_any_element()
    }

    pub(super) fn render_review_triage_bar(
        &self,
        hunks: &[cnx_runtime::review_triage::DiffHunkSummary],
        test_only_active: bool,
        c: &ThemeColors,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let test_count = cnx_runtime::review_triage::filter_test_only_hunks(hunks).len();
        let (auto_ids, manual_ids) = cnx_runtime::review_triage::batch_triage_hunks(
            hunks,
            &[
                cnx_runtime::review_triage::HunkCategory::TestOnly,
                cnx_runtime::review_triage::HunkCategory::FormattingOnly,
            ],
        );
        let summary = if is_zh {
            format!(
                "可批量处理 {} · 需人工审阅 {}",
                auto_ids.len(),
                manual_ids.len()
            )
        } else {
            format!(
                "Batch-safe {} · Manual {}",
                auto_ids.len(),
                manual_ids.len()
            )
        };

        div()
            .id("review-triage-bar")
            .h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .child(
                Button::new("review-test-only-btn")
                    .ghost()
                    .xsmall()
                    .flex_shrink_0()
                    .selected(test_only_active)
                    .child(if is_zh {
                        format!("仅看测试 ({test_count})")
                    } else {
                        format!("Tests only ({test_count})")
                    }),
            )
            .child(
                div()
                    .text_size(self.ui_text(11.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(summary),
            )
            .into_any_element()
    }

    pub(super) fn render_cost_estimate_and_fallback_pill(
        &self,
        estimate: &cnx_runtime::model_resilience::TurnCostEstimate,
        active_model: &str,
        is_fallback: bool,
        c: &ThemeColors,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let cost_text = format!("~${:.4}–${:.4}", estimate.low_usd, estimate.high_usd);
        let label = if is_fallback {
            if is_zh {
                format!("{active_model} (备用) · {cost_text}")
            } else {
                format!("{active_model} (fallback) · {cost_text}")
            }
        } else {
            format!("{active_model} · {cost_text}")
        };

        div()
            .id("composer-cost-fallback-pill")
            .h_flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_0p5()
            .rounded(px(6.))
            .border_1()
            .border_color(rgba(c.card_border))
            .text_size(self.ui_text(10.5))
            .text_color(if is_fallback {
                rgb(c.text_primary)
            } else {
                rgba(c.foreground_subtle)
            })
            .when(is_fallback, |d| {
                d.child(Icon::new(Glyph::TriangleAlert).size(px(11.)))
            })
            .child(label)
            .into_any_element()
    }

    pub(super) fn render_prompt_template_vars_bar(
        &self,
        vars: &[String],
        missing: &[String],
        c: &ThemeColors,
    ) -> Option<AnyElement> {
        if vars.is_empty() {
            return None;
        }
        let is_zh = self.language == Language::Chinese;
        let header = if missing.is_empty() {
            if is_zh {
                "模板变量已就绪".to_string()
            } else {
                "Template ready".to_string()
            }
        } else if is_zh {
            format!("待填变量：{}", missing.join(", "))
        } else {
            format!("Missing vars: {}", missing.join(", "))
        };

        Some(
            div()
                .id("prompt-template-vars-bar")
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(c.card_border))
                .bg(rgb(c.card_bg))
                .text_size(self.ui_text(11.))
                .text_color(if missing.is_empty() {
                    rgba(c.foreground_subtle)
                } else {
                    rgb(c.text_primary)
                })
                .child(header)
                .into_any_element(),
        )
    }

    pub(super) fn render_managed_security_badge(
        &self,
        policy: &cnx_runtime::managed_security::DaemonUpdatePolicy,
        archive_verified: bool,
        c: &ThemeColors,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let policy_label = match policy {
            cnx_runtime::managed_security::DaemonUpdatePolicy::AllowAutoUpdate => {
                if is_zh {
                    "允许自动更新"
                } else {
                    "Auto-update on"
                }
            }
            cnx_runtime::managed_security::DaemonUpdatePolicy::PinnedVersion { version } => {
                if is_zh {
                    return div()
                        .id("managed-security-badge")
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .text_size(self.ui_text(10.5))
                        .text_color(rgba(c.foreground_subtle))
                        .child(format!(
                            "版本锁定 {version} · {}",
                            if archive_verified {
                                "摘要已验"
                            } else {
                                "未验签"
                            }
                        ))
                        .into_any_element();
                } else {
                    return div()
                        .id("managed-security-badge")
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .text_size(self.ui_text(10.5))
                        .text_color(rgba(c.foreground_subtle))
                        .child(format!(
                            "Pinned {version} · {}",
                            if archive_verified {
                                "Digest OK"
                            } else {
                                "Unverified"
                            }
                        ))
                        .into_any_element();
                }
            }
            cnx_runtime::managed_security::DaemonUpdatePolicy::AdminDisabled => {
                if is_zh {
                    "更新已锁定"
                } else {
                    "Updates locked"
                }
            }
        };
        let sig_label = if archive_verified {
            if is_zh {
                "摘要已验"
            } else {
                "Digest OK"
            }
        } else if is_zh {
            "未验签"
        } else {
            "Unverified"
        };

        div()
            .id("managed-security-badge")
            .px_2()
            .py_0p5()
            .rounded(px(6.))
            .border_1()
            .border_color(rgba(c.card_border))
            .text_size(self.ui_text(10.5))
            .text_color(rgba(c.foreground_subtle))
            .child(format!("{policy_label} · {sig_label}"))
            .into_any_element()
    }

    pub(super) fn render_otel_status_pill(
        &self,
        config: &cnx_runtime::otel_contract::OtelExportConfig,
        c: &ThemeColors,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let label = if config.enabled {
            if is_zh {
                "OTLP 导出已启用"
            } else {
                "OTLP export on"
            }
        } else if is_zh {
            "OTLP 导出已关闭"
        } else {
            "OTLP export off"
        };
        div()
            .id("otel-status-pill")
            .px_2()
            .py_0p5()
            .rounded(px(6.))
            .border_1()
            .border_color(rgba(c.card_border))
            .text_size(self.ui_text(10.5))
            .text_color(rgba(c.foreground_subtle))
            .child(label)
            .into_any_element()
    }

    pub(super) fn render_command_center_autoclose_chip(
        &self,
        behavior: cnx_runtime::ui_flow_prefs::CommandCenterBehavior,
        c: &ThemeColors,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let label = if behavior.auto_close_on_switch {
            if is_zh {
                "切换后自动收起"
            } else {
                "Auto-close on switch"
            }
        } else if is_zh {
            "切换后保持打开"
        } else {
            "Stay open on switch"
        };
        div()
            .id("cmd-center-autoclose-chip")
            .px_2()
            .py_0p5()
            .rounded(px(6.))
            .border_1()
            .border_color(rgba(c.card_border))
            .text_size(self.ui_text(10.5))
            .text_color(rgba(c.foreground_subtle))
            .child(label)
            .into_any_element()
    }
}
