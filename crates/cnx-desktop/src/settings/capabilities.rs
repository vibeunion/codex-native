use super::*;

impl PiDesktopApp {
    pub(crate) fn toggle_mimosa_security_pack(&mut self, cx: &mut Context<Self>) {
        let active = cnx_runtime::has_mimosa_security_hooks(&self.policy_hooks.lifecycle_hooks);
        self.policy_hooks
            .lifecycle_hooks
            .retain(|h| !h.id.starts_with(cnx_runtime::MIMOSA_HOOK_ID_PREFIX));
        let mimosa_key_needle = format!("::{}", cnx_runtime::MIMOSA_HOOK_ID_PREFIX);
        self.preferences
            .trusted_hook_hashes
            .retain(|k, _| !k.contains(&mimosa_key_needle));
        if !active {
            let ws = self.active_workspace_dir();
            let builtin_hooks = cnx_runtime::builtin_mimosa_security_hooks();
            for hook in &builtin_hooks {
                let trust_key = cnx_runtime::hook_trust_key(hook, Some(&ws));
                let digest = cnx_runtime::compute_hook_trust_sha256(hook, Some(&ws));
                self.preferences
                    .trusted_hook_hashes
                    .insert(trust_key, digest);
            }
            self.policy_hooks.lifecycle_hooks.extend(builtin_hooks);
            self.status_message = self
                .tr(
                    "已启用 Mimosa 本地安全护栏包并锁定 SHA-256 Hook 指纹（写前检查 + 出站脱敏审计 + Git 门禁）",
                    "Enabled Mimosa Local Security Guard Pack with SHA-256 hook hash pinning (pre-write + DLP + Git gate)",
                )
                .into();
        } else {
            self.status_message = self
                .tr(
                    "已停用 Mimosa 本地安全护栏包并撤销对应 Hook 指纹授权",
                    "Disabled Mimosa Local Security Guard Pack and revoked pinned hook hashes",
                )
                .into();
        }
        self.invalidate_hook_trust_cache();
        self.schedule_save(cx);
        self.persist_active_session();
        cx.notify();
    }

    pub(super) fn memory_and_migration_settings(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .v_flex()
            .w_full()
            .gap(px(16.))
            .child(self.local_memory_card(c, cx))
            .child(self.cross_tool_import_card(c, cx))
            .into_any_element()
    }

