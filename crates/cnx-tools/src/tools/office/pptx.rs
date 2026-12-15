//! Pure-Rust zero-dependency PowerPoint (.pptx / ECMA-376 PresentationML) reader & writer.
//!
//! - `PptxReader` (`pptx_read`): Streams `ppt/presentation.xml`, `ppt/slides/slide*.xml`,
//!   and `ppt/notesSlides/notesSlide*.xml` to extract titles, body text, DrawingML tables,
//!   and speaker notes in true slide presentation order.
//! - `PptxWriter` (`pptx_write`): Generates 16:9 widescreen (`12192000 x 6858000` EMU)
//!   business presentations with 5 structured layouts (Cover, Section, Bullets, TwoColumn,
//!   Table, Closing), adaptive font-size scaling, automatic overflow pagination, and
//!   native speaker notes from Markdown/Marp decks, structured JSON slides, or reports.

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use super::docx::DocxReader;
use super::docx_writer::{
    build_app_props_xml, build_core_props_xml, escape_xml_into, is_pipe_table_separator,
    parse_atx_heading, split_pipe_cells, SimpleZipWriter,
};
use super::slides::{ReportInput, SlidesGenerator};
use super::table::{unicode_width, TableData};
use super::xlsx::{decode_xml_entities_lenient, extract_xml_attr, local_tag_name};
use super::{read_bounded_text_file, WorkspacePath, MAX_OFFICE_TEXT_FILE_BYTES};

const MAX_PPTX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const SLIDE_WIDTH_EMU: i64 = 12_192_000; // 13.333 in (16:9 widescreen)
const SLIDE_HEIGHT_EMU: i64 = 6_858_000; // 7.5 in

