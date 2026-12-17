//! Low-token Dual-Track PDF & DOCX Page Locator and Multimodal Single-Page Table Inspector
//! (`doc_inspect_pages`).
//!
//! Designed to prevent the 200-step / 50M-token / 0%-cache blowup common in script-based PDF
//! workflows:
//! 1. `action = "locate"`: Scans a PDF or DOCX (local or QNAP SMB mount) in milliseconds and returns
//!    total page/section count plus 1-indexed physical pages matching `query` (`<= 400` tokens).
//! 2. `action = "inspect"`: Extracts layout-aligned text + coordinate-separated OCR table rows for
//!    `start_page..=end_page` (1..=5 pages), runs glued-column anomaly detection, attaches any
//!    matching workspace Manufacturer Rulebook (`COL01..COLnn` schema), and attaches rendered
//!    physical page PNG image(s) directly to `ToolExecutionOutput.images` so the multimodal LLM
//!    visually cross-checks merged headers and cell borders.

use super::flywheel::{
    detect_table_anomalies, format_flywheel_priority_matches, match_rulebooks_for_hint,
    resolve_document_path,
};
use crate::tools::office::{locate_in_pdf, DocxReader};
use crate::tools::{Tool, ToolExecutionOutput};
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct DocInspectPagesTool {
    workspace_dir: PathBuf,
}

impl DocInspectPagesTool {
    pub fn new(workspace_dir: impl Into<PathBuf>) -> Self {
        Self {
            workspace_dir: workspace_dir.into(),
        }
    }
}

fn split_docx_logical_sections(markdown: &str) -> Vec<(usize, String, String)> {
    const TARGET_SECTION_CHARS: usize = 3_200;
    let mut sections: Vec<(usize, String, String)> = Vec::new();
    let mut current_heading = String::from("Section 1");
    let mut current_body = String::new();

    for block in markdown.split("\n\n") {
        let trimmed = block.trim();
        if trimmed.is_empty() {
            continue;
        }
        let first_line = trimmed.lines().next().unwrap_or("").trim();
        let looks_heading = first_line.starts_with('#')
            || (!first_line.starts_with('|')
                && first_line.chars().count() <= 64
                && !trimmed.contains('\n')
                && (first_line.starts_with("第")
                    || first_line
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit())));

        if (looks_heading && !current_body.is_empty() && current_body.chars().count() >= 600)
            || current_body.chars().count() >= TARGET_SECTION_CHARS
        {
            let idx = sections.len() + 1;
            sections.push((
                idx,
                current_heading.clone(),
                current_body.trim().to_string(),
            ));
            current_body.clear();
            if looks_heading {
                current_heading = first_line.to_string();
            } else {
                current_heading = format!("Section {}", idx + 1);
            }
        } else if looks_heading && current_body.is_empty() {
            current_heading = first_line.to_string();
        }

        if !current_body.is_empty() {
            current_body.push_str("\n\n");
        }
        current_body.push_str(trimmed);
    }
    if !current_body.trim().is_empty() {
        let idx = sections.len() + 1;
        sections.push((idx, current_heading, current_body.trim().to_string()));
    }
    sections
}

