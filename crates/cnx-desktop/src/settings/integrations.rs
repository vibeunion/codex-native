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
                                    .child(div().flex_1().child(Input::new(&ph_inputs.rule_sim_input).h(px(28.))))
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
                                    .child(div().flex_1().child(Input::new(&ph_inputs.rule_add_pattern_input).h(px(28.))))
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

                            div()
                                .p(px(8.))
                                .rounded(px(8.))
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
                                        .child(action_el),
                                )
                        }),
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
                        div()
                            .flex_1()
                            .child(Input::new(&self.codex_eco.codex_marketplace_url_input)),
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
        let busy = self.sync_remote.doc_cache_busy;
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
                            .text_size(self.ui_text(14.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "本地文档缓存 (@docs / @doc:<slug>) 与固定上下文文件",
                                "Local Web Docs Cache (@docs) & Pinned Context Files",
                            )),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "抓取并清洗官方技术文档缓存在本地，发送消息时通过 @docs 或 @doc:<slug> 直接注入上下文；固定文件会在每次对话时自动附带。",
                                "Fetch and cache technical docs locally for @docs / @doc:<slug> mentions; pinned workspace files are always included in prompts.",
                            )),
                    )
                    .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .items_center()
                                .child(div().flex_1().child(Input::new(&sr_inputs.doc_url_input)))
                                .child(div().w(px(140.)).child(Input::new(&sr_inputs.doc_slug_input)))
                                .child(
                                    Button::new("fetch-doc-cache-btn")
                                        .primary()
                                        .small()
                                        .disabled(busy)
                                        .child(self.tr("抓取并缓存", "Fetch & Cache"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.fetch_and_cache_doc_from_input(window, cx);
                                        })),
                                ),
                        )
                    })
                    .children(docs.iter().map(|doc| {
                        let del_slug = doc.slug.clone();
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
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(format!(
                                                "@doc:{} · {} ({} chars)",
                                                doc.slug, doc.title, doc.char_count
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
                                Button::new(format!("del-doc-{}", doc.slug))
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
                                                "Chrome 已登录会话桥接 (本地 CDP & 伴侣扩展)",
                                                "Chrome Logged-In Session Bridge (Local CDP & Extension)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr(
                                                "复用你已登录状态与 Cookies 的 Chrome Profile；可点击启动专用调试实例，或在 chrome://extensions 加载 plugins/chrome-session-bridge。",
                                                "Reuse an authenticated Chrome profile via localhost CDP, or load plugins/chrome-session-bridge in chrome://extensions.",
                                            )),
                                    ),
                            )
                            .child(
                                Button::new("chrome-cdp-launch-btn")
                                    .primary()
                                    .small()
                                    .child(self.tr("启动调试 Chrome (:9222)", "Launch Chrome (:9222)"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.launch_chrome_cdp_browser(window, cx);
                                    })),
                            ),
                    )
                    .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(6.))
                                .items_center()
                                .child(div().flex_1().child(Input::new(&sr_inputs.browser_cdp_url_input)))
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
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgba(c.foreground_subtlest))
                            .truncate()
                            .child(format!("CLI: {launch_hint}")),
                    )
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

    pub(super) fn mobile_remote_control_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cfg = &self.preferences.remote_control;
        let enabled = cfg.enabled;
        let allow_lan = cfg.allow_lan_or_tailscale;
        let keep_awake = self.preferences.keep_awake_enabled;
        let urls = cfg.reachable_urls();
        let base_url = urls.preferred_qr_base_url().to_string();
        let qr_bundle = self.native_ui.remote_gateway.active_pairing_qr(&base_url);
        let paired_devices = self.native_ui.remote_gateway.paired_devices();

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
                                        "手机端远程会话控制 (Mobile PWA 扫码审批控制台)",
                                        "Mobile Remote Control (QR-Paired PWA Console)",
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "一对一一次性配对码签发独立设备 Capability Token；支持手机端实时查看进度、四级风险审批、问答确认、新建/纠偏/停止任务与窄屏 Git Diff 审查。",
                                        "1-to-1 single-use QR pairing with per-device capability tokens; approve tool calls, answer questions, steer/stop turns & review Git diffs from your phone.",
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
                                            .child(self.tr("局域网访问", "LAN / Mesh")),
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
                col.child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .h_flex()
                            .flex_wrap()
                            .items_start()
                            .gap(px(16.))
                            .when_some(qr_bundle.clone(), |row, (_, _, matrix)| {
                                let dim = matrix.size;
                                let grid = div()
                                    .p(px(10.))
                                    .rounded(px(8.))
                                    .bg(rgb(0xffffff))
                                    .border_1()
                                    .border_color(rgba(c.settings_border))
                                    .v_flex()
                                    .gap_0()
                                    .children((0..dim).map(|r| {
                                        div().h_flex().gap_0().children((0..dim).map(|col_idx| {
                                            let dark = matrix.get(r, col_idx);
                                            div().size(px(4.)).bg(rgb(if dark {
                                                0x0f172a
                                            } else {
                                                0xffffff
                                            }))
                                        }))
                                    }));
                                row.child(grid)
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
                                                    .text_color(rgb(c.accent_green))
                                                    .child(match &qr_bundle {
                                                        Some((_, ch, _)) => {
                                                            format!("PIN: {}", ch.pin_code)
                                                        }
                                                        None => self
                                                            .tr(
                                                                "配对码已消费或过期",
                                                                "Code used or expired",
                                                            )
                                                            .into(),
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
                                            .child({
                                                let open_url = base_url.clone();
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
                                                        .child(pair_url),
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
                                                                        "已复制一次性配对链接",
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
                                                        "Enable Keep Mac Awake when away from desk (active runs also inhibit idle sleep).",
                                                    )),
                                            )
                                            .child(SettingsSwitch::new(
                                                "remote-ctrl-keep-awake-inline",
                                                keep_awake,
                                                self.preferences.reduced_motion,
                                                self.tr("常驻防休眠", "Keep Mac awake").into(),
                                                cx.listener(|this, checked: &bool, _, cx| {
                                                    this.toggle_keep_awake_enabled(*checked, cx);
                                                }),
                                            )),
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
                    .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .child(div().w(px(100.)).child(labeled_input(
                                    self.tr("监听端口", "Bind Port"),
                                    &sr_inputs.remote_ctrl_port_input,
                                    self.ui_text(14.),
                                    self.ui_text(12.),
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(div().flex_1().child(labeled_input(
                                    self.tr(
                                        "手机扫码访问主机地址 (局域网 IP 或组网域名，留空用 localhost)",
                                        "Advertised LAN / Mesh Host for QR URL (optional)",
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
                                    let ip_tag = dev
                                        .last_ip
                                        .as_deref()
                                        .unwrap_or("unknown");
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
                                                    "{} · {} (IP: {ip_tag})",
                                                    dev.device_name, dev.device_id
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("revoke-dev-{}", dev.device_id))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("吊销令牌", "Revoke"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.revoke_paired_remote_device(
                                                        &revoke_id, cx,
                                                    );
                                                })),
                                        )
                                })),
                        )
                    })
                    .child({
                        let is_zh = self.language == Language::Chinese;
                        let listen_addr = self.native_ui.remote_gateway.listening_addr();
                        let whisper_ready = crate::voice_input::is_offline_transcription_ready(
                            &self.effective_voice_config(),
                        );
                        let sleep_active = self.native_ui.keep_awake.is_active();
                        let has_lan_host = !cfg.advertise_host.trim().is_empty();

                        let (gw_ok, gw_text) = match (enabled, listen_addr) {
                            (true, Some(addr)) => (
                                true,
                                if is_zh {
                                    format!("网关监听: {addr}")
                                } else {
                                    format!("Gateway: {addr}")
                                },
                            ),
                            (true, None) => (
                                false,
                                self.tr("网关监听: 绑定中或端口占用", "Gateway: Pending / Port busy")
                                    .into(),
                            ),
                            (false, _) => (
                                false,
                                self.tr("网关监听: 未启用", "Gateway: Disabled").into(),
                            ),
                        };
                        let (qr_ok, qr_text) = if allow_lan && has_lan_host {
                            (
                                true,
                                if is_zh {
                                    format!("扫码可达: {base_url}")
                                } else {
                                    format!("QR Host: {base_url}")
                                },
                            )
                        } else if allow_lan {
                            (
                                false,
                                self.tr(
                                    "扫码可达: 未填局域网 IP / 组网域名 (当前指向 localhost)",
                                    "QR Host: Empty LAN/Mesh host (currently localhost)",
                                )
                                .into(),
                            )
                        } else {
                            (
                                false,
                                self.tr("扫码可达: 仅本机 127.0.0.1", "QR Host: Loopback only")
                                    .into(),
                            )
                        };
                        let wh_text: String = if whisper_ready {
                            self.tr(
                                "离线 Whisper: 就绪 (支持非 HTTPS 局域网原生录音转写)",
                                "Offline Whisper: Ready (plain-HTTP LAN voice supported)",
                            )
                            .into()
                        } else {
                            self.tr(
                                "离线 Whisper: 未就绪 (在下方语音设置安装模型以开启局域网转写)",
                                "Offline Whisper: Missing CLI/model (configure in Voice section)",
                            )
                            .into()
                        };
                        let sl_text: String = if sleep_active {
                            self.tr("防休眠: 守护中", "Sleep Guard: Active").into()
                        } else {
                            self.tr("防休眠: 任务期自动保活", "Sleep Guard: Auto on run")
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
                                                "连通性与多模态/语音自检 (Self-Check)",
                                                "Connectivity & Multimodal / Voice Self-Check",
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
                                    .child(make_pill(qr_ok, enabled && allow_lan, qr_text))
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
                    }),
            )
            .into_any_element()
    }

    pub(super) fn direct_remote_bridge_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = self.preferences.direct_remote.enabled;
        let is_ssh = self.preferences.direct_remote.mode == cnx_runtime::DirectRemoteMode::Ssh;
        let multiplex = self.preferences.direct_remote.ssh_multiplex;
        let mode_label = self.preferences.direct_remote.mode.label();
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
                                    let selected =
                                        self.preferences.direct_remote.target == entry.target_spec()
                                            || self.preferences.direct_remote.target == entry.alias;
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
                            .text_size(self.ui_text(14.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(self.tr(
                                "可选插件扩展（按需下载安装）",
                                "Optional Extension Plugins (On-Demand Install)",
                            )),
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
                        Button::new("toggle-custom-prompt-form-btn")
                            .secondary()
                            .small()
                            .child(if self.settings_ui.custom_prompt_form_open {
                                self.tr("收起", "Close")
                            } else {
                                self.tr("+ 新建模板", "+ New Template")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_ui.custom_prompt_form_open = !this.settings_ui.custom_prompt_form_open;
                                cx.notify();
                            })),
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
                            .child(
                                Button::new(format!("del-prompt-{}", tmpl.name))
                                    .ghost()
                                    .small()
                                    .child(self.tr("删除", "Delete"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_custom_prompt_entry(p_del.clone(), cx);
                                    })),
                            )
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
                                    .child(self.tr("Quick Ask 全局热键 (⌘⇧Space)", "Quick Ask Hotkey")),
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