// ============================================================================
// 1. PURE-RUST PPTX READER
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PptxSlideContent {
    pub slide_number: usize,
    pub title: String,
    pub body_lines: Vec<String>,
    pub tables: Vec<TableData>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PptxDeckPreview {
    pub slide_count: usize,
    pub slides: Vec<PptxSlideContent>,
}

impl PptxDeckPreview {
    pub fn to_markdown_summary(&self) -> String {
        let mut out = String::new();
        for slide in &self.slides {
            if !out.is_empty() {
                out.push_str("\n---\n\n");
            }
            if slide.title.is_empty() {
                out.push_str(&format!("## Slide {}\n\n", slide.slide_number));
            } else {
                out.push_str(&format!(
                    "## Slide {}: {}\n\n",
                    slide.slide_number, slide.title
                ));
            }
            for line in &slide.body_lines {
                out.push_str("- ");
                out.push_str(line);
                out.push('\n');
            }
            if !slide.body_lines.is_empty() && !slide.tables.is_empty() {
                out.push('\n');
            }
            for tbl in &slide.tables {
                out.push_str(&tbl.to_markdown());
                out.push('\n');
            }
            if let Some(notes) = slide.notes.as_deref().filter(|n| !n.trim().is_empty()) {
                out.push_str(&format!("\n> Speaker Notes: {}\n", notes.trim()));
            }
        }
        out
    }
}

pub struct PptxReader;

impl PptxReader {
    pub fn extract_preview_from_file(path: &Path) -> Result<PptxDeckPreview> {
        let mut file = File::open(path)
            .with_context(|| format!("Cannot open PPTX file: {}", path.display()))?;
        let meta = file
            .metadata()
            .with_context(|| format!("Cannot inspect PPTX file: {}", path.display()))?;
        if meta.len() > MAX_PPTX_FILE_BYTES {
            bail!("PPTX file exceeds 32 MiB limit: {}", path.display());
        }
        let mut buffer = Vec::with_capacity((meta.len() as usize).min(256 * 1024));
        (&mut file)
            .take(MAX_PPTX_FILE_BYTES.saturating_add(1))
            .read_to_end(&mut buffer)?;
        if buffer.len() as u64 > MAX_PPTX_FILE_BYTES {
            bail!("PPTX file exceeds 32 MiB limit: {}", path.display());
        }
        Self::extract_preview_from_bytes(&buffer)
    }

    pub fn extract_preview_from_bytes(bytes: &[u8]) -> Result<PptxDeckPreview> {
        let slide_paths = discover_ordered_slide_paths(bytes);
        if slide_paths.is_empty() {
            bail!("Invalid PPTX archive: no slides found under 'ppt/slides/'");
        }

        let mut slides = Vec::with_capacity(slide_paths.len());
        for (idx, slide_path) in slide_paths.iter().enumerate() {
            let slide_num = idx + 1;
            let Some(raw_slide) = DocxReader::extract_zip_entry(bytes, slide_path) else {
                continue;
            };
            let xml = String::from_utf8(raw_slide).context("PPTX slide XML is not UTF-8")?;
            let (title, body_lines, tables) = parse_slide_xml(&xml);
            let notes = extract_slide_notes(bytes, slide_path, slide_num);
            slides.push(PptxSlideContent {
                slide_number: slide_num,
                title,
                body_lines,
                tables,
                notes,
            });
        }

        Ok(PptxDeckPreview {
            slide_count: slides.len(),
            slides,
        })
    }
}

fn discover_ordered_slide_paths(bytes: &[u8]) -> Vec<String> {
    let mut rel_map: HashMap<String, String> = HashMap::new();
    if let Some(rels_raw) = DocxReader::extract_zip_entry(bytes, "ppt/_rels/presentation.xml.rels")
    {
        if let Ok(rels_xml) = String::from_utf8(rels_raw) {
            let mut pos = 0usize;
            while let Some(rel_lt) = rels_xml[pos..].find('<') {
                let tag_start = pos + rel_lt + 1;
                let Some(rel_gt) = rels_xml[tag_start..].find('>') else {
                    break;
                };
                let tag_raw = &rels_xml[tag_start..tag_start + rel_gt];
                let first_tok = tag_raw.split_whitespace().next().unwrap_or("");
                if !first_tok.starts_with('/') && local_tag_name(first_tok) == "Relationship" {
                    if let (Some(id), Some(target)) = (
                        extract_xml_attr(tag_raw, "Id"),
                        extract_xml_attr(tag_raw, "Target"),
                    ) {
                        let normalized = if let Some(rest) = target.strip_prefix("/ppt/") {
                            format!("ppt/{rest}")
                        } else if let Some(rest) = target.strip_prefix('/') {
                            rest.to_string()
                        } else if target.starts_with("ppt/") {
                            target
                        } else {
                            format!("ppt/{}", target.trim_start_matches("./"))
                        };
                        rel_map.insert(id, normalized);
                    }
                }
                pos = tag_start + rel_gt + 1;
            }
        }
    }

    let mut ordered = Vec::new();
    if let Some(pres_raw) = DocxReader::extract_zip_entry(bytes, "ppt/presentation.xml") {
        if let Ok(pres_xml) = String::from_utf8(pres_raw) {
            let mut pos = 0usize;
            while let Some(rel_lt) = pres_xml[pos..].find('<') {
                let tag_start = pos + rel_lt + 1;
                let Some(rel_gt) = pres_xml[tag_start..].find('>') else {
                    break;
                };
                let tag_raw = &pres_xml[tag_start..tag_start + rel_gt];
                let first_tok = tag_raw.split_whitespace().next().unwrap_or("");
                if !first_tok.starts_with('/') && local_tag_name(first_tok) == "sldId" {
                    if let Some(rid) = extract_xml_attr(tag_raw, "r:id")
                        .or_else(|| extract_xml_attr(tag_raw, "id"))
                    {
                        if let Some(target) = rel_map.get(&rid) {
                            if DocxReader::extract_zip_entry(bytes, target).is_some() {
                                ordered.push(target.clone());
                            }
                        }
                    }
                }
                pos = tag_start + rel_gt + 1;
            }
        }
    }

    if !ordered.is_empty() {
        return ordered;
    }

    for idx in 1..=200 {
        let candidate = format!("ppt/slides/slide{idx}.xml");
        if DocxReader::extract_zip_entry(bytes, &candidate).is_some() {
            ordered.push(candidate);
        } else if idx > 1 {
            break;
        }
    }
    ordered
}

fn extract_slide_notes(bytes: &[u8], slide_path: &str, slide_num: usize) -> Option<String> {
    let slide_file = slide_path.rsplit('/').next().unwrap_or("");
    let rels_path = format!("ppt/slides/_rels/{slide_file}.rels");
    let mut target_notes_path = None;

    if let Some(rels_raw) = DocxReader::extract_zip_entry(bytes, &rels_path) {
        if let Ok(rels_xml) = String::from_utf8(rels_raw) {
            let mut pos = 0usize;
            while let Some(rel_lt) = rels_xml[pos..].find('<') {
                let tag_start = pos + rel_lt + 1;
                let Some(rel_gt) = rels_xml[tag_start..].find('>') else {
                    break;
                };
                let tag_raw = &rels_xml[tag_start..tag_start + rel_gt];
                if tag_raw.contains("notesSlide") {
                    if let Some(target) = extract_xml_attr(tag_raw, "Target") {
                        let resolved = if let Some(rest) = target.strip_prefix("../") {
                            format!("ppt/{rest}")
                        } else if let Some(rest) = target.strip_prefix('/') {
                            rest.to_string()
                        } else {
                            format!("ppt/slides/{target}")
                        };
                        target_notes_path = Some(resolved);
                        break;
                    }
                }
                pos = tag_start + rel_gt + 1;
            }
        }
    }

    let notes_entry =
        target_notes_path.unwrap_or_else(|| format!("ppt/notesSlides/notesSlide{slide_num}.xml"));
    let raw_notes = DocxReader::extract_zip_entry(bytes, &notes_entry)?;
    let notes_xml = String::from_utf8(raw_notes).ok()?;
    let (title, mut lines, _) = parse_slide_xml(&notes_xml);
    if !title.is_empty() && title.parse::<usize>().is_err() {
        lines.insert(0, title);
    }
    // Filter out pure slide-number placeholder tokens
    lines.retain(|l| !l.trim().is_empty() && l.trim().parse::<usize>().is_err());
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn parse_slide_xml(xml: &str) -> (String, Vec<String>, Vec<TableData>) {
    let mut title = String::new();
    let mut body_lines: Vec<String> = Vec::new();
    let mut tables: Vec<TableData> = Vec::new();

    let mut in_sp = false;
    let mut sp_is_title = false;
    let mut sp_is_slide_num = false;
    let mut sp_paragraphs: Vec<String> = Vec::new();

    let mut in_tbl = false;
    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_tr: Vec<String> = Vec::new();
    let mut in_tc = false;
    let mut tc_paragraphs: Vec<String> = Vec::new();

    let mut in_p = false;
    let mut cur_p = String::new();
    let mut in_t = false;
    let mut cur_t = String::new();

    let mut pos = 0usize;
    while pos < xml.len() {
        let Some(rel_lt) = xml[pos..].find('<') else {
            if in_t {
                cur_t.push_str(&xml[pos..]);
            }
            break;
        };
        if in_t {
            cur_t.push_str(&xml[pos..pos + rel_lt]);
        }
        let tag_start = pos + rel_lt + 1;
        let (tag_raw, next_pos) = match xml[tag_start..].find('>') {
            Some(rel_gt) => (&xml[tag_start..tag_start + rel_gt], tag_start + rel_gt + 1),
            None => (&xml[tag_start..], xml.len()),
        };
        let first_tok = tag_raw.split_whitespace().next().unwrap_or("");
        let is_closing = first_tok.starts_with('/');
        let self_closing = tag_raw.trim_end().ends_with('/');
        let local = local_tag_name(first_tok);

        match (local, is_closing, self_closing) {
            ("sp", false, false) if !in_tbl => {
                in_sp = true;
                sp_is_title = false;
                sp_is_slide_num = false;
                sp_paragraphs.clear();
            }
            ("ph", false, _) if in_sp => {
                if let Some(ph_type) = extract_xml_attr(tag_raw, "type") {
                    if matches!(ph_type.as_str(), "title" | "ctrTitle") {
                        sp_is_title = true;
                    } else if matches!(ph_type.as_str(), "sldNum" | "dt" | "ftr") {
                        sp_is_slide_num = true;
                    }
                }
            }
            ("sp", true, _) if in_sp => {
                if !sp_is_slide_num {
                    for p in sp_paragraphs.drain(..) {
                        let cleaned = p.trim();
                        if cleaned.is_empty() {
                            continue;
                        }
                        if sp_is_title && title.is_empty() {
                            title = cleaned.to_string();
                        } else {
                            body_lines.push(cleaned.to_string());
                        }
                    }
                }
                in_sp = false;
            }
            ("tbl", false, false) => {
                in_tbl = true;
                tbl_rows.clear();
            }
            ("tbl", true, _) if in_tbl => {
                if !tbl_rows.is_empty() {
                    let col_count = tbl_rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    for r in &mut tbl_rows {
                        r.resize(col_count, String::new());
                    }
                    let headers = tbl_rows.remove(0);
                    tables.push(TableData::new(headers, tbl_rows.clone()));
                }
                tbl_rows.clear();
                in_tbl = false;
            }
            ("tr", false, false) if in_tbl => {
                cur_tr.clear();
            }
            ("tr", true, _) if in_tbl => {
                tbl_rows.push(std::mem::take(&mut cur_tr));
            }
            ("tc", false, false) if in_tbl => {
                in_tc = true;
                tc_paragraphs.clear();
            }
            ("tc", false, true) if in_tbl => {
                cur_tr.push(String::new());
            }
            ("tc", true, _) if in_tc => {
                cur_tr.push(tc_paragraphs.join(" "));
                tc_paragraphs.clear();
                in_tc = false;
            }
            ("p", false, false) if in_sp || in_tc => {
                in_p = true;
                cur_p.clear();
            }
            ("p", true, _) if in_p => {
                let trimmed = cur_p.trim().to_string();
                if !trimmed.is_empty() {
                    if in_tc {
                        tc_paragraphs.push(trimmed);
                    } else if in_sp {
                        sp_paragraphs.push(trimmed);
                    }
                }
                cur_p.clear();
                in_p = false;
            }
            ("br", false, _) if in_p => {
                cur_p.push('\n');
            }
            ("t", false, false) if in_p => {
                in_t = true;
                cur_t.clear();
            }
            ("t", true, _) if in_t => {
                cur_p.push_str(&decode_xml_entities_lenient(&cur_t));
                cur_t.clear();
                in_t = false;
            }
            _ => {}
        }
        pos = next_pos;
    }

    if title.is_empty() && !body_lines.is_empty() {
        title = body_lines.remove(0);
    }

    (title, body_lines, tables)
}

// ============================================================================
// 2. PURE-RUST 16:9 PPTX WRITER (5 LAYOUTS + AUTO-SCALE + AUTO-PAGINATION)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PptxSlideLayout {
    Cover,
    Section,
    Bullets,
    TwoColumn,
    Table,
    Closing,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PptxSlideInput {
    pub layout: Option<PptxSlideLayout>,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub bullets: Vec<String>,
    #[serde(default)]
    pub left_title: Option<String>,
    #[serde(default)]
    pub left_bullets: Vec<String>,
    #[serde(default)]
    pub right_title: Option<String>,
    #[serde(default)]
    pub right_bullets: Vec<String>,
    #[serde(default)]
    pub table: Option<TableData>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PptxWriteOptions {
    pub title: Option<String>,
    pub author: Option<String>,
}

pub struct PptxWriter;

impl PptxWriter {
    pub fn render_slides_to_bytes(
        raw_slides: &[PptxSlideInput],
        options: &PptxWriteOptions,
    ) -> Result<Vec<u8>> {
        if raw_slides.is_empty() {
            bail!("PPTX presentation requires at least one slide");
        }
        let slides = normalize_and_paginate_slides(raw_slides);
        let slide_count = slides.len();

        let title_meta = options
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| slides.first().map(|s| s.title.as_str()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Presentation");
        let author_meta = options
            .author
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Codex Native Office");

        let notes_indices: Vec<usize> = slides
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                s.notes
                    .as_deref()
                    .is_some_and(|n| !n.trim().is_empty())
                    .then_some(i + 1)
            })
            .collect();

        let mut zip = SimpleZipWriter::new();
        zip.add_file(
            "[Content_Types].xml",
            build_pptx_content_types_xml(slide_count, &notes_indices).as_bytes(),
        )?;
        zip.add_file("_rels/.rels", PPTX_ROOT_RELS_XML.as_bytes())?;
        zip.add_file(
            "docProps/core.xml",
            build_core_props_xml(title_meta, author_meta).as_bytes(),
        )?;
        zip.add_file("docProps/app.xml", build_app_props_xml().as_bytes())?;
        zip.add_file(
            "ppt/presentation.xml",
            build_presentation_xml(slide_count).as_bytes(),
        )?;
        zip.add_file(
            "ppt/_rels/presentation.xml.rels",
            build_presentation_rels_xml(slide_count).as_bytes(),
        )?;
        zip.add_file("ppt/presProps.xml", PPTX_PRES_PROPS_XML.as_bytes())?;
        zip.add_file("ppt/viewProps.xml", PPTX_VIEW_PROPS_XML.as_bytes())?;
        zip.add_file("ppt/tableStyles.xml", PPTX_TABLE_STYLES_XML.as_bytes())?;
        zip.add_file("ppt/theme/theme1.xml", PPTX_THEME_XML.as_bytes())?;
        zip.add_file(
            "ppt/slideMasters/slideMaster1.xml",
            PPTX_SLIDE_MASTER_XML.as_bytes(),
        )?;
        zip.add_file(
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            PPTX_SLIDE_MASTER_RELS_XML.as_bytes(),
        )?;
        zip.add_file(
            "ppt/slideLayouts/slideLayout1.xml",
            PPTX_SLIDE_LAYOUT_XML.as_bytes(),
        )?;
        zip.add_file(
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            PPTX_SLIDE_LAYOUT_RELS_XML.as_bytes(),
        )?;

        for (idx, slide) in slides.iter().enumerate() {
            let slide_num = idx + 1;
            let has_notes = notes_indices.contains(&slide_num);
            let slide_xml = render_slide_xml(slide, slide_num, slide_count, author_meta);
            zip.add_file(
                &format!("ppt/slides/slide{slide_num}.xml"),
                slide_xml.as_bytes(),
            )?;
            zip.add_file(
                &format!("ppt/slides/_rels/slide{slide_num}.xml.rels"),
                build_slide_rels_xml(slide_num, has_notes).as_bytes(),
            )?;
            if has_notes {
                let notes_text = slide.notes.as_deref().unwrap_or("").trim();
                zip.add_file(
                    &format!("ppt/notesSlides/notesSlide{slide_num}.xml"),
                    build_notes_slide_xml(notes_text, slide_num).as_bytes(),
                )?;
                zip.add_file(
                    &format!("ppt/notesSlides/_rels/notesSlide{slide_num}.xml.rels"),
                    build_notes_slide_rels_xml(slide_num).as_bytes(),
                )?;
            }
        }

        Ok(zip.finish())
    }

    pub fn write_slides_to_file(
        output_path: &Path,
        slides: &[PptxSlideInput],
        options: &PptxWriteOptions,
    ) -> Result<usize> {
        ensure_pptx_extension(output_path)?;
        let bytes = Self::render_slides_to_bytes(slides, options)?;
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).with_context(|| {
                    format!("Failed to create parent directory: {}", parent.display())
                })?;
            }
        }
        fs::write(output_path, &bytes)
            .with_context(|| format!("Failed to write PPTX file: {}", output_path.display()))?;
        Ok(bytes.len())
    }

    /// Compile Marp/Slidev/Markdown text into structured slides.
    pub fn parse_slides_from_markdown(markdown: &str) -> Result<Vec<PptxSlideInput>> {
        let normalized = markdown
            .strip_prefix('\u{feff}')
            .unwrap_or(markdown)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let body = strip_marp_frontmatter(&normalized);
        if body.trim().is_empty() {
            bail!("Markdown content for pptx_write cannot be empty");
        }

        let chunks = split_markdown_slide_chunks(body);
        let total_chunks = chunks.len();
        let mut slides = Vec::with_capacity(total_chunks.max(1));

        for (idx, chunk) in chunks.into_iter().enumerate() {
            if let Some(slide) = parse_single_markdown_slide(&chunk, idx, total_chunks) {
                slides.push(slide);
            }
        }

        if slides.is_empty() {
            bail!("No slide content found in Markdown input");
        }
        Ok(slides)
    }

    pub fn slides_from_report(report: &ReportInput) -> Result<Vec<PptxSlideInput>> {
        let _ = report.render()?;
        let kpi_bullets: Vec<String> = report
            .kpis
            .iter()
            .map(|(k, v)| format!("{k}：{v}"))
            .collect();
        let summary_bullets: Vec<String> = report
            .summary
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();

        Ok(vec![
            PptxSlideInput {
                layout: Some(PptxSlideLayout::Cover),
                title: report.title.clone(),
                subtitle: Some(format!("{} · {}", report.author, report.date)),
                ..Default::default()
            },
            PptxSlideInput {
                layout: Some(PptxSlideLayout::TwoColumn),
                title: "执行摘要与核心指标".to_string(),
                left_title: Some("执行摘要".to_string()),
                left_bullets: summary_bullets,
                right_title: Some("核心 KPI".to_string()),
                right_bullets: kpi_bullets,
                ..Default::default()
            },
            PptxSlideInput {
                layout: Some(PptxSlideLayout::Table),
                title: "明细数据清单".to_string(),
                table: Some(report.table.clone()),
                ..Default::default()
            },
            PptxSlideInput {
                layout: Some(PptxSlideLayout::Closing),
                title: "谢谢倾听 / Q&A".to_string(),
                subtitle: Some(format!("编制人：{} · {}", report.author, report.date)),
                ..Default::default()
            },
        ])
    }
}

