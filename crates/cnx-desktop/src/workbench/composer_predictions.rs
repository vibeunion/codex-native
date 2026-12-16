//! Official Codex Desktop `26.1209` Composer Ergonomics:
//! - Post-turn Composer Predictions ghost-text suggestion (`Tab` accepts into editable draft)
//! - Draft lint / spellcheck helper (`preferences.draft_spellcheck_enabled`) with 1-click fix
//! - Non-blocking ephemeral `/status` and `/mcp` popover cards above the composer (usable mid-turn)

use super::*;
use crate::ui_state::EphemeralSlashCard;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DraftLintHint {
    pub message: String,
    pub replacement: Option<String>,
}

pub(crate) fn inspect_draft_lint_hint(draft: &str, chinese: bool) -> Option<DraftLintHint> {
    let trimmed = draft.trim();
    if trimmed.is_empty() {
        return None;
    }

    let common_typos: &[(&str, &str)] = &[
        ("gti ", "git "),
        ("crago ", "cargo "),
        ("pyhton ", "python "),
        ("npn ", "npm "),
        ("dokcer ", "docker "),
        ("kubcetl ", "kubectl "),
    ];
    for &(bad, good) in common_typos {
        if let Some(rest) = trimmed.strip_prefix(bad) {
            let fixed = format!("{good}{rest}");
            let msg = if chinese {
                format!(
                    "拼写提示：检测到 `{}`，是否修正为 `{}`？",
                    bad.trim(),
                    good.trim()
                )
            } else {
                format!("Typo check: `{}` -> `{}`?", bad.trim(), good.trim())
            };
            return Some(DraftLintHint {
                message: msg,
                replacement: Some(fixed),
            });
        }
    }

    let fence_count = draft.matches("```").count();
    if fence_count % 2 == 1 {
        let fixed = format!("{}\n```", draft.trim_end());
        return Some(DraftLintHint {
            message: if chinese {
                "格式提示：存在未闭合的 ``` 代码块围栏".into()
            } else {
                "Draft lint: unclosed ``` fenced code block".into()
            },
            replacement: Some(fixed),
        });
    }

    None
}

#[allow(dead_code)]
pub(crate) fn synthesize_next_composer_prediction(
    dirty_files: usize,
    diag_count: usize,
    last_assistant_text: &str,
    chinese: bool,
) -> Option<String> {
    let lower = last_assistant_text.to_ascii_lowercase();
    if diag_count > 0 {
        return Some(if chinese {
            "检查并修复当前工作区新增的编译/LSP 诊断告警".into()
        } else {
            "Fix the remaining compiler/LSP diagnostics in the workspace".into()
        });
    }
    if dirty_files > 0
        && (lower.contains("updated")
            || lower.contains("implemented")
            || last_assistant_text.contains("已修改")
            || last_assistant_text.contains("已完成")
            || last_assistant_text.contains("修复"))
    {
        return Some(if chinese {
            "运行相关单元测试并审查当前 Git 变更边界情况".into()
        } else {
            "Run the relevant unit tests and review the Git diff for edge cases".into()
        });
    }
    if dirty_files > 0 {
        return Some(if chinese {
            "总结当前工作区变更并拟定简洁的 Git 提交说明".into()
        } else {
            "Summarize the current changes and draft a concise commit message".into()
        });
    }
    None
}

impl PiDesktopApp {
    pub(crate) fn try_handle_ephemeral_slash_command(
        &mut self,
        raw_prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cmd = raw_prompt.trim();
        let card = match cmd {
            "/status" => Some(EphemeralSlashCard::Status),
            "/mcp" => Some(EphemeralSlashCard::Mcp),
            _ => None,
        };
        let Some(card) = card else {
            return false;
        };
        self.overlay_ui.ephemeral_slash_card = if self.overlay_ui.ephemeral_slash_card == Some(card)
        {
            None
        } else {
            Some(card)
        };
        self.input_state
            .update(cx, |input, cx| input.clean(window, cx));
        self.draft_state.drafts.remove(&self.session.id);
        cx.notify();
        true
    }

