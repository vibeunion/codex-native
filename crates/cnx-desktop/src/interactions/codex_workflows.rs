//! Action Handlers for Official Codex Desktop `26.1209` Pure-GPUI Workflows (Zero WebView):
//! - Pure-GPUI Rich File & Artifact Viewer loaders (`.pdf` non-WebKit rasterizer, `.pptx`, `.docx`, `.xlsx`, `.zip/.tar`, `.tex` LaTeX, `.html/.svg`)
//! - Workspace-scoped `PR / MR` Workbench (GitHub `gh` + GitLab `glab` review context, verified suggestions, AI analysis)
//! - Persistent `Summary` Tab (inline `Memories` pin/scope/delete, auto-saved review comment drafts)
//! - Pure-GPUI Browser Canvas (`Take over / Return control` & remembered download directory)
//! - Native `Record & Replay` Skill Recorder (`LiveSkillRecorder` -> secret-redacted `SKILL.md`)
//! - Self-Scheduled Thread-Reusing Automations (`drain_scheduled_followups`) & Post-Turn Composer Predictions

use super::*;
use cnx_app::file_browser::ArchiveMemberPreview;
use cnx_app::github::{CodeReviewHost, GhPrReviewComment, GhPrSummary, PrInboxSection};

type PrDiffAndComments = (Vec<(String, String)>, Vec<GhPrReviewComment>);

struct CodeReviewAiContext {
    changed_list: String,
    diff_snippet: String,
    comments_block: String,
    comments_count: usize,
    ci_logs: String,
    ci_note: Option<String>,
    revision: String,
    file_count: usize,
}

fn decode_png_or_jpeg_bytes(bytes: Vec<u8>) -> Option<Arc<gpui_kit::Image>> {
    if bytes.len() < 8 {
        return None;
    }
    let fmt = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        gpui_kit::ImageFormat::Png
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        gpui_kit::ImageFormat::Jpeg
    } else if bytes.starts_with(b"GIF8") {
        gpui_kit::ImageFormat::Gif
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        gpui_kit::ImageFormat::Webp
    } else {
        return None;
    };
    Some(Arc::new(gpui_kit::Image::from_bytes(fmt, bytes)))
}

fn load_image_file(path: &std::path::Path) -> Option<Arc<gpui_kit::Image>> {
    let bytes = crate::execution::read_file_bytes_bounded(path, 24 * 1024 * 1024).ok()?;
    decode_png_or_jpeg_bytes(bytes)
}

struct RichLoadedBundle {
    pptx: Option<cnx_runtime::PptxDeckPreview>,
    docx_blocks: Option<Vec<file_browser::DocxPreviewBlock>>,
    xlsx: Option<cnx_runtime::XlsxWorkbookPreview>,
    xlsx_tabular: Option<file_browser::TabularFilePreview>,
    pdf_raster: Option<file_browser::PdfRasterPage>,
    pdf_img: Option<Arc<gpui_kit::Image>>,
    archive_entries: Option<Vec<file_browser::ArchiveEntryMeta>>,
    latex: Option<file_browser::LatexCompilePreview>,
    html_svg: Option<file_browser::HtmlSvgPreview>,
    html_svg_img: Option<Arc<gpui_kit::Image>>,
}

impl PiDesktopApp {
    pub(crate) fn reset_rich_file_preview_state(&mut self) {
        self.dev_tools.file_preview_pptx = None;
        self.dev_tools.pptx_slide_idx = 0;
        self.dev_tools.file_preview_docx_blocks = None;
        self.dev_tools.file_preview_xlsx = None;
        self.dev_tools.pdf_raster_page = None;
        self.dev_tools.pdf_page_idx = 1;
        self.dev_tools.pdf_page_image = None;
        self.dev_tools.tabular_sort_col = None;
        self.dev_tools.archive_entries = None;
        self.dev_tools.archive_selected_path = None;
        self.dev_tools.archive_selected_member = None;
        self.dev_tools.archive_member_image = None;
        self.dev_tools.latex_compile_preview = None;
        self.dev_tools.html_svg_preview = None;
        self.dev_tools.html_svg_raster_image = None;
        self.dev_tools.html_svg_raw_mode = false;
    }