pub(super) async fn execute_pptx_read(
    workspace: &WorkspacePath,
    arguments: &Value,
) -> Result<String> {
    let path_str = arguments
        .get("file_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing 'file_path' for pptx_read"))?
        .to_string();
    let path = workspace.existing(&path_str)?;
    tokio::task::spawn_blocking(move || {
        let preview = PptxReader::extract_preview_from_file(&path)?;
        Ok(format!(
            "📽️ PPTX Presentation ({}, {} slides):\n\n{}",
            path_str,
            preview.slide_count,
            preview.to_markdown_summary()
        ))
    })
    .await
    .context("Office pptx_read worker panicked")?
}

pub(super) async fn execute_pptx_write(
    workspace: &WorkspacePath,
    arguments: &Value,
) -> Result<String> {
    let raw_out = arguments
        .get("file_path")
        .and_then(|v| v.as_str())
        .or_else(|| arguments.get("output_path").and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing 'file_path' (target .pptx path) for pptx_write"))?
        .to_string();

    ensure_pptx_extension(Path::new(&raw_out))?;
    let out_path = workspace.for_write(&raw_out)?;

    let explicit_slides: Option<Vec<PptxSlideInput>> = arguments
        .get("slides_data")
        .or_else(|| arguments.get("slides"))
        .map(|v| {
            serde_json::from_value(v.clone()).context("Invalid 'slides_data' array for pptx_write")
        })
        .transpose()?;

    let inline_content = arguments
        .get("content")
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("Invalid 'content' parameter: expected string"))
        })
        .transpose()?;

    let source_path = arguments
        .get("source_path")
        .map(|v| {
            v.as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("Invalid 'source_path' parameter: expected non-empty path"))
        })
        .transpose()?
        .map(|p| workspace.existing(p))
        .transpose()?;

    let report_input: Option<ReportInput> = arguments
        .get("report")
        .map(|v| serde_json::from_value(v.clone()).context("Invalid 'report' object"))
        .transpose()?;

    let title = arguments
        .get("title")
        .map(|v| {
            v.as_str()
                .map(|s| s.trim().to_string())
                .ok_or_else(|| anyhow!("Invalid 'title' parameter: expected string"))
        })
        .transpose()?
        .filter(|s| !s.is_empty());

    let topic = arguments
        .get("topic")
        .map(|v| {
            v.as_str()
                .map(|s| s.trim().to_string())
                .ok_or_else(|| anyhow!("Invalid 'topic' parameter: expected string"))
        })
        .transpose()?
        .filter(|s| !s.is_empty());

    let num_slides = super::optional_argument::<usize>(arguments, "num_slides")?;

    let author = arguments
        .get("author")
        .map(|v| {
            v.as_str()
                .map(|s| s.trim().to_string())
                .ok_or_else(|| anyhow!("Invalid 'author' parameter: expected string"))
        })
        .transpose()?
        .filter(|s| !s.is_empty())
        .or_else(|| {
            Some(
                cnx_protocol::identity::AppIdentity::from_environment()
                    .brand_name
                    .clone(),
            )
        });

    tokio::task::spawn_blocking(move || {
        let slides = if let Some(slides) = explicit_slides {
            slides
        } else if let Some(report) = report_input {
            PptxWriter::slides_from_report(&report)?
        } else if let Some(content) = inline_content {
            PptxWriter::parse_slides_from_markdown(&content)?
        } else if let Some(src) = source_path {
            let raw = read_bounded_text_file(&src, MAX_OFFICE_TEXT_FILE_BYTES)?;
            if src
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                if let Ok(slides) = serde_json::from_str::<Vec<PptxSlideInput>>(&raw) {
                    slides
                } else {
                    let rep: ReportInput = serde_json::from_str(&raw).context(
                        "JSON source_path for pptx_write must be a slide array or ReportInput",
                    )?;
                    PptxWriter::slides_from_report(&rep)?
                }
            } else {
                PptxWriter::parse_slides_from_markdown(&raw)?
            }
        } else if title.is_some() || topic.is_some() || num_slides.is_some() {
            let eff_title = title.as_deref().unwrap_or("年度战略与业务规划汇报");
            let eff_topic = topic.as_deref().unwrap_or("面向高绩效交付的工程赋能");
            let md = SlidesGenerator::generate_markdown_slides(
                eff_title,
                eff_topic,
                num_slides.unwrap_or(5),
                author.as_deref(),
            )?;
            PptxWriter::parse_slides_from_markdown(&md)?
        } else {
            bail!(
                "Missing slide input for pptx_write: provide 'content' (Markdown/Marp), 'slides_data', 'source_path', 'report', or 'title'"
            );
        };

        let opts = PptxWriteOptions { title, author };
        let final_count = normalize_and_paginate_slides(&slides).len();
        let byte_len = PptxWriter::write_slides_to_file(&out_path, &slides, &opts)?;
        Ok(format!(
            "✅ PowerPoint presentation generated: {} ({} slides, {} bytes)",
            raw_out, final_count, byte_len
        ))
    })
    .await
    .context("Office pptx_write worker panicked")?
}

