//! First-Class Pinnable `Code Review` Primary Workbench (`selected_nav == "code_review"`).
//!
//! Unifies GitHub PR (`gh`) and GitLab MR (`glab`) review workflows in pure GPUI:
//! - Left Inbox: `Assigned`, `Team / Review`, `Authored`, `Pinned`, `Stack`, `Recents`, plus Local `/review`
//! - Right Workbench: `Summary` & `Changes` tabs, revision-scoped `Mark as viewed` (`preferences.viewed_pr_files`),
//!   highlighted ```` ```suggestion ```` cards (Apply / Copy), 1-click `Fix CI` on failing checks, and `@Capture` window demo snapshot.

use super::*;
use cnx_app::github::{CodeReviewHost, GhPrReviewComment, GhPrSummary, PrInboxSection};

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
                if section == PrInboxSection::TeamReview
                    && !self.gh.gh_review_requested_prs.is_empty()
                {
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
                })
                .collect(),
            PrInboxSection::Stack => {
                // Dependent PR stack: PRs whose base_ref is another open PR's head_ref or vice versa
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
            items
                .iter()
                .find(|p| p.number == num)
                .or_else(|| source_list.iter().find(|p| p.number == num))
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
                                "Code Review 代码评审工作台"
                            } else {
                                "Code Review Workbench"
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
                                "本地 /review"
                            } else {
                                "Local /review"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.sidebar.selected_nav = "chat";
                                this.review_ui.review_visible = true;
                                this.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                                this.prefill_composer_draft("/review".into(), window, cx);
                            })),
                    )
                    .child(
                        Button::new("cr-capture-window-demo")
                            .ghost()
                            .xsmall()
                            .icon(Glyph::Camera)
                            .child(if is_zh {
                                "@Capture 窗口截图"
                            } else {
                                "@Capture Window"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.sidebar.selected_nav = "chat";
                                this.capture_window_appshot_to_draft_action(window, cx);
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
        ws_key: &str,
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
                    .h_flex()
                    .flex_wrap()
                    .gap_1()
                    .children(PrInboxSection::ALL.into_iter().enumerate().map(|(idx, sec)| {
                        let (zh, en) = sec.label_zh_en();
                        Button::new(("cr-inbox-sec", idx))
                            .ghost()
                            .xsmall()
                            .selected(section == sec)
                            .child(if is_zh { zh } else { en })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_code_review_inbox_section_action(sec, cx);
                            }))
                    })),
            )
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
                        col.child(
                            div()
                                .p_4()
                                .text_size(self.ui_px(12.))
                                .text_color(colors.text_muted)
                                .child(if is_zh {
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
                        let is_pinned = self
                            .preferences
                            .pinned_prs
                            .iter()
                            .any(|p| p.workspace_key == ws_key && p.number == num);
                        let ci_failed = pr.checks_summary.contains("fail");
                        let pr_for_pin = pr.clone();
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
                                    )
                                    .child(
                                        Button::new(("cr-pin-pr", idx))
                                            .ghost()
                                            .xsmall()
                                            .child(if is_pinned { "★" } else { "☆" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_pin_pr_item_action(&pr_for_pin, cx);
                                            })),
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
        let rev_token = format!("{}:{}", pr.head_ref, diff_files.len());
        let viewed_count = diff_files
            .iter()
            .filter(|(path, _)| {
                let key = github::viewed_pr_revision_key(host, ws_key, pr_num, &rev_token, path);
                self.preferences.viewed_pr_files.contains(&key)
            })
            .count();
        let ci_failed = pr.checks_summary.contains("fail");
        let pr_title_for_fix = pr.title.clone();
        let pr_head_for_fix = pr.head_ref.clone();

        let comments: &[GhPrReviewComment] = self
            .gh
            .gh_selected_pr_comments
            .iter()
            .find(|(n, _)| *n == pr_num)
            .map(|(_, list)| list.as_slice())
            .unwrap_or(&[]);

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
                                    )),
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
                                    Button::new("cr-one-click-fix-ci")
                                        .ghost()
                                        .xsmall()
                                        .icon(Glyph::Wrench)
                                        .child(if is_zh { "一键修复 CI" } else { "Fix CI" })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.sidebar.selected_nav = "chat";
                                            let prompt = if this.language == Language::Chinese {
                                                format!(
                                                    "请检查 {prefix}{pr_num}（{}，分支 `{}`）失败的 CI 流水线日志，定位根因并给出最小修复。",
                                                    pr_title_for_fix, pr_head_for_fix
                                                )
                                            } else {
                                                format!(
                                                    "Inspect the failing CI checks on {prefix}{pr_num} ({}, branch `{}`), identify the root cause, and apply a minimal fix.",
                                                    pr_title_for_fix, pr_head_for_fix
                                                )
                                            };
                                            this.prefill_composer_draft(prompt, window, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("cr-tab-summary")
                                    .ghost()
                                    .xsmall()
                                    .selected(right_tab == 0)
                                    .child(if is_zh { "摘要与评论 (Summary)" } else { "Summary" })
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
                            ),
                    ),
            )
            .child(if right_tab == 0 {
                self.render_code_review_summary_tab(pr, comments, is_zh, cx)
            } else {
                self.render_code_review_changes_tab(
                    host,
                    pr_num,
                    &rev_token,
                    diff_files,
                    ws_key,
                    is_zh,
                    cx,
                )
            })
            .into_any_element()
    }

    fn render_code_review_summary_tab(
        &self,
        pr: &GhPrSummary,
        comments: &[GhPrReviewComment],
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let pr_num = pr.number;
        let pr_title = pr.title.clone();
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
                        Button::new("cr-ai-summarize-pr")
                            .ghost()
                            .xsmall()
                            .icon(Glyph::Sparkles)
                            .child(if is_zh { "AI 深度评审此 PR" } else { "AI Review PR" })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.sidebar.selected_nav = "chat";
                                let prompt = if this.language == Language::Chinese {
                                    format!(
                                        "请对 #{pr_num}（{pr_title}）进行深度代码评审，聚焦正确性、回归风险与可维护性。"
                                    )
                                } else {
                                    format!(
                                        "Perform a thorough code review of #{pr_num} ({pr_title}), focusing on correctness, regression risk, and maintainability."
                                    )
                                };
                                this.prefill_composer_draft(prompt, window, cx);
                            })),
                    ),
            )
            .when(comments.is_empty(), |col| {
                col.child(
                    div()
                        .p_3()
                        .text_size(self.ui_px(12.))
                        .text_color(colors.text_muted)
                        .child(if is_zh {
                            "暂无评审评论。切换到「文件变更」可逐文件审阅并标记已读。"
                        } else {
                            "No review comments yet. Switch to Changes to inspect files and mark them as viewed."
                        }),
                )
            })
            .children(comments.iter().enumerate().map(|(c_idx, comment)| {
                let suggestions = extract_markdown_suggestions(&comment.body);
                let file_path = comment.path.clone();
                let target_line = comment.line.unwrap_or(1);
                div()
                    .id(("cr-comment-card", c_idx))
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
                    .children(suggestions.into_iter().enumerate().map(|(s_idx, sug)| {
                        let sug_for_copy = sug.clone();
                        let sug_for_apply = sug.clone();
                        let path_for_apply = file_path.clone();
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
                                                Button::new(("cr-copy-sug", c_idx * 16 + s_idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(Glyph::Copy)
                                                    .child(if is_zh { "复制" } else { "Copy" })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                sug_for_copy.clone(),
                                                            ),
                                                        );
                                                        this.status_message = this
                                                            .tr("已复制建议代码", "Copied suggestion")
                                                            .into();
                                                        cx.notify();
                                                    })),
                                            )
                                            .when(!path_for_apply.is_empty(), |row| {
                                                row.child(
                                                    Button::new((
                                                        "cr-apply-sug",
                                                        c_idx * 16 + s_idx,
                                                    ))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(if is_zh {
                                                        "发送到对话应用"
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
                            .child(
                                div()
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_size(self.ui_px(11.5))
                                    .text_color(colors.success_text)
                                    .child(sug),
                            )
                    }))
                    .into_any_element()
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

        let selected_path = self
            .gh
            .active_pr_diff_selected
            .as_deref()
            .or_else(|| diff_files.first().map(|(p, _)| p.as_str()))
            .unwrap_or("");
        let active_patch = diff_files
            .iter()
            .find(|(p, _)| p == selected_path)
            .map(|(_, patch)| patch.as_str())
            .unwrap_or("");

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .h_flex()
            .child(
                div()
                    .id("code-review-files-col")
                    .w(px(260.))
                    .h_full()
                    .flex_shrink_0()
                    .border_r_1()
                    .border_color(colors.border_subtle)
                    .overflow_y_scroll()
                    .id("cr-diff-files-list")
                    .p_2()
                    .v_flex()
                    .gap_1()
                    .children(diff_files.iter().enumerate().map(|(idx, (path, _))| {
                        let rev_key =
                            github::viewed_pr_revision_key(host, ws_key, pr_num, rev_token, path);
                        let viewed = self.preferences.viewed_pr_files.contains(&rev_key);
                        let is_sel = path == selected_path;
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
                                this.gh.active_pr_diff_selected = Some(path_click.clone());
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
                                    .child(path.clone()),
                            )
                            .child(
                                Button::new(("cr-toggle-viewed", idx))
                                    .ghost()
                                    .xsmall()
                                    .selected(viewed)
                                    .child(if viewed { "✓" } else { "○" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_pr_file_viewed_action(rev_key.clone(), cx);
                                    })),
                            )
                    })),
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
                    .gap_0p5()
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(self.ui_px(11.5))
                    .children(active_patch.lines().take(600).map(|line| {
                        let (bg, fg) = if line.starts_with('+') && !line.starts_with("+++") {
                            (colors.success_surface, colors.success_text)
                        } else if line.starts_with('-') && !line.starts_with("---") {
                            (colors.danger_surface, colors.danger_text)
                        } else if line.starts_with("@@") {
                            (colors.panel_surface, colors.link)
                        } else {
                            (gpui::transparent_black(), colors.text)
                        };
                        div()
                            .w_full()
                            .px_2()
                            .py(px(1.))
                            .bg(bg)
                            .text_color(fg)
                            .child(line.to_string())
                    })),
            )
            .into_any_element()
    }
}
