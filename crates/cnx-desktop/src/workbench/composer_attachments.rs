use super::*;

fn format_attachment_size(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn wrap_composer_suggestion_overlay(
    id: &'static str,
    panel: gpui::Stateful<Div>,
    cx: &mut Context<PiDesktopApp>,
) -> Div {
    div().w_full().h(px(0.)).relative().child(
        gpui::deferred(
            gpui::anchored()
                .anchor(Anchor::BottomLeft)
                .snap_to_window_with_margin(px(12.))
                .offset(point(px(0.), px(0.)))
                .child(
                    // Bridge the 6px visual gap above the composer shell so moving the
                    // pointer into the popup never triggers an intermediate hover-leave (#423).
                    div()
                        .id(SharedString::from(format!("{id}-hover-bridge")))
                        .pb(px(6.))
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            if this.aux_ui.composer_popup_hovered != *hovered {
                                this.aux_ui.composer_popup_hovered = *hovered;
                                this.sync_composer_pointer_dismissal();
                                cx.notify();
                            }
                        }))
                        .child(panel.id(id).w(px(468.)).max_h(px(268.)).overflow_y_scroll()),
                ),
        )
        .with_priority(4),
    )
}

impl PiDesktopApp {
    /// Recomputes suggestion dismissal from the pointer being inside the
    /// composer shell or its suggestion popup (#423).
    pub(super) fn sync_composer_pointer_dismissal(&mut self) {
        let inside = self.aux_ui.composer_shell_hovered || self.aux_ui.composer_popup_hovered;
        self.aux_ui.composer_suggestions_dismissed = !inside;
    }