pub fn ensure_pptx_extension(path: &Path) -> Result<()> {
    let is_pptx = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pptx"));
    if !is_pptx {
        bail!(
            "Target path '{}' for pptx_write must end with '.pptx' (use 'source_path' to read an input Markdown/JSON file)",
            path.display()
        );
    }
    Ok(())
}

// ============================================================================
// 3. MARKDOWN / MARP SLIDE PARSER & AUTO-PAGINATION
// ============================================================================

fn strip_marp_frontmatter(text: &str) -> &str {
    let trimmed = text.trim_start();
    if let Some(after) = trimmed.strip_prefix("---\n") {
        let mut offset = 0usize;
        for line in after.split_inclusive('\n') {
            if line.trim() == "---" {
                let fm = &after[..offset];
                if fm.contains("marp:") || fm.contains("theme:") || fm.contains("paginate:") {
                    return &after[offset + line.len()..];
                }
                break;
            }
            offset += line.len();
        }
    }
    text
}

fn split_markdown_slide_chunks(body: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut cur = Vec::new();
    let mut in_code = false;
    let mut saw_hr_divider = false;

    for line in body.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_code = !in_code;
            cur.push(line);
            continue;
        }
        if !in_code && t == "---" {
            saw_hr_divider = true;
            if !cur.iter().all(|l: &&str| l.trim().is_empty()) {
                chunks.push(cur.join("\n"));
            }
            cur.clear();
            continue;
        }
        cur.push(line);
    }
    if !cur.iter().all(|l| l.trim().is_empty()) {
        chunks.push(cur.join("\n"));
    }

    // If user passed plain Markdown without `---` slide separators, split on `# ` / `## ` headings!
    if !saw_hr_divider && chunks.len() == 1 {
        let single = &chunks[0];
        let mut by_heading = Vec::new();
        let mut sec = Vec::new();
        in_code = false;
        for line in single.lines() {
            let t = line.trim();
            if t.starts_with("```") || t.starts_with("~~~") {
                in_code = !in_code;
                sec.push(line);
                continue;
            }
            if !in_code {
                if let Some((lvl, _)) = parse_atx_heading(t) {
                    if lvl <= 2 && !sec.iter().all(|l: &&str| l.trim().is_empty()) {
                        by_heading.push(sec.join("\n"));
                        sec.clear();
                    }
                }
            }
            sec.push(line);
        }
        if !sec.iter().all(|l| l.trim().is_empty()) {
            by_heading.push(sec.join("\n"));
        }
        if by_heading.len() > 1 {
            return by_heading;
        }
    }

    chunks
}

fn strip_inline_md_markers(s: &str) -> String {
    s.trim()
        .replace("**", "")
        .replace("__", "")
        .replace('`', "")
}

fn extract_html_speaker_notes(chunk: &str) -> (String, Option<String>) {
    let mut cleaned = String::with_capacity(chunk.len());
    let mut notes = Vec::new();
    let mut rem = chunk;

    while let Some(start) = rem.find("<!--") {
        cleaned.push_str(&rem[..start]);
        let after_open = &rem[start + 4..];
        if let Some(end) = after_open.find("-->") {
            let comment = after_open[..end].trim();
            let note_body = comment
                .strip_prefix("note:")
                .or_else(|| comment.strip_prefix("notes:"))
                .or_else(|| comment.strip_prefix("Note:"))
                .unwrap_or(comment)
                .trim();
            if !note_body.is_empty() {
                notes.push(note_body.to_string());
            }
            rem = &after_open[end + 3..];
        } else {
            break;
        }
    }
    cleaned.push_str(rem);
    let note_opt = (!notes.is_empty()).then(|| notes.join("\n"));
    (cleaned, note_opt)
}

fn parse_single_markdown_slide(
    raw_chunk: &str,
    slide_idx: usize,
    total_chunks: usize,
) -> Option<PptxSlideInput> {
    let (cleaned, notes) = extract_html_speaker_notes(raw_chunk);
    let lines: Vec<&str> = cleaned.lines().collect();

    let mut title = String::new();
    let mut subtitle: Option<String> = None;
    let mut bullets: Vec<String> = Vec::new();
    let mut sub_sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut table: Option<TableData> = None;

    let mut i = 0usize;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block -> compact bullet lines
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = if trimmed.starts_with("```") {
                "```"
            } else {
                "~~~"
            };
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                let cl = lines[i].trim();
                if !cl.is_empty() {
                    bullets.push(cl.to_string());
                }
                i += 1;
            }
            i += 1;
            continue;
        }

        // Markdown pipe table
        if i + 1 < lines.len()
            && trimmed.contains('|')
            && is_pipe_table_separator(lines[i + 1].trim())
        {
            let mut headers: Vec<String> = split_pipe_cells(trimmed)
                .into_iter()
                .map(|c| strip_inline_md_markers(&c))
                .collect();
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let rt = lines[i].trim();
                if rt.is_empty() || !rt.contains('|') {
                    break;
                }
                rows.push(
                    split_pipe_cells(rt)
                        .into_iter()
                        .map(|c| strip_inline_md_markers(&c))
                        .collect::<Vec<_>>(),
                );
                i += 1;
            }
            let col_count = headers
                .len()
                .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                .max(1);
            headers.resize(col_count, String::new());
            for r in &mut rows {
                r.resize(col_count, String::new());
            }
            table = Some(TableData::new(headers, rows));
            continue;
        }

        // ATX Heading
        if let Some((lvl, h_raw)) = parse_atx_heading(trimmed) {
            let h = strip_inline_md_markers(&h_raw);
            if title.is_empty() && lvl <= 2 {
                title = h;
            } else if lvl >= 3
                && bullets.is_empty()
                && table.is_none()
                && subtitle.is_none()
                && slide_idx == 0
            {
                subtitle = Some(h);
            } else {
                sub_sections.push((h, Vec::new()));
            }
            i += 1;
            continue;
        }

        // Bullet / Ordered list / Blockquote / Paragraph line
        let item_raw = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
            .or_else(|| trimmed.strip_prefix("• "))
            .or_else(|| trimmed.strip_prefix("> "))
            .unwrap_or(trimmed);
        let item = strip_inline_md_markers(item_raw.trim_matches('*'));
        if !item.is_empty() {
            if slide_idx == 0 && bullets.is_empty() && sub_sections.is_empty() && subtitle.is_none()
            {
                subtitle = Some(item);
            } else if let Some((_, sec_items)) = sub_sections.last_mut() {
                sec_items.push(item);
            } else {
                bullets.push(item);
            }
        }
        i += 1;
    }

    if title.is_empty() && bullets.is_empty() && sub_sections.is_empty() && table.is_none() {
        return None;
    }
    if title.is_empty() {
        title = format!("Slide {}", slide_idx + 1);
    }

    // Two-column auto-detection when two `###` subsections exist on the slide
    if table.is_none() && sub_sections.len() == 2 && bullets.is_empty() {
        let (lt, lb) = sub_sections.remove(0);
        let (rt, rb) = sub_sections.remove(0);
        return Some(PptxSlideInput {
            layout: Some(PptxSlideLayout::TwoColumn),
            title,
            subtitle,
            left_title: Some(lt),
            left_bullets: lb,
            right_title: Some(rt),
            right_bullets: rb,
            notes,
            ..Default::default()
        });
    }

    for (sec_t, sec_b) in sub_sections {
        bullets.push(sec_t);
        for b in sec_b {
            bullets.push(format!("  {b}"));
        }
    }

    let is_closing = slide_idx + 1 == total_chunks
        && total_chunks > 1
        && (title.contains("Q&A")
            || title.contains("谢谢")
            || title.to_ascii_lowercase().contains("thank"));

    let layout = if table.is_some() {
        PptxSlideLayout::Table
    } else if is_closing {
        PptxSlideLayout::Closing
    } else if slide_idx == 0 && bullets.len() <= 1 {
        if let Some(extra) = bullets.pop() {
            subtitle = Some(match subtitle {
                Some(s) => format!("{s} · {extra}"),
                None => extra,
            });
        }
        PptxSlideLayout::Cover
    } else if bullets.is_empty() {
        PptxSlideLayout::Section
    } else {
        PptxSlideLayout::Bullets
    };

    Some(PptxSlideInput {
        layout: Some(layout),
        title,
        subtitle,
        bullets,
        table,
        notes,
        ..Default::default()
    })
}

