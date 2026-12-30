use super::*;

impl PiDesktopApp {
    pub(crate) fn skill_source_label(&self, skill: &cnx_runtime::Skill) -> &'static str {
        let t = self.t();
        if skill.plugin_id.is_some() {
            t.skills_source_plugin
        } else if let Some(path) = &skill.source_path {
            if path.starts_with(self.active_workspace_dir()) {
                t.skills_source_workspace
            } else {
                t.skills_source_global
            }
        } else {
            t.skills_source_builtin
        }
    }

    pub(super) fn skills(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        let is_zh = self.language == Language::Chinese;
        let active_tab = self.skill_prompt.skills_tab;
        let query = self
            .skill_prompt
            .inputs
            .as_ref()
            .map(|sp| sp.skill_search_input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let skills: Vec<_> = self
            .skill_registry
            .all()
            .iter()
            .filter(|skill| {
                self.skill_category
                    .is_none_or(|category| skill.category == category)
            })
            .filter(|skill| {
                query.is_empty()
                    || contains_ignore_case(&skill.id, &query)
                    || contains_ignore_case(&skill.name, &query)
                    || contains_ignore_case(&skill.name_en, &query)
                    || contains_ignore_case(&skill.description, &query)
                    || contains_ignore_case(&skill.description_en, &query)
            })
            .collect();
        let disk_skills = self.cached_disk_skills(cx);
        let untranslated_sig = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            let all_skills = self.skill_registry.all();
            all_skills.len().hash(&mut hasher);
            self.skill_i18n_cache.entries.len().hash(&mut hasher);
            for s in all_skills {
                s.id.hash(&mut hasher);
                self.skill_i18n_cache
                    .entries
                    .get(&s.id)
                    .map(|e| e.fingerprint)
                    .hash(&mut hasher);
            }
            hasher.finish()
        };
        let cached_untranslated = self
            .caches
            .skills_untranslated_cache
            .borrow()
            .as_ref()
            .and_then(|(sig, count)| (*sig == untranslated_sig).then_some(*count));
        let untranslated_count = if let Some(hit) = cached_untranslated {
            hit
        } else {
            let count = crate::skill_i18n::count_untranslated(
                self.skill_registry.all(),
                &self.skill_i18n_cache,
            );
            *self.caches.skills_untranslated_cache.borrow_mut() = Some((untranslated_sig, count));
            count
        };
        let plugin_count = self
            .codex_eco
            .codex_plugins
            .as_ref()
            .map(|s| s.plugins.len())
            .unwrap_or(0);
        let mcp_count = self.preferences.mcp_servers.len();
        let market_total = self
            .sync_remote
            .marketplace_index
            .as_ref()
            .map(|i| i.items.len())
            .unwrap_or(0);

        let source_pill = |label: &'static str| {
            div()
                .flex_shrink_0()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(6.))
                .bg(rgba(c.card_user_bg))
                .text_size(px(10.))
                .text_color(rgba(c.foreground_subtle))
                .child(label)
        };
        let field_label = |label: &'static str| {
            div()
                .text_size(px(11.))
                .text_color(rgba(c.foreground_subtle))
                .child(label)
        };

        div()
            .id("skills-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .p_6()
            .gap_4()
            // Top Header: Title + Segmented Tabs + "+ Add/Record" Drawer + "+ New Skill"
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_3()
                            .child(heading(t.skills_tools))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .p(px(2.))
                                    .gap(px(2.))
                                    .rounded(px(9.))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .bg(rgba(c.card_user_bg))
                                    .child(
                                        Button::new("skills-seg-installed")
                                            .ghost()
                                            .xsmall()
                                            .selected(active_tab == 0)
                                            .child(format!(
                                                "{} ({})",
                                                self.tr("已安装技能", "Installed"),
                                                self.skill_registry.all().len()
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.skill_prompt.skills_tab = 0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("skills-seg-marketplace")
                                            .ghost()
                                            .xsmall()
                                            .selected(active_tab == 1)
                                            .child(if market_total > 0 {
                                                format!(
                                                    "{} ({market_total})",
                                                    self.tr("插件与技能市场", "Marketplace")
                                                )
                                            } else {
                                                self.tr("插件与技能市场", "Marketplace").into()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.skill_prompt.skills_tab = 1;
                                                if this.sync_remote.marketplace_index.is_none()
                                                    && !this.sync_remote.marketplace_loading
                                                {
                                                    this.refresh_remote_marketplace(cx);
                                                } else {
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("skills-seg-mcp-plugins")
                                            .ghost()
                                            .xsmall()
                                            .selected(active_tab == 2)
                                            .child(format!(
                                                "{} ({})",
                                                self.tr("MCP 与插件生态", "MCP & Plugins"),
                                                plugin_count + mcp_count
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.skill_prompt.skills_tab = 2;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .when(
                                active_tab == 0
                                    && (untranslated_count > 0
                                        || self.skill_prompt.skill_translate_busy),
                                |row| {
                                    let label = if self.skill_prompt.skill_translate_busy {
                                        t.skills_translating_btn.to_string()
                                    } else {
                                        format!("{} ({untranslated_count})", t.skills_translate_btn)
                                    };
                                    row.child(
                                        Button::new("translate-skills-btn")
                                            .secondary()
                                            .small()
                                            .disabled(self.skill_prompt.skill_translate_busy)
                                            .child(label)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.translate_skills(None, cx);
                                            })),
                                    )
                                },
                            )
                            .child(
                                Button::new("skill-add-drawer-toggle")
                                    .secondary()
                                    .small()
                                    .selected(
                                        self.skill_prompt.skill_add_drawer_open
                                            || self.skill_prompt.skill_record_open,
                                    )
                                    .child(self.tr("+ 添加 / 录制 ▾", "+ Add / Record ▾"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.skill_prompt.skill_add_drawer_open =
                                            !this.skill_prompt.skill_add_drawer_open;
                                        if !this.skill_prompt.skill_add_drawer_open {
                                            this.skill_prompt.skill_record_open = false;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("new-skill-btn")
                                    .primary()
                                    .small()
                                    .child(t.skills_new_btn)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.skill_prompt.skills_tab = 0;
                                        this.open_new_skill_editor(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("skills-back-to-chat")
                                    .ghost()
                                    .small()
                                    .icon(Glyph::X)
                                    .tooltip(self.tr("返回会话", "Back to thread"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.return_to_active_chat(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(self.render_skills_workspace_recommender_and_mcp_cache(c, cx))
            // Collapsible "+ Add / Record" Drawer
            .when(
                self.skill_prompt.skill_add_drawer_open || self.skill_prompt.skill_record_open,
                |col| {
                    let recorded = cnx_runtime::extract_steps_from_session(&self.session);
                    col.child(
                        div()
                            .p_4()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap_3()
                            .when_some(self.skill_prompt.inputs.as_ref(), |drawer, sp_inputs| {
                                drawer
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .font_semibold()
                                                    .child(self.tr(
                                                        "从 GitHub URL 或本地目录导入技能",
                                                        "Import Skill from GitHub URL or Local Folder",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .child(Input::new(
                                                                &sp_inputs.skill_github_input,
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("install-gh-skill-btn")
                                                            .secondary()
                                                            .small()
                                                            .child(t.skills_github_install_btn)
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.install_skill_from_github_input(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("install-local-skill-btn")
                                                            .secondary()
                                                            .small()
                                                            .child(self.tr(
                                                                "导入本地技能",
                                                                "Import Local",
                                                            ))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.import_local_skills_folder(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .font_semibold()
                                                    .child(self.tr(
                                                        "扫描 GitHub 仓库发现 SKILL.md",
                                                        "Scan GitHub Repo for SKILL.md",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(6.))
                                                    .child(
                                                        div().flex_1().child(Input::new(
                                                            &sp_inputs.github_skill_repo_input,
                                                        )),
                                                    )
                                                    .child(
                                                        Button::new("scan-gh-skills-repo-btn")
                                                            .secondary()
                                                            .small()
                                                            .disabled(
                                                                self.skill_prompt.github_skill_busy,
                                                            )
                                                            .child(
                                                                if self
                                                                    .skill_prompt
                                                                    .github_skill_busy
                                                                {
                                                                    self.tr(
                                                                        "扫描中...",
                                                                        "Scanning...",
                                                                    )
                                                                } else {
                                                                    self.tr(
                                                                        "扫描仓库",
                                                                        "Scan Repo",
                                                                    )
                                                                },
                                                            )
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.search_github_skills_action(
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .when(
                                                !self.skill_prompt.github_skill_notice.is_empty(),
                                                |b| {
                                                    b.child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(rgb(c.link))
                                                            .child(
                                                                self.skill_prompt
                                                                    .github_skill_notice
                                                                    .clone(),
                                                            ),
                                                    )
                                                },
                                            )
                                            .when(
                                                !self.skill_prompt.github_skill_results.is_empty(),
                                                |b| {
                                                    b.children(
                                                        self.skill_prompt
                                                            .github_skill_results
                                                            .iter()
                                                            .take(12)
                                                            .enumerate()
                                                            .map(|(idx, entry)| {
                                                                let install_entry = entry.clone();
                                                                div()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .gap(px(6.))
                                                                    .px_2()
                                                                    .py_1()
                                                                    .rounded(px(6.))
                                                                    .bg(rgba(c.card_user_bg))
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .truncate()
                                                                            .text_size(px(12.))
                                                                            .child(format!(
                                                                                "{}  ({})",
                                                                                entry.name,
                                                                                entry.path
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        Button::new(format!(
                                                                            "install-community-skill-{idx}"
                                                                        ))
                                                                        .secondary()
                                                                        .xsmall()
                                                                        .disabled(
                                                                            self.skill_prompt
                                                                                .github_skill_busy,
                                                                        )
                                                                        .child(self.tr(
                                                                            "一键安装",
                                                                            "Install",
                                                                        ))
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                this.install_github_skill_action(
                                                                                    install_entry
                                                                                        .clone(),
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        )),
                                                                    )
                                                            }),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(12.))
                                                            .font_semibold()
                                                            .child(format!(
                                                                "{} ({} {})",
                                                                t.skills_record_title,
                                                                recorded.len(),
                                                                t.skills_record_steps_unit
                                                            )),
                                                    )
                                                    .child({
                                                        let rec_active = self
                                                            .native_ui
                                                            .live_skill_recorder
                                                            .is_recording();
                                                        let rec_steps = self
                                                            .native_ui
                                                            .live_skill_recorder
                                                            .step_count();
                                                        let btn_lbl = if rec_active {
                                                            if is_zh {
                                                                format!(
                                                                    "● 停止桌面录制 ({rec_steps}) 并生成脱敏 SKILL.md"
                                                                )
                                                            } else {
                                                                format!(
                                                                    "● Stop Desktop Record ({rec_steps}) -> SKILL.md"
                                                                )
                                                            }
                                                        } else if is_zh {
                                                            "● 开始非侵入式桌面录制 (Record & Replay)"
                                                                .into()
                                                        } else {
                                                            "● Start Live Desktop Record & Replay"
                                                                .into()
                                                        };
                                                        Button::new("live-desktop-skill-record-btn")
                                                            .small()
                                                            .when(rec_active, |b| b.danger())
                                                            .when(!rec_active, |b| b.secondary())
                                                            .child(btn_lbl)
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.toggle_live_skill_recording_action(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            ))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(6.))
                                                    .child(div().w(px(180.)).child(Input::new(
                                                        &sp_inputs.skill_record_name_input,
                                                    )))
                                                    .child(div().flex_1().child(Input::new(
                                                        &sp_inputs.skill_record_desc_input,
                                                    )))
                                                    .child(
                                                        Button::new("save-recorded-skill-btn")
                                                            .primary()
                                                            .small()
                                                            .child(t.skills_record_save_btn)
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.save_session_as_skill(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .children(recorded.into_iter().take(4).map(|st| {
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .truncate()
                                                    .child(format!("{}. {}", st.index, st.summary))
                                            }))
                                            .when(
                                                !self.skill_prompt.skill_record_notice.is_empty(),
                                                |b| {
                                                    b.child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(rgb(c.accent_green))
                                                            .child(
                                                                self.skill_prompt
                                                                    .skill_record_notice
                                                                    .clone(),
                                                            ),
                                                    )
                                                },
                                            ),
                                    )
                            }),
                    )
                },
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
            .when(self.skill_prompt.skill_editor_open, |col| {
                col.child(
                    div()
                        .p_4()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .font_semibold()
                                .child(t.skills_editor_title),
                        )
                        .when_some(self.skill_prompt.inputs.as_ref(), |modal, sp_inputs| {
                            modal
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .w(px(160.))
                                                .v_flex()
                                                .gap(px(4.))
                                                .child(field_label(t.skills_editor_slug_label))
                                                .child(Input::new(&sp_inputs.skill_slug_input)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .v_flex()
                                                .gap(px(4.))
                                                .child(field_label(t.skills_editor_name_label))
                                                .child(Input::new(&sp_inputs.skill_name_input)),
                                        ),
                                )
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(field_label(t.skills_editor_name_en_label))
                                        .child(Input::new(&sp_inputs.skill_name_en_input)),
                                )
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(field_label(t.skills_editor_desc_label))
                                        .child(Input::new(&sp_inputs.skill_desc_input)),
                                )
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(field_label(t.skills_editor_desc_en_label))
                                        .child(Input::new(&sp_inputs.skill_desc_en_input)),
                                )
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(field_label(t.skills_editor_body_label))
                                        .child(Textarea::new(&sp_inputs.skill_body_input)),
                                )
                        })
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap(px(6.))
                                .child(
                                    Button::new("cancel-skill-edit")
                                        .ghost()
                                        .small()
                                        .child(t.skills_editor_cancel)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.skill_prompt.skill_editor_open = false;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("save-skill-edit")
                                        .primary()
                                        .small()
                                        .child(t.skills_editor_save)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_skill_from_editor(window, cx);
                                        })),
                                ),
                        ),
                )
            })
            // TAB 0: INSTALLED SKILLS
            .when(active_tab == 0, |col| {
                col.when(
                    untranslated_count > 0 && !self.skill_prompt.skill_translate_busy,
                    |col| {
                        col.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(rgba(c.card_border))
                                .bg(rgba(c.card_user_bg))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(self.ui_text(12.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(t.skills_translate_hint),
                                )
                                .child(
                                    Button::new("translate-skills-banner-btn")
                                        .secondary()
                                        .xsmall()
                                        .child(format!(
                                            "{} ({untranslated_count})",
                                            t.skills_translate_btn
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.translate_skills(None, cx);
                                        })),
                                ),
                        )
                    },
                )
                .when_some(self.skill_prompt.inputs.as_ref(), |col, sp_inputs| {
                    col.child(Input::new(&sp_inputs.skill_search_input))
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .h_flex()
                        .flex_wrap()
                        .gap_2()
                        .children(
                            [
                                (None, t.skills_cat_all),
                                (Some(SkillCategory::Office), t.skills_cat_office),
                                (Some(SkillCategory::Scientific), t.skills_cat_scientific),
                                (Some(SkillCategory::Financial), t.skills_cat_financial),
                                (Some(SkillCategory::General), t.skills_cat_core),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(index, (category, label))| {
                                action(format!("category-{index}"), label, Glyph::File)
                                    .selected(self.skill_category == category)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.skill_category = category;
                                        cx.notify();
                                    }))
                            }),
                        ),
                )
                .when(!disk_skills.is_empty(), |col| {
                    col.child(
                        div()
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_medium()
                                    .child(format!(
                                        "{} ({})",
                                        t.skills_disk_section,
                                        disk_skills.len()
                                    )),
                            )
                            .child(skills_list_surface(c).children(
                                disk_skills.iter().enumerate().map(|(idx, entry)| {
                                    let entry_edit = entry.clone();
                                    let del_path = entry.file_path.clone();
                                    let disk_name = entry.localized_name(is_zh).to_string();
                                    let disk_desc = entry.localized_description(is_zh).to_string();
                                    let scope_label = match entry.scope {
                                        cnx_runtime::skills::DiskSkillScope::Global => {
                                            t.skills_source_global
                                        }
                                        cnx_runtime::skills::DiskSkillScope::Workspace => {
                                            t.skills_source_workspace
                                        }
                                    };
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .px_4()
                                        .py_2()
                                        .when(idx > 0, |row| {
                                            row.border_t_1().border_color(rgba(c.settings_border))
                                        })
                                        .child(
                                            div()
                                                .v_flex()
                                                .min_w_0()
                                                .flex_1()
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
                                                                .text_size(self.ui_text(13.))
                                                                .font_medium()
                                                                .child(disk_name),
                                                        )
                                                        .child(source_pill(scope_label)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .truncate()
                                                        .child(disk_desc),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtlest))
                                                        .truncate()
                                                        .child(
                                                            entry.file_path.display().to_string(),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap(px(4.))
                                                .child(
                                                    Button::new(format!("disk-skill-edit-{idx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(t.skills_edit)
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.open_edit_disk_skill(
                                                                    entry_edit.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new(format!("disk-skill-del-{idx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(Icon::new(Glyph::Trash).size(px(13.)))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.delete_disk_skill_entry(
                                                                    del_path.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                }),
                            )),
                    )
                })
                .when(skills.is_empty(), |view| {
                    view.child(div().child(t.skills_empty_match))
                })
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .h(px(28.))
                        .gap(px(6.))
                        .child(div().font_medium().child(t.skills_all_section))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(skills.len().to_string()),
                        ),
                )
                .child(
                    skills_list_surface(c).children(skills.into_iter().enumerate().map(
                        |(index, skill)| {
                            let name = skill.localized_name(is_zh).to_string();
                            let description = skill.localized_description(is_zh).to_string();
                            let source_badge = self.skill_source_label(skill);
                            let needs_translate = skill.needs_localization();
                            let attached =
                                self.active_draft_skills().iter().any(|id| id == &skill.id);
                            let skill_id = skill.id.clone();
                            let translate_id = skill.id.clone();
                            let detail = skill.clone();
                            div()
                                .id(format!("skill-row-{}", skill.id))
                                .h_flex()
                                .items_center()
                                .min_w_0()
                                .gap_3()
                                .px_4()
                                .py_3()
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
                                    Button::new(format!("skill-details-{}", skill.id))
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
                                                                .text_size(px(14.))
                                                                .font_medium()
                                                                .child(name),
                                                        )
                                                        .child(source_pill(source_badge)),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(description),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_skill_detail(&detail, window, cx);
                                        })),
                                )
                                .when(needs_translate, |row| {
                                    row.child(
                                        Button::new(format!("translate-skill-{}", skill.id))
                                            .ghost()
                                            .xsmall()
                                            .disabled(self.skill_prompt.skill_translate_busy)
                                            .child(t.skills_translate_single)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.translate_skills(
                                                    Some(translate_id.clone()),
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                                .child({
                                    let enabled =
                                        !self.skill_prompt.disabled_skills.contains(&skill.id);
                                    let toggle_id = skill.id.clone();
                                    Button::new(format!("toggle-skill-enabled-{}", skill.id))
                                        .ghost()
                                        .xsmall()
                                        .selected(enabled)
                                        .child(if enabled {
                                            t.skills_enabled
                                        } else {
                                            t.skills_disabled
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_skill_enabled(&toggle_id, cx);
                                        }))
                                })
                                .child(
                                    action(
                                        format!("use-{}", skill.id),
                                        if attached {
                                            t.skills_added
                                        } else {
                                            t.skills_use_in_task
                                        },
                                        if attached { Glyph::Check } else { Glyph::Plus },
                                    )
                                    .selected(attached)
                                    .disabled(self.is_executing)
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            if attached {
                                                this.detach_draft_skill(&skill_id, cx);
                                            } else {
                                                this.attach_draft_skill(
                                                    skill_id.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        },
                                    )),
                                )
                        },
                    )),
                )
            })
            // TAB 1: MARKETPLACE
            .when(active_tab == 1, |col| {
                col.child(self.skills_marketplace_card(c, cx))
            })
            // TAB 2: MCP & PLUGINS ECOSYSTEM
            .when(active_tab == 2, |col| {
                col.child(self.skills_mcp_and_plugins_view(c, cx))
            })
            .into_any_element()
    }

    fn skills_marketplace_card(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        let is_zh = self.language == Language::Chinese;
        let source_pill = |label: &'static str| {
            div()
                .flex_shrink_0()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(6.))
                .bg(rgba(c.card_user_bg))
                .text_size(px(10.))
                .text_color(rgba(c.foreground_subtle))
                .child(label)
        };
        let market_q = self
            .sync_remote
            .inputs
            .as_ref()
            .map(|sr| {
                sr.marketplace_search_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_lowercase()
            })
            .unwrap_or_default();
        let market_kind = self.sync_remote.marketplace_kind_filter;
        let (market_indices, existing_mcp_ids, existing_prompt_names, existing_ws_skill_slugs) =
            if let Some(idx) = self.sync_remote.marketplace_index.as_ref() {
                let sig = {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    idx.items.as_ptr().hash(&mut hasher);
                    idx.items.len().hash(&mut hasher);
                    idx.items.first().map(|i| &i.id).hash(&mut hasher);
                    idx.items.last().map(|i| &i.id).hash(&mut hasher);
                    market_kind.map(|k| k as u8).hash(&mut hasher);
                    market_q.hash(&mut hasher);
                    self.preferences.mcp_servers.len().hash(&mut hasher);
                    for s in &self.preferences.mcp_servers {
                        s.id.hash(&mut hasher);
                    }
                    self.skill_prompt.custom_prompts.len().hash(&mut hasher);
                    for p in &self.skill_prompt.custom_prompts {
                        p.name.hash(&mut hasher);
                    }
                    let all_skills = self.skill_registry.all();
                    all_skills.len().hash(&mut hasher);
                    for s in all_skills {
                        s.id.hash(&mut hasher);
                    }
                    #[cfg(feature = "codex-harness")]
                    self.native_ui
                        .codex_engine_status
                        .installed
                        .hash(&mut hasher);
                    hasher.finish()
                };
                let cached = self
                    .caches
                    .marketplace_view_cache
                    .borrow()
                    .as_ref()
                    .and_then(|(csig, idxs, mcps, prompts, ws_skills)| {
                        (*csig == sig).then(|| {
                            (
                                Arc::clone(idxs),
                                Arc::clone(mcps),
                                Arc::clone(prompts),
                                Arc::clone(ws_skills),
                            )
                        })
                    });
                if let Some(hit) = cached {
                    hit
                } else {
                    let mcps: Arc<HashSet<String>> = Arc::new(
                        self.preferences
                            .mcp_servers
                            .iter()
                            .map(|s| s.id.clone())
                            .collect(),
                    );
                    let prompts: Arc<HashSet<String>> = Arc::new(
                        self.skill_prompt
                            .custom_prompts
                            .iter()
                            .map(|p| p.name.clone())
                            .collect(),
                    );
                    let ws_skills: Arc<HashSet<String>> = Arc::new(
                        self.skill_registry
                            .all()
                            .iter()
                            .filter_map(|s| s.id.strip_prefix("workspace-").map(str::to_string))
                            .collect(),
                    );
                    let idxs: Arc<Vec<usize>> = Arc::new(
                        idx.items
                            .iter()
                            .enumerate()
                            .filter(|(_, item)| market_kind.is_none_or(|k| item.kind == k))
                            .filter(|(_, item)| {
                                market_q.is_empty()
                                    || contains_ignore_case(&item.id, &market_q)
                                    || contains_ignore_case(&item.name, &market_q)
                                    || contains_ignore_case(&item.name_zh, &market_q)
                                    || contains_ignore_case(&item.name_en, &market_q)
                                    || contains_ignore_case(&item.description_zh, &market_q)
                                    || contains_ignore_case(&item.description_en, &market_q)
                                    || item
                                        .tags
                                        .iter()
                                        .any(|tag| contains_ignore_case(tag, &market_q))
                            })
                            .map(|(i, _)| i)
                            .collect(),
                    );
                    *self.caches.marketplace_view_cache.borrow_mut() = Some((
                        sig,
                        Arc::clone(&idxs),
                        Arc::clone(&mcps),
                        Arc::clone(&prompts),
                        Arc::clone(&ws_skills),
                    ));
                    (idxs, mcps, prompts, ws_skills)
                }
            } else {
                (
                    Arc::new(Vec::new()),
                    Arc::new(HashSet::new()),
                    Arc::new(HashSet::new()),
                    Arc::new(HashSet::new()),
                )
            };
        let kind_tabs = [
            (None, t.market_kind_all),
            (
                Some(cnx_runtime::marketplace::MarketplaceItemKind::Skill),
                t.market_kind_skill,
            ),
            (
                Some(cnx_runtime::marketplace::MarketplaceItemKind::Mcp),
                t.market_kind_mcp,
            ),
            (
                Some(cnx_runtime::marketplace::MarketplaceItemKind::Plugin),
                t.market_kind_plugin,
            ),
            (
                Some(cnx_runtime::marketplace::MarketplaceItemKind::Agent),
                t.market_kind_agent,
            ),
            (
                Some(cnx_runtime::marketplace::MarketplaceItemKind::Prompt),
                t.market_kind_prompt,
            ),
        ];

        div()
            .p_4()
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .v_flex()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child(t.market_section_title),
                    )
                    .child(
                        Button::new("marketplace-refresh-btn")
                            .secondary()
                            .small()
                            .disabled(self.sync_remote.marketplace_loading)
                            .child(if self.sync_remote.marketplace_loading {
                                t.market_refreshing_btn
                            } else {
                                t.market_refresh_btn
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_remote_marketplace(cx);
                            })),
                    ),
            )
            .when_some(self.sync_remote.inputs.as_ref(), |col, sr_inputs| {
                col.child(
                    div()
                        .h_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&sr_inputs.marketplace_repo_input)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&sr_inputs.marketplace_search_input)),
                        ),
                )
            })
            .child(
                div().h_flex().flex_wrap().gap(px(4.)).children(
                    kind_tabs
                        .into_iter()
                        .enumerate()
                        .map(|(idx, (kind, label))| {
                            Button::new(format!("market-kind-{idx}"))
                                .ghost()
                                .xsmall()
                                .selected(market_kind == kind)
                                .child(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.sync_remote.marketplace_kind_filter = kind;
                                    cx.notify();
                                }))
                        }),
                ),
            )
            .when(!self.sync_remote.marketplace_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(self.sync_remote.marketplace_notice.clone()),
                )
            })
            .when(self.sync_remote.marketplace_index.is_none(), |col| {
                col.child(
                    div()
                        .text_size(self.ui_text(12.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(t.market_empty_hint),
                )
            })
            .when_some(
                self.sync_remote
                    .marketplace_index
                    .as_ref()
                    .filter(|_| !market_indices.is_empty()),
                |col, idx| {
                    col.child(
                        div().h_flex().flex_wrap().gap(px(8.)).children(
                            market_indices
                                .iter()
                                .filter_map(|&m_idx| idx.items.get(m_idx))
                                .map(|item| {
                                    let iid = item.id.clone();
                                    let iname = item.localized_name(is_zh).to_string();
                                    let idesc = item.localized_description(is_zh).to_string();
                                    let icat = item.localized_category(is_zh).to_string();
                                    let kind_lbl = match item.kind {
                                        cnx_runtime::marketplace::MarketplaceItemKind::Skill => {
                                            t.market_kind_skill
                                        }
                                        cnx_runtime::marketplace::MarketplaceItemKind::Mcp => {
                                            t.market_kind_mcp
                                        }
                                        cnx_runtime::marketplace::MarketplaceItemKind::Plugin => {
                                            t.market_kind_plugin
                                        }
                                        cnx_runtime::marketplace::MarketplaceItemKind::Agent => {
                                            t.market_kind_agent
                                        }
                                        cnx_runtime::marketplace::MarketplaceItemKind::Prompt => {
                                            t.market_kind_prompt
                                        }
                                    };
                                    #[cfg(feature = "codex-harness")]
                                    let is_codex_engine_installed = item.id
                                        == cnx_runtime::CODEX_ENGINE_MARKETPLACE_ID
                                        && self.native_ui.codex_engine_status.installed;
                                    #[cfg(not(feature = "codex-harness"))]
                                    let is_codex_engine_installed = false;
                                    let installed = if is_codex_engine_installed {
                                        true
                                    } else {
                                        match item.kind {
                                            cnx_runtime::marketplace::MarketplaceItemKind::Mcp => {
                                                existing_mcp_ids.contains(item.id.as_str())
                                            }
                                            cnx_runtime::marketplace::MarketplaceItemKind::Prompt => {
                                                existing_prompt_names.contains(item.id.as_str())
                                            }
                                            cnx_runtime::marketplace::MarketplaceItemKind::Skill => {
                                                existing_ws_skill_slugs.contains(item.id.as_str())
                                            }
                                            _ => false,
                                        }
                                    };
                                    let installing = self
                                        .sync_remote
                                        .marketplace_installing_id
                                        .as_deref()
                                        .is_some_and(|id| id == iid);
                                    let item_install = item.clone();
                                    div()
                                        .w(px(280.))
                                        .p(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .bg(rgba(c.card_user_bg))
                                        .v_flex()
                                        .justify_between()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .v_flex()
                                                .gap(px(3.))
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(4.))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(self.ui_text(12.))
                                                                .font_semibold()
                                                                .child(iname),
                                                        )
                                                        .child(source_pill(kind_lbl)),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .line_height(px(16.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(idesc),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(rgba(c.foreground_subtlest))
                                                        .truncate()
                                                        .child(if icat.is_empty() {
                                                            format!("v{}", item.version)
                                                        } else {
                                                            format!("{icat} · v{}", item.version)
                                                        }),
                                                )
                                                .child(
                                                    Button::new(format!("market-install-{iid}"))
                                                        .secondary()
                                                        .xsmall()
                                                        .selected(installed)
                                                        .disabled(
                                                            self.sync_remote
                                                                .marketplace_installing_id
                                                                .is_some(),
                                                        )
                                                        .child(if installing {
                                                            "..."
                                                        } else if installed {
                                                            t.market_installed_btn
                                                        } else {
                                                            t.market_install_btn
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.install_marketplace_item(
                                                                    item_install.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                }),
                        ),
                    )
                },
            )
            .into_any_element()
    }

    fn skills_mcp_and_plugins_view(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        div()
            .v_flex()
            .gap_4()
            // MCP Servers Section
            .child(
                div()
                    .p_4()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .v_flex()
                    .gap_3()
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
                                            .text_size(self.ui_text(13.5))
                                            .font_semibold()
                                            .child(format!(
                                                "{} ({})",
                                                self.tr("MCP 服务", "MCP Servers"),
                                                self.preferences.mcp_servers.len()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr(
                                                "直接启停已配置 MCP 服务，或从 ~/.codex 一键同步外部服务配置。",
                                                "Toggle configured MCP servers or sync servers directly from ~/.codex.",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("skills-sync-codex-mcp")
                                            .secondary()
                                            .small()
                                            .child(self.tr("从 ~/.codex 同步 MCP", "Sync ~/.codex MCP"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_codex_mcp_servers(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("skills-open-mcp-settings")
                                            .ghost()
                                            .small()
                                            .child(self.tr("高级配置 & 调试台", "Inspector & Config"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_ui.show_settings = true;
                                                this.settings_ui.settings_section =
                                                    SettingsSection::AgentCapabilities;
                                                this.settings_ui.extensions_tab = 0;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when(!self.mcp_ui.mcp_notice.is_empty(), |card| {
                        card.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(c.link))
                                .child(self.mcp_ui.mcp_notice.clone()),
                        )
                    })
                    .when(self.preferences.mcp_servers.is_empty(), |card| {
                        card.child(
                            div()
                                .py_4()
                                .text_size(px(12.5))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr(
                                    "尚未添加 MCP 服务。可在「插件与技能市场」一键安装或从 ~/.codex 同步。",
                                    "No MCP servers configured yet. Install from Marketplace or sync from ~/.codex.",
                                )),
                        )
                    })
                    .children(self.preferences.mcp_servers.iter().enumerate().map(
                        |(idx, srv)| {
                            let sid = srv.id.clone();
                            let srv_cfg = srv.clone();
                            let enabled = srv.enabled;
                            let target = if !srv.url.trim().is_empty() {
                                srv.url.clone()
                            } else {
                                format!("{} {}", srv.command, srv.args.join(" "))
                                    .trim()
                                    .to_string()
                            };
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .rounded(px(8.))
                                .bg(rgba(c.card_user_bg))
                                .child(
                                    div()
                                        .v_flex()
                                        .min_w_0()
                                        .flex_1()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .size(px(7.))
                                                        .rounded_full()
                                                        .bg(if enabled {
                                                            rgb(c.accent_green)
                                                        } else {
                                                            rgba(c.foreground_subtlest)
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .font_medium()
                                                        .text_size(self.ui_text(13.))
                                                        .truncate()
                                                        .child(srv.name.clone()),
                                                ),
                                        )
                                        .when(!target.is_empty(), |col| {
                                            col.child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .truncate()
                                                    .child(target),
                                            )
                                        }),
                                )
                                .child(
                                    Button::new(format!("skills-mcp-toggle-{idx}"))
                                        .secondary()
                                        .xsmall()
                                        .selected(enabled)
                                        .child(if enabled {
                                            self.tr("已启用", "Enabled")
                                        } else {
                                            self.tr("启用", "Enable")
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if enabled {
                                                this.disconnect_mcp_server(&sid, cx);
                                            } else {
                                                this.mount_mcp_preset(srv_cfg.clone(), cx);
                                            }
                                        })),
                                )
                        },
                    )),
            )
            // Codex Plugins Section
            .child(
                div()
                    .p_4()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .v_flex()
                    .gap_3()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.5))
                                    .font_semibold()
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("已发现 Codex 插件包", "Discovered Codex Plugins"),
                                        self.codex_eco
                                            .codex_plugins
                                            .as_ref()
                                            .map(|s| s.plugins.len())
                                            .unwrap_or(0)
                                    )),
                            )
                            .child(
                                Button::new("skills-open-plugins-settings")
                                    .ghost()
                                    .small()
                                    .child(self.tr("管理插件源", "Manage Sources"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_ui.show_settings = true;
                                        this.settings_ui.settings_section =
                                            SettingsSection::AgentCapabilities;
                                        this.settings_ui.extensions_tab = 2;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(
                        self.codex_eco
                            .codex_plugins
                            .as_ref()
                            .is_none_or(|s| s.plugins.is_empty()),
                        |card| {
                            card.child(
                                div()
                                    .py_3()
                                    .text_size(px(12.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "当前未检测到本地 Codex 插件包。",
                                        "No local Codex plugin bundles detected.",
                                    )),
                            )
                        },
                    )
                    .when_some(self.codex_eco.codex_plugins.as_ref(), |card, snap| {
                        card.children(snap.plugins.iter().enumerate().map(|(idx, plugin)| {
                            let pid = plugin.id.clone();
                            let is_enabled = snap.is_plugin_effectively_enabled(
                                plugin,
                                &self.preferences.codex_plugin_overrides,
                            );
                            let summary = format!(
                                "{} · v{} · {} Skills · {} MCP · {} Hooks",
                                plugin.id,
                                plugin.version,
                                plugin.skills.len(),
                                plugin.mcp_servers.len(),
                                plugin.hooks.len()
                            );
                            let title = if plugin.name.trim().is_empty() {
                                plugin.id.clone()
                            } else {
                                plugin.name.clone()
                            };
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .rounded(px(8.))
                                .bg(rgba(c.card_user_bg))
                                .child(
                                    div()
                                        .v_flex()
                                        .min_w_0()
                                        .flex_1()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .font_medium()
                                                .text_size(self.ui_text(13.))
                                                .truncate()
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .truncate()
                                                .child(
                                                    if plugin.manifest.description.trim().is_empty()
                                                    {
                                                        summary
                                                    } else if is_zh {
                                                        format!(
                                                            "{} · {}",
                                                            summary, plugin.manifest.description
                                                        )
                                                    } else {
                                                        format!(
                                                            "{} — {}",
                                                            plugin.manifest.description, summary
                                                        )
                                                    },
                                                ),
                                        ),
                                )
                                .child(
                                    Button::new(format!("skills-plugin-toggle-{idx}"))
                                        .secondary()
                                        .xsmall()
                                        .selected(is_enabled)
                                        .child(if is_enabled {
                                            self.tr("已启用", "Enabled")
                                        } else {
                                            self.tr("已停用", "Disabled")
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_codex_plugin(&pid, cx);
                                        })),
                                )
                        }))
                    }),
            )
            .into_any_element()
    }

    pub(crate) fn open_skill_detail(
        &self,
        skill: &cnx_runtime::skills::Skill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = self.t();
        let chinese = self.language == Language::Chinese;
        let name = skill.localized_name(chinese).to_string();
        let description = skill.localized_description(chinese).to_string();
        let instructions = skill.localized_instructions(chinese);
        let examples = skill.cli_examples.clone();
        let id = skill.id.clone();
        let source_badge = self.skill_source_label(skill);
        let source_detail = if let Some(plugin_id) = &skill.plugin_id {
            format!("{source_badge} · {plugin_id}")
        } else if let Some(path) = &skill.source_path {
            format!("{source_badge} · {}", path.display())
        } else {
            source_badge.to_string()
        };
        let source_label = t.skills_detail_source;
        let description_label = t.skills_detail_description;
        let instructions_label = t.skills_detail_instructions;
        let examples_label = t.skills_detail_examples;
        let max_content_height =
            (crate::window_geometry::effective_viewport_size(window).height * 0.8).min(px(640.))
                - px(2.);
        let theme = Theme::global(cx);
        let border = theme.colors.border;
        let subtle = theme.colors.muted_foreground;
        window.open_dialog(cx, move |dialog, window, _| {
            dialog
                .width(
                    (crate::window_geometry::effective_viewport_size(window).width - px(32.))
                        .min(px(576.)),
                )
                .p_0()
                .close_button(true)
                .keyboard(true)
                .content({
                    let name = name.clone();
                    let description = description.clone();
                    let instructions = instructions.clone();
                    let examples = examples.clone();
                    let id = id.clone();
                    let source_detail = source_detail.clone();
                    move |content, _, _| {
                        content
                            .max_h(max_content_height)
                            .min_h_0()
                            .gap_0()
                            .p_0()
                            .overflow_hidden()
                            .child(
                                gpui_kit::component::dialog::DialogTitle::new()
                                    .flex_shrink_0()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.))
                                    .pt(px(16.))
                                    .pb(px(12.))
                                    .border_b_1()
                                    .border_color(border)
                                    .text_size(px(16.))
                                    .line_height(px(24.))
                                    .font_semibold()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .pr(px(32.))
                                            .truncate()
                                            .child(name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .id(format!("skill-detail-{id}"))
                                    .w_full()
                                    .flex_1()
                                    .min_h_0()
                                    .v_flex()
                                    .px(px(16.))
                                    .py(px(20.))
                                    .gap_4()
                                    .overflow_y_scroll()
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_medium()
                                                    .text_color(subtle)
                                                    .child(source_label),
                                            )
                                            .child(
                                                div().text_size(px(12.)).text_color(subtle).child(
                                                    gpui_kit::base::SelectableText::new(
                                                        format!("skill-source-{id}"),
                                                        source_detail.clone(),
                                                    ),
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .line_height(px(20.))
                                                    .font_medium()
                                                    .child(description_label),
                                            )
                                            .child(
                                                div()
                                                    .id(format!("skill-description-scroll-{id}"))
                                                    .max_h(px(160.))
                                                    .overflow_y_scroll()
                                                    .text_size(px(14.))
                                                    .line_height(px(22.75))
                                                    .text_color(subtle)
                                                    .child(gpui_kit::base::SelectableText::new(
                                                        format!("skill-description-{id}"),
                                                        description.clone(),
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .line_height(px(20.))
                                                    .font_medium()
                                                    .child(instructions_label),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .line_height(px(20.))
                                                    .child(gpui_kit::base::SelectableText::new(
                                                        format!("skill-instructions-{id}"),
                                                        instructions.clone(),
                                                    )),
                                            ),
                                    )
                                    .when(!examples.is_empty(), |body| {
                                        body.child(
                                            div()
                                                .v_flex()
                                                .gap_3()
                                                .child(
                                                    div()
                                                        .text_size(px(14.))
                                                        .line_height(px(20.))
                                                        .font_medium()
                                                        .child(examples_label),
                                                )
                                                .children(examples.iter().enumerate().map(
                                                    |(index, example)| {
                                                        let ex_title = example
                                                            .localized_title(chinese)
                                                            .to_string();
                                                        let ex_desc = example
                                                            .localized_description(chinese)
                                                            .to_string();
                                                        div()
                                                            .v_flex()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .text_size(px(14.))
                                                                    .line_height(px(20.))
                                                                    .font_medium()
                                                                    .child(ex_title),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(14.))
                                                                    .line_height(px(20.))
                                                                    .child(
                                                                        gpui_kit::base::SelectableText::new(
                                                                            format!(
                                                                                "skill-example-{id}-{index}"
                                                                            ),
                                                                            example.command.clone(),
                                                                        ),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(14.))
                                                                    .line_height(px(20.))
                                                                    .text_color(subtle)
                                                                    .child(ex_desc),
                                                            )
                                                    },
                                                )),
                                        )
                                    }),
                            )
                    }
                })
        });
    }
}
