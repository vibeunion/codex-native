use super::*;

impl PiDesktopApp {
    pub(super) fn append_github_more_tools(
        &self,
        col: gpui::Stateful<Div>,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        col
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .pt_2()
                    .child(
                        Button::new("gh-more-tools-toggle-btn")
                            .ghost()
                            .xsmall()
                            .selected(self.gh.gh_more_tools_open)
                            .child(self.tr(
                                "更多 GitHub 工具 (Releases / 安全 / 检索 / 部署 / Insights)",
                                "More GitHub Tools (Releases / Security / Search / Deployments / Insights)",
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_gh_more_tools_action(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgba(colors.foreground_subtle))
                            .child(if self.gh.gh_more_tools_open {
                                self.tr("收起", "Hide")
                            } else {
                                self.tr("按需展开", "Expand")
                            }),
                    ),
            )
            .when(self.gh.gh_more_tools_open, |more_col| {
                more_col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .v_flex()
                        .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-ci-env-toggle")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_ci_env_open)
                                    .child(format!(
                                        "{} ({} Vars / {} Secrets / {} Envs)",
                                        self.tr("Actions 变量、Secrets 键名与环境", "CI Variables, Secrets & Envs"),
                                        self.gh.gh_repo_variables.len(),
                                        self.gh.gh_repo_secrets.len(),
                                        self.gh.gh_repo_environments.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_ci_env_open = !this.gh.gh_ci_env_open;
                                        if this.gh.gh_ci_env_open
                                            && this.gh.gh_repo_variables.is_empty()
                                            && this.gh.gh_repo_secrets.is_empty()
                                        {
                                            this.refresh_gh_ci_env_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("gh-ci-env-refresh")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_ci_env_busy)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_ci_env_open = true;
                                        this.refresh_gh_ci_env_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_ci_env_open, |card| {
                        card.child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .when_some(self.gh.gh_var_name_input.as_ref(), |r, inp| {
                                        r.child(div().w(px(110.)).child(Input::new(inp).h(px(24.))))
                                    })
                                    .when_some(self.gh.gh_var_value_input.as_ref(), |r, inp| {
                                        r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                    })
                                    .child(
                                    Button::new("gh-var-save-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.gh.gh_ci_env_busy)
                                        .child(self.tr("保存 Var", "Set Var"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_gh_repo_variable_action(window, cx);
                                        })),
                                ),
                        )
                        .children(self.gh.gh_repo_variables.iter().map(|v| {
                            let vname = v.name.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .child(format!("[VAR] {} = {}", v.name, v.value)),
                                )
                                .child(
                                    Button::new(format!("gh-var-del-{}", v.name))
                                        .danger()
                                        .xsmall()
                                        .disabled(self.gh.gh_ci_env_busy)
                                        .child("×")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_gh_repo_variable_action(vname.clone(), cx);
                                        })),
                                )
                        }))
                        .when(!self.gh.gh_repo_secrets.is_empty(), |c| {
                            c.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(self.gh.gh_repo_secrets.iter().map(|sec| {
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.card_user_bg))
                                            .text_size(px(10.))
                                            .child(format!("🔑 {}", sec.name))
                                    })),
                            )
                        })
                        .when(!self.gh.gh_repo_environments.is_empty(), |c| {
                            c.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(self.gh.gh_repo_environments.iter().map(|env| {
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.card_user_bg))
                                            .text_size(px(10.))
                                            .child(format!("Env: {}", env.name))
                                    })),
                            )
                        })
                    }),
            )
            .child(
                div()
                    .pt_2()
                    .text_size(px(12.))
                    .font_medium()
                    .text_color(rgba(colors.foreground_subtle))
                    .child(format!("GitHub Releases ({})", self.gh.gh_releases.len())),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .when_some(self.gh.inputs.as_ref(), |card, gh_inputs| {
                        card.child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .w(px(90.))
                                        .child(Input::new(&gh_inputs.gh_release_tag_input).h(px(24.))),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&gh_inputs.gh_release_title_input).h(px(24.))),
                                )
                                .child(
                                    Button::new("gh-release-draft-btn")
                                        .ghost()
                                        .xsmall()
                                        .selected(self.gh.gh_release_draft)
                                        .child("Draft")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.gh.gh_release_draft = !this.gh.gh_release_draft;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("gh-release-create-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.gh.gh_loading)
                                        .child(self.tr("发布 Release", "Publish"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_gh_release_action(window, cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(div().flex_1().child(Input::new(&gh_inputs.gh_release_notes_input).h(px(24.))))
                                .child(
                                    Button::new("gh-rel-auto-changelog-btn")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("从 Tag 生成", "Auto Changelog"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.generate_gh_release_notes_from_git_tags_action(
                                                window, cx,
                                            );
                                        })),
                                ),
                        )
                    })
                    .when(!self.gh.gh_releases.is_empty(), |col| {
                        col.children(self.gh.gh_releases.iter().take(6).map(|rel| {
                            let url = rel.url.clone();
                            let tag = rel.tag_name.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .pt(px(2.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.))
                                        .child(format!(
                                            "{} · {}{}",
                                            rel.tag_name,
                                            rel.name,
                                            if rel.is_draft { " [draft]" } else { "" }
                                        )),
                                )
                                .child({
                                    let asset_tag = tag.clone();
                                    Button::new(format!("gh-rel-assets-{tag}"))
                                        .ghost()
                                        .xsmall()
                                        .selected(
                                            self.gh.gh_release_assets_tag.as_deref()
                                                == Some(tag.as_str()),
                                        )
                                        .child("Assets")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.inspect_gh_release_assets_action(
                                                asset_tag.clone(),
                                                cx,
                                            );
                                        }))
                                })
                                .when(!url.is_empty(), |r| {
                                    r.child(
                                        Button::new(format!("gh-rel-open-{tag}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::ExternalLink)
                                            .on_click(move |_, _, _| {
                                                let _ = crate::open_external::open_external_url(&url);
                                            }),
                                    )
                                })
                        }))
                    })
                    .when_some(self.gh.gh_release_assets_tag.clone(), |col, active_tag| {
                        let up_tag = active_tag.clone();
                        col.child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(colors.card_user_bg))
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_semibold()
                                        .child(format!(
                                            "{active_tag} Assets ({})",
                                            self.gh.gh_release_assets.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .when_some(self.gh.gh_release_upload_path_input.as_ref(), |r, inp| {
                                            r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                        })
                                        .child(
                                            Button::new("gh-rel-upload-asset-btn")
                                                .secondary()
                                                .xsmall()
                                                .disabled(self.gh.gh_release_assets_busy)
                                                .child(self.tr("上传产物", "Upload"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.upload_gh_release_asset_action(
                                                        up_tag.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                                .children(self.gh.gh_release_assets.iter().enumerate().map(|(aidx, ast)| {
                                    let dl_tag = active_tag.clone();
                                    let dl_name = ast.name.clone();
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
                                                .text_size(px(10.))
                                                .child(format!(
                                                    "{} · {} KB · {} dl",
                                                    ast.name,
                                                    ast.size / 1024,
                                                    ast.download_count
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("gh-rel-dl-{aidx}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.gh.gh_release_assets_busy)
                                                .child(self.tr("下载", "Download"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.download_gh_release_asset_action(
                                                        dl_tag.clone(),
                                                        dl_name.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-inbox-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_inbox_open)
                                    .child(format!(
                                        "{} ({} PR / {} Msg)",
                                        self.tr("待我评审 PR & 通知收件箱", "Review Requests & Notifications"),
                                        self.gh.gh_review_requested_prs.len(),
                                        self.gh.gh_notifications.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_inbox_open = !this.gh.gh_inbox_open;
                                        if this.gh.gh_inbox_open
                                            && this.gh.gh_review_requested_prs.is_empty()
                                            && this.gh.gh_notifications.is_empty()
                                        {
                                            this.refresh_gh_inbox_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("gh-inbox-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_inbox_open = true;
                                        this.refresh_gh_inbox_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_inbox_open, |col| {
                        col.when(!self.gh.gh_inbox_notice.is_empty(), |c| {
                            c.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.gh.gh_inbox_notice.clone()),
                            )
                        })
                        .children(self.gh.gh_review_requested_prs.iter().take(6).map(|pr| {
                            let num = pr.number;
                            let pr_ai = pr.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(4.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.))
                                        .child(format!("#{} {} (@{})", pr.number, pr.title, pr.author)),
                                )
                                .child(
                                    Button::new(format!("gh-req-diff-{num}"))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("审阅", "Diff"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.load_pr_diff_into_review(num, cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("gh-req-ai-{num}"))
                                        .primary()
                                        .xsmall()
                                        .child("AI Review")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.review_pr_with_ai(pr_ai.clone(), cx);
                                        })),
                                )
                        }))
                        .children(self.gh.gh_notifications.iter().take(8).map(|nt| {
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .px(px(6.))
                                .py(px(2.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .text_color(if nt.unread {
                                            rgb(colors.text_primary)
                                        } else {
                                            rgba(colors.foreground_subtle)
                                        })
                                        .child(format!(
                                            "{}[{}] {} · {}",
                                            if nt.unread { "● " } else { "" },
                                            nt.reason,
                                            nt.title,
                                            nt.repo
                                        )),
                                )
                        }))
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-security-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_security_open)
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("安全告警 (Dependabot / CodeQL)", "Security Alerts"),
                                        self.gh.gh_security_alerts.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_security_open = !this.gh.gh_security_open;
                                        if this.gh.gh_security_open && this.gh.gh_security_alerts.is_empty() {
                                            this.refresh_gh_security_alerts_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("gh-security-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("扫描", "Scan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_security_open = true;
                                        this.refresh_gh_security_alerts_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_security_open, |col| {
                        col.when(!self.gh.gh_security_notice.is_empty(), |c| {
                            c.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.gh.gh_security_notice.clone()),
                            )
                        })
                        .children(self.gh.gh_security_alerts.iter().take(10).map(|al| {
                            let al_fix = al.clone();
                            let url = al.html_url.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(4.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .child(format!(
                                            "[{} · {}] #{} {} ({})",
                                            al.source, al.severity, al.number, al.title, al.package_or_rule
                                        )),
                                )
                                .when(!url.is_empty(), |r| {
                                    r.child(
                                        Button::new(format!("gh-sec-open-{}-{}", al.source, al.number))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::ExternalLink)
                                            .on_click(move |_, _, _| {
                                                let _ = crate::open_external::open_external_url(&url);
                                            }),
                                    )
                                })
                                .child(
                                    Button::new(format!("gh-sec-fix-{}-{}", al.source, al.number))
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("AI 修复", "Fix with AI"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.fix_gh_security_alert_with_ai_action(
                                                al_fix.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                        }))
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-gists-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_gists_open)
                                    .child(format!("{} ({})", self.tr("我的 Gists", "My Gists"), self.gh.gh_gists.len()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_gists_open = !this.gh.gh_gists_open;
                                        if this.gh.gh_gists_open && this.gh.gh_gists.is_empty() {
                                            this.refresh_gh_gists_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("gh-gists-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_gists_busy)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_gists_open = true;
                                        this.refresh_gh_gists_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_gists_open, |col| {
                        col.children(self.gh.gh_gists.iter().take(12).map(|g| {
                            let gid_view = g.id.clone();
                            let gid_del = g.id.clone();
                            let confirming = self.gh.gh_gist_confirm_delete.as_deref() == Some(g.id.as_str());
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .child(format!("[{}] {} · {}", g.visibility, g.description, g.files_summary)),
                                )
                                .child(
                                    Button::new(format!("gh-gist-view-{}", g.id))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("预览", "View"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.view_gh_gist_action(gid_view.clone(), cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("gh-gist-del-{}", g.id))
                                        .danger()
                                        .xsmall()
                                        .child(if confirming { self.tr("确认?", "Confirm?") } else { self.tr("删除", "Del") })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_gh_gist_action(gid_del.clone(), cx);
                                        })),
                                )
                        }))
                        .when_some(self.gh.gh_gist_preview.as_ref(), |c, (gid, raw)| {
                            c.child(
                                div()
                                    .v_flex()
                                    .gap(px(4.))
                                    .p(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgba(colors.card_user_bg))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(div().text_size(px(10.5)).font_semibold().child(format!("Gist {gid}")))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(4.))
                                                    .child(
                                                        Button::new("gh-gist-insert-chip")
                                                            .secondary()
                                                            .xsmall()
                                                            .child(self.tr("插为片段芯片", "Insert Chip"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.insert_gist_preview_as_chip_action(cx);
                                                            })),
                                                    )
                                                    .child(
                                                        Button::new("gh-gist-copy-raw")
                                                            .ghost()
                                                            .xsmall()
                                                            .child(self.tr("复制", "Copy"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if let Some((_, raw)) = this.gh.gh_gist_preview.as_ref() {
                                                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(raw.clone()));
                                                                    this.status_message = "Copied Gist contents".into();
                                                                    cx.notify();
                                                                }
                                                            })),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("gh-gist-preview-scroll")
                                            .max_h(px(120.))
                                            .overflow_y_scroll()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(10.))
                                            .child(raw.chars().take(2000).collect::<String>()),
                                    ),
                            )
                        })
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-milestones-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_milestones_open)
                                    .child(format!("Milestones ({})", self.gh.gh_milestones.len()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_milestones_open = !this.gh.gh_milestones_open;
                                        if this.gh.gh_milestones_open && this.gh.gh_milestones.is_empty() {
                                            this.refresh_gh_milestones_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("gh-milestones-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_milestones_busy)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_milestones_open = true;
                                        this.refresh_gh_milestones_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_milestones_open, |col| {
                        col.child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .when_some(self.gh.gh_milestone_title_input.as_ref(), |r, inp| {
                                        r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                    })
                                    .when_some(self.gh.gh_milestone_due_input.as_ref(), |r, inp| {
                                        r.child(div().w(px(110.)).child(Input::new(inp).h(px(24.))))
                                    })
                                    .child(
                                    Button::new("gh-ms-create-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.gh.gh_milestones_busy)
                                        .child(self.tr("新建", "Create"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_gh_milestone_action(window, cx);
                                        })),
                                ),
                        )
                        .children(self.gh.gh_milestones.iter().map(|ms| {
                            let num = ms.number;
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .child(format!(
                                            "#{} {} · {} open / {} closed{}",
                                            ms.number,
                                            ms.title,
                                            ms.open_issues,
                                            ms.closed_issues,
                                            if ms.due_on.is_empty() { String::new() } else { format!(" · due {}", ms.due_on) }
                                        )),
                                )
                                .child(
                                    Button::new(format!("gh-ms-close-{}", ms.number))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.gh.gh_milestones_busy)
                                        .child(self.tr("关闭", "Close"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.close_gh_milestone_action(num, cx);
                                        })),
                                )
                        }))
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-labels-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_labels_open)
                                    .child(format!("Labels ({})", self.gh.gh_labels.len()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_labels_open = !this.gh.gh_labels_open;
                                        if this.gh.gh_labels_open && this.gh.gh_labels.is_empty() {
                                            this.refresh_gh_labels_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("gh-labels-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_labels_busy)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_labels_open = true;
                                        this.refresh_gh_labels_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_labels_open, |col| {
                        col.child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .when_some(self.gh.gh_label_name_input.as_ref(), |r, inp| {
                                        r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                    })
                                    .when_some(self.gh.gh_label_color_input.as_ref(), |r, inp| {
                                        r.child(div().w(px(74.)).child(Input::new(inp).h(px(24.))))
                                    })
                                    .when_some(self.gh.gh_label_desc_input.as_ref(), |r, inp| {
                                        r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                    })
                                    .child(
                                    Button::new("gh-label-create-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.gh.gh_labels_busy)
                                        .child(self.tr("保存", "Save"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_gh_label_action(window, cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .id("gh-labels-scroll")
                                .max_h(px(140.))
                                .overflow_y_scroll()
                                .v_flex()
                                .gap(px(3.))
                                .children(self.gh.gh_labels.iter().enumerate().map(|(lidx, lbl)| {
                                    let lname_add = lbl.name.clone();
                                    let lname_del = lbl.name.clone();
                                    let confirming = self.gh.gh_label_confirm_delete.as_deref()
                                        == Some(lbl.name.as_str());
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(4.))
                                        .bg(rgba(colors.card_user_bg))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(10.5))
                                                .child(format!(
                                                    "#{} · {}{}",
                                                    lbl.color,
                                                    lbl.name,
                                                    if lbl.description.is_empty() {
                                                        String::new()
                                                    } else {
                                                        format!(" — {}", lbl.description)
                                                    }
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("gh-lbl-add-issue-{lidx}"))
                                                .ghost()
                                                .xsmall()
                                                .child("+ Issue")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.append_label_to_new_issue_action(
                                                        lname_add.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("gh-lbl-del-{lidx}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.gh.gh_labels_busy)
                                                .child(if confirming {
                                                    self.tr("确认?", "Confirm?")
                                                } else {
                                                    self.tr("删", "Del")
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_gh_label_action(
                                                        lname_del.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-discussions-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_discussions_open)
                                    .child(format!("Discussions ({})", self.gh.gh_discussions.len()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_discussions_open = !this.gh.gh_discussions_open;
                                        if this.gh.gh_discussions_open && this.gh.gh_discussions.is_empty() {
                                            this.refresh_gh_discussions_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("gh-discussions-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_discussions_busy)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_discussions_open = true;
                                        this.refresh_gh_discussions_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_discussions_open, |col| {
                        let selected_disc = self
                            .gh.gh_discussion_selected
                            .and_then(|num| self.gh.gh_discussions.iter().find(|d| d.number == num))
                            .or_else(|| self.gh.gh_discussions.first())
                            .cloned();
                        col.when(!self.gh.gh_discussions_notice.is_empty(), |c| {
                            c.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.gh.gh_discussions_notice.clone()),
                            )
                        })
                        .children(self.gh.gh_discussions.iter().take(10).map(|d| {
                            let dnum = d.number;
                            let is_sel = selected_disc.as_ref().is_some_and(|s| s.number == dnum);
                            Button::new(format!("gh-disc-sel-{dnum}"))
                                .ghost()
                                .xsmall()
                                .selected(is_sel)
                                .child(format!(
                                    "#{} [{}] {} ({} msg{})",
                                    d.number,
                                    d.category,
                                    d.title,
                                    d.comment_count,
                                    if d.answer_chosen { " · ✓" } else { "" }
                                ))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.gh.gh_discussion_selected = Some(dnum);
                                    this.notify_review(cx);
                                }))
                        }))
                        .when_some(selected_disc, |c, d| {
                            let dnum = d.number;
                            let did = d.id.clone();
                            let durl = d.url.clone();
                            c.child(
                                div()
                                    .p_2()
                                    .rounded(px(6.))
                                    .bg(rgba(colors.card_user_bg))
                                    .v_flex()
                                    .gap(px(4.))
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
                                                    .text_size(px(11.))
                                                    .font_semibold()
                                                    .child(format!("#{} · @{}", d.number, d.author)),
                                            )
                                            .child(
                                                Button::new("gh-disc-ask-ai-btn")
                                                    .secondary()
                                                    .xsmall()
                                                    .disabled(self.is_executing)
                                                    .child("Ask AI")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ask_ai_about_discussion_action(
                                                            dnum, cx,
                                                        );
                                                    })),
                                            )
                                            .when(!durl.is_empty(), |r| {
                                                r.child(
                                                    Button::new("gh-disc-open-url-btn")
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(Glyph::ExternalLink)
                                                        .on_click(move |_, _, _| {
                                                            let _ =
                                                                crate::open_external::open_external_url(
                                                                    &durl,
                                                                );
                                                        }),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("gh-discussion-detail-scroll")
                                            .max_h(px(150.))
                                            .overflow_y_scroll()
                                            .v_flex()
                                            .gap(px(3.))
                                            .text_size(px(10.5))
                                            .child(d.body.clone())
                                            .children(d.comments.iter().map(|cm| {
                                                div()
                                                    .pl_2()
                                                    .border_l_2()
                                                    .border_color(rgba(colors.card_border))
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(format!(
                                                        "@{} ({}): {}",
                                                        cm.author, cm.created_at, cm.body
                                                    ))
                                            })),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap(px(4.))
                                            .when_some(self.gh.gh_discussion_reply_input.as_ref(), |r, inp| {
                                                r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                            })
                                            .child(
                                                Button::new("gh-disc-reply-send-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .disabled(self.gh.gh_discussions_busy)
                                                    .child(self.tr("回复", "Reply"))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.reply_gh_discussion_action(
                                                                did.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    ),
                            )
                        })
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-search-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_search_open)
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("GitHub 检索", "GitHub Search"),
                                        self.gh.gh_search_hits.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_search_open = !this.gh.gh_search_open;
                                        this.notify_review(cx);
                                    })),
                            )
                            .when(self.gh.gh_search_open, |r| {
                                r.child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .children(
                                            [
                                                (github::GhSearchKind::Code, "Code"),
                                                (github::GhSearchKind::Issues, "Issues"),
                                                (github::GhSearchKind::Prs, "PRs"),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(kidx, (kind, lbl))| {
                                                Button::new(format!("gh-search-kind-{kidx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(self.gh.gh_search_kind == kind)
                                                    .child(lbl)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.gh.gh_search_kind = kind;
                                                        this.notify_review(cx);
                                                    }))
                                            }),
                                        )
                                        .child(
                                            Button::new("gh-search-repo-only")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.gh.gh_search_repo_only)
                                                .child(self.tr("仅本仓", "Repo"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.gh.gh_search_repo_only =
                                                        !this.gh.gh_search_repo_only;
                                                    this.notify_review(cx);
                                                })),
                                        ),
                                )
                            }),
                    )
                    .when(self.gh.gh_search_open, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .when_some(self.gh.gh_search_input.as_ref(), |r, inp| {
                                    r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                })
                                .child(
                                    Button::new("gh-search-go-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.gh.gh_search_busy)
                                        .child(self.tr("搜索", "Search"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_gh_search_action(cx);
                                        })),
                                ),
                        )
                        .when(!self.gh.gh_search_hits.is_empty(), |c| {
                            c.child(
                                div()
                                    .id("gh-search-results-scroll")
                                    .max_h(px(160.))
                                    .overflow_y_scroll()
                                    .v_flex()
                                    .gap(px(3.))
                                    .children(self.gh.gh_search_hits.iter().enumerate().map(|(hidx, hit)| {
                                        let h_ai = hit.clone();
                                        let h_url = hit.url.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.card_user_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(10.5))
                                                    .child(format!(
                                                        "{} · {} ({})",
                                                        hit.title, hit.repo, hit.subtitle
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("gh-sr-ai-{hidx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(self.is_executing)
                                                    .child("AI")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ask_ai_about_gh_search_hit_action(
                                                            h_ai.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .when(!h_url.is_empty(), |r| {
                                                r.child(
                                                    Button::new(format!("gh-sr-url-{hidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(Glyph::ExternalLink)
                                                        .on_click(move |_, _, _| {
                                                            let _ = crate::open_external::open_external_url(&h_url);
                                                        }),
                                                )
                                            })
                                    })),
                            )
                        })
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-deployments-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_deployments_open)
                                    .child(format!("Deployments ({})", self.gh.gh_deployments.len()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_deployments_open = !this.gh.gh_deployments_open;
                                        if this.gh.gh_deployments_open && this.gh.gh_deployments.is_empty() {
                                            this.refresh_gh_deployments_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .when(self.gh.gh_deployments_open, |r| {
                                r.child(
                                    Button::new("gh-deployments-refresh-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.gh.gh_deployments_busy)
                                        .child(self.tr("刷新", "Refresh"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_gh_deployments_action(cx);
                                        })),
                                )
                            }),
                    )
                    .when(self.gh.gh_deployments_open, |col| {
                        col.child(
                            div()
                                .id("gh-deployments-scroll")
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .v_flex()
                                .gap(px(4.))
                                .when(self.gh.gh_deployments.is_empty(), |b| {
                                    b.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(self.tr("暂无部署记录", "No deployments found")),
                                    )
                                })
                                .children(self.gh.gh_deployments.iter().enumerate().map(|(didx, dep)| {
                                    let prev_url = dep.target_url.clone();
                                    let log_url = dep.log_url.clone();
                                    let st_color = match dep.state.as_str() {
                                        "success" => colors.accent_green,
                                        "failure" | "error" => colors.workflow_error,
                                        _ => colors.workflow_active,
                                    };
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
                                                .text_size(px(10.5))
                                                .text_color(rgb(st_color))
                                                .child(format!(
                                                    "{} [{}] · {} ({})",
                                                    dep.environment, dep.state, dep.ref_name, dep.sha_short
                                                )),
                                        )
                                        .when(!prev_url.is_empty(), |r| {
                                            r.child(
                                                Button::new(format!("gh-dep-prev-{didx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child("Preview")
                                                    .on_click(move |_, _, _| {
                                                        let _ = crate::open_external::open_external_url(&prev_url);
                                                    }),
                                            )
                                        })
                                        .when(!log_url.is_empty(), |r| {
                                            r.child(
                                                Button::new(format!("gh-dep-log-{didx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child("Logs")
                                                    .on_click(move |_, _, _| {
                                                        let _ = crate::open_external::open_external_url(&log_url);
                                                    }),
                                            )
                                        })
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-rulesets-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_rulesets_open)
                                    .child(format!("Rulesets ({})", self.gh.gh_rulesets.len()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_rulesets_open = !this.gh.gh_rulesets_open;
                                        if this.gh.gh_rulesets_open && this.gh.gh_rulesets.is_empty() {
                                            this.refresh_gh_rulesets_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .when(self.gh.gh_rulesets_open, |r| {
                                r.child(
                                    Button::new("gh-rulesets-refresh-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.gh.gh_rulesets_busy)
                                        .child(self.tr("刷新", "Refresh"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_gh_rulesets_action(cx);
                                        })),
                                )
                            }),
                    )
                    .when(self.gh.gh_rulesets_open, |col| {
                        col.when(self.gh.gh_rulesets.is_empty(), |b| {
                            b.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.tr("暂无仓库规则集", "No rulesets configured")),
                            )
                        })
                        .children(self.gh.gh_rulesets.iter().map(|rs| {
                            div()
                                .text_size(px(10.5))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(format!(
                                    "{} ({}/{}) · {}",
                                    rs.name,
                                    rs.target,
                                    rs.enforcement,
                                    if rs.rules.is_empty() {
                                        "default".to_string()
                                    } else {
                                        rs.rules.join(", ")
                                    }
                                ))
                        }))
                    }),
            )
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("gh-insights-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_insights_open)
                                    .child(if let Some(ins) = &self.gh.gh_repo_insights {
                                        format!("Repo Insights ({}%)", ins.score_pct)
                                    } else {
                                        self.tr("仓库健康体检", "Repo Insights").into()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_insights_open = !this.gh.gh_insights_open;
                                        if this.gh.gh_insights_open && this.gh.gh_repo_insights.is_none() {
                                            this.refresh_gh_insights_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .when(self.gh.gh_insights_open, |r| {
                                let has_missing = self
                                    .gh.gh_repo_insights
                                    .as_ref()
                                    .is_some_and(|rep| rep.checks.iter().any(|(_, ok)| !ok));
                                r.child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .when(has_missing, |r2| {
                                            r2.child(
                                                Button::new("gh-insights-ai-docs-btn")
                                                    .secondary()
                                                    .xsmall()
                                                    .disabled(self.is_executing)
                                                    .child(self.tr("AI 补全缺失文档", "AI Scaffold Missing"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.scaffold_missing_repo_docs_ai(cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("gh-insights-refresh-btn")
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.gh.gh_insights_busy)
                                                .child(self.tr("扫描", "Scan"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.refresh_gh_insights_action(cx);
                                                })),
                                        ),
                                )
                            }),
                    )
                    .when(self.gh.gh_insights_open, |col| {
                        col.when_some(self.gh.gh_repo_insights.as_ref(), |box_col, ins| {
                            box_col
                                .child(
                                    div()
                                        .id("gh-insights-scroll")
                                        .max_h(px(180.))
                                        .overflow_y_scroll()
                                        .v_flex()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_wrap()
                                                .gap(px(4.))
                                                .children(ins.checks.iter().map(|(label, ok)| {
                                                    div()
                                                        .px(px(5.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgba(if *ok {
                                                            (colors.accent_green << 8) | 0x22
                                                        } else {
                                                            colors.destructive_surface
                                                        }))
                                                        .text_size(px(10.))
                                                        .text_color(rgb(if *ok {
                                                            colors.accent_green
                                                        } else {
                                                            colors.workflow_error
                                                        }))
                                                        .child(format!(
                                                            "{} {label}",
                                                            if *ok { "✓" } else { "✗" }
                                                        ))
                                                })),
                                        )
                                        .when(!ins.languages.is_empty(), |b| {
                                            let summary = ins
                                                .languages
                                                .iter()
                                                .map(|(l, pct)| format!("{l} {pct:.1}%"))
                                                .collect::<Vec<_>>()
                                                .join(" · ");
                                            b.child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(summary),
                                            )
                                        })
                                        .when(!ins.top_contributors.is_empty(), |b| {
                                            let contribs = ins
                                                .top_contributors
                                                .iter()
                                                .map(|(u, c)| format!("@{u} ({c})"))
                                                .collect::<Vec<_>>()
                                                .join(", ");
                                            b.child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(contribs),
                                            )
                                        }),
                                )
                        })
                    }),
                )
            })
    }
}
