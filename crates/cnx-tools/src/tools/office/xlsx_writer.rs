//! Pure-Rust zero-dependency Excel (.xlsx / ECMA-376 SpreadsheetML) workbook writer.
//!
//! Supports single- and multi-sheet workbooks, frozen top header rows, AutoFilter
//! dropdowns, CJK-aware auto-fit column widths, zebra row styling, and automatic
//! text locking for leading-zero codes (`00412`) and >11-digit identifiers so Excel
//! never truncates leading zeros or mangles part/serial numbers into scientific notation.

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::docx_writer::{
    build_app_props_xml, build_core_props_xml, escape_xml_into, is_pipe_table_separator,
    parse_atx_heading, split_pipe_cells, SimpleZipWriter,
};
use super::slides::ReportInput;
use super::table::{unicode_width, TableData};
use super::xlsx::excel_col_label;
use super::{read_bounded_text_file, WorkspacePath, MAX_OFFICE_TEXT_FILE_BYTES};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct XlsxSheetInput {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl XlsxSheetInput {
    pub fn from_table(name: impl Into<String>, table: TableData) -> Self {
        Self {
            name: name.into(),
            headers: table.headers,
            rows: table.rows,
        }
    }
}

#[derive(Debug, Clone)]
pub struct XlsxWriteOptions {
    pub title: Option<String>,
    pub author: Option<String>,
    pub default_sheet_name: Option<String>,
    pub freeze_header: bool,
}

impl Default for XlsxWriteOptions {
    fn default() -> Self {
        Self {
            title: None,
            author: None,
            default_sheet_name: None,
            freeze_header: true,
        }
    }
}

pub struct XlsxWriter;

impl XlsxWriter {
    pub fn render_sheets_to_bytes(
        sheets: &[XlsxSheetInput],
        options: &XlsxWriteOptions,
    ) -> Result<Vec<u8>> {
        if sheets.is_empty() {
            bail!("XLSX workbook requires at least one worksheet");
        }
        if sheets
            .iter()
            .all(|s| s.headers.is_empty() && s.rows.is_empty())
        {
            bail!("XLSX workbook sheets must not all be empty");
        }

        let clean_names = sanitize_and_dedup_sheet_names(sheets);
        let sheet_count = sheets.len();

        let title_meta = options
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| clean_names.first().map(String::as_str))
            .unwrap_or("Workbook");
        let author_meta = options
            .author
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Codex Native Office");

        let content_types = build_xlsx_content_types_xml(sheet_count);
        let workbook_xml = build_workbook_xml(&clean_names);
        let workbook_rels = build_workbook_rels_xml(sheet_count);
        let styles_xml = build_xlsx_styles_xml();
        let core_xml = build_core_props_xml(title_meta, author_meta);
        let app_xml = build_app_props_xml();

        let mut zip = SimpleZipWriter::new();
        zip.add_file("[Content_Types].xml", content_types.as_bytes())?;
        zip.add_file("_rels/.rels", XLSX_ROOT_RELS_XML.as_bytes())?;
        zip.add_file("docProps/core.xml", core_xml.as_bytes())?;
        zip.add_file("docProps/app.xml", app_xml.as_bytes())?;
        zip.add_file("xl/workbook.xml", workbook_xml.as_bytes())?;
        zip.add_file("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes())?;
        zip.add_file("xl/styles.xml", styles_xml.as_bytes())?;

        for (idx, sheet) in sheets.iter().enumerate() {
            let ws_xml = render_worksheet_xml(sheet, idx == 0, options.freeze_header);
            zip.add_file(
                &format!("xl/worksheets/sheet{}.xml", idx + 1),
                ws_xml.as_bytes(),
            )?;
        }

        Ok(zip.finish())
    }

    pub fn write_sheets_to_file(
        output_path: &Path,
        sheets: &[XlsxSheetInput],
        options: &XlsxWriteOptions,
    ) -> Result<usize> {
        ensure_xlsx_extension(output_path)?;
        let bytes = Self::render_sheets_to_bytes(sheets, options)?;
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).with_context(|| {
                    format!("Failed to create parent directory: {}", parent.display())
                })?;
            }
        }
        fs::write(output_path, &bytes)
            .with_context(|| format!("Failed to write XLSX file: {}", output_path.display()))?;
        Ok(bytes.len())
    }

    /// Extract one or more worksheets from Markdown (supporting multiple pipe tables
    /// named after preceding ATX headings) or fallback CSV/TSV text.
    pub fn parse_sheets_from_text(
        raw: &str,
        delimiter: char,
        default_sheet_name: Option<&str>,
    ) -> Result<Vec<XlsxSheetInput>> {
        let normalized = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(raw)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        if normalized.trim().is_empty() {
            bail!("Input table content for xlsx_write cannot be empty");
        }

        let md_sheets = extract_markdown_tables_with_headings(&normalized, default_sheet_name);
        if !md_sheets.is_empty() {
            return Ok(md_sheets);
        }

        let table = TableData::parse_csv(&normalized, delimiter)?;
        let sheet_name = default_sheet_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Sheet1");
        Ok(vec![XlsxSheetInput::from_table(sheet_name, table)])
    }

    pub fn sheets_from_report(report: &ReportInput) -> Result<Vec<XlsxSheetInput>> {
        // Validate report invariants via render()
        let _ = report.render()?;
        let mut summary_rows = vec![
            vec!["报告标题".to_string(), report.title.clone()],
            vec!["编制人".to_string(), report.author.clone()],
            vec!["编制日期".to_string(), report.date.clone()],
            vec!["执行摘要".to_string(), report.summary.clone()],
        ];
        for (k, v) in &report.kpis {
            summary_rows.push(vec![format!("KPI · {k}"), v.clone()]);
        }
        Ok(vec![
            XlsxSheetInput {
                name: "摘要与KPI".to_string(),
                headers: vec!["项目".to_string(), "内容 / 指标值".to_string()],
                rows: summary_rows,
            },
            XlsxSheetInput::from_table("明细数据", report.table.clone()),
        ])
    }
}

