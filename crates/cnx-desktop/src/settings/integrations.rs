use super::*;

impl PiDesktopApp {
    pub(super) fn codex_plugins_and_ecosystem_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let auto_sync = self.preferences.codex_auto_sync_enabled;
        let rules_enabled = self.preferences.codex_rules_enabled;
        let memories_enabled = self.preferences.codex_memories_enabled;
        let imported_rules_count = self
            .policy_hooks
            .approval_rules
            .iter()
            .filter(|r| r.source == cnx_runtime::ApprovalRuleSource::CodexImported)
            .count();
        let external_rules_count = self.policy_hooks.codex_approval_rules.len();
        let rules_count = imported_rules_count + external_rules_count;
        let shell_env_count = self.codex_eco.codex_shell_env_policy.set.len();
        let shell_env_policy_summary = {
            let mut extras = Vec::new();
            if let Some(ref inherit) = self.codex_eco.codex_shell_env_policy.inherit {
                extras.push(format!("inherit={inherit}"));
            }
            if !self.codex_eco.codex_shell_env_policy.exclude.is_empty() {
                extras.push(format!(
                    "exclude={}",
                    self.codex_eco.codex_shell_env_policy.exclude.len()
                ));
            }
            if !self
                .codex_eco
                .codex_shell_env_policy
                .include_only
                .is_empty()
            {
                extras.push(format!(
                    "include_only={}",
                    self.codex_eco.codex_shell_env_policy.include_only.len()
                ));
            }
            if extras.is_empty() {
                format!("{shell_env_count}")
            } else {
                format!("{shell_env_count}, {}", extras.join(", "))
            }
        };
        let shell_env_tag = if self.codex_eco.codex_shell_env_from_managed {
            if is_zh {
                "本地"
            } else {
                "local"
            }
        } else {
            if is_zh {
                "外部"
            } else {
                "ext"
            }
        };
        let catalog_count = self.codex_eco.codex_model_catalog.len();
        let catalog_tag = if self.codex_eco.codex_model_catalog_from_managed {
            if is_zh {
                "本地"
            } else {
                "local"
            }
        } else {
            if is_zh {
                "外部"
            } else {
                "ext"
            }
        };
        let memory_rollout_count = self
            .codex_eco
            .codex_memory_overview
            .as_ref()
            .map(|m| m.rollout_summary_count)
            .unwrap_or(0);
        let memory_tag = match self
            .codex_eco
            .codex_memory_overview
            .as_ref()
            .map(|m| m.source)
        {
            Some(cnx_runtime::CodexMemorySource::ManagedLocal) => {
                if is_zh {
                    "已本地托管"
                } else {
                    "managed"
                }
            }
            Some(cnx_runtime::CodexMemorySource::ExternalCodexLive) => {
                if is_zh {
                    "外部引用"
                } else {
                    "external"
                }
            }
            None => {
                if is_zh {
                    "无"
                } else {
                    "none"
                }
            }
        };
        let has_external_codex_dir = self.codex_eco.has_external_codex_dir;
        let has_external_plugins = self.codex_eco.codex_plugins.as_ref().is_some_and(|s| {
            s.plugins
                .iter()
                .any(|p| p.source == cnx_runtime::CodexPluginSource::ExternalCodexHome)
        });
        let can_migrate_external = has_external_codex_dir || has_external_plugins;
        let busy = self.codex_eco.codex_plugin_busy;
        let snap_opt = self.codex_eco.codex_plugins.as_ref();
        let plugin_untranslated_count = snap_opt
            .map(|s| {
                self.skill_i18n_cache
                    .collect_plugin_targets(&s.plugins)
                    .len()
            })
            .unwrap_or(0);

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
                                .text_size(self.ui_text(14.))
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "Codex 插件与生态兼容 (Plugins / Marketplaces / Rules)",
                                    "Codex Plugins & Ecosystem Compatibility",
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .when(
                                    plugin_untranslated_count > 0 || self.skill_prompt.skill_translate_busy,
                                    |row| {
                                        let lbl = if self.skill_prompt.skill_translate_busy {
                                            self.t().skills_translating_btn.to_string()
                                        } else if is_zh {
                                            format!("翻译插件说明 ({plugin_untranslated_count})")
                                        } else {
                                            format!(
                                                "Translate Descriptions ({plugin_untranslated_count})"
                                            )
                                        };
                                        row.child(
                                            Button::new("codex-plug-translate-btn")
                                                .secondary()
                                                .small()
                                                .disabled(self.skill_prompt.skill_translate_busy)
                                                .child(lbl)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.translate_codex_plugins(cx);
                                                })),
                                        )
                                    },
                                )
                                .child(
                                    Button::new("codex-eco-autosync-toggle")
                                        .ghost()
                                        .small()
                                        .selected(auto_sync)
                                        .child(if auto_sync {
                                            self.tr("自动同步: 开", "Auto-Sync: On")
                                        } else {
                                            self.tr("自动同步: 关", "Auto-Sync: Off")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_codex_auto_sync(cx);
                                        })),
                                )
                                .child(
                                    Button::new("codex-eco-rules-toggle")
                                        .ghost()
                                        .small()
                                        .selected(rules_enabled)
                                        .child(if is_zh {
                                            format!("Rules ({rules_count} 条)")
                                        } else {
                                            format!("Rules ({rules_count})")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_codex_rules(cx);
                                        })),
                                )
                                .child(
                                    Button::new("codex-eco-memories-toggle")
                                        .ghost()
                                        .small()
                                        .selected(memories_enabled)
                                        .child(if is_zh {
                                            format!("记忆检索 ({memory_rollout_count})")
                                        } else {
                                            format!("Memories ({memory_rollout_count})")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_codex_memories(cx);
                                        })),
                                )
                                .child(
                                    Button::new("codex-eco-import-automations")
                                        .ghost()
                                        .small()
                                        .child(self.tr("导入 Codex 自动化", "Import Automations"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.import_codex_automations(cx);
                                        })),
                                )
                                .when(can_migrate_external, |row| {
                                    row.child(
                                        Button::new("codex-eco-migrate-local")
                                            .primary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr(
                                                "一键迁移到本地托管",
                                                "Migrate All to Local",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.migrate_all_codex_ecosystem_to_local(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("codex-eco-refresh")
                                        .secondary()
                                        .small()
                                        .disabled(busy)
                                        .child(self.tr("刷新", "Refresh"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_codex_ecosystem(cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(if is_zh {
                            format!(
                                "Shell Env ({shell_env_policy_summary} · {shell_env_tag}) · Model Catalog ({catalog_count} · {catalog_tag}) · Rules (本地托管 {imported_rules_count} / 外部 {external_rules_count}) · 记忆 ({memory_rollout_count} 篇 · {memory_tag})；无 ~/.codex 时所有新安装项均保存在本地托管目录。"
                            )
                        } else {
                            format!(
                                "Shell Env ({shell_env_policy_summary}, {shell_env_tag}) · Model Catalog ({catalog_count}, {catalog_tag}) · Rules (managed {imported_rules_count} / external {external_rules_count}) · Memories ({memory_rollout_count}, {memory_tag}). New installs always stay in local managed storage."
                            )
                        }),
                )
                .when(!self.codex_eco.codex_plugin_notice.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(c.link))
                            .child(self.codex_eco.codex_plugin_notice.clone()),
                    )
                })
                .child({
                    let dec_label = match self.policy_hooks.rule_add_decision {
                        cnx_runtime::codex_rules::CodexRuleDecision::Allow => "Allow",
                        cnx_runtime::codex_rules::CodexRuleDecision::Prompt => "Prompt",
                        cnx_runtime::codex_rules::CodexRuleDecision::Forbidden => "Forbidden",
                    };
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgba(c.settings_border))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_semibold()
                                .text_color(rgb(c.text_primary))
                                .child(self.tr(
                                    "Starlark .rules 命令仿真测试器与快捷规则管理",
                                    "Starlark .rules Simulator & Quick Rule Editor",
                                )),
                        )
                        .when_some(self.policy_hooks.inputs.as_ref(), |col, ph_inputs| {
                            col.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().flex_1().child(self.settings_field(&ph_inputs.rule_sim_input, c)))
                                    .child(
                                        Button::new("rule-sim-run-btn")
                                            .secondary()
                                            .small()
                                            .child(self.tr("测试命中", "Simulate"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.simulate_codex_rule_action(cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().flex_1().child(self.settings_field(&ph_inputs.rule_add_pattern_input, c)))
                                    .child(
                                        Button::new("rule-add-decision-btn")
                                            .ghost()
                                            .small()
                                            .child(dec_label)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cycle_rule_add_decision(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("rule-add-save-btn")
                                            .primary()
                                            .small()
                                            .child(self.tr("添加规则", "Add Rule"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_managed_codex_rule_action(window, cx);
                                            })),
                                    ),
                            )
                        })
                        .when(!self.policy_hooks.rule_sim_result.is_empty(), |box_col| {
                            box_col.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(c.link))
                                    .child(self.policy_hooks.rule_sim_result.clone()),
                            )
                        })
                }),
        );

        if let Some(snap) = snap_opt {
            if !snap.plugins.is_empty() {
                body = body
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(div().px(px(16.)).py(px(10.)).v_flex().gap(px(6.)).children(
                        snap.plugins.iter().map(|plugin| {
                            let pid = plugin.id.clone();
                            let pid_for_migrate = pid.clone();
                            let display = plugin
                                .manifest
                                .interface
                                .as_ref()
                                .and_then(|i| i.display_name.clone())
                                .unwrap_or_else(|| plugin.name.clone());
                            let raw_desc = plugin
                                .manifest
                                .interface
                                .as_ref()
                                .and_then(|i| i.short_description.as_deref())
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or(&plugin.manifest.description)
                                .trim()
                                .to_string();
                            let cache_key = format!("plugin:{}", plugin.id);
                            let (loc_name, loc_desc) = if raw_desc.is_empty() {
                                (display.clone(), String::new())
                            } else {
                                let (n, d) = self
                                    .skill_i18n_cache
                                    .lookup_or_fallback(&cache_key, &display, &raw_desc, is_zh);
                                (n.to_string(), d.to_string())
                            };
                            let summary = format!(
                                "{} · v{} · {} Skills · {} MCP · {} Hooks",
                                plugin.id,
                                plugin.version,
                                plugin.skills.len(),
                                plugin.mcp_servers.len(),
                                plugin.hooks.len()
                            );
                            let is_enabled = snap.is_plugin_effectively_enabled(
                                plugin,
                                &self.preferences.codex_plugin_overrides,
                            );

                            let action_el = match &plugin.compatibility {
                            cnx_runtime::CodexPluginCompatibility::HostPrivateReplaced {
                                native_alternative,
                                ..
                            } => div()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(rgba(c.shortcut_bg))
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(if is_zh {
                                    format!("原生替代: {native_alternative}")
                                } else {
                                    format!("Native: {native_alternative}")
                                })
                                .into_any_element(),
                            cnx_runtime::CodexPluginCompatibility::PartialConnectorFallback {
                                ..
                            } => div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(10.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr("MCP/Skills 可用", "MCP/Skills Ready")),
                                )
                                .child(
                                    Button::new(format!("codex-plug-toggle-{}", pid))
                                        .secondary()
                                        .small()
                                        .child(if is_enabled {
                                            self.tr("已启用", "Enabled")
                                        } else {
                                            self.tr("已停用", "Disabled")
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_codex_plugin(&pid, cx);
                                        })),
                                )
                                .into_any_element(),
                            cnx_runtime::CodexPluginCompatibility::Native => {
                                Button::new(format!("codex-plug-toggle-{}", pid))
                                    .secondary()
                                    .small()
                                    .child(if is_enabled {
                                        self.tr("已启用", "Enabled")
                                    } else {
                                        self.tr("已停用", "Disabled")
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_codex_plugin(&pid, cx);
                                    }))
                                    .into_any_element()
                            }
                        };

                            let is_managed_local =
                                plugin.source == cnx_runtime::CodexPluginSource::ManagedLocal;
                            let is_private_host = matches!(
                                plugin.compatibility,
                                cnx_runtime::CodexPluginCompatibility::HostPrivateReplaced { .. }
                            );
                            let source_badge = div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(rgba(if is_managed_local {
                                    c.card_bg
                                } else {
                                    c.shortcut_bg
                                }))
                                .text_size(px(10.))
                                .text_color(if is_managed_local {
                                    rgb(c.accent_green)
                                } else {
                                    rgba(c.foreground_subtle)
                                })
                                .child(if is_managed_local {
                                    self.tr("已本地托管", "Managed Local")
                                } else {
                                    self.tr("来自 ~/.codex（外部引用）", "External (~/.codex)")
                                });

                            let user_cfg_fields = plugin.manifest.user_config.clone();
                            let pid_for_cfg = plugin.id.clone();
                            let cfg_expanded = !user_cfg_fields.is_empty()
                                && self.overlay_ui.expanded_plugin_config_id.as_deref()
                                    == Some(pid_for_cfg.as_str());
                            let saved_plugin_vals = self
                                .preferences
                                .plugin_user_configs
                                .get(&pid_for_cfg)
                                .cloned()
                                .unwrap_or_default();

                            div()
                                .p(px(8.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .v_flex()
                                .gap(px(8.))
                                .child(
                                div()
                                    .w_full()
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
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .text_size(self.ui_text(13.))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .child(loc_name),
                                                )
                                                .child(source_badge),
                                        )
                                        .when(!loc_desc.is_empty(), |col| {
                                            col.child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .truncate()
                                                    .child(loc_desc),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtlest))
                                                .truncate()
                                                .child(summary),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .when(!is_managed_local && !is_private_host, |row| {
                                            row.child(
                                                Button::new(format!(
                                                    "codex-plug-migrate-{}",
                                                    pid_for_migrate
                                                ))
                                                .ghost()
                                                .small()
                                                .disabled(busy)
                                                .child(self.tr("托管到本地", "Copy Local"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.migrate_single_codex_plugin_to_local(
                                                        &pid_for_migrate,
                                                        cx,
                                                    );
                                                })),
                                            )
                                        })
                                        .when(!user_cfg_fields.is_empty(), |row| {
                                            let pid_cfg_btn = pid_for_cfg.clone();
                                            row.child(
                                                Button::new(format!(
                                                    "codex-plug-usercfg-toggle-{}",
                                                    pid_cfg_btn
                                                ))
                                                .ghost()
                                                .small()
                                                .selected(cfg_expanded)
                                                .child(if is_zh {
                                                    format!("配置 ({})", user_cfg_fields.len())
                                                } else {
                                                    format!("Config ({})", user_cfg_fields.len())
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.overlay_ui.expanded_plugin_config_id.as_deref()
                                                        == Some(pid_cfg_btn.as_str())
                                                    {
                                                        this.overlay_ui.expanded_plugin_config_id = None;
                                                    } else {
                                                        this.overlay_ui.expanded_plugin_config_id =
                                                            Some(pid_cfg_btn.clone());
                                                    }
                                                    cx.notify();
                                                })),
                                            )
                                        })
                                        .child(action_el),
                                )

                                )
                                .when(cfg_expanded, |card_col| {
                                    let pid_drawer = pid_for_cfg.clone();
                                    card_col.child(
                                        div()
                                            .w_full()
                                            .p(px(8.))
                                            .rounded(px(6.))
                                            .bg(rgba(c.card_user_bg))
                                            .v_flex()
                                            .gap(px(6.))
                                            .children(user_cfg_fields.into_iter().map(|field| {
                                                let fkey = field.key.clone();
                                                let current_val = saved_plugin_vals
                                                    .get(&fkey)
                                                    .cloned()
                                                    .or_else(|| field.default_value.clone())
                                                    .unwrap_or_default();
                                                let has_custom = saved_plugin_vals.contains_key(&fkey);
                                                let display_val = if field.sensitive {
                                                    if current_val.is_empty() {
                                                        self.tr("未设置 (敏感凭据)", "Not set (sensitive)").to_string()
                                                    } else {
                                                        "••••••••••••".to_string()
                                                    }
                                                } else if current_val.is_empty() {
                                                    self.tr("(空)", "(empty)").to_string()
                                                } else {
                                                    current_val.clone()
                                                };
                                                let is_bool = field.field_type
                                                    == cnx_runtime::PluginUserConfigFieldType::Boolean;
                                                let bool_on = current_val.eq_ignore_ascii_case("true")
                                                    || current_val == "1";
                                                let pid_set = pid_drawer.clone();
                                                let pid_rst = pid_drawer.clone();
                                                let fkey_set = fkey.clone();
                                                let fkey_rst = fkey.clone();

                                                div()
                                                    .w_full()
                                                    .h_flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .min_w(px(160.))
                                                            .flex_1()
                                                            .v_flex()
                                                            .gap(px(2.))
                                                            .child(
                                                                div()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(6.))
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(12.))
                                                                            .font_medium()
                                                                            .text_color(rgb(c.text_primary))
                                                                            .child(field.title.clone()),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                                                            .text_size(px(10.5))
                                                                            .text_color(rgba(c.foreground_subtlest))
                                                                            .child(format!("${{user_config.{}}}", field.key)),
                                                                    )
                                                                    .when(field.required, |r| {
                                                                        r.child(
                                                                            div()
                                                                                .px(px(4.))
                                                                                .rounded(px(4.))
                                                                                .bg(rgba(c.destructive_surface))
                                                                                .text_size(px(10.))
                                                                                .text_color(rgb(c.workflow_error))
                                                                                .child(self.tr("必填", "Required")),
                                                                        )
                                                                    }),
                                                            )
                                                            .when(!field.description.is_empty(), |dcol| {
                                                                dcol.child(
                                                                    div()
                                                                        .text_size(px(11.))
                                                                        .text_color(rgba(c.foreground_subtle))
                                                                        .child(field.description.clone()),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .max_w(px(180.))
                                                                    .truncate()
                                                                    .px(px(6.))
                                                                    .py(px(2.))
                                                                    .rounded(px(4.))
                                                                    .bg(rgb(c.card_bg))
                                                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                                                    .text_size(px(11.))
                                                                    .text_color(rgb(c.text_primary))
                                                                    .child(display_val),
                                                            )
                                                            .child(if is_bool {
                                                                Button::new(format!(
                                                                    "plug-ucfg-bool-{}-{}",
                                                                    pid_set, fkey_set
                                                                ))
                                                                .secondary()
                                                                .xsmall()
                                                                .child(if bool_on { "true" } else { "false" })
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    let next = if bool_on { "false" } else { "true" };
                                                                    this.preferences
                                                                        .plugin_user_configs
                                                                        .entry(pid_set.clone())
                                                                        .or_default()
                                                                        .insert(fkey_set.clone(), next.to_string());
                                                                    this.schedule_save(cx);
                                                                    this.push_toast(
                                                                        crate::toast_stack::ToastKind::Success,
                                                                        this.tr("已更新插件配置", "Plugin config updated"),
                                                                        None,
                                                                        cx,
                                                                    );
                                                                }))
                                                                .into_any_element()
                                                            } else {
                                                                Button::new(format!(
                                                                    "plug-ucfg-paste-{}-{}",
                                                                    pid_set, fkey_set
                                                                ))
                                                                .secondary()
                                                                .xsmall()
                                                                .child(self.tr("从剪贴板填入", "Paste Value"))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    let clip = cx
                                                                        .read_from_clipboard()
                                                                        .and_then(|i| i.text())
                                                                        .unwrap_or_default();
                                                                    let trimmed = clip.trim().to_string();
                                                                    if trimmed.is_empty() {
                                                                        this.push_toast(
                                                                            crate::toast_stack::ToastKind::Warning,
                                                                            this.tr("剪贴板为空", "Clipboard is empty"),
                                                                            None,
                                                                            cx,
                                                                        );
                                                                        return;
                                                                    }
                                                                    this.preferences
                                                                        .plugin_user_configs
                                                                        .entry(pid_set.clone())
                                                                        .or_default()
                                                                        .insert(fkey_set.clone(), trimmed);
                                                                    this.schedule_save(cx);
                                                                    this.push_toast(
                                                                        crate::toast_stack::ToastKind::Success,
                                                                        this.tr("已保存插件配置项", "Saved plugin config value"),
                                                                        None,
                                                                        cx,
                                                                    );
                                                                }))
                                                                .into_any_element()
                                                            })
                                                            .when(has_custom, |r| {
                                                                r.child(
                                                                    Button::new(format!(
                                                                        "plug-ucfg-reset-{}-{}",
                                                                        pid_rst, fkey_rst
                                                                    ))
                                                                    .ghost()
                                                                    .xsmall()
                                                                    .child(self.tr("重置", "Reset"))
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        if let Some(m) = this
                                                                            .preferences
                                                                            .plugin_user_configs
                                                                            .get_mut(&pid_rst)
                                                                        {
                                                                            m.remove(&fkey_rst);
                                                                        }
                                                                        this.schedule_save(cx);
                                                                        cx.notify();
                                                                    })),
                                                                )
                                                            }),
                                                    )
                                            })),
                                    )
                                })                        }),
                    ));
            }

            if !snap.marketplaces.is_empty() {
                body = body
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "已配置的 Codex 插件源 (Marketplaces)",
                                        "Configured Codex Marketplaces",
                                    )),
                            )
                            .children(snap.marketplaces.iter().map(|mp| {
                                let mp_name = mp.name.clone();
                                let is_git =
                                    mp.source_type == cnx_runtime::CodexMarketplaceSourceType::Git;
                                let mp_origin_tag = if mp.source_origin
                                    == cnx_runtime::CodexPluginSource::ManagedLocal
                                {
                                    self.tr("本地托管", "Local")
                                } else {
                                    self.tr("外部 ~/.codex", "External ~/.codex")
                                };
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(format!(
                                                "{} ({mp_origin_tag}) — {}",
                                                mp.name, mp.source
                                            )),
                                    )
                                    .when(is_git, |row| {
                                        row.child(
                                            Button::new(format!("codex-mp-sync-{}", mp_name))
                                                .ghost()
                                                .small()
                                                .disabled(busy)
                                                .child(self.tr("同步更新", "Sync"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.sync_codex_marketplace(&mp_name, cx);
                                                })),
                                        )
                                    })
                            })),
                    );
            }
        }

        body.child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div().flex_1().child(
                            self.settings_field(&self.codex_eco.codex_marketplace_url_input, c),
                        ),
                    )
                    .child(
                        Button::new("codex-mp-install-url")
                            .primary()
                            .small()
                            .disabled(busy)
                            .child(self.tr("安装 Git 插件源", "Install Git Marketplace"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.install_codex_marketplace_from_input(window, cx);
                            })),
                    )
                    .child(
                        Button::new("codex-mp-install-local")
                            .secondary()
                            .small()
                            .disabled(busy)
                            .child(self.tr("导入本地目录", "Import Local Folder"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.install_codex_local_plugins_from_picker(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn doc_cache_and_pins_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let busy = self.sync_remote.doc_cache_busy;
        let scope_ws = self.sync_remote.doc_scope_workspace;
        let docs = &self.sync_remote.cached_docs;
        let pins = &self.project_overrides.pinned_files;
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
                                        "参考资料库与 Repo Wiki (@docs / @doc:<slug> / /wiki)",
                                        "Reference Docs & Repo Wiki (@docs / @doc:<slug> / /wiki)",
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("doc-cache-scope-toggle")
                                            .ghost()
                                            .small()
                                            .selected(scope_ws)
                                            .child(if scope_ws {
                                                self.tr("作用域: 当前项目", "Scope: Workspace")
                                            } else {
                                                self.tr("作用域: 全局共享", "Scope: Global")
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_doc_cache_scope(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("kb-import-files-btn")
                                            .secondary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr(
                                                "+ 导入文档 (PDF/Office/MD)",
                                                "+ Import Files (PDF/Office/MD)",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_local_files_to_kb_action(false, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("kb-import-folder-btn")
                                            .secondary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr("+ 关联资料目录", "+ Index Folder"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_local_files_to_kb_action(true, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("kb-refresh-wiki-btn")
                                            .secondary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr(
                                                "生成/同步 Repo Wiki",
                                                "Sync Repo Wiki",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_workspace_wiki_action(false, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "零本地模型包 · WAL SQLite FTS5 标题树与代码块原子切片：自动探测 llms.txt 抓取多页技术文档，导入本地 PDF/Word/Excel/PPT/OpenAPI，自动索引 .codex/wiki/*.md 与 .codex/docs.toml，供 @docs、@doc:<slug> 及智能体 kb_search 工具按需检索。",
                                "Zero bundled model weights · WAL SQLite FTS5 heading-tree & code-fence chunking: auto-probes llms.txt, indexes local PDF/Office/MD/OpenAPI, and syncs .codex/wiki/*.md & .codex/docs.toml for @docs, @doc:<slug>, and agent kb_search tools.",
                            )),
                    )
                    .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .items_center()
                                .child(div().flex_1().child(self.settings_field(&sr_inputs.doc_url_input, c)))
                                .child(div().w(px(140.)).child(self.settings_field(&sr_inputs.doc_slug_input, c)))
                                .child(
                                    Button::new("fetch-doc-cache-btn")
                                        .primary()
                                        .small()
                                        .disabled(busy)
                                        .child(self.tr("抓取并建索引", "Fetch & Index"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.fetch_and_cache_doc_from_input(window, cx);
                                        })),
                                ),
                        )
                    })
                    .children(docs.iter().map(|doc| {
                        let del_slug = doc.slug.clone();
                        let scope_badge = if doc.is_workspace_scoped() {
                            if is_zh { "项目" } else { "workspace" }
                        } else if is_zh {
                            "全局"
                        } else {
                            "global"
                        };
                        div()
                            .px(px(8.))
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
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(format!(
                                                "@doc:{} · [{} · {}] {} ({} docs · {} chunks · {} chars)",
                                                doc.slug,
                                                doc.kind_badge(),
                                                scope_badge,
                                                doc.title,
                                                doc.doc_count,
                                                doc.chunk_count,
                                                doc.char_count
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(doc.url.clone()),
                                    ),
                            )
                            .child(
                                Button::new(format!("del-doc-{}-{}", doc.scope, doc.slug))
                                    .ghost()
                                    .small()
                                    .child(self.tr("删除", "Delete"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_cached_doc_entry(&del_slug, cx);
                                    })),
                            )
                    }))
                    .when(!pins.is_empty(), |col| {
                        col.child(
                            div()
                                .pt(px(6.))
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgb(c.text_primary))
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("已固定的工作区上下文文件", "Pinned Workspace Files"),
                                            pins.len()
                                        )),
                                )
                                .children(pins.iter().map(|rel| {
                                    let unpin = rel.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(rel.clone()),
                                        )
                                        .child(
                                            Button::new(format!("unpin-cfg-{unpin}"))
                                                .ghost()
                                                .small()
                                                .child(self.tr("取消固定", "Unpin"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_pin_workspace_file(
                                                        unpin.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                })),
                        )
                    })
                    .when(!self.sync_remote.doc_cache_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.sync_remote.doc_cache_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn chrome_cdp_bridge_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let launch_hint = cnx_runtime::chrome_debug_launch_command(9222);
        let status = self
            .sync_remote
            .browser_bridge_status
            .clone()
            .unwrap_or_else(cnx_runtime::browser_bridge_status);
        let native = self
            .sync_remote
            .browser_native_debug
            .clone()
            .unwrap_or_else(|| cnx_runtime::BrowserNativeDebugInfo {
                browser_name: "Chrome".into(),
                major_version: None,
                zero_plugin_supported: false,
                notice: "Detecting installed Chrome/Edge version…".into(),
            });
        let busy = self.sync_remote.browser_bridge_busy;
        let bridge_state_line = if status.extension_connected {
            if let Some(tab_id) = status.authorized_tab_id.as_ref() {
                format!(
                    "Bridge server: ON (127.0.0.1:{}) | extension connected | authorized tab #{}: {} — {}",
                    status.port,
                    tab_id,
                    if status.authorized_tab_title.trim().is_empty() {
                        "(untitled)"
                    } else {
                        status.authorized_tab_title.trim()
                    },
                    status.authorized_tab_url
                )
            } else {
                format!(
                    "Bridge server: ON (127.0.0.1:{}) | extension connected | no tab authorized yet — click the extension icon on the target tab until it shows ON",
                    status.port
                )
            }
        } else if status.server_running {
            format!(
                "Bridge server: ON (127.0.0.1:{}) | extension not connected yet — load/reload the unpacked extension or launch the dedicated browser",
                status.port
            )
        } else {
            "Bridge server: idle — release/start it with the offline wizard below".to_string()
        };
        let endpoint_line = format!(
            "Extension dir: {} | endpoint: {} | ws: {}",
            status.extension_dir,
            status.endpoint,
            if status.ws_url.is_empty() {
                "(not started)"
            } else {
                status.ws_url.as_str()
            }
        );
        let native_note = if native.zero_plugin_supported {
            format!(
                "{} (major {}) — {}",
                native.browser_name,
                native.major_version.unwrap_or(0),
                native.notice
            )
        } else {
            native.notice.clone()
        };
        let auth_line = status
            .authorized_tab_id
            .as_ref()
            .map(|id| {
                format!(
                    "Authorized tab #{}: {} — {}",
                    id, status.authorized_tab_title, status.authorized_tab_url
                )
            })
            .unwrap_or_default();

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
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
                                        "浏览器会话桥接（内置离线 MV3 插件 · 三通道接入）",
                                        "Browser Session Bridge (Built-in Offline MV3 Extension · 3 Channels)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "纯离线、零 Node.js 依赖：支持 Chrome 144+ 原生直连、专用持久化浏览器自动挂载，以及一键释放插件接管已登录的日常 Chrome 标签页。",
                                        "Fully offline, zero Node.js: Chrome 144+ native remote debugging, dedicated persistent browser auto-mount, and one-click unpacked extension for your logged-in daily Chrome tab.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap(px(6.))
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "通道 1 · Chrome 144+ 零插件原生直连",
                                        "Channel 1 · Chrome 144+ Zero-Plugin Native Remote Debugging",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(native_note),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        Button::new("chrome-native-debug-btn")
                                            .secondary()
                                            .small()
                                            .child(self.tr(
                                                "打开 chrome://inspect 原生开关",
                                                "Open chrome://inspect toggle",
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_chrome_native_remote_debug(cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr(
                                                "开启后无需任何扩展；连接时 Chrome 原生弹窗点一次「允许」。",
                                                "No extension needed; click Allow once in Chrome's native prompt when connecting.",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap(px(6.))
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "通道 2 · 专用持久化浏览器（100% 全自动 · 零点击）",
                                        "Channel 2 · Dedicated Persistent Browser (Fully Automatic · Zero Clicks)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "自动释放内置插件到 ~/.codex-native/browser-bridge/ 并通过 --load-extension 注入；独立 Profile 登录一次永久保留 Cookies，同时开放浏览器桥接。",
                                        "Auto-releases the built-in extension to ~/.codex-native/browser-bridge/ and injects --load-extension; persistent profile keeps login cookies and also exposes bridge://local.",
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        Button::new("chrome-cdp-launch-btn")
                                            .primary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr(
                                                "一键启动工作浏览器（自动挂载插件）",
                                                "Launch Dedicated Browser (Auto-Mount Extension)",
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.launch_chrome_cdp_browser(window, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(format!("CLI: {launch_hint}")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap(px(6.))
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "通道 3 · 一键释放 + 半自动离线安装向导（接管已登录日常 Chrome）",
                                        "Channel 3 · One-Click Release + Offline Install Wizard (Daily Chrome)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "把随机鉴权端口与 Token 写入插件配置，自动打开 chrome://extensions/、在 Finder/资源管理器中高亮文件夹，并把路径复制到剪贴板。",
                                        "Writes the random localhost port/token into the extension config, opens chrome://extensions/, reveals the folder in Finder/Explorer, and copies the path to the clipboard.",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(bridge_state_line),
                            )
                            .when(!auth_line.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(auth_line),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(endpoint_line),
                            )
                            .when(!status.last_error.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(format!("Bridge error: {}", status.last_error)),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        Button::new("chrome-bridge-wizard-btn")
                                            .secondary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr(
                                                "一键释放并打开离线安装向导",
                                                "Release + Open Offline Install Wizard",
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.run_browser_bridge_wizard(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("chrome-bridge-auto-guide-btn")
                                            .ghost()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr(
                                                "自动代点安装（需辅助功能权限）",
                                                "Auto-Guided Install (Accessibility)",
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.auto_guide_browser_bridge_install(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("chrome-bridge-use-endpoint-btn")
                                            .ghost()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr(
                                                "使用扩展桥接 bridge://local",
                                                "Use Extension Bridge bridge://local",
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.use_browser_bridge_endpoint(window, cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "安全模型：必须先在目标标签页点击插件图标显示 ON 才授权单标签 CDP；点击 OFF 立即断开。",
                                        "Security model: click the extension icon on the target tab until it shows ON to authorize single-tab CDP; click OFF to detach instantly.",
                                    )),
                            ),
                    )
                    .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .items_center()
                                .child(div().flex_1().child(self.settings_field(&sr_inputs.browser_cdp_url_input, c)))
                                .child(
                                    Button::new("chrome-cdp-save-btn")
                                        .secondary()
                                        .small()
                                        .child(self.tr("保存", "Save"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_browser_cdp_url(cx);
                                        })),
                                )
                                .child(
                                    Button::new("chrome-cdp-probe-btn")
                                        .ghost()
                                        .small()
                                        .child(self.tr("探测标签页", "Probe Tabs"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.test_chrome_cdp_bridge(cx);
                                        })),
                                ),
                        )
                    })
                    .when(!self.sync_remote.browser_cdp_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.sync_remote.browser_cdp_notice.clone()),
                        )
                    })
                    .when_some(self.sync_remote.browser_cdp_probe.as_ref(), |col, probe| {
                        col.children(probe.tabs.iter().take(6).map(|tab| {
                            div()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(rgba(c.card_user_bg))
                                .text_size(px(11.))
                                .truncate()
                                .child(format!("{} — {}", tab.title, tab.url))
                        }))
                    }),
            )
            .into_any_element()
    }

    pub(super) fn direct_remote_bridge_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let eff_remote = self.effective_direct_remote();
        let is_project_scoped = self.project_overrides.direct_remote_override.is_some();
        let enabled = eff_remote.enabled;
        let is_ssh = eff_remote.mode == cnx_runtime::DirectRemoteMode::Ssh;
        let multiplex = eff_remote.ssh_multiplex;
        let mode_label = eff_remote.mode.label();
        let eff_target = eff_remote.target.clone();
        let busy = self.sync_remote.direct_remote_busy;
        let discovered_hosts = &self.sync_remote.ssh_discovered_hosts;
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
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "SSH / DevContainer 轻量化直连（免装服务端 · 全工具闭环）",
                                        "Direct SSH / Docker DevContainer Bridge (Daemonless Full Toolset)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "零 daemon 复用系统 `ssh` ControlMaster 或 `docker exec`，完整映射远程 bash / read / write / edit_file / apply_patch 并自动隔离宿主机本地工具。",
                                        "Daemonless `ssh` ControlMaster or `docker exec` with full remote bash/read/write/edit_file/apply_patch and host tool isolation.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(10.))
                            .when(is_ssh, |row| {
                                row.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(self.ui_text(12.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child("ControlMaster"),
                                        )
                                        .child(SettingsSwitch::new(
                                            "direct-remote-multiplex-btn",
                                            multiplex,
                                            self.preferences.reduced_motion,
                                            self.tr("SSH 连接多路复用", "SSH ControlMaster multiplexing")
                                                .into(),
                                            cx.listener(|this, checked: &bool, _, cx| {
                                                this.toggle_ssh_multiplex(*checked, cx);
                                            }),
                                        )),
                                )
                            })
                            .child(
                                Button::new("direct-remote-project-scope-btn")
                                    .ghost()
                                    .small()
                                    .selected(is_project_scoped)
                                    .child(if is_project_scoped {
                                        self.tr("项目独立绑定", "Project-Scoped")
                                    } else {
                                        self.tr("全局共享", "Global")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_project_direct_remote_scope(cx);
                                    })),
                            )
                            .child(
                                Button::new("direct-remote-handoff-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("本地 ⇄ SSH 移交", "Local ⇄ SSH"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.handoff_thread_local_ssh_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("direct-remote-mode-btn")
                                    .ghost()
                                    .small()
                                    .child(mode_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_direct_remote_mode(cx);
                                    })),
                            )
                            .child(SettingsSwitch::new(
                                "direct-remote-enable-btn",
                                enabled,
                                self.preferences.reduced_motion,
                                self.tr("启用远程直连", "Enable direct remote").into(),
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_direct_remote_enabled(cx);
                                }),
                            )),
                    ),
            )
            .when_some(self.ws_ops.detected_devcontainer.as_ref(), |card, spec| {
                let title = spec.name.clone().unwrap_or_else(|| "DevContainer".into());
                let source = spec
                    .image
                    .clone()
                    .or_else(|| spec.dockerfile.clone())
                    .unwrap_or_else(|| "default image".into());
                let dc_busy = self.ws_ops.devcontainer_busy;
                card.child(div().h(px(1.)).bg(rgba(c.settings_border))).child(
                    div()
                        .px(px(16.))
                        .py(px(10.))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(format!(
                                    "{}: {title} ({source} -> {})",
                                    self.tr("检测到 DevContainer", "Detected DevContainer"),
                                    spec.workspace_folder
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    Button::new("settings-dc-start")
                                        .primary()
                                        .xsmall()
                                        .disabled(dc_busy)
                                        .child(self.tr("启动并挂载", "Start & Attach"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_devcontainer_action(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("settings-dc-stop")
                                        .ghost()
                                        .xsmall()
                                        .disabled(dc_busy)
                                        .child(self.tr("停止", "Stop"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_devcontainer_action(cx);
                                        })),
                                ),
                        ),
                )
            })
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .when(is_ssh, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr("~/.ssh/config 主机:", "~/.ssh/config hosts:")),
                                )
                                .children(discovered_hosts.iter().take(10).map(|entry| {
                                    let entry_clone = entry.clone();
                                    let selected = eff_target == entry.target_spec()
                                        || eff_target == entry.alias;
                                    Button::new(format!("ssh-cfg-host-{}", entry.alias))
                                        .ghost()
                                        .xsmall()
                                        .selected(selected)
                                        .child(entry.alias.clone())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_discovered_ssh_host(
                                                entry_clone.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
                                }))
                                .child(
                                    Button::new("ssh-cfg-refresh-hosts")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("重新扫描", "Rescan"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_discovered_ssh_hosts(cx);
                                        })),
                                ),
                        )
                    })
                    .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .child(div().flex_1().child(labeled_input(
                                    self.tr("主机或容器名", "Host / Container"),
                                    &sr_inputs.direct_remote_target_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(div().flex_1().child(labeled_input(
                                    self.tr("远程工作目录", "Remote Directory"),
                                    &sr_inputs.direct_remote_dir_input,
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
                                .child(div().w(px(90.)).child(labeled_input(
                                    self.tr("端口", "Port"),
                                    &sr_inputs.direct_remote_port_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(div().flex_1().child(labeled_input(
                                    self.tr("SSH 密钥路径", "SSH Key Path"),
                                    &sr_inputs.direct_remote_key_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(
                                    Button::new("direct-remote-save-btn")
                                        .secondary()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("保存", "Save"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_direct_remote_settings(cx);
                                        })),
                                )
                                .child(
                                    Button::new("direct-remote-test-btn")
                                        .primary()
                                        .small()
                                        .h(px(32.))
                                        .disabled(busy)
                                        .child(self.tr("测试连通性", "Test Connection"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.test_direct_remote_action(cx);
                                        })),
                                ),
                        )
                    })
                    .when(!self.sync_remote.direct_remote_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.sync_remote.direct_remote_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn optional_plugins_and_remote_sandbox_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let catalog = cnx_runtime::builtin_plugin_catalog();
        let plugin_installed = self
            .preferences
            .installed_plugins
            .iter()
            .find(|p| p.id == cnx_runtime::REMOTE_SANDBOX_PLUGIN_ID)
            .cloned();
        let plugin_enabled = plugin_installed.as_ref().is_some_and(|p| p.enabled);
        let allow_net = self.preferences.remote_sandbox.allow_network;
        let busy = self.sync_remote.remote_busy;

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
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
                                        "可选插件扩展（安装包核心纯净 · 按需导入安装）",
                                        "Optional Extension Plugins (Domain-Pure Core · On-Demand Install)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "主安装包保持通用纯净（仅内置离线 MV3 浏览器桥接扩展）；行业 SOP 与本地安全护栏包（如 mimosa-security-guard、component-datasheet-sop）随 Release 独立伴生包 `*-optional-plugins.zip` 分发，解压后可在「MCP 与插件 → 导入本地目录」一键托管至 `~/.codex-native/plugins/`，所有插件 Hook 强制执行 SHA-256 指纹审批。",
                                        "Core installers stay domain-pure (bundling only the offline MV3 Browser Bridge); optional packs (`mimosa-security-guard`, `component-datasheet-sop`) ship in `*-optional-plugins.zip` for on-demand import into `~/.codex-native/plugins/` with mandatory SHA-256 hook hash pinning.",
                                    )),
                            ),
                    )
                    .children(catalog.into_iter().map(|item| {
                        let pid_install = item.id.clone();
                        let pid_toggle = item.id.clone();
                        let pid_remove = item.id.clone();
                        let installed = self
                            .preferences
                            .installed_plugins
                            .iter()
                            .find(|p| p.id == item.id)
                            .cloned();
                        let title = if is_zh { item.name_zh } else { item.name };
                        let desc = if is_zh {
                            item.description_zh
                        } else {
                            item.description
                        };
                        div()
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.settings_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(format!("{title} (v{})", item.version)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(desc),
                                    ),
                            )
                            .child(match installed {
                                None => Button::new(format!("install-plugin-{}", item.id))
                                    .primary()
                                    .small()
                                    .disabled(busy)
                                    .child(self.tr("下载并安装", "Install"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.install_optional_plugin(&pid_install, cx);
                                    }))
                                    .into_any_element(),
                                Some(st) => div()
                                    .h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new(format!("toggle-plugin-{}", item.id))
                                            .secondary()
                                            .small()
                                            .child(if st.enabled {
                                                self.tr("已启用", "Enabled")
                                            } else {
                                                self.tr("已停用", "Disabled")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_optional_plugin(&pid_toggle, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("uninstall-plugin-{}", item.id))
                                            .ghost()
                                            .small()
                                            .child(self.tr("卸载", "Uninstall"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.uninstall_optional_plugin(&pid_remove, cx);
                                            })),
                                    )
                                    .into_any_element(),
                            })
                    })),
            )
            .when(plugin_enabled, |col| {
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .v_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "自托管远程容器服务端配置 (cnx-sandboxd)",
                                        "Self-Hosted Remote Sandbox Server (cnx-sandboxd)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "服务端运行示例：docker compose -f crates/cnx-sandboxd/docker-compose.yml up -d 或 cargo run -p cnx-sandboxd",
                                        "Start server with: docker compose -f crates/cnx-sandboxd/docker-compose.yml up -d or cargo run -p cnx-sandboxd",
                                    )),
                            )
                            .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                                col.child(
                                    div()
                                        .h_flex()
                                        .gap(px(8.))
                                        .child(div().flex_1().child(labeled_input(
                                            self.tr("服务端地址", "Daemon Endpoint"),
                                            &sr_inputs.remote_endpoint_input,
                                            self.ui_text(14.),
                                            self.ui_text(12.),
                                            c,
                                            self.preferences.reduced_motion,
                                        )))
                                        .child(div().flex_1().child(labeled_input(
                                            self.tr("访问令牌", "Bearer Token"),
                                            &sr_inputs.remote_token_input,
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
                                        .child(div().flex_1().child(labeled_input(
                                            self.tr("容器镜像", "Container Image"),
                                            &sr_inputs.remote_image_input,
                                            self.ui_text(14.),
                                            self.ui_text(12.),
                                            c,
                                            self.preferences.reduced_motion,
                                        )))
                                        .child(div().flex_1().child(labeled_input(
                                            self.tr("代码仓库地址", "Git Repository URL"),
                                            &sr_inputs.remote_repo_input,
                                            self.ui_text(14.),
                                            self.ui_text(12.),
                                            c,
                                            self.preferences.reduced_motion,
                                        ))),
                                )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(self.tr("容器联网", "Container Net")),
                                            )
                                            .child(SettingsSwitch::new(
                                                "remote-net-toggle",
                                                allow_net,
                                                self.preferences.reduced_motion,
                                                self.tr("容器联网", "Container Network").into(),
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_remote_sandbox_network(cx);
                                                }),
                                            )),
                                    )
                                    .child(
                                        Button::new("remote-save-btn")
                                            .secondary()
                                            .small()
                                            .child(self.tr("保存配置", "Save"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_remote_sandbox_settings(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("remote-test-btn")
                                            .secondary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr("测试连接 / 刷新", "Test & Refresh"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.test_remote_sandbox_connection(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("remote-launch-btn")
                                            .primary()
                                            .small()
                                            .disabled(busy)
                                            .child(self.tr("新建远程沙箱会话", "New Remote Thread"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.new_remote_sandbox_conversation(
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(!self.sync_remote.remote_sandboxes.is_empty(), |box_col| {
                                box_col.child(
                                    div()
                                        .v_flex()
                                        .gap(px(4.))
                                        .children(self.sync_remote.remote_sandboxes.iter().map(|sb| {
                                            let destroy_id = sb.id.clone();
                                            div()
                                                .px(px(8.))
                                                .py(px(6.))
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(rgba(c.settings_border))
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(format!(
                                                            "{} · {} ({}) [{}]",
                                                            sb.id, sb.image, sb.runtime, sb.status
                                                        )),
                                                )
                                                .child(
                                                    Button::new(format!("destroy-sb-{}", sb.id))
                                                        .ghost()
                                                        .small()
                                                        .child(self.tr("销毁", "Destroy"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.destroy_remote_sandbox_entry(
                                                                destroy_id.clone(),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                        })),
                                )
                            }),
                    )
            })
            .when(!self.sync_remote.remote_notice.is_empty(), |col| {
                col.child(
                    div()
                        .px(px(16.))
                        .pb(px(10.))
                        .text_size(px(11.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.sync_remote.remote_notice.clone()),
                )
            })
            .into_any_element()
    }

    pub(super) fn custom_prompts_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let prompts = &self.skill_prompt.custom_prompts;
        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .h_flex()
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
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "自定义斜杠命令模板 (.codex/prompts/*.md)",
                                        "Custom Slash Prompt Templates (.codex/prompts/*.md)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "在输入框中输入 `/命令名 参数` 自动展开执行（支持 $ARGUMENTS）。",
                                        "Invoke `/name args` directly in composer ($ARGUMENTS supported).",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Button::new("export-cua-prompts-btn")
                                    .ghost()
                                    .small()
                                    .child(self.tr("导出 Cua 模板", "Export Cua Templates"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_builtin_cua_prompts_to_workspace(cx);
                                    })),
                            )
                            .child(
                                Button::new("toggle-custom-prompt-form-btn")
                                    .secondary()
                                    .small()
                                    .child(if self.settings_ui.custom_prompt_form_open {
                                        self.tr("收起", "Close")
                                    } else {
                                        self.tr("+ 新建模板", "+ New Template")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_ui.custom_prompt_form_open =
                                            !this.settings_ui.custom_prompt_form_open;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(self.settings_ui.custom_prompt_form_open, |col| {
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .when_some(self.skill_prompt.inputs.as_ref(), |col, sp_inputs| {
                        col.child(
                            div()
                                .px(px(16.))
                                .py(px(12.))
                                .v_flex()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(8.))
                                        .child(div().w(px(160.)).child(labeled_input(
                                            self.tr("命令名", "Command Name"),
                                            &sp_inputs.prompt_name_input,
                                            self.ui_text(14.),
                                            self.ui_text(12.),
                                            c,
                                            self.preferences.reduced_motion,
                                        )))
                                        .child(div().flex_1().child(labeled_input(
                                            self.tr("简短描述", "Description"),
                                            &sp_inputs.prompt_desc_input,
                                            self.ui_text(14.),
                                            self.ui_text(12.),
                                            c,
                                            self.preferences.reduced_motion,
                                        ))),
                                )
                                .child(Textarea::new(&sp_inputs.prompt_body_input))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            Button::new("save-custom-prompt-btn")
                                                .primary()
                                                .small()
                                                .child(self.tr("保存命令模板", "Save Prompt"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.save_custom_prompt_from_form(window, cx);
                                                })),
                                        )
                                        .when(!self.skill_prompt.prompt_notice.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(self.skill_prompt.prompt_notice.clone()),
                                            )
                                        }),
                                ),
                        )
                    })
            })
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(if prompts.is_empty() {
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .text_size(self.ui_text(12.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "暂无自定义斜杠命令模板，点击右上角「+ 新建模板」添加。",
                        "No custom slash templates yet. Click + New Template above to add one.",
                    ))
            } else {
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .v_flex()
                    .gap(px(6.))
                    .children(prompts.iter().map(|tmpl| {
                        let p_del = tmpl.path.clone();
                        let is_builtin = tmpl.is_builtin();
                        div()
                            .px(px(8.))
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
                                    .v_flex()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(format!(
                                                "/{} · {}",
                                                tmpl.name,
                                                tmpl.localized_description(is_zh)
                                            )),
                                    ),
                            )
                            .child(if is_builtin {
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("内置", "Built-in"))
                                    .into_any_element()
                            } else {
                                Button::new(format!("del-prompt-{}", tmpl.name))
                                    .ghost()
                                    .small()
                                    .child(self.tr("删除", "Delete"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_custom_prompt_entry(p_del.clone(), cx);
                                    }))
                                    .into_any_element()
                            })
                    }))
            })
            .into_any_element()
    }

    pub(super) fn voice_and_tts_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let tts = self.preferences.tts_on_completion;
        let downloading = self.aux_ui.voice_download_busy;
        let presets = cnx_runtime::voice_models::builtin_whisper_presets();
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
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "本地语音识别 (Whisper) 与任务完成语音播报",
                                        "Local Whisper Voice & OS Completion TTS",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "支持配置 whisper-cli / 模型路径、下载 GGML 模型以及开启系统完成播报。",
                                        "Configure whisper-cli/model paths, download GGML models, and toggle OS TTS summary.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("完成播报", "TTS")),
                            )
                            .child(SettingsSwitch::new(
                                "tts-completion-toggle",
                                tts,
                                self.preferences.reduced_motion,
                                self.tr("任务完成语音播报", "TTS on completion").into(),
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_tts_on_completion(cx);
                                }),
                            )),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("轻量提示音", "Chime Sound")),
                            )
                            .child(SettingsSwitch::new(
                                "chime-sound-toggle",
                                self.preferences.sound_chime_enabled,
                                self.preferences.reduced_motion,
                                self.tr("完成/审批轻量提示音", "Notification chimes").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.preferences.sound_chime_enabled = *checked;
                                    this.schedule_save(cx);
                                    cx.notify();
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
                                    .child(self.tr("会话自动语义命名", "Auto-Title Sessions")),
                            )
                            .child(SettingsSwitch::new(
                                "auto-title-sessions-toggle",
                                self.preferences.auto_title_sessions,
                                self.preferences.reduced_motion,
                                self.tr("首轮后自动提炼语义标题", "Generate concise title after first turn").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.preferences.auto_title_sessions = *checked;
                                    this.schedule_save(cx);
                                    cx.notify();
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
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("Quick Ask 全局热键", "Quick Ask Hotkey"),
                                        crate::ui_primitives::shortcut_label(
                                            "⌘⇧Space",
                                            "Ctrl+Shift+Space"
                                        )
                                    )),
                            )
                            .child(SettingsSwitch::new(
                                "quick-ask-hotkey-toggle",
                                self.preferences.quick_ask_hotkey_enabled,
                                self.preferences.reduced_motion,
                                self.tr("Quick Ask 快捷键", "Quick Ask hotkey").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.preferences.quick_ask_hotkey_enabled = *checked;
                                    this.schedule_save(cx);
                                    cx.notify();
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
                                    .child(self.tr("语音按住说话 (⌥⇧V)", "Voice Push-to-Talk")),
                            )
                            .child(SettingsSwitch::new(
                                "voice-ptt-hotkey-toggle",
                                self.preferences.voice_ptt_hotkey_enabled,
                                self.preferences.reduced_motion,
                                self.tr("语音 PTT 热键", "Voice PTT hotkey").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.preferences.voice_ptt_hotkey_enabled = *checked;
                                    this.schedule_save(cx);
                                    cx.notify();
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
                                    .child(self.tr("系统菜单栏托盘图标", "Native Menu Bar Tray")),
                            )
                            .child(SettingsSwitch::new(
                                "native-tray-toggle",
                                self.preferences.native_tray_enabled,
                                self.preferences.reduced_motion,
                                self.tr("系统菜单栏常驻托盘", "Native Menu Bar Tray").into(),
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.toggle_native_tray_action(*checked, cx);
                                }),
                            )),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .v_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(labeled_input(
                                "whisper-cli Path",
                                &self.aux_ui.voice_cli_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().w(px(120.)).child(labeled_input(
                                self.tr("语言", "Language"),
                                &self.aux_ui.voice_lang_input,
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
                                self.tr("GGML 模型路径", "GGML Model Path"),
                                &self.aux_ui.voice_model_input,
                                self.ui_text(14.),
                                self.ui_text(12.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(
                                Button::new("voice-save-btn")
                                    .primary()
                                    .small()
                                    .h(px(32.))
                                    .child(self.tr("保存语音设置", "Save Voice"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_voice_settings(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(presets.into_iter().map(|preset| {
                                Button::new(format!("dl-whisper-{}", preset.id))
                                    .ghost()
                                    .small()
                                    .disabled(downloading)
                                    .child(format!("↓ {} ({})", preset.id, preset.size_hint))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.download_whisper_model_preset(preset.id, window, cx);
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(6.))
                                    .bg(rgba(if self.native_ui.whisper_status.found {
                                        c.card_user_bg
                                    } else {
                                        c.destructive_surface
                                    }))
                                    .text_size(px(11.))
                                    .text_color(rgb(if self.native_ui.whisper_status.found {
                                        c.accent_green
                                    } else {
                                        c.workflow_error
                                    }))
                                    .child(if let Some(p) = &self.native_ui.whisper_status.resolved_path {
                                        format!("whisper-cli Ready: {}", p.display())
                                    } else {
                                        format!(
                                            "whisper-cli Missing — {}",
                                            self.native_ui.whisper_status.install_hint
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("whisper-redetect-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("重新检测", "Re-detect"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_whisper_status_action(cx);
                                            })),
                                    )
                                    .when(
                                        !self.native_ui.whisper_status.found && cfg!(windows),
                                        |row| {
                                            row.child(
                                                Button::new("whisper-prebuilt-install-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .disabled(downloading)
                                                    .child(self.tr(
                                                        "一键下载安装 whisper-cli",
                                                        "Install whisper-cli",
                                                    ))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.install_whisper_cli_prebuilt_action(cx);
                                                    })),
                                            )
                                        },
                                    )
                                    .when(
                                        !self.native_ui.whisper_status.found
                                            && self.native_ui.whisper_status.brew_available,
                                        |row| {
                                            row.child(
                                                Button::new("whisper-brew-install-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .child("Homebrew Install")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.install_whisper_cli_brew_action(cx);
                                                    })),
                                            )
                                        },
                                    ),
                            ),
                    )
                    .child({
                        let voice_cfg = self.effective_voice_config();
                        let active_model = crate::voice_input::resolve_active_model_path(&voice_cfg);
                        let label = match active_model {
                            Some(path) => {
                                let tier = crate::voice_input::describe_whisper_model(&path);
                                if self.language == Language::Chinese {
                                    format!("当前模型档位：{tier}（{}）", path.display())
                                } else {
                                    format!("Current model tier: {tier} ({})", path.display())
                                }
                            }
                            None if self.language == Language::Chinese => {
                                "当前模型档位：未检测到已安装的 GGML 模型".to_string()
                            }
                            None => "Current model tier: no installed GGML model detected".to_string(),
                        };
                        div()
                            .text_size(px(11.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(label)
                    })
                    .when(!self.aux_ui.voice_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.aux_ui.voice_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }
}
