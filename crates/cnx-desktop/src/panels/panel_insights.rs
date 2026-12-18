//! Deep Pure-Rust + GPUI Expansion for Right-Docked & Bottom Workbenches (Zero WebView):
//! - W6: Unified Summary Workbench — Context Budget Progress Bar & 1-Click Engineering Handoff Brief
//! - W7: Worktrees & Problems Workbenches — Worktree Completeness/Lineage Badges & Problems Hotspot Triage
//! - W8: Rich Files & Structured Data Workbench — Pure-Rust CSV/TSV/XLSX Column Profiler & Markdown Export
//! - W9: Pure-GPUI CDP Browser & Workspace Search — 1-Click CDP DOM/A11y/Perf Audit & Extension Facet Pills
//! - W10: Integrated PTY Terminal Workbench — Interactive Scrollback-Lock Pill & Recent Failure Extractor

use super::*;
use cnx_app::file_browser::TabularFilePreview;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ColumnStatSummary {
    pub header: String,
    pub non_empty: usize,
    pub distinct: usize,
    pub numeric_count: usize,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
}

/// Pure-Rust numeric & categorical column profiler across up to 1,000 visible rows of a CSV/TSV/XLSX grid.
pub(crate) fn profile_tabular_columns(
    headers: &[String],
    rows: &[Vec<String>],
    max_cols: usize,
) -> Vec<ColumnStatSummary> {
    let sample_rows = &rows[..rows.len().min(1000)];
    let mut out = Vec::new();
    for (c_idx, hdr) in headers.iter().take(max_cols).enumerate() {
        let mut non_empty = 0usize;
        let mut distinct_set: HashSet<&str> = HashSet::new();
        let mut num_cnt = 0usize;
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        let mut sum_v = 0.0f64;

        for row in sample_rows {
            let cell = row.get(c_idx).map(String::as_str).unwrap_or("").trim();
            if cell.is_empty() {
                continue;
            }
            non_empty += 1;
            if distinct_set.len() < 512 {
                distinct_set.insert(cell);
            }
            let cleaned = cell.trim_start_matches('$').replace(',', "");
            if let Ok(v) = cleaned.parse::<f64>() {
                if v.is_finite() {
                    num_cnt += 1;
                    min_v = min_v.min(v);
                    max_v = max_v.max(v);
                    sum_v += v;
                }
            }
        }
        let mean = if num_cnt > 0 {
            sum_v / (num_cnt as f64)
        } else {
            0.0
        };
        out.push(ColumnStatSummary {
            header: hdr.clone(),
            non_empty,
            distinct: distinct_set.len(),
            numeric_count: num_cnt,
            min: if num_cnt > 0 { min_v } else { 0.0 },
            max: if num_cnt > 0 { max_v } else { 0.0 },
            mean,
        });
    }
    out
}

/// Formats the header and first `max_rows` of a tabular preview into a GFM Markdown table.
pub(crate) fn tabular_to_markdown_table(
    headers: &[String],
    rows: &[Vec<String>],
    max_rows: usize,
) -> String {
    if headers.is_empty() {
        return String::new();
    }
    let esc = |s: &str| s.replace('|', "\\|").replace('\n', " ");
    let mut md = format!(
        "| {} |\n| {} |\n",
        headers
            .iter()
            .map(|h| esc(h))
            .collect::<Vec<_>>()
            .join(" | "),
        headers
            .iter()
            .map(|_| "---")
            .collect::<Vec<_>>()
            .join(" | ")
    );
    for r in rows.iter().take(max_rows) {
        let cells: Vec<String> = (0..headers.len())
            .map(|i| esc(r.get(i).map(String::as_str).unwrap_or("")))
            .collect();
        md.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    md
}

/// Extracts the most recent compiler/test/runtime failure block from PTY terminal lines.
pub(crate) fn extract_recent_pty_failure_block(lines: &[String]) -> Option<String> {
    let start_scan = lines.len().saturating_sub(120);
    let tail = &lines[start_scan..];
    let hit_pos = tail.iter().rposition(|ln| {
        let lc = ln.to_ascii_lowercase();
        ln.contains("error[E")
            || ln.starts_with("error:")
            || ln.contains("FAILED")
            || ln.contains("panicked at")
            || ln.contains("Traceback (most recent call last)")
            || lc.contains("npm err!")
            || lc.contains("syntaxerror:")
            || lc.contains("typeerror:")
    })?;
    let lo = hit_pos.saturating_sub(4);
    let hi = (hit_pos + 18).min(tail.len());
    Some(tail[lo..hi].join("\n"))
}

/// Computes top file extension facets `(ext_glob, hit_count)` across workspace search matches.
pub(crate) fn compute_search_extension_facets(paths: &[&str]) -> Vec<(String, usize)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for p in paths {
        if let Some(ext) = std::path::Path::new(p)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e.len() <= 10)
        {
            *counts.entry(format!("*.{ext}")).or_insert(0) += 1;
        }
    }
    let mut vec: Vec<(String, usize)> = counts.into_iter().collect();
    vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    vec.truncate(6);
    vec
}