fn infer_layout(slide: &PptxSlideInput, idx: usize) -> PptxSlideLayout {
    if let Some(explicit) = slide.layout {
        return explicit;
    }
    if slide.table.is_some() {
        PptxSlideLayout::Table
    } else if !slide.left_bullets.is_empty() || !slide.right_bullets.is_empty() {
        PptxSlideLayout::TwoColumn
    } else if idx == 0 && slide.bullets.is_empty() {
        PptxSlideLayout::Cover
    } else if slide.bullets.is_empty() {
        PptxSlideLayout::Section
    } else {
        PptxSlideLayout::Bullets
    }
}

fn normalize_and_paginate_slides(raw: &[PptxSlideInput]) -> Vec<PptxSlideInput> {
    const MAX_BULLETS_PER_SLIDE: usize = 8;
    const MAX_TABLE_ROWS_PER_SLIDE: usize = 8;

    let mut out = Vec::with_capacity(raw.len());
    for (idx, slide) in raw.iter().enumerate() {
        let layout = infer_layout(slide, idx);
        match layout {
            PptxSlideLayout::Table => {
                if let Some(tbl) = &slide.table {
                    if tbl.rows.len() > MAX_TABLE_ROWS_PER_SLIDE {
                        let chunks: Vec<&[Vec<String>]> =
                            tbl.rows.chunks(MAX_TABLE_ROWS_PER_SLIDE).collect();
                        let total = chunks.len();
                        for (c_idx, rows_slice) in chunks.into_iter().enumerate() {
                            let page_title = if c_idx == 0 {
                                slide.title.clone()
                            } else {
                                format!("{} ({}/{})", slide.title, c_idx + 1, total)
                            };
                            out.push(PptxSlideInput {
                                layout: Some(PptxSlideLayout::Table),
                                title: page_title,
                                subtitle: if c_idx == 0 {
                                    slide.subtitle.clone()
                                } else {
                                    None
                                },
                                table: Some(TableData::new(
                                    tbl.headers.clone(),
                                    rows_slice.to_vec(),
                                )),
                                notes: if c_idx == 0 {
                                    slide.notes.clone()
                                } else {
                                    None
                                },
                                ..Default::default()
                            });
                        }
                        continue;
                    }
                }
                let mut cloned = slide.clone();
                cloned.layout = Some(layout);
                out.push(cloned);
            }
            PptxSlideLayout::Bullets if slide.bullets.len() > MAX_BULLETS_PER_SLIDE + 1 => {
                let chunks: Vec<&[String]> = slide.bullets.chunks(MAX_BULLETS_PER_SLIDE).collect();
                let total = chunks.len();
                for (c_idx, b_slice) in chunks.into_iter().enumerate() {
                    let page_title = if c_idx == 0 {
                        slide.title.clone()
                    } else {
                        format!("{} ({}/{})", slide.title, c_idx + 1, total)
                    };
                    out.push(PptxSlideInput {
                        layout: Some(PptxSlideLayout::Bullets),
                        title: page_title,
                        subtitle: if c_idx == 0 {
                            slide.subtitle.clone()
                        } else {
                            None
                        },
                        bullets: b_slice.to_vec(),
                        notes: if c_idx == 0 {
                            slide.notes.clone()
                        } else {
                            None
                        },
                        ..Default::default()
                    });
                }
            }
            _ => {
                let mut cloned = slide.clone();
                cloned.layout = Some(layout);
                out.push(cloned);
            }
        }
    }
    out
}

// ============================================================================
// 4. PRESENTATIONML SLIDE XML RENDERER (ADAPTIVE TYPOGRAPHY)
// ============================================================================

fn adaptive_cover_title_sz(title: &str) -> usize {
    let w = unicode_width(title);
    if w <= 26 {
        3800 // 38pt
    } else if w <= 44 {
        3100 // 31pt
    } else {
        2500 // 25pt
    }
}

fn adaptive_bullet_sz(bullets: &[String]) -> usize {
    let count = bullets.len();
    let max_w = bullets.iter().map(|b| unicode_width(b)).max().unwrap_or(0);
    if count <= 4 && max_w <= 48 {
        2000 // 20pt
    } else if count <= 6 && max_w <= 68 {
        1700 // 17pt
    } else if count <= 8 && max_w <= 92 {
        1450 // 14.5pt
    } else {
        1250 // 12.5pt
    }
}