pub(super) async fn execute_xlsx_write(
    workspace: &WorkspacePath,
    arguments: &Value,
) -> Result<String> {
    let raw_out = arguments
        .get("file_path")
        .and_then(|v| v.as_str())
        .or_else(|| arguments.get("output_path").and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing 'file_path' (target .xlsx path) for xlsx_write"))?
        .to_string();

    ensure_xlsx_extension(Path::new(&raw_out))?;
    let out_path = workspace.for_write(&raw_out)?;

    let explicit_sheets: Option<Vec<XlsxSheetInput>> = arguments
        .get("sheets")
        .map(|v| serde_json::from_value(v.clone()).context("Invalid 'sheets' array for xlsx_write"))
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

    let sheet_name = arguments
        .get("sheet")
        .map(|v| {
            v.as_str()
                .map(|s| s.trim().to_string())
                .ok_or_else(|| anyhow!("Invalid 'sheet' parameter: expected string"))
        })
        .transpose()?
        .filter(|s| !s.is_empty());

    let title = arguments
        .get("title")
        .map(|v| {
            v.as_str()
                .map(|s| s.trim().to_string())
                .ok_or_else(|| anyhow!("Invalid 'title' parameter: expected string"))
        })
        .transpose()?
        .filter(|s| !s.is_empty());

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

    let has_explicit_delim = arguments.get("delimiter").is_some();
    let delimiter = super::table_delimiter(arguments)?;

    tokio::task::spawn_blocking(move || {
        let sheets = if let Some(sheets) = explicit_sheets {
            sheets
        } else if let Some(report) = report_input {
            XlsxWriter::sheets_from_report(&report)?
        } else if let Some(content) = inline_content {
            XlsxWriter::parse_sheets_from_text(&content, delimiter, sheet_name.as_deref())?
        } else if let Some(src) = source_path {
            let raw = read_bounded_text_file(&src, MAX_OFFICE_TEXT_FILE_BYTES)?;
            let ext = src
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "json" {
                if let Ok(sheets) = serde_json::from_str::<Vec<XlsxSheetInput>>(&raw) {
                    sheets
                } else {
                    let rep: ReportInput = serde_json::from_str(&raw)
                        .context("JSON source_path for xlsx_write must be a 'sheets' array or 'ReportInput'")?;
                    XlsxWriter::sheets_from_report(&rep)?
                }
            } else {
                let eff_delim = if !has_explicit_delim && ext == "tsv" {
                    '\t'
                } else {
                    delimiter
                };
                XlsxWriter::parse_sheets_from_text(&raw, eff_delim, sheet_name.as_deref())?
            }
        } else {
            bail!(
                "Missing data for xlsx_write: provide 'sheets', 'content' (Markdown table or CSV/TSV), 'source_path', or 'report'"
            );
        };

        let opts = XlsxWriteOptions {
            title,
            author,
            default_sheet_name: sheet_name,
            freeze_header: true,
        };
        let byte_len = XlsxWriter::write_sheets_to_file(&out_path, &sheets, &opts)?;
        Ok(format!(
            "✅ Excel workbook generated: {} ({} sheet(s), {} bytes)",
            raw_out,
            sheets.len(),
            byte_len
        ))
    })
    .await
    .context("Office xlsx_write worker panicked")?
}

pub fn ensure_xlsx_extension(path: &Path) -> Result<()> {
    let is_xlsx = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
    if !is_xlsx {
        bail!(
            "Target path '{}' for xlsx_write must end with '.xlsx' (use 'source_path' to read an input CSV/TSV/Markdown file)",
            path.display()
        );
    }
    Ok(())
}

fn extract_markdown_tables_with_headings(
    normalized: &str,
    default_first_name: Option<&str>,
) -> Vec<XlsxSheetInput> {
    let lines: Vec<&str> = normalized.lines().collect();
    let mut sheets = Vec::new();
    let mut last_heading: Option<String> = None;
    let mut i = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = if trimmed.starts_with("```") {
                "```"
            } else {
                "~~~"
            };
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                i += 1;
            }
            i += 1;
            continue;
        }
        if let Some((_, h)) = parse_atx_heading(trimmed) {
            if !h.is_empty() {
                last_heading = Some(h);
            }
            i += 1;
            continue;
        }
        if i + 1 < lines.len()
            && trimmed.contains('|')
            && is_pipe_table_separator(lines[i + 1].trim())
        {
            let mut headers = split_pipe_cells(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let rt = lines[i].trim();
                if rt.is_empty() || !rt.contains('|') {
                    break;
                }
                rows.push(split_pipe_cells(rt));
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
            let name = if sheets.is_empty() {
                default_first_name
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| last_heading.take())
                    .unwrap_or_else(|| "Sheet1".to_string())
            } else {
                last_heading
                    .take()
                    .unwrap_or_else(|| format!("Sheet{}", sheets.len() + 1))
            };
            sheets.push(XlsxSheetInput {
                name,
                headers,
                rows,
            });
            continue;
        }
        i += 1;
    }

    sheets
}

