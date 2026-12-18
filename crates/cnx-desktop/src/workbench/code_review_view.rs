//! Workspace-scoped `PR / MR` review workbench (`selected_nav == "code_review"`).
//!
//! Keeps GitHub PR (`gh`) and GitLab MR (`glab`) review flows tied to the active
//! workspace and turns remote review context into actionable local AI tasks:
//! - Left context list: `Assigned`, `Team / Review`, `Authored`, plus secondary
//!   `Pinned`, `Stack`, and `Recents` views.
//! - Right workbench: `Summary` and `Changes` tabs, revision-bound viewed state,
//!   truthful host-specific comment semantics, verified suggestion apply, and
//!   AI analysis actions that gather diff/comments/CI logs into the composer.
//! - Labels, security scanning, and architecture hotspots are secondary actions.

use super::*;
use cnx_app::github::{CodeReviewHost, GhPrReviewComment, GhPrSummary, PrInboxSection};
use cnx_app::review::{self, DiffLineKind};

fn extract_markdown_suggestions(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rem = body;
    while let Some(idx) = rem.find("```suggestion") {
        let after = &rem[idx + "```suggestion".len()..];
        let body_start = after.find('\n').map(|n| n + 1).unwrap_or(0);
        let content = &after[body_start..];
        if let Some(end) = content.find("```") {
            let block = content[..end].trim_end_matches(['\r', '\n']).to_string();
            if !block.is_empty() {
                out.push(block);
            }
            rem = &content[end + 3..];
        } else {
            break;
        }
    }
    out
}

impl PiDesktopApp {
    pub(crate) fn is_code_review_nav_pinned(&self) -> bool {
        self.preferences
            .pinned_nav_items
            .iter()
            .any(|s| s == "code_review")
    }