impl PiDesktopApp {
    // ── W6: Unified Summary Budget Meter & 1-Click Engineering Handoff Brief ─

    pub(super) fn render_summary_handoff_and_budget_bar(
        &self,
        sources: &[String],
        artifacts: &[String],
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let model = self.effective_model_id();
        let usage = cnx_runtime::compact::estimate_context_usage(&self.session.messages, &model);
        let pct = usage.usage_pct.min(100);
        let tool_turns = self
            .session
            .messages
            .iter()
            .filter(|m| m.tool_calls.is_some())
            .count();
        let bar_fill = if pct >= 85 {
            colors.danger_text
        } else if pct >= 65 {
            colors.warning_text
        } else {
            colors.link
        };
        let branch = if self.review.active_branch.trim().is_empty() {
            self.session
                .git_branch
                .clone()
                .unwrap_or_else(|| "HEAD".into())
        } else {
            self.review.active_branch.clone()
        };
        let goal_txt = self
            .task_states
            .get(&self.session.id)
            .and_then(|t| t.goal.as_ref())
            .map(|g| g.objective.clone())
            .unwrap_or_else(|| "(none)".into());
        let draft_note = self
            .preferences
            .summary_comment_drafts
            .get(&self.session.id)
            .cloned()
            .unwrap_or_default();
        let src_clone = sources.to_vec();
        let art_clone = artifacts.to_vec();
        let title_clone = self.session.title.clone();

        div()
            .p_2p5()
            .rounded(px(8.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border_subtle)
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(self.ui_px(11.5))
                            .font_medium()
                            .text_color(colors.text)
                            .child(format!(
                                "{} {}% ({}k / {}k) · {} tools",
                                if is_zh { "上下文预算" } else { "Context" },
                                pct,
                                usage.estimated_tokens / 1000,
                                usage.context_window / 1000,
                                tool_turns
                            )),
                    )
                    .child(
                        Button::new("summary-copy-handoff-brief")
                            .secondary()
                            .xsmall()
                            .child(if is_zh {
                                "复制交接简报"
                            } else {
                                "Copy Handoff"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut brief = format!(
                                    "# Engineering Handoff: {title_clone}\n- **Branch**: `{branch}`\n- **Goal**: {goal_txt}\n"
                                );
                                if !art_clone.is_empty() {
                                    brief.push_str(&format!(
                                        "- **Modified Artifacts ({})**: {}\n",
                                        art_clone.len(),
                                        art_clone
                                            .iter()
                                            .take(12)
                                            .map(|a| format!("`{a}`"))
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    ));
                                }
                                if !src_clone.is_empty() {
                                    brief.push_str(&format!(
                                        "- **Key Sources ({})**: {}\n",
                                        src_clone.len(),
                                        src_clone
                                            .iter()
                                            .take(10)
                                            .map(|s| format!("`{s}`"))
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    ));
                                }
                                if !draft_note.trim().is_empty() {
                                    brief.push_str(&format!(
                                        "\n## Review / Follow-Up Notes\n{}\n",
                                        draft_note.trim()
                                    ));
                                }
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(brief));
                                this.status_message = this
                                    .tr(
                                        "已复制结构化工程交接简报到剪贴板",
                                        "Copied structured engineering handoff brief",
                                    )
                                    .into();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(5.))
                    .rounded(px(2.5))
                    .bg(colors.active_row)
                    .child(
                        div()
                            .w(gpui::relative((pct as f32 / 100.0).clamp(0.03, 1.0)))
                            .h_full()
                            .rounded(px(2.5))
                            .bg(bar_fill),
                    ),
            )
            .into_any_element()
    }