fn inspect_pdf_dual_track(
    workspace_dir: &Path,
    resolved: &Path,
    start_page: usize,
    end_page: usize,
    render_images: bool,
    prefer_ocr_columns: bool,
) -> Result<ToolExecutionOutput> {
    let first = start_page.max(1);
    let last = end_page.max(first).min(first + 4);

    let (total_opt, extracts) = crate::tools::office::extract_pdf_page_range(
        resolved,
        first,
        last,
        12_000,
        prefer_ocr_columns,
    )?;

    let mut images = Vec::new();
    let mut raster_total = total_opt;
    if render_images && (last - first) <= 2 {
        if let Ok((tot, rasters)) =
            crate::tools::ocr::rasterize_pdf_page_range(resolved, first, last, 175.0)
        {
            raster_total = Some(tot);
            for (_pno, rgb) in rasters {
                if let Ok(att) = crate::tools::ocr::encode_rgb_png_attachment(&rgb, 1600) {
                    images.push(att);
                }
            }
        }
    }

    let file_hint = resolved.to_string_lossy();
    let mut combined_text_for_checks = String::new();
    for ex in &extracts {
        combined_text_for_checks.push_str(&ex.text);
        combined_text_for_checks.push('\n');
    }

    let matched_rules = match_rulebooks_for_hint(
        workspace_dir,
        &format!("{file_hint} {combined_text_for_checks}"),
    );
    let anomalies = detect_table_anomalies(&combined_text_for_checks, &BTreeMap::new());

    let mut out = format!(
        "PDF Dual-Track Page Inspection: `{}` | physical pages {}..={} (total: {}) | attached page images: {}\n",
        resolved.display(),
        first,
        last,
        raster_total
            .map(|n| n.to_string())
            .unwrap_or_else(|| "unknown".into()),
        images.len()
    );

    if !matched_rules.is_empty() {
        out.push_str("\n[Matched Workspace Rulebook Schema]:\n");
        for rb in matched_rules.iter().take(2) {
            let cols = rb
                .columns
                .iter()
                .map(|c| {
                    if c.gluing_hint.is_empty() {
                        format!("{}={}", c.col_id, c.header_label)
                    } else {
                        format!("{}={} [{}]", c.col_id, c.header_label, c.gluing_hint)
                    }
                })
                .collect::<Vec<_>>()
                .join(" | ");
            out.push_str(&format!(
                "- `{}` ({} × {}): {}\n",
                rb.rule_id, rb.vendor, rb.category, cols
            ));
        }
    }

    if !anomalies.is_empty() {
        out.push_str("\n[TABLE GLUE / HEADER WARNING — Keep `review_status=\"pending\"` until user confirms]:\n");
        for w in &anomalies {
            out.push_str(&format!("- {w}\n"));
        }
    }

    for ex in extracts {
        out.push_str(&format!(
            "\n=== Physical Page {} (method: {}) ===\n{}\n",
            ex.page, ex.method, ex.text
        ));
    }

    out.push_str(
        "\nWorkflow tip: Cross-check extracted cells against the attached physical page image(s) and table headers. Save unconfirmed rows via `kb_flywheel(action=\"upsert_case\", review_status=\"pending\", ...)` and promote with `verify_case` once the user confirms.",
    );

    Ok(ToolExecutionOutput::with_images(out, images))
}

#[async_trait]
impl Tool for DocInspectPagesTool {
    fn name(&self) -> &str {
        "doc_inspect_pages"
    }