fn sanitize_sheet_name(raw: &str, fallback_idx: usize) -> String {
    let cleaned: String = raw
        .trim()
        .trim_matches('\'')
        .chars()
        .filter(|&c| {
            let code = c as u32;
            !matches!(c, ':' | '\\' | '/' | '?' | '*' | '[' | ']')
                && matches!(code, 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return format!("Sheet{fallback_idx}");
    }
    trimmed.chars().take(31).collect()
}

fn sanitize_and_dedup_sheet_names(sheets: &[XlsxSheetInput]) -> Vec<String> {
    let mut used_lower = HashSet::new();
    let mut out = Vec::with_capacity(sheets.len());

    for (idx, sheet) in sheets.iter().enumerate() {
        let base = sanitize_sheet_name(&sheet.name, idx + 1);
        let mut candidate = base.clone();
        let mut suffix = 2usize;
        while !used_lower.insert(candidate.to_lowercase()) {
            let tag = format!(" ({suffix})");
            let max_base_chars = 31usize.saturating_sub(tag.chars().count());
            let prefix: String = base.chars().take(max_base_chars).collect();
            candidate = format!("{prefix}{tag}");
            suffix += 1;
        }
        out.push(candidate);
    }
    out
}

/// Classify whether `raw` is safe to write as an Excel numeric `<c><v>` value.
///
/// Preserves leading-zero identifiers (`00412`, `-012`) and >11-digit numbers
/// (`20261215000123`, phone numbers, part/lot codes) as strings so Excel never
/// strips leading zeros or displays scientific notation (`2.02612E+13`).
fn classify_excel_number(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('+') {
        return None;
    }
    let unsigned = trimmed.strip_prefix('-').unwrap_or(trimmed);
    if unsigned.is_empty() {
        return None;
    }

    let (int_part, frac_part) = match unsigned.split_once('.') {
        Some((i, f)) => {
            if i.is_empty() || f.is_empty() {
                return None;
            }
            (i, Some(f))
        }
        None => (unsigned, None),
    };

    if !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if let Some(frac) = frac_part {
        if !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }

    // Leading-zero identifier protection (e.g. "00412" stays text; "0" and "0.25" are numbers)
    if int_part.len() > 1 && int_part.starts_with('0') {
        return None;
    }

    // Excel 11-digit scientific-notation / 15-digit IEEE-754 precision threshold
    let total_digits = int_part.len() + frac_part.map_or(0, str::len);
    if total_digits > 11 {
        return None;
    }

    let parsed: f64 = trimmed.parse().ok()?;
    if !parsed.is_finite() {
        return None;
    }
    Some(trimmed.to_string())
}

fn render_worksheet_xml(
    sheet: &XlsxSheetInput,
    is_active_tab: bool,
    freeze_header: bool,
) -> String {
    let has_header = !sheet.headers.is_empty();
    let col_count = sheet
        .headers
        .len()
        .max(sheet.rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let total_sheet_rows = usize::from(has_header) + sheet.rows.len();

    let mut xml = String::with_capacity(4096 + sheet.rows.len() * 128);
    xml.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
                    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">",
    );

    // 1. sheetViews (freeze header row when present)
    xml.push_str("<sheetViews><sheetView ");
    if is_active_tab {
        xml.push_str("tabSelected=\"1\" ");
    }
    xml.push_str("workbookViewId=\"0\">");
    if freeze_header && has_header && !sheet.rows.is_empty() {
        xml.push_str(
            "<pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/>\
             <selection pane=\"bottomLeft\" activeCell=\"A2\" sqref=\"A2\"/>",
        );
    }
    xml.push_str("</sheetView></sheetViews>");

    // 2. sheetFormatPr
    xml.push_str("<sheetFormatPr defaultRowHeight=\"20\" customHeight=\"1\"/>");

    // 3. cols (CJK-aware auto-fit column widths)
    xml.push_str("<cols>");
    for col_idx in 0..col_count {
        let mut max_w = sheet
            .headers
            .get(col_idx)
            .map(|h| unicode_width(h) + 4) // +4 room for AutoFilter dropdown arrow
            .unwrap_or(8);
        for row in sheet.rows.iter().take(200) {
            if let Some(cell) = row.get(col_idx) {
                let cell_w = cell.lines().map(unicode_width).max().unwrap_or(0) + 2;
                max_w = max_w.max(cell_w);
            }
        }
        let excel_width = (max_w.clamp(10, 60) as f64) * 1.12;
        let col_1 = col_idx + 1;
        xml.push_str(&format!(
            "<col min=\"{col_1}\" max=\"{col_1}\" width=\"{excel_width:.2}\" customWidth=\"1\"/>"
        ));
    }
    xml.push_str("</cols>");

    // 4. sheetData
    xml.push_str("<sheetData>");
    let mut excel_row_num = 1usize;

    if has_header {
        xml.push_str(&format!(
            "<row r=\"{excel_row_num}\" ht=\"24\" customHeight=\"1\">"
        ));
        for col_idx in 0..col_count {
            let cell_ref = format!("{}{excel_row_num}", excel_col_label(col_idx));
            let val = sheet.headers.get(col_idx).map(String::as_str).unwrap_or("");
            append_inline_str_cell(&mut xml, &cell_ref, 1, val);
        }
        xml.push_str("</row>");
        excel_row_num += 1;
    }

    for (data_idx, row) in sheet.rows.iter().enumerate() {
        let is_odd = data_idx % 2 == 1;
        let text_style = if is_odd { 3 } else { 2 };
        let num_style = if is_odd { 5 } else { 4 };

        xml.push_str(&format!(
            "<row r=\"{excel_row_num}\" ht=\"20\" customHeight=\"1\">"
        ));
        for col_idx in 0..col_count {
            let cell_ref = format!("{}{excel_row_num}", excel_col_label(col_idx));
            let val = row.get(col_idx).map(String::as_str).unwrap_or("");
            if val.is_empty() {
                xml.push_str(&format!("<c r=\"{cell_ref}\" s=\"{text_style}\"/>"));
            } else if let Some(num_lit) = classify_excel_number(val) {
                xml.push_str(&format!(
                    "<c r=\"{cell_ref}\" s=\"{num_style}\"><v>{num_lit}</v></c>"
                ));
            } else if val.eq_ignore_ascii_case("true") || val.eq_ignore_ascii_case("false") {
                let b_flag = if val.eq_ignore_ascii_case("true") {
                    "1"
                } else {
                    "0"
                };
                xml.push_str(&format!(
                    "<c r=\"{cell_ref}\" s=\"{text_style}\" t=\"b\"><v>{b_flag}</v></c>"
                ));
            } else {
                append_inline_str_cell(&mut xml, &cell_ref, text_style, val);
            }
        }
        xml.push_str("</row>");
        excel_row_num += 1;
    }

    xml.push_str("</sheetData>");

    // 5. autoFilter (must appear after sheetData per ECMA-376 CT_Worksheet)
    if has_header && total_sheet_rows >= 2 {
        let last_col = excel_col_label(col_count - 1);
        xml.push_str(&format!(
            "<autoFilter ref=\"A1:{last_col}{total_sheet_rows}\"/>"
        ));
    }

    xml.push_str("</worksheet>");
    xml
}

fn append_inline_str_cell(out: &mut String, cell_ref: &str, style_idx: usize, text: &str) {
    out.push_str(&format!(
        "<c r=\"{cell_ref}\" s=\"{style_idx}\" t=\"inlineStr\"><is>"
    ));
    if text.starts_with(' ')
        || text.ends_with(' ')
        || text.contains("  ")
        || text.contains('\n')
        || text.contains('\t')
    {
        out.push_str("<t xml:space=\"preserve\">");
    } else {
        out.push_str("<t>");
    }
    escape_xml_into(out, text);
    out.push_str("</t></is></c>");
}

const XLSX_ROOT_RELS_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
  <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
  <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
</Relationships>";

fn build_xlsx_content_types_xml(sheet_count: usize) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
           <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
           <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
           <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
           <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\
           <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
           <Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>",
    );
    for idx in 1..=sheet_count {
        xml.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{idx}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
    }
    xml.push_str("</Types>");
    xml
}

