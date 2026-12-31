use super::*;

impl PiDesktopApp {
    pub(super) fn subagents_settings(
        &self,
        _narrow: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (_ver, subagents_arc) = self.cached_subagent_profiles(cx);
        let profiles = &subagents_arc.0;
        let diagnostics = &subagents_arc.1;
        div()
            .v_flex()
            .gap(px(16.))
            .child(
                div()
                    .text_size(self.ui_text(13.))
                    .text_color(rgba(c.foreground_subtle))
                    .child(self.tr(
                        "子代理支持工作区内并行只读检查（90 秒时限）。在输入框输入 `@agent:角色名` 即可定向加载。",
                        "Subagents inspect the workspace in parallel (90s limit). Mention `@agent:<name>` in composer to invoke.",
                    )),
            )
            .child(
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
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("子代理配置 (.agents/agents/*.md)", "Subagent Profiles (.agents/agents/*.md)"),
                                        profiles.len()
                                    )),
                            )
                            .child(
                                Button::new("toggle-subagent-form-btn")
                                    .secondary()
                                    .small()
                                    .child(if self.settings_ui.subagent_form_open {
                                        self.tr("收起", "Close")
                                    } else {
                                        self.tr("+ 新建子代理", "+ New Subagent")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_ui.subagent_form_open = !this.settings_ui.subagent_form_open;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.settings_ui.subagent_form_open, |col| {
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
                                            .gap(px(8.))
                                            .child(div().w(px(150.)).child(labeled_input(
                                                self.tr("角色名", "Name"),
                                                &self.aux_ui.subagent_name_input,
                                                self.ui_text(14.),
                                                self.ui_text(12.),
                                                c,
                                                self.preferences.reduced_motion,
                                            )))
                                            .child(div().flex_1().min_w(px(160.)).child(labeled_input(
                                                self.tr("职责描述", "Description"),
                                                &self.aux_ui.subagent_desc_input,
                                                self.ui_text(14.),
                                                self.ui_text(12.),
                                                c,
                                                self.preferences.reduced_motion,
                                            )))
                                            .child(div().w(px(180.)).child(labeled_input(
                                                self.tr("允许工具 (逗号分隔)", "Allowed Tools"),
                                                &self.aux_ui.subagent_tools_input,
                                                self.ui_text(14.),
                                                self.ui_text(12.),
                                                c,
                                                self.preferences.reduced_motion,
                                            ))),
                                    )
                                    .child(Textarea::new(&self.aux_ui.subagent_prompt_input))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                Button::new("save-subagent-profile-btn")
                                                    .primary()
                                                    .small()
                                                    .child(self.tr("保存子代理配置", "Save Subagent"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.save_subagent_profile_from_form(window, cx);
                                                    })),
                                            )
                                            .when(!self.aux_ui.subagent_notice.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(self.aux_ui.subagent_notice.clone()),
                                                )
                                            }),
                                    ),
                            )
                    })
                    .child(div().h(px(1.)).bg(rgba(c.settings_border)))
                    .child(if profiles.is_empty() {
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "未发现自定义子代理配置，点击右上角「+ 新建子代理」添加。",
                                "No custom subagent profiles yet. Click + New Subagent above to create one.",
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .v_flex()
                            .children(profiles.iter().enumerate().map(|(idx, profile)| {
                                let scope = match profile.source {
                                    cnx_runtime::workspace_context::ProfileSource::Project => {
                                        self.tr("项目", "Project")
                                    }
                                    cnx_runtime::workspace_context::ProfileSource::User => {
                                        self.tr("用户", "User")
                                    }
                                };
                                div()
                                    .v_flex()
                                    .px(px(16.))
                                    .py(px(12.))
                                    .gap(px(4.))
                                    .when(idx > 0, |row| {
                                        row.border_t_1().border_color(rgba(c.settings_border))
                                    })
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
                                                    .child(profile.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(6.))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(12.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(format!("@agent:{} · {scope}", profile.name)),
                                                    )
                                                    .when_some(profile.path.clone(), |r, path_del| {
                                                        r.child(
                                                            Button::new(format!("del-subagent-{idx}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(self.tr("删除", "Delete"))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.delete_subagent_profile_entry(
                                                                        path_del.clone(),
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .child(settings_caption(
                                        profile
                                            .localized_description(
                                                self.language == Language::Chinese,
                                            )
                                            .to_string(),
                                        self.ui_text(14.),
                                        c,
                                    ))
                            }))
                            .into_any_element()
                    })
                    .when(!diagnostics.is_empty(), |col| {
                        col.child(
                            div()
                                .px(px(16.))
                                .pb(px(10.))
                                .text_size(self.ui_text(12.))
                                .text_color(rgb(c.workflow_error))
                                .child(
                                    diagnostics
                                        .iter()
                                        .map(|d| d.message.as_str())
                                        .collect::<Vec<_>>()
                                        .join(" · "),
                                ),
                        )
                    }),
            )
            .child(self.custom_prompts_card(c, cx))
            .into_any_element()
    }

    pub(super) fn skills_settings(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        let chinese = self.language == Language::Chinese;
        let skills = self.skill_registry.all();
        let count = skills.len();
        let untranslated_count =
            crate::skill_i18n::count_untranslated(skills, &self.skill_i18n_cache);
        div()
            .v_flex()
            .gap(px(16.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .h(px(28.))
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .child(t.skills_all_section),
                            )
                            .child(settings_caption(count.to_string(), self.ui_text(14.), c)),
                    )
                    .when(
                        untranslated_count > 0 || self.skill_prompt.skill_translate_busy,
                        |row| {
                            let label = if self.skill_prompt.skill_translate_busy {
                                t.skills_translating_btn.to_string()
                            } else {
                                format!("{} ({untranslated_count})", t.skills_translate_btn)
                            };
                            row.child(
                                Button::new("settings-translate-skills-btn")
                                    .secondary()
                                    .small()
                                    .disabled(self.skill_prompt.skill_translate_busy)
                                    .child(label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.translate_skills(None, cx);
                                    })),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .text_size(self.ui_text(14.))
                    .line_height(relative(1.45))
                    .text_color(rgba(c.foreground_subtle))
                    .child(t.skills_settings_desc),
            )
            .when(!self.skill_prompt.skill_status_notice.is_empty(), |col| {
                col.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(rgba(c.card_user_bg))
                        .text_size(self.ui_text(12.))
                        .child(self.skill_prompt.skill_status_notice.clone()),
                )
            })
            .child(
                div()
                    .v_flex()
                    .rounded(px(12.))
                    .overflow_hidden()
                    .bg(rgba(c.card_user_bg))
                    .children(skills.iter().enumerate().map(|(index, skill)| {
                        let name = skill.localized_name(chinese).to_string();
                        let description = skill.localized_description(chinese).to_string();
                        let source_badge = self.skill_source_label(skill);
                        let detail = skill.clone();
                        div()
                            .h_flex()
                            .items_center()
                            .min_w_0()
                            .gap(px(12.))
                            .px(px(16.))
                            .py(px(12.))
                            .when(index > 0, |row| {
                                row.border_t_1()
                                    .border_color(rgba(c.settings_border).alpha(0.05))
                            })
                            .hover(|style| style.bg(rgba(c.hover)))
                            .child(
                                div()
                                    .size(px(36.))
                                    .flex_shrink_0()
                                    .rounded(px(12.))
                                    .bg(rgb(c.root_bg))
                                    .h_flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(Glyph::WandSparkles)
                                            .size(px(16.))
                                            .text_color(rgba(c.foreground_subtle)),
                                    ),
                            )
                            .child(
                                Button::new(format!("settings-skill-{}", skill.id))
                                    .ghost()
                                    .flex_1()
                                    .min_w_0()
                                    .h_auto()
                                    .p_0()
                                    .justify_start()
                                    .accessibility_label(format!(
                                        "{} · {}",
                                        name, t.skills_view_details
                                    ))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .v_flex()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(self.ui_text(14.))
                                                            .font_medium()
                                                            .child(name),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded(px(6.))
                                                            .bg(rgba(c.shortcut_bg))
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(source_badge),
                                                    ),
                                            )
                                            .child(
                                                settings_caption(description, self.ui_text(14.), c)
                                                    .truncate(),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_skill_detail(&detail, window, cx);
                                    })),
                            )
                            .child({
                                let eval_id = skill.id.clone();
                                let active_eval = self.skill_prompt.skill_eval_target_id == eval_id;
                                Button::new(format!("settings-eval-sel-{}", skill.id))
                                    .secondary()
                                    .xsmall()
                                    .selected(active_eval)
                                    .tooltip(self.tr(
                                        "测试该技能能否在合适的场景下被正确调用",
                                        "Test whether this skill triggers on matching prompts",
                                    ))
                                    .child(self.tr("技能评测", "Eval"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_skill_eval_target_action(eval_id.clone(), cx);
                                    }))
                            })
                    })),
            )
            .child({
                let target_id = self.skill_prompt.skill_eval_target_id.clone();
                let report = self.skill_prompt.skill_eval_report.clone();
                card(c).child(
                    div()
                        .p(px(16.))
                        .v_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_size(self.ui_text(14.)).font_semibold().child(
                                    format!(
                                        "{} ({})",
                                        self.tr("技能触发测试", "Skill Trigger Eval"),
                                        if target_id.is_empty() {
                                            self.tr("未选择技能", "none")
                                        } else {
                                            target_id.as_str()
                                        }
                                    ),
                                ))
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("skill-eval-run-trigger")
                                                .primary()
                                                .xsmall()
                                                .disabled(target_id.is_empty())
                                                .child(self.tr("运行触发测试", "Run Trigger Eval"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.run_skill_trigger_eval_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("skill-eval-run-ab")
                                                .secondary()
                                                .xsmall()
                                                .disabled(target_id.is_empty() || self.is_executing)
                                                .child(self.tr("效果对比测试", "Live A/B Eval"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.run_skill_ab_eval_action(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(self.ui_text(11.5))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr(
                                    "填写示例：每行一条，`+ 帮我审查这段策略的过拟合风险`（应触发）或 `- 今天天气怎么样`（不应触发）。",
                                    "Example: one prompt per line, `+ review this strategy` (should trigger) or `- hello` (should not trigger).",
                                )),
                        )
                        .when_some(self.skill_prompt.inputs.as_ref(), |col, sp_inputs| {
                            col.child(
                                div().h(px(88.)).child(
                                    gpui_kit::component::input::Textarea::new(
                                        &sp_inputs.skill_eval_input,
                                    )
                                    .h_full(),
                                ),
                            )
                        })
                        .when_some(report, |col, rep| {
                            col.child(
                                div()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(rgb(c.link))
                                    .child(format!(
                                        "{}: {}/{} passed · Precision {:.0}% · Recall {:.0}%",
                                        rep.skill_id,
                                        rep.passed,
                                        rep.total,
                                        rep.precision * 100.0,
                                        rep.recall * 100.0
                                    )),
                            )
                            .children(
                                rep.cases.into_iter().take(10).map(|case| {
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(px(11.))
                                        .child(
                                            div()
                                                .font_semibold()
                                                .text_color(if case.passed {
                                                    rgb(c.accent_green)
                                                } else {
                                                    rgb(c.workflow_error)
                                                })
                                                .child(if case.passed { "PASS" } else { "FAIL" }),
                                        )
                                        .child(div().flex_1().min_w_0().truncate().child(format!(
                                            "{} (exp={} got={} {:.2} · {})",
                                            case.prompt,
                                            case.expect_triggered,
                                            case.actual_triggered,
                                            case.score,
                                            case.reason
                                        )))
                                }),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    pub(super) fn activity_settings(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let usage_sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.aux_ui.usage_ledger.len().hash(&mut h);
            if let Some(last) = self.aux_ui.usage_ledger.last() {
                last.date.hash(&mut h);
                last.model.hash(&mut h);
                last.input_tokens.hash(&mut h);
                last.output_tokens.hash(&mut h);
            }
            self.session.id.hash(&mut h);
            self.session.messages.len().hash(&mut h);
            self.tokens_used.hash(&mut h);
            self.session_history.len().hash(&mut h);
            self.task_states.len().hash(&mut h);
            h.finish()
        };
        let (usage, total_cost, by_day, by_model, by_project) = {
            let mut cache = self.caches.activity_usage_cache.borrow_mut();
            if let Some((csig, u, cost, d, m, p)) =
                cache.as_ref().filter(|(sig, ..)| *sig == usage_sig)
            {
                let _ = csig;
                (*u, *cost, d.clone(), m.clone(), p.clone())
            } else {
                let usage = local_usage(
                    &self.session_history,
                    &self.session,
                    self.task_states
                        .iter()
                        .map(|(id, state)| (id.as_str(), state.tokens)),
                    self.tokens_used,
                );
                let total_cost: f64 = self.aux_ui.usage_ledger.iter().map(|e| e.cost_usd).sum();
                let by_day = desktop_state::summarize_usage_by_day(&self.aux_ui.usage_ledger);
                let by_model = desktop_state::summarize_usage_by_model(&self.aux_ui.usage_ledger);
                let by_project =
                    desktop_state::summarize_usage_by_project(&self.aux_ui.usage_ledger);
                *cache = Some((
                    usage_sig,
                    usage,
                    total_cost,
                    by_day.clone(),
                    by_model.clone(),
                    by_project.clone(),
                ));
                (usage, total_cost, by_day, by_model, by_project)
            }
        };
        let cost_label = format!("${total_cost:.4}");
        let items = [
            (
                self.tr("累计 Token 数", "Total tokens"),
                usage.tokens.to_string(),
            ),
            (
                self.tr("预估总费用", "Estimated cost"),
                cost_label.as_str().to_string(),
            ),
            (
                self.tr("工具调用", "Tool calls"),
                usage.tool_calls.to_string(),
            ),
            (self.tr("会话", "Sessions"), usage.sessions.to_string()),
        ];

        let render_bucket_card =
            |title: &str, rows: Vec<desktop_state::UsageBucketSummary>| -> AnyElement {
                card(c)
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .border_b_1()
                            .border_color(rgba(c.settings_border))
                            .text_size(self.ui_text(13.))
                            .font_medium()
                            .child(title.to_string()),
                    )
                    .when(rows.is_empty(), |col| {
                        col.child(
                            div()
                                .px(px(16.))
                                .py(px(10.))
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr("暂无消费明细记录", "No recorded turns yet")),
                        )
                    })
                    .children(rows.into_iter().take(8).map(|r| {
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .px(px(16.))
                            .py(px(8.))
                            .border_t_1()
                            .border_color(rgba(c.settings_border))
                            .child(div().text_size(self.ui_text(12.)).truncate().child(r.label))
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(12.))
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!(
                                        "{} in / {} out",
                                        compact_token_count(r.input_tokens as usize),
                                        compact_token_count(r.output_tokens as usize)
                                    ))
                                    .child(
                                        div()
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(format!("${:.4}", r.cost_usd)),
                                    ),
                            )
                    }))
                    .into_any_element()
            };

        let primary = cx.theme().primary;
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let usage_tabs = [
            (0usize, "usage-tab-model", self.tr("按模型", "By Model")),
            (1usize, "usage-tab-project", self.tr("按项目", "By Project")),
            (2usize, "usage-tab-day", self.tr("按日期", "By Day")),
        ];
        let active_bucket = match self.settings_ui.usage_tab {
            1 => render_bucket_card(self.tr("按项目统计", "Usage by Project"), by_project),
            2 => render_bucket_card(self.tr("按日期统计", "Usage by Day"), by_day),
            _ => render_bucket_card(self.tr("按模型统计", "Usage by Model"), by_model),
        };

        div()
            .v_flex()
            .gap(px(16.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(font_size)
                            .line_height(relative(1.45))
                            .text_color(rgba(c.foreground_subtle))
                            .child(self.tr(
                                "来自本机保存的会话与用量账本。不连接任何私有云端账单接口。",
                                "Computed from local sessions and usage ledger on this machine.",
                            )),
                    )
                    .when(!self.aux_ui.usage_ledger.is_empty(), |row| {
                        row.child(
                            Button::new("reset-usage-ledger")
                                .ghost()
                                .small()
                                .child(self.tr("清空统计账本", "Reset ledger"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.aux_ui.usage_ledger.clear();
                                    this.persist_active_session();
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(self.render_usage_dashboard(c, cx))
            .child(usage_strip(&items, font_size + px(2.), font_size, c))
            .child(h_flex().flex_wrap().items_center().gap(px(8.)).children(
                usage_tabs.into_iter().map(|(idx, id, label)| {
                    chip_button(
                        id,
                        self.settings_ui.usage_tab == idx,
                        label,
                        small_text,
                        primary,
                        c,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_ui.usage_tab = idx;
                        cx.notify();
                    }))
                }),
            ))
            .child(active_bucket)
            .child(self.frame_telemetry_card(c, cx))
            .child(self.usage_analytics_card(c, cx))
            .child(self.provider_telemetry_and_search_card(c, cx))
            .child(self.budget_and_model_routing_card(c, cx))
            .child(self.audit_log_card(c, cx))
            .into_any_element()
    }

    fn frame_telemetry_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let snap = self.caches.frame_telemetry.borrow().snapshot();
        let sv = &snap.sub_views;
        let pc = &snap.prefix_cache;
        let latency_line = format!(
            "P50 {} us · P95 {} us · P99 {} us · Max {} us",
            snap.p50_render_us, snap.p95_render_us, snap.p99_render_us, snap.max_render_us
        );
        let pacing_line = format!(
            "{} {} · {:.1} FPS · 60Hz Jank {:.2}% · 120Hz Jank {:.2}%",
            snap.total_frames_recorded,
            self.tr("采样帧", "frames"),
            snap.estimated_fps,
            snap.jank_60hz_pct,
            snap.jank_120hz_pct
        );
        let isolation_line = format!(
            "Transcript {} [skip {}] · Composer {} [skip {}] · Sidebar {} [skip {}] · Review {} [skip {}] · Terminal {} [skip {}]",
            sv.transcript.renders,
            sv.transcript.skipped_by_epoch_gate,
            sv.composer.renders,
            sv.composer.skipped_by_epoch_gate,
            sv.sidebar.renders,
            sv.sidebar.skipped_by_epoch_gate,
            sv.review_pane.renders,
            sv.review_pane.skipped_by_epoch_gate,
            sv.terminal_drawer.renders,
            sv.terminal_drawer.skipped_by_epoch_gate,
        );
        let cache_line = format!(
            "{} {:.1}% (full {} · prefix {} · cold {} · frozen {} B)",
            self.tr("Markdown 缓存命中率", "Markdown cache hit rate"),
            pc.hit_rate_pct(),
            pc.full_segment_hits,
            pc.incremental_prefix_hits,
            pc.cold_parses,
            pc.last_frozen_prefix_bytes,
        );

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_medium()
                            .child(self.tr(
                            "GPUI 帧耗时与子视图隔离遥测 (256 帧环形窗口)",
                            "GPUI Frame Latency & Sub-View Isolation Telemetry (256-Frame Ring)",
                        )),
                    )
                    .child(
                        Button::new("reset-frame-telemetry-btn")
                            .ghost()
                            .xsmall()
                            .child(self.tr("重置采样", "Reset"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.caches.frame_telemetry.borrow_mut().reset();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .v_flex()
                    .gap(px(6.))
                    .text_size(self.ui_text(12.))
                    .child(
                        div()
                            .text_color(rgb(c.text_primary))
                            .font_medium()
                            .child(latency_line),
                    )
                    .child(
                        div()
                            .text_color(rgba(c.foreground_subtle))
                            .child(pacing_line),
                    )
                    .child(
                        div()
                            .text_color(rgba(c.foreground_subtle))
                            .child(isolation_line),
                    )
                    .child(
                        div()
                            .text_color(rgba(c.foreground_subtle))
                            .child(cache_line),
                    ),
            )
            .into_any_element()
    }

    fn usage_analytics_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let now_secs = cnx_runtime::usage_analytics::now_unix_secs();
        let minute_bucket = now_secs / 60;
        let events_len = self.aux_ui.usage_analytics_events.len();
        let last_ts = self
            .aux_ui
            .usage_analytics_events
            .last()
            .map(|e| e.timestamp)
            .unwrap_or(0);
        let window_days = self.aux_ui.usage_analytics_window_days;
        let summary = {
            let cached = {
                let guard = self.caches.usage_analytics_summary_cache.borrow();
                guard
                    .as_ref()
                    .filter(|(len, ts, win, min, _)| {
                        *len == events_len
                            && *ts == last_ts
                            && *win == window_days
                            && *min == minute_bucket
                    })
                    .map(|(_, _, _, _, arc)| Arc::clone(arc))
            };
            if let Some(arc) = cached {
                arc
            } else {
                let computed = Arc::new(cnx_runtime::usage_analytics::summarize_usage(
                    &self.aux_ui.usage_analytics_events,
                    window_days,
                    now_secs,
                ));
                *self.caches.usage_analytics_summary_cache.borrow_mut() = Some((
                    events_len,
                    last_ts,
                    window_days,
                    minute_bucket,
                    Arc::clone(&computed),
                ));
                computed
            }
        };
        let total_tools = self.policy_hooks.audit_entries.len();
        let ok_tools = self
            .policy_hooks
            .audit_entries
            .iter()
            .filter(|e| !e.is_error)
            .count();
        let tool_success_pct = if total_tools > 0 {
            (ok_tools as f64 / total_tools as f64) * 100.0
        } else {
            100.0
        };
        let max_model_cost = summary
            .by_model
            .iter()
            .map(|b| b.cost_usd)
            .fold(0.0_f64, f64::max)
            .max(0.0001);

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child(self.tr(
                                "本地用量、Prompt Cache 节省与工具可靠性分析",
                                "Local Usage, Prompt Cache Savings & Tool Reliability",
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .children(
                                [
                                    (Some(7u64), "analytics-win-7d", "7d"),
                                    (Some(30u64), "analytics-win-30d", "30d"),
                                    (None, "analytics-win-all", "All"),
                                ]
                                .into_iter()
                                .map(|(win, id, lbl)| {
                                    Button::new(id)
                                        .ghost()
                                        .xsmall()
                                        .selected(self.aux_ui.usage_analytics_window_days == win)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.aux_ui.usage_analytics_window_days = win;
                                            this.refresh_usage_analytics(cx);
                                        }))
                                }),
                            )
                            .child(
                                Button::new("analytics-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_usage_analytics(cx);
                                    })),
                            )
                            .child(
                                Button::new("analytics-export-csv-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("导出 CSV", "Export CSV"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_usage_analytics_csv_action(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .p(px(16.))
                    .v_flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(12.))
                            .text_size(px(12.))
                            .font_features(crate::theme::tabular_nums())
                            .child(format!(
                                "{}: {} (Fast {})",
                                self.tr("请求回合", "Turns"),
                                summary.requests,
                                summary.fast_tier_requests
                            ))
                            .child(format!(
                                "{}: {:.1}% (~${:.4})",
                                self.tr("Cache 命中与估算节省", "Cache Hit & Saved"),
                                summary.cache_hit_ratio_pct,
                                summary.estimated_cache_saved_usd
                            ))
                            .child(format!(
                                "{}: ${:.4}",
                                self.tr("窗口消费", "Window Spend"),
                                summary.total_cost_usd
                            ))
                            .child(format!(
                                "{}: {:.1}% ({total_tools})",
                                self.tr("近期工具成功率", "Tool Success"),
                                tool_success_pct
                            )),
                    )
                    .when(!summary.by_model.is_empty(), |col| {
                        col.child(div().v_flex().gap(px(6.)).children(
                            summary.by_model.iter().take(5).map(|b| {
                                let ratio = ((b.cost_usd / max_model_cost) as f32).clamp(0.05, 1.0);
                                div()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .text_size(px(11.5))
                                            .child(b.key.clone())
                                            .child(
                                                div().text_color(rgba(c.foreground_subtle)).child(
                                                    format!(
                                                        "{} req · ${:.4}",
                                                        b.requests, b.cost_usd
                                                    ),
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(5.))
                                            .rounded_full()
                                            .bg(rgba(c.card_user_bg))
                                            .child(
                                                div()
                                                    .w(relative(ratio))
                                                    .h_full()
                                                    .rounded_full()
                                                    .bg(rgb(c.link)),
                                            ),
                                    )
                            }),
                        ))
                    })
                    .when(!self.aux_ui.usage_analytics_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(c.link))
                                .child(self.aux_ui.usage_analytics_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    fn provider_telemetry_and_search_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tel = self
            .aux_ui
            .last_provider_telemetry
            .clone()
            .unwrap_or_default();
        let req_text = tel
            .requests_remaining
            .map(|r| {
                if let Some(lim) = tel.requests_limit {
                    format!("{r}/{lim}")
                } else {
                    r.to_string()
                }
            })
            .unwrap_or_else(|| "--".into());
        let tok_text = tel
            .tokens_remaining
            .map(|r| {
                if let Some(lim) = tel.tokens_limit {
                    format!("{r}/{lim}")
                } else {
                    r.to_string()
                }
            })
            .unwrap_or_else(|| "--".into());
        let cache_text = match (tel.cached_input_tokens, tel.cache_hit_ratio()) {
            (Some(cached), Some(pct)) => format!("{cached} ({pct:.1}%)"),
            (Some(cached), None) => format!("{cached}"),
            _ => "--".into(),
        };

        card(c)
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .text_size(self.ui_text(13.))
                    .font_semibold()
                    .child(self.tr(
                        "上游限流配额、Prompt Cache 与联网搜索后端",
                        "Provider Quotas, Prompt Cache & Web Search Backend",
                    )),
            )
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .text_size(px(12.))
                    .child(format!(
                        "{}: {req_text}",
                        self.tr("剩余请求配额", "Req Remaining")
                    ))
                    .child(format!(
                        "{}: {tok_text}",
                        self.tr("剩余 Token 配额", "Token Remaining")
                    ))
                    .child(format!(
                        "{}: {cache_text}",
                        self.tr("Cache 命中", "Prompt Cache Hit")
                    ))
                    .when_some(tel.requests_reset, |row, reset| {
                        row.child(format!("Reset: {reset}"))
                    }),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child("Prompt Cache Retention:"),
                    )
                    .children({
                        let allow_persistent = self.active_endpoint_supports_persistent_cache();
                        [("", "Default"), ("in_memory", "in_memory"), ("24h", "24h")]
                            .into_iter()
                            .filter(move |(val, _)| *val != "24h" || allow_persistent)
                            .map(|(val, lbl)| {
                                let active = self.preferences.prompt_cache_retention == val;
                                let next_val = val.to_string();
                                Button::new(format!("cache-ret-{lbl}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(active)
                                    .child(lbl)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.preferences.prompt_cache_retention = next_val.clone();
                                        this.schedule_save(cx);
                                        cx.notify();
                                    }))
                            })
                    }),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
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
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("思考摘要模式 (Reasoning Summary):", "Reasoning Summary:")),
                            )
                            .children(cnx_runtime::ReasoningSummaryMode::ALL.into_iter().map(
                                |mode| {
                                    let active = self.preferences.reasoning_summary == mode;
                                    let lbl = if self.language == Language::Chinese {
                                        mode.label_zh()
                                    } else {
                                        mode.label_en()
                                    };
                                    Button::new(format!("settings-rsum-{mode:?}"))
                                        .ghost()
                                        .xsmall()
                                        .selected(active)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_reasoning_summary_mode(mode, cx);
                                        }))
                                },
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("单轮 Token 预算 (Rollout Budget):", "Rollout Token Budget:")),
                            )
                            .children(
                                [
                                    (0usize, "Unlimited"),
                                    (50_000, "50k"),
                                    (100_000, "100k"),
                                    (250_000, "250k"),
                                    (500_000, "500k"),
                                    (1_000_000, "1M"),
                                ]
                                .into_iter()
                                .map(|(cap, lbl)| {
                                    let active = self.preferences.rollout_token_budget == cap;
                                    Button::new(format!("settings-rollout-cap-{cap}"))
                                        .ghost()
                                        .xsmall()
                                        .selected(active)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.preferences.rollout_token_budget = cap;
                                            this.schedule_save(cx);
                                            cx.notify();
                                        }))
                                }),
                            ),
                    )

                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "托管网关 OpenTelemetry (OTLP/HTTP) 回合链路遥测上报",
                                        "Managed Gateway OpenTelemetry (OTLP/HTTP) Turn Telemetry Export",
                                    )),
                            )
                            .child(SettingsSwitch::new(
                                "settings-otlp-export-switch",
                                self.preferences.otlp_gateway_export_enabled,
                                self.preferences.reduced_motion,
                                "Managed gateway OTLP export".into(),
                                cx.listener(|this, _, _, cx| {
                                    this.preferences.otlp_gateway_export_enabled =
                                        !this.preferences.otlp_gateway_export_enabled;
                                    this.schedule_save(cx);
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(div().h(px(1.)).bg(rgba(c.settings_border)))
            .child(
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
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("web_search 引擎:", "web_search backend:")),
                            )
                            .children(cnx_runtime::WebSearchBackend::ALL.into_iter().map(|b| {
                                let lbl = if self.language == Language::Chinese {
                                    b.label_zh()
                                } else {
                                    b.label_en()
                                };
                                let active = self.preferences.web_search_config.backend == b;
                                Button::new(format!("ws-backend-{b:?}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(active)
                                    .child(lbl)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.preferences.web_search_config.backend = b;
                                        this.schedule_save(cx);
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(6.))
                            .items_end()
                            .child(div().flex_1().child(labeled_input(
                                "SearXNG URL",
                                &self.aux_ui.web_search_searxng_input,
                                self.ui_text(13.),
                                self.ui_text(11.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                "Brave API Key",
                                &self.aux_ui.web_search_brave_input,
                                self.ui_text(13.),
                                self.ui_text(11.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(div().flex_1().child(labeled_input(
                                "Tavily API Key",
                                &self.aux_ui.web_search_tavily_input,
                                self.ui_text(13.),
                                self.ui_text(11.),
                                c,
                                self.preferences.reduced_motion,
                            )))
                            .child(
                                Button::new("ws-backend-save")
                                    .secondary()
                                    .small()
                                    .h(px(30.))
                                    .child(self.tr("保存搜索源", "Save"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_web_search_settings(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn audit_log_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let query = self
            .policy_hooks
            .inputs
            .as_ref()
            .map(|ph| ph.audit_filter_input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let filtered: Vec<&cnx_runtime::AuditLogEntry> = self
            .policy_hooks
            .audit_entries
            .iter()
            .filter(|e| {
                query.is_empty()
                    || cnx_protocol::util::contains_ignore_case(&e.tool_name, &query)
                    || cnx_protocol::util::contains_ignore_case(&e.args_summary, &query)
                    || cnx_protocol::util::contains_ignore_case(&e.decision, &query)
            })
            .take(25)
            .collect();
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
                                    .text_size(self.ui_text(14.))
                                    .font_medium()
                                    .text_color(rgb(c.text_primary))
                                    .child(format!(
                                        "{} ({})",
                                        self.tr(
                                            "本地工具调用安全审计日志",
                                            "Local Tool Execution Audit Log"
                                        ),
                                        self.policy_hooks.audit_entries.len()
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("audit-refresh-btn")
                                            .ghost()
                                            .small()
                                            .child(self.tr("刷新", "Refresh"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_audit_log_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("audit-export-csv-btn")
                                            .secondary()
                                            .small()
                                            .child(self.tr("导出 CSV", "Export CSV"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.export_audit_log_csv_action(cx);
                                            })),
                                    ),
                            ),
                    )
                    .when_some(self.policy_hooks.inputs.as_ref(), |col, ph_inputs| {
                        col.child(self.settings_field(&ph_inputs.audit_filter_input, c))
                    })
                    .when(!self.policy_hooks.audit_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.policy_hooks.audit_notice.clone()),
                        )
                    })
                    .when(filtered.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr("暂无匹配审计记录", "No matching audit entries")),
                        )
                    })
                    .children(filtered.into_iter().enumerate().map(|(aidx, e)| {
                        let suggested_prefix = suggest_approval_prefix_from_audit(e);
                        let already_allowed = suggested_prefix.as_ref().is_some_and(|pref| {
                            self.policy_hooks.project_approval_rules.iter().any(|r| {
                                r.enabled
                                    && r.action == cnx_runtime::ApprovalRuleAction::Allow
                                    && r.pattern == *pref
                            })
                        });
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(rgba(c.card_user_bg))
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(if e.is_error {
                                                rgb(c.workflow_error)
                                            } else {
                                                rgb(c.text_primary)
                                            })
                                            .child(format!(
                                                "{} [{}] · {}ms",
                                                e.tool_name, e.decision, e.duration_ms
                                            )),
                                    )
                                    .when_some(suggested_prefix, |row, pref| {
                                        if already_allowed {
                                            row.child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(4.))
                                                    .bg(rgba((c.accent_green << 8) | 0x22))
                                                    .text_size(px(10.))
                                                    .text_color(rgb(c.accent_green))
                                                    .child(self.tr("已放行", "Allowed")),
                                            )
                                        } else {
                                            let btn_label = if self.language == Language::Chinese {
                                                format!("允许: {pref}")
                                            } else {
                                                format!("Allow: {pref}")
                                            };
                                            row.child(
                                                Button::new(format!("audit-allow-prefix-{aidx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(btn_label)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.promote_audit_approval_prefix_action(
                                                            pref.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                        }
                                    })
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(format!("{} · {}", e.sandbox_mode, e.model)),
                                    ),
                            )
                            .when(!e.args_summary.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_size(px(11.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_color(rgba(c.foreground_subtle))
                                        .truncate()
                                        .child(e.args_summary.clone()),
                                )
                            })
                    })),
            )
            .into_any_element()
    }

    fn budget_and_model_routing_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let small = self.ui_text(12.);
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
                                                "费用预算护栏与分层模型路由",
                                                "Cost Caps & Tiered Model Routing",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(small)
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr(
                                                "0 或留空表示不限制；可分别为 Subagent、/compact 压缩与摘要路由独立模型。",
                                                "0 or blank disables cap; configure optional dedicated models for Subagents, /compact, and summaries.",
                                            )),
                                    ),
                            )
                            .child(
                                Button::new("save-budget-routing-btn")
                                    .primary()
                                    .small()
                                    .child(self.tr("保存配置", "Save"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_budget_and_routing_settings(cx);
                                    })),
                            ),
                    )
                    .when_some(self.policy_hooks.inputs.as_ref(), |col, ph_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(120.))
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("每日上限 (USD)", "Daily Cap (USD)")))
                                        .child(self.settings_field(&ph_inputs.budget_daily_input, c)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(120.))
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("单会话上限 (USD)", "Session Cap (USD)")))
                                        .child(self.settings_field(&ph_inputs.budget_session_input, c)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(120.))
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("自动化上限 (USD)", "Automation Cap (USD)")))
                                        .child(self.settings_field(&ph_inputs.budget_auto_input, c)),
                                ),
                        )
                    })
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(small)
                                    .text_color(rgb(c.text_primary))
                                    .child(self.tr(
                                        "触发预算上限时自动暂停后台自动化任务",
                                        "Auto-pause background automations when cap is reached",
                                    )),
                            )
                            .child(SettingsSwitch::new(
                                "budget-pause-auto-switch",
                                self.preferences.budget.pause_automations_on_limit,
                                self.preferences.reduced_motion,
                                "Auto pause automations".into(),
                                cx.listener(|this, _, _, cx| {
                                    this.preferences.budget.pause_automations_on_limit =
                                        !this.preferences.budget.pause_automations_on_limit;
                                    this.persist_active_session();
                                    cx.notify();
                                }),
                            )),
                    )
                    .when_some(self.policy_hooks.inputs.as_ref(), |col, ph_inputs| {
                        col.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(140.))
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("Subagent 模型", "Subagent Model")))
                                        .child(self.settings_field(&ph_inputs.route_subagent_input, c)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(140.))
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("/compact 模型", "/compact Model")))
                                        .child(self.settings_field(&ph_inputs.route_compact_input, c)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(140.))
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("摘要 / Commit 模型", "Summary Model")))
                                        .child(self.settings_field(&ph_inputs.route_summary_input, c)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(140.))
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(div().text_size(px(11.)).text_color(rgba(c.foreground_subtle)).child(self.tr("/review 审查模型", "/review Model")))
                                        .child(self.settings_field(&ph_inputs.route_review_input, c)),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .py(px(2.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr(
                                            "独立审查会话交付（执行 /review 时新建专用 [审查] 线程，不污染当前编码线程）",
                                            "Detached Review Delivery (open a dedicated [Review] thread on /review instead of inline)",
                                        )),
                                )
                                .child(SettingsSwitch::new(
                                    "review-delivery-detached-switch",
                                    self.preferences.review_delivery_detached,
                                    self.preferences.reduced_motion,
                                    self.tr("独立审查会话", "Detached review thread").into(),
                                    cx.listener(|this, checked: &bool, _, cx| {
                                        this.preferences.review_delivery_detached = *checked;
                                        this.persist_active_session();
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr(
                                            "跨模型 / 跨通道熔断回退链（逗号分隔，主模型限流/529时自动切换）",
                                            "Cross-Model / Cross-Channel Fallback Chain (comma-separated, used on 429/529/5xx)",
                                        )),
                                )
                                .child(self.settings_field(&ph_inputs.route_fallback_input, c)),
                        )
                    })
                    .when(!self.policy_hooks.budget_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(c.link))
                                .child(self.policy_hooks.budget_notice.clone()),
                        )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn shortcut_settings(
        &self,
        window: &Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mono = cx.theme().mono_font_family.clone();
        let apple = cfg!(target_os = "macos");
        let narrow = crate::window_geometry::effective_viewport_size(window).width < px(640.);
        let font_size = self.ui_text(14.);
        let small_text = self.ui_text(12.);
        let query = self
            .aux_ui
            .shortcut_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let all_rows = [
            (
                Some("new_task"),
                self.tr("新任务", "New task"),
                Shortcut::Primary("N"),
            ),
            (
                Some("toggle_sidebar"),
                self.tr("显示或隐藏侧栏", "Toggle sidebar"),
                Shortcut::Primary("B"),
            ),
            (
                Some("toggle_search"),
                self.tr("搜索任务", "Search tasks"),
                Shortcut::Primary("K"),
            ),
            (
                Some("settings"),
                self.tr("设置", "Settings"),
                Shortcut::Primary(","),
            ),
            (
                Some("focus_composer"),
                self.tr("聚焦输入框", "Focus composer"),
                Shortcut::Primary("L"),
            ),
            (
                Some("toggle_terminal"),
                self.tr("命令输出", "Command output"),
                Shortcut::Primary("J"),
            ),
            (
                Some("toggle_review"),
                self.tr("审查更改", "Review changes"),
                Shortcut::PrimaryShift("D"),
            ),
            (
                Some("detach_terminal"),
                self.tr("撕离或归位终端窗口", "Tear off or dock terminal window"),
                Shortcut::PrimaryAlt("J"),
            ),
            (
                Some("detach_review"),
                self.tr("撕离或归位检视窗口", "Tear off or dock inspector window"),
                Shortcut::PrimaryAltShift("D"),
            ),
            (
                Some("focus_next_island"),
                self.tr("切换至下一工作台岛屿", "Focus next workbench island"),
                Shortcut::PrimaryAlt("]"),
            ),
            (
                Some("focus_prev_island"),
                self.tr("切换至上一工作台岛屿", "Focus previous workbench island"),
                Shortcut::PrimaryAlt("["),
            ),
            (
                None,
                self.tr("紧急停止自动化", "Emergency stop automation"),
                Shortcut::EmergencyAbort,
            ),
            (None, self.tr("返回", "Back"), Shortcut::Escape),
        ];
        let resolved_rows: Vec<(&'static str, Vec<String>)> = all_rows
            .into_iter()
            .map(|(action_key, label, default_key)| {
                let parts = action_key
                    .and_then(|k| self.preferences.keybinding_overrides.get(k))
                    .map(|raw| raw.trim())
                    .filter(|raw| !raw.is_empty())
                    .map(|raw| {
                        raw.split(['-', '+'])
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .map(|p| p.to_uppercase())
                            .collect::<Vec<_>>()
                    })
                    .filter(|parts| !parts.is_empty())
                    .unwrap_or_else(|| {
                        default_key
                            .parts(apple)
                            .into_iter()
                            .map(str::to_string)
                            .collect()
                    });
                (label, parts)
            })
            .filter(|(label, parts)| {
                if query.is_empty() {
                    return true;
                }
                cnx_protocol::util::contains_ignore_case(label, &query)
                    || parts
                        .iter()
                        .any(|p| cnx_protocol::util::contains_ignore_case(p, &query))
                    || (query.contains('+')
                        && cnx_protocol::util::contains_ignore_case(&parts.join("+"), &query))
            })
            .collect();
        let is_zh = self.language == Language::Chinese;
        let selected_action_label = crate::ui_primitives::shortcut_action_choices(is_zh)
            .into_iter()
            .find(|(k, _)| *k == self.aux_ui.shortcut_action_selected)
            .map(|(_, lbl)| lbl)
            .unwrap_or(if is_zh { "新任务" } else { "New Task" });
        let app_weak = cx.entity().downgrade();
        div()
            .v_flex()
            .gap(px(12.))
            .child(
                card(c).child(setting_row(
                    self.tr("输入框 Vim 模式", "Composer Vim mode"),
                    self.tr(
                        "支持历史回溯 (Alt+↑/↓) 与 Esc 浏览 / u 撤销 / i 编辑。",
                        "Prompt history (Alt+↑/↓) plus optional Vim navigation (Esc / u / i).",
                    ),
                    SettingsSwitch::new(
                        "composer-vim-mode-toggle",
                        self.preferences.vim_composer_mode,
                        self.preferences.reduced_motion,
                        self.tr("输入框 Vim 模式", "Composer Vim mode").into(),
                        cx.listener(|this, checked: &bool, _, cx| {
                            this.preferences.vim_composer_mode = *checked;
                            this.aux_ui.vim_normal_mode = false;
                            this.schedule_save(cx);
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                    false,
                    c,
                )),
            )
            .child({
                let shells = crate::pty_terminal::cached_available_shells();
                let current_shell = self.preferences.preferred_terminal_shell.clone();
                card(c).child(setting_row(
                    self.tr("内置终端默认 Shell", "Integrated Terminal Shell"),
                    if cfg!(windows) {
                        self.tr(
                            "选择新建 PTY 终端标签页时使用的 Shell 二进制（默认跟随系统默认 Shell）。",
                            "Choose the shell binary used when opening new PTY terminal tabs (defaults to the system shell).",
                        )
                    } else {
                        self.tr(
                            "选择新建 PTY 终端标签页时使用的 Shell 二进制（默认跟随环境变量 $SHELL）。",
                            "Choose the shell binary used when opening new PTY terminal tabs (defaults to $SHELL).",
                        )
                    },
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            Button::new("pty-shell-auto")
                                .ghost()
                                .small()
                                .selected(current_shell.trim().is_empty())
                                .child(if cfg!(windows) {
                                    self.tr("跟随系统默认", "Auto (system default)")
                                } else {
                                    self.tr("跟随 $SHELL", "Auto ($SHELL)")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_preferred_terminal_shell_action(String::new(), cx);
                                })),
                        )
                        .children({
                            let mut base_counts: std::collections::HashMap<String, usize> =
                                std::collections::HashMap::new();
                            for sh in &shells {
                                let base = std::path::Path::new(sh)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(sh.as_str())
                                    .to_ascii_lowercase();
                                *base_counts.entry(base).or_insert(0) += 1;
                            }
                            let current_key =
                                crate::pty_terminal::normalize_shell_identity_key(&current_shell);
                            let cx_for_list = &mut *cx;
                            shells.into_iter().enumerate().map(move |(idx, sh)| {
                                let is_sel = !current_key.is_empty()
                                    && crate::pty_terminal::normalize_shell_identity_key(&sh)
                                        == current_key;
                                let sh_set = sh.clone();
                                let path_obj = std::path::Path::new(&sh);
                                let base_name = path_obj
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(&sh);
                                let is_dup = base_counts
                                    .get(&base_name.to_ascii_lowercase())
                                    .copied()
                                    .unwrap_or(0)
                                    > 1;
                                let label = if is_dup {
                                    let parent_hint = path_obj
                                        .parent()
                                        .and_then(|p| {
                                            p.file_name()
                                                .and_then(|n| n.to_str())
                                                .filter(|s| !s.is_empty())
                                                .map(str::to_string)
                                                .or_else(|| Some(p.to_string_lossy().into_owned()))
                                        })
                                        .unwrap_or_default();
                                    if parent_hint.is_empty() {
                                        base_name.to_string()
                                    } else {
                                        format!("{base_name} ({parent_hint})")
                                    }
                                } else {
                                    base_name.to_string()
                                };
                                Button::new(("pty-shell-opt", idx))
                                    .ghost()
                                    .small()
                                    .selected(is_sel)
                                    .tooltip(sh.clone())
                                    .child(label)
                                    .on_click(cx_for_list.listener(move |this, _, _, cx| {
                                        this.set_preferred_terminal_shell_action(
                                            sh_set.clone(),
                                            cx,
                                        );
                                    }))
                            })
                        })
                        .into_any_element(),
                    false,
                    c,
                ))
            })
            .child(collapsible_card(
                "shortcut-custom-editor",
                self.tr("自定义快捷键绑定", "Customize Keybindings"),
                self.tr(
                    "覆盖常用操作的默认按键组合（例如 cmd-shift-k）。",
                    "Override default key combinations for common actions (e.g. cmd-shift-k).",
                ),
                (!self.preferences.keybinding_overrides.is_empty()).then(|| {
                    (
                        format!(
                            "{} {}",
                            self.preferences.keybinding_overrides.len(),
                            self.tr("项已自定义", "custom")
                        )
                        .into(),
                        true,
                    )
                }),
                self.settings_ui.shortcut_editor_open,
                cx.listener(|this, _, _, cx| {
                    this.settings_ui.shortcut_editor_open = !this.settings_ui.shortcut_editor_open;
                    cx.notify();
                }),
                || {
                    div()
                        .v_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .items_end()
                                .child(
                                    Button::new("shortcut-action-select")
                                        .ghost()
                                        .small()
                                        .h(px(32.))
                                        .px(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(small_text)
                                                .child(selected_action_label)
                                                .child(Icon::new(Glyph::ChevronDown).size(px(12.))),
                                        )
                                        .dropdown_menu_with_anchor(
                                            Anchor::BottomLeft,
                                            {
                                                let selected_action =
                                                    self.aux_ui.shortcut_action_selected.clone();
                                                move |mut menu, _, _| {
                                                    for (key, lbl) in
                                                        crate::ui_primitives::shortcut_action_choices(
                                                            is_zh,
                                                        )
                                                    {
                                                        let app = app_weak.clone();
                                                        menu = menu.item(
                                                            PopupMenuItem::new(lbl)
                                                                .checked(key == selected_action)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app.update(cx, |this, cx| {
                                                                        this.aux_ui.shortcut_action_selected =
                                                                            key.to_string();
                                                                        cx.notify();
                                                                    });
                                                                }),
                                                        );
                                                    }
                                                    menu
                                                }
                                            },
                                        ),
                                )
                                .child(div().flex_1().min_w(px(160.)).child(labeled_input(
                                    self.tr("按键组合", "Key Combo"),
                                    &self.aux_ui.shortcut_key_input,
                                    font_size,
                                    small_text,
                                    c,
                                    self.preferences.reduced_motion,
                                )))
                                .child(
                                    Button::new("shortcut-bind-save")
                                        .primary()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("绑定快捷键", "Bind Key"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_shortcut_override(cx);
                                        })),
                                )
                                .child(
                                    Button::new("shortcut-bind-reset")
                                        .ghost()
                                        .small()
                                        .h(px(32.))
                                        .child(self.tr("重置", "Reset"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.reset_shortcut_overrides(window, cx);
                                        })),
                                ),
                        )
                        .when(!self.aux_ui.shortcut_notice.is_empty(), |col| {
                            col.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.aux_ui.shortcut_notice.clone()),
                            )
                        })
                        .into_any_element()
                },
                font_size,
                small_text,
                c,
            ))
            .child(SettingsField::new(
                &self.aux_ui.shortcut_search_input,
                settings_input(
                    Input::new(&self.aux_ui.shortcut_search_input),
                    px(32.),
                    self.ui_text(14.),
                    c,
                )
                .aria_label(self.tr("搜索快捷键", "Search shortcuts")),
                c,
                self.preferences.reduced_motion,
            ))
            .child(if resolved_rows.is_empty() {
                card(c).child(
                    div()
                        .px(px(16.))
                        .py(px(12.))
                        .text_size(self.ui_text(14.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.tr("没有匹配的快捷键", "No matching shortcuts")),
                )
            } else {
                card(c).children(resolved_rows.into_iter().enumerate().map(|(index, (label, parts))| {
                    shortcut_row_frame(narrow)
                        .when(index > 0, |row| {
                            row.border_t_1().border_color(rgba(c.settings_border))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .when(!narrow, |label| label.flex_1())
                                .text_size(self.ui_text(14.))
                                .child(label),
                        )
                        .child(
                            shortcut_key_group().children(parts.into_iter().map(|part| {
                                shortcut_keycap(part, self.ui_text(14.), apple, mono.clone(), c)
                            })),
                        )
                }))
            })
            .into_any_element()
    }
}

