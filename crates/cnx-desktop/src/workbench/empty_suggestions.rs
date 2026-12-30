//! State-driven workspace start cards (at most three): dirty diff, diagnostics,
//! unread automation results, and remote PR/MR context.

use super::*;

impl PiDesktopApp {
    pub(super) fn render_context_aware_empty_cards(
        &self,
        max_w: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;

        let dirty_files = self.review.files.len();
        let (added_lines, removed_lines) =
            (self.review.total_additions, self.review.total_deletions);

        let diag_count = if !self.ws_ops.problems_diagnostics.is_empty() {
            self.ws_ops.problems_diagnostics.len()
        } else {
            self.ws_ops.lsp_diagnostics.len()
        };

        let unread_inbox = self
            .auto_state
            .automation_inbox
            .iter()
            .filter(|item| item.unread)
            .count();

        let mut cards: Vec<AnyElement> = Vec::new();
        let is_scratchpad = cnx_runtime::scratchpad::is_scratchpad_workspace(&self.workspace_dir);
        let active_target = self.effective_draft_execution_target();
        let model_ready = self.has_active_model_credential() || !self.api_key.trim().is_empty();

        if self.preferences.workbench_mode == cnx_runtime::WorkbenchMode::OfficeResearch {
            cards.push(self.build_empty_context_card(
                "ctx-card-office-synthesis",
                Glyph::BookOpen,
                colors.link,
                if is_zh {
                    "多文档深度综述与证据核验".into()
                } else {
                    "Multi-Document Synthesis & Citation Audit".into()
                },
                if is_zh {
                    "汇总当前目录中的 PDF / DOCX / Markdown 资料并生成带出处出处的结构化报告".into()
                } else {
                    "Synthesize PDF, DOCX, and Markdown sources in this folder with grounded citations".into()
                },
                if is_zh { "开始综述" } else { "Start Synthesis" },
                cx,
                |this, window, cx| {
                    this.review_ui.review_visible = true;
                    this.overlay_ui.right_panel_tab = RightPanelTab::Files;
                    let prompt = if this.language == Language::Chinese {
                        "请梳理当前目录中的文档资料，提炼核心结论、关键数据对比表与待核实风险点。".to_string()
                    } else {
                        "Synthesize the documents in this directory into key findings, a structured comparison table, and open risks.".to_string()
                    };
                    this.prefill_composer_draft(prompt, window, cx);
                },
            ));
            cards.push(self.build_empty_context_card(
                "ctx-card-office-table-analysis",
                Glyph::FileSpreadsheet,
                colors.link,
                if is_zh {
                    "表格数据清洗与统计测算".into()
                } else {
                    "Spreadsheet Analysis & Quantitative Check".into()
                },
                if is_zh {
                    "使用内置 office 与 calc 工具核对 CSV / 表格指标、趋势异常与口径一致性".into()
                } else {
                    "Analyze CSV and tabular metrics, anomalies, and totals using built-in office and calc tools".into()
                },
                if is_zh { "分析表格" } else { "Analyze Data" },
                cx,
                |this, window, cx| {
                    let prompt = if this.language == Language::Chinese {
                        "请检查当前工作区内的表格数据文件，统计核心指标分布、异常值并输出汇总结论。".to_string()
                    } else {
                        "Inspect tabular data files in this workspace, compute key summary metrics and outliers, and present a clear breakdown.".to_string()
                    };
                    this.prefill_composer_draft(prompt, window, cx);
                },
            ));
        }

        // 1. Live Dirty Diff Card
        if dirty_files > 0 {
            let title = if is_zh {
                format!("{dirty_files} 个未提交变更 (+{added_lines} / -{removed_lines})")
            } else {
                format!("{dirty_files} uncommitted files (+{added_lines} / -{removed_lines})")
            };
            let sub = if is_zh {
                "审查当前工作区改动、生成提交说明或运行回归检查"
            } else {
                "Review working tree diff, draft a commit, or run regression checks"
            };
            cards.push(self.build_empty_context_card(
                "ctx-card-dirty-diff",
                Glyph::GitCompareArrows,
                colors.link,
                title,
                sub.into(),
                if is_zh { "审查改动" } else { "Review Diff" },
                cx,
                |this, window, cx| {
                    this.review_ui.review_visible = true;
                    this.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                    let prompt = if this.language == Language::Chinese {
                        "请审查当前未提交的 Git 变更，指出潜在边界缺陷与可优化项。".to_string()
                    } else {
                        "Review my current uncommitted Git changes and highlight edge cases or improvements.".to_string()
                    };
                    this.prefill_composer_draft(prompt, window, cx);
                },
            ));
        }

        // 2. Live Diagnostics / Problems Card
        if diag_count > 0 {
            let title = if is_zh {
                format!("检测到 {diag_count} 条诊断告警 / 错误")
            } else {
                format!("{diag_count} workspace diagnostics detected")
            };
            let sub = if is_zh {
                "打开 Problems 面板查看详情并填入一键修复草稿"
            } else {
                "Inspect Problems panel and prefill a targeted fix prompt"
            };
            cards.push(self.build_empty_context_card(
                "ctx-card-diagnostics",
                Glyph::CircleAlert,
                colors.warning_text,
                title,
                sub.into(),
                if is_zh { "定位并修复" } else { "Inspect & Fix" },
                cx,
                |this, window, cx| {
                    this.review_ui.review_visible = true;
                    this.overlay_ui.right_panel_tab = RightPanelTab::Problems;
                    let prompt = if this.language == Language::Chinese {
                        "请检查当前工作区的编译器/LSP 诊断错误并给出最小修复。".to_string()
                    } else {
                        "Inspect the active compiler/LSP diagnostics in this workspace and fix them cleanly.".to_string()
                    };
                    this.prefill_composer_draft(prompt, window, cx);
                },
            ));
        }

        // 3. Unread Automation Review Queue Card
        if unread_inbox > 0 {
            let title = if is_zh {
                format!("{unread_inbox} 条自动化运行结果待审阅")
            } else {
                format!("{unread_inbox} automation findings in Review Queue")
            };
            let sub = if is_zh {
                "打开自动化审阅队列查看定时巡检或触发器产出"
            } else {
                "Open Automation Review Queue to triage scheduled run outputs"
            };
            cards.push(self.build_empty_context_card(
                "ctx-card-auto-queue",
                Glyph::Clock3,
                colors.success_text,
                title,
                sub.into(),
                if is_zh {
                    "打开审阅队列"
                } else {
                    "Open Queue"
                },
                cx,
                |this, _window, cx| {
                    this.settings_ui.show_settings = false;
                    this.sidebar.selected_nav = "automations";
                    cx.notify();
                },
            ));
        }

        // Remote PR/MR workbench shortcut only when the workspace actually has
        // a recognizable GitHub/GitLab remote; local changes live in /review.
        if cards.len() < 2 && self.gh.code_review_remote_available {
            cards.push(self.build_empty_context_card(
                "ctx-card-code-review",
                Glyph::GitPullRequest,
                colors.text_muted,
                if is_zh {
                    "处理当前工作区的 PR / MR".into()
                } else {
                    "Triage this workspace's PR / MR".into()
                },
                if is_zh {
                    "查看与当前工作区关联的 GitHub PR / GitLab MR、讨论与差异".into()
                } else {
                    "Inspect GitHub PRs / GitLab MRs tied to this workspace, with diffs and comments"
                        .into()
                },
                if is_zh { "打开 PR / MR" } else { "Open PR / MR" },
                cx,
                |this, window, cx| {
                    this.open_code_review_workbench_action(window, cx);
                },
            ));
        }
        if cards.len() < 2 {
            cards.push(self.build_empty_context_card(
                "ctx-card-arch-overview",
                Glyph::Compass,
                colors.text_muted,
                if is_zh {
                    "梳理架构与关键模块边界".into()
                } else {
                    "Map repository architecture & entrypoints".into()
                },
                if is_zh {
                    "快速扫描仓库目录、构建配置与核心测试入口".into()
                } else {
                    "Summarize crates/modules, build pipeline, and test entrypoints".into()
                },
                if is_zh { "填入提示" } else { "Draft" },
                cx,
                |this, window, cx| {
                    let prompt = if this.language == Language::Chinese {
                        "请梳理当前仓库的整体模块架构、核心数据流与构建测试入口。".to_string()
                    } else {
                        "Map this repository's module architecture, data flow, and build/test entrypoints.".to_string()
                    };
                    this.prefill_composer_draft(prompt, window, cx);
                },
            ));
        }

        // Pre-thread execution target bar: [Local | Worktree | Zero-Git Scratchpad]
        let env_picker_bar = div()
            .id("empty-stage-env-picker")
            .h_flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_1p5()
            .child(
                div()
                    .text_size(self.ui_px(11.5))
                    .text_color(colors.text_muted)
                    .child(if is_zh { "执行环境：" } else { "Target:" }),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(8.))
                    .bg(colors.panel_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
                    .child(
                        Button::new("empty-env-local")
                            .ghost()
                            .xsmall()
                            .selected(
                                !is_scratchpad
                                    && active_target
                                        == crate::ui_state::DraftExecutionTarget::Local,
                            )
                            .child(if is_zh { "本地工作区" } else { "Local" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select_draft_execution_target(
                                    crate::ui_state::DraftExecutionTarget::Local,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("empty-env-worktree")
                            .ghost()
                            .xsmall()
                            .selected(
                                !is_scratchpad
                                    && active_target
                                        == crate::ui_state::DraftExecutionTarget::Worktree,
                            )
                            .tooltip(if is_zh {
                                "在独立 Git Worktree 分支隔离执行，不改动主目录"
                            } else {
                                "Isolate changes in a dedicated Git Worktree branch"
                            })
                            .child(if is_zh {
                                "隔离树 (Worktree)"
                            } else {
                                "Worktree"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select_draft_execution_target(
                                    crate::ui_state::DraftExecutionTarget::Worktree,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("empty-env-scratchpad")
                            .ghost()
                            .xsmall()
                            .selected(is_scratchpad)
                            .tooltip(if is_zh {
                                "无需新建 Git 仓库，一键进入草稿箱快速实验并在满意后升级为正式项目"
                            } else {
                                "Experiment immediately in scratchpad with zero Git setup"
                            })
                            .child(if is_zh {
                                "零 Git 草稿箱"
                            } else {
                                "Scratchpad"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_zero_git_scratchpad_action(window, cx);
                            })),
                    ),
            )
            .when(is_scratchpad, |bar| {
                bar.child(
                    Button::new("empty-promote-scratchpad-git")
                        .secondary()
                        .xsmall()
                        .child(if is_zh {
                            "升级为 Git 项目"
                        } else {
                            "Promote to Git"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.promote_active_scratchpad_to_git_action(cx);
                        })),
                )
            });

        let is_brand_new_first_run = !self.preferences.onboarding_completed
            && self.session_summaries.len() <= 1
            && self.session_history.values().all(|s| s.messages.is_empty());
        let onboarding_wizard: Option<AnyElement> = is_brand_new_first_run.then(|| {
                let ws_name = self
                    .workspace_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("workspace")
                    .to_string();
                div()
                    .id("first-run-onboarding-wizard")
                    .w_full()
                    .max_w(px(640.))
                    .p_3p5()
                    .rounded(px(14.))
                    .bg(colors.panel_surface)
                    .border_1()
                    .border_color(colors.link)
                    .v_flex()
                    .gap_2p5()
                    .child(
                        div()
                            .w_full()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Icon::new(Glyph::Sparkles)
                                            .size(px(15.))
                                            .text_color(colors.link),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_px(13.))
                                            .font_semibold()
                                            .text_color(colors.text)
                                            .child(if is_zh {
                                                "30 秒快速上手向导"
                                            } else {
                                                "30-Second Quick Start"
                                            }),
                                    ),
                            )
                            .child(
                                Button::new("onboarding-complete-dismiss")
                                    .ghost()
                                    .xsmall()
                                    .child(if is_zh { "完成引导" } else { "Done" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.preferences.onboarding_completed = true;
                                        this.persist_active_session();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(self.ui_px(12.))
                                            .text_color(colors.text)
                                            .child(if model_ready {
                                                if is_zh {
                                                    format!(
                                                        "1. 模型连接已就绪（当前：{}）",
                                                        self.effective_model_id()
                                                    )
                                                } else {
                                                    format!(
                                                        "1. Model provider ready ({})",
                                                        self.effective_model_id()
                                                    )
                                                }
                                            } else if is_zh {
                                                "1. 连接模型渠道或配置 API Key".to_string()
                                            } else {
                                                "1. Connect a model provider or API key".to_string()
                                            }),
                                    )
                                    .child(
                                        Button::new("onboarding-step-provider")
                                            .secondary()
                                            .xsmall()
                                            .child(if model_ready {
                                                if is_zh { "切换模型" } else { "Models" }
                                            } else if is_zh {
                                                "立即配置"
                                            } else {
                                                "Configure"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_ui.show_settings = true;
                                                this.settings_ui.settings_section =
                                                    crate::ui_primitives::SettingsSection::Providers;
                                                cx.notify();
                                            })),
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
                                            .text_size(self.ui_px(12.))
                                            .text_color(colors.text)
                                            .child(if is_zh {
                                                format!("2. 选择工作目录（当前：{ws_name}）")
                                            } else {
                                                format!("2. Choose workspace (active: {ws_name})")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                Button::new("onboarding-step-scratchpad")
                                                    .ghost()
                                                    .xsmall()
                                                    .accessibility_label(if is_zh {
                                                        "进入草稿箱"
                                                    } else {
                                                        "Scratchpad"
                                                    })
                                                    .child(if is_zh {
                                                        "进入草稿箱"
                                                    } else {
                                                        "Scratchpad"
                                                    })
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.open_zero_git_scratchpad_action(
                                                                window, cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("onboarding-step-open-folder")
                                                    .secondary()
                                                    .xsmall()
                                                    .accessibility_label(if is_zh {
                                                        "打开项目..."
                                                    } else {
                                                        "Open Folder..."
                                                    })
                                                    .child(if is_zh {
                                                        "打开项目..."
                                                    } else {
                                                        "Open Folder..."
                                                    })
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.select_project(None, window, cx);
                                                        },
                                                    )),
                                            ),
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
                                            .text_size(self.ui_px(12.))
                                            .text_color(colors.text)
                                            .child(if is_zh {
                                                "3. 发起首个协作任务（支持段落/代码块 ①②③ 多处批注）"
                                            } else {
                                                "3. Run your first task (with ①②③ multi-span annotations)"
                                            }),
                                    )
                                    .child(
                                        Button::new("onboarding-step-starter-prompt")
                                            .primary()
                                            .xsmall()
                                            .accessibility_label(if is_zh {
                                                "填入示例任务"
                                            } else {
                                                "Try Starter Task"
                                            })
                                            .child(if is_zh {
                                                "填入示例任务"
                                            } else {
                                                "Try Starter Task"
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.preferences.onboarding_completed = true;
                                                this.persist_active_session();
                                                let prompt = if this.language == Language::Chinese {
                                                    "请扫描当前工作区目录结构，总结核心模块职责并给出可立即执行的下一步改进建议。".to_string()
                                                } else {
                                                    "Scan this workspace layout, summarize core responsibilities, and suggest high-impact next improvements.".to_string()
                                                };
                                                this.prefill_composer_draft(prompt, window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            });

        let show_default_guide_cards = false;
        if onboarding_wizard.is_none() && !show_default_guide_cards {
            return div().into_any_element();
        }
        div()
            .w_full()
            .max_w(max_w)
            .px_4()
            .v_flex()
            .items_center()
            .gap_3()
            .when_some(onboarding_wizard, |col, wiz| col.child(wiz))
            .when(show_default_guide_cards, |col| {
                col.child(env_picker_bar).child(
                    div()
                        .w_full()
                        .h_flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_2p5()
                        .children(cards.into_iter().take(3)),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn build_empty_context_card(
        &self,
        id: &'static str,
        icon: Glyph,
        accent: Hsla,
        title: String,
        subtitle: String,
        badge: &'static str,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let colors = self.colors(cx);
        div()
            .id(id)
            .cursor_pointer()
            .w(px(300.))
            .p_3()
            .rounded(px(12.))
            .bg(colors.panel_surface)
            .border_1()
            .border_color(colors.border_subtle)
            .hover(|s| s.bg(colors.hover_row).border_color(colors.border))
            .v_flex()
            .gap_1()
            .on_click(cx.listener(move |this, _, window, cx| {
                on_click(this, window, cx);
            }))
            .child(
                div()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(Icon::new(icon).size(px(14.)).text_color(accent))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(self.ui_px(12.5))
                                    .font_semibold()
                                    .text_color(colors.text)
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(px(5.))
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .text_size(self.ui_px(10.5))
                            .text_color(colors.text_muted)
                            .child(badge),
                    ),
            )
            .child(
                div()
                    .text_size(self.ui_px(11.5))
                    .line_height(px(16.))
                    .text_color(colors.text_muted)
                    .line_clamp(2)
                    .child(subtitle),
            )
            .into_any_element()
    }

    pub(crate) fn prefill_composer_draft(
        &mut self,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay_ui.composer_prediction = None;
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), prompt.clone());
        self.input_state.update(cx, |input, cx| {
            input.set_value(prompt, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }
}