fn render_slide_xml(
    slide: &PptxSlideInput,
    slide_num: usize,
    total_slides: usize,
    author: &str,
) -> String {
    let layout = slide.layout.unwrap_or(PptxSlideLayout::Bullets);
    let is_dark = matches!(layout, PptxSlideLayout::Cover | PptxSlideLayout::Closing);
    let bg_hex = if is_dark { "0F172A" } else { "F8FAFC" };

    let mut sp_tree = String::with_capacity(4096);
    let mut next_id = 2usize;

    match layout {
        PptxSlideLayout::Cover | PptxSlideLayout::Closing => {
            // Left vertical accent bar
            append_rect_shape(
                &mut sp_tree,
                &mut next_id,
                "AccentBar",
                762_000,
                1_900_000,
                91_440,
                2_800_000,
                "3B82F6",
                None,
            );
            // Main title (with semantic title placeholder)
            let title_sz = adaptive_cover_title_sz(&slide.title);
            append_textbox_shape(
                &mut sp_tree,
                &mut next_id,
                "SlideTitle",
                true,
                1_080_000,
                1_920_000,
                10_200_000,
                1_650_000,
                &[(&slide.title, title_sz, true, "FFFFFF", false)],
            );
            if let Some(sub) = slide.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
                append_textbox_shape(
                    &mut sp_tree,
                    &mut next_id,
                    "Subtitle",
                    false,
                    1_080_000,
                    3_720_000,
                    9_800_000,
                    900_000,
                    &[(sub, 1800, false, "CBD5E1", false)],
                );
            }
            let footer = format!("{author}  |  {slide_num} / {total_slides}");
            append_textbox_shape(
                &mut sp_tree,
                &mut next_id,
                "FooterMeta",
                false,
                1_080_000,
                5_950_000,
                9_800_000,
                420_000,
                &[(&footer, 1100, false, "64748B", false)],
            );
        }
        PptxSlideLayout::Section => {
            append_rect_shape(
                &mut sp_tree,
                &mut next_id,
                "TopRule",
                685_800,
                2_450_000,
                1_200_000,
                68_580,
                "2563EB",
                None,
            );
            append_textbox_shape(
                &mut sp_tree,
                &mut next_id,
                "SlideTitle",
                true,
                685_800,
                2_650_000,
                10_820_400,
                1_300_000,
                &[(&slide.title, 3200, true, "0F172A", false)],
            );
            if let Some(sub) = slide.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
                append_textbox_shape(
                    &mut sp_tree,
                    &mut next_id,
                    "SectionSub",
                    false,
                    685_800,
                    4_050_000,
                    10_820_400,
                    800_000,
                    &[(sub, 1800, false, "475569", false)],
                );
            }
            append_slide_footer(&mut sp_tree, &mut next_id, slide_num, total_slides);
        }
        PptxSlideLayout::Bullets => {
            append_slide_header(&mut sp_tree, &mut next_id, &slide.title);
            // Content card background
            append_rect_shape(
                &mut sp_tree,
                &mut next_id,
                "ContentCard",
                685_800,
                1_480_000,
                10_820_400,
                4_780_000,
                "FFFFFF",
                Some("E2E8F0"),
            );
            let sz = adaptive_bullet_sz(&slide.bullets);
            let mut paras: Vec<(&str, usize, bool, &str, bool)> = Vec::new();
            if let Some(sub) = slide.subtitle.as_deref().filter(|s| !s.trim().is_empty()) {
                paras.push((sub, sz, true, "1E293B", false));
            }
            for b in &slide.bullets {
                paras.push((b.as_str(), sz, false, "1F2328", true));
            }
            append_textbox_shape(
                &mut sp_tree,
                &mut next_id,
                "BulletBody",
                false,
                960_000,
                1_720_000,
                10_272_000,
                4_320_000,
                &paras,
            );
            append_slide_footer(&mut sp_tree, &mut next_id, slide_num, total_slides);
        }
        PptxSlideLayout::TwoColumn => {
            append_slide_header(&mut sp_tree, &mut next_id, &slide.title);
            let col_w = 5_220_000i64;
            let left_x = 685_800i64;
            let right_x = 6_286_200i64;
            let card_y = 1_480_000i64;
            let card_h = 4_780_000i64;

            append_rect_shape(
                &mut sp_tree,
                &mut next_id,
                "LeftCard",
                left_x,
                card_y,
                col_w,
                card_h,
                "FFFFFF",
                Some("E2E8F0"),
            );
            append_rect_shape(
                &mut sp_tree,
                &mut next_id,
                "RightCard",
                right_x,
                card_y,
                col_w,
                card_h,
                "FFFFFF",
                Some("E2E8F0"),
            );

            let max_items = slide.left_bullets.len().max(slide.right_bullets.len());
            let item_sz = if max_items <= 5 { 1600 } else { 1350 };

            let mut left_paras: Vec<(&str, usize, bool, &str, bool)> = Vec::new();
            if let Some(lt) = slide.left_title.as_deref().filter(|s| !s.trim().is_empty()) {
                left_paras.push((lt, 1800, true, "0F172A", false));
            }
            for b in &slide.left_bullets {
                left_paras.push((b.as_str(), item_sz, false, "1F2328", true));
            }
            append_textbox_shape(
                &mut sp_tree,
                &mut next_id,
                "LeftBody",
                false,
                left_x + 220_000,
                card_y + 200_000,
                col_w - 440_000,
                card_h - 400_000,
                &left_paras,
            );

            let mut right_paras: Vec<(&str, usize, bool, &str, bool)> = Vec::new();
            if let Some(rt) = slide
                .right_title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                right_paras.push((rt, 1800, true, "0F172A", false));
            }
            for b in &slide.right_bullets {
                right_paras.push((b.as_str(), item_sz, false, "1F2328", true));
            }
            append_textbox_shape(
                &mut sp_tree,
                &mut next_id,
                "RightBody",
                false,
                right_x + 220_000,
                card_y + 200_000,
                col_w - 440_000,
                card_h - 400_000,
                &right_paras,
            );
            append_slide_footer(&mut sp_tree, &mut next_id, slide_num, total_slides);
        }
        PptxSlideLayout::Table => {
            append_slide_header(&mut sp_tree, &mut next_id, &slide.title);
            if let Some(tbl) = &slide.table {
                append_table_graphic_frame(
                    &mut sp_tree,
                    &mut next_id,
                    685_800,
                    1_520_000,
                    10_820_400,
                    4_650_000,
                    tbl,
                );
            }
            append_slide_footer(&mut sp_tree, &mut next_id, slide_num, total_slides);
        }
    }

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
           <p:cSld>\
             <p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"{bg_hex}\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>\
             <p:spTree>\
               <p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
               <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
               {sp_tree}\
             </p:spTree>\
           </p:cSld>\
           <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>\
         </p:sld>"
    )
}

fn append_slide_header(out: &mut String, next_id: &mut usize, title: &str) {
    let title_sz = if unicode_width(title) <= 36 {
        2600
    } else {
        2100
    };
    append_rect_shape(
        out,
        next_id,
        "HeaderPill",
        685_800,
        520_000,
        76_200,
        620_000,
        "2563EB",
        None,
    );
    append_textbox_shape(
        out,
        next_id,
        "SlideTitle",
        true,
        860_000,
        460_000,
        10_646_200,
        760_000,
        &[(title, title_sz, true, "0F172A", false)],
    );
}

fn append_slide_footer(
    out: &mut String,
    next_id: &mut usize,
    slide_num: usize,
    total_slides: usize,
) {
    let page = format!("{slide_num} / {total_slides}");
    let id = *next_id;
    *next_id += 1;
    out.push_str(&format!(
        "<p:sp>\
           <p:nvSpPr>\
             <p:cNvPr id=\"{id}\" name=\"SlideNumber\"/>\
             <p:cNvSpPr txBox=\"1\"/>\
             <p:nvPr><p:ph type=\"sldNum\" idx=\"12\"/></p:nvPr>\
           </p:nvSpPr>\
           <p:spPr>\
             <a:xfrm><a:off x=\"10200000\" y=\"6400000\"/><a:ext cx=\"1306200\" cy=\"320000\"/></a:xfrm>\
             <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/>\
           </p:spPr>\
           <p:txBody>\
             <a:bodyPr wrap=\"square\" anchor=\"ctr\"/>\
             <a:lstStyle/>\
             <a:p><a:pPr algn=\"r\"/>\
               <a:r><a:rPr lang=\"zh-CN\" sz=\"1050\" dirty=\"0\">\
                 <a:solidFill><a:srgbClr val=\"64748B\"/></a:solidFill>\
                 <a:latin typeface=\"Calibri\"/><a:ea typeface=\"Microsoft YaHei\"/>\
               </a:rPr><a:t>{page}</a:t></a:r>\
             </a:p>\
           </p:txBody>\
         </p:sp>"
    ));
}

#[allow(clippy::too_many_arguments)]
fn append_rect_shape(
    out: &mut String,
    next_id: &mut usize,
    name: &str,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    fill_hex: &str,
    border_hex: Option<&str>,
) {
    let id = *next_id;
    *next_id += 1;
    let ln_xml = match border_hex {
        Some(b) => {
            format!("<a:ln w=\"12700\"><a:solidFill><a:srgbClr val=\"{b}\"/></a:solidFill></a:ln>")
        }
        None => "<a:ln><a:noFill/></a:ln>".to_string(),
    };
    out.push_str(&format!(
        "<p:sp>\
           <p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>\
           <p:spPr>\
             <a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
             <a:prstGeom prst=\"roundRect\"><a:avLst><a:gd name=\"adj\" fmla=\"val 2500\"/></a:avLst></a:prstGeom>\
             <a:solidFill><a:srgbClr val=\"{fill_hex}\"/></a:solidFill>\
             {ln_xml}\
           </p:spPr>\
         </p:sp>"
    ));
}

#[allow(clippy::too_many_arguments)]
fn append_textbox_shape(
    out: &mut String,
    next_id: &mut usize,
    name: &str,
    is_title_placeholder: bool,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    paragraphs: &[(&str, usize, bool, &str, bool)], // (text, sz_hundredths, bold, hex_color, bullet)
) {
    let id = *next_id;
    *next_id += 1;
    let nv_pr = if is_title_placeholder {
        "<p:nvPr><p:ph type=\"title\"/></p:nvPr>"
    } else {
        "<p:nvPr/>"
    };
    out.push_str(&format!(
        "<p:sp>\
           <p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr txBox=\"1\"/>{nv_pr}</p:nvSpPr>\
           <p:spPr>\
             <a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
             <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/>\
           </p:spPr>\
           <p:txBody>\
             <a:bodyPr wrap=\"square\" lIns=\"91440\" tIns=\"45720\" rIns=\"91440\" bIns=\"45720\"><a:normAutofit/></a:bodyPr>\
             <a:lstStyle/>"
    ));

    if paragraphs.is_empty() {
        out.push_str("<a:p/>");
    } else {
        for &(raw_text, sz, bold, color, has_bullet) in paragraphs {
            let trimmed_start = raw_text.trim_start();
            let is_sub_bullet = raw_text.starts_with("  ");
            let mar_l = if has_bullet {
                if is_sub_bullet {
                    548_640
                } else {
                    274_320
                }
            } else {
                0
            };
            let indent = if has_bullet { -228_600 } else { 0 };
            out.push_str(&format!(
                "<a:p><a:pPr marL=\"{mar_l}\" indent=\"{indent}\" algn=\"l\">"
            ));
            out.push_str("<a:lnSpc><a:spcPct val=\"125000\"/></a:lnSpc>");
            out.push_str("<a:spcAft><a:spcPts val=\"800\"/></a:spcAft>");
            if has_bullet {
                let bu_char = if is_sub_bullet { "◦" } else { "•" };
                out.push_str(&format!(
                    "<a:buClr><a:srgbClr val=\"2563EB\"/></a:buClr><a:buChar char=\"{bu_char}\"/>"
                ));
            } else {
                out.push_str("<a:buNone/>");
            }
            out.push_str("</a:pPr><a:r>");
            let b_attr = if bold { " b=\"1\"" } else { "" };
            out.push_str(&format!(
                "<a:rPr lang=\"zh-CN\" altLang=\"en-US\" sz=\"{sz}\"{b_attr} dirty=\"0\">\
                   <a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill>\
                   <a:latin typeface=\"Calibri\"/><a:ea typeface=\"Microsoft YaHei\"/>\
                 </a:rPr><a:t>"
            ));
            escape_xml_into(out, trimmed_start);
            out.push_str("</a:t></a:r></a:p>");
        }
    }

    out.push_str("</p:txBody></p:sp>");
}

