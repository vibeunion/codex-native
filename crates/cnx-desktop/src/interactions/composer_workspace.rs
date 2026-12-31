use super::*;

const MAX_IMAGE_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;
const MAX_EXTERNAL_TEXT_READ_BYTES: u64 = 128 * 1024;
const MAX_EXTERNAL_TEXT_CHARS: usize = 24_000;
const MAX_DIRECTORY_ATTACHMENT_FILES: usize = 64;
const MAX_DIRECTORY_ATTACHMENT_DEPTH: usize = 16;
const IGNORED_DIRECTORY_NAMES: &[&str] = &[".git", ".hg", ".svn", "node_modules", "target"];
const IGNORED_ATTACHMENT_FILE_NAMES: &[&str] = &[".DS_Store", "Thumbs.db"];
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "avi", "mkv", "webm", "wmv", "flv", "m4v", "3gp", "mpeg", "mpg", "ts", "rmvb",
    "rm", "mts", "m2ts", "vob", "ogv",
];

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ClassifiedAttachment {
    Image {
        bytes: Vec<u8>,
        fmt: String,
    },
    WorkspaceFile(String),
    ExternalTextChip {
        display_name: String,
        content: String,
    },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AttachmentBatch {
    pub(crate) items: Vec<ClassifiedAttachment>,
    pub(crate) skipped_folder_entries: usize,
    pub(crate) skipped_oversized_images: usize,
    pub(crate) skipped_unsupported: usize,
    pub(crate) skipped_video_files: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct AttachmentDropPreview {
    pub(crate) supported: usize,
    pub(crate) videos: usize,
    pub(crate) unsupported: usize,
    pub(crate) oversized_images: usize,
}

impl AttachmentDropPreview {
    pub(crate) fn is_acceptable(&self) -> bool {
        self.supported > 0
    }
}

pub(crate) fn try_wrap_selection_with_pasted_url(
    current: &str,
    selection: std::ops::Range<usize>,
    pasted: &str,
) -> Option<(String, usize)> {
    let url = pasted.trim();
    if url.is_empty()
        || url.chars().any(char::is_whitespace)
        || !(url.starts_with("http://") || url.starts_with("https://"))
        || url.len() <= 8
    {
        return None;
    }
    if selection.start >= selection.end
        || selection.end > current.len()
        || !current.is_char_boundary(selection.start)
        || !current.is_char_boundary(selection.end)
    {
        return None;
    }
    let selected = &current[selection.clone()];
    let sel_trimmed = selected.trim();
    if sel_trimmed.is_empty()
        || selected.contains('\n')
        || selected.contains('\r')
        || sel_trimmed.starts_with("http://")
        || sel_trimmed.starts_with("https://")
    {
        return None;
    }
    if selection.start > selection.end
        || selection.end > current.len()
        || !current.is_char_boundary(selection.start)
        || !current.is_char_boundary(selection.end)
    {
        return None;
    }
    let replacement = format!("[{selected}]({url})");
    let cursor = selection.start + replacement.len();
    let mut out = String::with_capacity(current.len() - selection.len() + replacement.len());
    out.push_str(&current[..selection.start]);
    out.push_str(&replacement);
    out.push_str(&current[selection.end..]);
    Some((out, cursor))
}

fn classify_file_entry(
    canonical_ws: Option<&PathBuf>,
    path: &std::path::Path,
    display_name: String,
    batch: &mut AttachmentBatch,
) {
    let Ok(meta) = fs::metadata(path) else {
        batch.skipped_unsupported += 1;
        return;
    };
    if !meta.is_file() {
        batch.skipped_unsupported += 1;
        return;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tiff" | "tif"
    ) {
        if meta.len() > MAX_IMAGE_ATTACHMENT_BYTES {
            batch.skipped_oversized_images += 1;
            return;
        }
        if let Ok(bytes) =
            crate::execution::read_file_bytes_bounded(path, MAX_IMAGE_ATTACHMENT_BYTES as usize)
        {
            if !bytes.is_empty() {
                let fmt = if ext == "jpg" {
                    "jpeg".to_string()
                } else {
                    ext
                };
                batch.items.push(ClassifiedAttachment::Image { bytes, fmt });
                return;
            }
        }
        batch.skipped_unsupported += 1;
        return;
    }
    if let (Some(ws_root), Ok(canon)) = (canonical_ws, fs::canonicalize(path)) {
        if let Ok(rel) = canon.strip_prefix(ws_root) {
            batch.items.push(ClassifiedAttachment::WorkspaceFile(
                rel.to_string_lossy().replace('\\', "/"),
            ));
            return;
        }
    }
    if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        batch.skipped_video_files += 1;
        return;
    }
    let extracted_office = if cnx_runtime::is_supported_office_document_path(path) {
        cnx_runtime::extract_office_document_text(path, MAX_EXTERNAL_TEXT_CHARS)
            .ok()
            .filter(|t| !t.trim().is_empty())
    } else {
        None
    };
    if let Some(office_text) = extracted_office {
        let char_count = office_text.chars().count();
        let mut content: String = office_text.chars().take(MAX_EXTERNAL_TEXT_CHARS).collect();
        if char_count > MAX_EXTERNAL_TEXT_CHARS {
            content.push_str("\n... [truncated]");
        }
        batch.items.push(ClassifiedAttachment::ExternalTextChip {
            display_name,
            content,
        });
        return;
    }
    if let Ok(file) = fs::File::open(path) {
        use std::io::Read;
        let mut buf = Vec::new();
        if file
            .take(MAX_EXTERNAL_TEXT_READ_BYTES)
            .read_to_end(&mut buf)
            .is_ok()
            && !buf.is_empty()
            && !buf.contains(&0)
        {
            let text = String::from_utf8_lossy(&buf);
            if !text.trim().is_empty() {
                let char_count = text.chars().count();
                let mut content: String = text.chars().take(MAX_EXTERNAL_TEXT_CHARS).collect();
                if char_count > MAX_EXTERNAL_TEXT_CHARS || meta.len() > MAX_EXTERNAL_TEXT_READ_BYTES
                {
                    content.push_str("\n... [truncated]");
                }
                batch.items.push(ClassifiedAttachment::ExternalTextChip {
                    display_name,
                    content,
                });
                return;
            }
        }
    }
    batch.skipped_unsupported += 1;
}

fn collect_directory_files(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    file_budget: &mut usize,
    batch: &mut AttachmentBatch,
    out: &mut Vec<(PathBuf, String)>,
) {
    if *file_budget == 0 {
        batch.skipped_folder_entries += 1;
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        batch.skipped_folder_entries += 1;
        return;
    };
    let mut entries: Vec<_> = read_dir.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    let root_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("folder");
    for entry in entries {
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        if IGNORED_ATTACHMENT_FILE_NAMES.contains(&name.as_ref()) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            batch.skipped_folder_entries += 1;
            continue;
        };
        let entry_path = entry.path();
        if file_type.is_dir() {
            if IGNORED_DIRECTORY_NAMES.contains(&name.as_ref()) {
                continue;
            }
            if depth >= MAX_DIRECTORY_ATTACHMENT_DEPTH {
                batch.skipped_folder_entries += 1;
                continue;
            }
            collect_directory_files(root, &entry_path, depth + 1, file_budget, batch, out);
        } else if file_type.is_file() {
            if *file_budget == 0 {
                batch.skipped_folder_entries += 1;
                return;
            }
            *file_budget -= 1;
            let rel = entry_path.strip_prefix(root).unwrap_or(&entry_path);
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let display_name = if rel_str.is_empty() {
                root_name.to_string()
            } else {
                format!("{root_name}/{rel_str}")
            };
            out.push((entry_path, display_name));
        } else {
            batch.skipped_unsupported += 1;
        }
    }
}

pub(crate) fn classify_attachment_paths(
    ws: &std::path::Path,
    paths: &[PathBuf],
) -> AttachmentBatch {
    let canonical_ws = fs::canonicalize(ws).ok();
    let mut batch = AttachmentBatch::default();
    let mut directory_file_budget = MAX_DIRECTORY_ATTACHMENT_FILES;
    for path in paths {
        let Ok(meta) = fs::metadata(path) else {
            batch.skipped_unsupported += 1;
            continue;
        };
        if meta.is_dir() {
            let skipped_before = batch.skipped_folder_entries;
            let mut files = Vec::new();
            collect_directory_files(
                path,
                path,
                0,
                &mut directory_file_budget,
                &mut batch,
                &mut files,
            );
            if files.is_empty() && batch.skipped_folder_entries == skipped_before {
                batch.skipped_folder_entries += 1;
            }
            for (file_path, display_name) in files {
                classify_file_entry(canonical_ws.as_ref(), &file_path, display_name, &mut batch);
            }
            continue;
        }
        if !meta.is_file() {
            batch.skipped_unsupported += 1;
            continue;
        }
        let display_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("dropped-file")
            .to_string();
        classify_file_entry(canonical_ws.as_ref(), path, display_name, &mut batch);
    }
    batch
}

pub(crate) fn preview_attachment_drop(
    ws: &std::path::Path,
    paths: &[PathBuf],
) -> AttachmentDropPreview {
    let canonical_ws = fs::canonicalize(ws).ok();
    let mut preview = AttachmentDropPreview::default();
    for path in paths {
        let Ok(meta) = fs::metadata(path) else {
            preview.unsupported += 1;
            continue;
        };
        if meta.is_dir() {
            preview.supported += 1;
            continue;
        }
        if !meta.is_file() {
            preview.unsupported += 1;
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tiff" | "tif"
        ) {
            if meta.len() > MAX_IMAGE_ATTACHMENT_BYTES {
                preview.oversized_images += 1;
            } else {
                preview.supported += 1;
            }
            continue;
        }
        if let (Some(ws_root), Ok(canon)) = (canonical_ws.as_ref(), fs::canonicalize(path)) {
            if canon.strip_prefix(ws_root).is_ok() {
                preview.supported += 1;
                continue;
            }
        }
        if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
            preview.videos += 1;
            continue;
        }
        if cnx_runtime::is_supported_office_document_path(path) {
            preview.supported += 1;
            continue;
        }
        let mut buf = [0u8; 4096];
        let readable_text = fs::File::open(path)
            .ok()
            .and_then(|mut file| {
                use std::io::Read;
                file.read(&mut buf).ok()
            })
            .is_some_and(|n| {
                n > 0
                    && !buf[..n].contains(&0)
                    && !String::from_utf8_lossy(&buf[..n]).trim().is_empty()
            });
        if readable_text {
            preview.supported += 1;
        } else {
            preview.unsupported += 1;
        }
    }
    preview
}

pub(crate) fn format_drop_preview_feedback(
    preview: &AttachmentDropPreview,
    is_zh: bool,
) -> Option<(bool, String)> {
    let total = preview.supported + preview.videos + preview.unsupported + preview.oversized_images;
    if total == 0 {
        return None;
    }
    let acceptable = preview.is_acceptable();
    let has_skipped = preview.videos + preview.unsupported + preview.oversized_images > 0;
    let msg = if acceptable {
        if !has_skipped {
            if is_zh {
                "松手添加附件".to_string()
            } else {
                "Release to attach".to_string()
            }
        } else if preview.videos > 0 && preview.unsupported == 0 && preview.oversized_images == 0 {
            if is_zh {
                "松手后添加支持的附件；暂不支持视频文件，视频会被跳过".to_string()
            } else {
                "Release to attach supported files; video files are not supported yet and will be skipped".to_string()
            }
        } else if is_zh {
            "松手后添加支持的附件；暂不支持的文件会被跳过".to_string()
        } else {
            "Release to attach supported files; unsupported files will be skipped".to_string()
        }
    } else if preview.videos > 0 && preview.unsupported == 0 && preview.oversized_images == 0 {
        if is_zh {
            "暂不支持视频文件，松手后不会添加".to_string()
        } else {
            "Video files are not supported yet; releasing will not attach them".to_string()
        }
    } else if preview.videos > 0 {
        if is_zh {
            "暂不支持视频文件及该类型文件，松手后不会添加".to_string()
        } else {
            "Video files and these file types are not supported yet; releasing will not attach them"
                .to_string()
        }
    } else if preview.oversized_images > 0 && preview.unsupported == 0 {
        if is_zh {
            "图片超过 20 MB 限制，松手后不会添加".to_string()
        } else {
            "Images exceed the 20 MB limit; releasing will not attach them".to_string()
        }
    } else if is_zh {
        "暂不支持这些文件类型，松手后不会添加".to_string()
    } else {
        "These file types are not supported yet; releasing will not add them".to_string()
    };
    Some((acceptable, msg))
}

pub(crate) fn format_attachment_feedback(
    attached: usize,
    skipped_folder_entries: usize,
    skipped_oversized: usize,
    skipped_unsupported: usize,
    skipped_video_files: usize,
    is_zh: bool,
) -> Option<String> {
    if skipped_folder_entries + skipped_oversized + skipped_unsupported + skipped_video_files == 0 {
        return None;
    }
    let mut reasons = Vec::new();
    if skipped_folder_entries > 0 {
        reasons.push(if is_zh {
            format!(
                "{skipped_folder_entries} 个文件夹条目（空文件夹、无法读取或超出单次 {MAX_DIRECTORY_ATTACHMENT_FILES} 个文件上限）"
            )
        } else {
            format!(
                "{skipped_folder_entries} folder item(s) (empty, unreadable, or exceeded the {MAX_DIRECTORY_ATTACHMENT_FILES}-file limit)"
            )
        });
    }
    if skipped_oversized > 0 {
        reasons.push(if is_zh {
            format!("{skipped_oversized} 张图片超过 20 MB 限制")
        } else {
            format!("{skipped_oversized} image(s) exceeded the 20 MB limit")
        });
    }
    if skipped_video_files > 0 {
        reasons.push(if is_zh {
            format!("视频文件暂不支持（{skipped_video_files} 个）")
        } else {
            format!("{skipped_video_files} video file(s) are not supported yet")
        });
    }
    if skipped_unsupported > 0 {
        reasons.push(if is_zh {
            format!("{skipped_unsupported} 个不支持的文件类型或空文件（支持图片、PDF/DOCX/XLSX/PPTX 及文本/代码文件）")
        } else {
            format!(
                "{skipped_unsupported} unsupported file type(s) or empty file(s) (images, PDF/DOCX/XLSX/PPTX, and text/code files are supported)"
            )
        });
    }
    let detail = reasons.join(if is_zh { "；" } else { "; " });
    Some(if attached > 0 {
        if is_zh {
            format!("已添加 {attached} 个附件，已跳过：{detail}")
        } else {
            format!("Attached {attached} item(s); skipped: {detail}")
        }
    } else if is_zh {
        format!("未添加附件：{detail}")
    } else {
        format!("No attachments added: {detail}")
    })
}

