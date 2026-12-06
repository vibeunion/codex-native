use super::*;

impl PiDesktopApp {
    pub(super) fn append_github_actions(
        &self,
        col: gpui::Stateful<Div>,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        col
            .child(
                div()
                    .pt_2()
                    .text_size(px(12.))
                    .font_medium()
                    .text_color(rgba(colors.foreground_subtle))
                    .child(format!(
                        "GitHub Actions Runs ({})",
                        self.gh.gh_workflow_runs.len()
                    )),
            )
            .when(self.gh.gh_more_tools_open, |col| {
                col.child(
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
                                .gap(px(4.))
                                .child(
                                    Button::new("gh-wf-audit-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_workflow_audit_open)
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("工作流安全审计", "Audit Workflows"),
                                        self.gh.gh_workflow_audit_findings.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_workflow_audit_open = !this.gh.gh_workflow_audit_open;
                                        if this.gh.gh_workflow_audit_open
                                            && this.gh.gh_workflow_audit_findings.is_empty()
                                        {
                                            this.audit_local_workflows_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("gh-wf-audit-run-btn")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr("扫描", "Scan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.audit_local_workflows_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_workflow_audit_open, |col| {
                        col.when(self.gh.gh_workflow_audit_findings.is_empty(), |c| {
                            c.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(colors.accent_green))
                                    .child(self.tr(
                                        "未发现高风险工作流配置问题（或仓库无 .github/workflows）。",
                                        "No workflow issues found (or no .github/workflows files).",
                                    )),
                            )
                        })
                        .when(!self.gh.gh_workflow_audit_findings.is_empty(), |c| {
                            c.child(
                                div()
                                    .id("gh-wf-audit-scroll")
                                    .max_h(px(150.))
                                    .overflow_y_scroll()
                                    .v_flex()
                                    .gap(px(3.))
                                    .children(self.gh.gh_workflow_audit_findings.iter().enumerate().map(
                                        |(fidx, f)| {
                                            let fpath_jump = f.file.clone();
                                            let fpath_ai = f.file.clone();
                                            let fline = f.line;
                                            let sev_color = match f.severity {
                                                "high" => colors.workflow_error,
                                                "medium" => colors.workflow_active,
                                                _ => colors.foreground_subtle,
                                            };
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
                                                    Button::new(format!("gh-wfa-jump-{fidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(format!(
                                                            "[{}] {}:{}",
                                                            f.rule_id, f.file, f.line
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.open_file_preview_at_line(
                                                                    fpath_jump.clone(),
                                                                    fline,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(10.))
                                                        .text_color(rgba(sev_color))
                                                        .child(f.message.clone()),
                                                )
                                                .child(
                                                    Button::new(format!("gh-wfa-ai-{fidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(self.is_executing)
                                                        .child(self.tr("AI 加固", "Harden"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.ask_ai_harden_workflow_action(
                                                                    fpath_ai.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                        },
                                    )),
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
                            .gap(px(4.))
                            .child({
                                let total_mb: f64 = self
                                    .gh.gh_caches
                                    .iter()
                                    .map(|c| c.size_in_bytes as f64 / (1024.0 * 1024.0))
                                    .sum();
                                Button::new("gh-caches-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_caches_open)
                                    .child(format!(
                                        "{} ({} · {:.1} MB)",
                                        self.tr("Actions 缓存", "Actions Caches"),
                                        self.gh.gh_caches.len(),
                                        total_mb
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_caches_open = !this.gh.gh_caches_open;
                                        if this.gh.gh_caches_open && this.gh.gh_caches.is_empty() {
                                            this.refresh_gh_caches_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    }))
                            })
                            .child(
                                Button::new("gh-caches-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_caches_busy)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.gh_caches_open = true;
                                        this.refresh_gh_caches_action(cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_caches_open, |col| {
                        col.child(
                            div()
                                .id("gh-caches-scroll")
                                .max_h(px(140.))
                                .overflow_y_scroll()
                                .v_flex()
                                .gap(px(3.))
                                .when(self.gh.gh_caches.is_empty(), |c| {
                                    c.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(self.tr("暂无 Actions 缓存", "No Actions caches found")),
                                    )
                                })
                                .children(self.gh.gh_caches.iter().enumerate().map(|(cidx, ca)| {
                                    let cid = ca.id;
                                    let confirming = self.gh.gh_cache_confirm_delete == Some(cid);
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
                                                .text_size(px(10.))
                                                .child(format!(
                                                    "{} · {:.1} MB · {}",
                                                    ca.key,
                                                    ca.size_in_bytes as f64 / (1024.0 * 1024.0),
                                                    ca.ref_name
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("gh-cache-del-{cidx}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.gh.gh_caches_busy)
                                                .child(if confirming {
                                                    self.tr("确认?", "Confirm?")
                                                } else {
                                                    self.tr("删", "Del")
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_gh_cache_action(cid, cx);
                                                })),
                                        )
                                })),
                        )
                    }),
                )
            })
            .when(!self.gh.gh_actions_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.gh.gh_actions_notice.clone()),
                )
            })
            .when(!self.gh.gh_local_workflows.is_empty(), |col| {
                col.child(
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
                                .text_size(px(11.5))
                                .font_semibold()
                                .child(self.tr(
                                    "本地可触发工作流 (.github/workflows workflow_dispatch)",
                                    "Local workflow_dispatch Workflows",
                                )),
                        )
                        .when_some(self.gh.inputs.as_ref(), |col, gh_inputs| {
                            col.child(Input::new(&gh_inputs.gh_wf_inputs_input).h(px(24.)))
                        })
                        .children(self.gh.gh_local_workflows.iter().enumerate().map(|(widx, wf)| {
                            let fname = wf.file_name.clone();
                            let inputs_hint = if wf.inputs.is_empty() {
                                wf.file_name.clone()
                            } else {
                                let keys: Vec<String> = wf
                                    .inputs
                                    .iter()
                                    .map(|(k, d)| {
                                        if d.is_empty() {
                                            k.clone()
                                        } else {
                                            format!("{k}={d}")
                                        }
                                    })
                                    .collect();
                                format!("{} · {}", wf.file_name, keys.join(", "))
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
                                        .text_size(px(11.))
                                        .child(format!("{} ({inputs_hint})", wf.name)),
                                )
                                .child(
                                    Button::new(format!("gh-local-wf-run-{widx}"))
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.gh.gh_loading)
                                        .child(self.tr("带参触发", "Run"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.trigger_gh_workflow_with_inputs_action(
                                                fname.clone(),
                                                cx,
                                            );
                                        })),
                                )
                        })),
                )
            })
            .children(self.gh.gh_workflow_runs.iter().map(|run| {
                let run_clone = run.clone();
                let wf_name = run.workflow_name.clone();
                let wf_url = run.url.clone();
                let failed = run.conclusion.eq_ignore_ascii_case("failure");
                let status_text = if run.conclusion.is_empty() {
                    run.status.clone()
                } else {
                    format!("{} · {}", run.status, run.conclusion)
                };
                div()
                    .p(px(8.))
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
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .child(format!("{} · {}", run.workflow_name, run.display_title)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(if failed {
                                        rgb(colors.workflow_error)
                                    } else {
                                        rgb(colors.accent_green)
                                    })
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("gh-wf-dispatch-{}", run.database_id))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("手动触发", "Dispatch"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.trigger_gh_workflow_action(wf_name.clone(), cx);
                                    })),
                            )
                            .when(failed, |r| {
                                r.child(
                                    Button::new(format!("gh-wf-fix-{}", run.database_id))
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.is_executing)
                                        .child(self.tr("修失败日志", "Fix Failed"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.fix_failed_workflow_run(run_clone.clone(), cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("gh-wf-rerun-{}", run.database_id))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.gh.gh_loading)
                                        .child(self.tr("重跑失败 Job", "Rerun Failed"))
                                        .on_click(cx.listener({
                                            let run_id = run.database_id;
                                            move |this, _, _, cx| {
                                                this.rerun_failed_workflow_action(run_id, cx);
                                            }
                                        })),
                                )
                            })
                            .when(!wf_url.is_empty(), |r| {
                                r.child(
                                    Button::new(format!("gh-wf-open-{}", run.database_id))
                                        .ghost()
                                        .xsmall()
                                        .icon(Glyph::ExternalLink)
                                        .on_click(move |_, _, _| {
                                            let _ = crate::open_external::open_external_url(&wf_url);
                                        }),
                                )
                            })
                            .child({
                                let run_id = run.database_id;
                                Button::new(format!("gh-wf-jobs-{}", run.database_id))
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_wf_jobs_target == Some(run_id))
                                    .child("Jobs")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.inspect_gh_workflow_jobs_action(run_id, cx);
                                    }))
                            })
                            .child({
                                let run_id = run.database_id;
                                Button::new(format!("gh-wf-arts-{}", run.database_id))
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_wf_artifacts_target == Some(run_id))
                                    .child("Artifacts")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.inspect_gh_workflow_artifacts_action(run_id, cx);
                                    }))
                            })
                            .when(run.status != "completed", |r| {
                                let run_id = run.database_id;
                                r.child(
                                    Button::new(format!("gh-wf-cancel-{}", run.database_id))
                                        .danger()
                                        .xsmall()
                                        .disabled(self.gh.gh_loading)
                                        .child(self.tr("取消运行", "Cancel"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.cancel_gh_workflow_run_action(run_id, cx);
                                        })),
                                )
                            }),
                    )
                    .when(self.gh.gh_wf_jobs_target == Some(run.database_id), |card| {
                        card.child(
                            div()
                                .v_flex()
                                .gap(px(3.))
                                .pt_1()
                                .border_t_1()
                                .border_color(rgba(colors.card_border))
                                .children(self.gh.gh_wf_jobs.iter().map(|job| {
                                    div()
                                        .p(px(4.))
                                        .rounded(px(4.))
                                        .bg(rgba(colors.card_user_bg))
                                        .v_flex()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_semibold()
                                                .child(format!(
                                                    "{} [{}]",
                                                    job.name,
                                                    if job.conclusion.is_empty() {
                                                        job.status.as_str()
                                                    } else {
                                                        job.conclusion.as_str()
                                                    }
                                                )),
                                        )
                                        .children(job.steps.iter().take(12).map(|st| {
                                            div()
                                                .text_size(px(10.))
                                                .text_color(if st.conclusion == "failure" {
                                                    rgb(colors.workflow_error)
                                                } else {
                                                    rgba(colors.foreground_subtle)
                                                })
                                                .child(format!(
                                                    "  #{} {} ({})",
                                                    st.number,
                                                    st.name,
                                                    if st.conclusion.is_empty() {
                                                        st.status.as_str()
                                                    } else {
                                                        st.conclusion.as_str()
                                                    }
                                                ))
                                        }))
                                })),
                        )
                    })
                    .when(self.gh.gh_wf_artifacts_target == Some(run.database_id), |card| {
                        let run_id = run.database_id;
                        card.child(
                            div()
                                .v_flex()
                                .gap(px(3.))
                                .pt_1()
                                .border_t_1()
                                .border_color(rgba(colors.card_border))
                                .when(self.gh.gh_wf_artifacts.is_empty(), |c| {
                                    c.child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(self.tr("无构建产物或正在加载...", "No artifacts or loading...")),
                                    )
                                })
                                .children(self.gh.gh_wf_artifacts.iter().take(8).map(|art| {
                                    let aname = art.name.clone();
                                    let aname_ai = art.name.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.))
                                        .p(px(4.))
                                        .rounded(px(4.))
                                        .bg(rgba(colors.card_user_bg))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(10.5))
                                                .child(format!(
                                                    "{} ({}{})",
                                                    art.name,
                                                    file_browser::format_bytes_human(art.size_in_bytes),
                                                    if art.expired { " · expired" } else { "" }
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("gh-art-dl-{run_id}-{}", art.id))
                                                .ghost()
                                                .xsmall()
                                                .disabled(art.expired || self.gh.gh_wf_artifacts_busy)
                                                .child(self.tr("下载", "Download"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.download_gh_workflow_artifact_action(
                                                        run_id,
                                                        aname.clone(),
                                                        false,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("gh-art-ai-{run_id}-{}", art.id))
                                                .secondary()
                                                .xsmall()
                                                .disabled(art.expired || self.gh.gh_wf_artifacts_busy || self.is_executing)
                                                .child(self.tr("下载并分析", "Analyze"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.download_gh_workflow_artifact_action(
                                                        run_id,
                                                        aname_ai.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                })),
                                        )
                                })),
                        )
                    })
            }))
    }
}