fn append_table_graphic_frame(
    out: &mut String,
    next_id: &mut usize,
    x: i64,
    y: i64,
    cx: i64,
    cy: i64,
    table: &TableData,
) {
    let id = *next_id;
    *next_id += 1;
    let col_count = table
        .headers
        .len()
        .max(table.rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);

    let mut weights = vec![4usize; col_count];
    for (i, h) in table.headers.iter().enumerate() {
        weights[i] = weights[i].max(unicode_width(h).clamp(4, 40));
    }
    for r in &table.rows {
        for (i, c) in r.iter().enumerate().take(col_count) {
            weights[i] = weights[i].max(unicode_width(c).clamp(4, 40));
        }
    }
    let total_w: usize = weights.iter().sum::<usize>().max(1);
    let mut col_widths: Vec<i64> = weights
        .iter()
        .map(|&w| ((w as i64) * cx / (total_w as i64)).max(685_800))
        .collect();
    let sum_cx: i64 = col_widths.iter().sum();
    if let Some(last) = col_widths.last_mut() {
        if sum_cx < cx {
            *last += cx - sum_cx;
        }
    }

    let total_rows = 1 + table.rows.len();
    let row_h = (cy / (total_rows.max(1) as i64)).clamp(380_000, 560_000);
    let font_sz = if col_count <= 4 && table.rows.len() <= 5 {
        1400
    } else if col_count <= 6 && table.rows.len() <= 7 {
        1200
    } else {
        1050
    };

    out.push_str(&format!(
        "<p:graphicFrame>\
           <p:nvGraphicFramePr>\
             <p:cNvPr id=\"{id}\" name=\"DataTable\"/>\
             <p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr>\
             <p:nvPr/>\
           </p:nvGraphicFramePr>\
           <p:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></p:xfrm>\
           <a:graphic>\
             <a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\">\
               <a:tbl>\
                 <a:tblPr firstRow=\"1\" bandRow=\"1\"/>\
                 <a:tblGrid>"
    ));
    for w in &col_widths {
        out.push_str(&format!("<a:gridCol w=\"{w}\"/>"));
    }
    out.push_str("</a:tblGrid>");

    append_pptx_table_row(
        out,
        &table.headers,
        col_count,
        row_h,
        font_sz,
        true,
        "1E293B",
        "FFFFFF",
    );
    for (r_idx, row) in table.rows.iter().enumerate() {
        let fill = if r_idx % 2 == 1 { "F1F5F9" } else { "FFFFFF" };
        append_pptx_table_row(out, row, col_count, row_h, font_sz, false, fill, "1F2328");
    }

    out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
}

#[allow(clippy::too_many_arguments)]
fn append_pptx_table_row(
    out: &mut String,
    cells: &[String],
    col_count: usize,
    row_h: i64,
    font_sz: usize,
    bold: bool,
    fill_hex: &str,
    text_hex: &str,
) {
    let b_attr = if bold { " b=\"1\"" } else { "" };
    out.push_str(&format!("<a:tr h=\"{row_h}\">"));
    for idx in 0..col_count {
        let val = cells.get(idx).map(String::as_str).unwrap_or("");
        out.push_str("<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r>");
        out.push_str(&format!(
            "<a:rPr lang=\"zh-CN\" altLang=\"en-US\" sz=\"{font_sz}\"{b_attr} dirty=\"0\">\
               <a:solidFill><a:srgbClr val=\"{text_hex}\"/></a:solidFill>\
               <a:latin typeface=\"Calibri\"/><a:ea typeface=\"Microsoft YaHei\"/>\
             </a:rPr><a:t>"
        ));
        escape_xml_into(out, val);
        out.push_str("</a:t></a:r></a:p></a:txBody>");
        out.push_str(&format!(
            "<a:tcPr marL=\"91440\" marR=\"91440\" marT=\"45720\" marB=\"45720\" anchor=\"ctr\">\
               <a:lnL w=\"12700\"><a:solidFill><a:srgbClr val=\"CBD5E1\"/></a:solidFill></a:lnL>\
               <a:lnR w=\"12700\"><a:solidFill><a:srgbClr val=\"CBD5E1\"/></a:solidFill></a:lnR>\
               <a:lnT w=\"12700\"><a:solidFill><a:srgbClr val=\"CBD5E1\"/></a:solidFill></a:lnT>\
               <a:lnB w=\"12700\"><a:solidFill><a:srgbClr val=\"CBD5E1\"/></a:solidFill></a:lnB>\
               <a:solidFill><a:srgbClr val=\"{fill_hex}\"/></a:solidFill>\
             </a:tcPr></a:tc>"
        ));
    }
    out.push_str("</a:tr>");
}

// ============================================================================
// 5. PRESENTATIONML STATIC PACKAGE PARTS
// ============================================================================

const PPTX_ROOT_RELS_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/>\
  <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
  <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
</Relationships>";

fn build_pptx_content_types_xml(slide_count: usize, notes_indices: &[usize]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
           <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
           <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
           <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>\
           <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
           <Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
           <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
           <Override PartName=\"/ppt/presProps.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presProps+xml\"/>\
           <Override PartName=\"/ppt/viewProps.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.viewProps+xml\"/>\
           <Override PartName=\"/ppt/tableStyles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml\"/>\
           <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
           <Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>",
    );
    for idx in 1..=slide_count {
        xml.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{idx}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    for &idx in notes_indices {
        xml.push_str(&format!(
            "<Override PartName=\"/ppt/notesSlides/notesSlide{idx}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>"
        ));
    }
    xml.push_str("</Types>");
    xml
}

fn build_presentation_xml(slide_count: usize) -> String {
    let mut sld_ids = String::new();
    for idx in 1..=slide_count {
        let sld_id = 255 + idx;
        let rid = idx + 4;
        sld_ids.push_str(&format!("<p:sldId id=\"{sld_id}\" r:id=\"rId{rid}\"/>"));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <p:presentation xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                         xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                         saveSubsetFonts=\"1\">\
           <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
           <p:sldIdLst>{sld_ids}</p:sldIdLst>\
           <p:sldSz cx=\"{SLIDE_WIDTH_EMU}\" cy=\"{SLIDE_HEIGHT_EMU}\"/>\
           <p:notesSz cx=\"6858000\" cy=\"9144000\"/>\
           <p:defaultTextStyle>\
             <a:defPPr><a:defRPr lang=\"zh-CN\"/></a:defPPr>\
           </p:defaultTextStyle>\
         </p:presentation>"
    )
}