    pub(crate) fn spawn_rich_file_preview_loader(
        &mut self,
        workspace: PathBuf,
        rel_path: String,
        gen: u64,
        cx: &mut Context<Self>,
    ) {
        let needs_rich = file_browser::is_pdf_path(&rel_path)
            || file_browser::is_pptx_path(&rel_path)
            || file_browser::is_docx_path(&rel_path)
            || file_browser::is_xlsx_path(&rel_path)
            || file_browser::is_archive_path(&rel_path)
            || file_browser::is_latex_path(&rel_path)
            || file_browser::is_html_or_svg_path(&rel_path);
        if !needs_rich {
            return;
        }

        let rel_bg = rel_path.clone();
        let worker = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(move || {
                let mut bundle = RichLoadedBundle {
                    pptx: None,
                    docx_blocks: None,
                    xlsx: None,
                    xlsx_tabular: None,
                    pdf_raster: None,
                    pdf_img: None,
                    archive_entries: None,
                    latex: None,
                    html_svg: None,
                    html_svg_img: None,
                };
                if file_browser::is_pdf_path(&rel_bg) {
                    if let Ok(raster) =
                        file_browser::rasterize_pdf_page_non_webkit(&workspace, &rel_bg, 1, 144)
                    {
                        bundle.pdf_img = raster.png_path.as_deref().and_then(load_image_file);
                        bundle.pdf_raster = Some(raster);
                    }
                } else if file_browser::is_pptx_path(&rel_bg) {
                    if let Ok(target) =
                        file_browser::resolve_safe_workspace_existing_path(&workspace, &rel_bg)
                    {
                        bundle.pptx =
                            cnx_runtime::PptxReader::extract_preview_from_file(&target).ok();
                    }
                } else if file_browser::is_docx_path(&rel_bg) {
                    bundle.docx_blocks =
                        file_browser::parse_docx_structured_blocks(&workspace, &rel_bg).ok();
                } else if file_browser::is_xlsx_path(&rel_bg) {
                    if let Ok(target) =
                        file_browser::resolve_safe_workspace_existing_path(&workspace, &rel_bg)
                    {
                        if let Ok(wb) =
                            cnx_runtime::XlsxReader::extract_preview_from_file(&target, None, 300)
                        {
                            bundle.xlsx_tabular = Some(file_browser::TabularFilePreview {
                                format: format!("XLSX · {}", wb.active_sheet),
                                headers: wb.headers.clone(),
                                rows: wb.rows.clone(),
                                total_rows: wb.total_rows,
                                truncated: wb.truncated,
                                sheets: wb.sheet_names.clone(),
                                active_sheet: Some(wb.active_sheet.clone()),
                            });
                            bundle.xlsx = Some(wb);
                        }
                    }
                } else if file_browser::is_archive_path(&rel_bg) {
                    bundle.archive_entries =
                        file_browser::inspect_archive_entries(&workspace, &rel_bg).ok();
                } else if file_browser::is_latex_path(&rel_bg) {
                    if let Ok(tex) = file_browser::compile_latex_preview(&workspace, &rel_bg, None)
                    {
                        if let Some(ref pdf_p) = tex.pdf_path {
                            if let Ok(raster) = file_browser::rasterize_pdf_page_abs(pdf_p, 1, 144)
                            {
                                bundle.pdf_img =
                                    raster.png_path.as_deref().and_then(load_image_file);
                            }
                        }
                        bundle.latex = Some(tex);
                    }
                } else if file_browser::is_html_or_svg_path(&rel_bg) {
                    if let Ok(target) =
                        file_browser::resolve_safe_workspace_existing_path(&workspace, &rel_bg)
                    {
                        if let Ok(raw) =
                            crate::execution::read_file_utf8_bounded(&target, 2 * 1024 * 1024)
                        {
                            let sem = file_browser::parse_html_or_svg_preview(
                                Some(&workspace),
                                &rel_bg,
                                &raw,
                            );
                            bundle.html_svg_img =
                                sem.raster_png_path.as_deref().and_then(load_image_file);
                            bundle.html_svg = Some(sem);
                        }
                    }
                }
                bundle
            })
            .await
        });

        cx.spawn(async move |this, cx| {
            let Ok(Ok(bundle)) = worker.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.ws_ops.file_preview_generation != gen {
                    return;
                }
                if let Some(pptx) = bundle.pptx {
                    this.dev_tools.file_preview_pptx = Some(pptx);
                }
                if let Some(blocks) = bundle.docx_blocks {
                    this.dev_tools.file_preview_docx_blocks = Some(blocks);
                }
                if let Some(xlsx) = bundle.xlsx {
                    this.dev_tools.file_preview_xlsx = Some(xlsx);
                }
                if let Some(tab) = bundle.xlsx_tabular {
                    this.dev_tools.file_preview_tabular = Some(tab);
                    this.dev_tools.file_tabular_raw_mode = false;
                }
                if let Some(pdf_r) = bundle.pdf_raster {
                    this.dev_tools.pdf_page_idx = pdf_r.page_number;
                    this.dev_tools.pdf_raster_page = Some(pdf_r);
                }
                if bundle.pdf_img.is_some() {
                    this.dev_tools.pdf_page_image = bundle.pdf_img;
                }
                if let Some(entries) = bundle.archive_entries {
                    this.dev_tools.archive_entries = Some(entries);
                }
                if let Some(tex) = bundle.latex {
                    this.dev_tools.latex_compile_preview = Some(tex);
                }
                if let Some(sem) = bundle.html_svg {
                    this.dev_tools.html_svg_preview = Some(sem);
                    this.dev_tools.html_svg_raster_image = bundle.html_svg_img;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn navigate_pdf_page_action(
        &mut self,
        rel_path: &str,
        target_page: usize,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let rel = rel_path.to_string();
        let gen = self.ws_ops.file_preview_generation;
        self.dev_tools.pdf_page_idx = target_page.max(1);
        let worker = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(move || {
                let raster =
                    file_browser::rasterize_pdf_page_non_webkit(&ws, &rel, target_page, 144)
                        .ok()?;
                let img = raster.png_path.as_deref().and_then(load_image_file);
                Some((raster, img))
            })
            .await
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some((raster, img)))) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != gen {
                        return;
                    }
                    this.dev_tools.pdf_page_idx = raster.page_number;
                    this.dev_tools.pdf_raster_page = Some(raster);
                    this.dev_tools.pdf_page_image = img;
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn quote_pdf_page_to_composer_action(
        &mut self,
        rel_path: &str,
        page_no: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let excerpt: String = self
            .dev_tools
            .pdf_raster_page
            .as_ref()
            .map(|p| p.page_text.chars().take(160).collect())
            .unwrap_or_default();
        let quote = if excerpt.trim().is_empty() {
            format!("@{rel_path} (Page {page_no}) ")
        } else {
            format!("@{rel_path} (Page {page_no}: \"{}\") ", excerpt.trim())
        };
        self.prefill_composer_draft(quote, window, cx);
    }

    pub(crate) fn switch_xlsx_sheet_action(
        &mut self,
        rel_path: &str,
        sheet_name: &str,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let rel = rel_path.to_string();
        let sheet = sheet_name.to_string();
        let gen = self.ws_ops.file_preview_generation;
        let worker = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(move || {
                let target = file_browser::resolve_safe_workspace_existing_path(&ws, &rel).ok()?;
                cnx_runtime::XlsxReader::extract_preview_from_file(&target, Some(&sheet), 300).ok()
            })
            .await
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(wb))) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != gen {
                        return;
                    }
                    this.dev_tools.tabular_sort_col = None;
                    this.dev_tools.file_preview_tabular = Some(file_browser::TabularFilePreview {
                        format: format!("XLSX · {}", wb.active_sheet),
                        headers: wb.headers.clone(),
                        rows: wb.rows.clone(),
                        total_rows: wb.total_rows,
                        truncated: wb.truncated,
                        sheets: wb.sheet_names.clone(),
                        active_sheet: Some(wb.active_sheet.clone()),
                    });
                    this.dev_tools.file_preview_xlsx = Some(wb);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn select_archive_member_preview_action(
        &mut self,
        archive_rel: &str,
        member_path: &str,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let rel = archive_rel.to_string();
        let member = member_path.to_string();
        let gen = self.ws_ops.file_preview_generation;
        self.dev_tools.archive_selected_path = Some(member.clone());
        let worker = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(move || {
                let preview =
                    file_browser::preview_archive_member(&ws, &rel, &member, 64 * 1024).ok()?;
                let img = match &preview {
                    ArchiveMemberPreview::Image { bytes, .. } => {
                        decode_png_or_jpeg_bytes(bytes.clone())
                    }
                    _ => None,
                };
                Some((preview, img))
            })
            .await
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some((preview, img)))) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != gen {
                        return;
                    }
                    this.dev_tools.archive_selected_member = Some(preview);
                    this.dev_tools.archive_member_image = img;
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn compile_latex_file_preview_action(
        &mut self,
        rel_path: &str,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        let rel = rel_path.to_string();
        let prev_pdf = self
            .dev_tools
            .latex_compile_preview
            .as_ref()
            .and_then(|t| t.pdf_path.clone());
        let gen = self.ws_ops.file_preview_generation;
        let worker = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(move || {
                let tex =
                    file_browser::compile_latex_preview(&ws, &rel, prev_pdf.as_deref()).ok()?;
                let img = tex
                    .pdf_path
                    .as_deref()
                    .and_then(|p| file_browser::rasterize_pdf_page_abs(p, 1, 144).ok())
                    .and_then(|r| r.png_path.as_deref().and_then(load_image_file));
                Some((tex, img))
            })
            .await
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some((tex, img)))) = worker.await {
                let _ = this.update(cx, |this, cx| {
                    if this.ws_ops.file_preview_generation != gen {
                        return;
                    }
                    this.dev_tools.latex_compile_preview = Some(tex);
                    if img.is_some() {
                        this.dev_tools.pdf_page_image = img;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ========================================================================
    // CODE REVIEW PRIMARY WORKBENCH ACTIONS
    // ========================================================================

    pub(crate) fn open_code_review_workbench_action(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.show_settings = false;
        self.sidebar.selected_nav = "code_review";
        let detected = github::detect_code_review_host_opt(&self.workspace_dir);
        self.gh.code_review_remote_available = detected.is_some();
        self.gh.code_review_host = detected.unwrap_or_default();
        if detected.is_none() {
            self.gh.gh_error.clear();
            self.gh.gh_prs.clear();
            self.gh.gh_review_requested_prs.clear();
            self.gh.gitlab_mrs.clear();
            self.gh.code_review_selected_pr = None;
            cx.notify();
            return;
        }
        self.refresh_code_review_inbox_action(cx);
        cx.notify();
    }

    pub(crate) fn switch_code_review_host_action(
        &mut self,
        host: CodeReviewHost,
        cx: &mut Context<Self>,
    ) {
        if self.gh.code_review_host != host {
            self.gh.code_review_host = host;
            self.gh.code_review_selected_pr = None;
            self.refresh_code_review_inbox_action(cx);
            cx.notify();
        }
    }

    pub(crate) fn select_code_review_inbox_section_action(
        &mut self,
        sec: PrInboxSection,
        cx: &mut Context<Self>,
    ) {
        self.gh.code_review_inbox_section = sec;
        if matches!(
            sec,
            PrInboxSection::Assigned | PrInboxSection::TeamReview | PrInboxSection::Authored
        ) {
            self.refresh_code_review_inbox_action(cx);
        }
        cx.notify();
    }

    pub(crate) fn refresh_code_review_inbox_action(&mut self, cx: &mut Context<Self>) {
        if !self.gh.code_review_remote_available {
            self.gh.gh_loading = false;
            self.gh.gh_error.clear();
            cx.notify();
            return;
        }
        if self.gh.gh_loading {
            return;
        }
        self.gh.gh_loading = true;
        self.gh.gh_error.clear();
        let ws = self.active_workspace_dir();
        let host = self.gh.code_review_host;
        let sec = self.gh.code_review_inbox_section;
        let proxy = self.preferences.proxy.clone();
        match host {
            CodeReviewHost::GitHub if sec == PrInboxSection::TeamReview => {
                self.gh.gh_review_requested_prs.clear();
            }
            CodeReviewHost::GitHub => self.gh.gh_prs.clear(),
            CodeReviewHost::GitLab => self.gh.gitlab_mrs.clear(),
        }

        let worker = self.runtime.spawn_blocking(move || match host {
            CodeReviewHost::GitHub => github::list_github_prs_for_inbox(&ws, sec, &proxy),
            CodeReviewHost::GitLab => github::list_gitlab_open_mrs(&ws, Some(sec), &proxy),
        });

        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.gh.gh_loading = false;
                match res {
                    Ok(Ok(list)) => {
                        let first_num = list.first().map(|p| p.number);
                        let selected_in_list = this
                            .gh
                            .code_review_selected_pr
                            .is_some_and(|num| list.iter().any(|p| p.number == num));
                        match host {
                            CodeReviewHost::GitHub => {
                                if sec == PrInboxSection::TeamReview {
                                    this.gh.gh_review_requested_prs = list;
                                } else {
                                    this.gh.gh_prs = list;
                                }
                            }
                            CodeReviewHost::GitLab => {
                                this.gh.gitlab_mrs = list;
                            }
                        }
                        if !selected_in_list {
                            this.gh.code_review_selected_pr = None;
                            if let Some(num) = first_num {
                                this.select_code_review_pr_action(num, cx);
                            }
                        }
                    }
                    Ok(Err(err)) => this.gh.gh_error = err.to_string(),
                    Err(err) => this.gh.gh_error = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn select_code_review_pr_action(&mut self, pr_number: u64, cx: &mut Context<Self>) {
        self.gh.code_review_selected_pr = Some(pr_number);
        let host = self.gh.code_review_host;
        let ws = self.active_workspace_dir();
        let ws_key = self.workspace_dir.to_string_lossy().into_owned();
        let proxy = self.preferences.proxy.clone();

        let source_list = match host {
            CodeReviewHost::GitHub => &self.gh.gh_prs,
            CodeReviewHost::GitLab => &self.gh.gitlab_mrs,
        };
        if let Some(pr) = source_list
            .iter()
            .find(|p| p.number == pr_number)
            .or_else(|| {
                self.gh
                    .gh_review_requested_prs
                    .iter()
                    .find(|p| p.number == pr_number)
            })
        {
            desktop_state::record_recent_reviewed_pr(
                &mut self.preferences.recent_reviewed_prs,
                desktop_state::RecentReviewedPr {
                    workspace_key: ws_key,
                    number: pr.number,
                    title: pr.title.clone(),
                    head_ref: pr.head_ref.clone(),
                    base_ref: pr.base_ref.clone(),
                    url: pr.url.clone(),
                    visited_at: desktop_state::now(),
                },
            );
            self.persist_active_session();
        }

        let need_repo_labels = host == CodeReviewHost::GitHub && self.gh.gh_labels.is_empty();
        let worker = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(
                move || -> anyhow::Result<(PrDiffAndComments, Option<Vec<github::GhRepoLabel>>, String)> {
                    match host {
                        CodeReviewHost::GitHub => {
                            let raw_diff = github::fetch_pr_diff(&ws, pr_number, &proxy)?;
                            let files = github::split_unified_diff_by_file(&raw_diff);
                            let comments =
                                github::fetch_pr_review_comments(&ws, pr_number, &proxy)?;
                            let revision =
                                github::fetch_pr_head_sha(&ws, pr_number, &proxy)?;
                            let repo_labels = need_repo_labels
                                .then(|| github::list_repo_labels(&ws, &proxy).ok())
                                .flatten();
                            Ok(((files, comments), repo_labels, revision))
                        }
                        CodeReviewHost::GitLab => {
                            let raw_diff = github::fetch_gitlab_mr_diff(&ws, pr_number, &proxy)?;
                            let files = github::split_unified_diff_by_file(&raw_diff);
                            let notes = github::fetch_gitlab_mr_notes(&ws, pr_number, &proxy)?;
                            let revision =
                                github::fetch_gitlab_mr_head_sha(&ws, pr_number, &proxy)?;
                            Ok(((files, notes), None, revision))
                        }
                    }
                },
            )
            .await
        });

        cx.spawn(async move |this, cx| {
            match worker.await {
                Ok(Ok(Ok(((files, comments), repo_labels, revision)))) => {
                    let _ = this.update(cx, |this, cx| {
                        this.gh.gh_error.clear();
                        if let Some(lbls) = repo_labels {
                            this.gh.gh_labels = lbls;
                        }
                        let keep_prev = this
                            .gh
                            .active_pr_diff_selected
                            .as_ref()
                            .filter(|_| this.gh.active_pr_diff_number == Some(pr_number))
                            .filter(|prev| files.iter().any(|(p, _)| p == *prev))
                            .cloned();
                        this.gh.active_pr_diff_number = Some(pr_number);
                        this.gh.active_pr_diff_revision = Some(revision);
                        this.gh.active_pr_diff_selected =
                            keep_prev.or_else(|| files.first().map(|(p, _)| p.clone()));
                        this.gh.active_pr_diff_files = files;
                        this.gh
                            .gh_selected_pr_comments
                            .retain(|(n, _)| *n != pr_number);
                        this.gh.gh_selected_pr_comments.push((pr_number, comments));
                        cx.notify();
                    });
                }
                Ok(Ok(Err(err))) => {
                    let _ = this.update(cx, |this, cx| {
                        // Preserve any previously loaded diff snapshot on refresh failure (Codex 26.1123).
                        this.gh.gh_error = if this.gh.active_pr_diff_number == Some(pr_number)
                            && !this.gh.active_pr_diff_files.is_empty()
                        {
                            if this.language == Language::Chinese {
                                format!("加载 PR / MR 变更与评论失败（已保留上一版快照）：{err}")
                            } else {
                                format!(
                                    "Failed to load PR/MR changes and comments (kept previous snapshot): {err}"
                                )
                            }
                        } else {
                            err.to_string()
                        };
                        cx.notify();
                    });
                }
                _ => {}
            }
        })
        .detach();
        cx.notify();
    }

    fn code_review_pr_summary(&self, pr_number: u64) -> Option<GhPrSummary> {
        self.gh
            .gh_prs
            .iter()
            .chain(self.gh.gh_review_requested_prs.iter())
            .chain(self.gh.gitlab_mrs.iter())
            .find(|p| p.number == pr_number)
            .cloned()
            .or_else(|| {
                if let Some(entry) = self
                    .preferences
                    .pinned_prs
                    .iter()
                    .find(|p| p.number == pr_number)
                    .or_else(|| {
                        self.preferences
                            .recent_reviewed_prs
                            .iter()
                            .find(|p| p.number == pr_number)
                    })
                {
                    return Some(GhPrSummary {
                        number: entry.number,
                        title: entry.title.clone(),
                        author: "cached".into(),
                        head_ref: entry.head_ref.clone(),
                        base_ref: entry.base_ref.clone(),
                        state: "OPEN".into(),
                        is_draft: false,
                        url: entry.url.clone(),
                        review_decision: String::new(),
                        checks_summary: String::new(),
                        labels: Vec::new(),
                    });
                }
                None
            })
    }

    /// Returns the exact original lines from the loaded remote diff for a
    /// 1-based line range, or empty when the snapshot cannot be trusted.
    pub(crate) fn extract_pr_diff_original_lines(
        &self,
        path: &str,
        start_line: usize,
        end_line: usize,
    ) -> Vec<String> {
        if path.is_empty() || start_line == 0 || end_line < start_line {
            return Vec::new();
        }
        let Some((_, patch)) = self
            .gh
            .active_pr_diff_files
            .iter()
            .find(|(candidate, _)| candidate == path)
        else {
            return Vec::new();
        };
        let expected_len = end_line - start_line + 1;
        let mut hits: Vec<(usize, String)> = Vec::new();
        for hunk in crate::review::parse_unified_diff(patch) {
            for line in hunk.lines {
                if let Some(new_line) = line.new_line {
                    if new_line >= start_line && new_line <= end_line {
                        hits.push((new_line, line.text));
                    }
                }
            }
        }
        hits.sort_by_key(|(line, _)| *line);
        if hits.len() != expected_len {
            return Vec::new();
        }
        if hits
            .iter()
            .enumerate()
            .any(|(idx, (line, _))| *line != start_line + idx)
        {
            return Vec::new();
        }
        hits.into_iter().map(|(_, text)| text).collect()
    }

    pub(crate) fn start_code_review_ai_analysis_action(
        &mut self,
        pr_number: u64,
        include_ci_logs: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gh.cr_ai_loading {
            return;
        }
        let Some(pr) = self.code_review_pr_summary(pr_number) else {
            self.gh.gh_error = self
                .tr(
                    "未找到该 PR / MR 的当前条目，请刷新后重试。",
                    "The selected PR / MR is no longer available; refresh and try again.",
                )
                .to_string();
            cx.notify();
            return;
        };
        let host = self.gh.code_review_host;
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let win = window.window_handle();
        self.gh.cr_ai_loading = true;
        self.gh.gh_error.clear();
        let branch = pr.head_ref.clone();
        let worker = self.runtime.spawn(async move {
            tokio::task::spawn_blocking(move || -> anyhow::Result<CodeReviewAiContext> {
                let (files, comments, revision) = match host {
                    CodeReviewHost::GitHub => {
                        let raw = github::fetch_pr_diff(&ws, pr_number, &proxy)?;
                        let files = github::split_unified_diff_by_file(&raw);
                        let comments =
                            github::fetch_pr_review_comments(&ws, pr_number, &proxy)?;
                        let revision = github::fetch_pr_head_sha(&ws, pr_number, &proxy)?;
                        (files, comments, revision)
                    }
                    CodeReviewHost::GitLab => {
                        let raw = github::fetch_gitlab_mr_diff(&ws, pr_number, &proxy)?;
                        let files = github::split_unified_diff_by_file(&raw);
                        let comments = github::fetch_gitlab_mr_notes(&ws, pr_number, &proxy)?;
                        let revision = github::fetch_gitlab_mr_head_sha(&ws, pr_number, &proxy)?;
                        (files, comments, revision)
                    }
                };
                let mut ci_logs = String::new();
                let mut ci_note = None;
                if include_ci_logs {
                    if host.supports_ci_logs() {
                        let logs = github::fetch_failed_ci_logs(&ws, &branch, &proxy)?;
                        if logs.trim().is_empty() {
                            ci_note = Some(
                                "No failed workflow run logs were returned by the CLI.".to_string(),
                            );
                        } else {
                            ci_logs = logs.chars().take(12_000).collect();
                        }
                    } else {
                        ci_note = Some(
                            "GitLab pipeline failure logs are not fetched by this build; inspect the MR pipeline page and use the diff/comment context below."
                                .to_string(),
                        );
                    }
                }
                let changed_list = files
                    .iter()
                    .take(50)
                    .map(|(path, _)| path.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                let diff_snippet: String = files
                    .iter()
                    .map(|(path, patch)| format!("--- {path} ---\n{patch}"))
                    .collect::<String>()
                    .chars()
                    .take(16_000)
                    .collect();
                let comments_block = comments
                    .iter()
                    .take(20)
                    .map(|c| {
                        let loc = match c.line {
                            Some(line) => format!("{}:L{line}", c.path),
                            None => c.path.clone(),
                        };
                        format!("- `{loc}` (@{}): {}", c.author, c.body)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok(CodeReviewAiContext {
                    changed_list,
                    diff_snippet,
                    comments_block,
                    comments_count: comments.len(),
                    ci_logs,
                    ci_note,
                    revision,
                    file_count: files.len(),
                })
            })
            .await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.gh.cr_ai_loading = false;
                    match res {
                        Ok(Ok(Ok(ctx_data))) => {
                            let prefix = host.item_prefix();
                            let item = format!("{prefix}{pr_number}");
                            let zh = this.language == Language::Chinese;
                            let mut prompt = String::new();
                            if include_ci_logs {
                                if zh {
                                    prompt.push_str(&format!(
                                        "请分析 {item}（{}，分支 `{}`）失败的 CI 流水线，定位根因并给出最小修复方案。\n",
                                        pr.title, pr.head_ref
                                    ));
                                    prompt.push_str("请先检查当前工作区代码与本地测试；如需修改代码，请说明计划并在本地验证。未经我确认，不要向远程推送、合并或提交评论。\n");
                                } else {
                                    prompt.push_str(&format!(
                                        "Analyze the failing CI checks for {item} ({}, branch `{}`), identify the root cause, and propose a minimal fix.\n",
                                        pr.title, pr.head_ref
                                    ));
                                    prompt.push_str("Inspect the current workspace code and run local tests first. Explain the plan and verify locally before changing code; do not push, merge, or post comments remotely without my confirmation.\n");
                                }
                            } else if zh {
                                prompt.push_str(&format!(
                                    "请对 {item}（{}）进行深度代码评审，聚焦正确性、回归风险、可维护性与测试缺口。\n",
                                    pr.title
                                ));
                                prompt.push_str("请结合当前工作区代码核验变更；如需修改代码，请说明计划并在本地验证。未经我确认，不要向远程推送、合并或提交评论。\n");
                            } else {
                                prompt.push_str(&format!(
                                    "Perform a thorough code review of {item} ({}), focusing on correctness, regression risk, maintainability, and test coverage.\n",
                                    pr.title
                                ));
                                prompt.push_str("Verify findings against the current workspace code. Explain the plan and verify locally before changing code; do not push, merge, or post comments remotely without my confirmation.\n");
                            }
                            prompt.push_str(&format!(
                                "\nBranch: {} -> {}   Revision: {}\nURL: {}\nChecks: {}\n",
                                pr.head_ref,
                                pr.base_ref,
                                ctx_data.revision,
                                pr.url,
                                if pr.checks_summary.is_empty() {
                                    "unknown"
                                } else {
                                    &pr.checks_summary
                                }
                            ));
                            prompt.push_str(&format!(
                                "\nChanged files ({})：

{}\n",
                                ctx_data.file_count, ctx_data.changed_list
                            ));
                            if ctx_data.comments_count > 0 {
                                prompt.push_str(&format!(
                                    "\nReview comments ({} total, first 20):

{}\n",
                                    ctx_data.comments_count, ctx_data.comments_block
                                ));
                            }
                            if let Some(note) = ctx_data.ci_note.as_deref() {
                                prompt.push_str(&format!("\nCI log note: {note}\n"));
                            }
                            if !ctx_data.ci_logs.trim().is_empty() {
                                prompt.push_str("\nFailed CI logs:\n```text\n");
                                prompt.push_str(ctx_data.ci_logs.trim());
                                prompt.push_str("\n```\n");
                            }
                            prompt.push_str("\nDiff excerpt:\n```diff\n");
                            prompt.push_str(&ctx_data.diff_snippet);
                            prompt.push_str("\n```\n");
                            this.sidebar.selected_nav = "chat";
                            this.prefill_composer_draft(prompt, window, cx);
                            this.status_message = if zh {
                                format!("已收集 PR / MR 上下文并填入对话框（{} 个文件）", ctx_data.file_count)
                            } else {
                                format!(
                                    "Loaded PR/MR context into composer ({} file(s))",
                                    ctx_data.file_count
                                )
                            };
                        }
                        Ok(Ok(Err(err))) => {
                            this.gh.gh_error = if this.language == Language::Chinese {
                                format!("收集 PR / MR 上下文失败：{err:#}")
                            } else {
                                format!("Failed to collect PR/MR context: {err:#}")
                            };
                        }
                        Ok(Err(err)) => {
                            this.gh.gh_error = format!("Task error: {err}");
                        }
                        Err(err) => {
                            this.gh.gh_error = format!("Task error: {err}");
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn pr_comment_draft_key(
        host: CodeReviewHost,
        ws_key: &str,
        pr_num: u64,
        path: &str,
        line: usize,
    ) -> String {
        let h = match host {
            CodeReviewHost::GitHub => "gh",
            CodeReviewHost::GitLab => "gl",
        };
        format!("{h}:{}:{pr_num}:{}:{line}", ws_key.trim(), path.trim())
    }

    pub(crate) fn open_cr_inline_line_comment_action(
        &mut self,
        pr_num: u64,
        path: String,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gh.cr_inline_comment_target.as_ref() == Some(&(path.clone(), line)) {
            self.sync_cr_inline_comment_draft_action(pr_num, cx);
            self.gh.cr_inline_comment_target = None;
            cx.notify();
            return;
        }
        self.sync_cr_inline_comment_draft_action(pr_num, cx);
        let ws_key = self.workspace_dir.to_string_lossy().into_owned();
        let key =
            Self::pr_comment_draft_key(self.gh.code_review_host, &ws_key, pr_num, &path, line);
        let saved = self
            .preferences
            .pr_comment_drafts
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let input = match self.gh.cr_inline_comment_input.clone() {
            Some(inp) => inp,
            None => {
                let created = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(
                        "输入行内评审评论（自动保存草稿，支持 ```suggestion 建议块）...",
                    )
                });
                self.gh.cr_inline_comment_input = Some(created.clone());
                created
            }
        };
        input.update(cx, |inp, cx| {
            inp.set_value(saved, window, cx);
            inp.focus(window, cx);
        });
        self.gh.cr_inline_comment_target = Some((path, line));
        cx.notify();
    }

    pub(crate) fn sync_cr_inline_comment_draft_action(
        &mut self,
        pr_num: u64,
        cx: &mut Context<Self>,
    ) {
        let Some((ref path, line)) = self.gh.cr_inline_comment_target else {
            return;
        };
        let Some(ref input) = self.gh.cr_inline_comment_input else {
            return;
        };
        let body = input.read(cx).value().trim().to_string();
        let ws_key = self.workspace_dir.to_string_lossy().into_owned();
        let key = Self::pr_comment_draft_key(self.gh.code_review_host, &ws_key, pr_num, path, line);
        if body.is_empty() {
            if self.preferences.pr_comment_drafts.remove(&key).is_some() {
                self.persist_active_session();
            }
        } else {
            self.preferences.pr_comment_drafts.insert(key, body);
            self.persist_active_session();
        }
    }

    pub(crate) fn submit_cr_inline_line_comment_action(
        &mut self,
        pr_num: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, line)) = self.gh.cr_inline_comment_target.clone() else {
            return;
        };
        let Some(input) = self.gh.cr_inline_comment_input.clone() else {
            return;
        };
        let body = input.read(cx).value().trim().to_string();
        if body.is_empty() {
            return;
        }
        let host = self.gh.code_review_host;
        let ws = self.active_workspace_dir();
        let ws_key = self.workspace_dir.to_string_lossy().into_owned();
        let draft_key = Self::pr_comment_draft_key(host, &ws_key, pr_num, &path, line);
        let proxy = self.preferences.proxy.clone();
        let path_bg = path.clone();
        let body_bg = body.clone();
        let win = window.window_handle();
        let worker = self.runtime.spawn_blocking(move || match host {
            CodeReviewHost::GitHub => {
                github::post_pr_inline_line_comment(&ws, pr_num, &path_bg, line, &body_bg, &proxy)
            }
            CodeReviewHost::GitLab => {
                github::submit_gitlab_mr_line_note(&ws, pr_num, &path_bg, line, &body_bg, &proxy)
            }
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = cx.update_window(win, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Ok(_)) => {
                            this.preferences.pr_comment_drafts.remove(&draft_key);
                            this.persist_active_session();
                            input.update(cx, |inp, cx| inp.clean(window, cx));
                            this.gh.cr_inline_comment_target = None;
                            this.status_message = if host.supports_native_inline_comments() {
                                if this.language == Language::Chinese {
                                    format!("已提交行内评论 ({path}:{line})")
                                } else {
                                    format!("Posted inline comment on {path}:{line}")
                                }
                            } else if this.language == Language::Chinese {
                                format!(
                                    "已提交 GitLab 普通评论（附带 {path}:{line} 引用；GitLab 不支持原生行内评论）"
                                )
                            } else {
                                format!(
                                    "Posted a regular GitLab note referencing {path}:{line} (GitLab has no native inline review comments here)"
                                )
                            };
                            this.select_code_review_pr_action(pr_num, cx);
                        }
                        Ok(Err(err)) => {
                            this.gh.gh_error = format!("Comment failed: {err:#}");
                        }
                        Err(err) => {
                            this.gh.gh_error = format!("Task error: {err}");
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(crate) fn toggle_cr_label_popover_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.gh.cr_label_popover_open = !self.gh.cr_label_popover_open;
        if self.gh.cr_label_popover_open {
            let input = match self.gh.cr_label_filter_input.clone() {
                Some(inp) => inp,
                None => {
                    let created = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("搜索或输入新标签名 / Filter or add label...")
                    });
                    self.gh.cr_label_filter_input = Some(created.clone());
                    created
                }
            };
            input.update(cx, |inp, cx| inp.focus(window, cx));
            if self.gh.code_review_host == CodeReviewHost::GitHub && self.gh.gh_labels.is_empty() {
                let ws = self.active_workspace_dir();
                let proxy = self.preferences.proxy.clone();
                let worker = self
                    .runtime
                    .spawn_blocking(move || github::list_repo_labels(&ws, &proxy));
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(lbls)) = worker.await {
                        let _ = this.update(cx, |this, cx| {
                            this.gh.gh_labels = lbls;
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_cr_pr_label_action(
        &mut self,
        pr_num: u64,
        label: String,
        cx: &mut Context<Self>,
    ) {
        let clean = label.trim().to_string();
        if clean.is_empty() {
            return;
        }
        let host = self.gh.code_review_host;
        let has_label = {
            let list = match host {
                CodeReviewHost::GitHub => &self.gh.gh_prs,
                CodeReviewHost::GitLab => &self.gh.gitlab_mrs,
            };
            list.iter()
                .find(|p| p.number == pr_num)
                .or_else(|| {
                    self.gh
                        .gh_review_requested_prs
                        .iter()
                        .find(|p| p.number == pr_num)
                })
                .is_some_and(|p| p.labels.iter().any(|l| l.eq_ignore_ascii_case(&clean)))
        };
        let add = !has_label;
        for list in [
            &mut self.gh.gh_prs,
            &mut self.gh.gh_review_requested_prs,
            &mut self.gh.gitlab_mrs,
        ] {
            if let Some(pr) = list.iter_mut().find(|p| p.number == pr_num) {
                if add {
                    if !pr.labels.iter().any(|l| l.eq_ignore_ascii_case(&clean)) {
                        pr.labels.push(clean.clone());
                    }
                } else {
                    pr.labels.retain(|l| !l.eq_ignore_ascii_case(&clean));
                }
            }
        }
        let ws = self.active_workspace_dir();
        let proxy = self.preferences.proxy.clone();
        let lbl_bg = clean.clone();
        let clean_rollback = clean.clone();
        let worker = self.runtime.spawn_blocking(move || match host {
            CodeReviewHost::GitHub => {
                if add {
                    github::edit_pr_metadata(&ws, pr_num, &[lbl_bg], &[], &[], &proxy)
                } else {
                    github::remove_pr_label(&ws, pr_num, &lbl_bg, &proxy)
                }
            }
            CodeReviewHost::GitLab => {
                github::toggle_gitlab_mr_label(&ws, pr_num, &lbl_bg, add, &proxy)
            }
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(_)) => {
                        let item = format!("{}{pr_num}", host.item_prefix());
                        this.status_message = if add {
                            format!("Added label `{clean}` to {item}")
                        } else {
                            format!("Removed label `{clean}` from {item}")
                        };
                    }
                    Ok(Err(err)) => {
                        for list in [
                            &mut this.gh.gh_prs,
                            &mut this.gh.gh_review_requested_prs,
                            &mut this.gh.gitlab_mrs,
                        ] {
                            if let Some(pr) = list.iter_mut().find(|p| p.number == pr_num) {
                                if add {
                                    pr.labels
                                        .retain(|l| !l.eq_ignore_ascii_case(&clean_rollback));
                                } else if !pr
                                    .labels
                                    .iter()
                                    .any(|l| l.eq_ignore_ascii_case(&clean_rollback))
                                {
                                    pr.labels.push(clean_rollback.clone());
                                }
                            }
                        }
                        this.gh.gh_error = format!("Label update failed: {err:#}");
                    }
                    Err(err) => this.gh.gh_error = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn toggle_pin_pr_item_action(&mut self, pr: &GhPrSummary, cx: &mut Context<Self>) {
        let ws_key = self.workspace_dir.to_string_lossy().into_owned();
        if let Some(pos) = self
            .preferences
            .pinned_prs
            .iter()
            .position(|p| p.workspace_key == ws_key && p.number == pr.number)
        {
            self.preferences.pinned_prs.remove(pos);
        } else {
            self.preferences.pinned_prs.insert(
                0,
                desktop_state::RecentReviewedPr {
                    workspace_key: ws_key,
                    number: pr.number,
                    title: pr.title.clone(),
                    head_ref: pr.head_ref.clone(),
                    base_ref: pr.base_ref.clone(),
                    url: pr.url.clone(),
                    visited_at: desktop_state::now(),
                },
            );
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn toggle_pr_file_viewed_action(&mut self, rev_key: String, cx: &mut Context<Self>) {
        if !self.preferences.viewed_pr_files.remove(&rev_key) {
            self.preferences.viewed_pr_files.insert(rev_key);
        }
        self.persist_active_session();
        cx.notify();
    }

    // ========================================================================
    // SUMMARY TAB & INLINE MEMORY / DRAFT ACTIONS
    // ========================================================================

    pub(crate) fn inline_toggle_memory_pin_action(
        &mut self,
        memory_id: &str,
        cx: &mut Context<Self>,
    ) {
        if cnx_runtime::toggle_memory_pin(&mut self.sync_remote.local_memories, memory_id).is_some()
        {
            let _ = cnx_runtime::save_memories(
                &cnx_runtime::default_memory_store_path(),
                &self.sync_remote.local_memories,
            );
            cx.notify();
        }
    }

    pub(crate) fn inline_toggle_memory_scope_action(
        &mut self,
        memory_id: &str,
        cx: &mut Context<Self>,
    ) {
        let ws_key = self.workspace_dir.to_string_lossy().into_owned();
        if cnx_runtime::toggle_memory_scope(
            &mut self.sync_remote.local_memories,
            memory_id,
            &ws_key,
        )
        .is_some()
        {
            let _ = cnx_runtime::save_memories(
                &cnx_runtime::default_memory_store_path(),
                &self.sync_remote.local_memories,
            );
            cx.notify();
        }
    }

    pub(crate) fn inline_delete_memory_action(&mut self, memory_id: &str, cx: &mut Context<Self>) {
        let before = self.sync_remote.local_memories.len();
        self.sync_remote
            .local_memories
            .retain(|m| m.id != memory_id);
        if self.sync_remote.local_memories.len() != before {
            let _ = cnx_runtime::save_memories(
                &cnx_runtime::default_memory_store_path(),
                &self.sync_remote.local_memories,
            );
            cx.notify();
        }
    }

    pub(crate) fn save_summary_comment_draft_action(&mut self, cx: &mut Context<Self>) {
        let val = self
            .overlay_ui
            .summary_draft_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if val.is_empty() {
            self.preferences
                .summary_comment_drafts
                .remove(&self.session.id);
        } else {
            self.preferences
                .summary_comment_drafts
                .insert(self.session.id.clone(), val);
        }
        self.persist_active_session();
        self.status_message = self.tr("已保存评审草稿", "Saved review draft").into();
        cx.notify();
    }

    pub(crate) fn promote_summary_draft_to_composer_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let val = self
            .overlay_ui
            .summary_draft_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if val.is_empty() {
            return;
        }
        self.preferences
            .summary_comment_drafts
            .remove(&self.session.id);
        self.overlay_ui
            .summary_draft_input
            .update(cx, |inp, cx| inp.clean(window, cx));
        self.persist_active_session();
        self.prefill_composer_draft(val, window, cx);
    }

    // ========================================================================
    // PURE-GPUI BROWSER CANVAS (`TAKE OVER / RETURN CONTROL` & DOWNLOAD DIR)
    // ========================================================================

    pub(crate) fn toggle_browser_takeover_action(&mut self, cx: &mut Context<Self>) {
        let active = self.native_ui.browser_canvas.toggle_takeover();
        if active {
            self.overlay_ui.preview_mode = PreviewInteractionMode::Interact;
            self.dev_preview.dev_server_notice = self
                .tr(
                    "已进入人工接管模式：代理浏览器调用已暂停，您可直接在画布上点击和输入；完成后点击「交还控制」。",
                    "Manual takeover active: agent browser calls are paused while you interact directly. Click Return control when done.",
                )
                .into();
        } else {
            self.dev_preview.dev_server_notice = self
                .tr(
                    "已将浏览器控制权交还给 Codex 代理。",
                    "Returned browser control to Codex agent.",
                )
                .into();
        }
        cx.notify();
    }

    pub(crate) fn choose_browser_download_dir_action(&mut self, cx: &mut Context<Self>) {
        let default_dl = self
            .preferences
            .browser_download_dir
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.workspace_dir.join("downloads"));
        let _ = std::fs::create_dir_all(&default_dl);
        let dl_str = default_dl.to_string_lossy().into_owned();
        self.preferences.browser_download_dir = Some(dl_str.clone());
        self.native_ui
            .browser_canvas
            .set_download_dir(Some(default_dl));
        self.persist_active_session();
        self.dev_preview.dev_server_notice = if self.language == Language::Chinese {
            format!("已锁定浏览器下载目录：{dl_str}")
        } else {
            format!("Remembered browser download directory: {dl_str}")
        };
        cx.notify();
    }

    pub(crate) fn current_preview_target_url(&self, cx: &Context<Self>) -> String {
        let from_input = self
            .dev_preview
            .inputs
            .as_ref()
            .map(|d| d.preview_url_input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if !from_input.is_empty() {
            return from_input;
        }
        let from_canvas = self.native_ui.browser_canvas.active_url();
        if !from_canvas.trim().is_empty() {
            return from_canvas;
        }
        self.dev_preview
            .dev_server
            .snapshot()
            .detected_url
            .unwrap_or_else(|| "http://127.0.0.1:3000".into())
    }

    pub(crate) fn cycle_browser_site_download_policy_action(&mut self, cx: &mut Context<Self>) {
        let url = self.current_preview_target_url(cx);
        let Some(origin) = cnx_runtime::extract_browser_site_origin(&url) else {
            return;
        };
        let current = self
            .preferences
            .browser_site_download_policies
            .get(&origin)
            .copied()
            .unwrap_or(cnx_runtime::BrowserSiteDownloadPolicy::Ask);
        let next = current.next();
        if next == cnx_runtime::BrowserSiteDownloadPolicy::Ask {
            self.preferences
                .browser_site_download_policies
                .remove(&origin);
        } else {
            self.preferences
                .browser_site_download_policies
                .insert(origin.clone(), next);
        }
        let _ = cnx_runtime::set_single_browser_site_download_policy(&origin, next);
        self.persist_active_session();
        let (zh, en) = next.label_zh_en();
        self.dev_preview.dev_server_notice = if self.language == Language::Chinese {
            format!("站点 `{origin}` 下载策略已设为：{zh}")
        } else {
            format!("Site `{origin}` download policy: {en}")
        };
        cx.notify();
    }

    pub(crate) fn capture_cdp_preview_silent_action(&mut self, cx: &mut Context<Self>) {
        if self.dev_preview.preview_cdp_busy {
            return;
        }
        let url = self.current_preview_target_url(cx);
        let viewport = self.dev_preview.preview_viewport;
        let cdp_ep =
            Some(self.preferences.browser_cdp_url.trim().to_string()).filter(|s| !s.is_empty());
        self.dev_preview.preview_cdp_busy = true;
        let worker = self.runtime.spawn(async move {
            cnx_runtime::capture_cdp_preview(&url, viewport, cdp_ep.as_deref()).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.dev_preview.preview_cdp_busy = false;
                if let Ok(Ok(cap)) = res {
                    this.dev_preview.preview_snapshot_image =
                        Self::decode_preview_image("cdp-live-stream.png", cap.png_bytes.clone());
                    this.dev_preview.preview_snapshot_bytes = Some(cap.png_bytes);
                    this.dev_preview.preview_console_errors = cap.console_errors;
                    this.dev_preview.preview_failed_requests = cap.failed_requests;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn handle_browser_canvas_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.overlay_ui.preview_mode != PreviewInteractionMode::Interact {
            return;
        }
        let ks = &event.keystroke;
        let Some(cdp_key) = crate::interactions::parity_v12_actions::map_gpui_key_to_cdp_key(ks)
        else {
            return;
        };
        let modifiers =
            crate::interactions::parity_v12_actions::cdp_modifiers_bitmask(&ks.modifiers);
        self.preview_cdp_interact_action(
            cnx_runtime::CdpInteractionKind::KeyEvent {
                event_type: "rawKeyDown".into(),
                key: cdp_key,
                modifiers,
            },
            cx,
        );
    }

    // ========================================================================
    // NATIVE `RECORD & REPLAY` SKILL BUILDER (`LiveSkillRecorder`)
    // ========================================================================

    pub(crate) fn toggle_live_skill_recording_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.native_ui.live_skill_recorder.is_recording() {
            let hint = self
                .skill_prompt
                .inputs
                .as_ref()
                .map(|i| {
                    i.skill_record_name_input
                        .read(cx)
                        .value()
                        .trim()
                        .to_string()
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Recorded Desktop Workflow".to_string());
            self.native_ui.live_skill_recorder.start(&hint);
            self.skill_prompt.skill_record_notice = self
                .tr(
                    "● 正在后台非侵入式录制桌面窗口与焦点上下文（不抢占鼠标焦点）… 点击顶部停止胶囊即可生成 SKILL.md",
                    "● Passively recording window & Accessibility focus without stealing cursor... Click Stop to generate SKILL.md.",
                )
                .into();
            cx.notify();
            return;
        }

        let desc_hint = self
            .skill_prompt
            .inputs
            .as_ref()
            .map(|i| {
                i.skill_record_desc_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_string()
            })
            .unwrap_or_default();
        let (slug, markdown, step_count) = self
            .native_ui
            .live_skill_recorder
            .stop_and_synthesize_markdown(&desc_hint);

        let skills_root = desktop_state::state_root().join("skills").join(&slug);
        let _ = std::fs::create_dir_all(&skills_root);
        let skill_file = skills_root.join("SKILL.md");
        let _ = std::fs::write(&skill_file, &markdown);
        *self.caches.disk_skills_cache.borrow_mut() = None;

        self.ensure_skill_prompt_inputs(window, cx);
        if let Some(ref inputs) = self.skill_prompt.inputs {
            inputs
                .skill_slug_input
                .update(cx, |i, cx| i.set_value(slug.clone(), window, cx));
            inputs
                .skill_body_input
                .update(cx, |i, cx| i.set_value(markdown, window, cx));
        }
        self.settings_ui.show_settings = false;
        self.sidebar.selected_nav = "skills";
        self.skill_prompt.skill_editing_path = Some(skill_file.clone());
        self.skill_prompt.skill_editor_open = true;
        self.skill_prompt.skill_record_notice = if self.language == Language::Chinese {
            format!(
                "已录制 {step_count} 个桌面步骤并脱敏生成技能 `{slug}` ({})",
                skill_file.display()
            )
        } else {
            format!(
                "Captured {step_count} steps and generated redacted skill `{slug}` ({})",
                skill_file.display()
            )
        };
        cx.notify();
    }

    // ========================================================================
    // SELF-SCHEDULED THREAD-REUSING AUTOMATIONS & COMPOSER PREDICTIONS
    // ========================================================================

    pub(crate) fn ingest_agent_scheduled_followups(&mut self, cx: &mut Context<Self>) {
        let drained = cnx_runtime::drain_scheduled_followups();
        if drained.is_empty() {
            return;
        }
        let now_ts = desktop_state::now();
        let ws_str = self.workspace_dir.to_string_lossy().into_owned();
        let active_sid = self.session.id.clone();

        for req in drained {
            let (schedule_kind, cron_expr) = match req.cron_expr {
                Some(ref c) if !c.trim().is_empty() => (
                    desktop_state::AutomationScheduleKind::Cron,
                    c.trim().to_string(),
                ),
                _ => (
                    desktop_state::AutomationScheduleKind::Interval,
                    "0 9 * * *".to_string(),
                ),
            };
            let mins = req.delay_minutes.clamp(1, 10_080);
            let mut job = desktop_state::Automation {
                id: desktop_state::new_id(),
                name: if req.recurring {
                    req.title
                } else {
                    format!("[Follow-up] {}", req.title)
                },
                prompt: req.prompt,
                minutes: mins,
                enabled: true,
                next_run: 0,
                schedule_kind,
                cron_expr,
                use_worktree: req.use_worktree,
                reuse_thread: req.reuse_current_thread,
                reuse_thread_id: req.reuse_current_thread.then(|| active_sid.clone()),
                workspace_dir: Some(ws_str.clone()),
                ..Default::default()
            };
            job.next_run = job.next_run_after(now_ts);
            self.auto_state.automations.push(job);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn refresh_post_turn_composer_prediction(&mut self, session_id: &str) {
        if !self.preferences.composer_predictions_enabled || self.session.id != session_id {
            return;
        }
        let last_assistant = self
            .session
            .messages
            .iter()
            .rev()
            .find(|m| m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty())
            .map(|m| m.content.as_str())
            .unwrap_or("");
        let diag_count = if !self.ws_ops.problems_diagnostics.is_empty() {
            self.ws_ops.problems_diagnostics.len()
        } else {
            self.ws_ops.lsp_diagnostics.len()
        };
        let is_zh = self.language == Language::Chinese;
        let dirty = self.review.files.len();
        let lower = last_assistant.to_ascii_lowercase();
        let next_pred = if diag_count > 0 {
            Some(if is_zh {
                "检查并修复当前工作区剩余的编译/LSP 诊断告警".to_string()
            } else {
                "Inspect and fix the remaining compiler/LSP diagnostics".to_string()
            })
        } else if dirty > 0
            && (lower.contains("updated")
                || lower.contains("implemented")
                || last_assistant.contains("已")
                || last_assistant.contains("完成"))
        {
            Some(if is_zh {
                "运行相关单元测试并审查当前 Git 变更边界情况".to_string()
            } else {
                "Run the relevant unit tests and review the Git diff for edge cases".to_string()
            })
        } else if dirty > 0 {
            Some(if is_zh {
                "总结当前工作区变更并拟定简洁的 Git 提交说明".to_string()
            } else {
                "Summarize the current changes and draft a concise commit message".to_string()
            })
        } else {
            None
        };
        self.overlay_ui.composer_prediction = next_pred;
    }
}
