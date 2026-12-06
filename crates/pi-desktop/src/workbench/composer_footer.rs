use super::*;

pub(super) struct ComposerShellParams {
    pub(super) surface_width: Pixels,
    pub(super) mode_label: &'static str,
    pub(super) model_label: String,
    pub(super) reasoning_label: &'static str,
    pub(super) token_label: String,
    pub(super) plan_active: bool,
    pub(super) toolbar_fit: composer_toolbar::Fit,
}

impl PiDesktopApp {
    pub(super) fn composer_input_shell(
        &self,
        params: ComposerShellParams,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let ComposerShellParams {
            surface_width,
            mode_label,
            model_label,
            reasoning_label,
            token_label,
            plan_active,
            toolbar_fit,
        } = params;
        let is_zh = self.language == Language::Chinese;
        let attached_images = self.active_draft_images().to_vec();
        let attached_pasted = self.active_draft_pasted_snippets().to_vec();
        let voice_recording = matches!(
            self.native_ui.voice_status,
            voice_input::VoiceStatus::Recording
        );
        let voice_transcribing = matches!(
            self.native_ui.voice_status,
            voice_input::VoiceStatus::Transcribing
        );
        let voice_icon = if voice_recording {
            Glyph::MicOff
        } else {
            Glyph::Mic
        };
        let voice_label = if voice_recording {
            self.tr("停止语音输入", "Stop voice input")
        } else if voice_transcribing {
            self.tr("正在转写", "Transcribing")
        } else {
            self.tr("语音输入", "Voice input")
        };
        let surface =
                        composer_input_surface(c)
                            .id("composer-shell")
                            .track_focus(&self.input_state.read(cx).focus_handle(cx))
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                                let modifiers = event.keystroke.modifiers;
                                let key = event.keystroke.key.as_str();
                                if modifiers.alt && key == "up" {
                                    if this.recall_prompt_history_prev(window, cx) {
                                        cx.stop_propagation();
                                    }
                                    return;
                                }
                                if modifiers.alt && key == "down" {
                                    if this.recall_prompt_history_next(window, cx) {
                                        cx.stop_propagation();
                                    }
                                    return;
                                }
                                if !modifiers.control && !modifiers.platform && !modifiers.shift {
                                    let current = this.input_state.read(cx).value().to_string();
                                    let is_single_line = !current.contains('\n');
                                    let trimmed = current.trim_start();
                                    let popover_open = (trimmed.starts_with('/') && !trimmed.contains(char::is_whitespace))
                                        || current.rfind('@').is_some_and(|idx| !current[idx + 1..].contains(char::is_whitespace));
                                    if is_single_line && !popover_open {
                                        let handled = if key == "up"
                                            && (current.is_empty()
                                                || this.skill_prompt.prompt_history_cursor.is_some())
                                        {
                                            this.recall_prompt_history_prev(window, cx)
                                        } else if key == "down"
                                            && this.skill_prompt.prompt_history_cursor.is_some()
                                        {
                                            this.recall_prompt_history_next(window, cx)
                                        } else {
                                            false
                                        };
                                        if handled {
                                            cx.stop_propagation();
                                        }
                                    }
                                    if this.preferences.vim_composer_mode {
                                        if key == "escape" {
                                            this.aux_ui.vim_normal_mode = true;
                                            cx.notify();
                                        } else if this.aux_ui.vim_normal_mode {
                                            match key {
                                                "i" | "a" => {
                                                    this.aux_ui.vim_normal_mode = false;
                                                    cx.notify();
                                                    cx.stop_propagation();
                                                }
                                                "u" => {
                                                    let _ = this.undo_composer_draft(window, cx);
                                                    cx.stop_propagation();
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                }
                            }))
                            .on_drop::<gpui::ExternalPaths>(cx.listener(
                                |this, paths: &gpui::ExternalPaths, _, cx| {
                                    this.attach_dropped_paths(paths.paths(), cx);
                                },
                            ))
                            .hover(|style| style.border_color(rgba(c.dock_border_active)))
                            .focus(|style| {
                                style
                                    .border_color(rgba(c.dock_border_active))
                                    .bg(rgb(c.dock_bg))
                            })
                            .when(self.skill_prompt.prompt_library_open, |surface| {
                                let templates = &self.skill_prompt.custom_prompts;
                                let selected_idx = self.skill_prompt.prompt_selected_idx;
                                let selected_tmpl = selected_idx.and_then(|i| templates.get(i));
                                surface.child(
                                    div()
                                        .w_full()
                                        .p_2()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.card_border))
                                        .bg(rgb(c.card_bg))
                                        .v_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_semibold()
                                                        .child(self.tr(
                                                            "团队共享提示词库 (.codex/prompts/*.md)",
                                                            "Team Prompt Library (.codex/prompts/*.md)",
                                                        )),
                                                )
                                                .child(
                                                    Button::new("prompt-lib-close")
                                                        .ghost()
                                                        .xsmall()
                                                        .child("×")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.skill_prompt.prompt_library_open = false;
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .when(!self.skill_prompt.prompt_notice.is_empty(), |col| {
                                            col.child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(rgb(c.link))
                                                    .child(self.skill_prompt.prompt_notice.clone()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_wrap()
                                                .gap(px(4.))
                                                .when(templates.is_empty(), |row| {
                                                    row.child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(self.tr(
                                                                "暂无提示词模板；可在下方将当前输入框保存为团队模板。",
                                                                "No templates yet; save the current composer prompt below.",
                                                            )),
                                                    )
                                                })
                                                .children(templates.iter().enumerate().map(
                                                    |(idx, tmpl)| {
                                                        let active = selected_idx == Some(idx);
                                                        let tag = match tmpl.source {
                                                            pi_agent_core::workspace_context::ProfileSource::Project => "Team",
                                                            _ => "User",
                                                        };
                                                        Button::new(format!("prompt-lib-item-{idx}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .selected(active)
                                                            .child(format!("[{tag}] /{}", tmpl.name))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.select_prompt_library_template(
                                                                        idx,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                    },
                                                )),
                                        )
                                        .when_some(selected_tmpl, |col, tmpl| {
                                            col.child(
                                                div()
                                                    .p_2()
                                                    .rounded(px(6.))
                                                    .bg(rgba(c.card_user_bg))
                                                    .v_flex()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(tmpl.description.clone()),
                                                    )
                                                    .children(self.skill_prompt.prompt_var_inputs.iter().map(
                                                        |(var_name, input_ent)| {
                                                            div()
                                                                .h_flex()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .child(
                                                                    div()
                                                                        .w(px(110.))
                                                                        .text_size(px(10.))
                                                                        .child(format!("{{{{{var_name}}}}}")),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .child(Input::new(input_ent).h(px(24.))),
                                                                )
                                                        },
                                                    ))
                                                    .child(
                                                        div().h_flex().justify_end().child(
                                                            Button::new("prompt-lib-insert")
                                                                .primary()
                                                                .xsmall()
                                                                .child(self.tr("插入输入框", "Insert into Composer"))
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.insert_selected_prompt_template(
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                    ),
                                            )
                                        })
                                        .when_some(self.skill_prompt.inputs.as_ref(), |col, sp_inputs| {
                                            col.child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .w(px(120.))
                                                            .child(Input::new(&sp_inputs.prompt_new_name_input).h(px(24.))),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .child(Input::new(&sp_inputs.prompt_new_desc_input).h(px(24.))),
                                                    )
                                                    .child(
                                                        Button::new("prompt-lib-save-team")
                                                            .outline()
                                                            .xsmall()
                                                            .child(self.tr("保存为团队模板", "Save to .codex/prompts"))
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                this.save_composer_as_team_prompt(window, cx);
                                                            })),
                                                    ),
                                            )
                                        }),
                                )
                            })
            ;
        let surface = self.append_composer_attachments(surface, c, cx);
        surface
                            .child(
                                Textarea::new(&self.input_state)
                                    .appearance(false)
                                    .p_0()
                                    .min_h(px(28.))
                                    .max_h(px(160.))
                                    .text_size(self.ui_text(14.))
                                    .line_height(px(20.)),
                            )
                            .child(
                                composer_toolbar::row()
                                    .child(
                                        composer_toolbar::leading()
                                            .child(composer_toolbar::leading_content()
                                            .child(
                                                composer_toolbar::icon_button("composer-actions", Glyph::Plus)
                                                    .ghost()
                                                    .tooltip(self.tr("更多操作", "More actions"))
                                                    .accessibility_label(self.tr("更多操作", "More actions"))
                                                    .dropdown_menu_with_anchor(Anchor::BottomLeft, {
                                                        let app = cx.entity().downgrade();
                                                        let skills_label = self.tr("技能", "Skills");
                                                        let files_label =
                                                            self.tr("变更文件", "Changed files");
                                                        let compact_label = self.tr(
                                                            "压缩上下文 (/compact)",
                                                            "Compact context (/compact)",
                                                        );
                                                        let fork_label = self.tr(
                                                            "分叉会话 (/fork)",
                                                            "Fork session (/fork)",
                                                        );
                                                        let paste_img_label = self.tr(
                                                            "粘贴剪贴板图片 (⌘⇧V)",
                                                            "Paste image from clipboard",
                                                        );
                                                        let paste_chip_label = self.tr(
                                                            "粘贴长文本为附件芯片",
                                                            "Paste text as snippet chip",
                                                        );
                                                        let capture_img_label = self.tr(
                                                            "框选屏幕截图",
                                                            "Capture region screenshot",
                                                        );
                                                        let worktree_label = self.tr(
                                                            "新建 Worktree 隔离线程 (/worktree)",
                                                            "New Worktree thread (/worktree)",
                                                        );
                                                        let busy = self.is_executing;
                                                        move |menu, _, _| {
                                                            let skills_app = app.clone();
                                                            let files_app = app.clone();
                                                            let paste_app = app.clone();
                                                            let paste_chip_app = app.clone();
                                                            let capture_app = app.clone();
                                                            let wt_app = app.clone();
                                                            let compact_app = app.clone();
                                                            let fork_app = app.clone();
                                                            menu.item(
                                                                PopupMenuItem::new(skills_label).on_click(
                                                                    move |_, _, cx| {
                                                                        let _ = skills_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.sidebar.selected_nav =
                                                                                    "skills";
                                                                                cx.notify();
                                                                            },
                                                                        );
                                                                    },
                                                                ),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(files_label).on_click(
                                                                    move |_, window, cx| {
                                                                        let _ = files_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.toggle_review(window, cx)
                                                                            },
                                                                        );
                                                                    },
                                                                ),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(paste_img_label)
                                                                    .disabled(busy)
                                                                    .on_click(move |_, _, cx| {
                                                                        let _ = paste_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.paste_image_from_clipboard(cx);
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(paste_chip_label)
                                                                    .disabled(busy)
                                                                    .on_click(move |_, window, cx| {
                                                                        let _ = paste_chip_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.paste_text_chip_from_clipboard(window, cx);
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(capture_img_label)
                                                                    .disabled(busy)
                                                                    .on_click(move |_, _, cx| {
                                                                        let _ = capture_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.capture_region_screenshot_to_composer(cx);
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(worktree_label)
                                                                    .on_click(move |_, window, cx| {
                                                                        let _ = wt_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.new_worktree_conversation(window, cx);
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(compact_label)
                                                                    .disabled(busy)
                                                                    .on_click(move |_, _, cx| {
                                                                        let _ = compact_app.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.compact_active_session(
                                                                                    None, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                    }),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(fork_label)
                                                                    .disabled(busy)
                                                                    .on_click(
                                                                        move |_, window, cx| {
                                                                            let _ = fork_app.update(
                                                                                cx,
                                                                                |this, cx| {
                                                                                    this.fork_active_conversation(
                                                                                        window, cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    ),
                                                            )
                                                        }
                                                    }),
                                            )
                                            .child(
                                                composer_toolbar::icon_button("voice-input", voice_icon)
                                                    .ghost()
                                                    .when(voice_recording, |button| button.secondary())
                                                    .disabled(voice_transcribing || self.aux_ui.audio_transcribing)
                                                    .tooltip(voice_label)
                                                    .accessibility_label(voice_label)
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.toggle_voice_input(window, cx)
                                                        },
                                                    )),
                                            )
                                            .child(
                                                composer_toolbar::button("audio-file-transcribe")
                                                    .ghost()
                                                    .disabled(self.aux_ui.audio_transcribing)
                                                    .tooltip(self.tr(
                                                        "离线转写音频文件 (.wav/.m4a/.mp3)",
                                                        "Transcribe audio file offline (.wav/.m4a/.mp3)",
                                                    ))
                                                    .child(if self.aux_ui.audio_transcribing {
                                                        self.tr("转写中...", "Transcribing...")
                                                    } else {
                                                        self.tr("音频转写", "Audio→Text")
                                                    })
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.transcribe_audio_file_action(
                                                                window, cx,
                                                            )
                                                        },
                                                    )),
                                            )
                                            .child(
                                                composer_toolbar::button("composer-approval")
                                                    .ghost()
                                                    .when(toolbar_fit.mode_compact, |button| {
                                                        button.w(px(28.)).p_0()
                                                    })
                                                    .child(composer_toolbar::mode_content(
                                                        mode_label, toolbar_fit.mode_compact,
                                                        self.ui_text(14.), c,
                                                    ))
                                                    .accessibility_label(mode_label)
                                                    .tooltip(mode_label)
                                                    .disabled(self.is_executing)
                                                    .dropdown_menu_with_anchor(
                                                        Anchor::BottomLeft,
                                                        {
                                                            let app = cx.entity().downgrade();
                                                            let current =
                                                                self.preferences.policy_profile;
                                                            let is_zh =
                                                                self.language == Language::Chinese;
                                                            move |mut menu, _, _| {
                                                                for profile in [
                                                                    pi_agent_core::PolicyProfile::CodexStrict,
                                                                    pi_agent_core::PolicyProfile::PiBalanced,
                                                                    pi_agent_core::PolicyProfile::PiUnrestricted,
                                                                ] {
                                                                    let app = app.clone();
                                                                    let label = policy_mode_label(
                                                                        profile, is_zh,
                                                                    );
                                                                    menu = menu.item(
                                                                        PopupMenuItem::new(label)
                                                                            .checked(
                                                                                current == profile,
                                                                            )
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    let _ = app
                                                                                        .update(
                                                                                            cx,
                                                                                            |this,
                                                                                             cx| {
                                                                                                this.set_policy_profile(profile, cx);
                                                                                            },
                                                                                        );
                                                                                },
                                                                            ),
                                                                    );
                                                                }
                                                                menu
                                                            }
                                                        },
                                                    ),
                                            )
                                            .child(
                                                composer_toolbar::button("composer-plan-mode")
                                                    .ghost()
                                                    .when(plan_active, |b| {
                                                        b.border_color(rgb(c.link))
                                                            .bg(rgba(c.card_user_bg))
                                                    })
                                                    .tooltip(self.tr(
                                                        "计划模式（只读分析，先出方案再执行）⌘⇧P",
                                                        "Plan Mode (read-only analysis before execution)",
                                                    ))
                                                    .disabled(self.is_executing)
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(self.ui_text(12.))
                                                            .text_color(if plan_active {
                                                                gpui::Hsla::from(rgb(c.link))
                                                            } else {
                                                                gpui::Hsla::from(rgba(c.foreground_subtle))
                                                            })
                                                            .child(
                                                                Icon::new(Glyph::FileText)
                                                                    .size(px(14.)),
                                                            )
                                                            .when(
                                                                toolbar_mode_extra_fits(
                                                                    surface_width,
                                                                ),
                                                                |d| {
                                                                    d.child(self.tr("计划", "Plan"))
                                                                },
                                                            ),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_plan_mode(cx);
                                                    })),
                                            )
                                            .child(
                                                composer_toolbar::button("reasoning-effort-picker")
                                                    .ghost()
                                                    .tooltip(self.tr(
                                                        "思考深度 (Reasoning Effort)",
                                                        "Reasoning Effort",
                                                    ))
                                                    .disabled(self.is_executing)
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(self.ui_text(12.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(
                                                                Icon::new(Glyph::Brain)
                                                                    .size(px(14.)),
                                                            )
                                                            .when(
                                                                toolbar_mode_extra_fits(
                                                                    surface_width,
                                                                ),
                                                                |d| d.child(reasoning_label),
                                                            ),
                                                    )
                                                    .dropdown_menu_with_anchor(
                                                        Anchor::BottomLeft,
                                                        {
                                                            let app = cx.entity().downgrade();
                                                            let current =
                                                                self.preferences.reasoning_effort;
                                                            move |mut menu, _, _| {
                                                                for effort in pi_agent_core::ReasoningEffort::ALL {
                                                                    let app = app.clone();
                                                                    let label = if is_zh {
                                                                        effort.label_zh()
                                                                    } else {
                                                                        effort.label_en()
                                                                    };
                                                                    menu = menu.item(
                                                                        PopupMenuItem::new(label)
                                                                            .checked(
                                                                                current == effort,
                                                                            )
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    let _ = app.update(cx, |this, cx| {
                                                                                        this.set_reasoning_effort(effort, cx);
                                                                                    });
                                                                                },
                                                                            ),
                                                                    );
                                                                }
                                                                menu
                                                            }
                                                        },
                                                    ),
                                            )
                                            .child({
                                                let tier = self.preferences.service_tier.trim();
                                                let tier_active = tier == "priority" || tier == "flex";
                                                let tier_lbl = match tier {
                                                    "priority" => self.tr("⚡ Fast", "⚡ Fast"),
                                                    "flex" => self.tr("Flex", "Flex"),
                                                    _ => self.tr("Auto", "Auto"),
                                                };
                                                composer_toolbar::button("composer-fast-tier")
                                                    .ghost()
                                                    .when(tier == "priority", |b| {
                                                        b.border_color(rgb(c.link))
                                                            .bg(rgba(c.card_user_bg))
                                                    })
                                                    .tooltip(self.tr(
                                                        "推理通道：点击切换 Auto / Fast (priority) / Flex (/fast)",
                                                        "Service tier: click to cycle Auto / Fast (priority) / Flex (/fast)",
                                                    ))
                                                    .disabled(self.is_executing)
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(11.))
                                                            .text_color(if tier_active {
                                                                gpui::Hsla::from(rgb(c.link))
                                                            } else {
                                                                gpui::Hsla::from(rgba(c.foreground_subtle))
                                                            })
                                                            .child(tier_lbl),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.cycle_service_tier(cx);
                                                    }))
                                            })
                                            .child({
                                                let eff_sandbox = self.effective_sandbox_config();
                                                let sb_label = if is_zh {
                                                    eff_sandbox.mode.label_zh()
                                                } else {
                                                    eff_sandbox.mode.label_en()
                                                };
                                                let app = cx.entity().downgrade();
                                                let net_lbl = if eff_sandbox.allow_network {
                                                    self.tr("联网: 开", "Net: On")
                                                } else {
                                                    self.tr("联网: 关", "Net: Off")
                                                };
                                                composer_toolbar::button("composer-sandbox-mode")
                                                    .ghost()
                                                    .tooltip(self.tr("沙箱执行策略 (OS Sandbox)", "Execution Sandbox"))
                                                    .disabled(self.is_executing)
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(self.ui_text(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(sb_label),
                                                    )
                                                    .dropdown_menu_with_anchor(
                                                        Anchor::BottomLeft,
                                                        move |mut menu, _, _| {
                                                            for mode in pi_agent_core::SandboxMode::ALL {
                                                                let app = app.clone();
                                                                let lbl = if is_zh {
                                                                    mode.label_zh()
                                                                } else {
                                                                    mode.label_en()
                                                                };
                                                                menu = menu.item(
                                                                    PopupMenuItem::new(lbl)
                                                                        .checked(eff_sandbox.mode == mode)
                                                                        .on_click(move |_, _, cx| {
                                                                            let _ = app.update(cx, |this, cx| {
                                                                                this.set_sandbox_mode(mode, cx);
                                                                            });
                                                                        }),
                                                                );
                                                            }
                                                            let app_net = app.clone();
                                                            let next_net = !eff_sandbox.allow_network;
                                                            menu.item(
                                                                PopupMenuItem::new(net_lbl)
                                                                    .checked(eff_sandbox.allow_network)
                                                                    .on_click(move |_, _, cx| {
                                                                        let _ = app_net.update(cx, |this, cx| {
                                                                            this.set_sandbox_allow_network(next_net, cx);
                                                                        });
                                                                    }),
                                                            )
                                                        },
                                                    )
                                            }))
                                            .child(
                                                composer_toolbar::button("composer-best-of-n")
                                                    .ghost()
                                                    .selected(self.aux_ui.best_of_n > 1)
                                                    .disabled(self.is_executing)
                                                    .tooltip(self.tr(
                                                        "切换 Best-of-N 并行 Worktree 多方案竞技 (1x/2x/3x/4x)",
                                                        "Cycle Best-of-N parallel worktree arena (1x/2x/3x/4x)",
                                                    ))
                                                    .child(format!("×{}", self.aux_ui.best_of_n))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.aux_ui.best_of_n = match this.aux_ui.best_of_n {
                                                            1 => 2,
                                                            2 => 3,
                                                            3 => 4,
                                                            _ => 1,
                                                        };
                                                        cx.notify();
                                                    })),
                                            )
                                            .when(self.aux_ui.best_of_n > 1, |row| {
                                                row.child(
                                                    div().w(px(160.)).child(
                                                        Input::new(&self.aux_ui.arena_models_input).h(px(26.)),
                                                    ),
                                                )
                                            })
                                            .child(
                                                composer_toolbar::button("composer-prompt-library")
                                                    .ghost()
                                                    .selected(self.skill_prompt.prompt_library_open)
                                                    .tooltip(self.tr(
                                                        "团队提示词库 (.codex/prompts/*.md) 与 {{var}} 动态填槽",
                                                        "Team Prompt Library (.codex/prompts/*.md) & {{var}} fill",
                                                    ))
                                                    .child(self.tr("模板库", "Prompts"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_prompt_library(cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        composer_toolbar::trailing()
                                            .child(
                                                composer_toolbar::button("model-picker")
                                                    .ghost()
                                                    .pl(px(8.))
                                                    .pr(px(6.))
                                                    .when(toolbar_fit.model_compact, |button| {
                                                        button.px(px(6.))
                                                    })
                                                    .accessibility_label(
                                                        self.tr("选择模型", "Select model"),
                                                    )
                                                    .tooltip(model_label.clone())
                                                    .child(composer_toolbar::model_content(
                                                        model_label.clone(), toolbar_fit.model_compact,
                                                        self.ui_text(14.), c,
                                                    ))
                                                    .w(toolbar_fit.model_width)
                                                    .min_w_0()
                                                    .disabled(self.is_executing)
                                                    .dropdown_menu_with_anchor(
                                                        Anchor::BottomCenter,
                                                        {
                                                            let app = cx.entity().downgrade();
                                                            move |mut menu, _, cx| {
                                                                let snapshot = app.upgrade().map(|app| {
                                                                    let read = app.read(cx);
                                                                    let active_key = read
                                                                        .provider_ui
                                                                        .provider_registry
                                                                        .active_model()
                                                                        .map(|m| m.key.clone());
                                                                    let enabled_models = read
                                                                        .provider_ui
                                                                        .provider_registry
                                                                        .enabled_models();
                                                                    let existing_ids: std::collections::HashSet<String> = if !enabled_models.is_empty() {
                                                                        enabled_models
                                                                            .iter()
                                                                            .map(|m| m.model_id.clone())
                                                                            .collect()
                                                                    } else {
                                                                        MODELS
                                                                            .iter()
                                                                            .map(|(_, id)| (*id).to_string())
                                                                            .collect()
                                                                    };
                                                                    let items: Vec<(String, String)> = enabled_models
                                                                        .into_iter()
                                                                        .map(|m| {
                                                                            let src = read
                                                                                .provider_ui
                                                                                .provider_registry
                                                                                .source_label(&m.source);
                                                                            (
                                                                                m.key.clone(),
                                                                                format!("{} · {src}", m.display_name),
                                                                            )
                                                                        })
                                                                        .collect();
                                                                    let catalog_models: Vec<(String, String)> = read
                                                                        .codex_eco
                                                                        .codex_model_catalog
                                                                        .iter()
                                                                        .filter(|m| m.visibility.as_deref() != Some("hide"))
                                                                        .filter(|m| !existing_ids.contains(&m.slug))
                                                                        .take(24)
                                                                        .map(|m| (m.display_name.clone(), m.slug.clone()))
                                                                        .collect();
                                                                    (active_key, read.model_identifier.clone(), items, catalog_models)
                                                                });
                                                                if let Some((active_key, fallback_id, items, catalog_models)) = snapshot {
                                                                    if !items.is_empty() {
                                                                        for (key, label) in items {
                                                                            let app = app.clone();
                                                                            let checked = active_key.as_deref() == Some(key.as_str());
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(label)
                                                                                    .checked(checked)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let key = key.clone();
                                                                                        let _ = app.update(cx, |this, cx| {
                                                                                            this.select_managed_model(&key, window, cx);
                                                                                        });
                                                                                    }),
                                                                            );
                                                                        }
                                                                        if !catalog_models.is_empty() {
                                                                            menu = menu.item(PopupMenuItem::separator());
                                                                            for (name, id) in catalog_models {
                                                                                let app = app.clone();
                                                                                let model = id.clone();
                                                                                let display = name.clone();
                                                                                menu = menu.item(
                                                                                    PopupMenuItem::new(format!("{name} · Codex"))
                                                                                        .checked(fallback_id == id)
                                                                                        .on_click(move |_, window, cx| {
                                                                                            let _ = app.update(cx, |this, cx| {
                                                                                                this.select_codex_catalog_model(
                                                                                                    &model,
                                                                                                    &display,
                                                                                                    window,
                                                                                                    cx,
                                                                                                );
                                                                                            });
                                                                                        }),
                                                                                );
                                                                            }
                                                                        }
                                                                    } else {
                                                                        for (name, id) in MODELS {
                                                                            let app = app.clone();
                                                                            let model = id.to_string();
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(*name)
                                                                                    .checked(fallback_id == *id)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let _ = app.update(cx, |this, cx| {
                                                                                            if this.is_executing { return; }
                                                                                            this.model_identifier = model.clone();
                                                                                            this.preferences.model = model.clone();
                                                                                            this.persist_active_session();
                                                                                            this.settings_ui.settings_saved = false;
                                                                                            this.settings_ui.settings_model_input.update(cx, |input, cx| {
                                                                                                input.set_value(model.clone(), window, cx);
                                                                                            });
                                                                                            cx.notify();
                                                                                        });
                                                                                    }),
                                                                            );
                                                                        }
                                                                        for (name, id) in catalog_models {
                                                                            let app = app.clone();
                                                                            let model = id.clone();
                                                                            let display = name.clone();
                                                                            menu = menu.item(
                                                                                PopupMenuItem::new(format!("{name} (Codex)"))
                                                                                    .checked(fallback_id == id)
                                                                                    .on_click(move |_, window, cx| {
                                                                                        let _ = app.update(cx, |this, cx| {
                                                                                            this.select_codex_catalog_model(
                                                                                                &model,
                                                                                                &display,
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                        });
                                                                                    }),
                                                                            );
                                                                        }
                                                                    }
                                                                }
                                                                menu
                                                            }
                                                        },
                                                    ),
                                            )
                                            .child({
                                                let eff_model = self.effective_model_id();
                                                let ctx_usage = self.cached_context_usage(&eff_model);
                                                let pct = ctx_usage.usage_pct;
                                                let warn = pct >= 75;
                                                let bar_color = if warn {
                                                    rgb(c.workflow_error)
                                                } else {
                                                    rgb(c.link)
                                                };
                                                let fill_w = px(32. * (f32::from(pct) / 100.0).max(0.05));
                                                let tip = format!(
                                                    "{} / {} tokens ({pct}%) · ~${:.4} ({})",
                                                    compact_token_count(ctx_usage.estimated_tokens),
                                                    compact_token_count(ctx_usage.context_window),
                                                    ctx_usage.estimated_cost_usd,
                                                    self.tr("点击压缩", "Click to compact")
                                                );
                                                let _ = &token_label;
                                                Button::new("composer-context-usage")
                                                    .ghost()
                                                    .small()
                                                    .h(px(24.))
                                                    .px(px(6.))
                                                    .disabled(self.is_executing)
                                                    .tooltip(tip)
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(5.))
                                                            .child(
                                                                div()
                                                                    .w(px(32.))
                                                                    .h(px(5.))
                                                                    .rounded_full()
                                                                    .bg(rgba(c.card_border))
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        div()
                                                                            .w(fill_w)
                                                                            .h_full()
                                                                            .bg(bar_color),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(self.ui_text(11.))
                                                                    .text_color(if warn {
                                                                        gpui::Hsla::from(rgb(c.workflow_error))
                                                                    } else {
                                                                        gpui::Hsla::from(rgba(c.foreground_subtle))
                                                                    })
                                                                    .child(format!("{pct}%")),
                                                            ),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.compact_active_session(None, cx);
                                                    }))
                                            })
                                            .child({
                                                let draft_val = self.input_state.read(cx).value();
                                                let draft_tok = estimate_draft_tokens(draft_val.as_ref());
                                                let draft_lines = if draft_val.is_empty() {
                                                    0usize
                                                } else {
                                                    draft_val.lines().count().max(1)
                                                };
                                                div()
                                                    .when(draft_tok > 0, |d| {
                                                        d.px(px(4.))
                                                            .text_size(self.ui_text(10.5))
                                                            .text_color(rgba(c.foreground_subtlest))
                                                            .child(format!(
                                                                "~{} · {}L",
                                                                compact_token_count(draft_tok),
                                                                draft_lines
                                                            ))
                                                    })
                                            })
                                            .when(self.is_executing, |row| {
                                                let input_empty = self
                                                    .input_state
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .is_empty();
                                                row.child(
                                                    Button::new("steer-run")
                                                        .ghost()
                                                        .small()
                                                        .h(px(28.))
                                                        .px(px(8.))
                                                        .rounded(px(8.))
                                                        .disabled(input_empty)
                                                        .tooltip(self.tr(
                                                            "中途纠偏：立即注入当前运行循环",
                                                            "Steer: inject instruction into current turn",
                                                        ))
                                                        .child(
                                                            div()
                                                                .h_flex()
                                                                .items_center()
                                                                .gap(px(4.))
                                                                .text_size(self.ui_text(12.))
                                                                .child(Icon::new(Glyph::ArrowUp).size(px(13.)))
                                                                .child(self.tr("纠偏", "Steer")),
                                                        )
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.steer_active_run(window, cx);
                                                        })),
                                                )
                                                .child(
                                                    composer_toolbar::icon_button(
                                                        "enqueue",
                                                        Glyph::Plus,
                                                    )
                                                    .ghost()
                                                    .accessibility_label(self.tr("加入队列", "Queue message"))
                                                    .tooltip(self.tr("加入队列", "Queue message"))
                                                    .disabled(
                                                        input_empty
                                                            && attached_images.is_empty()
                                                            && attached_pasted.is_empty(),
                                                    )
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.enqueue_follow_up_prompt(
                                                                desktop_state::QueuedPromptMode::AfterTurn,
                                                                window,
                                                                cx,
                                                            )
                                                        },
                                                    )),
                                                )
                                            })
                                            .child(if self.is_executing {
                                                composer_toolbar::icon_button("stop", Glyph::Square)
                                                    .secondary()
                                                    .accessibility_label(self.tr("停止", "Stop"))
                                                    .tooltip(self.tr("停止", "Stop"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.stop_run(cx)
                                                    }))
                                            } else {
                                                let dark = Theme::global(cx).is_dark();
                                                let brand_btn = if dark {
                                                    ButtonCustomVariant::new(cx)
                                                        .color(rgb(0xffffff).into())
                                                        .foreground(rgb(0x000000).into())
                                                        .hover(rgba(0xffffffcc).into())
                                                        .active(rgba(0xffffffe6).into())
                                                } else {
                                                    ButtonCustomVariant::new(cx)
                                                        .color(rgb(0x000000).into())
                                                        .foreground(rgb(0xffffff).into())
                                                        .hover(rgba(0x000000cc).into())
                                                        .active(rgba(0x000000e6).into())
                                                };
                                                composer_toolbar::icon_button("send", Glyph::ArrowUp)
                                                    .custom(brand_btn)
                                                    .accessibility_label(self.t().send_btn)
                                                    .tooltip(self.t().send_btn)
                                                    .disabled(
                                                        self.input_state
                                                            .read(cx)
                                                            .value()
                                                            .trim()
                                                            .is_empty()
                                                            && attached_images.is_empty()
                                                            && attached_pasted.is_empty(),
                                                    )
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.trigger_send(window, cx)
                                                        },
                                                    ))
                                            }),
                                    ),
                            )
    }
}