fn build_presentation_rels_xml(slide_count: usize) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
           <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>\
           <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/presProps\" Target=\"presProps.xml\"/>\
           <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/viewProps\" Target=\"viewProps.xml\"/>\
           <Relationship Id=\"rId4\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/tableStyles\" Target=\"tableStyles.xml\"/>",
    );
    for idx in 1..=slide_count {
        let rid = idx + 4;
        xml.push_str(&format!(
            "<Relationship Id=\"rId{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{idx}.xml\"/>"
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

fn build_slide_rels_xml(slide_num: usize, has_notes: bool) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
           <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>",
    );
    if has_notes {
        xml.push_str(&format!(
            "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide\" Target=\"../notesSlides/notesSlide{slide_num}.xml\"/>"
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

fn build_notes_slide_xml(notes: &str, _slide_num: usize) -> String {
    let mut paras = String::new();
    for line in notes.lines() {
        paras.push_str("<a:p><a:r><a:rPr lang=\"zh-CN\" sz=\"1200\"/>");
        paras.push_str("<a:t>");
        escape_xml_into(&mut paras, line);
        paras.push_str("</a:t></a:r></a:p>");
    }
    if paras.is_empty() {
        paras.push_str("<a:p/>");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <p:notes xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                  xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                  xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
           <p:cSld>\
             <p:spTree>\
               <p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
               <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
               <p:sp>\
                 <p:nvSpPr><p:cNvPr id=\"2\" name=\"NotesBody\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr>\
                 <p:spPr><a:xfrm><a:off x=\"685800\" y=\"685800\"/><a:ext cx=\"5486400\" cy=\"7772400\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>\
                 <p:txBody><a:bodyPr/><a:lstStyle/>{paras}</p:txBody>\
               </p:sp>\
             </p:spTree>\
           </p:cSld>\
         </p:notes>"
    )
}

fn build_notes_slide_rels_xml(slide_num: usize) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
           <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"../slides/slide{slide_num}.xml\"/>\
         </Relationships>"
    )
}

const PPTX_PRES_PROPS_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<p:presPr xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
          xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
          xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>";

const PPTX_VIEW_PROPS_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<p:viewPr xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
          xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
          xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>";

const PPTX_TABLE_STYLES_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<a:tblStyleLst xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" def=\"{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}\"/>";

const PPTX_SLIDE_MASTER_RELS_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\
  <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/>\
</Relationships>";

const PPTX_SLIDE_LAYOUT_RELS_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/>\
</Relationships>";

const PPTX_SLIDE_LAYOUT_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<p:sldLayout xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
             xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             type=\"blank\" preserve=\"1\">\
  <p:cSld name=\"Blank\">\
    <p:spTree>\
      <p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
      <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
    </p:spTree>\
  </p:cSld>\
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>\
</p:sldLayout>";

const PPTX_SLIDE_MASTER_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<p:sldMaster xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
             xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
  <p:cSld>\
    <p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>\
    <p:spTree>\
      <p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
      <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
    </p:spTree>\
  </p:cSld>\
  <p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
  <p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst>\
  <p:txStyles>\
    <p:titleStyle><a:lvl1pPr algn=\"l\"><a:defRPr sz=\"3200\" b=\"1\"/></a:lvl1pPr></p:titleStyle>\
    <p:bodyStyle><a:lvl1pPr marL=\"274320\" indent=\"-228600\"><a:defRPr sz=\"1800\"/></a:lvl1pPr></p:bodyStyle>\
    <p:otherStyle><a:defPPr><a:defRPr lang=\"zh-CN\"/></a:defPPr></p:otherStyle>\
  </p:txStyles>\
</p:sldMaster>";

const PPTX_THEME_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Codex Native Theme\">\
  <a:themeElements>\
    <a:clrScheme name=\"CodexSlate\">\
      <a:dk1><a:srgbClr val=\"0F172A\"/></a:dk1>\
      <a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1>\
      <a:dk2><a:srgbClr val=\"1E293B\"/></a:dk2>\
      <a:lt2><a:srgbClr val=\"F8FAFC\"/></a:lt2>\
      <a:accent1><a:srgbClr val=\"2563EB\"/></a:accent1>\
      <a:accent2><a:srgbClr val=\"3B82F6\"/></a:accent2>\
      <a:accent3><a:srgbClr val=\"0EA5E9\"/></a:accent3>\
      <a:accent4><a:srgbClr val=\"10B981\"/></a:accent4>\
      <a:accent5><a:srgbClr val=\"F59E0B\"/></a:accent5>\
      <a:accent6><a:srgbClr val=\"6366F1\"/></a:accent6>\
      <a:hlink><a:srgbClr val=\"2563EB\"/></a:hlink>\
      <a:folHlink><a:srgbClr val=\"7C3AED\"/></a:folHlink>\
    </a:clrScheme>\
    <a:fontScheme name=\"CodexFonts\">\
      <a:majorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"Microsoft YaHei\"/><a:cs typeface=\"Calibri\"/></a:majorFont>\
      <a:minorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"Microsoft YaHei\"/><a:cs typeface=\"Calibri\"/></a:minorFont>\
    </a:fontScheme>\
    <a:fmtScheme name=\"CodexFmt\">\
      <a:fillStyleLst>\
        <a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
        <a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
        <a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
      </a:fillStyleLst>\
      <a:lnStyleLst>\
        <a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>\
        <a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>\
        <a:ln w=\"25400\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>\
      </a:lnStyleLst>\
      <a:effectStyleLst>\
        <a:effectStyle><a:effectLst/></a:effectStyle>\
        <a:effectStyle><a:effectLst/></a:effectStyle>\
        <a:effectStyle><a:effectLst/></a:effectStyle>\
      </a:effectStyleLst>\
      <a:bgFillStyleLst>\
        <a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
        <a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
        <a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
      </a:bgFillStyleLst>\
    </a:fmtScheme>\
  </a:themeElements>\
</a:theme>";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_marp_markdown_with_two_column_tables_and_notes_and_roundtrips() {
        let marp = "\
---
marp: true
theme: default
---

# 半导体检测智能体年度汇报

### 质量与工程效能双轮驱动

<!-- note: 欢迎各位评委，介绍年度核心成果。 -->

---

## 架构升级对比

### 传统人工流转
- Word / Excel 手工誊抄易出错
- 批次追溯耗时长

### 智能体原生闭环
- 零依赖直出 docx / xlsx / pptx
- 全链路自动归档

---

## 核心产线指标

| 产线 | 批次量 | 一次良率 |
| :--- | ---: | ---: |
| SMT-A | 1280 | 99.6% |
| SMT-B | 940 | 99.3% |

<!-- note: 重点强调 SMT-A 良率突破。 -->

---

# 谢谢倾听 / Q&A
";
        let slides = PptxWriter::parse_slides_from_markdown(marp).unwrap();
        assert_eq!(slides.len(), 4);
        assert_eq!(slides[0].layout, Some(PptxSlideLayout::Cover));
        assert_eq!(slides[1].layout, Some(PptxSlideLayout::TwoColumn));
        assert_eq!(slides[2].layout, Some(PptxSlideLayout::Table));
        assert_eq!(slides[3].layout, Some(PptxSlideLayout::Closing));

        let bytes =
            PptxWriter::render_slides_to_bytes(&slides, &PptxWriteOptions::default()).unwrap();
        let preview = PptxReader::extract_preview_from_bytes(&bytes).unwrap();
        assert_eq!(preview.slide_count, 4);
        assert_eq!(preview.slides[0].title, "半导体检测智能体年度汇报");
        assert!(preview.slides[0]
            .notes
            .as_deref()
            .unwrap_or("")
            .contains("欢迎各位评委"));
        assert_eq!(preview.slides[1].title, "架构升级对比");
        assert!(preview.slides[1]
            .body_lines
            .iter()
            .any(|l| l.contains("零依赖直出")));
        assert_eq!(preview.slides[2].tables.len(), 1);
        assert_eq!(
            preview.slides[2].tables[0].rows[0],
            vec!["SMT-A", "1280", "99.6%"]
        );
        assert_eq!(preview.slides[3].title, "谢谢倾听 / Q&A");
    }

    #[test]
    fn auto_paginates_overflow_bullets_and_large_tables_across_slides() {
        let many_bullets: Vec<String> = (1..=14).map(|i| format!("关键落地举措 #{i}")).collect();
        let many_rows: Vec<Vec<String>> = (1..=13)
            .map(|i| vec![format!("ITEM-{i:02}"), format!("{i}00")])
            .collect();

        let input = vec![
            PptxSlideInput {
                title: "长列表分页".into(),
                bullets: many_bullets,
                ..Default::default()
            },
            PptxSlideInput {
                title: "大表格分页".into(),
                table: Some(TableData::new(
                    vec!["料号".into(), "数量".into()],
                    many_rows,
                )),
                ..Default::default()
            },
        ];

        let bytes =
            PptxWriter::render_slides_to_bytes(&input, &PptxWriteOptions::default()).unwrap();
        let preview = PptxReader::extract_preview_from_bytes(&bytes).unwrap();
        // 14 bullets -> 2 slides (8 + 6); 13 table rows -> 2 slides (8 + 5) => 4 slides total
        assert_eq!(preview.slide_count, 4);
        assert_eq!(preview.slides[0].title, "长列表分页");
        assert_eq!(preview.slides[1].title, "长列表分页 (2/2)");
        assert_eq!(preview.slides[2].title, "大表格分页");
        assert_eq!(preview.slides[3].title, "大表格分页 (2/2)");
        assert_eq!(preview.slides[2].tables[0].rows.len(), 8);
        assert_eq!(preview.slides[3].tables[0].rows.len(), 5);
    }
}
