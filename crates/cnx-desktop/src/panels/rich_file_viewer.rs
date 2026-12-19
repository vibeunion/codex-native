//! Pure-GPUI Rich File & Artifact Viewer (`Work with Files`, Zero WebView).
//!
//! Renders PDF (non-WebKit raster pages + zoom + search + visual pins), PPTX slide decks,
//! DOCX structured blocks, multi-sheet XLSX & sortable fixed-column CSV/TSV/JSONL grids,
//! in-place ZIP/TAR/TAR.GZ archives, live LaTeX `.tex` PDF split view, and pure-Rust
//! semantic HTML/SVG previews — 100% native GPUI elements without embedded WebViews.

use super::*;
use cnx_app::file_browser::{
    compute_tabular_column_widths_px, search_pdf_pages, sort_and_filter_tabular_rows,
    ArchiveMemberPreview, DocxPreviewBlock, HtmlPreviewNode, HtmlSvgPreview, TabularFilePreview,
};

impl PiDesktopApp {
    pub(crate) fn render_rich_file_viewer_if_applicable(
        &self,
        rel_path: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if file_browser::is_pdf_path(rel_path)
            && (self.dev_tools.pdf_raster_page.is_some() || self.ws_ops.file_preview_pdf.is_some())
        {
            return Some(self.render_pure_gpui_pdf_viewer(rel_path, cx));
        }
        if file_browser::is_pptx_path(rel_path) {
            if let Some(ref deck) = self.dev_tools.file_preview_pptx {
                return Some(self.render_pure_gpui_pptx_viewer(rel_path, deck, cx));
            }
        }
        if file_browser::is_docx_path(rel_path) {
            if let Some(ref blocks) = self.dev_tools.file_preview_docx_blocks {
                return Some(self.render_pure_gpui_docx_viewer(blocks, cx));
            }
        }
        if file_browser::is_archive_path(rel_path) {
            if let Some(ref entries) = self.dev_tools.archive_entries {
                return Some(self.render_pure_gpui_archive_viewer(rel_path, entries, cx));
            }
        }
        if file_browser::is_latex_path(rel_path) {
            if let Some(ref tex) = self.dev_tools.latex_compile_preview {
                return Some(self.render_pure_gpui_latex_viewer(rel_path, tex, cx));
            }
        }
        if file_browser::is_html_or_svg_path(rel_path) && !self.dev_tools.html_svg_raw_mode {
            if let Some(ref sem) = self.dev_tools.html_svg_preview {
                return Some(self.render_pure_gpui_html_svg_viewer(sem, cx));
            }
        }
        if let Some(ref tab) = self.dev_tools.file_preview_tabular {
            if !self.dev_tools.file_tabular_raw_mode {
                return Some(self.render_sortable_fixed_tabular_viewer(rel_path, tab, cx));
            }
        }
        None
    }