impl PiDesktopApp {
    pub(crate) fn return_to_active_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.sidebar.selected_nav != "chat" {
            self.sidebar.selected_nav = "chat";
            self.skill_prompt.skill_add_drawer_open = false;
            self.skill_prompt.skill_record_open = false;
            changed = true;
        }
        if self.settings_ui.show_settings {
            self.settings_ui.show_settings = false;
            changed = true;
        }
        if changed {
            self.notify_sidebar(cx);
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.show_settings = false;
        self.sidebar.selected_nav = "chat";
        if crate::ui_primitives::review_uses_single_column(
            crate::window_geometry::effective_viewport_size(window).width,
        ) {
            self.workflow_pane = None;
        }
        self.input_state
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn active_draft_skills(&self) -> &[String] {
        self.draft_state
            .draft_skills
            .get(&self.session.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn attach_draft_skill(
        &mut self,
        skill_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let skills = self
            .draft_state
            .draft_skills
            .entry(self.session.id.clone())
            .or_default();
        if !skills.iter().any(|existing| existing == &skill_id) {
            skills.push(skill_id);
        }
        self.persist_active_session();
        self.focus_composer(window, cx);
    }

    pub(crate) fn detach_draft_skill(&mut self, skill_id: &str, cx: &mut Context<Self>) {
        if let Some(skills) = self.draft_state.draft_skills.get_mut(&self.session.id) {
            skills.retain(|existing| existing != skill_id);
            if skills.is_empty() {
                self.draft_state.draft_skills.remove(&self.session.id);
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn ensure_workspace_files_loaded(&mut self, cx: &mut Context<Self>) {
        if self.ws_index.workspace_files_loaded || self.ws_index.workspace_files_loading {
            return;
        }
        self.ws_index.workspace_files_loading = true;
        let ws = self.workspace_dir.clone();
        let extra_roots: Vec<PathBuf> = self
            .project_overrides
            .additional_workspaces
            .iter()
            .map(PathBuf::from)
            .collect();
        let lsp_mgr = self.ws_ops.lsp_manager.clone();
        let probe = self.runtime.spawn(async move {
            let ws_scan = ws.clone();
            let (files, mut symbols) = tokio::task::spawn_blocking(move || {
                let mut files = workbench::mentions::collect_workspace_files(&ws_scan, 2000);
                let sym_slice = &files[..files.len().min(400)];
                let mut symbols = workbench::mentions::collect_workspace_symbols_from_files(
                    &ws_scan, sym_slice, 400,
                );
                for (label, extra_root) in
                    crate::review::labeled_extra_roots(&ws_scan, &extra_roots)
                {
                    let extra_files =
                        workbench::mentions::collect_workspace_files(&extra_root, 600);
                    let extra_sym_slice = &extra_files[..extra_files.len().min(120)];
                    let extra_syms = workbench::mentions::collect_workspace_symbols_from_files(
                        &extra_root,
                        extra_sym_slice,
                        120,
                    );
                    for ef in extra_files {
                        files.push(format!("[{label}]/{ef}"));
                    }
                    for mut es in extra_syms {
                        es.file_path = format!("[{label}]/{}", es.file_path);
                        symbols.push(es);
                    }
                }
                (files, symbols)
            })
            .await
            .unwrap_or_default();
            let servers = lsp_mgr
                .as_ref()
                .map(|m| m.available_servers())
                .unwrap_or_default();
            if let Some(mgr) = lsp_mgr.as_ref() {
                if let Ok(lsp_syms) = mgr.workspace_symbols("").await {
                    symbols = workbench::mentions::merge_lsp_symbols(symbols, &lsp_syms, "");
                }
            }
            (files, symbols, servers)
        });
        cx.spawn(async move |this, cx| {
            if let Ok((files, symbols, servers)) = probe.await {
                let _ = this.update(cx, |this, cx| {
                    this.ws_index.workspace_files = files;
                    this.ws_index.workspace_symbols = symbols;
                    this.ws_ops.lsp_servers = servers;
                    this.ws_index.workspace_files_loaded = true;
                    this.ws_index.workspace_files_loading = false;
                    cx.notify();
                });
            } else {
                let _ = this.update(cx, |this, _| {
                    this.ws_index.workspace_files_loading = false;
                });
            }
        })
        .detach();
    }

    pub(crate) fn active_draft_files(&self) -> &[String] {
        self.draft_state
            .draft_files
            .get(&self.session.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn attach_draft_skill_inline(&mut self, skill_id: String, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        let skills = self
            .draft_state
            .draft_skills
            .entry(self.session.id.clone())
            .or_default();
        if !skills.iter().any(|existing| existing == &skill_id) {
            skills.push(skill_id);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn attach_draft_file(&mut self, path: String, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        let files = self
            .draft_state
            .draft_files
            .entry(self.session.id.clone())
            .or_default();
        if !files.iter().any(|existing| existing == &path) {
            files.push(path);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn detach_draft_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(files) = self.draft_state.draft_files.get_mut(&self.session.id) {
            files.retain(|existing| existing != path);
            if files.is_empty() {
                self.draft_state.draft_files.remove(&self.session.id);
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub fn refresh_problems_panel(&mut self, cx: &mut Context<Self>) {
        if self.ws_ops.problems_loading {
            return;
        }
        let Some(mgr) = self.ws_ops.lsp_manager.clone() else {
            self.ws_ops.problems_notice = self
                .tr(
                    "当前工作区未初始化 LSP 管理器",
                    "LSP manager not initialized for workspace",
                )
                .into();
            cx.notify();
            return;
        };
        self.ws_ops.problems_loading = true;
        self.ws_ops.problems_notice = self
            .tr(
                "正在收集 LSP 编译/静态诊断...",
                "Collecting LSP diagnostics...",
            )
            .into();
        let is_zh = self.language == Language::Chinese;
        let worker = self
            .runtime
            .spawn(async move { mgr.diagnostics(None).await });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.problems_loading = false;
                match res {
                    Ok(Ok(diags)) => {
                        let errs = diags
                            .iter()
                            .filter(|d| d.severity.eq_ignore_ascii_case("error"))
                            .count();
                        let warns = diags
                            .iter()
                            .filter(|d| d.severity.eq_ignore_ascii_case("warning"))
                            .count();
                        this.ws_ops.problems_notice = if is_zh {
                            format!("共 {} 条诊断（{} 错误，{} 警告）", diags.len(), errs, warns)
                        } else {
                            format!(
                                "{} diagnostics ({} errors, {} warnings)",
                                diags.len(),
                                errs,
                                warns
                            )
                        };
                        this.ws_ops.problems_diagnostics = diags;
                    }
                    Ok(Err(err)) => this.ws_ops.problems_notice = format!("LSP error: {err:#}"),
                    Err(err) => this.ws_ops.problems_notice = format!("Task error: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn fix_all_problems_with_agent(&mut self, cx: &mut Context<Self>) {
        if self.ws_ops.problems_diagnostics.is_empty() || self.is_executing {
            return;
        }
        let mut lines = Vec::new();
        for d in self.ws_ops.problems_diagnostics.iter().take(25) {
            lines.push(format!(
                "- [{}] {}:{}:{}: {}",
                d.severity, d.file, d.line, d.col, d.message
            ));
        }
        let prompt = format!(
            "Please diagnose and fix the following compiler/LSP diagnostics in the workspace cleanly:\n\n{}",
            lines.join("\n")
        );
        self.submit_prompt(prompt, cx);
        cx.notify();
    }

    pub(crate) fn active_workspace_dir(&self) -> PathBuf {
        self.session.effective_workspace(&self.workspace_dir)
    }

    pub(crate) fn session_workspace_dir(&self, session_id: &str) -> PathBuf {
        self.session_ref(session_id)
            .map(|s| s.effective_workspace(&self.workspace_dir))
            .unwrap_or_else(|| self.workspace_dir.clone())
    }

    pub(crate) fn is_workspace_trusted(&self, root: &std::path::Path) -> bool {
        let now = std::time::Instant::now();
        let cached = {
            let guard = self.caches.workspace_trust_cache.borrow();
            guard
                .as_ref()
                .filter(|c| c.workspace == root && !c.report.workspace_key.is_empty())
                .map(|c| Arc::clone(&c.report))
        };
        let report = if let Some(hit) = cached {
            hit
        } else {
            let loaded = Arc::new(crate::workspace_trust::inspect_workspace_risks(root));
            *self.caches.workspace_trust_cache.borrow_mut() = Some(CachedWorkspaceTrust {
                workspace: root.to_path_buf(),
                fetched_at: now,
                refreshing: false,
                report: Arc::clone(&loaded),
            });
            loaded
        };
        !report.has_risks()
            || self
                .preferences
                .trusted_workspaces
                .contains(&report.workspace_key)
    }

    pub(crate) fn trust_active_workspace(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let key = crate::workspace_trust::canonical_workspace_key(&ws);
        self.preferences.trusted_workspaces.insert(key.clone());
        self.ws_index.dismissed_trust_workspaces.remove(&key);
        self.invalidate_workspace_trust_cache();
        self.status_message = if self.language == Language::Chinese {
            format!("已信任工作区：{}", ws.display())
        } else {
            format!("Trusted workspace: {}", ws.display())
        };
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn dismiss_workspace_trust_banner(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let key = crate::workspace_trust::canonical_workspace_key(&ws);
        self.ws_index.dismissed_trust_workspaces.insert(key);
        self.invalidate_workspace_trust_cache();
        self.status_message = self
            .tr(
                "已继续保持受限模式（跳过工作区 Hooks 与初始化脚本）",
                "Continuing in restricted mode (workspace hooks & setup scripts skipped)",
            )
            .to_string();
        cx.notify();
    }

    pub(crate) fn revoke_workspace_trust(&mut self, key: String, cx: &mut Context<Self>) {
        self.preferences.trusted_workspaces.remove(&key);
        self.ws_index.dismissed_trust_workspaces.remove(&key);
        self.invalidate_workspace_trust_cache();
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn migrate_credentials_to_keychain_action(&mut self, cx: &mut Context<Self>) {
        let store = CredentialStore::new(CredentialStore::default_path());
        match store.migrate_to_keychain() {
            Ok(level) => {
                let lbl = if self.language == Language::Chinese {
                    level.label_zh()
                } else {
                    level.label_en()
                };
                self.status_message = if self.language == Language::Chinese {
                    format!("凭据保护状态已更新：{lbl}")
                } else {
                    format!("Credential storage protection: {lbl}")
                };
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
            }
        }
        cx.notify();
    }

    pub(crate) fn run_doctor_command(&mut self, post_to_chat: bool, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let is_zh = self.language == Language::Chinese;
        let cred_status = CredentialStore::new(CredentialStore::default_path())
            .protection_status()
            .label_en()
            .to_string();
        let remote_diag = self.build_remote_doctor_input();
        self.status_message = self
            .tr(
                "正在运行环境诊断 (/doctor)...",
                "Running environment doctor (/doctor)...",
            )
            .into();
        let task = self.runtime.spawn_blocking(move || {
            cnx_runtime::doctor::run_environment_doctor_full(
                Some(&ws),
                Some(cred_status),
                Some(remote_diag),
            )
        });
        cx.spawn(async move |this, cx| {
            if let Ok(report) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.status_message = if is_zh {
                        format!(
                            "环境诊断完成：{} 项正常，{} 项警告，{} 项异常",
                            report.ok_count, report.warn_count, report.error_count
                        )
                    } else {
                        format!(
                            "Doctor complete: {} OK, {} warnings, {} errors",
                            report.ok_count, report.warn_count, report.error_count
                        )
                    };
                    if post_to_chat {
                        let md =
                            cnx_runtime::doctor::format_doctor_markdown_localized(&report, is_zh);
                        this.session.messages.push(Message::assistant(md));
                        this.persist_active_session();
                    }
                    this.aux_ui.last_doctor_report = Some(report);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn cleanup_managed_caches_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let is_zh = self.language == Language::Chinese;
        let cred_status = CredentialStore::new(CredentialStore::default_path())
            .protection_status()
            .label_en()
            .to_string();
        let remote_diag = self.build_remote_doctor_input();
        let task = self.runtime.spawn_blocking(move || {
            let data_dir = cnx_runtime::default_managed_data_dir()
                .ok_or_else(|| anyhow::anyhow!("Managed data directory unavailable"))?;
            let cleanup = cnx_runtime::doctor::cleanup_managed_caches(&data_dir, 7)?;
            let report = cnx_runtime::doctor::run_environment_doctor_full(
                Some(&ws),
                Some(cred_status),
                Some(remote_diag),
            );
            Ok::<_, anyhow::Error>((cleanup, report))
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok((cleanup, report))) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.status_message = if is_zh {
                        format!(
                            "已清理 {} 个过期缓存文件，释放 {:.2} MB",
                            cleanup.removed_files,
                            cleanup.reclaimed_bytes as f64 / (1024.0 * 1024.0)
                        )
                    } else {
                        format!(
                            "Cleaned {} expired cache file(s), reclaimed {:.2} MB",
                            cleanup.removed_files,
                            cleanup.reclaimed_bytes as f64 / (1024.0 * 1024.0)
                        )
                    };
                    this.aux_ui.last_cache_cleanup = Some(cleanup);
                    this.aux_ui.last_doctor_report = Some(report);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn set_reasoning_effort(
        &mut self,
        effort: cnx_runtime::ReasoningEffort,
        cx: &mut Context<Self>,
    ) {
        self.preferences.reasoning_effort = effort;
        let model_id = self.effective_model_id();
        self.preferences
            .model_reasoning_efforts
            .insert(model_id, effort);
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn active_provider_supports_speed_tier(&self) -> bool {
        let model_lc = self.effective_model_id().to_ascii_lowercase();
        let base_lc = self.api_base.to_ascii_lowercase();
        let is_bedrock_or_vertex = matches!(
            self.preferences.auth_provider,
            Some(cnx_runtime::auth::AuthProvider::AwsBedrock)
        ) || base_lc.contains("amazonaws.com")
            || base_lc.contains("aiplatform.googleapis.com")
            || base_lc.contains("vertexai")
            || model_lc.starts_with("anthropic.")
            || model_lc.contains("bedrock");
        !is_bedrock_or_vertex
    }

    pub(crate) fn set_service_tier_mode(&mut self, raw: &str, cx: &mut Context<Self>) {
        if !self.active_provider_supports_speed_tier() && !raw.trim().is_empty() {
            self.preferences.service_tier.clear();
            self.status_message = self
                .tr(
                    "当前托管渠道 (Bedrock/Vertex) 不支持速度档位覆盖，已保持默认 Auto",
                    "Current provider (Bedrock/Vertex) does not support speed tier overrides; kept Auto",
                )
                .into();
            cx.notify();
            return;
        }
        let normalized = match raw.trim().to_ascii_lowercase().as_str() {
            "ultrafast" | "ultra" => "ultrafast",
            "on" | "fast" | "priority" | "1" | "true" => "priority",
            "flex" => "flex",
            _ => "",
        };
        self.preferences.service_tier = normalized.to_string();
        self.status_message = match normalized {
            "ultrafast" => self
                .tr(
                    "已开启 Ultrafast 极速推理档位 (ultrafast)",
                    "Ultrafast tier enabled (ultrafast)",
                )
                .into(),
            "priority" => self
                .tr(
                    "已开启 Fast Mode (priority)",
                    "Fast Mode enabled (priority)",
                )
                .into(),
            "flex" => self
                .tr("已切换为 Flex 低费率通道", "Switched to Flex service tier")
                .into(),
            _ => self
                .tr("已恢复默认推理通道 (Auto)", "Service tier reset to Auto")
                .into(),
        };
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn cycle_service_tier(&mut self, cx: &mut Context<Self>) {
        if !self.active_provider_supports_speed_tier() {
            self.set_service_tier_mode("", cx);
            return;
        }
        let next = match self.preferences.service_tier.trim() {
            "" => "ultrafast",
            "ultrafast" => "priority",
            "priority" => "flex",
            _ => "",
        };
        self.set_service_tier_mode(next, cx);
    }

    pub(crate) fn is_plan_mode_active(&self) -> bool {
        self.plan_mode_sessions.contains(&self.session.id)
    }

    pub(crate) fn set_plan_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled {
            self.plan_mode_sessions.insert(self.session.id.clone());
        } else {
            self.plan_mode_sessions.remove(&self.session.id);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn toggle_plan_mode(&mut self, cx: &mut Context<Self>) {
        let next = !self.is_plan_mode_active();
        self.set_plan_mode(next, cx);
    }

    pub(crate) fn approve_plan_and_execute(&mut self, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        let Some(plan) = self
            .task_states
            .get_mut(&self.session.id)
            .and_then(|state| state.plan_candidate.take())
        else {
            self.status_message = self
                .tr(
                    "当前没有可批准的明确方案；请先在计划模式下生成方案。",
                    "No explicit plan is ready to approve; generate a plan in Plan Mode first.",
                )
                .into();
            cx.notify();
            return;
        };
        self.task_states
            .entry(self.session.id.clone())
            .or_default()
            .approved_plan = Some(plan.clone());
        self.plan_mode_sessions.remove(&self.session.id);
        self.persist_active_session();
        let compiled_plan = plan.compiled_implementation_plan();
        let prompt = if self.language == Language::Chinese {
            format!(
                "已批准以下计划（版本 v{}，消息 `{}`）。请严格按照该可执行蓝图实施并验证：\n\n{}",
                plan.revision, plan.message_id, compiled_plan
            )
        } else {
            format!(
                "Approved plan (revision v{}, message `{}`). Execute and verify this blueprint strictly:\n\n{}",
                plan.revision, plan.message_id, compiled_plan
            )
        };
        self.submit_prompt(prompt, cx);
    }

    pub(crate) fn approve_plan_clear_context_and_implement(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        let Some(plan) = self
            .task_states
            .get_mut(&self.session.id)
            .and_then(|state| state.plan_candidate.take())
        else {
            self.status_message = self
                .tr(
                    "当前没有可批准的明确方案；请先在计划模式下生成方案。",
                    "No explicit plan is ready to approve; generate a plan in Plan Mode first.",
                )
                .into();
            cx.notify();
            return;
        };
        let plan_text = plan.compiled_implementation_plan();
        let parent_id = self.session.id.clone();
        let approved_plan = Some(plan);
        let parent_title = self.session.title.clone();
        let wt_path = self.session.worktree_path.clone();
        let wt_branch = self.session.worktree_branch.clone();
        let base_branch = self.session.base_branch.clone();
        self.plan_mode_sessions.remove(&parent_id);
        self.persist_active_session();

        self.new_conversation(window, cx);
        self.session.parent_session_id = Some(parent_id);
        self.task_states
            .entry(self.session.id.clone())
            .or_default()
            .approved_plan = approved_plan;
        self.session.worktree_path = wt_path;
        self.session.worktree_branch = wt_branch;
        self.session.base_branch = base_branch;
        if !parent_title.trim().is_empty() {
            self.session.title = if self.language == Language::Chinese {
                format!("{parent_title} (按计划实施)")
            } else {
                format!("{parent_title} (Implement Plan)")
            };
        }
        let handoff_prompt = if self.language == Language::Chinese {
            format!(
                "已批准以下实施计划（已在干净上下文中开启新会话）。请严格按照该计划逐步实施并验证：\n\n{plan_text}"
            )
        } else {
            format!(
                "Approved implementation plan (handed off into a clean context). Execute and verify step-by-step:\n\n{plan_text}"
            )
        };
        self.submit_prompt(handoff_prompt, cx);
    }

    pub(crate) fn block_delete_if_fork_parent(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let dependent_title =
            if self.session.id != id && self.session.parent_session_id.as_deref() == Some(id) {
                Some(self.session.title.clone())
            } else {
                self.session_history
                    .values()
                    .find(|s| s.id != id && s.parent_session_id.as_deref() == Some(id))
                    .map(|s| s.title.clone())
            };
        if let Some(child_title) = dependent_title {
            self.status_message = if self.language == Language::Chinese {
                format!(
                    "无法删除该会话：分叉会话「{child_title}」仍引用其历史记录（请先清理分叉会话）。"
                )
            } else {
                format!(
                    "Cannot delete yet: forked chat \"{child_title}\" still references this chat's history."
                )
            };
            self.run_error = Some(self.status_message.clone());
            cx.notify();
            return true;
        }
        false
    }

    pub(crate) fn fork_conversation_into_worktree(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_session_executing(id) {
            return;
        }
        self.persist_active_session();
        if !self.ensure_session_loaded(id) {
            return;
        }
        let Some(source) = (if self.session.id == id {
            Some(self.session.clone())
        } else {
            self.session_history.get(id).cloned()
        }) else {
            return;
        };
        let repo_dir = self.session_workspace_dir(id);
        let new_id = desktop_state::new_id();
        let mut forked = self.prepare_forked_session(&source, &new_id, cx);
        let suffix = self.tr(" [Worktree]", " [Worktree]");
        if !forked.title.ends_with(suffix) {
            forked.title.push_str(suffix);
        }
        match cnx_runtime::worktree::create_thread_worktree(&repo_dir, &new_id) {
            Ok(wt) => {
                if let Some(warn) =
                    cnx_runtime::worktree::verify_worktree_checkout_complete(&wt.path)
                {
                    self.aux_ui.worktree_checkout_warning = Some(warn);
                    // Keep last good workspace snapshot instead of switching to incomplete checkout.
                } else {
                    self.aux_ui.worktree_checkout_warning = None;
                    forked.worktree_path = Some(wt.path.to_string_lossy().into_owned());
                    forked.worktree_branch = Some(wt.branch);
                    forked.base_branch = Some(wt.base_branch);
                }
            }
            Err(err) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("创建分叉 Worktree 失败：{err}")
                } else {
                    format!("Failed to create fork worktree: {err}")
                };
                self.run_error = Some(self.status_message.clone());
                cx.notify();
                return;
            }
        }
        if let Some(source_state) = self.task_states.get(id).cloned() {
            let mut cloned_state = source_state;
            cloned_state.error = None;
            cloned_state.queue_paused = false;
            self.task_states.insert(new_id.clone(), cloned_state);
        }
        self.session_summaries.insert(
            new_id.clone(),
            desktop_state::SessionSummary::from_session(&forked),
        );
        self.session_history.insert(new_id.clone(), forked.clone());
        self.conversations.insert(
            0,
            crate::ConversationItem {
                id: new_id.clone(),
                title: forked.title.clone(),
                is_active: false,
            },
        );
        let previous = self.session.id.clone();
        if self.switch_to_session(&new_id, window, cx) {
            crate::interactions::push_nav_history(&mut self.overlay_ui.nav_back_stack, &previous);
            self.overlay_ui.nav_forward_stack.clear();
            self.status_message = if self.language == Language::Chinese {
                format!("已分叉会话至独立 Worktree：{}", forked.title)
            } else {
                format!("Forked chat into new worktree: {}", forked.title)
            };
            self.refresh_review(cx);
            cx.emit(projects::ProjectEvent::RefreshTree);
            cx.notify();
        }
    }

    pub(crate) fn is_active_session_interrupted_resumable_24h(&self) -> bool {
        if self.is_executing
            || self.is_session_executing(&self.session.id)
            || self
                .aux_ui
                .dismissed_interrupted_sessions
                .contains(&self.session.id)
        {
            return false;
        }
        let norm_ms = |raw: i64| {
            if raw > 0 && raw < 10_000_000_000 {
                raw.saturating_mul(1000)
            } else {
                raw
            }
        };
        let now_ms = norm_ms(desktop_state::now() as i64);
        let updated_ms = norm_ms(self.session.updated_at);
        if updated_ms <= 0 || (now_ms - updated_ms) > 86_400_000 {
            return false;
        }
        let Some(last_non_sys) = self
            .session
            .messages
            .iter()
            .rev()
            .find(|m| m.role != cnx_runtime::Role::System)
        else {
            return false;
        };
        match last_non_sys.role {
            cnx_runtime::Role::User => true,
            cnx_runtime::Role::Tool => last_non_sys.tool_result.as_ref().is_some_and(|tr| {
                let low = tr.output.to_ascii_lowercase();
                low.contains("interrupted") || tr.output.contains("中断")
            }),
            cnx_runtime::Role::Assistant => {
                last_non_sys.content.trim().is_empty()
                    && last_non_sys
                        .tool_calls
                        .as_ref()
                        .is_some_and(|c| !c.is_empty())
            }
            cnx_runtime::Role::System => false,
        }
    }

    pub(crate) fn resume_interrupted_24h_session(&mut self, cx: &mut Context<Self>) {
        let sid = self.session.id.clone();
        self.aux_ui.dismissed_interrupted_sessions.insert(sid);
        let prompt = if self.language == Language::Chinese {
            "继续执行刚才因退出或中断而未完成的任务，先快速核对当前工作区状态，然后完成剩余步骤。"
                .to_string()
        } else {
            "Resume the interrupted task from where it stopped: verify the current workspace state and complete the remaining steps.".to_string()
        };
        self.submit_prompt(prompt, cx);
    }

    pub(crate) fn active_draft_images(&self) -> &[cnx_runtime::ImageAttachment] {
        self.draft_state
            .draft_images
            .get(&self.session.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Stable content fingerprint for an image attachment, so cache keys and temp preview
    /// paths never collide when draft images shift index (detach/append with annotations).
    pub(crate) fn image_attachment_fingerprint(
        attachment: &cnx_runtime::ImageAttachment,
    ) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        attachment.mime_type.hash(&mut h);
        attachment.data_base64.hash(&mut h);
        format!("{:016x}", h.finish())
    }

    /// Writes an image attachment to a private temp file and returns its path, so image
    /// chips and screenshot cards can be opened at full size in the file preview pane.
    pub(crate) fn write_image_attachment_preview(
        prefix: &str,
        idx: usize,
        attachment: &cnx_runtime::ImageAttachment,
    ) -> Option<String> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&attachment.data_base64)
            .ok()?;
        let mime = attachment.mime_type.to_ascii_lowercase();
        let ext = if mime.contains("jpeg") || mime.contains("jpg") {
            "jpg"
        } else if mime.contains("webp") {
            "webp"
        } else if mime.contains("gif") {
            "gif"
        } else {
            "png"
        };
        let dir = std::env::temp_dir().join("cnx-image-previews");
        std::fs::create_dir_all(&dir).ok()?;
        let safe_prefix: String = prefix
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let fingerprint = Self::image_attachment_fingerprint(attachment);
        let path = dir.join(format!("cnx-{}-{idx}-{fingerprint}.{ext}", safe_prefix));
        std::fs::write(&path, bytes).ok()?;
        Some(path.to_string_lossy().to_string())
    }

    /// Opens the composer draft image at `idx` in the file preview pane so it can be
    /// inspected full size (the composer chip itself is only a 44px thumbnail).
    pub(crate) fn open_draft_image_preview(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(attachment) = self.active_draft_images().get(idx).cloned() else {
            return;
        };
        let prefix = format!("draft-{}", self.session.id);
        if let Some(path) = Self::write_image_attachment_preview(&prefix, idx, &attachment) {
            self.open_file_preview(path, cx);
        }
    }

    pub(crate) fn attach_image_bytes(
        &mut self,
        raw: &[u8],
        format: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_session_executing(&self.session.id) || raw.is_empty() {
            return false;
        }
        let Ok(processed) = cnx_runtime::tools::image_utils::process_encoded_image(
            raw,
            format,
            cnx_runtime::tools::image_utils::DEFAULT_MAX_IMAGE_EDGE,
            82,
        ) else {
            return false;
        };
        use base64::Engine as _;
        let data_base64 = base64::engine::general_purpose::STANDARD.encode(&processed.bytes);
        let attachment = cnx_runtime::ImageAttachment {
            mime_type: processed.mime_type,
            data_base64,
            width: Some(processed.width),
            height: Some(processed.height),
        };
        let list = self
            .draft_state
            .draft_images
            .entry(self.session.id.clone())
            .or_default();
        if list.len() >= 6 {
            self.run_error = Some(
                self.tr(
                    "单条消息最多附加 6 张图片。",
                    "A maximum of 6 images can be attached per message.",
                )
                .into(),
            );
            cx.notify();
            return false;
        }
        list.push(attachment);
        self.persist_active_session();
        cx.notify();
        true
    }

    pub(crate) fn set_attachment_notice(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.draft_state.attachment_notice_seq += 1;
        let seq = self.draft_state.attachment_notice_seq;
        self.draft_state.attachment_notice = Some(msg.into());
        self.notify_composer(cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |this, cx| {
                if this.draft_state.attachment_notice_seq == seq {
                    this.draft_state.attachment_notice = None;
                    this.notify_composer(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn clear_attachment_notice(&mut self, cx: &mut Context<Self>) {
        self.draft_state.attachment_notice_seq += 1;
        if self.draft_state.attachment_notice.take().is_some() {
            self.notify_composer(cx);
            cx.notify();
        }
    }

    pub(crate) fn handle_composer_clipboard_paste(
        &mut self,
        item: &gpui::ClipboardItem,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let has_media_or_paths = item.entries().iter().any(|entry| match entry {
            gpui::ClipboardEntry::Image(_) => true,
            gpui::ClipboardEntry::ExternalPaths(ext) => !ext.paths().is_empty(),
            gpui::ClipboardEntry::String(_) => false,
        });
        if has_media_or_paths {
            if self.is_session_executing(&self.session.id) {
                return false;
            }
            let mut attached_image = false;
            for entry in item.entries() {
                match entry {
                    gpui::ClipboardEntry::Image(img) => {
                        if self.attach_image_bytes(&img.bytes, img.format.extension(), cx) {
                            attached_image = true;
                        }
                    }
                    gpui::ClipboardEntry::ExternalPaths(ext) => {
                        let _ = self.attach_external_paths(ext.paths(), cx);
                    }
                    gpui::ClipboardEntry::String(_) => {}
                }
            }
            if attached_image {
                self.clear_attachment_notice(cx);
            }
            return true;
        }

        let Some(win) = window else {
            return false;
        };
        let Some(text) = item.text() else {
            return false;
        };
        let (current_val, sel_range) = {
            let state = self.input_state.read(cx);
            (state.value().to_string(), state.selected_range())
        };
        if let Some((wrapped, cursor)) =
            try_wrap_selection_with_pasted_url(&current_val, sel_range, &text)
        {
            self.input_state.update(cx, |inp, cx| {
                inp.set_value(wrapped.clone(), win, cx);
                inp.set_selected_range(cursor..cursor, cx);
            });
            self.draft_state
                .drafts
                .insert(self.session.id.clone(), wrapped);
            self.notify_composer(cx);
            cx.notify();
            return true;
        }
        if !self.is_session_executing(&self.session.id) {
            if let Some((img_bytes, ext)) =
                crate::interactions::parity_v12_actions::try_read_pasted_local_image_bytes(
                    &text,
                    &self.active_workspace_dir(),
                )
            {
                if self.attach_image_bytes(&img_bytes, &ext, cx) {
                    self.clear_attachment_notice(cx);
                    return true;
                }
            }
        }
        if crate::interactions::should_collapse_pasted_text(&text) {
            self.attach_pasted_text_chip(text, cx);
            return true;
        }
        false
    }

    pub(crate) fn paste_image_from_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let handled = self.handle_composer_clipboard_paste(&item, None, cx);
        if !handled && self.run_error.is_none() {
            let msg = self
                .tr("剪贴板中未检测到图片。", "No image found in clipboard.")
                .to_string();
            self.status_message = msg.clone();
            self.set_attachment_notice(msg, cx);
        }
    }

    pub(crate) fn pick_composer_attachments_action(&mut self, cx: &mut Context<Self>) {
        self.open_composer_attachment_dialog(false, cx);
    }

    /// Folder-only picker, used on platforms whose native panel cannot select files
    /// and folders at the same time (Windows `IFileOpenDialog`).
    pub(crate) fn pick_composer_attachment_folder_action(&mut self, cx: &mut Context<Self>) {
        self.open_composer_attachment_dialog(true, cx);
    }

    fn open_composer_attachment_dialog(&mut self, folders_only: bool, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        // Windows' native open panel cannot mix files and folders. Requesting both there
        // degrades to a folder-only dialog, which is why images and documents were not
        // selectable at all. Ask for files whenever mixed selection is unsupported.
        let mixed_supported = cx.can_select_mixed_files_and_dirs();
        let (files, directories, prompt) = if folders_only {
            (
                false,
                true,
                self.tr("选择要附加的文件夹", "Select a folder to attach"),
            )
        } else if mixed_supported {
            (
                true,
                true,
                self.tr(
                    "选择要附加的文件、文件夹或图片",
                    "Select files, folders, or images to attach",
                ),
            )
        } else {
            (
                true,
                false,
                self.tr("选择要附加的文件或图片", "Select files or images to attach"),
            )
        };
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories,
            multiple: true,
            prompt: Some(prompt.into()),
        });
        let target_session_id = self.session.id.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if this.session.id == target_session_id {
                    this.attach_external_paths(&paths, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn update_composer_drop_preview(
        &mut self,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        let key = paths
            .iter()
            .map(|p| p.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        if self.aux_ui.composer_drop_preview_key == key {
            return;
        }
        let ws = self.active_workspace_dir();
        let preview = preview_attachment_drop(&ws, paths);
        let is_zh = self.language == Language::Chinese;
        self.aux_ui.composer_drop_preview = format_drop_preview_feedback(&preview, is_zh);
        self.aux_ui.composer_drop_preview_key = key;
        cx.notify();
    }

    pub(crate) fn attach_external_paths(
        &mut self,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_session_executing(&self.session.id) || paths.is_empty() {
            return false;
        }
        let ws = self.active_workspace_dir();
        let owned_paths = paths.to_vec();
        let target_session_id = self.session.id.clone();
        let rt = self.runtime;
        cx.spawn(async move |this, cx| {
            let batch = rt
                .spawn_blocking(move || classify_attachment_paths(&ws, &owned_paths))
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.session.id != target_session_id {
                    return;
                }
                let mut attached = 0usize;
                for item in batch.items {
                    match item {
                        ClassifiedAttachment::Image { bytes, fmt } => {
                            if this.attach_image_bytes(&bytes, &fmt, cx) {
                                attached += 1;
                            }
                        }
                        ClassifiedAttachment::WorkspaceFile(rel_str) => {
                            this.attach_draft_file(rel_str, cx);
                            attached += 1;
                        }
                        ClassifiedAttachment::ExternalTextChip {
                            display_name,
                            content,
                        } => {
                            if this.attach_external_file_chip(display_name, content, cx) {
                                attached += 1;
                            }
                        }
                    }
                }
                let is_zh = this.language == Language::Chinese;
                if let Some(feedback) = format_attachment_feedback(
                    attached,
                    batch.skipped_folder_entries,
                    batch.skipped_oversized_images,
                    batch.skipped_unsupported,
                    batch.skipped_video_files,
                    is_zh,
                ) {
                    this.status_message = feedback.clone();
                    this.set_attachment_notice(feedback, cx);
                } else if attached > 0 {
                    this.clear_attachment_notice(cx);
                    this.status_message = if is_zh {
                        format!("已添加 {attached} 个附件")
                    } else {
                        format!("Attached {attached} item(s)")
                    };
                }
                this.notify_composer(cx);
                cx.notify();
            });
        })
        .detach();
        true
    }

    pub(crate) fn detach_draft_image(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(images) = self.draft_state.draft_images.get_mut(&self.session.id) {
            if idx < images.len() {
                images.remove(idx);
            }
            if images.is_empty() {
                self.draft_state.draft_images.remove(&self.session.id);
            }
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn new_worktree_conversation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new_id = desktop_state::new_id();
        let ws = self.workspace_dir.clone();
        let trusted = self.is_workspace_trusted(&ws);
        let rt = self.runtime;
        self.status_message = self
            .tr(
                "正在创建 Worktree 隔离线程...",
                "Creating worktree thread...",
            )
            .into();
        cx.notify();
        let max_keep = self.preferences.max_managed_worktrees;
        let protected = self.collect_protected_worktree_paths();
        let snapshots_dir = Self::worktree_snapshots_dir();
        cx.spawn_in(window, async move |this, cx| {
            let result = rt
                .spawn_blocking(move || {
                    let info =
                        cnx_runtime::worktree::create_detached_thread_worktree(&ws, &new_id)?;
                    let setup_res = if trusted {
                        Some(cnx_runtime::worktree::run_worktree_setup_script(
                            &ws, &info.path,
                        ))
                    } else {
                        None
                    };
                    let mut prot = protected;
                    prot.push(info.path.clone());
                    let _ = cnx_runtime::worktree::enforce_managed_worktree_quota(
                        &ws,
                        max_keep,
                        &prot,
                        &snapshots_dir,
                    );
                    anyhow::Ok((info, setup_res))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok((info, setup_res))) => {
                    let setup_note = match setup_res {
                        Some(Ok(Some(_))) => {
                            this.tr("（已运行初始化脚本）", " (setup script complete)")
                        }
                        Some(Ok(None)) => "",
                        Some(Err(err)) => {
                            this.run_error = Some(err.to_string());
                            ""
                        }
                        None => this.tr(
                            "（受限工作区：跳过 setup 脚本）",
                            " (untrusted: setup skipped)",
                        ),
                    };
                    let disp_br = if info.branch.is_empty() {
                        "Detached HEAD"
                    } else {
                        info.branch.as_str()
                    };
                    this.new_conversation(window, cx);
                    this.session.worktree_path = Some(info.path.to_string_lossy().into_owned());
                    this.session.worktree_branch =
                        (!info.branch.is_empty()).then(|| info.branch.clone());
                    this.session.base_branch = Some(info.base_branch);
                    this.persist_active_session();
                    this.status_message = if this.language == Language::Chinese {
                        format!("已创建隔离 Worktree 线程（{disp_br}）{setup_note}")
                    } else {
                        format!("Created worktree thread: {}{}", info.branch, setup_note)
                    };
                    cx.notify();
                }
                Ok(Err(err)) => {
                    this.run_error = Some(err.to_string());
                    cx.notify();
                }
                Err(err) => {
                    this.run_error = Some(format!("Worktree task failed: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn worktree_snapshots_dir() -> PathBuf {
        desktop_state::state_root().join("worktree-snapshots")
    }

    pub(crate) fn collect_protected_worktree_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(ref p) = self.session.worktree_path {
            out.push(PathBuf::from(p));
        }
        for s in self.session_history.values() {
            if self.active_runs.contains_key(&s.id) {
                if let Some(ref p) = s.worktree_path {
                    out.push(PathBuf::from(p));
                }
            }
        }
        out
    }

    pub(crate) fn recent_archived_worktree_snapshots(
        limit: usize,
    ) -> Vec<cnx_runtime::worktree::WorktreeArchivedSnapshot> {
        let mut all = cnx_runtime::worktree::list_archived_worktree_snapshots(
            &Self::worktree_snapshots_dir(),
        );
        all.truncate(limit);
        all
    }

    pub fn create_branch_in_active_worktree_action(
        &mut self,
        branch_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(wt_raw) = self.session.worktree_path.clone() else {
            return;
        };
        let wt_path = PathBuf::from(wt_raw);
        let slug: String = self
            .session
            .id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(16)
            .collect();
        let target_branch = branch_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let short_ts = desktop_state::now() % 100_000;
                format!(
                    "codex/{}-{short_ts}",
                    if slug.is_empty() { "task" } else { &slug }
                )
            });
        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::worktree::create_branch_in_worktree(&wt_path, &target_branch)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(created)) => {
                        this.session.worktree_branch = Some(created.clone());
                        this.persist_active_session();
                        this.refresh_review(cx);
                        this.status_message = if this.language == Language::Chinese {
                            format!("已在当前 Worktree 创建并检出分支：{created}")
                        } else {
                            format!("Created branch in Worktree: {created}")
                        };
                    }
                    Ok(Err(err)) => this.run_error = Some(err.to_string()),
                    Err(err) => this.run_error = Some(err.to_string()),
                }
                this.notify_composer(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn handoff_active_worktree_to_local_action(&mut self, cx: &mut Context<Self>) {
        let Some(wt_raw) = self.session.worktree_path.clone() else {
            return;
        };
        let wt_path = PathBuf::from(wt_raw);
        let wt_branch = self.session.worktree_branch.clone();
        let repo_dir = self.workspace_dir.clone();
        self.status_message = self
            .tr(
                "正在将 Worktree 改动移交回本地工作区...",
                "Handing off Worktree changes back to Local checkout...",
            )
            .into();
        cx.notify();
        let worker = self.runtime.spawn_blocking(move || {
            let preflight = cnx_runtime::worktree::preview_worktree_handoff(&wt_path, &repo_dir)?;
            if !preflight.clean_apply_possible {
                let conflicts = if preflight.conflicting_target_files.is_empty() {
                    preflight
                        .check_error
                        .clone()
                        .unwrap_or_else(|| "patch conflict".into())
                } else {
                    preflight.conflicting_target_files.join(", ")
                };
                anyhow::bail!("Handoff preflight blocked due to target conflicts: {conflicts}");
            }
            let (bytes, untracked) = cnx_runtime::worktree::handoff_worktree_changes_to_local(
                &repo_dir,
                &wt_path,
                false,
                wt_branch.as_deref(),
            )?;
            Ok((bytes, untracked, preflight))
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok((patch_bytes, untracked_n, preflight))) => {
                        if !preflight.ignored_untransferred_files.is_empty() {
                            let sample = preflight
                                .ignored_untransferred_files
                                .iter()
                                .take(4)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ");
                            this.overlay_ui.handoff_preflight_notice = Some(if this.language == Language::Chinese {
                                format!("交接预检提示：已迁移 {} 个改动文件；以下 .gitignore 忽略项未自动覆盖本地：{sample}", preflight.total_transfer_files())
                            } else {
                                format!("Handoff preflight: transferred {} file(s); gitignored items kept untouched: {sample}", preflight.total_transfer_files())
                            });
                        }
                        this.session.worktree_path = None;
                        this.session.worktree_branch = None;
                        this.project_nav.draft_execution_target =
                            crate::ui_state::DraftExecutionTarget::Local;
                        this.persist_active_session();
                        this.refresh_review(cx);
                        this.status_message = if this.language == Language::Chinese {
                            format!(
                                "已移交回本地工作区（补丁 {patch_bytes} B，新文件 {untracked_n} 个）"
                            )
                        } else {
                            format!(
                                "Handed off Worktree to Local ({patch_bytes} B patch, {untracked_n} untracked)"
                            )
                        };
                    }
                    Ok(Err(err)) => this.run_error = Some(err.to_string()),
                    Err(err) => this.run_error = Some(err.to_string()),
                }
                this.notify_composer(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn restore_archived_worktree_snapshot_action(
        &mut self,
        snapshot_id: String,
        cx: &mut Context<Self>,
    ) {
        let snaps = cnx_runtime::worktree::list_archived_worktree_snapshots(
            &Self::worktree_snapshots_dir(),
        );
        let Some(snap) = snaps.into_iter().find(|s| s.id == snapshot_id) else {
            return;
        };
        let repo_dir = self.workspace_dir.clone();
        let worker = self.runtime.spawn_blocking(move || {
            cnx_runtime::worktree::restore_worktree_from_snapshot(&repo_dir, &snap)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(info)) => {
                        this.session.worktree_path = Some(info.path.to_string_lossy().into_owned());
                        this.session.worktree_branch = None;
                        this.session.base_branch = Some(info.base_branch);
                        this.project_nav.draft_execution_target =
                            crate::ui_state::DraftExecutionTarget::Worktree;
                        this.persist_active_session();
                        this.refresh_review(cx);
                        this.status_message = this
                            .tr(
                                "已从自动归档快照恢复隔离 Worktree",
                                "Restored isolated Worktree from archived snapshot",
                            )
                            .into();
                    }
                    Ok(Err(err)) => this.run_error = Some(err.to_string()),
                    Err(err) => this.run_error = Some(err.to_string()),
                }
                this.notify_composer(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn merge_active_worktree(
        &mut self,
        strategy: cnx_runtime::worktree::WorktreeMergeStrategy,
        cx: &mut Context<Self>,
    ) {
        let (Some(wt_path), Some(wt_branch), Some(base_branch)) = (
            self.session.worktree_path.as_deref(),
            self.session.worktree_branch.as_deref(),
            self.session.base_branch.as_deref(),
        ) else {
            return;
        };
        let commit_msg = format!("feat: merge worktree {}", self.session.title);
        match cnx_runtime::worktree::merge_worktree_to_base(
            std::path::Path::new(wt_path),
            &self.workspace_dir,
            wt_branch,
            base_branch,
            strategy,
            Some(&commit_msg),
        ) {
            Ok(res) => {
                if !res.conflicts.is_empty() {
                    let conflict_prompt = format!(
                        "Merging worktree branch `{wt_branch}` into `{base_branch}` produced conflicts in:\n{}\n\nPlease inspect the conflict markers in the workspace and help resolve them.",
                        res.conflicts
                            .iter()
                            .map(|f| format!("- {f}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    );
                    self.run_error = Some(res.summary);
                    if !self.is_executing {
                        self.submit_prompt(conflict_prompt, cx);
                    }
                } else {
                    self.status_message = res.summary;
                    self.refresh_review(cx);
                }
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub(crate) fn apply_active_worktree(&mut self, cx: &mut Context<Self>) {
        self.merge_active_worktree(cnx_runtime::worktree::WorktreeMergeStrategy::ApplyPatch, cx);
    }

    pub(crate) fn cleanup_active_worktree(&mut self, cx: &mut Context<Self>) {
        if self.is_session_executing(&self.session.id) {
            return;
        }
        let Some(wt_path) = self.session.worktree_path.clone() else {
            return;
        };
        let branch = self.session.worktree_branch.clone();
        let _ = cnx_runtime::worktree::archive_worktree_before_eviction(
            &self.workspace_dir,
            std::path::Path::new(&wt_path),
            &Self::worktree_snapshots_dir(),
        );
        match cnx_runtime::worktree::remove_thread_worktree(
            &self.workspace_dir,
            std::path::Path::new(&wt_path),
            branch.as_deref(),
            true,
        ) {
            Ok(()) => {
                self.session.worktree_path = None;
                self.session.worktree_branch = None;
                self.session.base_branch = None;
                self.persist_active_session();
                self.status_message = self
                    .tr("已清理当前 Worktree。", "Cleaned up active worktree.")
                    .into();
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub(crate) fn commit_rename_conversation(&mut self, cx: &mut Context<Self>) {
        let Some(target_id) = self.sidebar.renaming_session_id.take() else {
            return;
        };
        let next_title = self
            .sidebar
            .rename_session_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if !next_title.is_empty() {
            let _ = self.ensure_session_loaded(&target_id);
            if let Some(session) = self.session_mut(&target_id) {
                session.title = next_title.clone();
            }
            if let Some(summary) = self.session_summaries.get_mut(&target_id) {
                summary.title = next_title.clone();
            }
            if let Some(entry) = self
                .conversations
                .iter_mut()
                .find(|entry| entry.id == target_id)
            {
                entry.title = next_title;
            }
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
        }
        cx.notify();
    }

    pub(crate) fn start_rename_conversation(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_title = self
            .session_ref(id)
            .map(|s| s.title.clone())
            .unwrap_or_default();
        self.sidebar.renaming_session_id = Some(id.to_string());
        self.sidebar.rename_session_input.update(cx, |input, cx| {
            input.set_value(current_title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn toggle_pin_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.ensure_session_loaded(id) {
            return;
        }
        if let Some(session) = self.session_mut(id) {
            session.pinned = !session.pinned;
            let pinned = session.pinned;
            if let Some(summary) = self.session_summaries.get_mut(id) {
                summary.pinned = pinned;
            }
            self.persist_active_session();
            cx.emit(projects::ProjectEvent::RefreshTree);
            cx.notify();
        }
    }

    pub(crate) fn toggle_archive_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.ensure_session_loaded(id) {
            return;
        }
        if let Some(session) = self.session_mut(id) {
            session.archived = !session.archived;
            let archived = session.archived;
            let title = session.title.clone();
            if let Some(summary) = self.session_summaries.get_mut(id) {
                summary.archived = archived;
            }
            self.persist_active_session();
            let toast_msg = if archived {
                if self.language == Language::Chinese {
                    format!("「{title}」已归档。可在左侧会话筛选切至「已归档」查看或恢复。")
                } else {
                    format!("\"{title}\" archived. Switch sidebar filter to Archived to view or restore.")
                }
            } else if self.language == Language::Chinese {
                format!("「{title}」已从归档恢复至会话列表。")
            } else {
                format!("\"{title}\" restored from archive.")
            };
            self.push_toast(
                crate::toast_stack::ToastKind::Info,
                if archived {
                    self.tr("会话已归档", "Session Archived").to_string()
                } else {
                    self.tr("已取消归档", "Session Unarchived").to_string()
                },
                Some(toast_msg),
                cx,
            );
            cx.emit(projects::ProjectEvent::RefreshTree);
            self.notify_domains(crate::ui_state::DOMAIN_SIDEBAR, cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_project_collapse(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if !self.project_nav.collapsed_projects.remove(&root) {
            self.project_nav.collapsed_projects.insert(root);
        }
        cx.notify();
    }

    pub(crate) fn are_all_projects_collapsed(&self) -> bool {
        !self.project_nav.project_tree_groups.is_empty()
            && self
                .project_nav
                .project_tree_groups
                .iter()
                .all(|g| self.project_nav.collapsed_projects.contains(&g.root))
    }

    pub(crate) fn toggle_collapse_all_projects(&mut self, cx: &mut Context<Self>) {
        if self.are_all_projects_collapsed() {
            self.project_nav.collapsed_projects.clear();
        } else {
            for group in &self.project_nav.project_tree_groups {
                self.project_nav
                    .collapsed_projects
                    .insert(group.root.clone());
            }
        }
        self.notify_sidebar(cx);
        cx.notify();
    }

    pub(crate) fn open_project_thread(
        &mut self,
        root: PathBuf,
        session_id: Option<String>,
        start_new: bool,
        start_worktree: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(projects::ProjectEvent::OpenProjectThread {
            root,
            session_id,
            start_new,
            start_worktree,
            prefill: None,
        });
    }

    pub(crate) fn is_standalone_active_workspace(&self) -> bool {
        projects::is_standalone_workspace(&self.workspace_dir)
    }

    pub(crate) fn toggle_recents_collapse(&mut self, cx: &mut Context<Self>) {
        self.project_nav.recents_collapsed = !self.project_nav.recents_collapsed;
        self.notify_sidebar(cx);
        cx.notify();
    }

    pub(crate) fn start_standalone_conversation(&mut self, cx: &mut Context<Self>) {
        let root = projects::ensure_standalone_workspace_dir();
        cx.emit(projects::ProjectEvent::OpenProjectThread {
            root,
            session_id: None,
            start_new: true,
            start_worktree: false,
            prefill: None,
        });
        self.notify_composer(cx);
    }

    pub(crate) fn move_session_to_project_action(
        &mut self,
        session_id: String,
        target_root: PathBuf,
        cx: &mut Context<Self>,
    ) {
        cx.emit(projects::ProjectEvent::MoveSessionToProject {
            session_id,
            target_root,
        });
    }

    pub(crate) fn take_session_for_project_move(
        &mut self,
        session_id: &str,
        target_root: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Session> {
        if self.is_session_executing(session_id) {
            return None;
        }
        let _ = self.ensure_session_loaded(session_id);
        let mut moved = if self.session.id == session_id {
            self.session.clone()
        } else {
            self.session_history.get(session_id).cloned()?
        };
        moved.cwd = Some(target_root.to_string_lossy().into_owned());
        moved.worktree_path = None;
        moved.worktree_branch = None;
        moved.base_branch = None;
        moved.updated_at = desktop_state::now() as i64 * 1000;
        self.delete_conversation(session_id, window, cx);
        self.persist_active_session_sync();
        Some(moved)
    }

    pub(crate) fn adopt_moved_session(
        &mut self,
        moved: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_active_session_draft(cx);
        let moved_id = moved.id.clone();
        let moved_title = moved.title.clone();
        let prev = std::mem::replace(&mut self.session, moved);
        if !prev.messages.is_empty() || self.is_session_executing(&prev.id) {
            self.session_summaries.insert(
                prev.id.clone(),
                desktop_state::SessionSummary::from_session(&prev),
            );
            self.session_history.insert(prev.id.clone(), prev);
        } else {
            self.conversations.retain(|entry| entry.id != prev.id);
            self.session_summaries.remove(&prev.id);
            self.session_history.remove(&prev.id);
        }
        self.session_summaries.insert(
            moved_id.clone(),
            desktop_state::SessionSummary::from_session(&self.session),
        );
        self.touch_session_lru(&moved_id);
        self.conversations.retain(|entry| entry.id != moved_id);
        for entry in &mut self.conversations {
            entry.is_active = false;
        }
        self.conversations.insert(
            0,
            ConversationItem {
                id: moved_id,
                title: moved_title,
                is_active: true,
            },
        );
        self.workflow_pane = None;
        self.scroll_ui.transcript_list = self.new_transcript_list(cx);
        self.scroll_ui.scroll_pinned = true;
        self.scroll_ui.transcript_visible_limit = workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
        self.scroll_ui.transcript_window_anchor = None;
        self.clear_session_ephemeral_ui_caches();
        self.input_state.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        self.project_nav.draft_execution_target = crate::ui_state::DraftExecutionTarget::Local;
        self.settings_ui.show_settings = false;
        self.sidebar.selected_nav = "chat";
        self.persist_active_session_sync();
        self.refresh_review(cx);
        self.status_message = if self.language == Language::Chinese {
            format!("已将会话移入项目：{}", self.workspace_name())
        } else {
            format!("Moved thread to project: {}", self.workspace_name())
        };
        cx.notify();
    }

    pub(crate) fn effective_draft_execution_target(&self) -> crate::ui_state::DraftExecutionTarget {
        if self.session.remote_sandbox_id.is_some() {
            crate::ui_state::DraftExecutionTarget::Cloud
        } else if self.session.worktree_branch.is_some() || self.session.worktree_path.is_some() {
            crate::ui_state::DraftExecutionTarget::Worktree
        } else {
            self.project_nav.draft_execution_target
        }
    }

    pub(crate) fn select_draft_execution_target(
        &mut self,
        target: crate::ui_state::DraftExecutionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        match target {
            crate::ui_state::DraftExecutionTarget::Local => {
                self.project_nav.draft_execution_target =
                    crate::ui_state::DraftExecutionTarget::Local;
                self.project_nav.draft_execution_preparing = false;
                // Switching environment never deletes an existing worktree or branch;
                // explicit cleanup remains a separate action.
                if self.session.worktree_path.is_some()
                    || self.session.worktree_branch.is_some()
                    || self.session.remote_sandbox_id.is_some()
                {
                    self.session.worktree_path = None;
                    self.session.worktree_branch = None;
                    self.session.base_branch = None;
                    self.session.remote_sandbox_id = None;
                    self.session.remote_sandbox_endpoint = None;
                    self.persist_active_session();
                    self.refresh_review(cx);
                }
                self.status_message = self
                    .tr(
                        "执行环境：本地工作区 (Local)",
                        "Execution target: Local checkout",
                    )
                    .into();
                self.notify_composer(cx);
                cx.notify();
            }
            crate::ui_state::DraftExecutionTarget::Worktree => {
                if self.is_standalone_active_workspace() {
                    self.status_message = self
                        .tr(
                            "无项目独立会话不包含 Git 仓库，请先选择项目目录再使用 Worktree。",
                            "Standalone chat has no Git repository; choose a project folder first.",
                        )
                        .into();
                    cx.notify();
                    return;
                }
                if self.session.worktree_branch.is_some() || self.session.worktree_path.is_some() {
                    self.project_nav.draft_execution_target =
                        crate::ui_state::DraftExecutionTarget::Worktree;
                    self.notify_composer(cx);
                    cx.notify();
                    return;
                }
                self.project_nav.draft_execution_target =
                    crate::ui_state::DraftExecutionTarget::Worktree;
                self.project_nav.draft_execution_preparing = true;
                self.session.remote_sandbox_id = None;
                self.session.remote_sandbox_endpoint = None;
                let sid = self.session.id.clone();
                let ws = self.workspace_dir.clone();
                let trusted = self.is_workspace_trusted(&ws);
                let rt = self.runtime;
                self.status_message = self
                    .tr(
                        "正在创建隔离 Worktree（自动同步 .worktreeinclude）...",
                        "Creating isolated Worktree (hydrating .worktreeinclude)...",
                    )
                    .into();
                self.notify_composer(cx);
                cx.notify();
                let sid_worker = sid.clone();
                let max_keep = self.preferences.max_managed_worktrees;
                let protected = self.collect_protected_worktree_paths();
                let snapshots_dir = Self::worktree_snapshots_dir();
                cx.spawn_in(window, async move |this, cx| {
                    let result = rt
                        .spawn_blocking(move || {
                            let info = cnx_runtime::worktree::create_detached_thread_worktree(
                                &ws,
                                &sid_worker,
                            )?;
                            let setup_res = if trusted {
                                Some(cnx_runtime::worktree::run_worktree_setup_script(
                                    &ws, &info.path,
                                ))
                            } else {
                                None
                            };
                            let mut prot = protected;
                            prot.push(info.path.clone());
                            let _ = cnx_runtime::worktree::enforce_managed_worktree_quota(
                                &ws,
                                max_keep,
                                &prot,
                                &snapshots_dir,
                            );
                            anyhow::Ok((info, setup_res))
                        })
                        .await;
                    let _ = this.update_in(cx, |this, _, cx| {
                        this.project_nav.draft_execution_preparing = false;
                        match result {
                            Ok(Ok((info, setup_res))) => {
                                if let Some(Err(err)) = setup_res {
                                    this.run_error = Some(err.to_string());
                                }
                                let br_opt = (!info.branch.is_empty()).then(|| info.branch.clone());
                                if this.session.id == sid {
                                    this.session.worktree_path =
                                        Some(info.path.to_string_lossy().into_owned());
                                    this.session.worktree_branch = br_opt;
                                    this.session.base_branch = Some(info.base_branch);
                                    this.persist_active_session();
                                    this.refresh_review(cx);
                                } else if let Some(hist) = this.session_history.get_mut(&sid) {
                                    hist.worktree_path =
                                        Some(info.path.to_string_lossy().into_owned());
                                    hist.worktree_branch = br_opt;
                                    hist.base_branch = Some(info.base_branch);
                                    this.persist_active_session();
                                }
                                this.status_message = if this.language == Language::Chinese {
                                    "已切换到隔离 Worktree（Detached HEAD，可随时按需创建分支）"
                                        .into()
                                } else {
                                    "Switched to isolated Worktree (Detached HEAD)".into()
                                };
                            }
                            Ok(Err(err)) => {
                                this.project_nav.draft_execution_target =
                                    crate::ui_state::DraftExecutionTarget::Local;
                                this.run_error = Some(err.to_string());
                            }
                            Err(err) => {
                                this.project_nav.draft_execution_target =
                                    crate::ui_state::DraftExecutionTarget::Local;
                                this.run_error = Some(format!("Worktree task failed: {err}"));
                            }
                        }
                        this.notify_composer(cx);
                        cx.notify();
                    });
                })
                .detach();
            }
            crate::ui_state::DraftExecutionTarget::Cloud => {
                if self.remote_sandbox_plugin_enabled() {
                    let preserved_draft = self.input_state.read(cx).value().to_string();
                    self.project_nav.draft_execution_target =
                        crate::ui_state::DraftExecutionTarget::Cloud;
                    let dir = self.workspace_dir.clone();
                    let standalone = self.is_standalone_active_workspace();
                    let worker = cx.background_executor().spawn(async move {
                        if standalone {
                            return None;
                        }
                        let mut cmd = std::process::Command::new("git");
                        cnx_protocol::hide_std_console_window(&mut cmd);
                        cmd.args(["remote", "get-url", "origin"]).current_dir(&dir);
                        crate::file_browser::run_std_command_bounded(
                            &mut cmd,
                            "git remote get-url",
                            std::time::Duration::from_secs(5),
                            16 * 1024,
                        )
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .filter(|s| !s.is_empty())
                    });
                    cx.spawn_in(window, async move |this, cx| {
                        let repo_url = worker.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.new_remote_sandbox_conversation(repo_url, window, cx);
                            if !preserved_draft.trim().is_empty() {
                                this.input_state.update(cx, |input, cx| {
                                    input.set_value(preserved_draft.clone(), window, cx);
                                });
                                this.draft_state
                                    .drafts
                                    .insert(this.session.id.clone(), preserved_draft);
                            }
                        });
                    })
                    .detach();
                } else if self.effective_direct_remote().enabled {
                    let target_host = self.effective_direct_remote().target.clone();
                    self.project_nav.draft_execution_target =
                        crate::ui_state::DraftExecutionTarget::Cloud;
                    self.project_nav.draft_execution_preparing = false;
                    if self.session.worktree_path.is_some() {
                        self.session.worktree_path = None;
                        self.session.worktree_branch = None;
                        self.session.base_branch = None;
                        self.persist_active_session();
                    }
                    self.status_message = if self.language == Language::Chinese {
                        format!("执行环境：远程主机 ({target_host})")
                    } else {
                        format!("Execution target: Remote ({target_host})")
                    };
                    self.notify_composer(cx);
                    cx.notify();
                } else {
                    self.settings_ui.show_settings = true;
                    self.settings_ui.settings_section =
                        crate::ui_primitives::SettingsSection::AgentConfig;
                    self.settings_ui
                        .settings_expanded_cards
                        .insert("advanced-remote");
                    self.status_message = self
                        .tr(
                            "请先配置远程容器沙箱或 SSH 远程执行以启用 Cloud 模式。",
                            "Configure Remote Sandbox or SSH execution to use Cloud mode.",
                        )
                        .into();
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn set_thread_sandbox_mode_override(
        &mut self,
        mode: Option<cnx_runtime::SandboxMode>,
        cx: &mut Context<Self>,
    ) {
        self.session.sandbox_mode_override =
            mode.map(crate::execution::format_session_sandbox_mode_override);
        self.persist_active_session();
        self.status_message = match mode {
            Some(m) => {
                let lbl = if self.language == Language::Chinese {
                    m.label_zh()
                } else {
                    m.label_en()
                };
                if self.language == Language::Chinese {
                    format!("已设置本会话专属沙箱隔离策略：{lbl}")
                } else {
                    format!("Set thread-only sandbox override: {lbl}")
                }
            }
            None => self
                .tr(
                    "已恢复本会话沙箱策略跟随工作区/全局设置",
                    "Thread sandbox restored to workspace/global setting",
                )
                .into(),
        };
        this_notify_composer_and_root(self, cx);
    }

    pub(crate) fn set_session_package_scope(
        &mut self,
        scope: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let clean = scope
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.session.package_scope = clean.clone();
        *self.caches.composer_popup_cache.borrow_mut() = None;
        self.persist_active_session();
        self.refresh_project_tasks(cx);
        self.status_message = match clean {
            Some(pkg) => {
                if self.language == Language::Chinese {
                    format!("已聚焦子包作用域：{pkg}")
                } else {
                    format!("Focused monorepo package scope: {pkg}")
                }
            }
            None => self
                .tr(
                    "已恢复全仓作用域",
                    "Cleared monorepo package scope (All workspace)",
                )
                .into(),
        };
        cx.notify();
    }

    pub(crate) fn toggle_local_env_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.overlay_ui.local_env_editor_open;
        self.overlay_ui.local_env_editor_open = next;
        if next {
            let ws = self.active_workspace_dir();
            let cfg = cnx_runtime::worktree::load_local_environment_config(&ws);
            let run_cmd = cfg
                .actions
                .iter()
                .find(|a| !a.icon.eq_ignore_ascii_case("test"))
                .map(|a| a.command.clone())
                .unwrap_or_default();
            let test_cmd = cfg
                .actions
                .iter()
                .find(|a| {
                    a.icon.eq_ignore_ascii_case("test") || a.label.eq_ignore_ascii_case("test")
                })
                .map(|a| a.command.clone())
                .unwrap_or_default();
            self.overlay_ui
                .local_env_setup_input
                .update(cx, |inp, cx| inp.set_value(cfg.setup, window, cx));
            self.overlay_ui
                .local_env_run_input
                .update(cx, |inp, cx| inp.set_value(run_cmd, window, cx));
            self.overlay_ui
                .local_env_test_input
                .update(cx, |inp, cx| inp.set_value(test_cmd, window, cx));
        }
        cx.notify();
    }

    pub(crate) fn save_local_env_editor_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let mut cfg = cnx_runtime::worktree::load_local_environment_config(&ws);
        cfg.setup = self
            .overlay_ui
            .local_env_setup_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let run_cmd = self
            .overlay_ui
            .local_env_run_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let test_cmd = self
            .overlay_ui
            .local_env_test_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let mut actions = Vec::new();
        if !run_cmd.is_empty() {
            actions.push(cnx_runtime::worktree::LocalEnvironmentAction {
                id: "env-run".into(),
                label: "Run".into(),
                command: run_cmd,
                icon: "run".into(),
            });
        }
        if !test_cmd.is_empty() {
            actions.push(cnx_runtime::worktree::LocalEnvironmentAction {
                id: "env-test".into(),
                label: "Test".into(),
                command: test_cmd,
                icon: "test".into(),
            });
        }
        cfg.actions = actions;
        match cnx_runtime::worktree::save_local_environment_config(&ws, &cfg) {
            Ok(path) => {
                self.overlay_ui.local_env_editor_open = false;
                self.status_message = if self.language == Language::Chinese {
                    format!("已保存本地环境配置：{}", path.display())
                } else {
                    format!("Saved local environment config: {}", path.display())
                };
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
            }
        }
        cx.notify();
    }

    pub(crate) fn set_sandbox_mode(
        &mut self,
        mode: cnx_runtime::SandboxMode,
        cx: &mut Context<Self>,
    ) {
        self.preferences.sandbox_mode = mode;
        if self.session.sandbox_mode_override.is_some() {
            self.session.sandbox_mode_override = None;
        }
        if self.project_overrides.sandbox_mode.is_some() {
            self.project_overrides.sandbox_mode = None;
        }
        if mode != cnx_runtime::SandboxMode::ReadOnly {
            self.plan_mode_sessions.remove(&self.session.id);
        }
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn set_sandbox_allow_network(&mut self, allow: bool, cx: &mut Context<Self>) {
        let store = cnx_app::global_deployment_store();
        let policy = store.policy();
        if policy.managed
            && (policy.is_field_locked("network")
                || (policy.network.mode == cnx_protocol::NetworkMode::AirGapped && allow))
        {
            self.settings_ui.settings_error = self
                .tr(
                    "该设置已被企业部署策略锁定",
                    "This setting is locked by the managed deployment policy",
                )
                .into();
            cx.notify();
            return;
        }
        self.preferences.sandbox_allow_network = allow;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn set_sandbox_backend(
        &mut self,
        backend: cnx_runtime::SandboxBackend,
        cx: &mut Context<Self>,
    ) {
        self.preferences.sandbox_backend = backend;
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn prune_ephemeral_blank_draft_sessions(&mut self) {
        let active_id = self.session.id.clone();
        let stale_ids: Vec<String> = self
            .conversations
            .iter()
            .filter(|item| item.id != active_id)
            .filter_map(|item| {
                let id = item.id.as_str();
                if self.is_session_executing(id) || self.session_has_unsent_draft_payload(id) {
                    return None;
                }
                let is_blank = if let Some(sess) = self.session_history.get(id) {
                    sess.is_ephemeral_blank_skeleton()
                } else if let Some(sum) = self.session_summaries.get(id) {
                    sum.message_count == 0
                        && !sum.pinned
                        && !sum.archived
                        && sum.worktree_branch.is_none()
                        && cnx_protocol::is_default_new_task_title(&sum.title)
                } else {
                    false
                };
                is_blank.then(|| item.id.clone())
            })
            .collect();
        for id in stale_ids {
            self.discard_session_from_sidebar(&id);
        }
    }

    pub(crate) fn apply_sandbox_allowed_domains(&mut self, cx: &mut Context<Self>) {
        let store = cnx_app::global_deployment_store();
        let policy = store.policy();
        if policy.managed && policy.is_field_locked("network") {
            let msg = self
                .tr(
                    "该设置已被企业部署策略锁定",
                    "This setting is locked by the managed deployment policy",
                )
                .to_string();
            self.settings_ui.settings_error = msg.clone();
            self.push_toast(
                crate::toast_stack::ToastKind::Error,
                self.tr("白名单被锁定", "Allowlist locked").to_string(),
                Some(msg),
                cx,
            );
            self.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
            cx.notify();
            return;
        }
        let Some(ph) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let raw = ph.sandbox_domains_input.read(cx).value().to_string();
        let mut domains: Vec<String> = Vec::new();
        let mut invalid_tokens: Vec<String> = Vec::new();
        for token in raw
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let stripped = token
                .strip_prefix("https://")
                .or_else(|| token.strip_prefix("http://"))
                .unwrap_or(token)
                .trim_end_matches('/');
            let candidate = stripped.to_ascii_lowercase();
            let valid = !candidate.is_empty()
                && !candidate.contains('/')
                && candidate.contains('.')
                && !candidate.starts_with('.')
                && !candidate.ends_with('.')
                && candidate
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '*'));
            if !valid {
                invalid_tokens.push(token.to_string());
            } else if !domains.contains(&candidate) {
                domains.push(candidate);
            }
        }
        if !invalid_tokens.is_empty() {
            let bad = invalid_tokens.join(", ");
            let msg = if self.language == Language::Chinese {
                format!(
                    "域名格式无效：{bad}。请仅填写纯域名或通配符（如 github.com、*.npmjs.org），多个域名用逗号分隔。"
                )
            } else {
                format!(
                    "Invalid domain pattern(s): {bad}. Enter hostnames or wildcards like github.com, *.npmjs.org."
                )
            };
            self.settings_ui.settings_error = msg.clone();
            self.push_toast(
                crate::toast_stack::ToastKind::Error,
                self.tr("域名格式错误", "Invalid domain format").to_string(),
                Some(msg),
                cx,
            );
            self.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
            cx.notify();
            return;
        }
        if policy.managed && !policy.network.allow_hosts.is_empty() {
            domains.retain(|domain| {
                policy
                    .network
                    .allow_hosts
                    .iter()
                    .any(|rule| cnx_protocol::host_matches_rule(domain, rule))
            });
        }
        let count = domains.len();
        let preview = domains.join(", ");
        self.preferences.sandbox_allowed_domains = domains;
        self.settings_ui.settings_saved = true;
        self.settings_ui.settings_error.clear();
        self.persist_active_session();
        let summary = if count == 0 {
            self.tr(
                "已清空沙箱出站域名白名单（允许全部出站联网）",
                "Cleared sandbox domain allowlist (all outbound hosts allowed)",
            )
            .to_string()
        } else if self.language == Language::Chinese {
            format!("已保存并应用 {count} 条出站域名白名单：{preview}")
        } else {
            format!("Saved and applied {count} allowed domain(s): {preview}")
        };
        self.status_message = summary.clone();
        self.push_toast(
            crate::toast_stack::ToastKind::Success,
            self.tr("白名单已应用", "Allowlist applied").to_string(),
            Some(summary),
            cx,
        );
        self.notify_domains(crate::ui_state::DOMAIN_SETTINGS, cx);
        cx.notify();
    }

    pub(crate) fn apply_session_budget(&mut self, cx: &mut Context<Self>) {
        let Some(ph) = self.policy_hooks.inputs.as_ref() else {
            return;
        };
        let raw = ph.session_budget_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            self.preferences.session_budget_usd = None;
            self.settings_ui.settings_error.clear();
            self.settings_ui.settings_saved = true;
            self.persist_active_session();
            cx.notify();
            return;
        }
        match raw.parse::<f64>() {
            Ok(val) if val > 0.0 && val.is_finite() => {
                self.preferences.session_budget_usd = Some(val);
                self.settings_ui.settings_error.clear();
                self.settings_ui.settings_saved = true;
                self.persist_active_session();
            }
            _ => {
                self.settings_ui.settings_error = self
                    .tr(
                        "请输入有效的正数预算上限（美元），或留空表示不限制。",
                        "Enter a valid positive USD budget cap, or leave empty for unlimited.",
                    )
                    .into();
            }
        }
        cx.notify();
    }

    pub(crate) fn set_max_agent_iterations(&mut self, max_iters: usize, cx: &mut Context<Self>) {
        self.preferences.max_agent_iterations = if max_iters == 0 {
            0
        } else {
            max_iters.clamp(5, 500)
        };
        self.persist_active_session();
        cx.notify();
    }

    pub fn start_devcontainer_action(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let Some(spec) = self
            .ws_ops
            .detected_devcontainer
            .clone()
            .or_else(|| cnx_runtime::discover_devcontainer(&ws))
        else {
            self.ws_ops.worktree_notice = self
                .tr(
                    "未检测到 .devcontainer/devcontainer.json",
                    "No .devcontainer/devcontainer.json found",
                )
                .into();
            cx.notify();
            return;
        };
        if self.ws_ops.devcontainer_busy {
            return;
        }
        self.ws_ops.detected_devcontainer = Some(spec.clone());
        self.ws_ops.devcontainer_busy = true;
        self.ws_ops.worktree_notice = self
            .tr("正在启动 DevContainer...", "Starting DevContainer...")
            .into();
        let task = self
            .runtime
            .spawn(async move { cnx_runtime::start_or_attach_devcontainer(&ws, &spec).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.ws_ops.devcontainer_busy = false;
                match res {
                    Ok(Ok(cfg)) => {
                        if let Some(sr) = this.sync_remote.inputs.as_ref() {
                            let (t_in, d_in) = (
                                sr.direct_remote_target_input.clone(),
                                sr.direct_remote_dir_input.clone(),
                            );
                            t_in.update(cx, |i, cx| i.set_value(cfg.target.clone(), window, cx));
                            d_in.update(cx, |i, cx| {
                                i.set_value(cfg.remote_workdir.clone(), window, cx)
                            });
                        }
                        this.project_overrides.direct_remote_override = Some(cfg.clone());
                        this.persist_active_session();
                        this.ws_ops.worktree_notice = format!(
                            "DevContainer attached for project ({} -> {})",
                            cfg.target, cfg.remote_workdir
                        );
                    }
                    Ok(Err(err)) => this.ws_ops.worktree_notice = err.to_string(),
                    Err(err) => this.ws_ops.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn stop_devcontainer_action(&mut self, cx: &mut Context<Self>) {
        if self.ws_ops.devcontainer_busy {
            return;
        }
        let ws = self.active_workspace_dir();
        self.ws_ops.devcontainer_busy = true;
        let task = self
            .runtime
            .spawn(async move { cnx_runtime::stop_devcontainer(&ws).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.ws_ops.devcontainer_busy = false;
                match res {
                    Ok(Ok(())) => {
                        let eff = this.effective_direct_remote();
                        if eff.mode == cnx_runtime::DirectRemoteMode::DockerExec
                            && eff.target.starts_with("codex-devc-")
                        {
                            this.effective_direct_remote_mut().enabled = false;
                            this.persist_active_session();
                        }
                        this.ws_ops.worktree_notice = this
                            .tr("已停止并移除 DevContainer", "Stopped DevContainer")
                            .into();
                    }
                    Ok(Err(err)) => this.ws_ops.worktree_notice = err.to_string(),
                    Err(err) => this.ws_ops.worktree_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn toggle_message_pin(&mut self, msg_id: &str, cx: &mut Context<Self>) {
        let Some(msg) = self.session.messages.iter_mut().find(|m| m.id == msg_id) else {
            return;
        };
        msg.pinned = !msg.pinned;
        let pinned_now = msg.pinned;
        let _ = desktop_state::toggle_pinned_message_id(
            &mut self.preferences.pinned_message_ids,
            &self.session.id,
            msg_id,
        );
        self.status_message = if pinned_now {
            self.tr(
                "已固定此消息：/compact 时将原样保留",
                "Message pinned: preserved verbatim across /compact",
            )
            .into()
        } else {
            self.tr("已取消消息固定", "Unpinned message").into()
        };
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn fork_from_message(
        &mut self,
        msg_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let Some(pos) = self.session.messages.iter().position(|m| m.id == msg_id) else {
            return;
        };
        self.persist_active_session();
        let new_id = desktop_state::new_id();
        let mut forked = self.session.fork(new_id.clone(), self.session.engine);
        forked.messages.truncate(pos + 1);
        forked.title = format!(
            "{} {}",
            self.session.title,
            self.tr("(节点分支)", "(Branch)")
        );
        self.session_summaries.insert(
            new_id.clone(),
            desktop_state::SessionSummary::from_session(&forked),
        );
        self.session_history.insert(new_id.clone(), forked.clone());
        self.conversations.insert(
            0,
            ConversationItem {
                id: new_id.clone(),
                title: forked.title,
                is_active: false,
            },
        );
        let _ = self.switch_to_session(&new_id, window, cx);
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    pub(crate) fn start_edit_user_message(
        &mut self,
        msg_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let Some(msg) = self
            .session
            .messages
            .iter()
            .find(|m| m.id == msg_id)
            .cloned()
        else {
            return;
        };
        let sid = self.session.id.clone();
        if let Some(skills) = msg.skills.filter(|v| !v.is_empty()) {
            self.draft_state.draft_skills.insert(sid.clone(), skills);
        }
        if let Some(files) = msg.files.filter(|v| !v.is_empty()) {
            self.draft_state.draft_files.insert(sid.clone(), files);
        }
        if let Some(images) = msg.images.filter(|v| !v.is_empty()) {
            self.draft_state.draft_images.insert(sid, images);
        }
        self.overlay_ui.editing_message_id = Some(msg.id);
        self.input_state.update(cx, |input, cx| {
            input.set_value(msg.content, window, cx);
            input.focus(window, cx);
        });
        self.notify_composer(cx);
        cx.notify();
    }

    pub(crate) fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay_ui.palette_open = true;
        self.overlay_ui.palette_selected = 0;
        self.overlay_ui.palette_query.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn adjust_ui_zoom_action(&mut self, delta: Option<i8>, cx: &mut Context<Self>) {
        let next = match delta {
            Some(d) => {
                (i16::from(self.preferences.ui_font_size_px) + i16::from(d)).clamp(11, 22) as u8
            }
            None => 14,
        };
        if self.preferences.ui_font_size_px != next {
            self.preferences.ui_font_size_px = next;
            self.persist_active_session();
        }
        self.status_message = if self.language == Language::Chinese {
            format!("界面字号：{next}px")
        } else {
            format!("UI zoom: {next}px")
        };
        cx.notify();
    }

    pub(crate) fn apply_code_block_to_file_action(
        &mut self,
        rel_path: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        let ws = self.active_workspace_dir();
        match crate::file_browser::write_code_block_to_workspace(&ws, &rel_path, &code) {
            Ok(_) => {
                *self.caches.file_tree_cache.borrow_mut() = None;
                self.status_message = if self.language == Language::Chinese {
                    format!("已应用代码块到 {rel_path}")
                } else {
                    format!("Applied code block to {rel_path}")
                };
                self.refresh_review(cx);
            }
            Err(err) => {
                self.status_message = format!("Apply code block failed: {err:#}");
            }
        }
        cx.notify();
    }

    pub(crate) fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay_ui.palette_open = false;
        // Never keep a stale query around: reopening the palette must start from a clean search.
        self.overlay_ui.palette_query.update(cx, |input, cx| {
            input.clean(window, cx);
        });
        self.overlay_ui.palette_selected = 0;
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn toggle_shortcuts_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.aux_ui.shortcuts_modal_open = !self.aux_ui.shortcuts_modal_open;
        if self.aux_ui.shortcuts_modal_open {
            self.aux_ui.shortcuts_filter_input.update(cx, |i, cx| {
                i.clean(window, cx);
                i.focus(window, cx);
            });
        } else {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn shortcut_cheatsheet_rows(
        &self,
        query: &str,
    ) -> Vec<(&'static str, &'static str, String)> {
        let is_zh = self.language == Language::Chinese;
        let ov = &self.preferences.keybinding_overrides;
        let active = |key: &str, def: &str| -> String {
            ov.get(key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(def)
                .to_string()
        };
        let mut rows: Vec<(&'static str, &'static str, String)> = vec![
            (
                if is_zh {
                    "导航与面板"
                } else {
                    "Navigation & Panels"
                },
                if is_zh { "新建对话" } else { "New Task" },
                active("new_task", primary_key!("n")),
            ),
            (
                if is_zh {
                    "导航与面板"
                } else {
                    "Navigation & Panels"
                },
                if is_zh {
                    "任务监控中心切换分组"
                } else {
                    "Activity Center Task Group Jump"
                },
                "shift-up / shift-down".into(),
            ),
            (
                if is_zh {
                    "导航与面板"
                } else {
                    "Navigation & Panels"
                },
                if is_zh {
                    "打开命令面板"
                } else {
                    "Command Palette"
                },
                active("toggle_search", primary_key!("k")),
            ),
            (
                if is_zh {
                    "导航与面板"
                } else {
                    "Navigation & Panels"
                },
                if is_zh {
                    "显示/隐藏侧栏"
                } else {
                    "Toggle Sidebar"
                },
                active("toggle_sidebar", primary_key!("b")),
            ),
            (
                if is_zh {
                    "导航与面板"
                } else {
                    "Navigation & Panels"
                },
                if is_zh {
                    "切换研发 / 办公研究模式"
                } else {
                    "Toggle Coding / Office & Research Mode"
                },
                active(
                    "toggle_workbench_mode",
                    crate::ui_primitives::default_toggle_workbench_mode_combo(),
                ),
            ),
            (
                if is_zh {
                    "导航与面板"
                } else {
                    "Navigation & Panels"
                },
                if is_zh {
                    "快捷键速查表"
                } else {
                    "Keyboard Shortcuts Cheat Sheet"
                },
                primary_key!("/").into(),
            ),
            (
                if is_zh {
                    "导航与面板"
                } else {
                    "Navigation & Panels"
                },
                if is_zh {
                    "打开设置"
                } else {
                    "Open Settings"
                },
                active("settings", primary_key!(",")),
            ),
            (
                if is_zh {
                    "导航与面板"
                } else {
                    "Navigation & Panels"
                },
                if is_zh {
                    "放大 / 缩小 / 重置字号"
                } else {
                    "Zoom In / Out / Reset"
                },
                format!(
                    "{} / {} / {}",
                    primary_key!("="),
                    primary_key!("-"),
                    primary_key!("0")
                ),
            ),
            (
                if is_zh {
                    "对话与输入"
                } else {
                    "Composer & Thread"
                },
                if is_zh {
                    "聚焦输入框"
                } else {
                    "Focus Composer"
                },
                active("focus_composer", primary_key!("l")),
            ),
            (
                if is_zh {
                    "对话与输入"
                } else {
                    "Composer & Thread"
                },
                if is_zh {
                    "反向搜索历史提示词"
                } else {
                    "Reverse Prompt History Search"
                },
                "ctrl-r".into(),
            ),
            (
                if is_zh {
                    "对话与输入"
                } else {
                    "Composer & Thread"
                },
                if is_zh {
                    "会话内文本查找"
                } else {
                    "Find in Thread"
                },
                primary_key!("f").into(),
            ),
            (
                if is_zh {
                    "对话与输入"
                } else {
                    "Composer & Thread"
                },
                if is_zh {
                    "切换计划模式"
                } else {
                    "Toggle Plan Mode"
                },
                active("toggle_plan_mode", primary_key!("shift-p")),
            ),
            (
                if is_zh {
                    "对话与输入"
                } else {
                    "Composer & Thread"
                },
                if is_zh {
                    "粘贴剪贴板图片"
                } else {
                    "Paste Image"
                },
                active("paste_image", primary_key!("shift-v")),
            ),
            (
                if is_zh {
                    "代码审查与终端"
                } else {
                    "Review & Terminal"
                },
                if is_zh {
                    "打开/关闭代码审查"
                } else {
                    "Toggle Review Panel"
                },
                active("toggle_review", primary_key!("shift-d")),
            ),
            (
                if is_zh {
                    "代码审查与终端"
                } else {
                    "Review & Terminal"
                },
                if is_zh {
                    "打开/关闭 PTY 终端"
                } else {
                    "Toggle PTY Terminal"
                },
                active("toggle_terminal", primary_key!("j")),
            ),
            (
                if is_zh {
                    "代码审查与终端"
                } else {
                    "Review & Terminal"
                },
                if is_zh {
                    "撕离 / 归位独立终端窗口"
                } else {
                    "Tear Off / Dock Terminal Window"
                },
                active(
                    "detach_terminal",
                    crate::ui_primitives::default_detach_terminal_combo(),
                ),
            ),
            (
                if is_zh {
                    "代码审查与终端"
                } else {
                    "Review & Terminal"
                },
                if is_zh {
                    "撕离 / 归位独立检视窗口"
                } else {
                    "Tear Off / Dock Inspector Window"
                },
                active(
                    "detach_review",
                    crate::ui_primitives::default_detach_review_combo(),
                ),
            ),
            (
                if is_zh {
                    "代码审查与终端"
                } else {
                    "Review & Terminal"
                },
                if is_zh {
                    "对话岛 / 终端岛 / 检视岛 循环切换焦点"
                } else {
                    "Cycle Focus: Conversation / Terminal / Inspector"
                },
                format!(
                    "{} / {}",
                    active(
                        "focus_next_island",
                        crate::ui_primitives::default_focus_next_island_combo(),
                    ),
                    active(
                        "focus_prev_island",
                        crate::ui_primitives::default_focus_prev_island_combo(),
                    )
                ),
            ),
            (
                if is_zh {
                    "代码审查与终端"
                } else {
                    "Review & Terminal"
                },
                if is_zh {
                    "终端内左右 / 上下二叉分屏"
                } else {
                    "Terminal Binary Split (Right / Down)"
                },
                if cfg!(target_os = "macos") {
                    "cmd-d / cmd-shift-d"
                } else {
                    "ctrl-shift-d / ctrl-alt-d"
                }
                .into(),
            ),
            (
                if is_zh {
                    "代码审查与终端"
                } else {
                    "Review & Terminal"
                },
                if is_zh {
                    "终端分屏窗格焦点切换"
                } else {
                    "Cycle Terminal Split Pane Focus"
                },
                if cfg!(target_os = "macos") {
                    "cmd-] / cmd-["
                } else {
                    "alt-] / alt-["
                }
                .into(),
            ),
            (
                if is_zh {
                    "代码审查与终端"
                } else {
                    "Review & Terminal"
                },
                if is_zh {
                    "Diff 上一/下一 Hunk"
                } else {
                    "Prev / Next Diff Hunk"
                },
                "alt-up / alt-down".into(),
            ),
            (
                if is_zh {
                    "运行控制"
                } else {
                    "Execution Control"
                },
                if is_zh {
                    "紧急停止当前运行"
                } else {
                    "Emergency Stop Run"
                },
                if cfg!(target_os = "macos") {
                    "cmd-shift-escape"
                } else {
                    "ctrl-alt-escape"
                }
                .into(),
            ),
            (
                if is_zh {
                    "运行控制"
                } else {
                    "Execution Control"
                },
                if is_zh {
                    "关闭弹窗 / 返回输入"
                } else {
                    "Dismiss Overlay"
                },
                "escape".into(),
            ),
        ];
        let q = query.trim().to_lowercase();
        if !q.is_empty() {
            rows.retain(|(cat, lbl, combo)| {
                cnx_protocol::util::contains_ignore_case(cat, &q)
                    || cnx_protocol::util::contains_ignore_case(lbl, &q)
                    || cnx_protocol::util::contains_ignore_case(combo, &q)
            });
        }
        rows
    }

    pub(crate) fn palette_items(&self, cx: &App) -> Arc<Vec<command_palette::PaletteItem>> {
        let query = self.overlay_ui.palette_query.read(cx).value().to_string();
        let is_zh = self.language == Language::Chinese;
        let cache_sig = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            query.hash(&mut hasher);
            is_zh.hash(&mut hasher);
            self.workspace_dir.hash(&mut hasher);
            self.session.id.hash(&mut hasher);
            self.session.title.hash(&mut hasher);
            self.session.messages.len().hash(&mut hasher);
            self.session.updated_at.hash(&mut hasher);
            self.session.archived.hash(&mut hasher);
            self.review.branches.len().hash(&mut hasher);
            for b in &self.review.branches {
                b.hash(&mut hasher);
            }
            let enabled_models = self.provider_ui.provider_registry.enabled_models();
            enabled_models.len().hash(&mut hasher);
            for m in enabled_models {
                m.key.hash(&mut hasher);
                m.display_name.hash(&mut hasher);
            }
            self.project_nav.project_tree_groups.len().hash(&mut hasher);
            for g in &self.project_nav.project_tree_groups {
                g.root.hash(&mut hasher);
                g.name.hash(&mut hasher);
                g.threads.len().hash(&mut hasher);
                for t in &g.threads {
                    t.id.hash(&mut hasher);
                    t.title.hash(&mut hasher);
                    t.archived.hash(&mut hasher);
                }
            }
            self.session_history.len().hash(&mut hasher);
            let mut hist_acc = 0u64;
            for s in self.session_history.values() {
                if s.id == self.session.id {
                    continue;
                }
                let mut h = std::collections::hash_map::DefaultHasher::new();
                s.id.hash(&mut h);
                s.title.hash(&mut h);
                s.messages.len().hash(&mut h);
                s.updated_at.hash(&mut h);
                s.archived.hash(&mut h);
                hist_acc = hist_acc.wrapping_add(h.finish());
            }
            hist_acc.hash(&mut hasher);
            self.skill_prompt.custom_prompts.len().hash(&mut hasher);
            for p in &self.skill_prompt.custom_prompts {
                p.name.hash(&mut hasher);
            }
            self.skill_registry.all().len().hash(&mut hasher);
            hasher.finish()
        };

        if let Some((sig, cached)) = self.caches.palette_items_cache.borrow().as_ref() {
            if *sig == cache_sig {
                return Arc::clone(cached);
            }
        }

        let models: Vec<(String, String)> = self
            .provider_ui
            .provider_registry
            .enabled_models()
            .into_iter()
            .map(|m| {
                let src = self.provider_ui.provider_registry.source_label(&m.source);
                (m.key.clone(), format!("{} · {src}", m.display_name))
            })
            .collect();
        let mut loaded: HashMap<PathBuf, Vec<&Session>> = HashMap::new();
        let mut active_sessions: Vec<&Session> = self
            .session_history
            .values()
            .filter(|s| s.id != self.session.id)
            .collect();
        active_sessions.push(&self.session);
        loaded.insert(self.workspace_dir.clone(), active_sessions);
        let built = Arc::new(command_palette::search_palette_items_extended(
            &query,
            is_zh,
            &models,
            &self.review.branches,
            &self.project_nav.project_tree_groups,
            &loaded,
            crate::workbench::slash_commands::BUILTIN_SLASH_COMMANDS,
            &self.skill_prompt.custom_prompts,
            self.skill_registry.all(),
        ));
        *self.caches.palette_items_cache.borrow_mut() = Some((cache_sig, Arc::clone(&built)));
        built
    }

    pub(crate) fn activate_selected_palette_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.palette_items(cx);
        if items.is_empty() {
            return;
        }
        let idx = self.overlay_ui.palette_selected.min(items.len() - 1);
        let chosen = items[idx].clone();
        self.activate_palette_item(chosen, window, cx);
    }

    pub(crate) fn activate_palette_item(
        &mut self,
        item: command_palette::PaletteItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay_ui.palette_open = false;
        match item.kind {
            command_palette::PaletteItemKind::Action(act) => match act {
                command_palette::PaletteAction::NewTask => self.new_conversation(window, cx),
                command_palette::PaletteAction::NewWorktree => {
                    self.new_worktree_conversation(window, cx)
                }
                command_palette::PaletteAction::TogglePlanMode => self.toggle_plan_mode(cx),
                command_palette::PaletteAction::ToggleConversationOnly => {
                    self.toggle_conversation_only_mode(cx)
                }
                command_palette::PaletteAction::ToggleReview => self.toggle_review(window, cx),
                command_palette::PaletteAction::ToggleTerminal => self.toggle_terminal(cx),
                command_palette::PaletteAction::OpenSettings => {
                    self.settings_ui.show_settings = true;
                    cx.notify();
                }
                command_palette::PaletteAction::CompactSession => {
                    self.compact_active_session(None, cx)
                }
                command_palette::PaletteAction::PopoutDiff => {
                    popout_window::open_popout_diff(self.active_workspace_dir(), self.language, cx);
                }
                command_palette::PaletteAction::PopoutThread => {
                    popout_window::open_popout_thread(
                        self.session.title.clone(),
                        self.session.messages.clone(),
                        self.language,
                        cx,
                    );
                }
                command_palette::PaletteAction::ToggleDetachTerminal => {
                    self.toggle_detach_terminal_action(cx);
                }
                command_palette::PaletteAction::ToggleDetachSidePane => {
                    self.toggle_detach_side_pane_action(cx);
                }
                command_palette::PaletteAction::CycleIslandFocus => {
                    self.cycle_workspace_island_focus(1, window, cx);
                }
                command_palette::PaletteAction::OpenInIde => {
                    let targets = open_external::cached_available_targets();
                    if let Some(target) = targets.first().copied() {
                        if let Err(err) =
                            open_external::open_workspace_in(target, &self.active_workspace_dir())
                        {
                            self.run_error = Some(err.to_string());
                        }
                    }
                    cx.notify();
                }
                command_palette::PaletteAction::OpenInNewWindow => {
                    let ws = self.active_workspace_dir();
                    if let Ok(exe) = std::env::current_exe() {
                        if let Err(err) = std::process::Command::new(exe)
                            .arg("--new-window")
                            .arg("--workspace")
                            .arg(&ws)
                            .spawn()
                        {
                            self.run_error = Some(err.to_string());
                        } else {
                            self.status_message = if self.language == Language::Chinese {
                                format!("已在新窗口打开工作区：{}", ws.display())
                            } else {
                                format!("Opened workspace in new window: {}", ws.display())
                            };
                        }
                    }
                    cx.notify();
                }
                command_palette::PaletteAction::SetSandbox(mode) => self.set_sandbox_mode(mode, cx),
                command_palette::PaletteAction::SetReasoning(effort) => {
                    self.set_reasoning_effort(effort, cx)
                }
                command_palette::PaletteAction::ToggleFastMode => self.cycle_service_tier(cx),
                command_palette::PaletteAction::RunDoctor => self.run_doctor_command(true, cx),
                command_palette::PaletteAction::TogglePerformanceHud => {
                    self.preferences.performance_hud_enabled =
                        !self.preferences.performance_hud_enabled;
                    self.persist_active_session();
                    let enabled = crate::diagnostics::performance_hud_visible(
                        self.preferences.performance_hud_enabled,
                    );
                    let message = if self.language == Language::Chinese {
                        if enabled {
                            "已开启性能调试浮层"
                        } else {
                            "已关闭性能调试浮层"
                        }
                    } else if enabled {
                        "Performance HUD enabled"
                    } else {
                        "Performance HUD disabled"
                    };
                    self.status_message = message.to_string();
                    cx.notify();
                }
                command_palette::PaletteAction::CopyDebugInfo => {
                    self.copy_local_diagnostic_report_action(window, cx);
                }
                command_palette::PaletteAction::ShowShortcuts => {
                    self.toggle_shortcuts_modal(window, cx)
                }
                command_palette::PaletteAction::ZoomIn => self.adjust_ui_zoom_action(Some(1), cx),
                command_palette::PaletteAction::ZoomOut => self.adjust_ui_zoom_action(Some(-1), cx),
                command_palette::PaletteAction::ZoomReset => self.adjust_ui_zoom_action(None, cx),
                command_palette::PaletteAction::DuplicateThread => {
                    self.duplicate_active_session_action(window, cx)
                }
                command_palette::PaletteAction::OpenAdvancedGitTools => {
                    self.review_ui.review_visible = true;
                    self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                    self.review_ui.review_advanced_git_open = true;
                    self.ensure_review_advanced_inputs(window, cx);
                    self.notify_review(cx);
                }
                command_palette::PaletteAction::OpenMoreGitHubTools => {
                    self.review_ui.review_visible = true;
                    self.overlay_ui.right_panel_tab = RightPanelTab::GitHub;
                    self.gh.gh_more_tools_open = true;
                    self.ensure_gh_more_tools_inputs(window, cx);
                    self.notify_review(cx);
                }
                command_palette::PaletteAction::OpenEngineeringTools => {
                    self.review_ui.review_visible = true;
                    self.overlay_ui.right_panel_tab = RightPanelTab::Problems;
                    self.ws_ops.problems_more_tools_open = true;
                    self.ensure_problems_tools_inputs(window, cx);
                    if self.dev_tools.workspace_tasks.is_empty() {
                        self.refresh_workspace_tasks_action(cx);
                    }
                    self.notify_review(cx);
                }
                command_palette::PaletteAction::ToggleMoreFileTools => {
                    self.review_ui.review_visible = true;
                    self.overlay_ui.right_panel_tab = RightPanelTab::Files;
                    self.dev_tools.file_more_tools_open = !self.dev_tools.file_more_tools_open;
                    self.notify_review(cx);
                }
                command_palette::PaletteAction::OpenWorkspaceMaintenance(kind) => {
                    self.review_ui.review_visible = true;
                    self.overlay_ui.right_panel_tab = RightPanelTab::Files;
                    match kind {
                        command_palette::PaletteWorkspaceMaintenance::EnvEditor => {
                            self.toggle_env_editor_action(cx);
                        }
                        command_palette::PaletteWorkspaceMaintenance::WorkspaceStats => {
                            self.dev_tools.workspace_stats_open =
                                !self.dev_tools.workspace_stats_open;
                            if self.dev_tools.workspace_stats_open
                                && self.dev_tools.workspace_stats.is_none()
                            {
                                self.refresh_workspace_stats_action(cx);
                            }
                        }
                        command_palette::PaletteWorkspaceMaintenance::Dependencies => {
                            self.dev_tools.ws_deps_open = !self.dev_tools.ws_deps_open;
                            if self.dev_tools.ws_deps_open
                                && self.dev_tools.ws_deps_report.is_none()
                            {
                                self.inspect_workspace_deps_action(cx);
                            }
                        }
                        command_palette::PaletteWorkspaceMaintenance::BuildCaches => {
                            self.dev_tools.ws_caches_open = !self.dev_tools.ws_caches_open;
                            if self.dev_tools.ws_caches_open && self.dev_tools.ws_caches.is_empty()
                            {
                                self.scan_workspace_caches_action(cx);
                            }
                        }
                    }
                    self.notify_review(cx);
                }
                command_palette::PaletteAction::CloneGitHubRepo => {
                    self.open_clone_repo_modal(None, window, cx);
                    return;
                }
            },
            command_palette::PaletteItemKind::Model { key } => {
                self.select_managed_model(&key, window, cx);
            }
            command_palette::PaletteItemKind::Branch { name } => {
                self.switch_review_branch(name, cx);
            }
            command_palette::PaletteItemKind::Thread { root, session_id } => {
                self.open_project_thread(root, Some(session_id), false, false, cx);
            }
            command_palette::PaletteItemKind::SlashCommand { cmd } => {
                let next = format!("/{cmd} ");
                self.input_state.update(cx, |i, cx| {
                    i.set_value(next.clone(), window, cx);
                    i.focus(window, cx);
                });
                self.draft_state
                    .drafts
                    .insert(self.session.id.clone(), next);
            }
            command_palette::PaletteItemKind::Prompt { name } => {
                if let Some((idx, tmpl)) = self
                    .skill_prompt
                    .custom_prompts
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p.name == name)
                    .map(|(i, p)| (i, p.clone()))
                {
                    if !cnx_runtime::extract_template_variables(&tmpl.body).is_empty() {
                        self.skill_prompt.prompt_library_open = true;
                        self.select_prompt_library_template(idx, window, cx);
                        return;
                    }
                    let current = self.input_state.read(cx).value().to_string();
                    let next = if current.trim().is_empty() {
                        tmpl.body
                    } else {
                        format!("{}\n\n{}", current.trim_end(), tmpl.body)
                    };
                    self.input_state.update(cx, |i, cx| {
                        i.set_value(next.clone(), window, cx);
                        i.focus(window, cx);
                    });
                    self.draft_state
                        .drafts
                        .insert(self.session.id.clone(), next);
                }
            }
            command_palette::PaletteItemKind::Skill { id } => {
                let current = self.input_state.read(cx).value().to_string();
                let next = if current.trim().is_empty() {
                    format!("${id} ")
                } else {
                    format!("{} ${id} ", current.trim_end())
                };
                self.input_state.update(cx, |i, cx| {
                    i.set_value(next.clone(), window, cx);
                    i.focus(window, cx);
                });
                self.draft_state
                    .drafts
                    .insert(self.session.id.clone(), next);
            }
            command_palette::PaletteItemKind::CloneGitHub { url } => {
                self.open_clone_repo_modal(Some(url), window, cx);
                return;
            }
        }
        self.focus_composer(window, cx);
    }

    pub(crate) fn open_inbox_item(
        &mut self,
        inbox_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self
            .auto_state
            .automation_inbox
            .iter()
            .position(|i| i.id == inbox_id)
        else {
            return;
        };
        self.auto_state.automation_inbox[pos].unread = false;
        let session_id = self.auto_state.automation_inbox[pos].session_id.clone();
        self.persist_active_session();
        self.activate_conversation(&session_id, window, cx);
    }

    pub(crate) fn begin_inbox_apply_review(
        &mut self,
        inbox_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self
            .auto_state
            .automation_inbox
            .iter()
            .find(|i| i.id == inbox_id)
            .cloned()
        else {
            return;
        };
        if item.worktree_path.is_none() || item.base_branch.is_none() {
            return;
        }
        self.auto_state.inbox_apply_confirm = Some(inbox_id.to_string());
        self.open_inbox_item(inbox_id, window, cx);
        self.status_message = self
            .tr(
                "请先审查该自动化结果的变更，再在收件箱确认应用到目标分支。",
                "Review the automation changes, then confirm applying them from the Inbox.",
            )
            .into();
        cx.notify();
    }

    pub(crate) fn cancel_inbox_apply(&mut self, cx: &mut Context<Self>) {
        self.auto_state.inbox_apply_confirm = None;
        cx.notify();
    }

    pub(crate) fn apply_inbox_worktree(&mut self, inbox_id: &str, cx: &mut Context<Self>) {
        if self.auto_state.inbox_apply_confirm.as_deref() != Some(inbox_id) {
            self.run_error = Some(
                self.tr(
                    "请先点击“审查并应用”查看变更，再确认应用到目标分支。",
                    "Review the changes with “Review & Apply”, then confirm applying them to the target branch.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let Some(item) = self
            .auto_state
            .automation_inbox
            .iter()
            .find(|i| i.id == inbox_id)
            .cloned()
        else {
            return;
        };
        let (Some(wt_path), Some(base_branch)) =
            (item.worktree_path.clone(), item.base_branch.clone())
        else {
            return;
        };
        self.auto_state.inbox_apply_confirm = None;
        let target_repo = match self
            .auto_state
            .automations
            .iter()
            .find(|j| j.id == item.automation_id)
            .and_then(|j| j.workspace_dir.as_deref())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                self.session_ref(&item.session_id)
                    .and_then(|s| s.cwd.as_deref())
                    .map(PathBuf::from)
                    .filter(|p| p.is_dir())
            }) {
            Some(repo) => repo,
            None => {
                self.run_error = Some(
                    self.tr(
                        "目标仓库目录不存在或未记录，已阻止应用变更。",
                        "Target repository directory is missing or unknown; applying changes was blocked.",
                    )
                    .into(),
                );
                cx.notify();
                return;
            }
        };
        match cnx_runtime::worktree::apply_worktree_to_base(
            std::path::Path::new(&wt_path),
            &target_repo,
            &base_branch,
        ) {
            Ok(res) => {
                self.status_message = if self.language == Language::Chinese {
                    format!(
                        "已应用自动化结果（{} 个文件）到 {base_branch}",
                        res.applied_files
                    )
                } else {
                    format!(
                        "Applied automation ({} file(s)) to {base_branch}",
                        res.applied_files
                    )
                };
                self.refresh_review(cx);
                cx.notify();
            }
            Err(err) => {
                self.run_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub(crate) fn archive_inbox_item(&mut self, inbox_id: &str, cx: &mut Context<Self>) {
        if let Some(item) = self
            .auto_state
            .automation_inbox
            .iter_mut()
            .find(|i| i.id == inbox_id)
        {
            item.archived = true;
            item.unread = false;
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn mark_all_inbox_read(&mut self, cx: &mut Context<Self>) {
        if mark_all_inbox_items_read(&mut self.auto_state.automation_inbox) > 0 {
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn archive_read_inbox_items(&mut self, cx: &mut Context<Self>) {
        if archive_read_inbox_items_vec(&mut self.auto_state.automation_inbox) > 0 {
            self.persist_active_session();
            cx.notify();
        }
    }

    pub(crate) fn run_automation_now(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(idx) = self.auto_state.automations.iter().position(|j| j.id == id) {
            self.trigger_automation_job(idx, cx);
        }
    }

    pub(crate) fn dry_run_automation(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(job) = self
            .auto_state
            .automations
            .iter()
            .find(|j| j.id == id)
            .cloned()
        else {
            return;
        };
        let target_ws = match job
            .workspace_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(dir) => {
                let path = PathBuf::from(dir);
                if !path.is_dir() {
                    self.auto_state.automation_error = if self.language == Language::Chinese {
                        format!("Dry-Run 已阻塞：目标工作目录不存在（{dir}）")
                    } else {
                        format!(
                            "Dry-Run blocked: configured workspace directory is missing ({dir})"
                        )
                    };
                    cx.notify();
                    return;
                }
                path
            }
            None => self.workspace_dir.clone(),
        };
        let dry_id = desktop_state::new_id();
        let mut session = Session::new(dry_id.clone(), format!("[Dry-Run] {}", job.name));
        session.dry_run = true;
        session.set_engine(self.preferences.engine);
        session.initiator = cnx_protocol::SessionInitiator::Automation;
        session.initiator_label = Some(format!("{} (Dry-Run)", job.name));
        session.cwd = Some(target_ws.to_string_lossy().into_owned());
        session.model = job.model.clone();
        self.plan_mode_sessions.insert(dry_id.clone());
        self.session_summaries.insert(
            dry_id.clone(),
            desktop_state::SessionSummary::from_session(&session),
        );
        self.session_history.insert(dry_id.clone(), session);
        self.conversations.insert(
            0,
            ConversationItem {
                id: dry_id.clone(),
                title: format!("[Dry-Run] {}", job.name),
                is_active: false,
            },
        );
        let dry_prompt = format!(
            "[Dry-Run Read-Only Preview — DO NOT modify files or run mutating commands; analyze and summarize proposed actions only]\n\n{}",
            job.effective_prompt_with_memory()
        );
        self.auto_state
            .automation_run_starts
            .insert(dry_id.clone(), desktop_state::now());
        self.submit_prompt_for_session(
            dry_id.clone(),
            dry_prompt,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            cx,
        );
        if let Some(run) = self.active_runs.get_mut(&dry_id) {
            run.automation_source = Some((job.id, job.name.clone()));
        }
        self.status_message = if self.language == Language::Chinese {
            format!("已启动只读 Dry-Run 试跑：{}", job.name)
        } else {
            format!("Started read-only Dry-Run for: {}", job.name)
        };
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    pub fn apply_automation_template(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tpl) = BUILTIN_AUTOMATION_TEMPLATES.get(idx) else {
            return;
        };
        let is_zh = self.language == Language::Chinese;
        let name = if is_zh { tpl.name_zh } else { tpl.name_en };
        let prompt = if is_zh { tpl.prompt_zh } else { tpl.prompt_en };
        self.ensure_automation_inputs(window, cx);
        self.auto_state.automation_editing = None;
        self.auto_state.automation_form = true;
        self.auto_state.automation_error.clear();
        self.auto_state.automation_schedule_kind = tpl.schedule_kind;
        self.auto_state.automation_trigger_kind = tpl.trigger_kind;
        self.auto_state.automation_use_worktree = tpl.use_worktree;
        self.auto_state.automation_reuse_thread = false;
        self.auto_state.automation_form_workspace =
            Some(self.active_workspace_dir().to_string_lossy().into_owned());
        self.auto_state.automation_form_model = None;
        self.auto_state.automation_form_effort = None;
        if let Some(a) = self.auto_state.inputs.as_ref() {
            let (n_in, p_in, m_in, c_in, f_in) = (
                a.automation_name.clone(),
                a.automation_prompt.clone(),
                a.automation_minutes.clone(),
                a.automation_cron_input.clone(),
                a.automation_trigger_filter_input.clone(),
            );
            n_in.update(cx, |i, cx| i.set_value(name, window, cx));
            p_in.update(cx, |i, cx| i.set_value(prompt, window, cx));
            m_in.update(cx, |i, cx| i.set_value(tpl.minutes.to_string(), window, cx));
            c_in.update(cx, |i, cx| i.set_value(tpl.cron_expr, window, cx));
            f_in.update(cx, |i, cx| i.set_value("", window, cx));
        }
        cx.notify();
    }

    pub fn toggle_automations_paused_all(&mut self, cx: &mut Context<Self>) {
        self.preferences.automations_paused_all = !self.preferences.automations_paused_all;
        self.auto_state.automation_gh_notice = if self.preferences.automations_paused_all {
            self.tr(
                "已全局暂停所有后台自动化调度",
                "Paused all background automation schedules",
            )
            .into()
        } else {
            self.tr(
                "已恢复后台自动化调度",
                "Resumed background automation schedules",
            )
            .into()
        };
        self.persist_active_session();
        cx.notify();
    }

    pub fn cycle_automation_quiet_hours(&mut self, cx: &mut Context<Self>) {
        self.preferences.automation_quiet_hours = match self.preferences.automation_quiet_hours {
            None => Some((23, 8)),
            Some((23, 8)) => Some((22, 7)),
            Some(_) => None,
        };
        self.auto_state.automation_gh_notice = match self.preferences.automation_quiet_hours {
            Some((s, e)) => format!("Quiet hours active: {s:02}:00–{e:02}:00"),
            None => self
                .tr("已关闭自动化静默时段", "Disabled automation quiet hours")
                .into(),
        };
        self.persist_active_session();
        cx.notify();
    }

    pub(crate) fn export_automations_bundle_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let autos = self.auto_state.automations.clone();
        let count = autos.len();
        let worker = cx.background_executor().spawn(async move {
            let dir = ws.join(".codex");
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("automations.json");
            let json = desktop_state::export_automations_json(&autos)?;
            std::fs::write(&path, json)?;
            anyhow::Ok(path)
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(path) => {
                        this.auto_state.automation_gh_notice = if this.language == Language::Chinese
                        {
                            format!("已导出 {count} 条自动化到 {}", path.display())
                        } else {
                            format!("Exported {count} automations to {}", path.display())
                        };
                    }
                    Err(err) => {
                        this.auto_state.automation_gh_notice = format!("Export failed: {err:#}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn import_automations_bundle_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.active_workspace_dir();
        let path = ws.join(".codex").join("automations.json");
        let read_path = path.clone();
        let read_task = cx
            .background_executor()
            .spawn(async move { read_text_file_bounded(&read_path, 4 * 1024 * 1024) });
        cx.spawn(async move |this, cx| {
            let read_result = read_task.await;
            let _ = this.update(cx, |this, cx| {
                let raw = match read_result {
                    Ok(s) => s,
                    Err(err) => {
                        this.auto_state.automation_gh_notice =
                            format!("Read {} failed: {err}", path.display());
                        cx.notify();
                        return;
                    }
                };
                match desktop_state::merge_imported_automations(
                    &mut this.auto_state.automations,
                    &raw,
                ) {
                    Ok(added) => {
                        this.persist_active_session();
                        this.auto_state.automation_gh_notice = if this.language == Language::Chinese
                        {
                            format!("已从 {} 导入 {added} 条新自动化", path.display())
                        } else {
                            format!("Imported {added} new automation(s) from {}", path.display())
                        };
                    }
                    Err(err) => {
                        this.auto_state.automation_gh_notice = format!("Import failed: {err:#}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_conversation_only_mode(&mut self, cx: &mut Context<Self>) {
        if let Some((saved_left, saved_right)) = self.aux_ui.conversation_only_saved_chrome.take() {
            if !self.sidebar.sidebar_visible && !self.review_ui.review_visible {
                self.sidebar.sidebar_visible = saved_left;
                self.review_ui.review_visible = saved_right;
                self.status_message = self
                    .tr(
                        "已退出纯对话专注模式，恢复侧栏布局",
                        "Exited Conversation-Only Focus mode",
                    )
                    .into();
                cx.notify();
                return;
            }
        }
        let cur_left = self.sidebar.sidebar_visible;
        let cur_right = self.review_ui.review_visible;
        if cur_left || cur_right {
            self.aux_ui.conversation_only_saved_chrome = Some((cur_left, cur_right));
            self.sidebar.sidebar_visible = false;
            self.review_ui.review_visible = false;
            self.status_message = self
                .tr(
                    "已进入纯对话专注模式 (⌘⇧O / Ctrl+X O 恢复)",
                    "Entered Conversation-Only Focus mode (⌘⇧O / Ctrl+X O to restore)",
                )
                .into();
        } else {
            self.sidebar.sidebar_visible = true;
            self.status_message = self.tr("已恢复侧栏视图", "Restored sidebar chrome").into();
        }
        cx.notify();
    }

    pub(crate) fn rebuild_manifest_extension_slots(&mut self) {
        use crate::extension_slots::{
            sanitize_extension_icon, ExtensionHostLifecycle, ExtensionSlotDescriptor,
            ExtensionSlotSurface, ExtensionUnreadBadge,
        };
        let mut built = Vec::new();
        if let Some(ref snap) = self.codex_eco.codex_plugins {
            for plug in &snap.plugins {
                let effective_enabled = self
                    .preferences
                    .codex_plugin_overrides
                    .get(&plug.id)
                    .copied()
                    .unwrap_or(plug.enabled_in_codex_config);
                if !effective_enabled {
                    continue;
                }
                let ext_id = format!("plugin:{}", plug.id);
                let default_icon = match plug
                    .manifest
                    .interface
                    .as_ref()
                    .and_then(|i| i.category.as_deref())
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "git" | "scm" | "vcs" => "git-branch",
                    "web" | "browser" | "search" => "globe",
                    "data" | "database" | "sql" => "database",
                    "terminal" | "shell" | "cli" => "terminal",
                    "security" | "policy" => "shield",
                    _ => "puzzle",
                };
                for contrib in &plug.manifest.extension_slots {
                    let parsed_surface = match contrib.slot.trim().to_ascii_lowercase().as_str() {
                        "composer.status" | "composer_status" | "status" => {
                            Some(ExtensionSlotSurface::ComposerStatus)
                        }
                        "nav.primary" | "nav_primary" | "nav" | "sidebar" => {
                            Some(ExtensionSlotSurface::NavPrimary)
                        }
                        "composer.mention" | "composer_mention" | "mention" => {
                            Some(ExtensionSlotSurface::ComposerMention)
                        }
                        _ => None,
                    };
                    let Some(slot_surface) = parsed_surface else {
                        continue;
                    };
                    let icon_raw = contrib.icon.as_deref().unwrap_or(default_icon);
                    let icon_name = sanitize_extension_icon(icon_raw).to_string();
                    let badge = match contrib.badge_count {
                        Some(0) | None => ExtensionUnreadBadge::None,
                        Some(n) => ExtensionUnreadBadge::Count(n),
                    };
                    let display_title = contrib
                        .title
                        .clone()
                        .or_else(|| {
                            plug.manifest
                                .interface
                                .as_ref()
                                .and_then(|i| i.display_name.clone())
                        })
                        .unwrap_or_else(|| plug.name.clone());
                    built.push(ExtensionSlotDescriptor {
                        extension_id: ext_id.clone(),
                        slot: slot_surface,
                        title: display_title.clone(),
                        subtitle: contrib
                            .subtitle
                            .clone()
                            .or_else(|| Some(plug.version.clone())),
                        icon_name,
                        status_pill_text: Some(
                            contrib.status_text.clone().unwrap_or(display_title),
                        ),
                        mention_trigger: Some(
                            contrib
                                .mention_trigger
                                .clone()
                                .unwrap_or_else(|| plug.id.clone()),
                        ),
                        badge,
                        lifecycle: ExtensionHostLifecycle::Running,
                    });
                }
            }
        }
        self.aux_ui.extension_slots = built;
    }

    pub(crate) fn effective_extension_slots(
        &self,
        surface: crate::extension_slots::ExtensionSlotSurface,
    ) -> Vec<crate::extension_slots::ExtensionSlotDescriptor> {
        use crate::extension_slots::{
            ExtensionHostLifecycle, ExtensionSlotDescriptor, ExtensionSlotSurface,
            ExtensionUnreadBadge,
        };
        let mut declared_plugin_ids: HashSet<String> = HashSet::new();
        for s in &self.aux_ui.extension_slots {
            declared_plugin_ids.insert(s.extension_id.clone());
        }
        let mut out: Vec<ExtensionSlotDescriptor> = self
            .aux_ui
            .extension_slots
            .iter()
            .filter(|s| s.slot == surface)
            .map(|s| {
                let mut cloned = s.clone();
                if self
                    .aux_ui
                    .stopped_extension_ids
                    .contains(&cloned.extension_id)
                {
                    cloned.lifecycle = ExtensionHostLifecycle::Stopped;
                }
                cloned
            })
            .collect();

        for (srv_id, srv_name, tool_cnt, connected) in self.mcp_manager.server_summaries() {
            let ext_id = format!("mcp:{srv_id}");
            let lifecycle = if !connected || self.aux_ui.stopped_extension_ids.contains(&ext_id) {
                ExtensionHostLifecycle::Stopped
            } else {
                ExtensionHostLifecycle::Running
            };
            if surface == ExtensionSlotSurface::ComposerStatus {
                out.push(ExtensionSlotDescriptor {
                    extension_id: ext_id,
                    slot: surface,
                    title: srv_name.clone(),
                    subtitle: Some(format!("{tool_cnt} tools")),
                    icon_name: "cpu".into(),
                    status_pill_text: Some(format!("{srv_name} · {tool_cnt}")),
                    mention_trigger: Some(srv_id),
                    badge: if connected {
                        ExtensionUnreadBadge::None
                    } else {
                        ExtensionUnreadBadge::Dot
                    },
                    lifecycle,
                });
            }
        }

        for plug in self
            .preferences
            .installed_plugins
            .iter()
            .filter(|p| p.enabled)
            .take(6)
        {
            let ext_id = format!("plugin:{}", plug.id);
            if declared_plugin_ids.contains(&ext_id) {
                continue;
            }
            let lifecycle = if self.aux_ui.stopped_extension_ids.contains(&ext_id) {
                ExtensionHostLifecycle::Stopped
            } else {
                ExtensionHostLifecycle::Running
            };
            if matches!(
                surface,
                ExtensionSlotSurface::ComposerStatus | ExtensionSlotSurface::ComposerMention
            ) {
                let plug_name = cnx_runtime::builtin_plugin_catalog()
                    .into_iter()
                    .find(|item| item.id == plug.id)
                    .map(|item| {
                        if self.language == Language::Chinese {
                            item.name_zh
                        } else {
                            item.name
                        }
                    })
                    .unwrap_or_else(|| plug.id.clone());
                out.push(ExtensionSlotDescriptor {
                    extension_id: ext_id,
                    slot: surface,
                    title: plug_name.clone(),
                    subtitle: Some(plug.version.clone()),
                    icon_name: "puzzle".into(),
                    status_pill_text: Some(plug_name.clone()),
                    mention_trigger: Some(plug.id.clone()),
                    badge: ExtensionUnreadBadge::None,
                    lifecycle,
                });
            }
        }
        out
    }

    pub(crate) fn reload_extension_slot(&mut self, extension_id: String, cx: &mut Context<Self>) {
        self.aux_ui.stopped_extension_ids.remove(&extension_id);
        if let Some(mcp_id) = extension_id.strip_prefix("mcp:") {
            let server_id = mcp_id.to_string();
            let ext_id = extension_id.clone();
            self.aux_ui
                .reconnecting_extension_ids
                .insert(ext_id.clone());
            self.restart_mcp_server(&server_id, cx);
            let manager = self.mcp_manager.clone();
            let is_zh = self.language == Language::Chinese;
            let title = self
                .preferences
                .mcp_servers
                .iter()
                .find(|s| s.id == server_id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| server_id.clone());
            let connecting_msg = if is_zh {
                format!("{title} 正在重新连接…")
            } else {
                format!("{title} reconnecting…")
            };
            self.status_message = connecting_msg;
            cx.spawn(async move |this, cx| {
                let mut outcome: Option<Result<(), String>> = None;
                for _ in 0..80 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
                    match manager.status(&server_id) {
                        cnx_runtime::mcp::McpServerStatus::Connected { .. } => {
                            outcome = Some(Ok(()));
                            break;
                        }
                        cnx_runtime::mcp::McpServerStatus::Error(err) => {
                            outcome = Some(Err(err));
                            break;
                        }
                        cnx_runtime::mcp::McpServerStatus::InvalidConfig(issues) => {
                            outcome = Some(Err(issues
                                .iter()
                                .map(|i| i.message.clone())
                                .collect::<Vec<_>>()
                                .join("; ")));
                            break;
                        }
                        _ => {}
                    }
                }
                let _ = this.update(cx, |this, cx| {
                    this.aux_ui.reconnecting_extension_ids.remove(&ext_id);
                    match outcome {
                        Some(Ok(())) => {
                            this.aux_ui.stopped_extension_ids.remove(&ext_id);
                            let msg = if this.language == Language::Chinese {
                                format!("{title} 已恢复连接")
                            } else {
                                format!("{title} reconnected")
                            };
                            this.push_toast(
                                crate::toast_stack::ToastKind::Success,
                                msg.clone(),
                                None,
                                cx,
                            );
                            this.status_message = msg;
                        }
                        Some(Err(err)) => {
                            this.aux_ui.stopped_extension_ids.insert(ext_id.clone());
                            let first_line = err
                                .lines()
                                .map(str::trim)
                                .find(|l| !l.is_empty())
                                .unwrap_or(&err)
                                .chars()
                                .take(160)
                                .collect::<String>();
                            let msg = if this.language == Language::Chinese {
                                format!("{title} 重新连接失败：{first_line}。请检查配置或点击「重试」。")
                            } else {
                                format!("{title} reconnect failed: {first_line}. Check the configuration or click Retry.")
                            };
                            this.push_toast(
                                crate::toast_stack::ToastKind::Error,
                                msg.clone(),
                                None,
                                cx,
                            );
                            this.status_message = msg;
                        }
                        None => {
                            this.aux_ui.stopped_extension_ids.insert(ext_id.clone());
                            let msg = if this.language == Language::Chinese {
                                format!("{title} 重新连接超时，请点击「重试」。")
                            } else {
                                format!("{title} reconnect timed out; click Retry.")
                            };
                            this.status_message = msg;
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        } else if extension_id.starts_with("plugin:") {
            self.refresh_codex_ecosystem(cx);
        }
        let msg = if self.language == Language::Chinese {
            format!("已重新加载扩展宿主 `{extension_id}`")
        } else {
            format!("Reloaded extension host `{extension_id}`")
        };
        self.push_toast(crate::toast_stack::ToastKind::Info, msg.clone(), None, cx);
        self.status_message = msg;
        cx.notify();
    }

    pub(crate) fn takeover_remote_continuity_session(
        &mut self,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let _ = swap_active_session(
            &mut self.session,
            &mut self.session_history,
            &mut self.session_summaries,
            &session_id,
        );
        for item in &mut self.conversations {
            item.is_active = item.id == self.session.id;
        }
        self.settings_ui.show_settings = false;
        self.unread_completed_sessions.remove(&self.session.id);
        self.scroll_ui.scroll_pinned = true;
        self.scroll_ui.transcript_list.scroll_to_end();
        let msg = if self.language == Language::Chinese {
            format!("已从远程进度无缝接管会话「{}」", self.session.title)
        } else {
            format!(
                "Took over active session \"{}\" from remote progress",
                self.session.title
            )
        };
        self.push_toast(
            crate::toast_stack::ToastKind::Success,
            msg.clone(),
            None,
            cx,
        );
        self.status_message = msg;
        self.notify_transcript(cx);
        cx.notify();
    }
}

pub(crate) fn thread_find_matching_ids(
    messages: &[cnx_runtime::Message],
    query: &str,
) -> Vec<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    messages
        .iter()
        .filter(|m| m.role != cnx_runtime::Role::System)
        .filter(|m| {
            cnx_protocol::util::contains_ignore_case(&m.content, &q)
                || m.reasoning
                    .as_deref()
                    .is_some_and(|r| cnx_protocol::util::contains_ignore_case(r, &q))
                || m.tool_calls.as_deref().is_some_and(|calls| {
                    calls
                        .iter()
                        .any(|t| cnx_protocol::util::contains_ignore_case(&t.name, &q))
                })
                || m.tool_result
                    .as_ref()
                    .is_some_and(|res| cnx_protocol::util::contains_ignore_case(&res.output, &q))
        })
        .map(|m| m.id.clone())
        .collect()
}

pub(crate) fn archive_read_inbox_items_vec(
    items: &mut [desktop_state::AutomationInboxItem],
) -> usize {
    let mut changed = 0usize;
    for item in items.iter_mut() {
        if !item.archived && !item.unread {
            item.archived = true;
            changed += 1;
        }
    }
    changed
}

pub(crate) fn push_nav_history(stack: &mut Vec<String>, id: &str) {
    if stack.last().is_some_and(|last| last == id) {
        return;
    }
    stack.push(id.to_string());
    if stack.len() > 50 {
        let excess = stack.len() - 50;
        stack.drain(..excess);
    }
}

pub(crate) fn should_collapse_pasted_text(text: &str) -> bool {
    text.chars().count() > 5_000 || text.lines().count() > 120
}

pub(crate) fn swap_active_session(
    active: &mut Session,
    history: &mut HashMap<String, Session>,
    summaries: &mut HashMap<String, desktop_state::SessionSummary>,
    target_id: &str,
) -> bool {
    if active.id == target_id {
        return true;
    }
    let Some(next) = history.remove(target_id) else {
        return false;
    };
    let prev = std::mem::replace(active, next);
    let prev_id = prev.id.clone();
    summaries.insert(
        prev_id.clone(),
        desktop_state::SessionSummary::from_session(&prev),
    );
    history.insert(prev_id, prev);
    true
}

fn this_notify_composer_and_root(app: &mut PiDesktopApp, cx: &mut Context<PiDesktopApp>) {
    app.notify_composer(cx);
    cx.notify();
}

#[cfg(test)]
mod attachment_tests {
    use super::{
        classify_attachment_paths, format_attachment_feedback, format_drop_preview_feedback, fs,
        preview_attachment_drop, try_wrap_selection_with_pasted_url, ClassifiedAttachment,
        MAX_IMAGE_ATTACHMENT_BYTES,
    };

    #[test]
    fn image_attachment_fingerprint_tracks_content_and_mime() {
        let img = cnx_runtime::ImageAttachment {
            mime_type: "image/png".to_string(),
            data_base64: "AAAA".to_string(),
            width: Some(32),
            height: Some(32),
        };
        let same = img.clone();
        let diff_data = cnx_runtime::ImageAttachment {
            data_base64: "BBBB".to_string(),
            ..img.clone()
        };
        let diff_mime = cnx_runtime::ImageAttachment {
            mime_type: "image/jpeg".to_string(),
            ..img.clone()
        };
        let fp = crate::PiDesktopApp::image_attachment_fingerprint(&img);
        assert_eq!(fp, crate::PiDesktopApp::image_attachment_fingerprint(&same));
        assert_ne!(
            fp,
            crate::PiDesktopApp::image_attachment_fingerprint(&diff_data)
        );
        assert_ne!(
            fp,
            crate::PiDesktopApp::image_attachment_fingerprint(&diff_mime)
        );
    }

    #[test]
    fn wraps_non_url_selection_as_markdown_link_on_http_paste() {
        let text = "See official docs for details";
        let start = text.find("official docs").unwrap();
        let end = start + "official docs".len();
        let (wrapped, cursor) =
            try_wrap_selection_with_pasted_url(text, start..end, " https://openai.com/codex ")
                .expect("should wrap selection");
        assert_eq!(
            wrapped,
            "See [official docs](https://openai.com/codex) for details"
        );
        assert_eq!(
            &wrapped[..cursor],
            "See [official docs](https://openai.com/codex)"
        );

        // Selecting an existing URL should replace rather than double-wrap.
        let with_url = "Visit https://old.example.com now";
        let u_start = with_url.find("https://").unwrap();
        let u_end = u_start + "https://old.example.com".len();
        assert!(try_wrap_selection_with_pasted_url(
            with_url,
            u_start..u_end,
            "https://new.example.com"
        )
        .is_none());
        assert!(try_wrap_selection_with_pasted_url(text, start..start, "https://x.com").is_none());
        assert!(try_wrap_selection_with_pasted_url(text, start..end, "not a url").is_none());
    }

    #[test]
    fn classify_handles_workspace_file_external_text_image_dir_and_binary() {
        let ws = tempfile::tempdir().expect("ws tempdir");
        let ext = tempfile::tempdir().expect("ext tempdir");

        let sub = ws.path().join("sub");
        fs::create_dir_all(&sub).expect("create sub");
        let ws_file = sub.join("hello.rs");
        fs::write(&ws_file, "fn main() {}\n").expect("write ws file");

        let ext_txt = ext.path().join("notes.log");
        fs::write(&ext_txt, "line 1\nline 2\n").expect("write ext txt");

        let ext_img = ext.path().join("shot.jpg");
        fs::write(&ext_img, b"fake-jpeg-bytes").expect("write ext img");

        let ext_bmp = ext.path().join("icon.BMP");
        fs::write(&ext_bmp, b"fake-bmp-bytes").expect("write ext bmp");

        let ext_big_img = ext.path().join("huge.png");
        fs::File::create(&ext_big_img)
            .expect("create big img")
            .set_len(MAX_IMAGE_ATTACHMENT_BYTES + 1)
            .expect("set_len");

        let ext_pdf = ext.path().join("doc.pdf");
        fs::write(&ext_pdf, b"%PDF-1.7\x00binary").expect("write ext pdf");

        let ext_dir = ext.path().join("folder");
        fs::create_dir_all(&ext_dir).expect("create folder");

        let batch = classify_attachment_paths(
            ws.path(),
            &[
                ws_file,
                ext_txt,
                ext_img,
                ext_bmp,
                ext_big_img,
                ext_pdf,
                ext_dir,
            ],
        );
        assert_eq!(batch.skipped_folder_entries, 1);
        assert_eq!(batch.skipped_oversized_images, 1);
        assert_eq!(batch.skipped_unsupported, 1);
        assert_eq!(
            batch.items,
            vec![
                ClassifiedAttachment::WorkspaceFile("sub/hello.rs".to_string()),
                ClassifiedAttachment::ExternalTextChip {
                    display_name: "notes.log".to_string(),
                    content: "line 1\nline 2\n".to_string(),
                },
                ClassifiedAttachment::Image {
                    bytes: b"fake-jpeg-bytes".to_vec(),
                    fmt: "jpeg".to_string(),
                },
                ClassifiedAttachment::Image {
                    bytes: b"fake-bmp-bytes".to_vec(),
                    fmt: "bmp".to_string(),
                },
            ]
        );
    }

    #[test]
    fn classify_and_preview_external_video_as_unsupported_video() {
        let ws = tempfile::tempdir().expect("ws tempdir");
        let ext = tempfile::tempdir().expect("ext tempdir");
        let video = ext.path().join("clip.mp4");
        fs::write(&video, b"\x00\x00\x00\x18ftypmp42").expect("write video");
        let txt = ext.path().join("notes.txt");
        fs::write(&txt, "hello").expect("write text");

        let batch = classify_attachment_paths(ws.path(), std::slice::from_ref(&video));
        assert_eq!(batch.skipped_video_files, 1);
        assert_eq!(batch.skipped_unsupported, 0);
        assert!(batch.items.is_empty());

        let preview = preview_attachment_drop(ws.path(), std::slice::from_ref(&video));
        assert!(!preview.is_acceptable());
        let (acceptable, msg) = format_drop_preview_feedback(&preview, true).expect("video hint");
        assert!(!acceptable);
        assert!(msg.contains("暂不支持视频文件"));

        let mixed = preview_attachment_drop(ws.path(), &[video, txt]);
        assert!(mixed.is_acceptable());
        let (acceptable, msg) = format_drop_preview_feedback(&mixed, true).expect("mixed hint");
        assert!(acceptable);
        assert!(msg.contains("视频文件"));

        let feedback = format_attachment_feedback(0, 0, 0, 0, 1, true).expect("video notice");
        assert!(feedback.contains("视频文件暂不支持（1 个）"));
        assert!(!feedback.contains("二进制或空文件"));
    }

    #[test]
    fn format_attachment_feedback_silent_when_clean_and_explains_skips() {
        assert_eq!(format_attachment_feedback(3, 0, 0, 0, 0, true), None);
        assert_eq!(format_attachment_feedback(0, 0, 0, 0, 0, false), None);

        let partial = format_attachment_feedback(2, 1, 1, 1, 1, true).expect("partial notice");
        assert!(partial.contains("已添加 2 个附件"));
        assert!(partial.contains("1 个文件夹条目"));
        assert!(partial.contains("1 张图片超过 20 MB"));
        assert!(partial.contains("视频文件暂不支持（1 个）"));
        assert!(partial.contains("1 个不支持的文件类型或空文件"));

        let none_added = format_attachment_feedback(0, 0, 0, 2, 0, false).expect("skip notice");
        assert!(none_added.starts_with("No attachments added:"));
        assert!(none_added.contains("2 unsupported file type(s) or empty file(s)"));
    }

    fn build_test_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = Vec::new();
        let mut cd = Vec::new();
        for &(name, payload) in entries {
            let local_offset = zip.len() as u32;
            let nb = name.as_bytes();
            zip.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            zip.extend_from_slice(&20u16.to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(&0u32.to_le_bytes());
            zip.extend_from_slice(&0u32.to_le_bytes());
            zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(nb);
            zip.extend_from_slice(payload);

            cd.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_offset.to_le_bytes());
            cd.extend_from_slice(nb);
        }
        let cd_offset = zip.len() as u32;
        let cd_size = cd.len() as u32;
        let count = entries.len() as u16;
        zip.extend_from_slice(&cd);
        zip.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&count.to_le_bytes());
        zip.extend_from_slice(&count.to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip
    }

    #[test]
    fn classify_extracts_external_pdf_docx_and_xlsx_into_text_chips() {
        let ws = tempfile::tempdir().expect("ws tempdir");
        let ext = tempfile::tempdir().expect("ext tempdir");

        let pdf_path = ext.path().join("brief.pdf");
        let sample_pdf = b"%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>\nendobj\n\
4 0 obj\n<< /Length 43 >>\nstream\nBT /F1 12 Tf 72 720 Td (Hello PDF Drop) Tj ET\nendstream\nendobj\n%%EOF\n";
        fs::write(&pdf_path, sample_pdf).expect("write pdf");

        let docx_path = ext.path().join("spec.docx");
        let docx_bytes = build_test_stored_zip(&[(
            "word/document.xml",
            b"<w:document><w:body><w:p><w:r><w:t>Hello DOCX Drop</w:t></w:r></w:p></w:body></w:document>",
        )]);
        fs::write(&docx_path, docx_bytes).expect("write docx");

        let xlsx_path = ext.path().join("kpi.xlsx");
        let xlsx_bytes = build_test_stored_zip(&[(
            "xl/worksheets/sheet1.xml",
            b"<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>Metric</t></is></c></row><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>99.9</t></is></c></row></sheetData></worksheet>",
        )]);
        fs::write(&xlsx_path, xlsx_bytes).expect("write xlsx");

        let batch = classify_attachment_paths(ws.path(), &[pdf_path, docx_path, xlsx_path]);
        assert_eq!(batch.skipped_unsupported, 0);
        assert_eq!(batch.items.len(), 3);
        match &batch.items[0] {
            ClassifiedAttachment::ExternalTextChip {
                display_name,
                content,
            } => {
                assert_eq!(display_name, "brief.pdf");
                assert!(content.contains("Hello PDF Drop"), "got: {content:?}");
            }
            other => panic!("expected ExternalTextChip for pdf, got {other:?}"),
        }
        match &batch.items[1] {
            ClassifiedAttachment::ExternalTextChip {
                display_name,
                content,
            } => {
                assert_eq!(display_name, "spec.docx");
                assert!(content.contains("Hello DOCX Drop"), "got: {content:?}");
            }
            other => panic!("expected ExternalTextChip for docx, got {other:?}"),
        }
        match &batch.items[2] {
            ClassifiedAttachment::ExternalTextChip {
                display_name,
                content,
            } => {
                assert_eq!(display_name, "kpi.xlsx");
                assert!(content.contains("Metric") && content.contains("99.9"));
            }
            other => panic!("expected ExternalTextChip for xlsx, got {other:?}"),
        }
    }

    #[test]
    fn classify_expands_dropped_directories_with_relative_names() {
        let ws = tempfile::tempdir().expect("ws tempdir");
        let ext = tempfile::tempdir().expect("ext tempdir");

        let ws_dir = ws.path().join("pkg");
        fs::create_dir_all(ws_dir.join("nested")).expect("create ws dir");
        fs::write(ws_dir.join("mod.rs"), "pub mod a;\n").expect("write mod");
        fs::write(ws_dir.join("nested/helper.rs"), "pub fn help() {}\n").expect("write helper");
        fs::write(ws_dir.join(".DS_Store"), b"junk").expect("write ds_store");
        fs::create_dir_all(ws_dir.join("node_modules/dep")).expect("create node_modules");
        fs::write(
            ws_dir.join("node_modules/dep/index.js"),
            "module.exports = 1;",
        )
        .expect("write node_modules file");

        let ext_dir = ext.path().join("bundle");
        fs::create_dir_all(ext_dir.join("sub")).expect("create ext dir");
        fs::write(ext_dir.join("readme.txt"), "hello bundle\n").expect("write readme");
        fs::write(ext_dir.join("sub/note.txt"), "nested note\n").expect("write note");
        fs::write(ext_dir.join("Thumbs.db"), b"junk").expect("write thumbs");

        let batch = classify_attachment_paths(ws.path(), &[ws_dir, ext_dir]);
        assert_eq!(batch.skipped_folder_entries, 0);
        assert_eq!(batch.skipped_unsupported, 0);
        assert_eq!(
            batch.items,
            vec![
                ClassifiedAttachment::WorkspaceFile("pkg/mod.rs".to_string()),
                ClassifiedAttachment::WorkspaceFile("pkg/nested/helper.rs".to_string()),
                ClassifiedAttachment::ExternalTextChip {
                    display_name: "bundle/readme.txt".to_string(),
                    content: "hello bundle\n".to_string(),
                },
                ClassifiedAttachment::ExternalTextChip {
                    display_name: "bundle/sub/note.txt".to_string(),
                    content: "nested note\n".to_string(),
                },
            ]
        );
    }

    #[test]
    fn classify_extracts_external_pptx_into_text_chip() {
        let ws = tempfile::tempdir().expect("ws tempdir");
        let ext = tempfile::tempdir().expect("ext tempdir");
        let pptx_path = ext.path().join("deck.pptx");
        let slide_xml = b"<p:sld><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Hello PPTX Drop</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>";
        let pptx_bytes = build_test_stored_zip(&[("ppt/slides/slide1.xml", slide_xml)]);
        fs::write(&pptx_path, pptx_bytes).expect("write pptx");

        let batch = classify_attachment_paths(ws.path(), &[pptx_path]);
        assert_eq!(batch.skipped_unsupported, 0);
        match &batch.items[0] {
            ClassifiedAttachment::ExternalTextChip {
                display_name,
                content,
            } => {
                assert_eq!(display_name, "deck.pptx");
                assert!(content.contains("Hello PPTX Drop"), "got: {content:?}");
            }
            other => panic!("expected ExternalTextChip for pptx, got {other:?}"),
        }
    }
}