    pub(crate) fn accept_composer_prediction(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.preferences.composer_predictions_enabled || self.is_executing {
            return false;
        }
        if !self.input_state.read(cx).value().is_empty() {
            return false;
        }
        let Some(pred) = self.overlay_ui.composer_prediction.take() else {
            return false;
        };
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), pred.clone());
        self.input_state.update(cx, |input, cx| {
            input.set_value(pred, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
        true
    }

    pub(super) fn render_composer_prediction_and_lint_bars(
        &self,
        draft: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;

        // 1. Ghost-text prediction bar when draft is empty & turn is idle
        if draft.is_empty() && !self.is_executing && self.preferences.composer_predictions_enabled {
            if let Some(ref pred) = self.overlay_ui.composer_prediction {
                let pred_text = pred.clone();
                return Some(
                    div()
                        .id("composer-prediction-ghost-bar")
                        .mx_2p5()
                        .mb_1()
                        .px_2p5()
                        .py_1()
                        .rounded(px(8.))
                        .bg(colors.surface)
                        .border_1()
                        .border_color(colors.border_subtle)
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Icon::new(Glyph::Sparkles)
                                        .size(px(12.5))
                                        .text_color(colors.link),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(self.ui_px(12.))
                                        .italic()
                                        .text_color(colors.text_muted)
                                        .child(pred_text),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("accept-composer-prediction")
                                        .ghost()
                                        .xsmall()
                                        .child(if is_zh { "Tab 采纳" } else { "Tab Accept" })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.accept_composer_prediction(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("dismiss-composer-prediction")
                                        .ghost()
                                        .xsmall()
                                        .icon(Glyph::X)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.overlay_ui.composer_prediction = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }

        // 2. Draft lint / spellcheck helper when draft is non-empty
        if !draft.is_empty() && self.preferences.draft_spellcheck_enabled {
            if let Some(hint) = inspect_draft_lint_hint(draft, is_zh) {
                let replacement = hint.replacement.clone();
                return Some(
                    div()
                        .id("composer-draft-lint-bar")
                        .mx_2p5()
                        .mb_1()
                        .px_2p5()
                        .py_1()
                        .rounded(px(8.))
                        .bg(colors.warning_surface)
                        .border_1()
                        .border_color(colors.warning_border)
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(self.ui_px(11.5))
                                .text_color(colors.warning_text)
                                .child(hint.message),
                        )
                        .when_some(replacement, |row, fixed| {
                            row.child(
                                Button::new("apply-draft-lint-fix")
                                    .ghost()
                                    .xsmall()
                                    .child(if is_zh { "一键修正" } else { "Fix" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.prefill_composer_draft(fixed.clone(), window, cx);
                                    })),
                            )
                        })
                        .into_any_element(),
                );
            }
        }

        None
    }

    pub(super) fn render_ephemeral_slash_popover(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let card = self.overlay_ui.ephemeral_slash_card?;
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;

        let body: AnyElement = match card {
            EphemeralSlashCard::Status => {
                let model = self.effective_model_id();
                let effort = self.effective_reasoning_effort();
                let policy = self.effective_policy_profile_for_session(&self.session.id);
                let sandbox = self.effective_sandbox_config();
                let usage =
                    cnx_runtime::compact::estimate_context_usage(&self.session.messages, &model);
                let branch = if self.review.active_branch.trim().is_empty() {
                    self.session
                        .git_branch
                        .as_deref()
                        .unwrap_or("detached")
                        .to_string()
                } else {
                    self.review.active_branch.clone()
                };
                let run_state = if self.is_executing {
                    if is_zh {
                        "运行中（非阻塞实时状态）"
                    } else {
                        "Running (non-blocking live view)"
                    }
                } else if is_zh {
                    "空闲就绪"
                } else {
                    "Idle"
                };

                let status_tab = self.aux_ui.status_popover_tab;
                let telem = self.aux_ui.last_provider_telemetry.as_ref();
                let rate_req_summary = telem
                    .and_then(|t| match (t.requests_remaining, t.requests_limit) {
                        (Some(rem), Some(lim)) => Some(format!("{rem}/{lim} req")),
                        (Some(rem), None) => Some(format!("{rem} req rem")),
                        _ => None,
                    })
                    .unwrap_or_else(|| "n/a".into());
                let rate_tok_summary = telem
                    .and_then(|t| match (t.tokens_remaining, t.tokens_limit) {
                        (Some(rem), Some(lim)) => Some(format!("{rem}/{lim} tok")),
                        (Some(rem), None) => Some(format!("{rem} tok rem")),
                        _ => None,
                    })
                    .unwrap_or_else(|| "n/a".into());
                let tier_txt = if self.preferences.service_tier.trim().is_empty() {
                    "auto"
                } else {
                    self.preferences.service_tier.trim()
                };
                let approved_session_cnt = self
                    .session_always_approved_tools
                    .get(&self.session.id)
                    .map(|s| s.len())
                    .unwrap_or(0);
                let global_rules_cnt = self
                    .policy_hooks
                    .approval_rules
                    .iter()
                    .filter(|r| r.enabled)
                    .count();
                let project_rules_cnt = self
                    .policy_hooks
                    .project_approval_rules
                    .iter()
                    .filter(|r| r.enabled)
                    .count();
                let copy_summary = format!(
                    "State: {run_state}\nModel: {model} ({effort:?}, tier={tier_txt})\nContext: {} / {} tok ({}%, est ${:.4})\nRate Limits: {rate_req_summary} · {rate_tok_summary}\nPolicy: {policy:?} · Sandbox: {:?} (network={}) · Git: {branch}\nApproved Session Tools: {approved_session_cnt} · Active Rules: {project_rules_cnt} project / {global_rules_cnt} global",
                    usage.estimated_tokens,
                    usage.context_window,
                    usage.usage_pct,
                    usage.estimated_cost_usd,
                    sandbox.mode,
                    sandbox.allow_network,
                );

                div()
                    .v_flex()
                    .gap_1p5()
                    .text_size(self.ui_px(12.))
                    .text_color(colors.text)
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("status-tab-usage")
                                            .ghost()
                                            .xsmall()
                                            .selected(status_tab == 0)
                                            .child(if is_zh {
                                                "用量与速率 (Usage)"
                                            } else {
                                                "Usage & Limits"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.aux_ui.status_popover_tab = 0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("status-tab-permissions")
                                            .ghost()
                                            .xsmall()
                                            .selected(status_tab == 1)
                                            .child(if is_zh {
                                                "权限与沙箱 (Permissions)"
                                            } else {
                                                "Permissions & Sandbox"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.aux_ui.status_popover_tab = 1;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("status-tab-context")
                                            .ghost()
                                            .xsmall()
                                            .selected(status_tab == 2)
                                            .child(if is_zh {
                                                "上下文构成 (Context)"
                                            } else {
                                                "Context Breakdown"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.aux_ui.status_popover_tab = 2;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                Button::new("status-copy-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(if is_zh { "复制诊断" } else { "Copy" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy_summary.clone(),
                                        ));
                                        this.status_message = this
                                            .tr("已复制 /status 实时诊断信息", "Copied /status diagnostics")
                                            .into();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(status_tab == 0, |col| {
                        let summary_mode = self.preferences.reasoning_summary;
                        let rollout_cap = if self.preferences.rollout_token_budget == 0 {
                            "unlimited".to_string()
                        } else {
                            format!("{} tok", self.preferences.rollout_token_budget)
                        };
                        let session_spend: f64 = usage.estimated_cost_usd;
                        let today_str = desktop_state::today_utc_date();
                        let month_prefix = today_str.get(..7).unwrap_or(today_str.as_str());
                        let today_spend: f64 = self
                            .aux_ui
                            .usage_ledger
                            .iter()
                            .filter(|e| e.date == today_str)
                            .map(|e| e.cost_usd)
                            .sum();
                        let month_spend: f64 = self
                            .aux_ui
                            .usage_ledger
                            .iter()
                            .filter(|e| e.date.starts_with(month_prefix))
                            .map(|e| e.cost_usd)
                            .sum();
                        let warn_opt = desktop_state::check_budget_threshold_warning_localized(
                            &self.preferences.budget,
                            month_spend,
                            today_spend,
                            session_spend,
                            self.preferences.session_budget_usd,
                            is_zh,
                        );
                        let sticky_prov = self
                            .session
                            .model_provider
                            .as_deref()
                            .unwrap_or("auto");
                        let spend_line = match warn_opt {
                            Some(ref w) => format!(
                                "{}: {} / {} tok ({}%) · Rollout: {rollout_cap} · Spend: ${session_spend:.4} · Today ${today_spend:.4} · Month ${month_spend:.4} ({w})",
                                if is_zh { "上下文与月度花费" } else { "Context & Spend" },
                                usage.estimated_tokens,
                                usage.context_window,
                                usage.usage_pct,
                            ),
                            None => format!(
                                "{}: {} / {} tok ({}%) · Rollout: {rollout_cap} · Spend: ${session_spend:.4} · Today ${today_spend:.4} · Month ${month_spend:.4}",
                                if is_zh { "上下文与月度花费" } else { "Context & Spend" },
                                usage.estimated_tokens,
                                usage.context_window,
                                usage.usage_pct,
                            ),
                        };
                        let rows = [
                            (
                                "status-copy-model",
                                format!(
                                    "{}: {run_state} · {}: {model} ({effort:?} · sum:{summary_mode:?} · {tier_txt} · {sticky_prov})",
                                    if is_zh { "状态" } else { "State" },
                                    if is_zh { "模型" } else { "Model" },
                                ),
                            ),
                            ("status-copy-ctx", spend_line),
                            (
                                "status-copy-rate",
                                format!(
                                    "{}: {rate_req_summary} · {rate_tok_summary} · Git: {branch}",
                                    if is_zh { "速率配额" } else { "Rate Limits" },
                                ),
                            ),
                        ];
                        col.children(rows.into_iter().map(|(btn_id, line)| {
                            let val_to_copy = line.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(div().min_w_0().flex_1().truncate().child(line))
                                .child(
                                    Button::new(btn_id)
                                        .ghost()
                                        .xsmall()
                                        .child(if is_zh { "复制" } else { "Copy" })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(
                                                    val_to_copy.clone(),
                                                ),
                                            );
                                            this.status_message = this
                                                .tr("已复制该状态字段", "Copied status field")
                                                .into();
                                            cx.notify();
                                        })),
                                )
                        }))
                    })
                    .when(status_tab == 1, |col| {
                        let hook_entries = self.cached_hook_trust_entries(cx);
                        let hooks_trusted = hook_entries
                            .iter()
                            .filter(|e| {
                                matches!(
                                    e.status,
                                    cnx_runtime::HookTrustStatus::Trusted { .. }
                                        | cnx_runtime::HookTrustStatus::ManagedTrusted
                                )
                            })
                            .count();
                        let hooks_total = hook_entries.len();
                        let rows = [
                            (
                                "status-copy-policy",
                                format!(
                                    "{}: {:?} · Sandbox: {:?} (Net: {})",
                                    if is_zh { "执行策略" } else { "Policy" },
                                    policy,
                                    sandbox.mode,
                                    if sandbox.allow_network { "allow" } else { "off" },
                                ),
                            ),
                            (
                                "status-copy-rules",
                                format!(
                                    "{}: {approved_session_cnt} · {}: {project_rules_cnt} proj / {global_rules_cnt} global · Hooks: {hooks_trusted}/{hooks_total} trusted",
                                    if is_zh { "本会话授权" } else { "Session Approved" },
                                    if is_zh { "持久化规则" } else { "Saved Rules" },
                                ),
                            ),
                        ];
                        col.children(rows.into_iter().map(|(btn_id, line)| {
                            let val_to_copy = line.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(div().min_w_0().flex_1().truncate().child(line))
                                .child(
                                    Button::new(btn_id)
                                        .ghost()
                                        .xsmall()
                                        .child(if is_zh { "复制" } else { "Copy" })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(
                                                    val_to_copy.clone(),
                                                ),
                                            );
                                            this.status_message = this
                                                .tr("已复制该权限字段", "Copied permission field")
                                                .into();
                                            cx.notify();
                                        })),
                                )
                        }))
                    })
                    .when(status_tab == 2, |col| {
                        let xray = self.compute_context_xray_breakdown(cx);
                        let rules_tok: usize = xray
                            .instruction_items
                            .iter()
                            .filter(|i| i.enabled)
                            .map(|i| i.tokens)
                            .sum();
                        let win = usage.context_window.max(1);
                        let pct = |tok: usize| -> f64 { (tok as f64 * 100.0) / (win as f64) };
                        let layers = [
                            (
                                if is_zh { "System 基线提示词" } else { "System Base" },
                                xray.system_tokens,
                            ),
                            (
                                if is_zh { "Rules 规则指令 (AGENTS.md)" } else { "Rules (AGENTS.md / .mdc)" },
                                rules_tok,
                            ),
                            (
                                if is_zh { "Skills 技能目录" } else { "Skills Catalog" },
                                xray.skills_tokens,
                            ),
                            (
                                if is_zh { "Memories 本地记忆" } else { "Local Memories" },
                                xray.memories_tokens,
                            ),
                            (
                                if is_zh { "Docs 资料库与 Wiki (@docs)" } else { "Docs & Repo Wiki (@docs)" },
                                xray.knowledge_tokens,
                            ),
                            (
                                if is_zh { "Built-in Tools 内置工具" } else { "Built-in Tools Schema" },
                                xray.tools_tokens,
                            ),
                            (
                                if is_zh { "MCP Schemas (已扣延迟加载)" } else { "MCP Schemas (net active)" },
                                xray.mcp_tokens,
                            ),
                            (
                                if is_zh { "IDE 活跃编辑器上下文" } else { "IDE Active Context" },
                                xray.ide_tokens,
                            ),
                            (
                                if is_zh { "History 会话消息与工具输出" } else { "Conversation & Tool History" },
                                xray.history_tokens,
                            ),
                        ];
                        col.child(
                            div()
                                .text_size(self.ui_px(11.))
                                .text_color(colors.text_muted)
                                .child(if is_zh {
                                    format!(
                                        "总占用 ~{} / {} tok ({:.1}%) · 已索引资料源 {} 个",
                                        xray.total_tokens,
                                        usage.context_window,
                                        pct(xray.total_tokens),
                                        self.sync_remote.cached_docs.len()
                                    )
                                } else {
                                    format!(
                                        "Total ~{} / {} tok ({:.1}%) · {} indexed doc source(s)",
                                        xray.total_tokens,
                                        usage.context_window,
                                        pct(xray.total_tokens),
                                        self.sync_remote.cached_docs.len()
                                    )
                                }),
                        )
                        .children(layers.into_iter().map(|(label, tok)| {
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_2()
                                .py(px(2.))
                                .rounded(px(5.))
                                .bg(colors.surface)
                                .child(div().min_w_0().flex_1().truncate().child(label))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(self.ui_px(11.))
                                        .text_color(colors.text_muted)
                                        .child(format!("~{tok} tok ({:.1}%)", pct(tok))),
                                )
                        }))
                    })
                    .into_any_element()
            }
            EphemeralSlashCard::Mcp => {
                let statuses = self.mcp_manager.server_summaries();
                let configured = self.preferences.mcp_servers.len();
                let connected_cnt = statuses.iter().filter(|(_, _, _, ok)| *ok).count();
                div()
                    .v_flex()
                    .gap_1p5()
                    .text_size(self.ui_px(12.))
                    .child(
                        div()
                            .text_color(colors.text_muted)
                            .child(if is_zh {
                                format!("已配置 {configured} 个 MCP 服务，当前活跃连接 {connected_cnt} 个：")
                            } else {
                                format!("{configured} configured MCP servers ({connected_cnt} connected):")
                            }),
                    )
                    .when(statuses.is_empty(), |col| {
                        col.child(
                            div()
                                .text_color(colors.text_muted)
                                .child(if is_zh {
                                    "暂无已连接的 MCP 服务，可在「设置 -> 能力与扩展」中添加。"
                                } else {
                                    "No connected MCP servers. Add servers in Settings -> Capabilities & MCP."
                                }),
                        )
                    })
                    .children(statuses.into_iter().take(6).map(|(id, name, tool_count, connected)| {
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2()
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(colors.surface)
                            .child(
                                div()
                                    .font_medium()
                                    .text_color(colors.text)
                                    .child(format!("{name} ({id})")),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_px(11.))
                                    .text_color(if connected {
                                        colors.success_text
                                    } else {
                                        colors.warning_text
                                    })
                                    .child(format!(
                                        "{} · {tool_count} tools",
                                        if connected { "connected" } else { "disconnected" },
                                    )),
                            )
                    }))
                    .into_any_element()
            }
        };

        let title = match card {
            EphemeralSlashCard::Status => {
                if is_zh {
                    "实时会话状态 (/status)"
                } else {
                    "Live Session Status (/status)"
                }
            }
            EphemeralSlashCard::Mcp => {
                if is_zh {
                    "MCP 服务实时健康度 (/mcp)"
                } else {
                    "Live MCP Server Health (/mcp)"
                }
            }
        };

        Some(
            div()
                .id("ephemeral-slash-popover")
                .w_full()
                .mb_2()
                .p_3()
                .rounded(px(12.))
                .bg(colors.panel_surface)
                .border_1()
                .border_color(colors.border)
                .v_flex()
                .gap_2()
                .child(
                    div()
                        .w_full()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1p5()
                                .text_size(self.ui_px(12.5))
                                .font_semibold()
                                .text_color(colors.text)
                                .child(Icon::new(Glyph::Activity).size(px(13.5)).text_color(colors.link))
                                .child(title),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1()
                                .when(card == EphemeralSlashCard::Mcp, |d| {
                                    d.child(
                                        Button::new("ephemeral-open-mcp-settings")
                                            .ghost()
                                            .xsmall()
                                            .child(if is_zh { "MCP 设置" } else { "MCP Settings" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.overlay_ui.ephemeral_slash_card = None;
                                                this.settings_ui.show_settings = true;
                                                this.settings_ui.settings_section =
                                                    crate::ui_primitives::SettingsSection::AgentCapabilities;
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("close-ephemeral-slash-card")
                                        .ghost()
                                        .xsmall()
                                        .icon(Glyph::X)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.overlay_ui.ephemeral_slash_card = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(body)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn draft_lint_detects_command_typos_and_unclosed_fences() {
        let typo = inspect_draft_lint_hint("crago test --workspace", false).unwrap();
        assert_eq!(typo.replacement.as_deref(), Some("cargo test --workspace"));

        let fence = inspect_draft_lint_hint("Check:\n```rust\nfn main() {}", false).unwrap();
        assert!(fence.replacement.unwrap().ends_with("```"));
        assert!(inspect_draft_lint_hint("```rust\nfn main() {}\n```", false).is_none());
    }

    #[::core::prelude::v1::test]
    fn synthesizes_post_turn_composer_prediction_from_workspace_signals() {
        let p1 = synthesize_next_composer_prediction(3, 0, "I have updated src/lib.rs.", false);
        assert!(p1.unwrap().contains("unit tests"));
        let p2 = synthesize_next_composer_prediction(0, 2, "Done", true);
        assert!(p2.unwrap().contains("诊断"));
    }
}