    fn render_pure_gpui_pdf_viewer(&self, rel_path: &str, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let cur_page = self.dev_tools.pdf_page_idx.max(1);
        let total_pages = self
            .dev_tools
            .pdf_raster_page
            .as_ref()
            .map(|p| p.total_pages)
            .or_else(|| {
                self.ws_ops
                    .file_preview_pdf
                    .as_ref()
                    .and_then(|p| p.page_count)
            })
            .unwrap_or(1)
            .max(1);
        let zoom = self.dev_tools.pdf_zoom_pct.clamp(75, 150);
        let query = self.dev_tools.pdf_search_input.read(cx).value().to_string();
        let hits = self
            .dev_tools
            .pdf_raster_page
            .as_ref()
            .map(|p| search_pdf_pages(&p.pages_text, &query))
            .unwrap_or_default();

        let rel_prev = rel_path.to_string();
        let rel_next = rel_path.to_string();
        let rel_pin = rel_path.to_string();

        div()
            .id("pure-gpui-pdf-viewer")
            .size_full()
            .v_flex()
            .child(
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
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("pdf-prev-page")
                                    .ghost()
                                    .xsmall()
                                    .disabled(cur_page <= 1)
                                    .child("◀")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate_pdf_page_action(
                                            &rel_prev,
                                            cur_page.saturating_sub(1).max(1),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .text_size(self.ui_px(11.5))
                                    .font_medium()
                                    .text_color(colors.text)
                                    .child(format!("{cur_page} / {total_pages}")),
                            )
                            .child(
                                Button::new("pdf-next-page")
                                    .ghost()
                                    .xsmall()
                                    .disabled(cur_page >= total_pages)
                                    .child("▶")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate_pdf_page_action(
                                            &rel_next,
                                            (cur_page + 1).min(total_pages),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .children([75u16, 100, 125, 150].into_iter().map(|pct| {
                                Button::new(("pdf-zoom", pct as usize))
                                    .ghost()
                                    .xsmall()
                                    .selected(zoom == pct)
                                    .child(format!("{pct}%"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dev_tools.pdf_zoom_pct = pct;
                                        cx.notify();
                                    }))
                            }))
                            .when(
                                total_pages > cnx_runtime::office_region::PAGED_PDF_THRESHOLD_PAGES,
                                |bar| {
                                    bar.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(colors.panel_surface)
                                            .text_size(px(10.))
                                            .text_color(colors.link)
                                            .child(if is_zh {
                                                "分页按需索引"
                                            } else {
                                                "Paged Index"
                                            }),
                                    )
                                },
                            )
                            .child(
                                Button::new("pdf-quote-page-btn")
                                    .ghost()
                                    .xsmall()
                                    .flex_shrink_0()
                                    .tooltip(if is_zh {
                                        "引用当前 PDF 页到输入框"
                                    } else {
                                        "Pin current PDF page to composer"
                                    })
                                    .child(if is_zh { "引用" } else { "Pin" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.quote_pdf_page_to_composer_action(
                                            &rel_pin, cur_page, window, cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .v_flex()
                    .gap_1()
                    .child(Input::new(&self.dev_tools.pdf_search_input).xsmall())
                    .when(!hits.is_empty(), |col| {
                        let rel_hit = rel_path.to_string();
                        col.child(div().h_flex().flex_wrap().gap_1().children(
                            hits.into_iter().take(8).enumerate().map(
                                move |(idx, (page_no, excerpt))| {
                                    let r = rel_hit.clone();
                                    let short: String = excerpt.chars().take(28).collect();
                                    Button::new(("pdf-search-hit", idx))
                                        .ghost()
                                        .xsmall()
                                        .child(format!("P.{page_no}: {short}"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.navigate_pdf_page_action(&r, page_no, cx);
                                        }))
                                },
                            ),
                        ))
                    }),
            )
            .child(
                div()
                    .id("pdf-page-scroll-canvas")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .v_flex()
                    .items_center()
                    .gap_3()
                    .when_some(self.dev_tools.pdf_page_image.clone(), |col, img| {
                        let w_px = (520.0 * (f32::from(zoom) / 100.0)).round();
                        col.child(
                            div()
                                .p_2()
                                .rounded(px(8.))
                                .bg(gpui::white())
                                .border_1()
                                .border_color(colors.border)
                                .child(
                                    gpui::img(img)
                                        .w(px(w_px))
                                        .object_fit(gpui::ObjectFit::Contain),
                                ),
                        )
                    })
                    .child({
                        let text = self
                            .dev_tools
                            .pdf_raster_page
                            .as_ref()
                            .map(|p| p.page_text.as_str())
                            .or_else(|| {
                                self.ws_ops
                                    .file_preview_pdf
                                    .as_ref()
                                    .map(|p| p.text.as_str())
                            })
                            .unwrap_or("");
                        div()
                            .w_full()
                            .p_3()
                            .rounded(px(8.))
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .text_size(self.ui_px(12. * (f32::from(zoom) / 100.0)))
                            .line_height(px(18.))
                            .text_color(colors.text)
                            .child(if text.trim().is_empty() {
                                if is_zh {
                                    "(此 PDF 页主要为矢量/位图内容)".to_string()
                                } else {
                                    "(Vector / scanned PDF page)".to_string()
                                }
                            } else {
                                text.to_string()
                            })
                    }),
            )
            .into_any_element()
    }

    fn render_pure_gpui_pptx_viewer(
        &self,
        rel_path: &str,
        deck: &cnx_runtime::PptxDeckPreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let total = deck.slides.len().max(1);
        let idx = self.dev_tools.pptx_slide_idx.min(total - 1);
        let zoom = self.dev_tools.pptx_zoom_pct;
        let slide = deck.slides.get(idx);
        let rel_quote = rel_path.to_string();

        div()
            .id("pure-gpui-pptx-viewer")
            .size_full()
            .v_flex()
            .child(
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
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("pptx-prev")
                                    .ghost()
                                    .xsmall()
                                    .disabled(idx == 0)
                                    .child("◀")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dev_tools.pptx_slide_idx = idx.saturating_sub(1);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .text_size(self.ui_px(11.5))
                                    .font_medium()
                                    .text_color(colors.text)
                                    .child(format!("Slide {} / {total}", idx + 1)),
                            )
                            .child(
                                Button::new("pptx-next")
                                    .ghost()
                                    .xsmall()
                                    .disabled(idx + 1 >= total)
                                    .child("▶")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dev_tools.pptx_slide_idx = (idx + 1).min(total - 1);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .children([55u16, 100].into_iter().map(|pct| {
                                Button::new(("pptx-zoom", pct as usize))
                                    .ghost()
                                    .xsmall()
                                    .selected(zoom == pct)
                                    .child(format!("{pct}%"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dev_tools.pptx_zoom_pct = pct;
                                        cx.notify();
                                    }))
                            }))
                            .child(
                                Button::new("pptx-quote-slide")
                                    .ghost()
                                    .xsmall()
                                    .flex_shrink_0()
                                    .tooltip(if is_zh {
                                        "引用当前幻灯片到输入框"
                                    } else {
                                        "Quote current slide to composer"
                                    })
                                    .child(if is_zh { "引用" } else { "Quote" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let msg =
                                            format!("@{} (Slide {}/{})", rel_quote, idx + 1, total);
                                        this.prefill_composer_draft(msg, window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("pptx-slide-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .v_flex()
                    .gap_3()
                    .when_some(slide, |col, s| {
                        let scale = if zoom <= 60 { 0.85 } else { 1.0 };
                        col.child(
                            div()
                                .w_full()
                                .p_5()
                                .rounded(px(12.))
                                .bg(colors.surface)
                                .border_1()
                                .border_color(colors.border)
                                .v_flex()
                                .gap_2p5()
                                .child(
                                    div()
                                        .text_size(self.ui_px(17. * scale))
                                        .font_semibold()
                                        .text_color(colors.text)
                                        .child(if s.title.is_empty() {
                                            format!("Slide {}", s.slide_number)
                                        } else {
                                            s.title.clone()
                                        }),
                                )
                                .children(s.body_lines.iter().map(|b| {
                                    div()
                                        .h_flex()
                                        .items_start()
                                        .gap_2()
                                        .text_size(self.ui_px(13. * scale))
                                        .text_color(colors.text)
                                        .child(div().text_color(colors.link).child("•"))
                                        .child(div().flex_1().child(b.clone()))
                                }))
                                .children(s.tables.iter().map(|tbl| {
                                    self.render_simple_bordered_table(&tbl.headers, &tbl.rows, cx)
                                })),
                        )
                        .when_some(
                            s.notes.as_deref().filter(|n| !n.trim().is_empty()),
                            |col, notes| {
                                col.child(
                                    div()
                                        .p_3()
                                        .rounded(px(8.))
                                        .bg(colors.panel_surface)
                                        .border_1()
                                        .border_color(colors.border_subtle)
                                        .v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(self.ui_px(11.))
                                                .font_semibold()
                                                .text_color(colors.text_muted)
                                                .child(if is_zh {
                                                    "演讲者备注 (Speaker Notes)"
                                                } else {
                                                    "Speaker Notes"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(self.ui_px(12.))
                                                .text_color(colors.text)
                                                .child(notes.to_string()),
                                        ),
                                )
                            },
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_pure_gpui_docx_viewer(
        &self,
        blocks: &[DocxPreviewBlock],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        div()
            .id("pure-gpui-docx-viewer")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .v_flex()
            .gap_2p5()
            .children(blocks.iter().enumerate().map(|(sec_idx, blk)| {
                match blk {
                    DocxPreviewBlock::Heading { level, text } => {
                        let sz = match level {
                            1 => 18.0,
                            2 => 15.5,
                            _ => 13.8,
                        };
                        let rel_doc = self.ws_ops.selected_preview_file.clone().unwrap_or_default();
                        let heading_clone = text.clone();
                        let is_zh = self.language == Language::Chinese;
                        div()
                            .pt_1()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(self.ui_px(sz))
                                    .font_semibold()
                                    .text_color(colors.text)
                                    .child(text.clone()),
                            )
                            .child(
                                Button::new(("docx-quote-sec", sec_idx))
                                    .ghost()
                                    .xsmall()
                                    .flex_shrink_0()
                                    .tooltip(if is_zh {
                                        "引用此章节到输入框"
                                    } else {
                                        "Quote section to composer"
                                    })
                                    .child(if is_zh { "引用" } else { "Quote" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let tok = cnx_runtime::office_region::OfficeRegionRef::DocumentSection {
                                            rel_path: rel_doc.clone(),
                                            section_index: sec_idx + 1,
                                            heading: Some(heading_clone.clone()),
                                        }
                                        .format_composer_token();
                                        this.prefill_composer_draft(format!("{tok} "), window, cx);
                                    })),
                            )
                            .into_any_element()
                    }
                    DocxPreviewBlock::BulletItem(text) => div()
                        .h_flex()
                        .items_start()
                        .gap_2()
                        .text_size(self.ui_px(12.5))
                        .text_color(colors.text)
                        .child(div().text_color(colors.link).child("•"))
                        .child(div().flex_1().child(text.clone()))
                        .into_any_element(),
                    DocxPreviewBlock::Paragraph(text) => div()
                        .text_size(self.ui_px(12.5))
                        .line_height(px(19.))
                        .text_color(colors.text)
                        .child(text.clone())
                        .into_any_element(),
                    DocxPreviewBlock::Table { headers, rows } => {
                        self.render_simple_bordered_table(headers, rows, cx)
                    }
                }
            }))
            .into_any_element()
    }

    fn render_sortable_fixed_tabular_viewer(
        &self,
        rel_path: &str,
        tab: &TabularFilePreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let filter_q = self
            .dev_tools
            .file_tabular_filter_input
            .read(cx)
            .value()
            .to_string();
        let sort_col = self.dev_tools.tabular_sort_col;
        let sort_order = self.dev_tools.tabular_sort_order;
        let col_widths = compute_tabular_column_widths_px(tab);
        let matched = sort_and_filter_tabular_rows(tab, &filter_q, sort_col, sort_order);

        div()
            .id("pure-gpui-tabular-grid-viewer")
            .size_full()
            .v_flex()
            .when_some(self.dev_tools.file_preview_xlsx.as_ref(), |col, wb| {
                if wb.sheet_names.len() > 1 {
                    let rel_sheet = rel_path.to_string();
                    col.child(
                        div()
                            .px_3()
                            .py_1()
                            .border_b_1()
                            .border_color(colors.border_subtle)
                            .bg(colors.panel_surface)
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .children(wb.sheet_names.iter().enumerate().map(|(s_idx, name)| {
                                let r = rel_sheet.clone();
                                let n = name.clone();
                                Button::new(("xlsx-sheet-tab", s_idx))
                                    .ghost()
                                    .xsmall()
                                    .selected(wb.active_sheet == *name)
                                    .child(name.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.switch_xlsx_sheet_action(&r, &n, cx);
                                    }))
                            })),
                    )
                } else {
                    col
                }
            })
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.))
                            .child(Input::new(&self.dev_tools.file_tabular_filter_input).xsmall()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .items_center()
                            .gap_1p5()
                            .text_size(self.ui_px(11.))
                            .text_color(colors.text_muted)
                            .child(format!("{}/{} rows", matched.len(), tab.total_rows))
                            .child({
                                let rel_q = rel_path.to_string();
                                let sheet_q = self
                                    .dev_tools
                                    .file_preview_xlsx
                                    .as_ref()
                                    .map(|wb| wb.active_sheet.clone())
                                    .unwrap_or_else(|| "Sheet1".to_string());
                                let row_cap = matched.len().clamp(1, 50);
                                Button::new("tabular-quote-range-btn")
                                    .ghost()
                                    .xsmall()
                                    .flex_shrink_0()
                                    .tooltip(if is_zh {
                                        "引用当前工作表范围到输入框"
                                    } else {
                                        "Quote active sheet range to composer"
                                    })
                                    .child(if is_zh { "引用" } else { "Quote" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let tok = cnx_runtime::office_region::OfficeRegionRef::SpreadsheetRange {
                                            rel_path: rel_q.clone(),
                                            sheet_name: sheet_q.clone(),
                                            cell_range: Some(format!("A1:Z{row_cap}")),
                                        }
                                        .format_composer_token();
                                        this.prefill_composer_draft(format!("{tok} "), window, cx);
                                    }))
                            })
                            .when(!file_browser::is_xlsx_path(rel_path), |d| {
                                d.child(
                                    Button::new("tabular-toggle-raw")
                                        .ghost()
                                        .xsmall()
                                        .flex_shrink_0()
                                        .child(if is_zh { "源码" } else { "Source" })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.dev_tools.file_tabular_raw_mode = true;
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .child(self.render_tabular_column_stats_strip(tab, cx))
            .child(
                div()
                    .id("tabular-grid-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .v_flex()
                    .child(
                        div()
                            .h_flex()
                            .bg(colors.panel_surface)
                            .border_b_1()
                            .border_color(colors.border)
                            .child(
                                div()
                                    .w(px(52.))
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1p5()
                                    .text_size(self.ui_px(11.))
                                    .font_semibold()
                                    .text_color(colors.text_muted)
                                    .child("#"),
                            )
                            .children(tab.headers.iter().enumerate().map(|(c_idx, hdr)| {
                                let w = col_widths.get(c_idx).copied().unwrap_or(140.0);
                                let arrow = if sort_col == Some(c_idx) {
                                    format!(" {}", sort_order.arrow())
                                } else {
                                    String::new()
                                };
                                div()
                                    .id(("tabular-col-hdr", c_idx))
                                    .cursor_pointer()
                                    .w(px(w))
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1p5()
                                    .border_l_1()
                                    .border_color(colors.border_subtle)
                                    .hover(|s| s.bg(colors.hover_row))
                                    .text_size(self.ui_px(11.5))
                                    .font_semibold()
                                    .text_color(colors.text)
                                    .truncate()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.dev_tools.tabular_sort_col == Some(c_idx) {
                                            this.dev_tools.tabular_sort_order =
                                                this.dev_tools.tabular_sort_order.toggle();
                                        } else {
                                            this.dev_tools.tabular_sort_col = Some(c_idx);
                                            this.dev_tools.tabular_sort_order =
                                                file_browser::TabularSortOrder::Asc;
                                        }
                                        cx.notify();
                                    }))
                                    .child(format!("{hdr}{arrow}"))
                            })),
                    )
                    .children(matched.into_iter().take(250).map(|(row_no, cells)| {
                        div()
                            .h_flex()
                            .border_b_1()
                            .border_color(colors.border_subtle)
                            .hover(|s| s.bg(colors.hover_row))
                            .child(
                                div()
                                    .w(px(52.))
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1()
                                    .text_size(self.ui_px(11.))
                                    .text_color(colors.text_muted)
                                    .child((row_no + 1).to_string()),
                            )
                            .children((0..tab.headers.len()).map(|c_idx| {
                                let w = col_widths.get(c_idx).copied().unwrap_or(140.0);
                                let val = cells.get(c_idx).cloned().unwrap_or_default();
                                div()
                                    .w(px(w))
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1()
                                    .border_l_1()
                                    .border_color(colors.border_subtle)
                                    .text_size(self.ui_px(11.5))
                                    .text_color(colors.text)
                                    .truncate()
                                    .child(val)
                            }))
                    })),
            )
            .into_any_element()
    }

    fn render_pure_gpui_archive_viewer(
        &self,
        rel_path: &str,
        entries: &[file_browser::ArchiveEntryMeta],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let sel = self
            .dev_tools
            .archive_selected_path
            .as_deref()
            .unwrap_or("");

        div()
            .id("pure-gpui-archive-viewer")
            .size_full()
            .v_flex()
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .bg(colors.panel_surface)
                    .text_size(self.ui_px(11.5))
                    .text_color(colors.text_muted)
                    .child(if is_zh {
                        format!("压缩包内存直读预览（共 {} 项，零磁盘解压）", entries.len())
                    } else {
                        format!("In-place archive browser ({} entries, zero disk extraction)", entries.len())
                    }),
            )
            .child(
                div()
                    .id("archive-tree-list")
                    .max_h(px(190.))
                    .overflow_y_scroll()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .p_2()
                    .v_flex()
                    .gap_0p5()
                    .children(entries.iter().take(200).enumerate().map(|(idx, entry)| {
                        let archive_rel = rel_path.to_string();
                        let member_path = entry.path.clone();
                        let is_dir = entry.is_dir;
                        let is_selected = entry.path == sel;
                        div()
                            .id(("archive-entry-row", idx))
                            .when(!is_dir, |d| d.cursor_pointer())
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .bg(if is_selected {
                                colors.active_row
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(|s| s.bg(colors.hover_row))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .text_size(self.ui_px(11.5))
                            .when(!is_dir, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_archive_member_preview_action(
                                        &archive_rel,
                                        &member_path,
                                        cx,
                                    );
                                }))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_color(if is_dir {
                                        colors.text_muted
                                    } else {
                                        colors.text
                                    })
                                    .child(if is_dir {
                                        format!("📁 {}/", entry.path)
                                    } else {
                                        entry.path.clone()
                                    }),
                            )
                            .when(!is_dir, |d| {
                                d.child(
                                    div()
                                        .text_size(self.ui_px(10.5))
                                        .text_color(colors.text_muted)
                                        .child(format!("{} B", entry.uncompressed_bytes)),
                                )
                            })
                    })),
            )
            .child(
                div()
                    .id("archive-member-preview-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .child(match self.dev_tools.archive_selected_member.as_ref() {
                        None => div()
                            .text_size(self.ui_px(12.))
                            .text_color(colors.text_muted)
                            .child(if is_zh {
                                "点击上方压缩包内的任意文件即可在内存中直接预览文本、图片或 Hex。"
                            } else {
                                "Click any file inside the archive above to preview text, image, or hex in memory."
                            })
                            .into_any_element(),
                        Some(ArchiveMemberPreview::Text { text, .. }) => div()
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(self.ui_px(11.5))
                            .text_color(colors.text)
                            .child(text.clone())
                            .into_any_element(),
                        Some(ArchiveMemberPreview::Image {
                            format,
                            width,
                            height,
                            ..
                        }) => div()
                            .v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(self.ui_px(11.5))
                                    .text_color(colors.text_muted)
                                    .child(format!("{format} ({width}×{height})")),
                            )
                            .when_some(self.dev_tools.archive_member_image.clone(), |d, img| {
                                d.child(
                                    gpui::img(img)
                                        .max_w(px(420.))
                                        .object_fit(gpui::ObjectFit::Contain),
                                )
                            })
                            .into_any_element(),
                        Some(ArchiveMemberPreview::BinaryHex {
                            magic,
                            byte_len,
                            hex_lines,
                        }) => div()
                            .v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(self.ui_px(11.5))
                                    .text_color(colors.text_muted)
                                    .child(format!("{magic} · {byte_len} bytes")),
                            )
                            .child(
                                div()
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_size(self.ui_px(11.))
                                    .text_color(colors.text)
                                    .child(hex_lines.join("\n")),
                            )
                            .into_any_element(),
                    }),
            )
            .into_any_element()
    }

    fn render_pure_gpui_latex_viewer(
        &self,
        rel_path: &str,
        tex: &file_browser::LatexCompilePreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let rel_recompile = rel_path.to_string();

        div()
            .id("pure-gpui-latex-viewer")
            .size_full()
            .v_flex()
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .bg(colors.panel_surface)
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.ui_px(11.5))
                            .text_color(if tex.success {
                                colors.success_text
                            } else {
                                colors.warning_text
                            })
                            .child(if tex.success {
                                format!("✓ LaTeX ({}) PDF ready", tex.compiler)
                            } else if tex.preserved_previous_pdf {
                                if is_zh {
                                    "⚠ 编译失败，已保留上一次正常 PDF 预览".into()
                                } else {
                                    "⚠ Compile error — showing last good PDF".into()
                                }
                            } else {
                                format!("LaTeX compiler: {}", tex.compiler)
                            }),
                    )
                    .child(
                        Button::new("latex-recompile-btn")
                            .ghost()
                            .xsmall()
                            .icon(Glyph::RefreshCw)
                            .child(if is_zh { "重新编译" } else { "Compile" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.compile_latex_file_preview_action(&rel_recompile, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("latex-split-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .v_flex()
                    .gap_2p5()
                    .when(!tex.diagnostics.is_empty(), |col| {
                        col.child(
                            div()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(colors.danger_surface)
                                .border_1()
                                .border_color(colors.danger_border)
                                .v_flex()
                                .gap_1()
                                .children(tex.diagnostics.iter().map(|(ln, msg)| {
                                    div()
                                        .text_size(self.ui_px(11.5))
                                        .text_color(colors.danger_text)
                                        .child(match ln {
                                            Some(n) => format!("Line {n}: {msg}"),
                                            None => msg.clone(),
                                        })
                                })),
                        )
                    })
                    .when_some(self.dev_tools.pdf_page_image.clone(), |col, img| {
                        col.child(
                            div()
                                .p_2()
                                .rounded(px(8.))
                                .bg(gpui::white())
                                .border_1()
                                .border_color(colors.border)
                                .child(
                                    gpui::img(img)
                                        .max_w(px(500.))
                                        .object_fit(gpui::ObjectFit::Contain),
                                ),
                        )
                    })
                    .child(
                        div()
                            .p_2p5()
                            .rounded(px(8.))
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(self.ui_px(11.5))
                            .text_color(colors.text)
                            .child(self.ws_ops.preview_file_content.clone()),
                    ),
            )
            .into_any_element()
    }

    fn render_pure_gpui_html_svg_viewer(
        &self,
        sem: &HtmlSvgPreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        div()
            .id("pure-gpui-html-svg-viewer")
            .size_full()
            .v_flex()
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .bg(colors.panel_surface)
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.ui_px(11.5))
                            .font_medium()
                            .text_color(colors.text_muted)
                            .child(if sem.is_svg {
                                if is_zh {
                                    "SVG 纯原生矢量结构预览"
                                } else {
                                    "Pure-GPUI SVG Preview"
                                }
                            } else if is_zh {
                                "HTML 纯原生语义预览（零 WebView）"
                            } else {
                                "Pure-GPUI Semantic HTML Preview (Zero WebView)"
                            }),
                    )
                    .child(
                        Button::new("html-svg-toggle-raw")
                            .ghost()
                            .xsmall()
                            .child(if is_zh { "查看源码" } else { "View Source" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dev_tools.html_svg_raw_mode = true;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("html-svg-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .child(self.render_pure_gpui_html_svg_card(
                        sem,
                        self.dev_tools.html_svg_raster_image.clone(),
                        cx,
                    )),
            )
            .into_any_element()
    }

    pub(crate) fn render_pure_gpui_html_svg_card(
        &self,
        sem: &HtmlSvgPreview,
        raster_img: Option<Arc<gpui_kit::Image>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        if sem.is_svg {
            return div()
                .v_flex()
                .gap_2()
                .when(!sem.title.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(self.ui_px(14.))
                            .font_semibold()
                            .text_color(colors.text)
                            .child(sem.title.clone()),
                    )
                })
                .when_some(raster_img, |col, img| {
                    col.child(
                        div()
                            .p_2()
                            .rounded(px(8.))
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .child(
                                gpui::img(img)
                                    .max_w(px(460.))
                                    .object_fit(gpui::ObjectFit::Contain),
                            ),
                    )
                })
                .child(
                    div()
                        .text_size(self.ui_px(11.5))
                        .text_color(colors.text_muted)
                        .child(format!(
                            "viewBox: {}  ·  Elements: {}",
                            sem.svg_view_box.as_deref().unwrap_or("auto"),
                            sem.svg_element_counts
                                .iter()
                                .map(|(k, v)| format!("{k}:{v}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )),
                )
                .when(!sem.svg_text_labels.is_empty(), |col| {
                    col.child(div().h_flex().flex_wrap().gap_1().children(
                        sem.svg_text_labels.iter().map(|lbl| {
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(colors.surface)
                                .border_1()
                                .border_color(colors.border_subtle)
                                .text_size(self.ui_px(11.5))
                                .text_color(colors.text)
                                .child(lbl.clone())
                        }),
                    ))
                })
                .into_any_element();
        }

        div()
            .v_flex()
            .gap_2()
            .when(!sem.title.is_empty(), |col| {
                col.child(
                    div()
                        .pb_1()
                        .border_b_1()
                        .border_color(colors.border_subtle)
                        .text_size(self.ui_px(14.))
                        .font_semibold()
                        .text_color(colors.text)
                        .child(sem.title.clone()),
                )
            })
            .children(sem.nodes.iter().map(|node| {
                match node {
                    HtmlPreviewNode::Heading { level, text } => {
                        let sz = match level {
                            1 => 16.5,
                            2 => 14.5,
                            _ => 13.0,
                        };
                        div()
                            .text_size(self.ui_px(sz))
                            .font_semibold()
                            .text_color(colors.text)
                            .child(text.clone())
                            .into_any_element()
                    }
                    HtmlPreviewNode::Paragraph(txt) => div()
                        .text_size(self.ui_px(12.5))
                        .line_height(px(18.))
                        .text_color(colors.text)
                        .child(txt.clone())
                        .into_any_element(),
                    HtmlPreviewNode::ListItem(txt) => div()
                        .h_flex()
                        .items_start()
                        .gap_1p5()
                        .text_size(self.ui_px(12.5))
                        .text_color(colors.text)
                        .child(div().text_color(colors.link).child("•"))
                        .child(div().flex_1().child(txt.clone()))
                        .into_any_element(),
                    HtmlPreviewNode::Link { label, href } => div()
                        .text_size(self.ui_px(12.))
                        .text_color(colors.link)
                        .child(format!("↗ {label} ({href})"))
                        .into_any_element(),
                    HtmlPreviewNode::Interactive { kind, label } => div()
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .bg(colors.surface)
                        .border_1()
                        .border_color(colors.border)
                        .text_size(self.ui_px(11.5))
                        .text_color(colors.text)
                        .child(format!("[{kind}] {label}"))
                        .into_any_element(),
                    HtmlPreviewNode::CodeBlock(code) => div()
                        .p_2()
                        .rounded(px(6.))
                        .bg(colors.surface)
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(self.ui_px(11.))
                        .text_color(colors.text)
                        .child(code.clone())
                        .into_any_element(),
                }
            }))
            .into_any_element()
    }

    fn render_simple_bordered_table(
        &self,
        headers: &[String],
        rows: &[Vec<String>],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        div()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(colors.border_subtle)
            .overflow_hidden()
            .v_flex()
            .child(
                div()
                    .h_flex()
                    .bg(colors.panel_surface)
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .children(headers.iter().map(|h| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .text_size(self.ui_px(11.5))
                            .font_semibold()
                            .text_color(colors.text)
                            .truncate()
                            .child(h.clone())
                    })),
            )
            .children(rows.iter().take(40).map(|row| {
                div()
                    .h_flex()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .children((0..headers.len()).map(|i| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .text_size(self.ui_px(11.5))
                            .text_color(colors.text)
                            .truncate()
                            .child(row.get(i).cloned().unwrap_or_default())
                    }))
            }))
            .into_any_element()
    }
}