    // ── W7: Worktrees Completeness/Lineage & Problems Hotspot Triage ─────────

    pub(super) fn render_worktree_lineage_row(
        &self,
        entry: &cnx_runtime::worktree::WorktreeEntry,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let incomplete_warn = cnx_runtime::worktree::verify_worktree_checkout_complete(&entry.path);
        let bound_threads = self
            .session_summaries
            .values()
            .filter(|c| !c.archived && c.worktree_branch.as_deref() == Some(entry.branch.as_str()))
            .count();
        let wt_path_str = entry.path.to_string_lossy().into_owned();
        let wt_branch = entry.branch.clone();

        div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(4.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(5.))
                            .bg(if incomplete_warn.is_some() {
                                rgba(colors.destructive_surface)
                            } else {
                                rgba(colors.card_user_bg)
                            })
                            .text_size(px(10.))
                            .text_color(if incomplete_warn.is_some() {
                                rgb(colors.workflow_error)
                            } else {
                                rgb(colors.accent_green)
                            })
                            .child(if incomplete_warn.is_some() {
                                self.tr("⚠ 检出不完整", "⚠ Incomplete")
                            } else {
                                self.tr("✓ 完整检出", "✓ Complete")
                            }),
                    )
                    .when(bound_threads > 0, |r| {
                        r.child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(5.))
                                .bg(rgba(colors.card_user_bg))
                                .text_size(px(10.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(format!("{bound_threads} thread(s)")),
                        )
                    }),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "wt-new-thread-in-{}",
                    entry.branch
                )))
                .ghost()
                .xsmall()
                .child(self.tr("+ 新建绑定对话", "+ Thread Here"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.new_conversation(window, cx);
                    this.session.worktree_path = Some(wt_path_str.clone());
                    this.session.worktree_branch = Some(wt_branch.clone());
                    this.session.git_branch = Some(wt_branch.clone());
                    this.persist_active_session();
                    this.sidebar.selected_nav = "chat";
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    pub(super) fn render_problems_hotspot_triage_bar(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.ws_ops.problems_diagnostics.is_empty() {
            return None;
        }
        let mut by_file: HashMap<String, (usize, usize)> = HashMap::new();
        let mut err_lines: Vec<String> = Vec::new();
        for d in &self.ws_ops.problems_diagnostics {
            let entry = by_file
                .entry(d.file.clone())
                .or_insert((0usize, (d.line as usize).max(1)));
            entry.0 += 1;
            if d.severity.eq_ignore_ascii_case("error") && err_lines.len() < 12 {
                err_lines.push(format!("- `{}`:L{}: {}", d.file, d.line, d.message));
            }
        }
        let mut top_files: Vec<(String, usize, usize)> = by_file
            .into_iter()
            .map(|(f, (cnt, ln))| (f, cnt, ln))
            .collect();
        top_files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top_files.truncate(4);
        let err_cnt = self
            .ws_ops
            .problems_diagnostics
            .iter()
            .filter(|d| d.severity.eq_ignore_ascii_case("error"))
            .count();

        Some(
            div()
                .p_2()
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(colors.card_border))
                .bg(rgba(colors.card_user_bg))
                .v_flex()
                .gap(px(5.))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_semibold()
                                .text_color(rgb(colors.text_primary))
                                .child(self.tr("热点文件定位:", "Top Files:")),
                        )
                        .when(!err_lines.is_empty(), |row| {
                            row.child(
                                Button::new("problems-batch-fix-all-errors")
                                    .primary()
                                    .xsmall()
                                    .disabled(self.is_executing)
                                    .child(if self.language == Language::Chinese {
                                        format!("AI 批量修复报错 ({err_cnt})")
                                    } else {
                                        format!("Fix Errors with AI ({err_cnt})")
                                    })
                                    .on_click(cx.listener({
                                        let chip_title = self
                                            .tr("编译/LSP 诊断", "Compiler/LSP diagnostics")
                                            .to_string();
                                        move |this, _, window, cx| {
                                            let context = format!(
                                                "Resolve the following compiler/LSP errors in the workspace:\n{}",
                                                err_lines.join("\n")
                                            );
                                            this.append_context_chip(
                                                chip_title.clone(),
                                                context,
                                                window,
                                                cx,
                                            );
                                        }
                                    })),
                            )
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(top_files.into_iter().enumerate().map(|(idx, (f, cnt, ln))| {
                            let short = std::path::Path::new(&f)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(f.as_str())
                                .to_string();
                            Button::new(("prob-top-file", idx))
                                .ghost()
                                .xsmall()
                                .tooltip(f.clone())
                                .child(format!("{short} ({cnt})"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_file_preview_at_line(f.clone(), ln, cx);
                                }))
                        })),
                )
                .into_any_element(),
        )
    }

    // ── W8: Rich Files Tabular Column Profiler & Markdown Table Export ──────

    pub(super) fn render_tabular_column_stats_strip(
        &self,
        tab: &TabularFilePreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let stats = profile_tabular_columns(&tab.headers, &tab.rows, 6);
        let md_copy = tabular_to_markdown_table(&tab.headers, &tab.rows, 40);

        div()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(colors.border_subtle)
            .bg(colors.panel_surface)
            .h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .children(stats.into_iter().map(|st| {
                        let summary = if st.numeric_count > 0
                            && st.numeric_count * 2 >= st.non_empty.max(1)
                        {
                            format!(
                                "{}: μ={:.2} [{:.2}..{:.2}]",
                                st.header, st.mean, st.min, st.max
                            )
                        } else {
                            format!("{}: {} distinct", st.header, st.distinct)
                        };
                        div()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .text_size(self.ui_px(10.5))
                            .text_color(colors.text_muted)
                            .child(summary)
                    })),
            )
            .child(
                Button::new("tabular-copy-md-btn")
                    .ghost()
                    .xsmall()
                    .child(if is_zh { "复制 MD 表" } else { "Copy MD" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(md_copy.clone()));
                        this.status_message = this
                            .tr(
                                "已复制 Markdown 表格（前 40 行）",
                                "Copied Markdown table (top 40 rows)",
                            )
                            .into();
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    // ── W9: Search Extension Facets & Pure-CDP DOM/A11y/Perf Audit ──────────

    pub(super) fn render_search_extension_facets(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.ws_ops.ws_search_results.is_empty() && self.ws_ops.ws_hybrid_results.is_empty() {
            return None;
        }
        let paths: Vec<&str> = if !self.ws_ops.ws_search_results.is_empty() {
            self.ws_ops
                .ws_search_results
                .iter()
                .map(|m| m.rel_path.as_str())
                .collect()
        } else {
            self.ws_ops
                .ws_hybrid_results
                .iter()
                .map(|h| h.rel_path.as_str())
                .collect()
        };
        let facets = compute_search_extension_facets(&paths);
        if facets.is_empty() {
            return None;
        }
        Some(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.tr("类型筛选:", "Types:")),
                )
                .children(facets.into_iter().enumerate().map(|(idx, (glob, cnt))| {
                    let glob_apply = glob.clone();
                    Button::new(("ws-ext-facet", idx))
                        .ghost()
                        .xsmall()
                        .child(format!("{glob} ({cnt})"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let g = glob_apply.clone();
                            this.ws_ops
                                .ws_search_path_input
                                .update(cx, |inp, cx| inp.set_value(g, window, cx));
                            this.run_workspace_search(cx);
                        }))
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_browser_dom_audit_strip(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let audit_opt = self.aux_ui.browser_dom_audit_summary.clone();
        div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Button::new("ds-cdp-dom-audit-btn")
                            .ghost()
                            .xsmall()
                            .child(self.tr("CDP 页面无障碍/性能审计", "CDP DOM & A11y Audit"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let worker = this.runtime.spawn(async move {
                                    cnx_runtime::audit_live_cdp_dom_health().await
                                });
                                cx.spawn(async move |this, cx| {
                                    let res = worker.await;
                                    let _ = this.update(cx, |this, cx| {
                                        match res {
                                            Ok(Ok(summary)) => {
                                                this.aux_ui.browser_dom_audit_summary =
                                                    Some(summary);
                                            }
                                            Ok(Err(err)) => {
                                                this.aux_ui.browser_dom_audit_summary =
                                                    Some(format!("Audit: {err}"));
                                            }
                                            Err(err) => {
                                                this.aux_ui.browser_dom_audit_summary =
                                                    Some(format!("Audit error: {err}"));
                                            }
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                    )
                    .child(
                        Button::new("ds-cdp-net-perf-audit-btn")
                            .ghost()
                            .xsmall()
                            .child(self.tr("CDP 网络/性能诊断", "CDP Network & Perf"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let worker = this.runtime.spawn(async move {
                                    cnx_runtime::audit_live_cdp_network_and_perf().await
                                });
                                cx.spawn(async move |this, cx| {
                                    let res = worker.await;
                                    let _ = this.update(cx, |this, cx| {
                                        match res {
                                            Ok(Ok(summary)) => {
                                                this.aux_ui.browser_dom_audit_summary =
                                                    Some(summary);
                                            }
                                            Ok(Err(err)) => {
                                                this.aux_ui.browser_dom_audit_summary =
                                                    Some(format!("Net/Perf: {err}"));
                                            }
                                            Err(err) => {
                                                this.aux_ui.browser_dom_audit_summary =
                                                    Some(format!("Net/Perf error: {err}"));
                                            }
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                    )
                    .when_some(audit_opt.clone(), |row, summary| {
                        row.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(summary),
                        )
                    }),
            )
            .when_some(audit_opt, |row, summary_for_ai| {
                row.child(
                    Button::new("ds-cdp-dom-audit-send-ai")
                        .secondary()
                        .xsmall()
                        .child(self.tr("发给 AI 优化", "Optimize w/ AI"))
                        .on_click(cx.listener({
                            let chip_title = self
                                .tr("浏览器 DOM / 性能审计", "Browser DOM / performance audit")
                                .to_string();
                            move |this, _, window, cx| {
                                let url = this.current_preview_target_url(cx);
                                let context = format!(
                                    "Optimize DOM structure, accessibility labels, and load performance for `{url}` based on this live CDP audit:\n- {summary_for_ai}"
                                );
                                this.append_context_chip(
                                    chip_title.clone(),
                                    context,
                                    window,
                                    cx,
                                );
                            }
                        })),
                )
            })
            .into_any_element()
    }

    // ── W10: Integrated PTY Terminal Scrollback Lock & Failure Extractor ────

    pub(super) fn render_pty_smart_triage_bar(
        &self,
        lines: &[crate::pty_terminal::CachedPtyLine],
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scrolled_up = {
            let st = self.terminal_ui.terminal_pty_scroll.0.borrow();
            let off_y = f32::from(st.base_handle.offset().y);
            let max_y = f32::from(st.base_handle.max_offset().y);
            max_y > 24.0 && (off_y + max_y) > 28.0
        };
        let raw_tail: Vec<String> = lines
            .iter()
            .rev()
            .take(120)
            .map(|l| l.text.to_string())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let failure_opt = extract_recent_pty_failure_block(&raw_tail);
        if !scrolled_up && failure_opt.is_none() {
            return None;
        }
        let snap_copy = raw_tail.join("\n");

        Some(
            div()
                .px_2()
                .py(px(3.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgba(colors.card_border))
                .bg(rgba(colors.card_user_bg))
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .when(scrolled_up, |row| {
                            row.child(
                                Button::new("pty-scroll-lock-jump-bottom")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr(
                                        "🔒 已锁定历史回滚 · 跳至最新输出",
                                        "🔒 Scrollback Locked · Jump to Latest",
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.terminal_ui.terminal_pty_scroll.scroll_to_bottom();
                                        this.notify_terminal(cx);
                                    })),
                            )
                        })
                        .when(failure_opt.is_some(), |row| {
                            row.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(colors.workflow_error))
                                    .child(self.tr(
                                        "检测到终端报错片段",
                                        "Terminal error detected",
                                    )),
                            )
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .when_some(failure_opt, |row, fail_block| {
                            row.child(
                                Button::new("pty-send-last-error-ai")
                                    .primary()
                                    .xsmall()
                                    .child(self.tr("提取报错发给 AI", "Send Error to AI"))
                                    .on_click(cx.listener({
                                        let chip_title = self
                                            .tr("终端报错片段", "Terminal error")
                                            .to_string();
                                        move |this, _, window, cx| {
                                            let context = format!(
                                                "Diagnose and fix this terminal error:\n```text\n{fail_block}\n```"
                                            );
                                            this.append_context_chip(
                                                chip_title.clone(),
                                                context,
                                                window,
                                                cx,
                                            );
                                        }
                                    })),
                            )
                        })
                        .child(
                            Button::new("pty-copy-tail-btn")
                                .ghost()
                                .xsmall()
                                .child(self.tr("复制末尾日志", "Copy Tail"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        snap_copy.clone(),
                                    ));
                                    this.status_message = this
                                        .tr("已复制终端最近 120 行日志", "Copied last 120 terminal lines")
                                        .into();
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compute_search_extension_facets, extract_recent_pty_failure_block, profile_tabular_columns,
        tabular_to_markdown_table,
    };

    #[core::prelude::v1::test]
    fn tabular_profiler_and_markdown_export_compute_numeric_and_distinct_metrics() {
        let headers = vec!["symbol".into(), "price".into()];
        let rows = vec![
            vec!["AAPL".into(), "190.5".into()],
            vec!["MSFT".into(), "410.5".into()],
            vec!["AAPL".into(), "200.0".into()],
        ];
        let stats = profile_tabular_columns(&headers, &rows, 4);
        assert_eq!(stats[0].distinct, 2);
        assert_eq!(stats[1].numeric_count, 3);
        assert!((stats[1].min - 190.5).abs() < 1e-6);
        assert!((stats[1].max - 410.5).abs() < 1e-6);

        let md = tabular_to_markdown_table(&headers, &rows, 10);
        assert!(md.contains("| symbol | price |"));
        assert!(md.contains("| AAPL | 190.5 |"));
    }

    #[core::prelude::v1::test]
    fn pty_failure_extractor_and_search_facets_extract_accurately() {
        let log = vec![
            "Compiling foo v0.1.0".to_string(),
            "error[E0308]: mismatched types".to_string(),
            "  --> src/main.rs:12:5".to_string(),
        ];
        let extracted = extract_recent_pty_failure_block(&log).expect("extracts rustc error");
        assert!(extracted.contains("error[E0308]"));

        let facets = compute_search_extension_facets(&["a.rs", "b.rs", "c.ts"]);
        assert_eq!(facets[0], ("*.rs".to_string(), 2));
        assert_eq!(facets[1], ("*.ts".to_string(), 1));
    }
}