fn build_workbook_xml(sheet_names: &[String]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
                   xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
           <workbookViews><workbookView xWindow=\"0\" yWindow=\"0\" windowWidth=\"24000\" windowHeight=\"14400\"/></workbookViews>\
           <sheets>",
    );
    for (idx, name) in sheet_names.iter().enumerate() {
        let sheet_id = idx + 1;
        let mut escaped = String::new();
        escape_xml_into(&mut escaped, name);
        xml.push_str(&format!(
            "<sheet name=\"{escaped}\" sheetId=\"{sheet_id}\" r:id=\"rId{sheet_id}\"/>"
        ));
    }
    xml.push_str("</sheets></workbook>");
    xml
}

fn build_workbook_rels_xml(sheet_count: usize) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for idx in 1..=sheet_count {
        xml.push_str(&format!(
            "<Relationship Id=\"rId{idx}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{idx}.xml\"/>"
        ));
    }
    let styles_rid = sheet_count + 1;
    xml.push_str(&format!(
        "<Relationship Id=\"rId{styles_rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
         </Relationships>"
    ));
    xml
}

fn build_xlsx_styles_xml() -> &'static str {
    // Note: Excel requires fills[0]=none and fills[1]=gray125 by specification before custom fills.
    "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
  <fonts count=\"2\">\
    <font><sz val=\"11\"/><color rgb=\"FF1F2328\"/><name val=\"Microsoft YaHei\"/><family val=\"2\"/></font>\
    <font><b/><sz val=\"11\"/><color rgb=\"FF0F172A\"/><name val=\"Microsoft YaHei\"/><family val=\"2\"/></font>\
  </fonts>\
  <fills count=\"4\">\
    <fill><patternFill patternType=\"none\"/></fill>\
    <fill><patternFill patternType=\"gray125\"/></fill>\
    <fill><patternFill patternType=\"solid\"><fgColor rgb=\"FFE2E8F0\"/><bgColor indexed=\"64\"/></patternFill></fill>\
    <fill><patternFill patternType=\"solid\"><fgColor rgb=\"FFF8FAFC\"/><bgColor indexed=\"64\"/></patternFill></fill>\
  </fills>\
  <borders count=\"2\">\
    <border><left/><right/><top/><bottom/><diagonal/></border>\
    <border>\
      <left style=\"thin\"><color rgb=\"FFCBD5E1\"/></left>\
      <right style=\"thin\"><color rgb=\"FFCBD5E1\"/></right>\
      <top style=\"thin\"><color rgb=\"FFCBD5E1\"/></top>\
      <bottom style=\"thin\"><color rgb=\"FFCBD5E1\"/></bottom>\
      <diagonal/>\
    </border>\
  </borders>\
  <cellStyleXfs count=\"1\">\
    <xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/>\
  </cellStyleXfs>\
  <cellXfs count=\"6\">\
    <xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>\
    <xf numFmtId=\"0\" fontId=\"1\" fillId=\"2\" borderId=\"1\" xfId=\"0\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\">\
      <alignment horizontal=\"left\" vertical=\"center\" wrapText=\"1\"/>\
    </xf>\
    <xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"1\" xfId=\"0\" applyFont=\"1\" applyBorder=\"1\" applyAlignment=\"1\">\
      <alignment horizontal=\"left\" vertical=\"center\" wrapText=\"1\"/>\
    </xf>\
    <xf numFmtId=\"0\" fontId=\"0\" fillId=\"3\" borderId=\"1\" xfId=\"0\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\">\
      <alignment horizontal=\"left\" vertical=\"center\" wrapText=\"1\"/>\
    </xf>\
    <xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"1\" xfId=\"0\" applyFont=\"1\" applyBorder=\"1\" applyAlignment=\"1\">\
      <alignment horizontal=\"right\" vertical=\"center\"/>\
    </xf>\
    <xf numFmtId=\"0\" fontId=\"0\" fillId=\"3\" borderId=\"1\" xfId=\"0\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\">\
      <alignment horizontal=\"right\" vertical=\"center\"/>\
    </xf>\
  </cellXfs>\
  <cellStyles count=\"1\">\
    <cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/>\
  </cellStyles>\
</styleSheet>"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::office::{DocxReader, XlsxReader};

    #[test]
    fn preserves_leading_zeros_and_long_ids_as_strings_while_typing_real_numbers() {
        assert_eq!(classify_excel_number("0"), Some("0".into()));
        assert_eq!(classify_excel_number("0.25"), Some("0.25".into()));
        assert_eq!(classify_excel_number("-120.5"), Some("-120.5".into()));
        assert_eq!(
            classify_excel_number("99999999999"),
            Some("99999999999".into())
        );

        // Leading-zero codes and >=12-digit numbers stay text
        assert_eq!(classify_excel_number("00412"), None);
        assert_eq!(classify_excel_number("-012"), None);
        assert_eq!(classify_excel_number("00"), None);
        assert_eq!(classify_excel_number("202612150001"), None);
        assert_eq!(classify_excel_number("+8613800138000"), None);
        assert_eq!(classify_excel_number("=SUM(A1:A2)"), None);
    }

    #[test]
    fn renders_multisheet_xlsx_from_markdown_and_roundtrips_via_xlsx_reader() {
        let md = "\
## 批次汇总

| 批次号 | 抽检编码 | 数量 | 合格 |
| :--- | :--- | ---: | :--- |
| 20261215000188 | 00412 | 500 | true |
| 20261215000189 | 00089 | 125.5 | false |

## 异常记录

| 料号 | 原因 |
| :--- | :--- |
| TPS5430 | 丝印偏移 & <0.1mm |
";
        let sheets = XlsxWriter::parse_sheets_from_text(md, ',', None).unwrap();
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[0].name, "批次汇总");
        assert_eq!(sheets[1].name, "异常记录");

        let bytes =
            XlsxWriter::render_sheets_to_bytes(&sheets, &XlsxWriteOptions::default()).unwrap();

        let sheet1_xml = String::from_utf8(
            DocxReader::extract_zip_entry(&bytes, "xl/worksheets/sheet1.xml").unwrap(),
        )
        .unwrap();
        // Verify frozen header, autofilter, leading-zero inlineStr, and numeric value cell
        assert!(sheet1_xml.contains("state=\"frozen\""));
        assert!(sheet1_xml.contains("<autoFilter ref=\"A1:D3\"/>"));
        assert!(sheet1_xml.contains("t=\"inlineStr\"><is><t>00412</t></is></c>"));
        assert!(sheet1_xml.contains("t=\"inlineStr\"><is><t>20261215000188</t></is></c>"));
        assert!(sheet1_xml.contains("><v>500</v></c>"));

        let p1 = XlsxReader::extract_preview_from_bytes(&bytes, None, 50).unwrap();
        assert_eq!(p1.sheet_names, vec!["批次汇总", "异常记录"]);
        assert_eq!(p1.headers, vec!["批次号", "抽检编码", "数量", "合格"]);
        assert_eq!(p1.rows[0], vec!["20261215000188", "00412", "500", "TRUE"]);
        assert_eq!(
            p1.rows[1],
            vec!["20261215000189", "00089", "125.5", "FALSE"]
        );

        let p2 = XlsxReader::extract_preview_from_bytes(&bytes, Some("异常记录"), 50).unwrap();
        assert_eq!(p2.rows, vec![vec!["TPS5430", "丝印偏移 & <0.1mm"]]);
    }

    #[test]
    fn sanitizes_and_deduplicates_invalid_sheet_names() {
        let mk = |name: &str| XlsxSheetInput {
            name: name.to_string(),
            headers: vec!["A".into()],
            rows: vec![vec!["1".into()]],
        };
        let names = sanitize_and_dedup_sheet_names(&[
            mk("Q1/Q2: [Revenue]*?"),
            mk("Q1/Q2: [Revenue]*?"),
            mk("   "),
            mk(&"超长工作表名称测试".repeat(5)),
        ]);
        assert_eq!(names[0], "Q1Q2 Revenue");
        assert_eq!(names[1], "Q1Q2 Revenue (2)");
        assert_eq!(names[2], "Sheet3");
        assert_eq!(names[3].chars().count(), 31);
    }
}