    pub(super) fn append_composer_suggestions_and_header(
        &self,
        col: Div,
        empty: bool,
        draft_text: &str,
        popup_data: Option<&Arc<ComposerPopupData>>,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        col.when(
            popup_data.as_ref().is_some_and(|p| {
                !p.slash_suggestions.is_empty()
                    || !p.custom_slash_suggestions.is_empty()
                    || !p.mcp_slash_suggestions.is_empty()
            }),
            |col| {
                let popup = popup_data.as_ref().expect("checked");
                let is_zh = self.language == Language::Chinese;
                col.child(wrap_composer_suggestion_overlay(
                    "slash-command-suggestions",
                    div()
                        .id("slash-command-suggestions-inner")
                        .p(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgb(c.panel_bg))
                        .shadow_md()
                        .v_flex()
                        .gap(px(2.))
                        .children(popup.slash_suggestions.iter().map(|spec| {
                            let insert_cmd = format!("/{} ", spec.name);
                            let summary = if is_zh {
                                spec.summary_zh
                            } else {
                                spec.summary_en
                            };
                            Button::new(format!("slash-opt-{}", spec.name))
                                .ghost()
                                .small()
                                .h_auto()
                                .w_full()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .justify_start()
                                .child(
                                    div()
                                        .w_full()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_medium()
                                                .text_size(self.ui_text(13.))
                                                .text_color(rgb(c.text_primary))
                                                .child(format!("/{}", spec.name)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(self.ui_text(12.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(summary),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(self.ui_text(11.))
                                                .text_color(rgba(c.foreground_subtlest))
                                                .child(spec.usage),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.input_state.update(cx, |input, cx| {
                                        input.set_value(insert_cmd.clone(), window, cx);
                                        input.focus(window, cx);
                                    });
                                    this.draft_state
                                        .drafts
                                        .insert(this.session.id.clone(), insert_cmd.clone());
                                    cx.notify();
                                }))
                        }))
                        .children(popup.custom_slash_suggestions.iter().map(|tmpl| {
                            let insert_cmd = format!("/{} ", tmpl.name);
                            let tmpl_desc = tmpl.localized_description(is_zh).to_string();
                            Button::new(format!("cslash-opt-{}", tmpl.name))
                                .ghost()
                                .small()
                                .h_auto()
                                .w_full()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .justify_start()
                                .child(
                                    div()
                                        .w_full()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_medium()
                                                .text_size(self.ui_text(13.))
                                                .text_color(rgb(c.link))
                                                .child(format!("/{}", tmpl.name)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(self.ui_text(12.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(tmpl_desc),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.input_state.update(cx, |input, cx| {
                                        input.set_value(insert_cmd.clone(), window, cx);
                                        input.focus(window, cx);
                                    });
                                    this.draft_state
                                        .drafts
                                        .insert(this.session.id.clone(), insert_cmd.clone());
                                    cx.notify();
                                }))
                        }))
                        .children(popup.mcp_slash_suggestions.iter().map(
                            |(srv_id, srv_name, p)| {
                                let srv_name = srv_name.clone();
                                let cmd = format!("mcp:{srv_id}:{}", p.name);
                                let insert_cmd = format!("/{cmd} ");
                                let arg_hint: String = p
                                    .arguments
                                    .iter()
                                    .map(|a| {
                                        if a.required {
                                            format!("{}*=...", a.name)
                                        } else {
                                            format!("[{}=...]", a.name)
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                let desc_text = if p.description.trim().is_empty() {
                                    if arg_hint.is_empty() {
                                        p.name.clone()
                                    } else {
                                        arg_hint
                                    }
                                } else if arg_hint.is_empty() {
                                    p.description.clone()
                                } else {
                                    format!("{} · {}", p.description, arg_hint)
                                };
                                Button::new(format!("mcpslash-opt-{cmd}"))
                                    .ghost()
                                    .small()
                                    .h_auto()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(10.))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .font_medium()
                                                    .text_size(self.ui_text(13.))
                                                    .text_color(rgb(c.link))
                                                    .child(format!("/{cmd}")),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgba(c.shortcut_bg))
                                                    .text_size(px(10.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(format!("MCP · {srv_name}")),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(desc_text),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(insert_cmd.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                        this.draft_state
                                            .drafts
                                            .insert(this.session.id.clone(), insert_cmd.clone());
                                        cx.notify();
                                    }))
                            },
                        )),
                    cx,
                ))
            },
        )
        .when(
            popup_data
                .as_ref()
                .is_some_and(|p| !p.skill_suggestions.is_empty()),
            |col| {
                let popup = popup_data.as_ref().expect("checked");
                let is_zh = self.language == Language::Chinese;
                let token_start = popup.skill_mention_token.unwrap_or(0);
                let cleaned_draft = mentions::strip_active_mention(draft_text, token_start);
                col.child(wrap_composer_suggestion_overlay(
                    "skill-mention-suggestions",
                    div()
                        .id("skill-mention-suggestions-inner")
                        .p(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgb(c.panel_bg))
                        .shadow_md()
                        .v_flex()
                        .gap(px(2.))
                        .children(popup.skill_suggestions.iter().map(|skill| {
                            let skill_id = skill.id.clone();
                            let name = skill.localized_name(is_zh).to_string();
                            let desc = skill.localized_description(is_zh).to_string();
                            let next_text = cleaned_draft.clone();
                            Button::new(format!("skill-mention-opt-{}", skill.id))
                                .ghost()
                                .small()
                                .h_auto()
                                .w_full()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .justify_start()
                                .child(
                                    div()
                                        .w_full()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .min_w_0()
                                        .child(
                                            Icon::new(Glyph::WandSparkles)
                                                .size(px(14.))
                                                .flex_shrink_0()
                                                .text_color(rgba(c.foreground_subtle)),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_medium()
                                                .text_size(self.ui_text(13.))
                                                .text_color(rgb(c.text_primary))
                                                .child(format!("${}", skill.id)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(self.ui_text(12.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(format!("{name} · {desc}")),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.input_state.update(cx, |input, cx| {
                                        input.set_value(next_text.clone(), window, cx);
                                        input.focus(window, cx);
                                    });
                                    this.draft_state
                                        .drafts
                                        .insert(this.session.id.clone(), next_text.clone());
                                    this.attach_draft_skill_inline(skill_id.clone(), cx);
                                }))
                        })),
                    cx,
                ))
            },
        )
        .when(
            popup_data.as_ref().is_some_and(|p| {
                !p.virtual_mention_suggestions.is_empty()
                    || !p.dynamic_at_suggestions.is_empty()
                    || !p.file_suggestions.is_empty()
            }),
            |col| {
                let popup = popup_data.as_ref().expect("checked");
                let token_start = popup.file_mention_token.unwrap_or(0);
                let cleaned_draft = mentions::strip_active_mention(draft_text, token_start);
                let is_zh = self.language == Language::Chinese;
                let is_dark_popup = Theme::global(cx).is_dark();
                col.child(wrap_composer_suggestion_overlay(
                    "file-mention-suggestions",
                    div()
                        .id("file-mention-suggestions-inner")
                        .p(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgb(c.panel_bg))
                        .shadow_md()
                        .v_flex()
                        .gap(px(2.))
                        .children(popup.virtual_mention_suggestions.iter().enumerate().map(
                            |(vidx, spec)| {
                                let next_text = if cleaned_draft.is_empty() {
                                    format!("{} ", spec.token)
                                } else {
                                    format!("{cleaned_draft}{} ", spec.token)
                                };
                                let lbl = if is_zh { spec.label_zh } else { spec.label_en };
                                let desc = if is_zh { spec.desc_zh } else { spec.desc_en };
                                Button::new(format!("v-mention-opt-{vidx}"))
                                    .ghost()
                                    .small()
                                    .h_auto()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .min_w_0()
                                            .child(
                                                Icon::new(Glyph::Sparkles)
                                                    .size(px(14.))
                                                    .flex_shrink_0()
                                                    .text_color(rgb(c.link)),
                                            )
                                            .child(
                                                div()
                                                    .font_medium()
                                                    .text_size(self.ui_text(13.))
                                                    .child(lbl),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(desc),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(next_text.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                        this.draft_state
                                            .drafts
                                            .insert(this.session.id.clone(), next_text.clone());
                                        cx.notify();
                                    }))
                            },
                        ))
                        .children(popup.dynamic_at_suggestions.iter().enumerate().map(
                            |(didx, (tok, desc))| {
                                let tok = tok.clone();
                                let desc = desc.clone();
                                let next_text = if cleaned_draft.is_empty() {
                                    format!("{tok} ")
                                } else {
                                    format!("{cleaned_draft}{tok} ")
                                };
                                Button::new(format!("dyn-mention-opt-{didx}"))
                                    .ghost()
                                    .small()
                                    .h_auto()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .min_w_0()
                                            .child(
                                                Icon::new(Glyph::Sparkles)
                                                    .size(px(14.))
                                                    .flex_shrink_0()
                                                    .text_color(rgb(c.accent_green)),
                                            )
                                            .child(
                                                div()
                                                    .font_medium()
                                                    .text_size(self.ui_text(13.))
                                                    .child(tok),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(desc),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(next_text.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                        this.draft_state
                                            .drafts
                                            .insert(this.session.id.clone(), next_text.clone());
                                        cx.notify();
                                    }))
                            },
                        ))
                        .children(popup.file_suggestions.iter().enumerate().map(
                            |(idx, rel_path)| {
                                let rel = rel_path.clone();
                                let basename = rel_path
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or(rel_path.as_str())
                                    .to_string();
                                let next_text = cleaned_draft.clone();
                                Button::new(format!("file-mention-opt-{idx}"))
                                    .ghost()
                                    .small()
                                    .h_auto()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .min_w_0()
                                            .child(crate::brand_icons::file_type_icon(
                                                &rel,
                                                14.,
                                                is_dark_popup,
                                            ))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .font_medium()
                                                    .text_size(self.ui_text(13.))
                                                    .text_color(rgb(c.text_primary))
                                                    .child(basename),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(rel.clone()),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(next_text.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                        this.draft_state
                                            .drafts
                                            .insert(this.session.id.clone(), next_text.clone());
                                        this.attach_draft_file(rel.clone(), cx);
                                    }))
                            },
                        )),
                    cx,
                ))
            },
        )
        .rounded(px(16.))
        .when(empty, |card| {
            let standalone = self.is_standalone_active_workspace();
            let ws_label = if standalone {
                self.tr("无项目独立会话", "Standalone Chat").to_string()
            } else {
                projects::project_name(&self.workspace_dir)
            };
            let ws_tooltip = if standalone {
                self.tr(
                    "无项目独立会话（无需绑定本地目录，随时可移入项目）",
                    "Standalone chat without a project folder (can be moved into a project anytime)",
                )
                .to_string()
            } else {
                self.workspace_dir.display().to_string()
            };
            card.bg(if Theme::global(cx).is_dark() {
                rgb(0x222222)
            } else {
                rgba(c.selected)
            })
            .shadow_xs()
            .child(
                composer_context_header()
                    .child(
                        self.project_menu(
                            composer_workspace_button(ws_label, self.ui_text(14.), c)
                                .custom(
                                    ButtonCustomVariant::new(cx)
                                        .color(rgba(0x00000000).into())
                                        .foreground(rgb(c.text_primary).into())
                                        .hover(rgba(c.workflow_node_hover).into())
                                        .active(rgba(c.workflow_node_hover).into()),
                                )
                                .tooltip(ws_tooltip),
                            cx,
                        ),
                    )
                    .child(self.composer_execution_target_button(
                        "composer-exec-target",
                        standalone,
                        false,
                        c,
                        cx,
                    )),
            )
        })
    }

    pub(super) fn composer_execution_target_button(
        &self,
        id: &'static str,
        standalone: bool,
        include_branch: bool,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_target = self.effective_draft_execution_target();
        let font_size = self.ui_text(if include_branch { 13. } else { 13.5 });
        let active_branch = self.review.active_branch.trim().to_string();
        let branch_list: Vec<String> = self.review.branches.iter().take(20).cloned().collect();
        let has_active_wt = self.session.worktree_path.is_some();
        let (icon, label_text, accent_fg) = match active_target {
            crate::ui_state::DraftExecutionTarget::Local => {
                let base = self.tr("本地", "Local");
                let lbl = if include_branch && !standalone && !active_branch.is_empty() {
                    format!("{base} · {active_branch}")
                } else {
                    base.to_string()
                };
                (Glyph::SquareTerminal, lbl, rgba(c.foreground_subtle))
            }
            crate::ui_state::DraftExecutionTarget::Worktree => {
                let lbl = match self.session.worktree_branch.as_deref() {
                    Some(br) if !br.is_empty() => {
                        format!("{} · {br}", self.tr("工作树", "Worktree"))
                    }
                    _ if has_active_wt => {
                        format!("{} · Detached", self.tr("工作树", "Worktree"))
                    }
                    _ => self.tr("工作树", "Worktree").to_string(),
                };
                (Glyph::GitBranch, lbl, rgb(c.link))
            }
            crate::ui_state::DraftExecutionTarget::Cloud => (
                Glyph::ExternalLink,
                self.tr("远程", "Cloud").to_string(),
                rgb(c.link),
            ),
        };
        let app = cx.entity().downgrade();
        let local_lbl = self.tr("本地工作区 (Local)", "Local checkout");
        let wt_lbl = if standalone {
            self.tr(
                "隔离工作树 (Worktree · 需选择 Git 项目)",
                "Isolated Worktree (requires Git project)",
            )
        } else {
            self.tr(
                "隔离工作树 (Worktree · 拷贝 .worktreeinclude)",
                "Isolated Worktree (copies .worktreeinclude)",
            )
        };
        let cloud_lbl = if self.remote_sandbox_plugin_enabled() {
            self.tr("远程容器沙箱 (Cloud)", "Cloud Sandbox")
        } else if self.effective_direct_remote().enabled {
            self.tr("远程主机 (Cloud / SSH)", "Remote Host (Cloud / SSH)")
        } else {
            self.tr("远程环境 (Cloud · 配置…)", "Cloud / Remote (Configure…)")
        };
        let apply_wt_lbl = self.tr("应用工作树改动到主分支", "Apply Worktree to Base");
        let is_detached = self
            .session
            .worktree_branch
            .as_deref()
            .unwrap_or("")
            .is_empty();
        let create_br_lbl = self.tr("在此创建分支 (Create branch here)", "Create branch here");
        let handoff_local_lbl = self.tr(
            "移交改动回本地工作区 (Handoff → Local)",
            "Handoff Changes to Local",
        );
        let can_handoff_to_wt = !self.review.files.is_empty();
        let handoff_wt_lbl = self.tr(
            "移交当前改动到工作树 (Handoff → Worktree)",
            "Handoff Changes to Worktree",
        );
        let restore_sub_lbl = self.tr("恢复归档工作树快照", "Restore Archived Worktree");
        let branch_sub_lbl = if active_branch.is_empty() {
            self.tr("切换 Git 分支", "Switch Git Branch").to_string()
        } else {
            format!("{}: {active_branch}", self.tr("Git 分支", "Git Branch"))
        };
        let tooltip = self.tr(
            "选择执行环境与分支：Local / Worktree / Cloud",
            "Execution environment & branch: Local / Worktree / Cloud",
        );

        Button::new(id)
            .ghost()
            .small()
            .h(px(28.))
            .min_w_0()
            .max_w(px(if include_branch { 196. } else { 220. }))
            .pl(px(if include_branch { 8. } else { 10. }))
            .pr(px(if include_branch { 6. } else { 8. }))
            .border_1()
            .border_color(rgba(0x00000000))
            .rounded(px(if include_branch { 8. } else { 14. }))
            .disabled(self.is_executing)
            .when(!include_branch, |b| {
                b.custom(
                    ButtonCustomVariant::new(cx)
                        .color(rgba(0x00000000).into())
                        .foreground(rgb(c.text_primary).into())
                        .hover(rgba(c.workflow_node_hover).into())
                        .active(rgba(c.workflow_node_hover).into()),
                )
            })
            .tooltip(tooltip)
            .accessibility_label(tooltip)
            .child(
                div()
                    .h_flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.))
                    .text_size(font_size)
                    .line_height(relative(1.5))
                    .font_normal()
                    .whitespace_nowrap()
                    .text_color(if include_branch {
                        rgba(c.foreground_subtle)
                    } else {
                        rgb(c.text_primary)
                    })
                    .child(
                        Icon::new(icon)
                            .size(px(14.))
                            .flex_shrink_0()
                            .text_color(accent_fg),
                    )
                    .child(div().min_w_0().truncate().child(label_text))
                    .child(
                        Icon::new(Glyph::ChevronDown)
                            .size(px(13.))
                            .flex_shrink_0()
                            .text_color(rgba(c.foreground_subtlest)),
                    ),
            )
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, window, cx| {
                let app_local = app.clone();
                let app_wt = app.clone();
                let app_cloud = app.clone();
                let app_apply_wt = app.clone();
                let app_branch = app.clone();
                let cur_br = active_branch.clone();
                let branches_for_sub = branch_list.clone();
                menu.item(
                    PopupMenuItem::new(local_lbl)
                        .checked(active_target == crate::ui_state::DraftExecutionTarget::Local)
                        .on_click(move |_, window, cx| {
                            let _ = app_local.update(cx, |this, cx| {
                                this.select_draft_execution_target(
                                    crate::ui_state::DraftExecutionTarget::Local,
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(wt_lbl)
                        .checked(active_target == crate::ui_state::DraftExecutionTarget::Worktree)
                        .disabled(standalone)
                        .on_click(move |_, window, cx| {
                            let _ = app_wt.update(cx, |this, cx| {
                                this.select_draft_execution_target(
                                    crate::ui_state::DraftExecutionTarget::Worktree,
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(cloud_lbl)
                        .checked(active_target == crate::ui_state::DraftExecutionTarget::Cloud)
                        .on_click(move |_, window, cx| {
                            let _ = app_cloud.update(cx, |this, cx| {
                                this.select_draft_execution_target(
                                    crate::ui_state::DraftExecutionTarget::Cloud,
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
                .when(
                    active_target == crate::ui_state::DraftExecutionTarget::Worktree
                        && has_active_wt,
                    |menu| {
                        let app_mk_br = app_apply_wt.clone();
                        let app_to_local = app_apply_wt.clone();
                        menu.separator()
                            .when(is_detached, |m| {
                                m.item(PopupMenuItem::new(create_br_lbl).on_click(
                                    move |_, _, cx| {
                                        let _ = app_mk_br.update(cx, |this, cx| {
                                            this.create_branch_in_active_worktree_action(None, cx);
                                        });
                                    },
                                ))
                            })
                            .item(PopupMenuItem::new(handoff_local_lbl).on_click(
                                move |_, _, cx| {
                                    let _ = app_to_local.update(cx, |this, cx| {
                                        this.handoff_active_worktree_to_local_action(cx);
                                    });
                                },
                            ))
                            .item(PopupMenuItem::new(apply_wt_lbl).on_click(move |_, _, cx| {
                                let _ = app_apply_wt.update(cx, |this, cx| {
                                    this.apply_active_worktree(cx);
                                });
                            }))
                    },
                )
                .when(
                    !standalone && active_target == crate::ui_state::DraftExecutionTarget::Local,
                    |menu| {
                        let app_to_wt = app_branch.clone();
                        let archived = Self::recent_archived_worktree_snapshots(6);
                        let app_restore = app_branch.clone();
                        menu.when(can_handoff_to_wt, |m| {
                            m.separator()
                                .item(PopupMenuItem::new(handoff_wt_lbl).on_click(
                                    move |_, _, cx| {
                                        let _ = app_to_wt.update(cx, |this, cx| {
                                            this.handoff_active_session_to_worktree(true, cx);
                                        });
                                    },
                                ))
                        })
                        .when(!branches_for_sub.is_empty(), |m| {
                            m.separator().submenu(
                                branch_sub_lbl.clone(),
                                window,
                                cx,
                                move |mut sub, _, _| {
                                    for br in branches_for_sub.iter() {
                                        let br_owned = br.clone();
                                        let br_app = app_branch.clone();
                                        sub = sub.item(
                                            PopupMenuItem::new(br_owned.clone())
                                                .checked(cur_br == br_owned)
                                                .on_click(move |_, _, cx| {
                                                    let target_br = br_owned.clone();
                                                    let _ = br_app.update(cx, |this, cx| {
                                                        this.switch_review_branch(target_br, cx);
                                                    });
                                                }),
                                        );
                                    }
                                    sub
                                },
                            )
                        })
                        .when(!archived.is_empty(), |m| {
                            m.submenu(restore_sub_lbl, window, cx, move |mut sub, _, _| {
                                for snap in &archived {
                                    let sid_snap = snap.id.clone();
                                    let lbl = format!(
                                        "{} ({})",
                                        snap.worktree_name,
                                        if snap.has_changes { "+patch" } else { "clean" }
                                    );
                                    let r_app = app_restore.clone();
                                    sub = sub.item(PopupMenuItem::new(lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = r_app.update(cx, |this, cx| {
                                                this.restore_archived_worktree_snapshot_action(
                                                    sid_snap.clone(),
                                                    cx,
                                                );
                                            });
                                        },
                                    ));
                                }
                                sub
                            })
                        })
                    },
                )
            })
    }

    pub(super) fn append_composer_attachments(
        &self,
        surface: gpui::Stateful<Div>,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let attached_skills = self.active_draft_skills();
        let attached_files = self.active_draft_files();
        let attached_images = self.active_draft_images();
        let attached_pasted = self.active_draft_pasted_snippets();
        let attached_quotes = self.active_draft_quote_chips();
        let inline_draft_tokens = specialized_tool_cards::extract_inline_composer_tokens(
            &self.input_state.read(cx).value(),
        );
        let is_dark_chips = Theme::global(cx).is_dark();
        let composer_inspect_hint = self.tr("点击查看说明", "Click to view instructions");
        let composer_remove_label = self.tr("移除技能", "Remove skill");
        let composer_remove_file_label = self.tr("移除文件", "Remove file");
        let composer_remove_image_label = self.tr("移除图片", "Remove image");
        let composer_zoom_image_label = self.tr("点击放大查看图片", "Click to view full size");
        let composer_remove_token_label = self.tr("移除内联标记", "Remove inline token");
        let composer_busy = self.is_executing;
        let pinned_context = self.project_overrides.pinned_files.clone();
        let show_vision_guard =
            !attached_images.is_empty() && self.active_model_capabilities().vision.is_unsupported();
        let active_model_for_guard = self.effective_model_id();
        let fallback_vision_model = show_vision_guard
            .then(|| self.first_enabled_vision_model_key())
            .flatten();
        surface
            .when(show_vision_guard, |surface| {
                let msg = if self.language == Language::Chinese {
                    format!(
                        "当前模型 ({}) 不支持图像输入，发送时将自动使用系统 OCR 文本回退。",
                        active_model_for_guard
                    )
                } else {
                    format!(
                        "Current model ({}) does not support image input; images will fall back to system OCR text.",
                        active_model_for_guard
                    )
                };
                surface.child(
                    div()
                        .id("composer-vision-warning")
                        .w_full()
                        .min_w_0()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.workflow_error))
                        .bg(rgba(c.card_user_bg))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .min_w_0()
                                .flex_1()
                                .child(
                                    Icon::new(Glyph::Info)
                                        .size(px(13.))
                                        .flex_shrink_0()
                                        .text_color(rgb(c.workflow_error)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(self.ui_text(11.5))
                                        .text_color(rgb(c.text_primary))
                                        .child(msg),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(4.))
                                .when_some(fallback_vision_model.clone(), |row, (v_key, v_name)| {
                                    let btn_lbl = if self.language == Language::Chinese {
                                        format!("切换 {v_name}")
                                    } else {
                                        format!("Switch to {v_name}")
                                    };
                                    row.child(
                                        Button::new("composer-vision-switch-btn")
                                            .ghost()
                                            .xsmall()
                                            .disabled(composer_busy)
                                            .child(btn_lbl)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.select_managed_model(&v_key, window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("composer-vision-clear-imgs")
                                        .ghost()
                                        .xsmall()
                                        .disabled(composer_busy)
                                        .child(self.tr("移除图片", "Remove images"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.draft_state.draft_images.remove(&this.session.id);
                                            this.notify_composer(cx);
                                        })),
                                ),
                        ),
                )
            })
                            .when(
                                !inline_draft_tokens.is_empty()
                                    || !attached_skills.is_empty()
                                    || !attached_files.is_empty()
                                    || !attached_images.is_empty()
                                    || !attached_pasted.is_empty()
                                    || !attached_quotes.is_empty(),
                                |surface| {
                                surface.child(
                                    div()
                                        .id("composer-attached-skills")
                                        .w_full()
                                        .min_w_0()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .children(inline_draft_tokens.into_iter().enumerate().map(
                                            |(tidx, tok)| {
                                                let rm_start = tok.start_byte;
                                                let rm_end = tok.end_byte;
                                                let kind = tok.kind;
                                                let file_jump = (kind == specialized_tool_cards::InlineComposerTokenKind::FilePath)
                                                    .then(|| tok.display_label.clone());
                                                let short_disp = match kind {
                                                    specialized_tool_cards::InlineComposerTokenKind::FilePath => tok
                                                        .display_label
                                                        .rsplit('/')
                                                        .next()
                                                        .unwrap_or(tok.display_label.as_str())
                                                        .to_string(),
                                                    _ => tok.display_label.clone(),
                                                };
                                                let tip = tok.raw_token.clone();
                                                let border_col = match kind {
                                                    specialized_tool_cards::InlineComposerTokenKind::SlashCommand
                                                    | specialized_tool_cards::InlineComposerTokenKind::VirtualMention => rgba(c.dock_border_active),
                                                    _ => rgba(c.dock_border),
                                                };
                                                let fg_col = match kind {
                                                    specialized_tool_cards::InlineComposerTokenKind::SlashCommand
                                                    | specialized_tool_cards::InlineComposerTokenKind::VirtualMention => rgb(c.link),
                                                    _ => rgb(c.text_primary),
                                                };
                                                let icon_el: AnyElement = match kind {
                                                    specialized_tool_cards::InlineComposerTokenKind::FilePath => {
                                                        crate::brand_icons::file_type_icon(
                                                            &tok.display_label,
                                                            13.,
                                                            is_dark_chips,
                                                        )
                                                        .into_any_element()
                                                    }
                                                    specialized_tool_cards::InlineComposerTokenKind::SkillMention => {
                                                        Icon::new(Glyph::WandSparkles)
                                                            .size(px(12.))
                                                            .flex_shrink_0()
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .into_any_element()
                                                    }
                                                    specialized_tool_cards::InlineComposerTokenKind::SlashCommand => {
                                                        Icon::new(Glyph::Terminal)
                                                            .size(px(11.5))
                                                            .flex_shrink_0()
                                                            .text_color(rgb(c.link))
                                                            .into_any_element()
                                                    }
                                                    specialized_tool_cards::InlineComposerTokenKind::VirtualMention => {
                                                        Icon::new(Glyph::Sparkles)
                                                            .size(px(11.5))
                                                            .flex_shrink_0()
                                                            .text_color(rgb(c.link))
                                                            .into_any_element()
                                                    }
                                                };
                                                let pill = div()
                                                    .id(format!("composer-inline-tok-{tidx}"))
                                                    .h(px(23.))
                                                    .max_w(px(240.))
                                                    .min_w_0()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .pl(px(8.))
                                                    .pr(px(3.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(border_col)
                                                    .bg(rgba(c.selected))
                                                    .tooltip(move |window, cx| {
                                                        gpui_kit::component::tooltip::Tooltip::new(
                                                            tip.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .min_w_0()
                                                            .when(file_jump.is_some(), |d| d.cursor_pointer())
                                                            .child(icon_el)
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(self.ui_text(11.5))
                                                                    .font_medium()
                                                                    .text_color(fg_col)
                                                                    .child(short_disp),
                                                            ),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "composer-inline-tok-rm-{tidx}"
                                                        ))
                                                        .ghost()
                                                        .small()
                                                        .h(px(17.))
                                                        .w(px(17.))
                                                        .p_0()
                                                        .rounded_full()
                                                        .flex_shrink_0()
                                                        .tooltip(composer_remove_token_label)
                                                        .disabled(composer_busy)
                                                        .child(
                                                            Icon::new(Glyph::X)
                                                                .size(px(11.))
                                                                .text_color(rgba(c.foreground_subtle)),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                let cur = this
                                                                    .input_state
                                                                    .read(cx)
                                                                    .value()
                                                                    .to_string();
                                                                let next = specialized_tool_cards::remove_inline_token_range(
                                                                    &cur, rm_start, rm_end,
                                                                );
                                                                this.push_composer_undo_snapshot(&cur);
                                                                this.input_state.update(cx, |inp, cx| {
                                                                    inp.set_value(next.clone(), window, cx);
                                                                    inp.focus(window, cx);
                                                                });
                                                                if next.is_empty() {
                                                                    this.draft_state
                                                                        .drafts
                                                                        .remove(&this.session.id);
                                                                } else {
                                                                    this.draft_state.drafts.insert(
                                                                        this.session.id.clone(),
                                                                        next,
                                                                    );
                                                                }
                                                                cx.notify();
                                                            },
                                                        )),
                                                    );
                                                if let Some(fp) = file_jump {
                                                    pill.on_click(cx.listener(move |this, _, _, cx| {
                                                        this.review_ui.review_visible = true;
                                                        this.overlay_ui.right_panel_tab =
                                                            RightPanelTab::Files;
                                                        this.open_file_preview(fp.clone(), cx);
                                                    }))
                                                } else {
                                                    pill
                                                }
                                            },
                                        ))
                                        .children(attached_skills.iter().map(|skill_id| {
                                            let display_name = self.skill_display_name(skill_id);
                                            let inspect_id = skill_id.clone();
                                            let remove_id = skill_id.clone();
                                            let tooltip = format!(
                                                "{display_name} · {composer_inspect_hint}"
                                            );
                                            div()
                                                .id(format!("composer-skill-chip-{skill_id}"))
                                                .h(px(24.))
                                                .max_w(px(260.))
                                                .min_w_0()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .pl(px(8.))
                                                .pr(px(4.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.dock_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    Button::new(format!(
                                                        "composer-skill-inspect-{skill_id}"
                                                    ))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .p_0()
                                                    .min_w_0()
                                                    .tooltip(tooltip)
                                                    .accessibility_label(display_name.clone())
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .min_w_0()
                                                            .child(
                                                                Icon::new(Glyph::WandSparkles)
                                                                    .size(px(12.))
                                                                    .flex_shrink_0()
                                                                    .text_color(rgba(
                                                                        c.foreground_subtle,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(self.ui_text(12.))
                                                                    .text_color(rgb(c.text_primary))
                                                                    .child(display_name),
                                                            ),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if let Some(skill) = this
                                                                .skill_registry
                                                                .get(&inspect_id)
                                                                .cloned()
                                                            {
                                                                this.open_skill_detail(
                                                                    &skill, window, cx,
                                                                );
                                                            }
                                                        },
                                                    )),
                                                )
                                                .child(
                                                    Button::new(format!(
                                                        "composer-skill-remove-{skill_id}"
                                                    ))
                                                    .ghost()
                                                    .small()
                                                    .h(px(18.))
                                                    .w(px(18.))
                                                    .p_0()
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .tooltip(composer_remove_label)
                                                    .accessibility_label(composer_remove_label)
                                                    .disabled(composer_busy)
                                                    .child(
                                                        Icon::new(Glyph::X)
                                                            .size(px(12.))
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.detach_draft_skill(&remove_id, cx);
                                                        },
                                                    )),
                                                )
                                        }))
                                        .children(attached_files.iter().enumerate().map(
                                            |(idx, rel_path)| {
                                                let short_name = rel_path
                                                    .rsplit('/')
                                                    .next()
                                                    .unwrap_or(rel_path)
                                                    .to_string();
                                                let remove_path = rel_path.clone();
                                                let tooltip = rel_path.clone();
                                                div()
                                                    .id(format!("composer-file-chip-{idx}"))
                                                    .h(px(24.))
                                                    .max_w(px(260.))
                                                    .min_w_0()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .pl(px(8.))
                                                    .pr(px(4.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgba(c.dock_border))
                                                    .bg(rgba(c.card_user_bg))
                                                    .tooltip(move |window, cx| {
                                                        gpui_kit::component::tooltip::Tooltip::new(
                                                            tooltip.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(5.))
                                                            .min_w_0()
                                                            .child(crate::brand_icons::file_type_icon(
                                                                rel_path,
                                                                13.,
                                                                is_dark_chips,
                                                            ))
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(self.ui_text(12.))
                                                                    .font_medium()
                                                                    .text_color(rgb(c.text_primary))
                                                                    .child(short_name),
                                                            ),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "composer-file-remove-{idx}"
                                                        ))
                                                        .ghost()
                                                        .small()
                                                        .h(px(18.))
                                                        .w(px(18.))
                                                        .p_0()
                                                        .rounded_full()
                                                        .flex_shrink_0()
                                                        .tooltip(composer_remove_file_label)
                                                        .accessibility_label(
                                                            composer_remove_file_label,
                                                        )
                                                        .disabled(composer_busy)
                                                        .child(
                                                            Icon::new(Glyph::X)
                                                                .size(px(12.))
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                )),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.detach_draft_file(
                                                                    &remove_path,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                            },
                                        ))
                                        .children(attached_images.iter().enumerate().filter_map(
                                            |(idx, img_att)| {
                                                let fingerprint =
                                                    Self::image_attachment_fingerprint(img_att);
                                                let key = format!(
                                                    "draft-img-{}-{idx}-{fingerprint}",
                                                    self.session.id
                                                );
                                                let img_res =
                                                    self.cached_tool_image(&key, img_att)?;
                                                Some(
                                                    div()
                                                        .id(format!("composer-image-chip-{idx}"))
                                                        .relative()
                                                        .w(px(44.))
                                                        .h(px(44.))
                                                        .rounded(px(8.))
                                                        .overflow_hidden()
                                                        .border_1()
                                                        .border_color(rgba(c.dock_border))
                                                        .bg(rgb(c.card_bg))
                                                        .cursor_pointer()
                                                        .tooltip(move |window, cx| {
                                                            gpui_kit::component::tooltip::Tooltip::new(
                                                                composer_zoom_image_label,
                                                            )
                                                            .build(window, cx)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.open_draft_image_preview(idx, cx);
                                                            },
                                                        ))
                                                        .child(
                                                            gpui::img(gpui::ImageSource::Image(
                                                                img_res,
                                                            ))
                                                            .w_full()
                                                            .h_full()
                                                            .object_fit(gpui::ObjectFit::Cover),
                                                        )
                                                        .child(
                                                            Button::new(format!(
                                                                "composer-image-remove-{idx}"
                                                            ))
                                                            .ghost()
                                                            .small()
                                                            .w(px(16.))
                                                            .h(px(16.))
                                                            .p_0()
                                                            .rounded_full()
                                                            .bg(rgba(c.root_bg))
                                                            .absolute()
                                                            .top(px(2.))
                                                            .right(px(2.))
                                                            .tooltip(composer_remove_image_label)
                                                            .disabled(composer_busy)
                                                            .child(
                                                                Icon::new(Glyph::X)
                                                                    .size(px(10.))
                                                                    .text_color(rgb(
                                                                        c.text_primary
                                                                    )),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.detach_draft_image(
                                                                        idx, cx,
                                                                    );
                                                                },
                                                            )),
                                                        ),
                                                )
                                            },
                                        ))
                                        .children(attached_quotes.iter().enumerate().map(
                                            |(qidx, qchip)| {
                                                let qid_rm = qchip.id.clone();
                                                let is_zh = self.language == Language::Chinese;
                                                let title_lbl = qchip.display_chip_title(is_zh);
                                                let preview_tip: String = qchip
                                                    .body
                                                    .chars()
                                                    .take(220)
                                                    .collect();
                                                let rm_tip = self.tr("移除引用片段", "Remove quoted selection");
                                                div()
                                                    .id(format!("composer-quote-chip-{qidx}"))
                                                    .h(px(24.))
                                                    .max_w(px(280.))
                                                    .min_w_0()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .pl(px(8.))
                                                    .pr(px(3.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgba(c.dock_border_active))
                                                    .bg(rgba(c.selected))
                                                    .tooltip(move |window, cx| {
                                                        gpui_kit::component::tooltip::Tooltip::new(
                                                            preview_tip.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .child(
                                                        Icon::new(Glyph::Sparkles)
                                                            .size(px(11.))
                                                            .flex_shrink_0()
                                                            .text_color(rgb(c.link)),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(self.ui_text(11.5))
                                                            .font_medium()
                                                            .text_color(rgb(c.text_primary))
                                                            .child(title_lbl),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "composer-quote-rm-{qidx}"
                                                        ))
                                                        .ghost()
                                                        .small()
                                                        .h(px(17.))
                                                        .w(px(17.))
                                                        .p_0()
                                                        .rounded_full()
                                                        .flex_shrink_0()
                                                        .tooltip(rm_tip)
                                                        .disabled(composer_busy)
                                                        .child(
                                                            Icon::new(Glyph::X)
                                                                .size(px(11.))
                                                                .text_color(rgba(c.foreground_subtle)),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.remove_quote_chip(&qid_rm, cx);
                                                            },
                                                        )),
                                                    )
                                            },
                                        ))
                                        .children(attached_pasted.iter().enumerate().map(
                                            |(idx, chip)| {
                                                let cid_toggle = chip.id.clone();
                                                let cid_inline_quick = chip.id.clone();
                                                let cid_rm = chip.id.clone();
                                                let is_open = self.draft_state.expanded_pasted_snippet_id.as_deref() == Some(chip.id.as_str());
                                                let is_file_chip = chip.id.starts_with("file-");
                                                let expand_tip = self.tr("展开到输入框", "Show in text field");
                                                let label =
                                                    format!("{} · {}L", chip.title, chip.line_count);
                                                div()
                                                    .id(format!("composer-pasted-chip-{idx}"))
                                                    .h(px(24.))
                                                    .max_w(px(280.))
                                                    .min_w_0()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(3.))
                                                    .pl(px(8.))
                                                    .pr(px(4.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(if is_open {
                                                        rgb(c.link)
                                                    } else {
                                                        rgba(c.dock_border)
                                                    })
                                                    .bg(rgba(c.card_user_bg))
                                                    .child(
                                                        Button::new(format!("composer-pasted-open-{idx}"))
                                                            .ghost()
                                                            .small()
                                                            .h(px(20.))
                                                            .p_0()
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .min_w_0()
                                                                    .child(
                                                                        Icon::new(Glyph::FileText)
                                                                            .size(px(12.))
                                                                            .flex_shrink_0()
                                                                            .text_color(rgba(
                                                                                c.foreground_subtle,
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .min_w_0()
                                                                            .truncate()
                                                                            .text_size(self.ui_text(11.5))
                                                                            .text_color(rgb(c.text_primary))
                                                                            .child(label),
                                                                    ),
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.draft_state.expanded_pasted_snippet_id =
                                                                    if this.draft_state.expanded_pasted_snippet_id.as_deref() == Some(cid_toggle.as_str()) {
                                                                        None
                                                                    } else {
                                                                        Some(cid_toggle.clone())
                                                                    };
                                                                this.notify_composer(cx);
                                                            })),
                                                    )
                                                    .when(!is_file_chip, |pill| {
                                                        pill.child(
                                                            Button::new(format!("composer-pasted-expand-{idx}"))
                                                                .ghost()
                                                                .small()
                                                                .h(px(18.))
                                                                .px(px(4.))
                                                                .rounded_full()
                                                                .tooltip(expand_tip)
                                                                .accessibility_label(expand_tip)
                                                                .disabled(composer_busy)
                                                                .child(
                                                                    div()
                                                                        .text_size(px(10.))
                                                                        .text_color(rgb(c.link))
                                                                        .child(self.tr("展开", "Edit")),
                                                                )
                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                    this.expand_pasted_snippet_into_composer(
                                                                        &cid_inline_quick,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                    })
                                                    .child(
                                                        Button::new(format!("composer-pasted-rm-{idx}"))
                                                            .ghost()
                                                            .small()
                                                            .h(px(18.))
                                                            .w(px(18.))
                                                            .p_0()
                                                            .rounded_full()
                                                            .disabled(composer_busy)
                                                            .child(
                                                                Icon::new(Glyph::X)
                                                                    .size(px(12.))
                                                                    .text_color(rgba(c.foreground_subtle)),
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.remove_pasted_snippet_chip(&cid_rm, cx);
                                                            })),
                                                    )
                                            },
                                        )),
                                )
                                .when_some(
                                    self.draft_state.expanded_pasted_snippet_id
                                        .as_ref()
                                        .and_then(|eid| attached_pasted.iter().find(|p| &p.id == eid).cloned()),
                                    |surface, chip| {
                                        let cid_inline = chip.id.clone();
                                        let preview_body: String = chip.content.chars().take(1800).collect();
                                        let preview_meta = if self.language == Language::Chinese {
                                            format!(
                                                "{} · {} 行 · {}",
                                                chip.title,
                                                chip.line_count,
                                                format_attachment_size(chip.byte_len)
                                            )
                                        } else {
                                            format!(
                                                "{} · {} lines · {}",
                                                chip.title,
                                                chip.line_count,
                                                format_attachment_size(chip.byte_len)
                                            )
                                        };
                                        surface.child(
                                            div()
                                                .p_2()
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgb(c.link))
                                                .bg(rgb(c.panel_bg))
                                                .v_flex()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .font_semibold()
                                                                .child(preview_meta),
                                                        )
                                                        .child(
                                                            div()
                                                                .h_flex()
                                                                .gap(px(4.))
                                                                .child(
                                                                    Button::new("composer-pasted-inline-btn")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .child(self.tr("展开到输入框", "Inline"))
                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                            this.expand_pasted_snippet_into_composer(&cid_inline, window, cx);
                                                                        })),
                                                                )
                                                                .child(
                                                                    Button::new("composer-pasted-close-btn")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .child("×")
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.draft_state.expanded_pasted_snippet_id = None;
                                                                            this.notify_composer(cx);
                                                                        })),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("composer-pasted-preview-scroll")
                                                        .max_h(px(120.))
                                                        .overflow_y_scroll()
                                                        .font_family(cx.theme().mono_font_family.clone())
                                                        .text_size(px(10.5))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(preview_body),
                                                ),
                                        )
                                    },
                                )
                            })
                            .when_some(
                                self.draft_state.attachment_notice.clone(),
                                |surface, notice| {
                                    surface.child(
                                        div()
                                            .id("composer-attachment-notice")
                                            .w_full()
                                            .min_w_0()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(rgba(c.dock_border))
                                            .bg(rgba(c.card_user_bg))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .min_w_0()
                                                    .flex_1()
                                                    .child(
                                                        Icon::new(Glyph::Info)
                                                            .size(px(13.))
                                                            .flex_shrink_0()
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex_1()
                                                            .truncate()
                                                            .text_size(self.ui_text(11.5))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(notice),
                                                    ),
                                            )
                                            .child(
                                                Button::new("composer-attachment-notice-close")
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(18.))
                                                    .w(px(18.))
                                                    .p_0()
                                                    .flex_shrink_0()
                                                    .child(
                                                        Icon::new(Glyph::X)
                                                            .size(px(11.))
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.clear_attachment_notice(cx);
                                                    })),
                                            ),
                                    )
                                },
                            )
                            .when(!pinned_context.is_empty(), |surface| {
                                let pinned_total = pinned_context.len();
                                surface.child(
                                    div()
                                        .id("composer-pinned-context")
                                        .w_full()
                                        .min_w_0()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_size(self.ui_text(10.5))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(format!(
                                                    "{} ({pinned_total})",
                                                    self.tr("长期固定上下文", "Pinned context")
                                                )),
                                        )
                                        .children(pinned_context.iter().take(8).map(|rel| {
                                            let rel_remove = rel.clone();
                                            let short = std::path::Path::new(rel)
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or(rel.as_str())
                                                .to_string();
                                            div()
                                                .h(px(21.))
                                                .h_flex()
                                                .items_center()
                                                .gap(px(3.))
                                                .pl(px(6.))
                                                .pr(px(2.))
                                                .rounded(px(999.))
                                                .border_1()
                                                .border_color(rgba(c.dock_border))
                                                .bg(rgba(c.selected))
                                                .text_size(self.ui_text(10.5))
                                                .child(div().max_w(px(160.)).truncate().child(short))
                                                .child(
                                                    Button::new(format!(
                                                        "composer-pinned-rm-{}",
                                                        rel_remove
                                                    ))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(16.))
                                                    .w(px(16.))
                                                    .p_0()
                                                    .child("×")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_pin_workspace_file(
                                                            rel_remove.clone(),
                                                            cx,
                                                        );
                                                    })),
                                                )
                                        }))
                                        .when(pinned_total > 8, |row| {
                                            row.child(
                                                div()
                                                    .text_size(self.ui_text(10.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(format!(
                                                        "{} +{} · {}",
                                                        self.tr("仅注入前 8 个", "First 8 injected"),
                                                        pinned_total - 8,
                                                        self.tr(
                                                            "每文件最多约 12k 字符",
                                                            "up to ~12k chars each"
                                                        )
                                                    )),
                                            )
                                        }),
                                )
                            })
    }
    pub(super) fn composer_popup_data(
        &self,
        draft_text: &str,
        active_slash_q: Option<&str>,
        active_mention: Option<mentions::ActiveMention<'_>>,
        cx: &mut Context<Self>,
    ) -> Option<Arc<ComposerPopupData>> {
        if active_slash_q.is_none() && active_mention.is_none() {
            return None;
        }
        let is_zh = self.language == Language::Chinese;
        let subagents_opt = if matches!(active_mention, Some(mentions::ActiveMention::File { .. }))
        {
            Some(self.cached_subagent_profiles(cx))
        } else {
            None
        };
        let subagents_ver = subagents_opt.as_ref().map_or(0, |(v, _)| *v);
        let custom_prompts_len = self.skill_prompt.custom_prompts.len();
        let skills_len = self.skill_registry.all().len();
        let cached_docs_len = self.sync_remote.cached_docs.len();
        let workspace_files_len = self.ws_index.workspace_files.len();
        let workspace_symbols_len = self.ws_index.workspace_symbols.len();
        let now = std::time::Instant::now();
        let cached = {
            let guard = self.caches.composer_popup_cache.borrow();
            guard
                .as_ref()
                .filter(|c| {
                    c.draft_text == draft_text
                        && c.custom_prompts_len == custom_prompts_len
                        && c.skills_len == skills_len
                        && c.cached_docs_len == cached_docs_len
                        && c.workspace_files_len == workspace_files_len
                        && c.workspace_symbols_len == workspace_symbols_len
                        && c.subagents_ver == subagents_ver
                        && c.package_scope == self.session.package_scope
                        && c.is_zh == is_zh
                        && now.duration_since(c.built_at) < std::time::Duration::from_secs(2)
                })
                .map(|c| Arc::clone(&c.data))
        };
        if let Some(hit) = cached {
            return Some(hit);
        }
        let mut data = ComposerPopupData::default();
        if let Some(query) = active_slash_q {
            data.slash_suggestions = filter_slash_commands(query).into_iter().take(6).collect();
            let q = query.trim().to_lowercase();
            data.custom_slash_suggestions = self
                .skill_prompt
                .custom_prompts
                .iter()
                .filter(|p| {
                    q.is_empty()
                        || contains_ignore_case(&p.name, &q)
                        || contains_ignore_case(&p.description, &q)
                })
                .take(5)
                .cloned()
                .collect();
            let check_mcp_prefix = q.starts_with("mcp") || q.contains(':');
            data.mcp_slash_suggestions = self
                .mcp_manager
                .all_prompts()
                .into_iter()
                .filter(|(server_id, server_name, p)| {
                    if q.is_empty() {
                        return true;
                    }
                    contains_ignore_case(server_name, &q)
                        || contains_ignore_case(&p.name, &q)
                        || contains_ignore_case(&p.description, &q)
                        || (check_mcp_prefix
                            && contains_ignore_case(&format!("mcp:{}:{}", server_id, p.name), &q))
                })
                .take(6)
                .collect();
        }
        if data.slash_suggestions.is_empty()
            && data.custom_slash_suggestions.is_empty()
            && data.mcp_slash_suggestions.is_empty()
        {
            match active_mention {
                Some(mentions::ActiveMention::Skill { token_start, query }) => {
                    data.skill_mention_token = Some(token_start);
                    data.skill_suggestions =
                        mentions::filter_skills(self.skill_registry.all(), query)
                            .into_iter()
                            .cloned()
                            .collect();
                }
                Some(mentions::ActiveMention::File { token_start, query }) => {
                    let mut dyn_hits = mentions::build_dynamic_at_suggestions(
                        mentions::DynamicAtSuggestionInputs {
                            query,
                            is_zh,
                            subagents: subagents_opt.as_ref().map(|(_, arc)| arc.0.as_slice()),
                            cached_docs: &self.sync_remote.cached_docs,
                            mcp_resources: self.mcp_manager.all_resources(),
                            workspace_symbols: &self.ws_index.workspace_symbols,
                            codex_plugins: self.codex_eco.codex_plugins.as_ref(),
                        },
                    );
                    let q_trim = query.trim();
                    for slot in self.effective_extension_slots(
                        crate::extension_slots::ExtensionSlotSurface::ComposerMention,
                    ) {
                        let trig = slot
                            .mention_trigger
                            .as_deref()
                            .unwrap_or(slot.extension_id.as_str());
                        let tok = format!("@ext:{trig}");
                        if q_trim.is_empty()
                            || contains_ignore_case(&tok, q_trim)
                            || contains_ignore_case(&slot.title, q_trim)
                        {
                            let desc = match slot.subtitle.as_deref() {
                                Some(sub) if !sub.is_empty() => format!("{} · {sub}", slot.title),
                                _ => slot.title.clone(),
                            };
                            if !dyn_hits.iter().any(|(k, _)| k == &tok) {
                                dyn_hits.push((tok, desc));
                            }
                        }
                    }
                    data.file_mention_token = Some(token_start);
                    data.virtual_mention_suggestions = mentions::filter_virtual_mentions(query);
                    data.dynamic_at_suggestions = dyn_hits;
                    let prioritized_ws_files = if self.session.package_scope.is_some() {
                        let mut cloned = self.ws_index.workspace_files.clone();
                        cnx_runtime::monorepo::prioritize_paths_for_package_scope(
                            &mut cloned,
                            self.session.package_scope.as_deref(),
                        );
                        Some(cloned)
                    } else {
                        None
                    };
                    let files_pool = prioritized_ws_files
                        .as_deref()
                        .unwrap_or(&self.ws_index.workspace_files);
                    data.file_suggestions = mentions::filter_workspace_files(files_pool, query)
                        .into_iter()
                        .map(str::to_string)
                        .collect();
                }
                None => {}
            }
        }
        let arc = Arc::new(data);
        *self.caches.composer_popup_cache.borrow_mut() = Some(CachedComposerPopup {
            draft_text: draft_text.to_string(),
            custom_prompts_len,
            skills_len,
            cached_docs_len,
            workspace_files_len,
            workspace_symbols_len,
            subagents_ver,
            package_scope: self.session.package_scope.clone(),
            is_zh,
            built_at: now,
            data: Arc::clone(&arc),
        });
        Some(arc)
    }
}
