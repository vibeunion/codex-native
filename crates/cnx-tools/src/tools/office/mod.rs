use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::{Tool, WorkspacePath};

mod document;
mod docx;
mod docx_writer;
mod pdf;
mod pptx;
mod slides;
mod table;
mod xlsx;
mod xlsx_writer;

pub use document::{extract_office_document_text, is_supported_office_document_path};
pub use docx::DocxReader;
pub use docx_writer::{DocxWriteOptions, DocxWriter};
pub use pdf::{
    extract_pdf_page_range, extract_pdf_preview, extract_pdf_preview_background_safe,
    locate_in_pdf, PdfPageExtract, PdfPageMatch, PdfPreview,
};
pub use pptx::{
    PptxDeckPreview, PptxReader, PptxSlideContent, PptxSlideInput, PptxSlideLayout,
    PptxWriteOptions, PptxWriter,
};
pub use slides::{AsciiChart, ReportInput, SlidesGenerator};
pub use table::{TableData, TableQuery};
pub use xlsx::{XlsxReader, XlsxWorkbookPreview};
pub use xlsx_writer::{XlsxSheetInput, XlsxWriteOptions, XlsxWriter};

const MAX_OFFICE_TEXT_FILE_BYTES: u64 = 16 * 1024 * 1024;

fn read_bounded_text_file(path: &Path, max_bytes: u64) -> Result<String> {
    let mut file =
        File::open(path).with_context(|| format!("Failed to read file: {}", path.display()))?;
    let meta = file
        .metadata()
        .with_context(|| format!("Failed to inspect file: {}", path.display()))?;
    if meta.len() > max_bytes {
        bail!(
            "File exceeds {} MiB limit: {}",
            max_bytes / (1024 * 1024),
            path.display()
        );
    }
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    (&mut file)
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("Failed to read file: {}", path.display()))?;
    if bytes.len() as u64 > max_bytes {
        bail!(
            "File exceeds {} MiB limit: {}",
            max_bytes / (1024 * 1024),
            path.display()
        );
    }
    String::from_utf8(bytes).with_context(|| format!("File is not valid UTF-8: {}", path.display()))
}

fn optional_argument<T: serde::de::DeserializeOwned>(
    arguments: &Value,
    name: &str,
) -> Result<Option<T>> {
    arguments
        .get(name)
        .map(|value| {
            serde_json::from_value(value.clone())
                .with_context(|| format!("Invalid '{name}' parameter"))
        })
        .transpose()
}

fn table_delimiter(arguments: &Value) -> Result<char> {
    if let Some(delimiter) = optional_argument::<String>(arguments, "delimiter")? {
        let mut chars = delimiter.chars();
        let delimiter = chars
            .next()
            .filter(|ch| !matches!(ch, '"' | '\n' | '\r'))
            .ok_or_else(|| {
                anyhow!("Delimiter must be one character other than quote or newline")
            })?;
        if chars.next().is_some() {
            bail!("Delimiter must be exactly one character");
        }
        return Ok(delimiter);
    }
    let extension = arguments["file_path"]
        .as_str()
        .and_then(|path| Path::new(path).extension())
        .and_then(|extension| extension.to_str());
    Ok(
        if extension.is_some_and(|extension| extension.eq_ignore_ascii_case("tsv")) {
            '\t'
        } else {
            ','
        },
    )
}

pub struct OfficeTool {
    workspace: WorkspacePath,
}

impl OfficeTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace: WorkspacePath::new(workspace_dir),
        }
    }
}

#[async_trait]
impl Tool for OfficeTool {
    fn name(&self) -> &str {
        "office"
    }