    fn description(&self) -> &str {
        "Fast low-token PDF & DOCX physical page locator (`action: \"locate\"`) and Dual-Track page-range table inspector (`action: \"inspect\"`). Automatically maps QNAP NAS `/share/...` paths to local read-only SMB mounts, checks verified `.codex/kb/` Cases & Rulebooks first, detects glued numeric table columns, and attaches rendered PDF page PNGs for multimodal visual verification."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["locate", "inspect"],
                    "description": "'locate' scans all pages/sections for matching page numbers (`<=400` tokens); 'inspect' reads `start_page..=end_page` (1..=5) in full detail with optional visual page PNGs"
                },
                "path": {
                    "type": "string",
                    "description": "Local file path, SMB path (e.g. 'D:\\\\005-元器件厂家手册\\\\xxx.pdf' or '/Volumes/Manuals/xxx.pdf'), or QNAP NAS path ('/share/...')"
                },
                "query": {
                    "type": "string",
                    "description": "For `locate`: part number, parameter, or clause keywords (omit to list page/section outline)"
                },
                "start_page": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "For `inspect`: 1-indexed physical start page (or DOCX logical section index)"
                },
                "end_page": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "For `inspect`: 1-indexed inclusive physical end page (max `start_page + 4`, defaults to `start_page`)"
                },
                "render_images": {
                    "type": "boolean",
                    "description": "For PDF `inspect`: attach rendered PNG page image(s) for visual table verification (default true for <= 3 pages)"
                },
                "ocr_table_columns": {
                    "type": "boolean",
                    "description": "For PDF `inspect`: also run OS-native positioned OCR to separate horizontally spaced table columns with ` | ` (default true)"
                }
            },
            "required": ["action", "path"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        Ok(self.execute_rich(arguments).await?.text)
    }

    async fn execute_rich(&self, arguments: Value) -> Result<ToolExecutionOutput> {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .map(str::trim)
            .ok_or_else(|| anyhow!("doc_inspect_pages requires 'action'"))?
            .to_string();
        let raw_path = arguments
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("doc_inspect_pages requires non-empty 'path'"))?
            .to_string();
        let query = arguments
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let start_page = arguments
            .get("start_page")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let end_page = arguments
            .get("end_page")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(start_page)
            .max(start_page)
            .min(start_page + 4);
        let render_images = arguments
            .get("render_images")
            .and_then(Value::as_bool)
            .unwrap_or((end_page - start_page) <= 2);
        let ocr_table_columns = arguments
            .get("ocr_table_columns")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let ws = self.workspace_dir.clone();
        tokio::task::spawn_blocking(move || -> Result<ToolExecutionOutput> {
            let resolved = resolve_document_path(&ws, &raw_path)?;
            let ext = resolved
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();

            match (ext.as_str(), action.as_str()) {
                ("pdf", "locate") => {
                    let mut out = String::new();
                    if let Some(q) = query.as_deref() {
                        if let Some(flywheel_hit) = format_flywheel_priority_matches(&ws, q) {
                            out.push_str(&format!(
                                "Existing Workspace Flywheel Matches for \"{q}\":\n{flywheel_hit}\n\n"
                            ));
                        }
                    }
                    let (total, hits) = locate_in_pdf(&resolved, query.as_deref(), 20)?;
                    out.push_str(&format!(
                        "PDF Locate: `{}` | total physical pages: {}\n",
                        resolved.display(),
                        total
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "unknown".into())
                    ));
                    if hits.is_empty() {
                        out.push_str("No text-layer matches found (if this PDF is a pure scan, call `doc_inspect_pages` with `action: \"inspect\"` on candidate pages to run OS-native OCR + visual page rendering).");
                    } else {
                        for h in hits {
                            out.push_str(&format!("- Physical p{}: {}\n", h.page, h.snippet));
                        }
                        out.push_str("\nNext: Call `doc_inspect_pages` with `action: \"inspect\"` and `start_page` set to the target physical page.");
                    }
                    Ok(ToolExecutionOutput::text(out))
                }
                ("pdf", "inspect") => inspect_pdf_dual_track(
                    &ws,
                    &resolved,
                    start_page,
                    end_page,
                    render_images,
                    ocr_table_columns,
                ),
                ("docx", "locate") => {
                    let text = DocxReader::extract_text_from_file(&resolved)?;
                    let sections = split_docx_logical_sections(&text);
                    let mut out = format!(
                        "DOCX Locate: `{}` | logical sections: {}\n",
                        resolved.display(),
                        sections.len()
                    );
                    let tokens: Vec<String> = query
                        .as_deref()
                        .unwrap_or("")
                        .split_whitespace()
                        .map(|t| t.to_lowercase())
                        .filter(|t| !t.is_empty())
                        .collect();
                    let mut shown = 0usize;
                    for (idx, heading, body) in &sections {
                        if !tokens.is_empty() {
                            let lower = format!("{heading}\n{body}").to_lowercase();
                            if !tokens.iter().any(|t| lower.contains(t.as_str())) {
                                continue;
                            }
                        }
                        let preview: String =
                            body.replace('\n', " ").chars().take(180).collect();
                        out.push_str(&format!("- Section {idx} [{}]: {}\n", heading, preview));
                        shown += 1;
                        if shown >= 20 {
                            break;
                        }
                    }
                    if shown == 0 {
                        out.push_str("No DOCX sections matched query.");
                    }
                    Ok(ToolExecutionOutput::text(out))
                }
                ("docx", "inspect") => {
                    let text = DocxReader::extract_text_from_file(&resolved)?;
                    let sections = split_docx_logical_sections(&text);
                    if sections.is_empty() {
                        return Ok(ToolExecutionOutput::text(format!(
                            "DOCX `{}` contains no extractable text.",
                            resolved.display()
                        )));
                    }
                    let mut out = format!(
                        "DOCX Section & Table Inspection: `{}` | sections {}..={} (of {})\n",
                        resolved.display(),
                        start_page,
                        end_page.min(sections.len()),
                        sections.len()
                    );
                    for (idx, heading, body) in sections
                        .into_iter()
                        .filter(|(idx, _, _)| *idx >= start_page && *idx <= end_page)
                    {
                        out.push_str(&format!("\n=== Section {idx}: {heading} ===\n{body}\n"));
                    }
                    Ok(ToolExecutionOutput::text(out))
                }
                (_, other_act) if !matches!(other_act, "locate" | "inspect") => {
                    bail!("Unsupported doc_inspect_pages action '{other_act}'")
                }
                (other_ext, _) => bail!(
                    "doc_inspect_pages supports '.pdf' and '.docx' documents (got '.{other_ext}')"
                ),
            }
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::office::{DocxWriteOptions, DocxWriter};

    #[tokio::test]
    async fn doc_inspect_pages_locates_and_inspects_pdf_and_docx_with_anomaly_warnings() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        let pdf_path = ws.join("zhenhuafu_manual.pdf");
        let sample_pdf = b"%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>\nendobj\n\
4 0 obj\n<< /Length 74 >>\nstream\nBT /F1 12 Tf 72 720 Td (PB2012-301/3A 300 100/0.05 0.05 30001.2) Tj ET\nendstream\nendobj\n%%EOF\n";
        std::fs::write(&pdf_path, sample_pdf).unwrap();

        let tool = DocInspectPagesTool::new(&ws);
        let loc = tool
            .execute(json!({
                "action": "locate",
                "path": "zhenhuafu_manual.pdf",
                "query": "PB2012-301/3A"
            }))
            .await
            .unwrap();
        assert!(loc.contains("Physical p1"), "loc={loc}");

        let inspected = tool
            .execute_rich(json!({
                "action": "inspect",
                "path": "zhenhuafu_manual.pdf",
                "start_page": 1,
                "end_page": 1,
                "render_images": false,
                "ocr_table_columns": false
            }))
            .await
            .unwrap();
        assert!(
            inspected.text.contains("PB2012-301/3A"),
            "text={}",
            inspected.text
        );
        assert!(
            inspected.text.contains("30001.2"),
            "should flag glued column 30001.2: {}",
            inspected.text
        );

        let docx_path = ws.join("sop.docx");
        DocxWriter::write_markdown_to_file(
            &docx_path,
            "# 磁珠检验作业指导书\n\n| 型号 | 阻抗 | 额定电流 |\n|---|---|---|\n| PB2012-301/3A | 300Ω | 3000mA |\n",
            &DocxWriteOptions::default(),
        )
        .unwrap();

        let docx_loc = tool
            .execute(json!({
                "action": "locate",
                "path": "sop.docx",
                "query": "PB2012-301/3A"
            }))
            .await
            .unwrap();
        assert!(docx_loc.contains("Section 1"), "docx_loc={docx_loc}");

        let docx_ins = tool
            .execute(json!({
                "action": "inspect",
                "path": "sop.docx",
                "start_page": 1,
                "end_page": 1
            }))
            .await
            .unwrap();
        assert!(docx_ins.contains("3000mA"), "docx_ins={docx_ins}");
    }
}