pub(crate) fn suggest_approval_prefix_from_audit(
    entry: &cnx_runtime::AuditLogEntry,
) -> Option<String> {
    let tool = entry.tool_name.trim().to_ascii_lowercase();
    if !matches!(tool.as_str(), "bash" | "shell" | "run_command" | "exec") {
        return None;
    }
    let raw_summary = entry.args_summary.trim();
    if raw_summary.is_empty() {
        return None;
    }
    let extracted = if raw_summary.starts_with('{') {
        serde_json::from_str::<serde_json::Value>(raw_summary)
            .ok()
            .and_then(|v| {
                v.get("command")
                    .or_else(|| v.get("cmd"))
                    .or_else(|| v.get("CommandLine"))
                    .and_then(|c| c.as_str())
                    .map(str::to_string)
            })?
    } else if let Some(rest) = raw_summary.strip_prefix("command=") {
        rest.trim().trim_matches(['"', '\'']).to_string()
    } else {
        raw_summary.to_string()
    };

    let head = extracted
        .split(['|', ';', '&', '>', '<', '`', '$', '\n', '\r'])
        .next()
        .unwrap_or("")
        .trim();
    let tokens: Vec<&str> = head.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    let first = tokens[0].trim_matches(['"', '\'']);
    if first.is_empty() || first.starts_with('-') || first.contains('=') {
        return None;
    }
    let bin = first
        .rsplit('/')
        .next()
        .unwrap_or(first)
        .to_ascii_lowercase();
    const UNSAFE_BINS: &[&str] = &[
        "rm", "rmdir", "sudo", "su", "doas", "dd", "mkfs", "fdisk", "shutdown", "reboot", "chmod",
        "chown", "kill", "pkill", "curl", "wget", "sh", "bash", "zsh", "fish", "eval", "exec",
        "python", "python3", "node", "perl", "ruby",
    ];
    if UNSAFE_BINS.contains(&bin.as_str()) {
        return None;
    }
    if tokens.len() >= 2 {
        let second = tokens[1].trim_matches(['"', '\'']);
        if !second.is_empty() && !second.starts_with('-') && !second.contains('/') {
            let pair = format!("{first} {second}");
            let lower_pair = pair.to_ascii_lowercase();
            if matches!(
                lower_pair.as_str(),
                "git push"
                    | "git reset"
                    | "git clean"
                    | "git rebase"
                    | "git checkout"
                    | "npm publish"
                    | "cargo publish"
            ) {
                return None;
            }
            return Some(pair);
        }
    }
    Some(first.to_string())
}