    fn description(&self) -> &str {
        "Native Rust zero-dependency office suite tool. Supports reading and generating Word (.docx: 'docx_write'/'docx_read'/'docx_stats'), Excel (.xlsx: 'xlsx_write'/'xlsx_read'), and PowerPoint (.pptx: 'pptx_write'/'pptx_read'), PDF text extraction ('read_pdf'), CSV/TSV table querying/statistics/Markdown conversion, Marp slide decks ('slides_gen'), Unicode charts ('chart_bar'), and formal reports ('report_gen')."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "report": {
                    "type": "object",
                    "required": ["title", "author", "date", "summary", "kpis", "table"],
                    "properties": {
                        "title": {"type": "string"}, "author": {"type": "string"}, "date": {"type": "string"}, "summary": {"type": "string"},
                        "kpis": {"type": "array", "items": {"type": "array", "items": {"type": "string"}, "minItems": 2, "maxItems": 2}},
                        "table": {"type": "object", "required": ["headers", "rows"], "properties": {"headers": {"type": "array", "items": {"type": "string"}}, "rows": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}}}}
                    }
                },
                "sheets": {
                    "type": "array",
                    "description": "Optional multi-sheet array for 'xlsx_write': [{name, headers, rows}]",
                    "items": { "type": "object", "required": ["name", "headers", "rows"], "properties": { "name": {"type": "string"}, "headers": {"type": "array", "items": {"type": "string"}}, "rows": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}} } }
                },
                "slides_data": {
                    "type": "array",
                    "description": "Optional structured slides array for 'pptx_write': [{layout?, title, subtitle?, bullets?, left_title?, left_bullets?, right_title?, right_bullets?, table?, notes?}]",
                    "items": { "type": "object" }
                },
                "action": {
                    "type": "string",
                    "enum": ["csv_query", "csv_to_md", "md_to_csv", "table_stats", "xlsx_write", "xlsx_read", "docx_write", "docx_read", "docx_stats", "pptx_write", "pptx_read", "read_pdf", "slides_gen", "chart_bar", "report_gen"],
                    "description": "Office action: 'docx_write' (generate Word .docx), 'docx_read' (read .docx), 'docx_stats' (word/char stats), 'xlsx_write' (generate single/multi-sheet Excel .xlsx with frozen header & auto-width), 'xlsx_read' (read .xlsx), 'pptx_write' (generate 16:9 PowerPoint .pptx), 'pptx_read' (read .pptx slides & notes), 'read_pdf' (read .pdf), 'csv_query', 'csv_to_md', 'md_to_csv', 'table_stats', 'slides_gen' (Marp .md), 'chart_bar', 'report_gen'"
                },
                "file_path": { "type": "string", "description": "Target workspace path (output .docx/.xlsx/.pptx path for write actions; input file path for read actions)" },
                "source_path": { "type": "string", "description": "Optional input Markdown/CSV/TSV/JSON path inside workspace to convert for 'docx_write', 'xlsx_write', or 'pptx_write'" },
                "author": { "type": "string", "description": "Optional author metadata for 'docx_write', 'xlsx_write', or 'pptx_write'" },
                "sheet": { "type": "string", "description": "Optional worksheet name (for 'xlsx_write' default sheet or 'xlsx_read' target sheet/1-based index)" },
                "content": { "type": "string", "description": "Inline Markdown, Marp deck, or CSV/TSV content" },
                "delimiter": { "type": "string", "description": "Delimiter for CSV/TSV, default is ',' (or '\\t' for TSV)" },
                "filter_col": { "type": "string", "description": "Column name to filter by" },
                "filter_op": { "type": "string", "description": "Filter operator: '=', '!=', 'contains', '>', '<', '>=', '<='" },
                "filter_val": { "type": "string", "description": "Value to match for filter" },
                "select_cols": { "type": "array", "items": { "type": "string" }, "description": "List of columns to select in output" },
                "sort_by": { "type": "string", "description": "Column name to sort by" },
                "ascending": { "type": "boolean", "description": "Sort direction (default true)" },
                "limit": { "type": "integer", "description": "Max rows to return" },
                "target_col": { "type": "string", "description": "Target column name for 'table_stats'" },
                "title": { "type": "string", "description": "Title for document, workbook, slide deck, or report" },
                "topic": { "type": "string", "description": "Topic or subtitle for slides/pptx/report" },
                "num_slides": { "type": "integer", "minimum": 3, "maximum": 100, "default": 5, "description": "Total number of slides, including title, agenda and Q&A (3 to 100, default 5)" },
                "labels": { "type": "array", "items": { "type": "string" }, "description": "Labels for bar chart" },
                "values": { "type": "array", "items": { "type": "number" }, "description": "Values for bar chart" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let action = arguments
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Missing 'action' parameter"))?;

        let delimiter = table_delimiter(&arguments)?;

        let load_table_sync =
            move |content: Option<String>, path: Option<PathBuf>| -> Result<TableData> {
                if let Some(content) = content {
                    TableData::parse_csv(&content, delimiter)
                } else if let Some(path) = path {
                    let text = read_bounded_text_file(&path, MAX_OFFICE_TEXT_FILE_BYTES)?;
                    TableData::parse_csv(&text, delimiter)
                } else {
                    bail!("Either 'content' or 'file_path' must be provided for table operations")
                }
            };

        let resolve_optional_path = || -> Result<Option<PathBuf>> {
            arguments
                .get("file_path")
                .and_then(|v| v.as_str())
                .map(|s| self.workspace.existing(s))
                .transpose()
        };

        match action {
            "csv_query" => {
                let inline_content = arguments
                    .get("content")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                let resolved_path = if inline_content.is_none() {
                    resolve_optional_path()?
                } else {
                    None
                };
                let filter_col: Option<String> = optional_argument(&arguments, "filter_col")?;
                let filter_op: Option<String> = optional_argument(&arguments, "filter_op")?;
                let filter_val: Option<String> = optional_argument(&arguments, "filter_val")?;
                let select_cols: Option<Vec<String>> =
                    optional_argument(&arguments, "select_cols")?;
                let sort_by: Option<String> = optional_argument(&arguments, "sort_by")?;
                let ascending = optional_argument(&arguments, "ascending")?.unwrap_or(true);
                let limit = optional_argument(&arguments, "limit")?;

                tokio::task::spawn_blocking(move || {
                    let table = load_table_sync(inline_content, resolved_path)?;
                    let queried = table.query(TableQuery {
                        filter_col: filter_col.as_deref(),
                        filter_op: filter_op.as_deref(),
                        filter_val: filter_val.as_deref(),
                        select_cols: select_cols.as_deref(),
                        sort_by: sort_by.as_deref(),
                        ascending,
                        limit,
                    })?;

                    let md = queried.to_markdown();
                    Ok(format!(
                        "📋 Queried Table Result ({} rows):\n\n{}",
                        queried.rows.len(),
                        md
                    ))
                })
                .await
                .context("Office csv_query worker panicked")?
            }
            "csv_to_md" => {
                let inline_content = arguments
                    .get("content")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                let resolved_path = if inline_content.is_none() {
                    resolve_optional_path()?
                } else {
                    None
                };
                tokio::task::spawn_blocking(move || {
                    let table = load_table_sync(inline_content, resolved_path)?;
                    Ok(table.to_markdown())
                })
                .await
                .context("Office csv_to_md worker panicked")?
            }
            "md_to_csv" => {
                let inline_content = arguments
                    .get("content")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                let resolved_path = if inline_content.is_none() {
                    Some(
                        resolve_optional_path()?
                            .ok_or_else(|| anyhow!("Missing 'content' or 'file_path'"))?,
                    )
                } else {
                    None
                };
                tokio::task::spawn_blocking(move || {
                    let md_text = match (inline_content, resolved_path) {
                        (Some(c), _) => c,
                        (None, Some(path)) => {
                            read_bounded_text_file(&path, MAX_OFFICE_TEXT_FILE_BYTES)?
                        }
                        (None, None) => bail!("Missing 'content' or 'file_path'"),
                    };
                    let table = TableData::parse_markdown(&md_text)?;
                    Ok(table.to_csv(delimiter))
                })
                .await
                .context("Office md_to_csv worker panicked")?
            }
            "table_stats" => {
                let inline_content = arguments
                    .get("content")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                let resolved_path = if inline_content.is_none() {
                    resolve_optional_path()?
                } else {
                    None
                };
                let col = arguments
                    .get("target_col")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("Missing 'target_col' for table_stats"))?
                    .to_string();
                tokio::task::spawn_blocking(move || {
                    let table = load_table_sync(inline_content, resolved_path)?;
                    let stats = table.column_stats(&col)?;
                    Ok(serde_json::to_string_pretty(&stats)?)
                })
                .await
                .context("Office table_stats worker panicked")?
            }
            "xlsx_write" => xlsx_writer::execute_xlsx_write(&self.workspace, &arguments).await,
            "xlsx_read" => {
                let path_str = arguments
                    .get("file_path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("Missing 'file_path' for xlsx_read"))?
                    .to_string();
                let path = self.workspace.existing(&path_str)?;
                let sheet: Option<String> = optional_argument(&arguments, "sheet")?;
                let limit = optional_argument::<usize>(&arguments, "limit")?.unwrap_or(200);
                tokio::task::spawn_blocking(move || {
                    let preview =
                        XlsxReader::extract_preview_from_file(&path, sheet.as_deref(), limit)?;
                    Ok(format!(
                        "📊 XLSX Workbook ({}):\n\n{}",
                        path_str,
                        preview.to_markdown_summary()
                    ))
                })
                .await
                .context("Office xlsx_read worker panicked")?
            }
            "docx_write" => docx_writer::execute_docx_write(&self.workspace, &arguments).await,
            "pptx_write" => pptx::execute_pptx_write(&self.workspace, &arguments).await,
            "pptx_read" => pptx::execute_pptx_read(&self.workspace, &arguments).await,
            "docx_read" => {
                let path_str = arguments
                    .get("file_path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("Missing 'file_path' for docx_read"))?
                    .to_string();
                let path = self.workspace.existing(&path_str)?;
                tokio::task::spawn_blocking(move || {
                    let text = DocxReader::extract_text_from_file(&path)?;
                    Ok(format!(
                        "📄 Extracted text from DOCX ({}):\n\n{}",
                        path_str, text
                    ))
                })
                .await
                .context("Office docx_read worker panicked")?
            }
            "read_pdf" => {
                let path_str = arguments
                    .get("file_path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("Missing 'file_path' for read_pdf"))?
                    .to_string();
                let path = self.workspace.existing(&path_str)?;
                tokio::task::spawn_blocking(move || {
                    let preview = extract_pdf_preview(&path, 48_000)?;
                    let pages = preview
                        .page_count
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "unknown".into());
                    Ok(format!(
                        "📕 PDF ({}, pages: {}, method: {}, {} bytes):\n\n{}",
                        path_str, pages, preview.method, preview.file_size_bytes, preview.text
                    ))
                })
                .await
                .context("Office read_pdf worker panicked")?
            }
            "docx_stats" => {
                let resolved_path = resolve_optional_path()?;
                let inline_content = if resolved_path.is_none() {
                    Some(
                        arguments
                            .get("content")
                            .and_then(|v| v.as_str())
                            .ok_or_else(|| anyhow!("Missing 'file_path' or 'content'"))?
                            .to_string(),
                    )
                } else {
                    None
                };
                tokio::task::spawn_blocking(move || {
                    let text = if let Some(path) = resolved_path {
                        if path.extension().and_then(|s| s.to_str()) == Some("docx") {
                            DocxReader::extract_text_from_file(&path)?
                        } else {
                            read_bounded_text_file(&path, MAX_OFFICE_TEXT_FILE_BYTES)?
                        }
                    } else {
                        inline_content.unwrap_or_default()
                    };
                    let stats = DocxReader::compute_doc_stats(&text);
                    Ok(format!(
                        "📊 Document Statistics:\n{}",
                        serde_json::to_string_pretty(&stats)?
                    ))
                })
                .await
                .context("Office docx_stats worker panicked")?
            }
            "slides_gen" => {
                let title = arguments
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("年度战略与业务规划汇报");
                let topic = arguments
                    .get("topic")
                    .and_then(|v| v.as_str())
                    .unwrap_or("面向高绩效交付的工程赋能");
                let num_slides = optional_argument(&arguments, "num_slides")?.unwrap_or(5);
                let slides_md = SlidesGenerator::generate_markdown_slides(
                    title,
                    topic,
                    num_slides,
                    Some(
                        cnx_protocol::identity::AppIdentity::from_environment()
                            .agent_name
                            .as_str(),
                    ),
                )?;
                Ok(slides_md)
            }
            "chart_bar" => {
                let labels: Vec<String> = arguments
                    .get("labels")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| anyhow!("Missing 'labels' array"))?
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| anyhow!("Chart labels must be strings"))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let values: Vec<f64> = arguments
                    .get("values")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| anyhow!("Missing 'values' array"))?
                    .iter()
                    .map(|v| {
                        v.as_f64()
                            .ok_or_else(|| anyhow!("Chart values must be numbers"))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let chart = AsciiChart::bar_chart(&labels, &values, 30)?;
                let spark = AsciiChart::sparkline(&values);
                Ok(format!(
                    "📊 ASCII Visual Chart:\n\n{}\nTrend Sparkline: {}\n",
                    chart, spark
                ))
            }
            "report_gen" => {
                let report: ReportInput = serde_json::from_value(
                    arguments
                        .get("report")
                        .cloned()
                        .ok_or_else(|| anyhow!("Missing 'report' object"))?,
                )?;
                report.render()
            }
            unknown => bail!("Unknown office action: '{}'", unknown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::pdf::MAX_PDF_FILE_BYTES;
    use super::*;
    use std::fs::File;

    #[test]
    fn extracts_pdf_preview_page_count_and_text_with_pure_rust_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let pdf_path = dir.path().join("sample.pdf");
        let sample_pdf = b"%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>\nendobj\n\
4 0 obj\n<< /Type /Page /Parent 2 0 R >>\nendobj\n\
5 0 obj\n<< /Length 44 >>\nstream\nBT /F1 12 Tf 72 720 Td (Hello PDF Preview) Tj ET\nendstream\nendobj\n%%EOF\n";
        std::fs::write(&pdf_path, sample_pdf).unwrap();

        let preview = extract_pdf_preview(&pdf_path, 4000).unwrap();
        assert_eq!(preview.page_count, Some(2));
        assert!(
            preview.text.contains("Hello PDF Preview"),
            "got text: {:?}",
            preview.text
        );
    }

    #[test]
    fn table_query_supports_contains_numeric_sort_limit_and_projection() {
        let table = TableData::new(
            vec!["name".into(), "score".into(), "note".into()],
            vec![
                vec!["Alice".into(), "9.5".into(), "Senior Rust".into()],
                vec!["Bob".into(), "100".into(), "senior rust".into()],
                vec!["Carol".into(), "42".into(), "Python".into()],
            ],
        );
        let q = table
            .query(TableQuery {
                filter_col: Some("note"),
                filter_op: Some("contains"),
                filter_val: Some("RUST"),
                select_cols: Some(&["name".to_string(), "score".to_string()]),
                sort_by: Some("score"),
                ascending: false,
                limit: Some(1),
            })
            .unwrap();
        assert_eq!(q.headers, vec!["name", "score"]);
        assert_eq!(q.rows, vec![vec!["Bob".to_string(), "100".to_string()]]);
    }

    #[test]
    fn docx_xml_parser_handles_paragraphs_tables_breaks_and_entities() {
        let xml = r#"<w:document><w:body><w:p><w:r><w:t>Hello &amp; Welcome</w:t><w:tab/><w:t>Tab</w:t><w:br/><w:t>Line2</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>A&lt;1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#;
        let text = DocxReader::parse_word_document_xml(xml).unwrap();
        assert!(
            text.contains("Hello & Welcome\tTab\nLine2"),
            "got: {text:?}"
        );
        assert!(text.contains("| A<1 | B |"), "got: {text:?}");
    }

    #[test]
    fn table_sort_and_stats_handle_nan_and_inf_and_docx_reads_data_descriptor_zip() {
        let t = TableData::new(
            vec!["name".into(), "val".into()],
            vec![
                vec!["nan".into(), "NaN".into()],
                vec!["inf".into(), "inf".into()],
                vec!["num".into(), "42".into()],
            ],
        );
        let q = t
            .query(TableQuery {
                filter_col: None,
                filter_op: None,
                filter_val: None,
                select_cols: None,
                sort_by: Some("val"),
                ascending: true,
                limit: None,
            })
            .unwrap();
        assert_eq!(q.rows.len(), 3);
        let stats = t.column_stats("val").unwrap();
        assert_eq!(stats["numeric_count"], 1);

        // Synthetic stored ZIP entry where local header has comp_size = 0 (data descriptor bit 3)
        // and Central Directory carries the true comp_size.
        let name = b"word/document.xml";
        let payload =
            b"<w:document><w:body><w:p><w:r><w:t>ZipOK</w:t></w:r></w:p></w:body></w:document>";
        let mut zip = Vec::new();
        // Local file header (offset 0)
        zip.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
        zip.extend_from_slice(&20u16.to_le_bytes()); // version
        zip.extend_from_slice(&0x0008u16.to_le_bytes()); // flags: bit 3 data descriptor
        zip.extend_from_slice(&0u16.to_le_bytes()); // method: stored (0)
        zip.extend_from_slice(&0u32.to_le_bytes()); // time/date
        zip.extend_from_slice(&0u32.to_le_bytes()); // crc
        zip.extend_from_slice(&0u32.to_le_bytes()); // comp_size = 0 in local header
        zip.extend_from_slice(&0u32.to_le_bytes()); // uncomp_size = 0 in local header
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // extra len
        zip.extend_from_slice(name);
        zip.extend_from_slice(payload);
        // Optional 16-byte data descriptor
        zip.extend_from_slice(&[0x50, 0x4b, 0x07, 0x08]);
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        // Central Directory header
        let cd_offset = zip.len() as u32;
        zip.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0x0008u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // method 0
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&(payload.len() as u32).to_le_bytes()); // true comp_size
        zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // extra
        zip.extend_from_slice(&0u16.to_le_bytes()); // comment
        zip.extend_from_slice(&0u16.to_le_bytes()); // disk
        zip.extend_from_slice(&0u16.to_le_bytes()); // int attr
        zip.extend_from_slice(&0u32.to_le_bytes()); // ext attr
        zip.extend_from_slice(&0u32.to_le_bytes()); // local header offset = 0
        zip.extend_from_slice(name);
        let cd_size = (zip.len() as u32) - cd_offset;
        // EOCD
        zip.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());

        let extracted = DocxReader::extract_zip_entry(&zip, "word/document.xml").unwrap();
        let parsed =
            DocxReader::parse_word_document_xml(&String::from_utf8(extracted).unwrap()).unwrap();
        assert!(parsed.contains("ZipOK"), "got: {parsed:?}");
    }

    #[test]
    fn extract_pdf_preview_rejects_oversized_file() {
        let dir = tempfile::tempdir().unwrap();
        let pdf_path = dir.path().join("huge.pdf");
        let file = File::create(&pdf_path).unwrap();
        file.set_len(MAX_PDF_FILE_BYTES + 1).unwrap();
        let err = extract_pdf_preview(&pdf_path, 4000).unwrap_err();
        assert!(format!("{err:#}").contains("32 MiB limit"));
    }
}