    pub(crate) fn toggle_pin_code_review_nav(&mut self, cx: &mut Context<Self>) {
        if let Some(pos) = self
            .preferences
            .pinned_nav_items
            .iter()
            .position(|s| s == "code_review")
        {
            self.preferences.pinned_nav_items.remove(pos);
        } else {
            self.preferences
                .pinned_nav_items
                .push("code_review".to_string());
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn code_review_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let host = self.gh.code_review_host;
        let section = self.gh.code_review_inbox_section;
        let ws_key = self.workspace_dir.to_string_lossy().into_owned();
        let pinned_nav = self.is_code_review_nav_pinned();

        let source_list: &[GhPrSummary] = match host {
            CodeReviewHost::GitHub => {
                if section == PrInboxSection::TeamReview {
                    &self.gh.gh_review_requested_prs
                } else {
                    &self.gh.gh_prs
                }
            }
            CodeReviewHost::GitLab => &self.gh.gitlab_mrs,
        };

        let items: Vec<GhPrSummary> = match section {
            PrInboxSection::Pinned => self
                .preferences
                .pinned_prs
                .iter()
                .filter(|p| p.workspace_key == ws_key)
                .map(|p| GhPrSummary {
                    number: p.number,
                    title: p.title.clone(),
                    author: "pinned".into(),
                    head_ref: p.head_ref.clone(),
                    base_ref: p.base_ref.clone(),
                    state: "OPEN".into(),
                    is_draft: false,
                    url: p.url.clone(),
                    review_decision: String::new(),
                    checks_summary: String::new(),
                    labels: Vec::new(),
                })
                .collect(),
            PrInboxSection::Recents => self
                .preferences
                .recent_reviewed_prs
                .iter()
                .filter(|p| p.workspace_key == ws_key)
                .map(|p| GhPrSummary {
                    number: p.number,
                    title: p.title.clone(),
                    author: "recent".into(),
                    head_ref: p.head_ref.clone(),
                    base_ref: p.base_ref.clone(),
                    state: "OPEN".into(),
                    is_draft: false,
                    url: p.url.clone(),
                    review_decision: String::new(),
                    checks_summary: String::new(),
                    labels: Vec::new(),
                })
                .collect(),
            PrInboxSection::Stack => {
                let heads: HashSet<&str> =
                    source_list.iter().map(|p| p.head_ref.as_str()).collect();
                let bases: HashSet<&str> =
                    source_list.iter().map(|p| p.base_ref.as_str()).collect();
                source_list
                    .iter()
                    .filter(|p| {
                        (p.base_ref != "main"
                            && p.base_ref != "master"
                            && heads.contains(p.base_ref.as_str()))
                            || bases.contains(p.head_ref.as_str())
                    })
                    .cloned()
                    .collect()
            }
            _ => source_list.to_vec(),
        };

        let selected_num = self
            .gh
            .code_review_selected_pr
            .or(self.gh.active_pr_diff_number)
            .or_else(|| items.first().map(|p| p.number));
        let selected_pr = selected_num.and_then(|num| {
            source_list
                .iter()
                .find(|p| p.number == num)
                .or_else(|| items.iter().find(|p| p.number == num))
                .cloned()
        });

        div()
            .id("code-review-primary-workbench")
            .size_full()
            .v_flex()
            .bg(colors.surface)
            .child(self.render_code_review_top_bar(host, pinned_nav, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .h_flex()
                    .child(self.render_code_review_left_inbox(
                        host,
                        section,
                        &items,
                        selected_num,
                        &ws_key,
                        is_zh,
                        cx,
                    ))
                    .child(self.render_code_review_right_detail(
                        host,
                        selected_pr.as_ref(),
                        &ws_key,
                        is_zh,
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn render_code_review_top_bar(
        &self,
        host: CodeReviewHost,
        pinned_nav: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        div()
            .w_full()
            .px_4()
            .py_2p5()
            .border_b_1()
            .border_color(colors.border_subtle)
            .bg(colors.panel_surface)
            .h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(Glyph::GitPullRequest)
                            .size(px(16.))
                            .text_color(colors.link),
                    )
                    .child(
                        div()
                            .text_size(self.ui_px(14.5))
                            .font_semibold()
                            .text_color(colors.text)
                            .child(if is_zh {
                                "PR / MR 评审"
                            } else {
                                "PR / MR Review"
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .p(px(2.))
                            .rounded(px(8.))
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .children(
                                [CodeReviewHost::GitHub, CodeReviewHost::GitLab]
                                    .into_iter()
                                    .map(|h| {
                                        let sel = host == h;
                                        Button::new(match h {
                                            CodeReviewHost::GitHub => "cr-host-github",
                                            CodeReviewHost::GitLab => "cr-host-gitlab",
                                        })
                                        .ghost()
                                        .xsmall()
                                        .selected(sel)
                                        .child(h.label())
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.switch_code_review_host_action(h, cx);
                                            }),
                                        )
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        Button::new("cr-local-ai-review")
                            .ghost()
                            .xsmall()
                            .icon(Glyph::Sparkles)
                            .child(if is_zh {
                                "本地更改 (/review)"
                            } else {
                                "Local Changes (/review)"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.sidebar.selected_nav = "chat";
                                this.review_ui.review_visible = true;
                                this.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                                this.prefill_composer_draft("/review".into(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("cr-toggle-pin-sidebar")
                            .ghost()
                            .xsmall()
                            .selected(pinned_nav)
                            .child(if pinned_nav {
                                if is_zh {
                                    "★ 已固定侧栏"
                                } else {
                                    "★ Pinned"
                                }
                            } else if is_zh {
                                "☆ 固定到侧栏"
                            } else {
                                "☆ Pin to Sidebar"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_pin_code_review_nav(cx);
                            })),
                    )
                    .child(
                        Button::new("cr-refresh-inbox")
                            .ghost()
                            .xsmall()
                            .icon(Glyph::RefreshCw)
                            .child(if self.gh.gh_loading {
                                if is_zh {
                                    "刷新中…"
                                } else {
                                    "Refreshing..."
                                }
                            } else if is_zh {
                                "刷新"
                            } else {
                                "Refresh"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_code_review_inbox_action(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_code_review_left_inbox(
        &self,
        host: CodeReviewHost,
        section: PrInboxSection,
        items: &[GhPrSummary],
        selected_num: Option<u64>,
        _ws_key: &str,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let prefix = host.item_prefix();

        div()
            .w(px(330.))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(colors.border_subtle)
            .bg(colors.panel_surface)
            .v_flex()
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_1()
                            .children(
                                [
                                    PrInboxSection::Assigned,
                                    PrInboxSection::TeamReview,
                                    PrInboxSection::Authored,
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(idx, sec)| {
                                    let (zh, en) = sec.label_zh_en();
                                    Button::new(("cr-inbox-sec", idx))
                                        .ghost()
                                        .xsmall()
                                        .selected(section == sec)
                                        .child(if is_zh { zh } else { en })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.gh.cr_inbox_more_open = false;
                                            this.select_code_review_inbox_section_action(sec, cx);
                                        }))
                                }),
                            )
                            .child(
                                Button::new("cr-inbox-more")
                                    .ghost()
                                    .xsmall()
                                    .selected(matches!(
                                        section,
                                        PrInboxSection::Pinned
                                            | PrInboxSection::Stack
                                            | PrInboxSection::Recents
                                    ) || self.gh.cr_inbox_more_open)
                                    .child(if is_zh { "更多 ▾" } else { "More ▾" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.cr_inbox_more_open =
                                            !this.gh.cr_inbox_more_open;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(
                        self.gh.cr_inbox_more_open
                            || matches!(
                                section,
                                PrInboxSection::Pinned
                                    | PrInboxSection::Stack
                                    | PrInboxSection::Recents
                            ),
                        |bar| {
                            bar.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(
                                        [
                                            PrInboxSection::Pinned,
                                            PrInboxSection::Stack,
                                            PrInboxSection::Recents,
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(idx, sec)| {
                                            let (zh, en) = sec.label_zh_en();
                                            Button::new(("cr-inbox-more-sec", idx))
                                                .ghost()
                                                .xsmall()
                                                .selected(section == sec)
                                                .child(if is_zh { zh } else { en })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.gh.cr_inbox_more_open = false;
                                                    this.select_code_review_inbox_section_action(
                                                        sec, cx,
                                                    );
                                                }))
                                        }),
                                    ),
                            )
                        },
                    ),
            )
            .when(
                host == CodeReviewHost::GitLab && self.gh.code_review_remote_available,
                |col| {
                    col.child(
                        div()
                            .mx_2p5()
                            .mt_2()
                            .p_2()
                            .rounded(px(8.))
                            .bg(colors.panel_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .text_size(self.ui_px(11.))
                            .text_color(colors.text_muted)
                            .child(if is_zh {
                                "GitLab 能力：MR 列表、Diff、普通评论（带路径/行号引用）、标签。不提供原生行内评论讨论，也不自动抓取 GitLab CI 失败日志。"
                            } else {
                                "GitLab capabilities: MR list, diff, regular notes with path/line references, and labels. Native inline discussions and automatic GitLab CI failure log fetching are not available."
                            }),
                    )
                },
            )
            .when(!self.gh.code_review_remote_available, |col| {
                col.child(
                    div()
                        .mx_2p5()
                        .mt_2()
                        .p_2()
                        .rounded(px(8.))
                        .bg(colors.panel_surface)
                        .border_1()
                        .border_color(colors.border_subtle)
                        .text_size(self.ui_px(11.5))
                        .text_color(colors.text_muted)
                        .child(if is_zh {
                            "当前工作区未检测到 GitHub / GitLab 远程仓库；可先从左上角「本地更改 (/review)」审查本地改动。"
                        } else {
                            "No GitHub / GitLab remote detected for this workspace. Start with Local Changes (/review) instead."
                        }),
                )
            })
            .when(!self.gh.gh_error.is_empty(), |col| {
                col.child(
                    div()
                        .mx_2p5()
                        .mt_2()
                        .p_2()
                        .rounded(px(8.))
                        .bg(colors.warning_surface)
                        .border_1()
                        .border_color(colors.warning_border)
                        .text_size(self.ui_px(11.5))
                        .text_color(colors.warning_text)
                        .child(self.gh.gh_error.clone()),
                )
            })
            .child(
                div()
                    .id("cr-inbox-scroll-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .v_flex()
                    .gap_1p5()
                    .when(items.is_empty(), |col| {
                        let has_error = !self.gh.gh_error.is_empty();
                        col.child(
                            div()
                                .p_4()
                                .text_size(self.ui_px(12.))
                                .text_color(colors.text_muted)
                                .child(if has_error {
                                    if is_zh {
                                        format!(
                                            "加载 {} 失败，当前不显示空列表结论；请查看上方错误并重试。",
                                            host.label()
                                        )
                                    } else {
                                        format!(
                                            "Failed to load {}. The empty state is not treated as no work; see the error above and retry.",
                                            host.label()
                                        )
                                    }
                                } else if is_zh {
                                    format!(
                                        "当前分组暂无 {} 条目；点击右上角「刷新」拉取 `{}` 最新列表。",
                                        host.label(),
                                        host.cli_name()
                                    )
                                } else {
                                    format!(
                                        "No {} items in this section. Click Refresh to query `{}`.",
                                        host.label(),
                                        host.cli_name()
                                    )
                                }),
                        )
                    })
                    .children(items.iter().enumerate().map(|(idx, pr)| {
                        let num = pr.number;
                        let selected = selected_num == Some(num);
                        let ci_failed = pr.checks_summary.contains("fail");
                        div()
                            .id(("cr-inbox-row", idx))
                            .cursor_pointer()
                            .p_2p5()
                            .rounded(px(10.))
                            .bg(if selected {
                                colors.active_row
                            } else {
                                colors.surface
                            })
                            .border_1()
                            .border_color(if selected {
                                colors.border
                            } else {
                                colors.border_subtle
                            })
                            .hover(|s| s.bg(colors.hover_row))
                            .v_flex()
                            .gap_1()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_code_review_pr_action(num, cx);
                            }))
                            .child(
                                div()
                                    .w_full()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(self.ui_px(12.5))
                                            .font_semibold()
                                            .text_color(colors.text)
                                            .child(format!("{prefix}{num} {}", pr.title)),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .text_size(self.ui_px(11.))
                                    .text_color(colors.text_muted)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .child(format!(
                                                "@{} · {} -> {}",
                                                pr.author, pr.head_ref, pr.base_ref
                                            )),
                                    )
                                    .when(ci_failed, |row| {
                                        row.child(
                                            div()
                                                .px_1p5()
                                                .rounded(px(4.))
                                                .bg(colors.danger_surface)
                                                .text_color(colors.danger_text)
                                                .child("CI Failed"),
                                        )
                                    }),
                            )
                            .when(!pr.labels.is_empty(), |card| {
                                card.child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(pr.labels.iter().take(4).map(|lbl| {
                                            div()
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(colors.panel_surface)
                                                .border_1()
                                                .border_color(colors.border_subtle)
                                                .text_size(self.ui_px(10.))
                                                .text_color(colors.link)
                                                .child(lbl.clone())
                                        })),
                                )
                            })
                            .into_any_element()
                    })),
            )
            .into_any_element()
    }

    fn render_code_review_right_detail(
        &self,
        host: CodeReviewHost,
        selected_pr: Option<&GhPrSummary>,
        ws_key: &str,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let Some(pr) = selected_pr else {
            return div()
                .flex_1()
                .h_full()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_2()
                .text_size(self.ui_px(13.))
                .text_color(colors.text_muted)
                .child(if is_zh {
                    "从左侧收件箱选择一条 PR / MR，或发起本地 `/review` 代码审查。"
                } else {
                    "Select a PR / MR from the left inbox, or run a local `/review`."
                })
                .into_any_element();
        };

        let pr_num = pr.number;
        let prefix = host.item_prefix();
        let right_tab = self.gh.code_review_right_tab;
        let diff_files = if self.gh.active_pr_diff_number == Some(pr_num) {
            &self.gh.active_pr_diff_files[..]
        } else {
            &[]
        };
        let rev_token = if self.gh.active_pr_diff_number == Some(pr_num) {
            self.gh
                .active_pr_diff_revision
                .clone()
                .filter(|rev| !rev.trim().is_empty())
                .unwrap_or_else(|| format!("{}:{}", pr.head_ref, diff_files.len()))
        } else {
            format!("{}:{}", pr.head_ref, 0)
        };
        let viewed_count = diff_files
            .iter()
            .filter(|(path, _)| {
                let key = github::viewed_pr_revision_key(host, ws_key, pr_num, &rev_token, path);
                self.preferences.viewed_pr_files.contains(&key)
            })
            .count();
        let ci_failed = pr.checks_summary.contains("fail");
        let pr_for_pin = pr.clone();

        let comments: &[GhPrReviewComment] = self
            .gh
            .gh_selected_pr_comments
            .iter()
            .find(|(n, _)| *n == pr_num)
            .map(|(_, list)| list.as_slice())
            .unwrap_or(&[]);

        let label_filter = self
            .gh
            .cr_label_filter_input
            .as_ref()
            .map(|inp| inp.read(cx).value().trim().to_string())
            .unwrap_or_default();

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .v_flex()
            .child(
                div()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .v_flex()
                    .gap_2()
                    .child(
                        div()
                            .w_full()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(self.ui_px(14.))
                                            .font_semibold()
                                            .text_color(colors.text)
                                            .child(format!("{prefix}{pr_num} {}", pr.title)),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1p5()
                                            .text_size(self.ui_px(11.5))
                                            .text_color(colors.text_muted)
                                            .child(format!(
                                                "{} -> {}  ·  {}/{} {}  ·  {}",
                                                pr.head_ref,
                                                pr.base_ref,
                                                viewed_count,
                                                diff_files.len(),
                                                if is_zh { "文件已读" } else { "viewed" },
                                                if pr.checks_summary.is_empty() {
                                                    "checks pending"
                                                } else {
                                                    &pr.checks_summary
                                                }
                                            ))
                                            .when(!pr.labels.is_empty(), |row| {
                                                row.child(if is_zh {
                                                    format!("标签: {}", pr.labels.join(", "))
                                                } else {
                                                    format!("Labels: {}", pr.labels.join(", "))
                                                })
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(ci_failed, |row| {
                                        row.child(
                                            Button::new("cr-ai-analyze-ci")
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.gh.cr_ai_loading)
                                                .icon(Glyph::Wrench)
                                                .child(if self.gh.cr_ai_loading {
                                                    if is_zh {
                                                        "正在收集 CI 失败…"
                                                    } else {
                                                        "Collecting CI logs…"
                                                    }
                                                } else if is_zh {
                                                    "交给 AI 分析 CI 失败"
                                                } else {
                                                    "Ask AI about CI failure"
                                                })
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.start_code_review_ai_analysis_action(
                                                            pr_num, true, window, cx,
                                                        );
                                                    },
                                                )),
                                        )
                                    })
                                    .child(
                                        Button::new("cr-tab-summary")
                                            .ghost()
                                            .xsmall()
                                            .selected(right_tab == 0)
                                            .child(if is_zh {
                                                "摘要与评论 (Summary)"
                                            } else {
                                                "Summary"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.gh.code_review_right_tab = 0;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("cr-tab-changes")
                                            .ghost()
                                            .xsmall()
                                            .selected(right_tab == 1)
                                            .child(format!(
                                                "{} ({})",
                                                if is_zh { "文件变更" } else { "Changes" },
                                                diff_files.len()
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.gh.code_review_right_tab = 1;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("cr-tab-more")
                                            .ghost()
                                            .xsmall()
                                            .selected(
                                                right_tab >= 2 || self.gh.cr_more_popover_open,
                                            )
                                            .child(if is_zh { "更多 ▾" } else { "More ▾" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.gh.cr_more_popover_open =
                                                    !this.gh.cr_more_popover_open;
                                                this.gh.cr_label_popover_open = false;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when(self.gh.cr_label_popover_open, |hdr| {
                        let filter_lc = label_filter.to_lowercase();
                        let custom_lbl = label_filter.clone();
                        hdr.child(
                            div()
                                .p_2()
                                .rounded(px(8.))
                                .bg(colors.panel_surface)
                                .border_1()
                                .border_color(colors.border_subtle)
                                .v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .when_some(
                                            self.gh.cr_label_filter_input.as_ref(),
                                            |row, inp| {
                                                row.child(
                                                    div()
                                                        .w(px(220.))
                                                        .child(Input::new(inp).h(px(24.))),
                                                )
                                            },
                                        )
                                        .when(!custom_lbl.is_empty(), |row| {
                                            let lbl_add = custom_lbl.clone();
                                            row.child(
                                                Button::new("cr-add-custom-label")
                                                    .secondary()
                                                    .xsmall()
                                                    .child(if is_zh {
                                                        format!("切换「{custom_lbl}」")
                                                    } else {
                                                        format!("Toggle `{custom_lbl}`")
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.toggle_cr_pr_label_action(
                                                                pr_num,
                                                                lbl_add.clone(),
                                                                cx,
                                                            );
                                                            if let Some(ref inp) =
                                                                this.gh.cr_label_filter_input
                                                            {
                                                                inp.update(cx, |s, cx| {
                                                                    s.clean(window, cx)
                                                                });
                                                            }
                                                        },
                                                    )),
                                            )
                                        }),
                                )
                                .when(!self.gh.gh_labels.is_empty(), |box_col| {
                                    box_col.child(
                                        div().h_flex().flex_wrap().gap_1().children(
                                            self.gh
                                                .gh_labels
                                                .iter()
                                                .filter(|l| {
                                                    filter_lc.is_empty()
                                                        || l.name
                                                            .to_lowercase()
                                                            .contains(&filter_lc)
                                                })
                                                .take(18)
                                                .enumerate()
                                                .map(|(r_idx, repo_lbl)| {
                                                    let active = pr.labels.iter().any(|existing| {
                                                        existing
                                                            .eq_ignore_ascii_case(&repo_lbl.name)
                                                    });
                                                    let name_toggle = repo_lbl.name.clone();
                                                    Button::new(("cr-repo-lbl", r_idx))
                                                        .ghost()
                                                        .xsmall()
                                                        .selected(active)
                                                        .child(if active {
                                                            format!("✓ {}", repo_lbl.name)
                                                        } else {
                                                            repo_lbl.name.clone()
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.toggle_cr_pr_label_action(
                                                                    pr_num,
                                                                    name_toggle.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                }),
                                        ),
                                    )
                                }),
                        )
                    })
                    .when(self.gh.cr_more_popover_open, |hdr| {
                        let is_pinned = self.preferences.pinned_prs.iter().any(|pinned| {
                            pinned.workspace_key == ws_key && pinned.number == pr_num
                        });
                        hdr.child(
                            div()
                                .p_2()
                                .rounded(px(8.))
                                .bg(colors.panel_surface)
                                .border_1()
                                .border_color(colors.border_subtle)
                                .v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .child(
                                            Button::new("cr-more-manage-labels")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.gh.cr_label_popover_open)
                                                .child(if is_zh {
                                                    "管理标签"
                                                } else {
                                                    "Manage labels"
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.gh.cr_more_popover_open = false;
                                                    this.toggle_cr_label_popover_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("cr-more-security")
                                                .ghost()
                                                .xsmall()
                                                .selected(right_tab == 2)
                                                .child(if is_zh {
                                                    "安全影响扫描"
                                                } else {
                                                    "Security scan"
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.gh.code_review_right_tab = 2;
                                                    this.gh.cr_more_popover_open = false;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("cr-more-hotspots")
                                                .ghost()
                                                .xsmall()
                                                .selected(right_tab == 3)
                                                .child(if is_zh {
                                                    "架构与热点"
                                                } else {
                                                    "Architecture & hotspots"
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.gh.code_review_right_tab = 3;
                                                    this.gh.cr_more_popover_open = false;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("cr-more-pin")
                                                .ghost()
                                                .xsmall()
                                                .child(if is_zh {
                                                    if is_pinned {
                                                        "取消置顶"
                                                    } else {
                                                        "置顶此条"
                                                    }
                                                } else if is_pinned {
                                                    "Unpin"
                                                } else {
                                                    "Pin"
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_pin_pr_item_action(&pr_for_pin, cx);
                                                    this.gh.cr_more_popover_open = false;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                    }),
            )
            .child(if right_tab == 0 {
                self.render_code_review_summary_tab(
                    host, pr_num, &rev_token, pr, comments, ws_key, is_zh, cx,
                )
            } else if right_tab == 2 {
                self.render_code_review_security_tab(pr, diff_files, is_zh, cx)
            } else if right_tab == 3 {
                self.render_code_review_hotspots_tab(pr, diff_files, is_zh, cx)
            } else {
                self.render_code_review_changes_tab(
                    host, pr_num, &rev_token, diff_files, comments, ws_key, is_zh, cx,
                )
            })
            .into_any_element()
    }

    fn render_code_review_security_tab(
        &self,
        pr: &GhPrSummary,
        diff_files: &[(String, String)],
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let findings = review::audit_diff_security_impact(diff_files);
        let pr_num = pr.number;
        let pr_title = pr.title.clone();
        let findings_for_ai = findings.clone();
        div()
            .id("cr-security-tab-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .p_3()
                    .rounded(px(8.))
                    .bg(colors.panel_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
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
                                    .text_size(self.ui_px(13.))
                                    .font_semibold()
                                    .text_color(colors.text)
                                    .child(if is_zh {
                                        format!("Diff 安全影响静态审查（共发现 {} 项）", findings.len())
                                    } else {
                                        format!("Diff Security Impact Audit ({} finding(s))", findings.len())
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_px(11.5))
                                    .text_color(colors.text_muted)
                                    .child(if is_zh {
                                        "纯 Rust 零外部进程扫描：硬编码凭证、TLS 校验绕过、动态代码/Shell 注入、unsafe 边界及自动化钩子变更。"
                                    } else {
                                        "Pure-Rust zero-process scan across added lines: secrets, TLS bypass, dynamic exec sinks, unsafe blocks, and hook/CI surfaces."
                                    }),
                            ),
                    )
                    .when(!findings.is_empty(), |hdr| {
                        hdr.child(
                            Button::new("cr-security-fix-ai-btn")
                                .primary()
                                .xsmall()
                                .child(if is_zh {
                                    "交由 AI 修复安全隐患"
                                } else {
                                    "Fix Findings with AI"
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.sidebar.selected_nav = "chat";
                                    let bullets: Vec<String> = findings_for_ai
                                        .iter()
                                        .take(16)
                                        .map(|f| {
                                            format!(
                                                "- [{} {}] `{}`:L{} — {}",
                                                f.severity.label_en(),
                                                f.rule_id,
                                                f.file,
                                                f.line,
                                                f.title_en
                                            )
                                        })
                                        .collect();
                                    let prompt = format!(
                                        "Review and remediate the following security findings on #{pr_num} ({pr_title}):\n{}",
                                        bullets.join("\n")
                                    );
                                    this.prefill_composer_draft(prompt, window, cx);
                                })),
                        )
                    }),
            )
            .when(findings.is_empty(), |col| {
                col.child(
                    div()
                        .p_4()
                        .rounded(px(8.))
                        .bg(colors.success_surface)
                        .text_size(self.ui_px(12.5))
                        .text_color(colors.success_text)
                        .child(if is_zh {
                            "✓ 当前变更集未检测到硬编码密钥、证书校验关闭、高危命令拼接或敏感钩子修改。"
                        } else {
                            "✓ No hardcoded secrets, TLS bypasses, dynamic injection sinks, or hook surface edits detected in this diff."
                        }),
                )
            })
            .children(findings.into_iter().enumerate().map(|(f_idx, item)| {
                let (badge_bg, badge_fg) = match item.severity {
                    review::DiffSecuritySeverity::Critical => (colors.danger_surface, colors.danger_text),
                    review::DiffSecuritySeverity::High => (colors.warning_surface, colors.warning_text),
                    review::DiffSecuritySeverity::Medium => (colors.active_row, colors.text),
                };
                let jump_file = item.file.clone();
                let jump_line = item.line;
                div()
                    .id(("cr-sec-finding", f_idx))
                    .p_3()
                    .rounded(px(8.))
                    .bg(colors.panel_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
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
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(badge_bg)
                                            .text_size(self.ui_px(10.5))
                                            .font_semibold()
                                            .text_color(badge_fg)
                                            .child(format!(
                                                "{} · {}",
                                                if is_zh {
                                                    item.severity.label_zh()
                                                } else {
                                                    item.severity.label_en()
                                                },
                                                item.rule_id
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_px(12.5))
                                            .font_semibold()
                                            .text_color(colors.text)
                                            .child(if is_zh {
                                                item.title_zh
                                            } else {
                                                item.title_en
                                            }),
                                    ),
                            )
                            .child(
                                Button::new(("cr-sec-jump", f_idx))
                                    .ghost()
                                    .xsmall()
                                    .child(format!("{}:L{}", item.file, item.line))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.gh.active_pr_diff_selected = Some(jump_file.clone());
                                        this.gh.code_review_right_tab = 1;
                                        let _ = jump_line;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(self.ui_px(11.5))
                            .text_color(colors.text_muted)
                            .child(if is_zh { item.detail_zh } else { item.detail_en }),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(5.))
                            .bg(colors.surface)
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(self.ui_px(11.5))
                            .text_color(colors.text)
                            .child(item.snippet),
                    )
            }))
            .into_any_element()
    }

    fn extract_replaced_lines_for_cr_suggestion(
        &self,
        path: &str,
        start_line: usize,
        end_line: usize,
    ) -> Vec<String> {
        if path.is_empty() || start_line == 0 || end_line < start_line {
            return Vec::new();
        }
        if let Some((_, patch)) = self.gh.active_pr_diff_files.iter().find(|(p, _)| p == path) {
            let mut hits: Vec<(usize, String)> = Vec::new();
            for hunk in review::parse_unified_diff(patch) {
                for dl in hunk.lines {
                    if let Some(nl) = dl.new_line {
                        if nl >= start_line && nl <= end_line {
                            hits.push((nl, dl.text));
                        }
                    }
                }
            }
            if !hits.is_empty() {
                hits.sort_by_key(|(line, _)| *line);
                return hits.into_iter().map(|(_, text)| text).collect();
            }
        }
        if let Ok(raw) =
            crate::file_browser::read_preview_file(&self.active_workspace_dir(), path, 128 * 1024)
        {
            return raw
                .lines()
                .skip(start_line.saturating_sub(1))
                .take(end_line - start_line + 1)
                .map(str::to_string)
                .collect();
        }
        Vec::new()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_cr_comment_card(
        &self,
        id_seed: usize,
        host: CodeReviewHost,
        pr_num: u64,
        rev_token: &str,
        comment: &GhPrReviewComment,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let suggestions = extract_markdown_suggestions(&comment.body);
        let file_path = comment.path.clone();
        let target_line = comment.line.unwrap_or(1);
        let range_start = comment
            .start_line
            .filter(|start| *start > 0 && *start <= target_line)
            .unwrap_or(target_line);
        let expected_original =
            self.extract_pr_diff_original_lines(&file_path, range_start, target_line);
        let expected_for_apply = expected_original.clone();

        div()
            .id(("cr-comment-card", id_seed))
            .p_3()
            .rounded(px(10.))
            .bg(colors.panel_surface)
            .border_1()
            .border_color(colors.border_subtle)
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .text_size(self.ui_px(11.5))
                    .text_color(colors.text_muted)
                    .child(format!(
                        "@{}  ·  {}{}",
                        comment.author,
                        if comment.path.is_empty() {
                            "general"
                        } else {
                            &comment.path
                        },
                        comment
                            .line
                            .map(|l| format!(":{l}"))
                            .unwrap_or_default()
                    ))
                    .when(comment.resolved, |d| {
                        d.child(
                            div()
                                .text_color(colors.success_text)
                                .child(if is_zh { "✓ 已解决" } else { "✓ Resolved" }),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(self.ui_px(12.5))
                    .line_height(px(18.))
                    .text_color(colors.text)
                    .child(comment.body.clone()),
            )
            .child({
                let body_for_ai = comment.body.clone();
                let path_for_ai = file_path.clone();
                let line_for_ai = comment.line;
                let prefix_for_ai = host.item_prefix();
                div().h_flex().items_center().gap_1().child(
                    Button::new(("cr-comment-ai", id_seed))
                        .ghost()
                        .xsmall()
                        .icon(Glyph::Sparkles)
                        .child(if is_zh {
                            "交给 AI 分析此讨论"
                        } else {
                            "Ask AI about this comment"
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.sidebar.selected_nav = "chat";
                            let loc = if path_for_ai.is_empty() {
                                "general".to_string()
                            } else if let Some(line_no) = line_for_ai {
                                format!("{path_for_ai}:{line_no}")
                            } else {
                                path_for_ai.clone()
                            };
                            let prompt = if this.language == Language::Chinese {
                                format!(
                                    "请分析 {prefix_for_ai}{pr_num} 中 `{loc}` 的评审讨论，并给出处理方案：\n\n> {body_for_ai}\n\n请先核对当前工作区代码与远程 PR/MR 差异；如需修改，请先说明计划，在隔离 worktree 或当前工作区完成最小修改并运行相关本地验证。未经我确认，不要 push、合并或回帖；本地验证完成后提醒我刷新 PR/MR 状态。"
                                )
                            } else {
                                format!(
                                    "Analyze this review discussion on `{loc}` in {prefix_for_ai}{pr_num} and propose a fix:\n\n> {body_for_ai}\n\nVerify against the current workspace code and remote PR/MR diff first. If code changes are needed, explain the plan, make the minimal change in an isolated worktree or the current workspace, and run local verification. Do not push, merge, or post replies without my confirmation; remind me to refresh the PR/MR after local verification."
                                )
                            };
                            this.prefill_composer_draft(prompt, window, cx);
                        })),
                )
            })
            .children(suggestions.into_iter().enumerate().map(|(s_idx, sug)| {
                let sug_for_copy = sug.clone();
                let sug_for_direct = sug.clone();
                let sug_for_apply = sug.clone();
                let path_for_direct = file_path.clone();
                let path_for_apply = file_path.clone();
                let expected_for_direct = expected_for_apply.clone();
                let rev_for_direct = rev_token.to_string();
                let btn_seed = id_seed.saturating_mul(16).saturating_add(s_idx);
                div()
                    .p_2p5()
                    .rounded(px(8.))
                    .bg(colors.surface)
                    .border_1()
                    .border_color(colors.success_border)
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
                                    .text_size(self.ui_px(11.))
                                    .font_semibold()
                                    .text_color(colors.success_text)
                                    .child(if is_zh {
                                        "建议修改 (Suggested Change)"
                                    } else {
                                        "Suggested Change"
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new(("cr-copy-sug", btn_seed))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::Copy)
                                            .child(if is_zh { "复制" } else { "Copy" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    sug_for_copy.clone(),
                                                ));
                                                this.status_message = this
                                                    .tr("已复制建议代码", "Copied suggestion")
                                                    .into();
                                                cx.notify();
                                            })),
                                    )
                                    .when(
                                        !path_for_direct.is_empty()
                                            && !expected_for_direct.is_empty()
                                            && !rev_for_direct.trim().is_empty(),
                                        |row| {
                                            row.child(
                                                Button::new(("cr-direct-apply-sug", btn_seed))
                                                    .secondary()
                                                    .xsmall()
                                                    .disabled(self.gh.gh_loading)
                                                    .child(if is_zh {
                                                        "校验后应用到文件"
                                                    } else {
                                                        "Apply to File (verified)"
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.apply_pr_comment_suggestion_verified_action(
                                                                host,
                                                                pr_num,
                                                                rev_for_direct.clone(),
                                                                path_for_direct.clone(),
                                                                range_start,
                                                                expected_for_direct.clone(),
                                                                sug_for_direct.clone(),
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                        },
                                    )
                                    .when(!path_for_apply.is_empty(), |row| {
                                        row.child(
                                            Button::new(("cr-apply-sug", btn_seed))
                                                .ghost()
                                                .xsmall()
                                                .child(if is_zh {
                                                    "交由 AI 应用"
                                                } else {
                                                    "Apply via Agent"
                                                })
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.sidebar.selected_nav = "chat";
                                                        let prompt = format!(
                                                            "Apply this review suggestion to `{}` around line {}:\n```\n{}\n```",
                                                            path_for_apply, target_line, sug_for_apply
                                                        );
                                                        this.prefill_composer_draft(
                                                            prompt, window, cx,
                                                        );
                                                    },
                                                )),
                                        )
                                    }),
                            ),
                    )
                    .child({
                        let sug_lines: Vec<String> =
                            sug.lines().map(str::to_string).collect();
                        let replaced = self.extract_replaced_lines_for_cr_suggestion(
                            &file_path,
                            range_start,
                            target_line,
                        );
                        div()
                            .v_flex()
                            .gap(px(1.))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(self.ui_px(11.5))
                            .children(replaced.into_iter().enumerate().map(|( idx, old_ln)| {
                                div()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded(px(3.))
                                    .bg(colors.danger_surface)
                                    .text_color(colors.danger_text)
                                    .child(format!("- {:>4} | {old_ln}", range_start + idx))
                            }))
                            .children(sug_lines.into_iter().enumerate().map(|(idx, new_ln)| {
                                div()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded(px(3.))
                                    .bg(colors.success_surface)
                                    .text_color(colors.success_text)
                                    .child(format!("+ {:>4} | {new_ln}", range_start + idx))
                            }))
                    })
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_code_review_summary_tab(
        &self,
        host: CodeReviewHost,
        pr_num: u64,
        rev_token: &str,
        pr: &GhPrSummary,
        comments: &[GhPrReviewComment],
        ws_key: &str,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let pr_for_pin = pr.clone();
        let is_pinned = self
            .preferences
            .pinned_prs
            .iter()
            .any(|pinned| pinned.workspace_key == ws_key && pinned.number == pr_num);
        let item_prefix = host.item_prefix();
        let native_inline = host.supports_native_inline_comments();
        div()
            .id("cr-summary-tab-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .p_3()
                    .rounded(px(10.))
                    .bg(colors.panel_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(self.ui_px(12.5))
                            .text_color(colors.text)
                            .child(if is_zh {
                                format!(
                                    "评审状态：{}  ·  CI：{}  ·  讨论线程：{} 条",
                                    if pr.review_decision.is_empty() {
                                        "待评审"
                                    } else {
                                        &pr.review_decision
                                    },
                                    if pr.checks_summary.is_empty() {
                                        "无"
                                    } else {
                                        &pr.checks_summary
                                    },
                                    comments.len()
                                )
                            } else {
                                format!(
                                    "Decision: {}  ·  CI: {}  ·  Comments: {}",
                                    if pr.review_decision.is_empty() {
                                        "Pending"
                                    } else {
                                        &pr.review_decision
                                    },
                                    pr.checks_summary,
                                    comments.len()
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("cr-ai-analyze-pr")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.cr_ai_loading)
                                    .icon(Glyph::Sparkles)
                                    .child(if self.gh.cr_ai_loading {
                                        if is_zh {
                                            "正在收集 PR / MR 上下文…".to_string()
                                        } else {
                                            "Collecting PR/MR context…".to_string()
                                        }
                                    } else if is_zh {
                                        format!("交给 AI 分析此 {item_prefix}{pr_num}")
                                    } else {
                                        format!("Ask AI about {item_prefix}{pr_num}")
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.start_code_review_ai_analysis_action(
                                            pr_num, false, window, cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("cr-toggle-pin")
                                    .ghost()
                                    .xsmall()
                                    .child(if is_zh {
                                        if is_pinned { "取消置顶" } else { "置顶" }
                                    } else if is_pinned {
                                        "Unpin"
                                    } else {
                                        "Pin"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_pin_pr_item_action(&pr_for_pin, cx);
                                    })),
                            ),
                    ),
            )
            .when(comments.is_empty(), |col| {
                col.child(
                    div()
                        .p_3()
                        .text_size(self.ui_px(12.))
                        .text_color(colors.text_muted)
                        .child(if is_zh {
                            if native_inline {
                                "暂无评审评论。切换到「文件变更」可点击任意代码行撰写行内评论并自动保存草稿。"
                            } else {
                                "暂无评审评论。GitLab 在此不提供原生行内讨论；切换到「文件变更」后提交的评审意见会作为带路径与行号的普通评论发布。"
                            }
                        } else if native_inline {
                            "No review comments yet. Switch to Changes to click any diff line and post inline comments."
                        } else {
                            "No review comments yet. GitLab does not expose native inline discussions here; comments from Changes are posted as regular notes that reference the path and line."
                        }),
                )
            })
            .children(comments.iter().enumerate().map(|(c_idx, comment)| {
                self.render_cr_comment_card(
                    c_idx, host, pr_num, rev_token, comment, is_zh, cx,
                )
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_code_review_changes_tab(
        &self,
        host: CodeReviewHost,
        pr_num: u64,
        rev_token: &str,
        diff_files: &[(String, String)],
        comments: &[GhPrReviewComment],
        ws_key: &str,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        if diff_files.is_empty() {
            return div()
                .flex_1()
                .p_6()
                .text_size(self.ui_px(12.5))
                .text_color(colors.text_muted)
                .child(if is_zh {
                    "正在加载或尚未拉取此 PR / MR 的文件补丁，请点击左侧条目加载 Diff。"
                } else {
                    "Diff not loaded yet. Click the PR / MR item in the left list to fetch changed files."
                })
                .into_any_element();
        }

        let collapse_tests =
            self.preferences.collapse_test_files_by_default && !self.gh.cr_show_collapsed_tests;
        let total_test_files = diff_files
            .iter()
            .filter(|(p, _)| review::is_test_file_path(p))
            .count();

        let first_non_test = diff_files
            .iter()
            .find(|(p, _)| !collapse_tests || !review::is_test_file_path(p))
            .or_else(|| diff_files.first())
            .map(|(p, _)| p.as_str())
            .unwrap_or("");

        let selected_path = self
            .gh
            .active_pr_diff_selected
            .as_deref()
            .filter(|sel| diff_files.iter().any(|(p, _)| p == *sel))
            .unwrap_or(first_non_test);

        let active_patch = diff_files
            .iter()
            .find(|(p, _)| p == selected_path)
            .map(|(_, patch)| patch.as_str())
            .unwrap_or("");

        let hunks = review::parse_unified_diff(active_patch);
        let mut rendered_comment_ids: HashSet<usize> = HashSet::new();
        let mut diff_rows: Vec<AnyElement> = Vec::new();

        if hunks.is_empty() {
            for (raw_idx, line) in active_patch.lines().take(400).enumerate() {
                let (bg, fg) = if line.starts_with('+') && !line.starts_with("+++") {
                    (colors.success_surface, colors.success_text)
                } else if line.starts_with('-') && !line.starts_with("---") {
                    (colors.danger_surface, colors.danger_text)
                } else if line.starts_with("@@") {
                    (colors.panel_surface, colors.link)
                } else {
                    (gpui::transparent_black(), colors.text)
                };
                diff_rows.push(
                    div()
                        .id(("cr-raw-diff-line", raw_idx))
                        .w_full()
                        .px_2()
                        .py(px(1.))
                        .bg(bg)
                        .text_color(fg)
                        .child(line.to_string())
                        .into_any_element(),
                );
            }
        } else {
            let mut row_counter = 0usize;
            for (h_idx, hunk) in hunks.iter().enumerate() {
                diff_rows.push(
                    div()
                        .id(("cr-hunk-hdr", h_idx))
                        .w_full()
                        .mt(if h_idx == 0 { px(0.) } else { px(8.) })
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .bg(colors.panel_surface)
                        .border_1()
                        .border_color(colors.border_subtle)
                        .text_size(self.ui_px(11.))
                        .text_color(colors.link)
                        .child(hunk.header.clone())
                        .into_any_element(),
                );

                for dline in &hunk.lines {
                    let r_id = row_counter;
                    row_counter += 1;
                    let anchor_line = dline.new_line.or(dline.old_line).unwrap_or(1).max(1);
                    let (bg, fg, sign) = match dline.kind {
                        DiffLineKind::Added => (colors.success_surface, colors.success_text, "+"),
                        DiffLineKind::Removed => (colors.danger_surface, colors.danger_text, "-"),
                        DiffLineKind::Context => (gpui::transparent_black(), colors.text, " "),
                    };
                    let old_num_txt = dline
                        .old_line
                        .map(|n| format!("{n:>4}"))
                        .unwrap_or_else(|| "    ".into());
                    let new_num_txt = dline
                        .new_line
                        .map(|n| format!("{n:>4}"))
                        .unwrap_or_else(|| "    ".into());

                    let draft_key = Self::pr_comment_draft_key(
                        host,
                        ws_key,
                        pr_num,
                        selected_path,
                        anchor_line,
                    );
                    let has_draft = self
                        .preferences
                        .pr_comment_drafts
                        .get(&draft_key)
                        .is_some_and(|d| !d.trim().is_empty());
                    let is_composer_target = self
                        .gh
                        .cr_inline_comment_target
                        .as_ref()
                        .is_some_and(|(p, l)| p == selected_path && *l == anchor_line)
                        && (dline.new_line.is_some() || dline.kind == DiffLineKind::Removed);

                    let path_for_click = selected_path.to_string();
                    diff_rows.push(
                        div()
                            .id(("cr-hunk-row", r_id))
                            .w_full()
                            .cursor_pointer()
                            .px_1p5()
                            .py(px(1.))
                            .bg(bg)
                            .hover(|s| s.bg(colors.hover_row))
                            .h_flex()
                            .items_start()
                            .gap_2()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_cr_inline_line_comment_action(
                                    pr_num,
                                    path_for_click.clone(),
                                    anchor_line,
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(colors.text_muted)
                                    .text_size(self.ui_px(10.5))
                                    .child(format!("{old_num_txt} {new_num_txt}")),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(14.))
                                    .text_color(if is_composer_target || has_draft {
                                        colors.link
                                    } else {
                                        colors.text_muted
                                    })
                                    .child(if has_draft { "✎" } else { "+" }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_color(fg)
                                    .child(format!("{sign}{}", dline.text)),
                            )
                            .into_any_element(),
                    );

                    // Render inline review comments anchored on this `(selected_path, anchor_line)` once.
                    if dline.kind != DiffLineKind::Removed || dline.new_line.is_none() {
                        for (c_idx, comment) in comments.iter().enumerate() {
                            if comment.path == selected_path
                                && comment.line == Some(anchor_line)
                                && rendered_comment_ids.insert(c_idx)
                            {
                                diff_rows.push(
                                    div()
                                        .w_full()
                                        .pl_8()
                                        .py_1p5()
                                        .child(self.render_cr_comment_card(
                                            10_000 + c_idx,
                                            host,
                                            pr_num,
                                            rev_token,
                                            comment,
                                            is_zh,
                                            cx,
                                        ))
                                        .into_any_element(),
                                );
                            }
                        }
                    }

                    // Render inline line-comment composer with auto-saved draft controls.
                    if is_composer_target {
                        let line_text_for_sug = dline.text.clone();
                        diff_rows.push(
                            div()
                                .id(("cr-inline-composer", r_id))
                                .w_full()
                                .pl_8()
                                .py_1p5()
                                .child(
                                    div()
                                        .p_2p5()
                                        .rounded(px(8.))
                                        .bg(colors.panel_surface)
                                        .border_1()
                                        .border_color(colors.link)
                                        .v_flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .text_size(self.ui_px(11.))
                                                .text_color(colors.text_muted)
                                                .child(if host.supports_native_inline_comments() {
                                                    if is_zh {
                                                        format!(
                                                            "行内评审评论 · {selected_path}:{anchor_line}{}",
                                                            if has_draft { "（已保存草稿）" } else { "" }
                                                        )
                                                    } else {
                                                        format!(
                                                            "Inline comment · {selected_path}:{anchor_line}{}",
                                                            if has_draft { " (draft saved)" } else { "" }
                                                        )
                                                    }
                                                } else if is_zh {
                                                    format!(
                                                        "评审评论 · {selected_path}:{anchor_line}（将作为带路径行号的普通评论提交）{}",
                                                        if has_draft { "（已保存草稿）" } else { "" }
                                                    )
                                                } else {
                                                    format!(
                                                        "Review note · {selected_path}:{anchor_line} (posted as a regular note with path:line){}",
                                                        if has_draft { " (draft saved)" } else { "" }
                                                    )
                                                }),
                                        )
                                        .when_some(
                                            self.gh.cr_inline_comment_input.as_ref(),
                                            |box_col, inp| {
                                                box_col.child(Input::new(inp))
                                            },
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            Button::new((
                                                                "cr-ins-sug-tpl",
                                                                r_id,
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .child("+ Suggestion")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    if let Some(ref inp) = this
                                                                        .gh
                                                                        .cr_inline_comment_input
                                                                    {
                                                                        let cur = inp
                                                                            .read(cx)
                                                                            .value()
                                                                            .to_string();
                                                                        let tpl = format!(
                                                                            "{}```suggestion\n{}\n```",
                                                                            if cur.trim().is_empty()
                                                                            {
                                                                                String::new()
                                                                            } else {
                                                                                format!("{cur}\n")
                                                                            },
                                                                            line_text_for_sug
                                                                        );
                                                                        inp.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    tpl, window,
                                                                                    cx,
                                                                                );
                                                                                s.focus(
                                                                                    window, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                        this.sync_cr_inline_comment_draft_action(pr_num, cx);
                                                                    }
                                                                },
                                                            )),
                                                        )
                                                        .child(
                                                            Button::new((
                                                                "cr-save-line-draft",
                                                                r_id,
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .child(if is_zh {
                                                                "保存草稿"
                                                            } else {
                                                                "Save Draft"
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.sync_cr_inline_comment_draft_action(pr_num, cx);
                                                                    this.status_message = this
                                                                        .tr(
                                                                            "已保存行内评审草稿",
                                                                            "Saved inline comment draft",
                                                                        )
                                                                        .into();
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            Button::new((
                                                                "cr-cancel-line-cmt",
                                                                r_id,
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .child(if is_zh {
                                                                "收起"
                                                            } else {
                                                                "Close"
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.sync_cr_inline_comment_draft_action(pr_num, cx);
                                                                    this.gh
                                                                        .cr_inline_comment_target =
                                                                        None;
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        )
                                                        .child(
                                                            Button::new((
                                                                "cr-submit-line-cmt",
                                                                r_id,
                                                            ))
                                                            .primary()
                                                            .xsmall()
                                                            .child(if host.supports_native_inline_comments() {
                                                                if is_zh {
                                                                    "提交行内评论"
                                                                } else {
                                                                    "Post Inline Comment"
                                                                }
                                                            } else if is_zh {
                                                                "提交普通评论"
                                                            } else {
                                                                "Post Regular Note"
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.submit_cr_inline_line_comment_action(pr_num, window, cx);
                                                                },
                                                            )),
                                                        ),
                                                ),
                                        ),
                                )
                                .into_any_element(),
                        );
                    }
                }
            }
        }

        // Also surface file-scoped comments whose line lies outside visible diff hunks at bottom of file.
        for (c_idx, comment) in comments.iter().enumerate() {
            if comment.path == selected_path && !rendered_comment_ids.contains(&c_idx) {
                diff_rows.push(
                    div()
                        .w_full()
                        .mt_2()
                        .child(self.render_cr_comment_card(
                            20_000 + c_idx,
                            host,
                            pr_num,
                            rev_token,
                            comment,
                            is_zh,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
        }

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .h_flex()
            .child(
                div()
                    .id("code-review-files-col")
                    .w(px(270.))
                    .h_full()
                    .flex_shrink_0()
                    .border_r_1()
                    .border_color(colors.border_subtle)
                    .v_flex()
                    .when(total_test_files > 0, |col| {
                        col.child(
                            div()
                                .px_2()
                                .py_1p5()
                                .border_b_1()
                                .border_color(colors.border_subtle)
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .child(
                                    Button::new("cr-toggle-collapse-tests-pref")
                                        .ghost()
                                        .xsmall()
                                        .selected(self.preferences.collapse_test_files_by_default)
                                        .child(if is_zh {
                                            "默认折叠测试"
                                        } else {
                                            "Collapse tests"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preferences.collapse_test_files_by_default =
                                                !this.preferences.collapse_test_files_by_default;
                                            this.gh.cr_show_collapsed_tests = false;
                                            this.persist_active_session();
                                            cx.notify();
                                        })),
                                )
                                .when(self.preferences.collapse_test_files_by_default, |bar| {
                                    bar.child(
                                        Button::new("cr-expand-collapsed-tests")
                                            .ghost()
                                            .xsmall()
                                            .child(if self.gh.cr_show_collapsed_tests {
                                                if is_zh {
                                                    "收起测试".into()
                                                } else {
                                                    "Hide".into()
                                                }
                                            } else if is_zh {
                                                format!("展开({total_test_files})")
                                            } else {
                                                format!("Show({total_test_files})")
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.gh.cr_show_collapsed_tests =
                                                    !this.gh.cr_show_collapsed_tests;
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                    })
                    .child(
                        div()
                            .id("cr-diff-files-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .v_flex()
                            .gap_1()
                            .children(
                                diff_files
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, (path, _))| {
                                        !collapse_tests
                                            || path == selected_path
                                            || !review::is_test_file_path(path)
                                    })
                                    .map(|(idx, (path, _))| {
                                        let rev_key = github::viewed_pr_revision_key(
                                            host, ws_key, pr_num, rev_token, path,
                                        );
                                        let viewed =
                                            self.preferences.viewed_pr_files.contains(&rev_key);
                                        let is_sel = path == selected_path;
                                        let file_cmt_cnt =
                                            comments.iter().filter(|c| c.path == *path).count();
                                        let path_click = path.clone();
                                        div()
                                            .id(("cr-file-item", idx))
                                            .cursor_pointer()
                                            .px_2()
                                            .py_1p5()
                                            .rounded(px(7.))
                                            .bg(if is_sel {
                                                colors.active_row
                                            } else {
                                                gpui::transparent_black()
                                            })
                                            .hover(|s| s.bg(colors.hover_row))
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1p5()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.sync_cr_inline_comment_draft_action(
                                                    pr_num, cx,
                                                );
                                                this.gh.active_pr_diff_selected =
                                                    Some(path_click.clone());
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(self.ui_px(11.5))
                                                    .text_color(if viewed {
                                                        colors.text_muted
                                                    } else {
                                                        colors.text
                                                    })
                                                    .child(if file_cmt_cnt > 0 {
                                                        format!("{path} ({file_cmt_cnt})")
                                                    } else {
                                                        path.clone()
                                                    }),
                                            )
                                            .child(
                                                Button::new(("cr-toggle-viewed", idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(viewed)
                                                    .child(if viewed { "✓" } else { "○" })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.toggle_pr_file_viewed_action(
                                                                rev_key.clone(),
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .id("cr-diff-patch-scroll")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .p_3()
                    .v_flex()
                    .gap(px(1.))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(self.ui_px(11.5))
                    .child(
                        div()
                            .w_full()
                            .mb_2()
                            .px_2()
                            .py_1p5()
                            .rounded(px(6.))
                            .bg(colors.panel_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .font_family(crate::theme::UI_FONT_FAMILY)
                            .text_size(self.ui_px(11.))
                            .text_color(colors.text_muted)
                            .child(if is_zh {
                                format!(
                                    "远程 {} 差异快照（revision {}）；应用建议前会校验远程版本与本地原始行。本地改动请使用顶栏「本地更改 (/review)」。",
                                    host.label(),
                                    rev_token.chars().take(12).collect::<String>()
                                )
                            } else {
                                format!(
                                    "Remote {} diff snapshot (revision {}); suggestion apply verifies both remote revision and local original lines. Use Local Changes (/review) for local edits.",
                                    host.label(),
                                    rev_token.chars().take(12).collect::<String>()
                                )
                            }),
                    )
                    .children(diff_rows),
            )
            .into_any_element()
    }
}
