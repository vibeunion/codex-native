use super::*;

impl PiDesktopApp {
    pub(super) fn clone_repo_modal_overlay(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let raw_input = self.ws_ops.clone_repo_input.read(cx).value().to_string();
        let trimmed_input = raw_input.trim();
        let clipboard_badge = self.ws_ops.clone_repo_prefilled_from_clipboard
            && crate::github::detect_github_clone_url(trimmed_input).is_some();
        let dest_parent = if self.ws_ops.clone_repo_dest_parent.as_os_str().is_empty() {
            self.workspace_dir
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| self.workspace_dir.clone())
        } else {
            self.ws_ops.clone_repo_dest_parent.clone()
        };
        let dest_full = dest_parent.display().to_string();
        let dest_compact = compact_display_path(&dest_parent);
        let target_preview = crate::github::normalize_github_clone_url(trimmed_input)
            .ok()
            .map(|(_, repo_name)| dest_parent.join(repo_name).display().to_string());
        let submit_disabled = self.ws_ops.clone_repo_busy || trimmed_input.is_empty();
        let has_proxy = !self.preferences.proxy.is_empty();

        div()
            .id("clone-repo-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000066))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(96.))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_clone_repo_modal(window, cx);
            }))
            .child(
                div()
                    .id("clone-repo-modal-card")
                    .w(px(480.))
                    .max_w(px(520.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.panel_bg))
                    .shadow_xl()
                    .v_flex()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Icon::new(Glyph::GitBranch)
                                            .size(px(15.))
                                            .text_color(rgb(c.link))
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(14.))
                                            .font_semibold()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "从 GitHub 克隆项目",
                                                "Clone GitHub Repository",
                                            )),
                                    ),
                            )
                            .child(
                                icon_button("close-clone-repo-modal", "Esc", Glyph::X).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.close_clone_repo_modal(window, cx);
                                    }),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .p_4()
                            .v_flex()
                            .gap(px(14.))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.))
                                                    .font_medium()
                                                    .text_color(rgb(c.text_primary))
                                                    .child(self.tr("仓库地址", "Repository")),
                                            )
                                            .when(clipboard_badge, |row| {
                                                row.child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(999.))
                                                        .bg(rgba(c.card_user_bg))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(c.link))
                                                        .child(self.tr(
                                                            "已从剪贴板识别",
                                                            "Detected from clipboard",
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(Input::new(&self.ws_ops.clone_repo_input).h(px(32.)))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(self.tr(
                                                "支持 owner/repo、HTTPS 或 SSH 地址",
                                                "Supports owner/repo, HTTPS, or SSH URLs",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .font_medium()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr("保存到目录", "Save into folder")),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .id("clone-repo-dest-path")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(32.))
                                                    .px(px(10.))
                                                    .rounded(px(6.))
                                                    .border_1()
                                                    .border_color(rgba(c.settings_border))
                                                    .bg(rgb(c.card_bg))
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .tooltip(move |window, cx| {
                                                        gpui_kit::component::tooltip::Tooltip::new(
                                                            dest_full.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .child(
                                                        Icon::new(Glyph::Folder)
                                                            .size(px(14.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .flex_shrink_0(),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex_1()
                                                            .truncate()
                                                            .text_size(self.ui_text(12.))
                                                            .text_color(rgb(c.text_primary))
                                                            .child(dest_compact),
                                                    ),
                                            )
                                            .child(
                                                Button::new("clone-repo-pick-dir")
                                                    .secondary()
                                                    .small()
                                                    .h(px(32.))
                                                    .disabled(
                                                        self.ws_ops.clone_repo_selecting_dir
                                                            || self.ws_ops.clone_repo_busy,
                                                    )
                                                    .child(self.tr("选择目录...", "Browse..."))
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.pick_clone_repo_dest_dir(
                                                                window, cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
                                    .when_some(target_preview, |col, full_target| {
                                        let preview_text = match self.language {
                                            Language::Chinese => {
                                                format!("将克隆至：{full_target}")
                                            }
                                            Language::English => {
                                                format!("Will clone into: {full_target}")
                                            }
                                        };
                                        col.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtlest))
                                                .truncate()
                                                .child(preview_text),
                                        )
                                    }),
                            )
                            .when(!self.ws_ops.clone_repo_notice.is_empty(), |col| {
                                col.child(
                                    div()
                                        .px(px(10.))
                                        .py(px(8.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(self.ui_text(12.))
                                        .text_color(if self.ws_ops.clone_repo_error {
                                            rgb(c.workflow_error)
                                        } else {
                                            rgba(c.foreground_subtle)
                                        })
                                        .child(self.ws_ops.clone_repo_notice.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .border_t_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .truncate()
                                    .when(has_proxy, |d| {
                                        d.child(self.tr(
                                            "将应用当前网络代理 / 镜像设置",
                                            "Will use configured proxy / mirror",
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("clone-repo-cancel-btn")
                                            .ghost()
                                            .small()
                                            .child(self.tr("取消", "Cancel"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.close_clone_repo_modal(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("clone-repo-submit-btn")
                                            .primary()
                                            .small()
                                            .disabled(submit_disabled)
                                            .child(if self.ws_ops.clone_repo_busy {
                                                self.tr("克隆中...", "Cloning...")
                                            } else {
                                                self.tr("克隆并打开", "Clone & Open")
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.clone_github_repo_from_input(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}
