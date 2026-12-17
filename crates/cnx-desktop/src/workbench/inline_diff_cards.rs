//! ZCode-inspired Inline Syntax-Highlighted Diff Preview (`EditInlineDiffContent.tsx` parity),
//! Collapsed Tool Summary `+N / -M` Counters, and Turn-End Deliverable Preview Cards
//! (`AssistantPreviewCards.tsx` parity) — rendered 100% natively in Pure-GPUI.

use super::*;
use crate::brand_icons::{classify_file_icon, file_display_inline, file_type_icon, FileIconKind};
use crate::theme::{tabular_nums, ThemeColors};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineDiffLineKind {
    HunkMeta,
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineDiffLine {
    pub kind: InlineDiffLineKind,
    pub line_no: Option<usize>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineEditDiffPreview {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub lines: Vec<InlineDiffLine>,
    pub omitted_lines: usize,
}

const MAX_INLINE_DIFF_LINES: usize = 56;

fn str_arg<'a>(args: Option<&'a serde_json::Value>, keys: &[&str]) -> Option<&'a str> {
    let obj = args?;
    for key in keys {
        if let Some(s) = obj.get(*key).and_then(|v| v.as_str()) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

/// Computes compact `(additions, deletions)` for `edit_file`, `write_file`, and `apply_patch`
/// so collapsed `ToolSummaryRow`s display `+N -M` counts without opening the body.
pub(crate) fn extract_tool_edit_diff_stats(
    tool_name: &str,
    arguments: Option<&serde_json::Value>,
    output: Option<&str>,
) -> Option<(usize, usize)> {
    let preview = extract_inline_edit_diff_preview(tool_name, arguments, output)?;
    if preview.additions == 0 && preview.deletions == 0 {
        None
    } else {
        Some((preview.additions, preview.deletions))
    }
}

pub(crate) fn extract_inline_edit_diff_preview(
    tool_name: &str,
    arguments: Option<&serde_json::Value>,
    output: Option<&str>,
) -> Option<InlineEditDiffPreview> {
    let lower = tool_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "edit" | "edit_file" => {
            let path = str_arg(arguments, &["path", "file_path", "file"])
                .unwrap_or("edited_file")
                .trim()
                .to_string();
            let old_s = str_arg(arguments, &["old_string", "old_text", "oldText", "search"]);
            let new_s = str_arg(arguments, &["new_string", "new_text", "newText", "replace"]);
            if let (Some(old_text), Some(new_text)) = (old_s, new_s) {
                return Some(build_old_new_diff_preview(path, old_text, new_text));
            }
            output.and_then(|out| parse_patch_text_preview(Some(&path), out))
        }
        "apply_patch" => {
            let patch = str_arg(arguments, &["patch", "input", "command"]).or(output)?;
            parse_patch_text_preview(None, patch)
        }
        "write" | "write_file" => {
            let path = str_arg(arguments, &["path", "file_path", "file"])?
                .trim()
                .to_string();
            let content = str_arg(arguments, &["content", "text"])?;
            let all_lines: Vec<&str> = content.lines().collect();
            let additions = all_lines.len();
            if additions == 0 {
                return None;
            }
            let shown = all_lines.len().min(36);
            let mut lines = Vec::with_capacity(shown);
            for (i, raw) in all_lines.iter().take(shown).enumerate() {
                lines.push(InlineDiffLine {
                    kind: InlineDiffLineKind::Added,
                    line_no: Some(i + 1),
                    text: (*raw).to_string(),
                });
            }
            Some(InlineEditDiffPreview {
                path,
                additions,
                deletions: 0,
                lines,
                omitted_lines: additions.saturating_sub(shown),
            })
        }
        _ => None,
    }
}

fn build_old_new_diff_preview(
    path: String,
    old_text: &str,
    new_text: &str,
) -> InlineEditDiffPreview {
    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_text.lines().collect();

    // Trim shared prefix and suffix keeping up to 2 context lines around the changed core.
    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut old_end = old_lines.len();
    let mut new_end = new_lines.len();
    while old_end > prefix && new_end > prefix && old_lines[old_end - 1] == new_lines[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }

    let deletions = old_end.saturating_sub(prefix);
    let additions = new_end.saturating_sub(prefix);
    let ctx_before_start = prefix.saturating_sub(2);
    let ctx_after_end = (new_end + 2).min(new_lines.len());

    let mut all = Vec::new();
    for (idx, &l) in new_lines[ctx_before_start..prefix].iter().enumerate() {
        all.push(InlineDiffLine {
            kind: InlineDiffLineKind::Context,
            line_no: Some(ctx_before_start + idx + 1),
            text: l.to_string(),
        });
    }
    for (idx, &l) in old_lines[prefix..old_end].iter().enumerate() {
        all.push(InlineDiffLine {
            kind: InlineDiffLineKind::Removed,
            line_no: Some(prefix + idx + 1),
            text: l.to_string(),
        });
    }
    for (idx, &l) in new_lines[prefix..new_end].iter().enumerate() {
        all.push(InlineDiffLine {
            kind: InlineDiffLineKind::Added,
            line_no: Some(prefix + idx + 1),
            text: l.to_string(),
        });
    }
    for (idx, &l) in new_lines[new_end..ctx_after_end].iter().enumerate() {
        all.push(InlineDiffLine {
            kind: InlineDiffLineKind::Context,
            line_no: Some(new_end + idx + 1),
            text: l.to_string(),
        });
    }

    let total = all.len();
    let omitted = total.saturating_sub(MAX_INLINE_DIFF_LINES);
    all.truncate(MAX_INLINE_DIFF_LINES);

    InlineEditDiffPreview {
        path,
        additions,
        deletions,
        lines: all,
        omitted_lines: omitted,
    }
}

fn parse_patch_text_preview(
    fallback_path: Option<&str>,
    patch: &str,
) -> Option<InlineEditDiffPreview> {
    let mut path = fallback_path.unwrap_or("").to_string();
    let mut additions = 0usize;
    let mut deletions = 0usize;
    let mut all = Vec::new();
    let mut cur_line_no: usize = 1;

    for raw in patch.lines() {
        if let Some(p) = raw
            .strip_prefix("*** Update File: ")
            .or_else(|| raw.strip_prefix("*** Add File: "))
            .or_else(|| raw.strip_prefix("+++ b/"))
        {
            let clean = p.trim();
            if !clean.is_empty() && clean != "/dev/null" {
                if path.is_empty() {
                    path = clean.to_string();
                } else if clean != path {
                    all.push(InlineDiffLine {
                        kind: InlineDiffLineKind::HunkMeta,
                        line_no: None,
                        text: format!("── {clean} ──"),
                    });
                }
                cur_line_no = 1;
            }
            continue;
        }
        if raw.starts_with("*** Begin Patch")
            || raw.starts_with("*** End Patch")
            || raw.starts_with("*** Delete File:")
            || raw.starts_with("--- ")
            || raw.starts_with("diff --git ")
            || raw.starts_with("index ")
        {
            continue;
        }
        if raw.starts_with("@@") {
            if let Some(plus_pos) = raw.find('+') {
                let after = &raw[plus_pos + 1..];
                let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(n) = digits.parse::<usize>() {
                    cur_line_no = n.max(1);
                }
            }
            all.push(InlineDiffLine {
                kind: InlineDiffLineKind::HunkMeta,
                line_no: None,
                text: raw.trim().to_string(),
            });
            continue;
        }
        if let Some(added) = raw.strip_prefix('+') {
            additions += 1;
            all.push(InlineDiffLine {
                kind: InlineDiffLineKind::Added,
                line_no: Some(cur_line_no),
                text: added.to_string(),
            });
            cur_line_no += 1;
        } else if let Some(removed) = raw.strip_prefix('-') {
            deletions += 1;
            all.push(InlineDiffLine {
                kind: InlineDiffLineKind::Removed,
                line_no: None,
                text: removed.to_string(),
            });
        } else if let Some(ctx) = raw.strip_prefix(' ') {
            all.push(InlineDiffLine {
                kind: InlineDiffLineKind::Context,
                line_no: Some(cur_line_no),
                text: ctx.to_string(),
            });
            cur_line_no += 1;
        }
    }

    if additions == 0 && deletions == 0 {
        return None;
    }
    if path.is_empty() {
        path = "patch".to_string();
    }
    let omitted = all.len().saturating_sub(MAX_INLINE_DIFF_LINES);
    all.truncate(MAX_INLINE_DIFF_LINES);
    Some(InlineEditDiffPreview {
        path,
        additions,
        deletions,
        lines: all,
        omitted_lines: omitted,
    })
}

pub(crate) fn is_rich_deliverable_path(path: &str) -> bool {
    matches!(
        classify_file_icon(path),
        FileIconKind::Markdown | FileIconKind::Web | FileIconKind::Document | FileIconKind::Image
    )
}

impl PiDesktopApp {
    /// Renders ZCode-style inline syntax-highlighted lightweight diff preview card inside expanded
    /// `edit_file` / `apply_patch` / `write_file` tool call rows (`EditInlineDiffContent.tsx` parity).
    pub(super) fn render_inline_edit_diff_card(
        &self,
        tool_id: &str,
        preview: &InlineEditDiffPreview,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_dark = Theme::global(cx).is_dark();
        let mono_font = cx.theme().mono_font_family.clone();
        let scroll_id = format!("inline-diff-scroll-{tool_id}");
        let scroll = self
            .scroll_ui
            .tool_output_scroll
            .borrow_mut()
            .entry(scroll_id.clone())
            .or_default()
            .clone();
        let wheel_scroll = scroll.clone();
        let target_path = preview.path.clone();
        let code_font_size = self.ui_text(12.);

        let add_bg = if is_dark { 0x46bf721c } else { 0x1e8a3e14 };
        let del_bg = if is_dark { 0xff5c5c1f } else { 0xe0313112 };

        let diff_rows = preview.lines.iter().enumerate().map(|(idx, line)| {
            if line.kind == InlineDiffLineKind::HunkMeta {
                return div()
                    .w_full()
                    .px(px(12.))
                    .py(px(3.))
                    .bg(rgba(c.card_user_bg))
                    .font_family(mono_font.clone())
                    .text_size(px(11.))
                    .text_color(rgba(c.foreground_subtlest))
                    .child(line.text.clone())
                    .into_any_element();
            }

            let (row_bg, marker, marker_col) = match line.kind {
                InlineDiffLineKind::Added => (Some(add_bg), "+", rgb(c.accent_green)),
                InlineDiffLineKind::Removed => (Some(del_bg), "-", rgb(c.workflow_error)),
                _ => (None, " ", rgba(c.foreground_subtlest)),
            };
            let line_num_str = line
                .line_no
                .map(|n| format!("{n:>3}"))
                .unwrap_or_else(|| "   ".to_string());

            let ranges =
                crate::syntax::highlight_code_line_ranges(&preview.path, &line.text, is_dark);
            let highlights = ranges.into_iter().map(|(range, hex)| {
                (
                    range,
                    gpui::HighlightStyle {
                        color: Some(rgb(hex).into()),
                        ..gpui::HighlightStyle::default()
                    },
                )
            });
            let styled = gpui::StyledText::new(SharedString::from(line.text.clone()))
                .with_highlights(highlights);

            div()
                .id(ElementId::Name(
                    format!("inline-diff-line-{tool_id}-{idx}").into(),
                ))
                .w_full()
                .min_w_0()
                .px(px(10.))
                .py(px(1.5))
                .when_some(row_bg, |r, bg_hex| r.bg(rgba(bg_hex)))
                .h_flex()
                .items_start()
                .gap(px(8.))
                .font_family(mono_font.clone())
                .text_size(code_font_size)
                .line_height(px(19.))
                .child(
                    div()
                        .w(px(28.))
                        .flex_shrink_0()
                        .text_align(gpui::TextAlign::Right)
                        .font_features(tabular_nums())
                        .text_color(rgba(c.foreground_subtlest))
                        .child(line_num_str),
                )
                .child(
                    div()
                        .w(px(10.))
                        .flex_shrink_0()
                        .font_semibold()
                        .text_color(marker_col)
                        .child(marker),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(rgb(c.text_primary))
                        .child(styled),
                )
                .into_any_element()
        });

        let more_notice = (preview.omitted_lines > 0).then(|| {
            let msg = if self.language == Language::Chinese {
                format!(
                    "… 其余 {} 行变更已折叠，点击右上角查看完整 Diff",
                    preview.omitted_lines
                )
            } else {
                format!(
                    "… {} more lines omitted — open full Diff above",
                    preview.omitted_lines
                )
            };
            div()
                .w_full()
                .px(px(12.))
                .py(px(6.))
                .border_t_1()
                .border_color(rgba(c.settings_border))
                .bg(rgba(c.card_user_bg))
                .text_size(px(11.))
                .text_color(rgba(c.foreground_subtle))
                .child(msg)
        });

        div()
            .mt(px(8.))
            .mb(px(4.))
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.card_bg))
            .overflow_hidden()
            .v_flex()
            .child(
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(7.))
                    .border_b_1()
                    .border_color(rgba(c.settings_border))
                    .bg(rgba(c.card_user_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(file_display_inline(
                        &preview.path,
                        self.ui_text(12.5),
                        true,
                        is_dark,
                        c,
                    )))
                    .child(
                        div()
                            .flex_shrink_0()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .font_features(tabular_nums())
                                    .when(preview.additions > 0, |r| {
                                        r.child(
                                            div()
                                                .text_color(rgb(c.accent_green))
                                                .child(format!("+{}", preview.additions)),
                                        )
                                    })
                                    .when(preview.deletions > 0, |r| {
                                        r.child(
                                            div()
                                                .text_color(rgb(c.workflow_error))
                                                .child(format!("-{}", preview.deletions)),
                                        )
                                    }),
                            )
                            .child(
                                Button::new(format!("inline-diff-open-pane-{tool_id}"))
                                    .ghost()
                                    .xsmall()
                                    .h(px(22.))
                                    .px(px(7.))
                                    .rounded(px(6.))
                                    .child(self.tr("完整 Diff ↗", "Full Diff ↗"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_review_file(target_path.clone(), window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id(scroll_id)
                    .w_full()
                    .max_h(px(236.))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                        let delta_y = event.delta.pixel_delta(window.line_height()).y / px(1.);
                        let offset = -wheel_scroll.offset().y / px(1.);
                        let maximum = wheel_scroll.max_offset().y / px(1.);
                        if crate::transcript_scroll::nested_wheel_captures(delta_y, offset, maximum)
                        {
                            cx.stop_propagation();
                        }
                    })
                    .py(px(4.))
                    .v_flex()
                    .children(diff_rows),
            )
            .when_some(more_notice, |card, footer| card.child(footer))
            .into_any_element()
    }

    /// Renders ZCode `AssistantPreviewCards`-style deliverable cards for Markdown reports,
    /// HTML pages, documents, and images created or updated during a turn.
    pub(crate) fn render_turn_deliverable_cards(
        &self,
        turn_id: &str,
        changes: &crate::task_state::TurnFileChanges,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let deliverables: Vec<_> = changes
            .items
            .iter()
            .filter(|item| is_rich_deliverable_path(&item.path))
            .take(4)
            .cloned()
            .collect();
        if deliverables.is_empty() {
            return None;
        }
        let is_dark = Theme::global(cx).is_dark();
        let is_zh = self.language == Language::Chinese;

        let cards = deliverables.into_iter().enumerate().map(|(idx, item)| {
            let kind = classify_file_icon(&item.path);
            let (accent_rgb, _) = kind.palette_and_tag(is_dark);
            let kind_label = kind.human_kind_label(is_zh);
            let (leaf, parent) = crate::brand_icons::split_display_path(&item.path);
            let subtitle = match parent {
                Some(dir) => format!("{kind_label} · {dir}"),
                None => kind_label.to_string(),
            };
            let preview_path = item.path.clone();
            let external_path = item.path.clone();

            div()
                .id(ElementId::Name(
                    format!("deliverable-card-{turn_id}-{idx}").into(),
                ))
                .flex_1()
                .min_w(px(240.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(12.))
                .border_1()
                .border_color(rgba(c.settings_border))
                .bg(rgb(c.card_bg))
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .w(px(32.))
                                .h(px(32.))
                                .rounded(px(8.))
                                .bg(rgba((accent_rgb << 8) | if is_dark { 0x22 } else { 0x16 }))
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .justify_center()
                                .child(file_type_icon(&item.path, 18., is_dark)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(self.ui_text(13.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .truncate()
                                        .child(leaf.to_string()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .truncate()
                                        .child(subtitle),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgb(c.dock_bg))
                        .child(
                            Button::new(format!("deliv-preview-{turn_id}-{idx}"))
                                .ghost()
                                .xsmall()
                                .h(px(26.))
                                .px(px(9.))
                                .rounded_l(px(7.))
                                .rounded_r(px(0.))
                                .child(self.tr("侧栏预览", "Preview"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_file_preview(preview_path.clone(), cx);
                                })),
                        )
                        .child(div().w(px(1.)).h(px(15.)).bg(rgba(c.settings_border)))
                        .child(
                            Button::new(format!("deliv-ext-{turn_id}-{idx}"))
                                .ghost()
                                .xsmall()
                                .h(px(26.))
                                .w(px(26.))
                                .p_0()
                                .rounded_l(px(0.))
                                .rounded_r(px(7.))
                                .tooltip(self.tr("在外部应用中打开", "Open externally"))
                                .icon(Glyph::ExternalLink)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_code_block_file(external_path.clone(), cx);
                                })),
                        ),
                )
        });

        Some(
            div()
                .w_full()
                .min_w_0()
                .h_flex()
                .flex_wrap()
                .gap(px(8.))
                .children(cards)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        extract_inline_edit_diff_preview, extract_tool_edit_diff_stats, is_rich_deliverable_path,
        InlineDiffLineKind,
    };

    #[test]
    fn builds_old_new_edit_diff_with_context_and_counts() {
        let args = serde_json::json!({
            "path": "src/lib.rs",
            "old_string": "fn a() {\n    let x = 1;\n    println!(\"{x}\");\n}",
            "new_string": "fn a() {\n    let x = 2;\n    let y = 3;\n    println!(\"{x}\");\n}"
        });
        let preview =
            extract_inline_edit_diff_preview("edit_file", Some(&args), None).expect("preview");
        assert_eq!(preview.path, "src/lib.rs");
        assert_eq!(preview.additions, 2);
        assert_eq!(preview.deletions, 1);
        assert_eq!(
            extract_tool_edit_diff_stats("edit_file", Some(&args), None),
            Some((2, 1))
        );
        assert!(preview
            .lines
            .iter()
            .any(|l| l.kind == InlineDiffLineKind::Removed && l.text.contains("let x = 1;")));
        assert!(preview
            .lines
            .iter()
            .any(|l| l.kind == InlineDiffLineKind::Added && l.text.contains("let y = 3;")));
    }

    #[test]
    fn parses_v4a_apply_patch_stats_and_deliverable_detection() {
        let patch = "*** Begin Patch\n*** Update File: docs/report.md\n@@ -1,2 +1,3 @@\n # Title\n-Old summary\n+New summary\n+Extra bullet\n*** End Patch";
        let args = serde_json::json!({ "patch": patch });
        let preview =
            extract_inline_edit_diff_preview("apply_patch", Some(&args), None).expect("patch");
        assert_eq!(preview.path, "docs/report.md");
        assert_eq!((preview.additions, preview.deletions), (2, 1));
        assert!(is_rich_deliverable_path("docs/report.md"));
        assert!(is_rich_deliverable_path("dist/index.html"));
        assert!(!is_rich_deliverable_path("src/main.rs"));
    }
}