    pub(super) fn agent_capabilities_settings(
        &self,
        narrow: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let primary = cx.theme().primary;
        let ws_hooks = self.cached_workspace_hooks(cx);

        let rules_card = {
            let mut combined: Vec<(cnx_runtime::ApprovalRuleScope, cnx_runtime::ApprovalRule)> =
                self.policy_hooks
                    .project_approval_rules
                    .iter()
                    .cloned()
                    .map(|r| (cnx_runtime::ApprovalRuleScope::Project, r))
                    .collect();
            combined.extend(
                self.policy_hooks
                    .approval_rules
                    .iter()
                    .cloned()
                    .map(|r| (cnx_runtime::ApprovalRuleScope::Global, r)),
            );

            card(c)
                .child(setting_row(
                    self.tr(
                        "审批信任规则 (Allowlist / Denylist)",
                        "Approval Rules (Allowlist / Denylist)",
                    ),
                    self.tr(
                        "支持前缀（cargo test *）与正则（re:...）；Denylist 黑名单优先级最高。",
                        "Supports prefix (cargo test *) and regex (re:...); Denylist always overrides Allowlist.",
                    ),
                    div()
                        .h_flex()
                        .gap(px(6.))
                        .child(
                            Button::new("toggle-rule-form-btn")
                                .secondary()
                                .small()
                                .child(if self.settings_ui.rule_form_open {
                                    self.tr("收起", "Close")
                                } else {
                                    self.tr("+ 添加规则", "+ Add Rule")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_ui.rule_form_open =
                                        !this.settings_ui.rule_form_open;
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                    narrow,
                    c,
                ))
                .when(self.settings_ui.rule_form_open, |col| {
                    col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                        .child(
                            div()
                                .px(px(16.))
                                .py(px(12.))
                                .v_flex()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(6.))
                                        .child(
                                            chip_button(
                                                "rule-act-toggle",
                                                self.policy_hooks.rule_action
                                                    == cnx_runtime::ApprovalRuleAction::Allow,
                                                match self.policy_hooks.rule_action {
                                                    cnx_runtime::ApprovalRuleAction::Allow => {
                                                        self.tr("允许 Allow", "Allow")
                                                    }
                                                    cnx_runtime::ApprovalRuleAction::Deny => {
                                                        self.tr("拦截 Deny", "Deny")
                                                    }
                                                },
                                                small_text,
                                                primary,
                                                c,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.policy_hooks.rule_action =
                                                    match this.policy_hooks.rule_action {
                                                        cnx_runtime::ApprovalRuleAction::Allow => {
                                                            cnx_runtime::ApprovalRuleAction::Deny
                                                        }
                                                        cnx_runtime::ApprovalRuleAction::Deny => {
                                                            cnx_runtime::ApprovalRuleAction::Allow
                                                        }
                                                    };
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            chip_button(
                                                "rule-scope-toggle",
                                                self.policy_hooks.rule_scope
                                                    == cnx_runtime::ApprovalRuleScope::Project,
                                                match self.policy_hooks.rule_scope {
                                                    cnx_runtime::ApprovalRuleScope::Project => {
                                                        self.tr("作用域: 项目", "Scope: Project")
                                                    }
                                                    cnx_runtime::ApprovalRuleScope::Global => {
                                                        self.tr("作用域: 全局", "Scope: Global")
                                                    }
                                                },
                                                small_text,
                                                primary,
                                                c,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.policy_hooks.rule_scope =
                                                    match this.policy_hooks.rule_scope {
                                                        cnx_runtime::ApprovalRuleScope::Project => {
                                                            cnx_runtime::ApprovalRuleScope::Global
                                                        }
                                                        cnx_runtime::ApprovalRuleScope::Global => {
                                                            cnx_runtime::ApprovalRuleScope::Project
                                                        }
                                                    };
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .when_some(self.policy_hooks.inputs.as_ref(), |col, ph_inputs| {
                                    col.child(
                                        div()
                                            .h_flex()
                                            .gap(px(8.))
                                            .items_end()
                                            .child(div().w(px(140.)).child(labeled_input(
                                                self.tr("工具名", "Tool"),
                                                &ph_inputs.rule_tool_input,
                                                font_size,
                                                small_text,
                                                c,
                                                self.preferences.reduced_motion,
                                            )))
                                            .child(div().flex_1().child(labeled_input(
                                                self.tr("命令匹配模式", "Pattern"),
                                                &ph_inputs.rule_pattern_input,
                                                font_size,
                                                small_text,
                                                c,
                                                self.preferences.reduced_motion,
                                            )))
                                            .child(
                                                Button::new("add-approval-rule-btn")
                                                    .primary()
                                                    .small()
                                                    .h(px(32.))
                                                    .child(self.tr("保存规则", "Save Rule"))
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.add_approval_rule_from_form(
                                                                window, cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
                                }),
                        )
                })
                .when(!combined.is_empty(), |col| {
                    col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                        .child(
                            div()
                                .px(px(16.))
                                .py(px(10.))
                                .v_flex()
                                .gap(px(6.))
                                .children(combined.into_iter().map(|(scope, rule)| {
                                    let rid = rule.id.clone();
                                    let rid_del = rule.id.clone();
                                    let is_deny =
                                        rule.action == cnx_runtime::ApprovalRuleAction::Deny;
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .bg(rgba(c.card_user_bg))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(6.))
                                                        .bg(rgba(if is_deny {
                                                            c.destructive_surface
                                                        } else {
                                                            c.card_bg
                                                        }))
                                                        .text_size(px(10.))
                                                        .text_color(rgb(if is_deny {
                                                            c.workflow_error
                                                        } else {
                                                            c.accent_green
                                                        }))
                                                        .child(if is_deny {
                                                            "DENY"
                                                        } else {
                                                            "ALLOW"
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(match scope {
                                                            cnx_runtime::ApprovalRuleScope::Project => "Project",
                                                            cnx_runtime::ApprovalRuleScope::Global => "Global",
                                                        }),
                                                )
                                                .when(
                                                    rule.source
                                                        == cnx_runtime::ApprovalRuleSource::CodexImported,
                                                    |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(6.))
                                                                .py(px(1.))
                                                                .rounded(px(6.))
                                                                .bg(rgba(c.card_bg))
                                                                .text_size(px(10.))
                                                                .text_color(rgb(c.accent_green))
                                                                .child(if is_zh {
                                                                    "已本地托管 · Codex"
                                                                } else {
                                                                    "Managed · Codex"
                                                                }),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.))
                                                        .truncate()
                                                        .child(format!(
                                                            "{}: {}",
                                                            rule.tool, rule.pattern
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(SettingsSwitch::new(
                                                    format!("toggle-rule-{}", rule.id),
                                                    rule.enabled,
                                                    self.preferences.reduced_motion,
                                                    rule.pattern.clone().into(),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.toggle_approval_rule(scope, &rid, cx);
                                                    }),
                                                ))
                                                .child(
                                                    Button::new(format!("del-rule-{}", rule.id))
                                                        .ghost()
                                                        .small()
                                                        .child(
                                                            Icon::new(Glyph::Trash).size(px(13.)),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.remove_approval_rule(
                                                                    scope, &rid_del, cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                })),
                        )
                })
        };

        let hooks_card = card(c)
            .child(setting_row(
                self.tr(
                    "生命周期钩子 (Lifecycle Hooks)",
                    "Lifecycle Hooks (.codex/hooks.json)",
                ),
                self.tr(
                    "支持 PreToolUse / PostToolUse / Stop 自动验证钩子（Stop 失败时可自动驱动修复）。",
                    "Run shell hooks on PreToolUse, PostToolUse, or Stop; blocking Stop hooks auto-feed failures to Agent.",
                ),
                div()
                    .h_flex()
                    .gap(px(6.))
                    .child(
                        Button::new("hook-save-ws")
                            .ghost()
                            .small()
                            .child(self.tr("写入 .codex/hooks.json", "Export JSON"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_hooks_to_workspace_file(cx);
                            })),
                    )
                    .child(
                        Button::new("toggle-hook-form-btn")
                            .secondary()
                            .small()
                            .child(if self.settings_ui.hook_form_open {
                                self.tr("收起", "Close")
                            } else {
                                self.tr("+ 添加钩子", "+ Add Hook")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_ui.hook_form_open = !this.settings_ui.hook_form_open;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
                narrow,
                c,
            ))
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child({
                let entries = self.collect_hook_trust_entries();
                let pending_count = entries
                    .iter()
                    .filter(|e| {
                        matches!(e.status, cnx_runtime::HookTrustStatus::NeedsReview { .. })
                    })
                    .count();
                let trusted_count = entries
                    .iter()
                    .filter(|e| {
                        matches!(
                            e.status,
                            cnx_runtime::HookTrustStatus::Trusted { .. }
                                | cnx_runtime::HookTrustStatus::ManagedTrusted
                        )
                    })
                    .count();
                div()
                    .px(px(16.))
                    .py(px(10.))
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
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "工作区与插件 Hook SHA-256 指纹强制信任 (Hook Hash Pinning)",
                                                "Workspace & Plugin Hook SHA-256 Hash Pinning",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(if pending_count > 0 {
                                                rgb(c.workflow_active)
                                            } else {
                                                rgba(c.foreground_subtle)
                                            })
                                            .child(if is_zh {
                                                format!(
                                                    "已信任 {trusted_count} 条 · 待审查 {pending_count} 条（磁盘内容一旦变更自动重新拦截）"
                                                )
                                            } else {
                                                format!(
                                                    "{trusted_count} trusted · {pending_count} pending review (disk modifications require re-approval)"
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(pending_count > 0, |bar| {
                                        bar.child(
                                            Button::new("settings-hooks-trust-all")
                                                .secondary()
                                                .xsmall()
                                                .child(self.tr("全部批准", "Trust All Pending"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.trust_all_pending_hooks_action(cx);
                                                })),
                                        )
                                    })
                                    .child(SettingsSwitch::new(
                                        "settings-enforce-hook-hash-trust",
                                        self.preferences.enforce_hook_hash_trust,
                                        self.preferences.reduced_motion,
                                        "Enforce Hook SHA-256 Trust".into(),
                                        cx.listener(|this, _, _, cx| {
                                            this.preferences.enforce_hook_hash_trust =
                                                !this.preferences.enforce_hook_hash_trust;
                                            this.schedule_save(cx);
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .children(
                        entries
                            .into_iter()
                            .filter(|e| e.hook.source_kind.requires_hash_trust())
                            .enumerate()
                            .map(|(idx, entry)| {
                                let key = entry.trust_key.clone();
                                let src_lbl = if is_zh {
                                    entry.hook.source_kind.label_zh()
                                } else {
                                    entry.hook.source_kind.label_en()
                                };
                                let (status_lbl, status_color, action_el) = match entry.status {
                                    cnx_runtime::HookTrustStatus::Trusted { hash } => {
                                        let short_h = hash[..10.min(hash.len())].to_string();
                                        let k = key.clone();
                                        (
                                            format!("Trusted · {short_h}"),
                                            rgb(c.accent_green),
                                            Some(
                                                Button::new(format!("settings-hook-revoke-{idx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("撤销", "Revoke"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.revoke_hook_hash_trust_action(
                                                            k.clone(),
                                                            cx,
                                                        );
                                                    }))
                                                    .into_any_element(),
                                            ),
                                        )
                                    }
                                    cnx_runtime::HookTrustStatus::NeedsReview {
                                        current_hash,
                                        ..
                                    } => {
                                        let short_h =
                                            current_hash[..10.min(current_hash.len())].to_string();
                                        let k = key.clone();
                                        let h_full = current_hash;
                                        (
                                            format!(
                                                "{} · {short_h}",
                                                self.tr("未信任", "Needs Trust")
                                            ),
                                            rgb(c.workflow_active),
                                            Some(
                                                Button::new(format!("settings-hook-trust-{idx}"))
                                                    .secondary()
                                                    .xsmall()
                                                    .child(self.tr("信任此哈希", "Trust Hash"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.trust_single_hook_hash_action(
                                                            k.clone(),
                                                            h_full.clone(),
                                                            cx,
                                                        );
                                                    }))
                                                    .into_any_element(),
                                            ),
                                        )
                                    }
                                    _ => (
                                        "Policy".to_string(),
                                        rgba(c.foreground_subtle),
                                        None,
                                    ),
                                };
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_medium()
                                                    .truncate()
                                                    .child(format!(
                                                        "{} [{}]",
                                                        entry.hook.name,
                                                        entry.hook.event.as_str()
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(status_color)
                                                    .child(format!("{src_lbl} · {status_lbl}")),
                                            ),
                                    )
                                    .when_some(action_el, |row, btn| row.child(btn))
                            }),
                    )
            })
            .when(self.settings_ui.hook_form_open, |col| {
                let app = cx.entity().downgrade();
                let current_event_label = if is_zh {
                    self.policy_hooks.hook_event.label_zh()
                } else {
                    self.policy_hooks.hook_event.label_en()
                };
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .v_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        Button::new("hook-event-select")
                                            .secondary()
                                            .small()
                                            .child(format!(
                                                "{}: {current_event_label}",
                                                self.tr("触发时机", "Event")
                                            ))
                                            .dropdown_menu(move |mut menu, _, _| {
                                                for ev in cnx_runtime::HookEvent::ALL {
                                                    let app = app.clone();
                                                    let lbl = if is_zh {
                                                        ev.label_zh()
                                                    } else {
                                                        ev.label_en()
                                                    };
                                                    menu = menu.item(
                                                        PopupMenuItem::new(lbl).on_click(
                                                            move |_, _, cx| {
                                                                let _ =
                                                                    app.update(cx, |this, cx| {
                                                                        this.policy_hooks
                                                                            .hook_event = ev;
                                                                        cx.notify();
                                                                    });
                                                            },
                                                        ),
                                                    );
                                                }
                                                menu
                                            }),
                                    )
                                    .child(
                                        chip_button(
                                            "hook-block-toggle",
                                            self.policy_hooks.hook_block_on_failure,
                                            self.tr("失败阻断", "Blocking"),
                                            small_text,
                                            primary,
                                            c,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.policy_hooks.hook_block_on_failure =
                                                !this.policy_hooks.hook_block_on_failure;
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .when_some(self.policy_hooks.inputs.as_ref(), |col, ph_inputs| {
                                col.child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_end()
                                        .gap(px(8.))
                                        .child(div().w(px(130.)).child(labeled_input(
                                            self.tr("名称", "Name"),
                                            &ph_inputs.hook_name_input,
                                            font_size,
                                            small_text,
                                            c,
                                            self.preferences.reduced_motion,
                                        )))
                                        .child(div().w(px(130.)).child(labeled_input(
                                            self.tr("匹配工具", "Matcher"),
                                            &ph_inputs.hook_matcher_input,
                                            font_size,
                                            small_text,
                                            c,
                                            self.preferences.reduced_motion,
                                        )))
                                        .child(div().flex_1().min_w(px(180.)).child(
                                            labeled_input(
                                                self.tr("执行命令", "Command"),
                                                &ph_inputs.hook_command_input,
                                                font_size,
                                                small_text,
                                                c,
                                                self.preferences.reduced_motion,
                                            ),
                                        ))
                                        .child(
                                            Button::new("add-hook-btn")
                                                .primary()
                                                .small()
                                                .h(px(32.))
                                                .child(self.tr("保存钩子", "Save Hook"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.add_lifecycle_hook_from_form(window, cx);
                                                })),
                                        ),
                                )
                            }),
                    )
            })
            .when(
                !self.policy_hooks.lifecycle_hooks.is_empty() || !ws_hooks.is_empty(),
                |col| {
                    col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                        .child(
                            div()
                                .px(px(16.))
                                .py(px(10.))
                                .v_flex()
                                .gap(px(6.))
                                .children(self.policy_hooks.lifecycle_hooks.iter().map(|h| {
                                    let hid = h.id.clone();
                                    let hid_del = h.id.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .bg(rgba(c.card_user_bg))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .v_flex()
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(12.))
                                                        .font_medium()
                                                        .child(format!(
                                                            "[{}] {} {}",
                                                            h.event.as_str(),
                                                            h.name,
                                                            if h.block_on_failure {
                                                                "• blocking"
                                                            } else {
                                                                ""
                                                            }
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .truncate()
                                                        .child(format!(
                                                            "{}  ({})",
                                                            h.command,
                                                            h.tool_matcher
                                                                .as_deref()
                                                                .unwrap_or("*")
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(SettingsSwitch::new(
                                                    format!("toggle-hook-{}", h.id),
                                                    h.enabled,
                                                    self.preferences.reduced_motion,
                                                    h.name.clone().into(),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.toggle_lifecycle_hook(&hid, cx);
                                                    }),
                                                ))
                                                .child(
                                                    Button::new(format!("del-hook-{}", h.id))
                                                        .ghost()
                                                        .small()
                                                        .child(
                                                            Icon::new(Glyph::Trash).size(px(13.)),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.remove_lifecycle_hook(
                                                                    &hid_del, cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                }))
                                .when(!ws_hooks.is_empty(), |inner| {
                                    inner.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(format!(
                                                "{}: {}",
                                                self.tr(
                                                    "已从工作区 .codex/hooks.json 发现",
                                                    "Detected in .codex/hooks.json",
                                                ),
                                                ws_hooks.len()
                                            )),
                                    )
                                }),
                        )
                },
            );

        let tabs = [
            (
                0usize,
                "ext-tab-mcp",
                self.tr("MCP 与插件", "MCP & Plugins"),
            ),
            (
                1usize,
                "ext-tab-security",
                self.tr("安全与钩子", "Security & Hooks"),
            ),
            (
                2usize,
                "ext-tab-workspace",
                self.tr("工作区与配置", "Workspace & Config"),
            ),
            (
                3usize,
                "ext-tab-memory",
                self.tr("记忆与迁移", "Memory & Migration"),
            ),
        ];
        let tab_bar = settings_segmented_tabs(c)
            .self_start()
            .children(tabs.into_iter().map(|(tab_idx, id, label)| {
                chip_button(
                    id,
                    self.settings_ui.extensions_tab == tab_idx,
                    label,
                    font_size,
                    primary,
                    c,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings_ui.extensions_tab = tab_idx;
                    cx.notify();
                }))
            }));

        let plugin_count = self
            .codex_eco
            .codex_plugins
            .as_ref()
            .map(|s| s.plugins.len())
            .unwrap_or(0);
        let body = match self.settings_ui.extensions_tab {
            1 => div()
                .v_flex()
                .gap(px(16.))
                .child(self.mimosa_security_pack_card(c, cx))
                .child(self.security_and_dlp_card(c, cx))
                .child(rules_card)
                .child(hooks_card)
                .child(self.local_git_hooks_card(c, cx))
                .into_any_element(),
            2 => div()
                .v_flex()
                .gap(px(16.))
                .child(self.workspace_and_config_card(c, cx))
                .child(self.team_config_card(c, cx))
                .into_any_element(),
            3 => div()
                .v_flex()
                .gap(px(16.))
                .child(self.local_memory_card(c, cx))
                .child(self.local_llm_discovery_card(c, cx))
                .child(self.cross_tool_import_card(c, cx))
                .into_any_element(),
            _ => div()
                .v_flex()
                .gap(px(16.))
                .child(self.mcp_extensions_card(narrow, c, cx))
                .child(self.workspace_mcp_declarations_card(c, cx))
                .child(self.ide_bridge_card(c, cx))
                .child(collapsible_card(
                    "ext-codex-plugins",
                    self.tr("Codex 插件与生态兼容", "Codex Plugins & Ecosystem"),
                    self.tr(
                        "同步 ~/.codex 插件源、Shell 环境、Rules 与记忆摘要。",
                        "Sync ~/.codex marketplaces, shell env, rules & memory rollouts.",
                    ),
                    Some((
                        if plugin_count > 0 {
                            if is_zh {
                                format!("{plugin_count} 个插件")
                            } else {
                                format!("{plugin_count} plugins")
                            }
                            .into()
                        } else {
                            self.tr("按需展开", "Expand").into()
                        },
                        plugin_count > 0,
                    )),
                    self.settings_ui
                        .settings_expanded_cards
                        .contains("ext-codex-plugins"),
                    cx.listener(|this, _, _, cx| {
                        this.toggle_settings_card("ext-codex-plugins", cx)
                    }),
                    || self.codex_plugins_and_ecosystem_card(c, cx),
                    font_size,
                    small_text,
                    c,
                ))
                .into_any_element(),
        };

        div()
            .v_flex()
            .gap(px(16.))
            .child(tab_bar)
            .child(body)
            .into_any_element()
    }

    fn mimosa_security_pack_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let active = cnx_runtime::has_mimosa_security_hooks(&self.policy_hooks.lifecycle_hooks);
        let pillars = [
            self.tr(
                "PreToolUse 写前敏感路径与硬编码密钥阻断",
                "PreToolUse Sensitive Path & Secret Write Guard",
            ),
            self.tr(
                "UserPromptSubmit 出站凭据脱敏审计提示",
                "UserPromptSubmit Outbound Credential Audit",
            ),
            self.tr(
                "PreToolUse Git --no-verify / 强推 / 暂存区密钥门禁",
                "PreToolUse Git --no-verify / Force-Push / Staged Secret Gate",
            ),
        ];
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(14.))
                                                    .font_semibold()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(self.tr(
                                                        "Mimosa 本地安全护栏包 (可选工作流软护栏)",
                                                        "Mimosa Local Security Guard Pack (Soft Guardrails)",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded(px(6.))
                                                    .bg(rgba(if active {
                                                        c.card_user_bg
                                                    } else {
                                                        c.shortcut_bg
                                                    }))
                                                    .text_size(px(10.5))
                                                    .text_color(if active {
                                                        rgb(c.accent_green)
                                                    } else {
                                                        rgba(c.foreground_subtle)
                                                    })
                                                    .child(if active {
                                                        self.tr("✓ 已激活 3 条护栏", "✓ 3 Guards Active")
                                                    } else {
                                                        self.tr("可选插件包", "Optional Pack")
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr(
                                                "与 cnx-sandboxd 硬隔离互补：在本地工具执行与 Git 提交链路提供零侵入的写前拦截、脱敏提示与提交门禁。",
                                                "Complements cnx-sandboxd hard isolation with pre-write path/secret checks, outbound DLP reminders, and Git commit/push gates.",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .when(active, |row| {
                                        row.child(
                                            Button::new("mimosa-sync-ws-hooks")
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr(
                                                    "同步到 .codex/hooks.json",
                                                    "Sync .codex/hooks.json",
                                                ))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_hooks_to_workspace_file(cx);
                                                })),
                                        )
                                    })
                                    .child(SettingsSwitch::new(
                                        "mimosa-security-pack-switch",
                                        active,
                                        self.preferences.reduced_motion,
                                        "Mimosa Security Guard Pack".into(),
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_mimosa_security_pack(cx);
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(pillars.into_iter().map(|lbl| {
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .bg(rgba(c.card_user_bg))
                                    .text_size(px(11.))
                                    .text_color(if active {
                                        rgb(c.text_primary)
                                    } else {
                                        rgba(c.foreground_subtle)
                                    })
                                    .child(lbl)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn security_and_dlp_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "高危命令强制安全拦截器 (rm -rf / git push --force / reset --hard)",
                                        "Destructive Command Guardrail (rm -rf / git push --force / reset --hard)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "即使开启 Allow-All 或前缀信任规则，不可逆破坏命令仍强制弹窗确认并记录审计台账。",
                                        "Even with Allow-All or prefix allowlists, destructive shell commands always prompt for confirmation.",
                                    )),
                            ),
                    )
                    .child(SettingsSwitch::new(
                        "dangerous-cmd-guard-switch",
                        self.preferences.enforce_dangerous_command_guard,
                        self.preferences.reduced_motion,
                        "Dangerous command guardrail".into(),
                        cx.listener(|this, _, _, cx| {
                            this.preferences.enforce_dangerous_command_guard =
                                !this.preferences.enforce_dangerous_command_guard;
                            this.persist_active_session();
                            cx.notify();
                        }),
                    )),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .font_medium()
                                    .child(self.tr(
                                        "单轮工具步数上限 & 会话预算护栏",
                                        "Turn Step Cap & Session Budget Guard",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "默认“无限制”（自然收敛 + 80% 上下文自动压缩 + 死循环检测）；也可按需设步数或美元预算上限。",
                                        "Unlimited by default (natural convergence + 80% auto-compaction + doom-loop guard), or set an optional step/USD cap.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .children([0usize, 50, 100, 200].into_iter().map(|n| {
                                let label = if n == 0 {
                                    self.tr("无限制", "Unlimited").to_string()
                                } else {
                                    format!("{n}")
                                };
                                Button::new(format!("max-iter-{n}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(self.preferences.max_agent_iterations == n)
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_max_agent_iterations(n, cx);
                                    }))
                            }))
                            .when_some(self.policy_hooks.inputs.as_ref(), |row, ph_inputs| {
                                row.child(
                                    div()
                                        .w(px(140.))
                                        .child(self.settings_field(&ph_inputs.session_budget_input, c)),
                                )
                            })
                            .child(
                                Button::new("apply-session-budget")
                                    .ghost()
                                    .small()
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .child(self.tr("应用", "Apply"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.apply_session_budget(cx);
                                    })),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "出站密钥与敏感信息脱敏护栏 (Outbound DLP Guard)",
                                        "Outbound Secret / PII DLP Guard",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "发送给外部模型前自动扫描并脱敏 API Key、JWT、PEM 私钥、数据库密码和 Bearer Token。",
                                        "Automatically masks API keys, JWTs, PEM private keys, DB passwords, and bearer tokens before sending to LLMs.",
                                    )),
                            ),
                    )
                    .child(SettingsSwitch::new(
                        "dlp-guard-switch",
                        self.preferences.dlp_guard_enabled,
                        self.preferences.reduced_motion,
                        "Outbound secret DLP guard".into(),
                        cx.listener(|this, _, _, cx| {
                            let policy = cnx_app::global_deployment_store().policy();
                            if policy.managed && policy.security.force_dlp {
                                this.settings_ui.settings_error = this
                                    .tr(
                                        "出站 DLP 已被企业部署策略强制开启",
                                        "Outbound DLP is enforced by the managed deployment policy",
                                    )
                                    .into();
                                cx.notify();
                                return;
                            }
                            this.preferences.dlp_guard_enabled =
                                !this.preferences.dlp_guard_enabled;
                            this.persist_active_session();
                            cx.notify();
                        }),
                    )),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .v_flex()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(12.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "自定义 DLP 脱敏正则与实时测试",
                                        "Custom DLP Patterns & Live Redaction Tester",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!(
                                        "{} {}",
                                        self.preferences.dlp_custom_patterns.len(),
                                        self.tr("条规则", "patterns")
                                    )),
                            ),
                    )
                    .when_some(self.policy_hooks.inputs.as_ref(), |box_el, ph_inputs| {
                        box_el.child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(self.settings_field(&ph_inputs.dlp_pattern_input, c)),
                                )
                                .child(
                                    Button::new("dlp-pattern-add-btn")
                                        .secondary()
                                        .small()
                                        .h(px(32.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .child(self.tr("添加规则", "Add Pattern"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_dlp_custom_pattern_action(window, cx);
                                        })),
                                ),
                        )
                    })
                    .when(!self.preferences.dlp_custom_patterns.is_empty(), |box_el| {
                        box_el.child(
                            div().v_flex().gap(px(4.)).children(
                                self.preferences
                                    .dlp_custom_patterns
                                    .iter()
                                    .enumerate()
                                    .map(|(idx, pat)| {
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .px_2()
                                            .py(px(3.))
                                            .rounded(px(6.))
                                            .bg(rgb(c.panel_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(
                                                        cx.theme().mono_font_family.clone(),
                                                    )
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(c.text_primary))
                                                    .child(pat.clone()),
                                            )
                                            .child(
                                                Button::new(("dlp-pattern-rm", idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("删除", "Remove"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_dlp_custom_pattern_action(
                                                            idx, cx,
                                                        );
                                                    })),
                                            )
                                    }),
                            ),
                        )
                    })
                    .when_some(self.policy_hooks.inputs.as_ref(), |box_el, ph_inputs| {
                        box_el.child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(self.settings_field(&ph_inputs.dlp_test_input, c)),
                                )
                                .child(
                                    Button::new("dlp-test-run-btn")
                                        .ghost()
                                        .small()
                                        .h(px(32.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .child(self.tr("测试脱敏", "Test Redaction"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.test_dlp_redaction_action(cx);
                                        })),
                                ),
                        )
                    })
                    .when(!self.policy_hooks.dlp_test_result.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .px_2()
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(rgb(c.panel_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(11.5))
                                .text_color(rgb(c.muted_foreground))
                                .child(self.policy_hooks.dlp_test_result.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn workspace_and_config_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let mut keys: Vec<String> = self
            .preferences
            .trusted_workspaces
            .iter()
            .cloned()
            .collect();
        keys.sort();
        let ws = self.active_workspace_dir();
        let trusted = self.is_workspace_trusted(&ws);
        let proj_cfg = if trusted {
            cnx_runtime::codex_config::load_project_codex_config(&ws)
        } else {
            None
        };
        let cascade_summary = if !trusted {
            self.tr(
                "工作区未信任 — 已拦截项目 .codex/config.toml 覆盖",
                "Untrusted workspace — project .codex/config.toml overrides blocked",
            )
            .to_string()
        } else if let Some(cfg) = proj_cfg {
            format!(
                "model={}, effort={}, sandbox={}, approval={}, tier={}",
                cfg.model.as_deref().unwrap_or("-"),
                cfg.reasoning_effort.as_deref().unwrap_or("-"),
                cfg.sandbox_mode.as_deref().unwrap_or("-"),
                cfg.approval_policy.as_deref().unwrap_or("-"),
                cfg.service_tier.as_deref().unwrap_or("-"),
            )
        } else {
            self.tr(
                "当前使用全局/Profile 配置（未检测到项目覆盖）",
                "Using Global/Profile defaults (no project overrides active)",
            )
            .to_string()
        };

        card(c)
            .child(
                div()
                    .v_flex()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(14.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "项目配置级联 (.codex/config.toml)",
                                        "Project Config Cascade (.codex/config.toml)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(if trusted {
                                        rgb(c.accent_green)
                                    } else {
                                        rgb(c.workflow_error)
                                    })
                                    .child(if trusted {
                                        self.tr("已信任工作区", "Trusted")
                                    } else {
                                        self.tr("未信任", "Untrusted")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(rgba(c.foreground_subtle))
                            .child(cascade_summary),
                    )
                    .child(
                        div()
                            .h(px(105.))
                            .w_full()
                            .child(
                                Textarea::new(&self.codex_eco.project_codex_toml_input).h_full(),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(c.muted_foreground))
                                    .truncate()
                                    .child(self.codex_eco.project_codex_toml_notice.clone()),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("proj-codex-load-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("加载", "Load"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.load_project_codex_toml_into_editor(
                                                    window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("proj-codex-tpl-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("模板", "Template"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.scaffold_project_codex_toml_template(
                                                    window, cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("proj-codex-save-btn")
                                            .secondary()
                                            .xsmall()
                                            .child(self.tr("校验并保存", "Validate & Save"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_project_codex_toml_action(cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.))
                    .bg(rgba(c.card_user_bg))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "工作区指令编辑器 (AGENTS.md)",
                                        "Workspace Instructions Editor (AGENTS.md)",
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("agents-mode-base")
                                            .ghost()
                                            .xsmall()
                                            .selected(!self.codex_eco.agents_md_override_mode)
                                            .child("AGENTS.md")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.codex_eco.agents_md_override_mode = false;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("agents-mode-override")
                                            .ghost()
                                            .xsmall()
                                            .selected(self.codex_eco.agents_md_override_mode)
                                            .child("AGENTS.override.md")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.codex_eco.agents_md_override_mode = true;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h(px(110.))
                            .w_full()
                            .child(Textarea::new(&self.codex_eco.agents_md_editor_input).h_full()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(c.muted_foreground))
                                    .truncate()
                                    .child(self.codex_eco.agents_md_notice.clone()),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("agents-md-load-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("加载", "Load"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.load_agents_md_into_editor(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("agents-md-tpl-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("模板", "Template"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.scaffold_agents_md_template(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("agents-md-save-btn")
                                            .secondary()
                                            .xsmall()
                                            .child(self.tr("保存", "Save"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_agents_md_action(cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.))
                    .bg(rgba(c.card_user_bg))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "已信任工作区 (Workspace Trust)",
                                        "Trusted Workspaces",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!(
                                        "{} {}",
                                        keys.len(),
                                        self.tr("个", "trusted")
                                    )),
                            ),
                    )
                    .when(keys.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr(
                                    "暂无已信任的工作区。",
                                    "No trusted workspaces recorded.",
                                )),
                        )
                    })
                    .children(keys.into_iter().take(12).enumerate().map(|(idx, ws_key)| {
                        let revoke_key = ws_key.clone();
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .py(px(2.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(ws_key),
                            )
                            .child(
                                Button::new(format!("revoke-ws-trust-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("撤销", "Revoke"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.revoke_workspace_trust(revoke_key.clone(), cx);
                                    })),
                            )
                    })),
            )
            .child({
                let level =
                    CredentialStore::new(CredentialStore::default_path()).protection_status();
                let level_label = if self.language == Language::Chinese {
                    level.label_zh()
                } else {
                    level.label_en()
                };
                let is_sealed = level
                    == cnx_runtime::keychain::CredentialProtectionLevel::OsKeychainAes256Gcm;
                div()
                    .p_3()
                    .rounded(px(8.))
                    .bg(rgba(c.card_user_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "本机凭据钥匙串加密保护 (OS Keychain + AES-256-GCM)",
                                        "Credential Store Encryption (OS Keychain + AES-256-GCM)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(if is_sealed {
                                        gpui::Hsla::from(rgb(c.accent_green))
                                    } else {
                                        gpui::Hsla::from(rgba(c.foreground_subtle))
                                    })
                                    .child(level_label),
                            ),
                    )
                    .child(
                        Button::new("migrate-keychain-btn")
                            .secondary()
                            .small()
                            .child(self.tr("升级 / 重加密迁移", "Encrypt / Migrate"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.migrate_credentials_to_keychain_action(cx);
                            })),
                    )
            })
            .child({
                let report = self.aux_ui.last_doctor_report.as_ref();
                let cleanup = self.aux_ui.last_cache_cleanup.as_ref();
                let summary_text = if let Some(rep) = report {
                    if self.language == Language::Chinese {
                        format!(
                            "{} OK · {} 警告 · {} 错误 · 缓存 {} 文件 ({:.2} MB)",
                            rep.ok_count,
                            rep.warn_count,
                            rep.error_count,
                            rep.cache_files,
                            rep.cache_bytes as f64 / (1024.0 * 1024.0)
                        )
                    } else {
                        format!(
                            "{} OK · {} warnings · {} errors · Cache {} files ({:.2} MB)",
                            rep.ok_count,
                            rep.warn_count,
                            rep.error_count,
                            rep.cache_files,
                            rep.cache_bytes as f64 / (1024.0 * 1024.0)
                        )
                    }
                } else {
                    self.tr(
                        "检查本机 Sandbox / Git / gh / Keychain 与托管缓存体积（也可在聊天框输入 /doctor）",
                        "Inspect Sandbox, Git, gh, Keychain & managed cache usage (or run /doctor)",
                    )
                    .to_string()
                };
                div()
                    .p_3()
                    .rounded(px(8.))
                    .bg(rgba(c.card_user_bg))
                    .v_flex()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.))
                                            .font_semibold()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "环境健康体检 (/doctor) 与缓存清理",
                                                "Environment Health (/doctor) & Cache Cleanup",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(summary_text),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("run-doctor-btn")
                                            .secondary()
                                            .small()
                                            .child(self.tr("运行体检", "Run Doctor"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.run_doctor_command(false, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("cleanup-caches-btn")
                                            .secondary()
                                            .small()
                                            .child(self.tr(
                                                "清理过期缓存 (>7天)",
                                                "Clean Old Caches (>7d)",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cleanup_managed_caches_action(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when_some(cleanup, |box_el, res| {
                        let msg = if self.language == Language::Chinese {
                            format!(
                                "上次清理：删除 {} 个缓存文件，释放 {:.2} MB",
                                res.removed_files,
                                res.reclaimed_bytes as f64 / (1024.0 * 1024.0)
                            )
                        } else {
                            format!(
                                "Last cleanup: removed {} file(s), reclaimed {:.2} MB",
                                res.removed_files,
                                res.reclaimed_bytes as f64 / (1024.0 * 1024.0)
                            )
                        };
                        box_el.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(c.accent_green))
                                .child(msg),
                        )
                    })
                    .when_some(report, |box_el, rep| {
                        let is_zh = self.language == Language::Chinese;
                        box_el.children(rep.items.iter().map(|item| {
                            let (badge, color) = match item.status {
                                cnx_runtime::doctor::DoctorCheckStatus::Ok => {
                                    ("OK", c.accent_green)
                                }
                                cnx_runtime::doctor::DoctorCheckStatus::Warn => {
                                    ("WARN", c.workflow_active)
                                }
                                cnx_runtime::doctor::DoctorCheckStatus::Error => {
                                    ("ERR", c.workflow_error)
                                }
                            };
                            let is_missing_git = item.id == "git"
                                && item.status != cnx_runtime::doctor::DoctorCheckStatus::Ok;
                            let localized_remediation = if is_missing_git && is_zh {
                                Some(cnx_protocol::git_env::git_remediation_zh())
                            } else {
                                item.remediation.clone()
                            };
                            div()
                                .v_flex()
                                .gap_1()
                                .py(px(3.))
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
                                                .gap_2()
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    div()
                                                        .px(px(5.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .text_size(px(10.5))
                                                        .font_semibold()
                                                        .text_color(rgb(color))
                                                        .child(badge),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(rgb(c.text_primary))
                                                        .child(item.label.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .truncate()
                                                        .text_size(px(11.5))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(item.detail.clone()),
                                                ),
                                        )
                                        .when(is_missing_git, |row| {
                                            let install_cmd =
                                                cnx_protocol::git_env::git_install_command_for_current_os()
                                                    .to_string();
                                            let download_url =
                                                cnx_protocol::git_env::git_download_url_for_current_os()
                                                    .to_string();
                                            row.child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        Button::new("doctor-copy-git-install-cmd")
                                                            .secondary()
                                                            .xsmall()
                                                            .child(self.tr(
                                                                "复制安装命令",
                                                                "Copy Install Cmd",
                                                            ))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.write_to_clipboard(
                                                                        gpui::ClipboardItem::new_string(
                                                                            install_cmd.clone(),
                                                                        ),
                                                                    );
                                                                    this.status_message = this
                                                                        .tr(
                                                                            "已复制 Git 安装命令，请在终端粘贴执行",
                                                                            "Copied Git install command to clipboard",
                                                                        )
                                                                        .into();
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("doctor-open-git-download")
                                                            .secondary()
                                                            .xsmall()
                                                            .child(self.tr("下载 Git", "Download Git"))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if let Err(err) =
                                                                        crate::open_external::open_external_url(
                                                                            &download_url,
                                                                        )
                                                                    {
                                                                        this.status_message = format!(
                                                                            "Failed to open browser: {err}"
                                                                        );
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    ),
                                            )
                                        }),
                                )
                                .when(
                                    item.status != cnx_runtime::doctor::DoctorCheckStatus::Ok,
                                    |col| {
                                        col.when_some(localized_remediation, |col, rem| {
                                            col.child(
                                                div()
                                                    .pl(px(36.))
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(rem),
                                            )
                                        })
                                    },
                                )
                        }))
                    })
            })
            .into_any_element()
    }

    fn team_config_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let ws = self.active_workspace_dir();
        let has_file = {
            let mut cache = self.caches.team_config_exists_cache.borrow_mut();
            let now = std::time::Instant::now();
            if let Some((cached_ws, ts, exists)) = cache.as_ref() {
                if *cached_ws == ws && now.duration_since(*ts) < std::time::Duration::from_secs(5) {
                    *exists
                } else {
                    let prev = *exists;
                    *cache = Some((ws.clone(), now, prev));
                    drop(cache);
                    let ws_bg = ws.clone();
                    cx.spawn(async move |this, cx| {
                        let res = cx
                            .background_executor()
                            .spawn(async move {
                                (
                                    ws_bg.clone(),
                                    cnx_runtime::team_config::team_config_path(&ws_bg).is_file(),
                                )
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            let (ws_done, exists_now) = res;
                            let mut cache = this.caches.team_config_exists_cache.borrow_mut();
                            let changed =
                                cache.as_ref().is_none_or(|(_, _, old)| *old != exists_now);
                            *cache = Some((ws_done, std::time::Instant::now(), exists_now));
                            if changed {
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                    prev
                }
            } else {
                *cache = Some((ws.clone(), now, false));
                drop(cache);
                let ws_bg = ws.clone();
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            (
                                ws_bg.clone(),
                                cnx_runtime::team_config::team_config_path(&ws_bg).is_file(),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        let (ws_done, exists_now) = res;
                        let mut cache = this.caches.team_config_exists_cache.borrow_mut();
                        let changed = cache.as_ref().is_none_or(|(_, _, old)| *old != exists_now);
                        *cache = Some((ws_done, std::time::Instant::now(), exists_now));
                        if changed {
                            cx.notify();
                        }
                    });
                })
                .detach();
                false
            }
        };
        card(c)
            .child(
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
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "团队共享仓库配置 (.codex-native/team.toml)",
                                                "Team Shared Workspace Config (.codex-native/team.toml)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(if has_file {
                                                self.tr(
                                                    "检测到仓库团队配置（推荐模型 / MCP / 白名单 / Worktree 脚本），提交 Git 时自动剥离密钥。",
                                                    "Detected repo team config (model, MCP, allowlist, setup script). Secrets are stripped on export.",
                                                )
                                            } else {
                                                self.tr(
                                                    "将当前项目的模型、沙箱、白名单与脱敏 MCP 导出到 .codex-native/team.toml 与团队共享。",
                                                    "Export sanitized model, sandbox, allowlist & MCP setup to .codex-native/team.toml.",
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("apply-team-cfg-btn")
                                            .secondary()
                                            .small()
                                            .disabled(!has_file)
                                            .child(self.tr("应用团队配置", "Apply"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.apply_team_config_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("export-team-cfg-btn")
                                            .primary()
                                            .small()
                                            .child(self.tr("导出 team.toml", "Export"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.export_team_config_action(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(!self.codex_eco.team_config_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.codex_eco.team_config_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn ide_bridge_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let snap_summary = match &self.codex_eco.ide_context {
            Some(ctx) => format!(
                "{} · {} · {} diagnostics",
                if ctx.editor.trim().is_empty() {
                    "IDE"
                } else {
                    ctx.editor.as_str()
                },
                ctx.active_file.as_deref().unwrap_or("(no active file)"),
                ctx.diagnostics.len()
            ),
            None => self
                .tr(
                    "尚未收到 IDE 上下文（可通过 `ide/context` JSON-RPC 或 ~/.codex-native/ide_context.json 推送）",
                    "Waiting for IDE context via `ide/context` JSON-RPC or ~/.codex-native/ide_context.json",
                )
                .to_string(),
        };
        card(c)
            .child(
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
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "本地 IDE 实时上下文桥接 (VS Code / Cursor / JetBrains)",
                                                "Local IDE Live Context Bridge (VS Code / Cursor / JetBrains)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(snap_summary),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .children(self.codex_eco.ide_ext_statuses.iter().enumerate().map(|(idx, st)| {
                                        let t = st.target;
                                        let installed = st.installed;
                                        Button::new(format!("ide-ext-toggle-{idx}"))
                                            .primary()
                                            .small()
                                            .child(if installed {
                                                format!("✓ {} ({})", t.label(), self.tr("点击卸载", "Uninstall"))
                                            } else {
                                                format!("+ {} {}", self.tr("安装", "Install"), t.label())
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if installed {
                                                    this.uninstall_ide_extension_action(t, cx);
                                                } else {
                                                    this.install_ide_extension_action(t, cx);
                                                }
                                            }))
                                    }))
                                    .child(
                                        Button::new("copy-jetbrains-bridge-btn")
                                            .secondary()
                                            .small()
                                            .child("JetBrains")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.copy_jetbrains_bridge_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("copy-ide-bridge-btn")
                                            .ghost()
                                            .small()
                                            .child(self.tr("复制桥接模板", "Snippet"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.copy_ide_bridge_snippet(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(!self.codex_eco.ide_bridge_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.codex_eco.ide_bridge_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn scan_cross_tool_rules_status(ws: &std::path::Path) -> String {
        let has_cursorrules = ws.join(".cursorrules").is_file();
        let has_windsurfrules = ws.join(".windsurfrules").is_file();
        let cursor_rules_dir = ws.join(".cursor").join("rules");
        let mdc_count = std::fs::read_dir(&cursor_rules_dir)
            .map(|rd| {
                rd.flatten()
                    .take(512)
                    .filter(|e| {
                        e.path()
                            .extension()
                            .and_then(|s| s.to_str())
                            .is_some_and(|ext| ext == "mdc" || ext == "md")
                    })
                    .count()
            })
            .unwrap_or(0);
        format!(
            ".cursorrules: {} · .windsurfrules: {} · .cursor/rules: {}",
            if has_cursorrules { "yes" } else { "no" },
            if has_windsurfrules { "yes" } else { "no" },
            mdc_count
        )
    }

    fn cross_tool_import_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let ws = self.active_workspace_dir();
        let (rules_status, needs_refresh) = {
            let now = std::time::Instant::now();
            let cache = self.caches.cross_tool_rules_cache.borrow();
            match cache.as_ref() {
                Some((cached_ws, ts, status)) if *cached_ws == ws => (
                    status.clone(),
                    now.duration_since(*ts) >= std::time::Duration::from_secs(5),
                ),
                Some((_, _, status)) => (status.clone(), true),
                None => (
                    match self.language {
                        Language::Chinese => "正在检查跨工具规则…".to_string(),
                        Language::English => "Checking cross-tool rules...".to_string(),
                    },
                    true,
                ),
            }
        };
        if needs_refresh {
            *self.caches.cross_tool_rules_cache.borrow_mut() =
                Some((ws.clone(), std::time::Instant::now(), rules_status.clone()));
            let ws_bg = ws.clone();
            cx.spawn(async move |this, cx| {
                let computed = cx
                    .background_executor()
                    .spawn(async move {
                        let status = Self::scan_cross_tool_rules_status(&ws_bg);
                        (ws_bg, status)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let (ws_done, new_status) = computed;
                    let changed = {
                        let cache = this.caches.cross_tool_rules_cache.borrow();
                        cache
                            .as_ref()
                            .is_none_or(|(_, _, prev)| prev != &new_status)
                    };
                    *this.caches.cross_tool_rules_cache.borrow_mut() =
                        Some((ws_done, std::time::Instant::now(), new_status));
                    if changed {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        card(c)
            .child(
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
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "跨工具规则与会话迁移 (Claude Code / Cursor / Windsurf)",
                                                "Cross-Tool Importer (Claude Code / Cursor / Windsurf)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(rules_status),
                                    ),
                            )
                            .child(
                                Button::new("run-cross-tool-import-btn")
                                    .primary()
                                    .small()
                                    .disabled(self.codex_eco.cross_import_busy)
                                    .child(if self.codex_eco.cross_import_busy {
                                        self.tr("导入中...", "Importing...")
                                    } else {
                                        self.tr("一键迁移会话与 MCP", "Import Sessions & MCP")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_claude_code_and_cursor_action(cx);
                                    })),
                            ),
                    )
                    .when(!self.codex_eco.cross_import_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.codex_eco.cross_import_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn workspace_mcp_declarations_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let report = self.cached_workspace_mcp_scan(cx);
        if report.declarations.is_empty() {
            return div().into_any_element();
        }
        let ws = self.active_workspace_dir();
        let untrusted_count = report
            .declarations
            .iter()
            .filter(|decl| {
                let k = Self::workspace_mcp_trust_key(&ws, decl);
                self.preferences
                    .trusted_workspace_mcp_hashes
                    .get(&k)
                    .is_none_or(|h| h != &decl.sha256_digest)
            })
            .count();

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_semibold()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "工作区本地 MCP 声明 (.mcp.json / .codex/mcp.json)",
                                                "Workspace MCP Declarations (.mcp.json / .codex/mcp.json)",
                                            )),
                                    )
                                    .when(untrusted_count > 0, |row| {
                                        row.child(
                                            div()
                                                .px(px(7.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(rgba(c.selected))
                                                .text_size(px(11.))
                                                .font_medium()
                                                .text_color(rgb(c.workspace_admission_unread))
                                                .child(format!(
                                                    "{untrusted_count} {}",
                                                    self.tr("待信任", "untrusted")
                                                )),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.muted_foreground))
                                    .child(self.tr(
                                        "基于命令、参数与环境变量指纹 (SHA-256) 进行工作区准入校验，不保存任何明文密钥。",
                                        "Admissions are pinned by SHA-256 digest over command, args, and hashed env values without storing secrets.",
                                    )),
                            ),
                    )
                    .child(
                        Button::new("ws-mcp-rescan-btn")
                            .ghost()
                            .small()
                            .child(self.tr("重新扫描", "Rescan"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invalidate_workspace_mcp_scan();
                                cx.notify();
                            })),
                    ),
            )
            .children(report.declarations.iter().enumerate().map(|(idx, decl)| {
                let trust_key = Self::workspace_mcp_trust_key(&ws, decl);
                let trusted = self
                    .preferences
                    .trusted_workspace_mcp_hashes
                    .get(&trust_key)
                    .is_some_and(|saved| saved == &decl.sha256_digest);
                let short_sha: String = decl.sha256_digest.chars().take(12).collect();
                let digest_clone = decl.sha256_digest.clone();
                let server_name = decl.server_id.clone();
                let env_meta = if decl.env_keys.is_empty() {
                    format!("sha256:{short_sha}")
                } else {
                    format!("sha256:{short_sha} · env: {}", decl.env_keys.join(", "))
                };
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .when(idx > 0, |row| {
                        row.border_t_1().border_color(rgba(c.settings_border))
                    })
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w(px(200.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.5))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(decl.server_id.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(5.))
                                            .bg(rgba(c.card_user_bg))
                                            .text_size(px(10.5))
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(decl.source_rel_path.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(5.))
                                            .bg(rgba(if trusted {
                                                c.card_user_bg
                                            } else {
                                                c.selected
                                            }))
                                            .text_size(px(10.5))
                                            .font_medium()
                                            .text_color(rgb(if trusted {
                                                c.accent_green
                                            } else {
                                                c.workflow_active
                                            }))
                                            .child(if trusted {
                                                self.tr("已信任", "trusted")
                                            } else {
                                                self.tr("未信任", "untrusted")
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_color(rgba(c.foreground_subtle))
                                    .truncate()
                                    .child(decl.transport_summary.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_color(rgba(c.foreground_subtlest))
                                    .truncate()
                                    .child(env_meta),
                            ),
                    )
                    .child(if trusted {
                        let key_rm = trust_key;
                        Button::new(format!("ws-mcp-revoke-{idx}"))
                            .ghost()
                            .small()
                            .child(self.tr("撤销信任", "Revoke"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.preferences
                                    .trusted_workspace_mcp_hashes
                                    .remove(&key_rm);
                                this.schedule_save(cx);
                                this.notify_composer(cx);
                                let msg = format!(
                                    "{}: {server_name}",
                                    this.tr("已撤销工作区 MCP 信任", "Revoked workspace MCP trust")
                                );
                                this.push_toast(
                                    crate::toast_stack::ToastKind::Info,
                                    msg,
                                    None,
                                    cx,
                                );
                            }))
                            .into_any_element()
                    } else {
                        let key_add = trust_key;
                        Button::new(format!("ws-mcp-trust-{idx}"))
                            .primary()
                            .small()
                            .child(self.tr("信任声明", "Trust"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.preferences
                                    .trusted_workspace_mcp_hashes
                                    .insert(key_add.clone(), digest_clone.clone());
                                this.schedule_save(cx);
                                this.notify_composer(cx);
                                let msg = format!(
                                    "{}: {server_name}",
                                    this.tr("已信任工作区 MCP 声明", "Trusted workspace MCP")
                                );
                                this.push_toast(
                                    crate::toast_stack::ToastKind::Success,
                                    msg,
                                    None,
                                    cx,
                                );
                            }))
                            .into_any_element()
                    })
            }))
            .into_any_element()
    }

    fn local_memory_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let use_enabled = self.preferences.use_local_memories;
        let gen_enabled = self.preferences.generate_local_memories;
        let scope_ws = self.sync_remote.memory_scope_workspace;
        let mut body = card(c).child(
            div()
                .px(px(16.))
                .py(px(12.))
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
                                .text_size(self.ui_text(14.))
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "跨会话本地记忆 (/memory · MEMORY.md)",
                                    "Cross-Session Local Memory (/memory · MEMORY.md)",
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .child(
                                    Button::new("mem-use-toggle")
                                        .ghost()
                                        .xsmall()
                                        .selected(use_enabled)
                                        .child(self.tr("自动注入记忆", "Use Memories"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_use_local_memories(cx);
                                        })),
                                )
                                .child(
                                    Button::new("mem-gen-toggle")
                                        .ghost()
                                        .xsmall()
                                        .selected(gen_enabled)
                                        .child(self.tr("自动提炼新记忆", "Auto Distill"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_generate_local_memories(cx);
                                        })),
                                )
                                .child(
                                    Button::new("mem-distill-now")
                                        .outline()
                                        .xsmall()
                                        .child(self.tr("提炼当前会话", "Distill Session"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.distill_active_session_memories(cx);
                                        })),
                                )
                                .child(
                                    Button::new("mem-consolidate-llm")
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.sync_remote.memory_consolidating)
                                        .child(if self.sync_remote.memory_consolidating {
                                            self.tr("语义归并中...", "Consolidating...")
                                        } else {
                                            self.tr("LLM 语义归并", "LLM Consolidate")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let sid = this.session.id.clone();
                                            this.consolidate_session_memories_llm_action(
                                                &sid, false, cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("mem-export-md")
                                        .outline()
                                        .xsmall()
                                        .child(self.tr("导出 MEMORY.md", "Export MEMORY.md"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.export_workspace_memory_md_action(cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Button::new("mem-scope-toggle")
                                .ghost()
                                .small()
                                .selected(scope_ws)
                                .child(if scope_ws {
                                    self.tr("作用域: 工作区", "Scope: Workspace")
                                } else {
                                    self.tr("作用域: 全局", "Scope: Global")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_memory_scope_workspace(cx);
                                })),
                        )
                        .when_some(self.sync_remote.inputs.as_ref(), |row, sr_inputs| {
                            row.child(
                                div()
                                    .w(px(160.))
                                    .child(self.settings_field(&sr_inputs.memory_title_input, c)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.))
                                    .child(self.settings_field(&sr_inputs.memory_content_input, c)),
                            )
                        })
                        .child(
                            Button::new("mem-add-btn")
                                .primary()
                                .small()
                                .h(px(32.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .child(self.tr("添加记忆", "Add"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_local_memory_from_inputs(window, cx);
                                })),
                        ),
                )
                .when(!self.sync_remote.memory_notice.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.link))
                            .child(self.sync_remote.memory_notice.clone()),
                    )
                }),
        );
        if !self.sync_remote.local_memories.is_empty() {
            let sr_inputs_opt = self.sync_remote.inputs.as_ref();
            let q_raw = sr_inputs_opt
                .map(|i| i.memory_search_input.read(cx).value().to_string())
                .unwrap_or_default();
            let q_trimmed = q_raw.trim();
            let q = (!q_trimmed.is_empty()).then(|| q_trimmed.to_lowercase());
            let mut filtered: Vec<&cnx_runtime::MemoryItem> = self
                .sync_remote
                .local_memories
                .iter()
                .filter(|m| {
                    q.as_deref().is_none_or(|needle| {
                        cnx_protocol::util::contains_ignore_case(&m.title, needle)
                            || cnx_protocol::util::contains_ignore_case(&m.content, needle)
                    })
                })
                .collect();
            let total_matched = filtered.len();
            let cmp_mem = |a: &&cnx_runtime::MemoryItem, b: &&cnx_runtime::MemoryItem| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            };
            filtered.sort_by(cmp_mem);
            let total_pages = filtered.len().max(1).div_ceil(24);
            let cur_page = self.overlay_ui.memory_page_index.min(total_pages - 1);
            let page_start = cur_page * 24;
            let page_end = (page_start + 24).min(filtered.len());
            let filtered: Vec<&cnx_runtime::MemoryItem> = filtered[page_start..page_end].to_vec();
            body =
                body.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .v_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .when_some(sr_inputs_opt, |row, sr_inputs| {
                                        row.child(div().w(px(240.)).child(
                                            self.settings_field(&sr_inputs.memory_search_input, c),
                                        ))
                                    })
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .when(total_pages > 1, |pager| {
                                                pager
                                                    .child(
                                                        Button::new("mem-page-prev-btn")
                                                            .ghost()
                                                            .xsmall()
                                                            .disabled(cur_page == 0)
                                                            .child("◀")
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.overlay_ui
                                                                        .memory_page_index = this
                                                                        .overlay_ui
                                                                        .memory_page_index
                                                                        .saturating_sub(1);
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(format!(
                                                                "{}/{}",
                                                                cur_page + 1,
                                                                total_pages
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("mem-page-next-btn")
                                                            .ghost()
                                                            .xsmall()
                                                            .disabled(cur_page + 1 >= total_pages)
                                                            .child("▶")
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if this
                                                                        .overlay_ui
                                                                        .memory_page_index
                                                                        + 1
                                                                        < total_pages
                                                                    {
                                                                        this.overlay_ui
                                                                            .memory_page_index += 1;
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    )
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(format!(
                                                        "{} / {}",
                                                        total_matched,
                                                        self.sync_remote.local_memories.len()
                                                    )),
                                            ),
                                    ),
                            )
                            .children(filtered.into_iter().map(|item| {
                                let is_editing = self.sync_remote.memory_editing_id.as_deref()
                                    == Some(item.id.as_str());
                                let pin_id = item.id.clone();
                                let scope_id = item.id.clone();
                                let edit_id = item.id.clone();
                                let del_id = item.id.clone();
                                let scope_tag = match item.scope {
                                    cnx_runtime::MemoryScope::Workspace => {
                                        if is_zh {
                                            "工作区"
                                        } else {
                                            "workspace"
                                        }
                                    }
                                    cnx_runtime::MemoryScope::Global => {
                                        if is_zh {
                                            "全局"
                                        } else {
                                            "global"
                                        }
                                    }
                                };
                                if is_editing {
                                    return div()
                                        .p(px(8.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .bg(rgba(c.card_user_bg))
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .when_some(sr_inputs_opt, |row, sr_inputs| {
                                            row.child(div().w(px(150.)).child(self.settings_field(
                                                &sr_inputs.memory_edit_title_input,
                                                c,
                                            )))
                                            .child(
                                                div().flex_1().child(self.settings_field(
                                                    &sr_inputs.memory_edit_content_input,
                                                    c,
                                                )),
                                            )
                                        })
                                        .child(
                                            Button::new("mem-edit-save-btn")
                                                .primary()
                                                .small()
                                                .h(px(32.))
                                                .px(px(12.))
                                                .rounded(px(8.))
                                                .child(self.tr("保存", "Save"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_edit_local_memory(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("mem-edit-cancel-btn")
                                                .ghost()
                                                .small()
                                                .h(px(32.))
                                                .px(px(12.))
                                                .rounded(px(8.))
                                                .child(self.tr("取消", "Cancel"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cancel_edit_local_memory(cx);
                                                })),
                                        )
                                        .into_any_element();
                                }
                                div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .when(item.pinned, |row| {
                                                row.child(crate::brand_icons::vector_micro_icon(
                                                    crate::brand_icons::VectorMicroGlyph::Bookmark,
                                                    11.,
                                                    c.link,
                                                ))
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(format!("[{scope_tag}] {}", item.title)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(item.content.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        Button::new(format!("mem-pin-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .selected(item.pinned)
                                            .child(crate::brand_icons::vector_micro_icon(
                                                crate::brand_icons::VectorMicroGlyph::Bookmark,
                                                11.,
                                                if item.pinned {
                                                    c.link
                                                } else {
                                                    c.muted_foreground
                                                },
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_local_memory_pin(&pin_id, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("mem-scope-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child(scope_tag)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_local_memory_scope(&scope_id, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("mem-edit-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("编辑", "Edit"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.start_edit_local_memory(&edit_id, window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("mem-del-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("删除", "Delete"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_local_memory(&del_id, cx);
                                            })),
                                    ),
                            )
                            .into_any_element()
                            })),
                    );
        }
        body.into_any_element()
    }

    pub(super) fn local_llm_discovery_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = card(c).child(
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
                                .v_flex()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(self.ui_text(14.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(self.tr(
                                            "本地 LLM 服务自动发现 (Ollama / LM Studio / llama.cpp / vLLM)",
                                            "Local LLM Auto-Discovery (Ollama / LM Studio / llama.cpp / vLLM)",
                                        )),
                                )
                                .when(!self.codex_eco.local_llm_notice.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(c.link))
                                            .child(self.codex_eco.local_llm_notice.clone()),
                                    )
                                }),
                        )
                        .child(
                            Button::new("scan-local-llm-btn")
                                .outline()
                                .small()
                                .disabled(self.codex_eco.local_llm_scanning)
                                .child(if self.codex_eco.local_llm_scanning {
                                    self.tr("扫描中...", "Scanning...")
                                } else {
                                    self.tr("扫描本地模型", "Scan Local LLMs")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.scan_local_llm_providers(cx);
                                })),
                        ),
                ),
        );
        if !self.codex_eco.local_llm_providers.is_empty() {
            body = body
                .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                .child(div().px(px(16.)).py(px(10.)).v_flex().gap(px(8.)).children(
                    self.codex_eco.local_llm_providers.iter().map(|provider| {
                        let prov_clone = provider.clone();
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(format!(
                                        "{} · {} ({} models)",
                                        provider.name,
                                        provider.base_url,
                                        provider.models.len()
                                    )),
                            )
                            .child(div().h_flex().flex_wrap().gap(px(4.)).children(
                                provider.models.iter().take(10).map(|model| {
                                    let p = prov_clone.clone();
                                    let m = model.clone();
                                    let active = self.model_identifier == model.id
                                        && self.api_base == provider.base_url;
                                    let caps = [
                                        m.likely_supports_tools.then_some("tools"),
                                        m.likely_supports_vision.then_some("vision"),
                                        m.size_hint.as_deref(),
                                    ]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                    let lbl = if caps.is_empty() {
                                        m.id.clone()
                                    } else {
                                        format!("{} [{caps}]", m.id)
                                    };
                                    Button::new(format!(
                                        "use-local-llm-{}-{}",
                                        provider.name, model.id
                                    ))
                                    .outline()
                                    .xsmall()
                                    .selected(active)
                                    .child(lbl)
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.activate_local_llm_model(&p, &m, window, cx);
                                        },
                                    ))
                                }),
                            ))
                    }),
                ));
        }
        body.into_any_element()
    }

    fn local_git_hooks_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let status = &self.git_tools.git_hook_status;
        let status_line = if !status.is_git_repo {
            self.tr(
                "当前工作区不是 Git 仓库",
                "Current workspace is not a Git repository",
            )
            .to_string()
        } else if status.pre_commit_managed {
            self.tr(
                "pre-commit 已启用并由 Codex Native 托管",
                "pre-commit installed and managed by Codex Native",
            )
            .to_string()
        } else if status.pre_commit_installed {
            self.tr(
                "检测到外部 pre-commit 钩子（安装前会保留备份提示）",
                "Existing external pre-commit hook detected",
            )
            .to_string()
        } else {
            self.tr(
                "尚未安装 pre-commit 钩子",
                "No pre-commit hook installed yet",
            )
            .to_string()
        };
        card(c)
            .child(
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
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "本地 Git pre-commit 守护向导",
                                                "Local Git pre-commit Hook Wizard",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(status_line),
                                    ),
                            )
                            .child(
                                Button::new("git-hook-refresh")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("刷新状态", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_git_hook_status(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div().flex_1().min_w(px(200.)).child(
                                    self.settings_field(&self.git_tools.git_hook_cmd_input, c),
                                ),
                            )
                            .child(
                                Button::new("git-hook-secrets-toggle")
                                    .ghost()
                                    .small()
                                    .selected(self.git_tools.git_hook_secrets)
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .child(self.tr("密钥泄露拦截", "Secret Scan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_git_hook_secrets(cx);
                                    })),
                            )
                            .child(
                                Button::new("git-hook-install")
                                    .primary()
                                    .small()
                                    .disabled(!status.is_git_repo)
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded(px(8.))
                                    .child(self.tr("安装 pre-commit", "Install"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.install_managed_pre_commit_hook(cx);
                                    })),
                            )
                            .child(
                                Button::new("git-hook-uninstall")
                                    .outline()
                                    .small()
                                    .disabled(!status.pre_commit_managed)
                                    .child(self.tr("卸载", "Uninstall"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.uninstall_managed_pre_commit_hook(cx);
                                    })),
                            ),
                    )
                    .when(!self.git_tools.git_hook_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.git_tools.git_hook_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }
}
