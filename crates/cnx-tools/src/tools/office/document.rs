use anyhow::{bail, Result};
use std::path::Path;

use super::{extract_pdf_preview, DocxReader, PptxReader, XlsxReader};

/// Returns true for document formats that the native office readers extract
/// directly (PDF with OCR fallback, DOCX, XLSX, and PPTX).
pub fn is_supported_office_document_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("pdf" | "docx" | "xlsx" | "pptx")
    )
}

/// Extracts bounded plain text/markdown from a supported office document for
/// chat attachments, `read_file`, and workspace prompt expansion.
pub fn extract_office_document_text(path: &Path, max_chars: usize) -> Result<String> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let raw = match ext.as_str() {
        "pdf" => extract_pdf_preview(path, max_chars)?.text,
        "docx" => DocxReader::extract_text_from_file(path)?,
        "xlsx" => XlsxReader::extract_markdown_summary(path, 120)?,
        "pptx" => PptxReader::extract_preview_from_file(path)?.to_markdown_summary(),
        _ => bail!("Unsupported office document format: {}", path.display()),
    };
    Ok(clamp_office_text(raw, max_chars))
}

fn clamp_office_text(raw: String, max_chars: usize) -> String {
    let cap = max_chars.max(200);
    if raw.chars().count() <= cap {
        return raw;
    }
    let mut text: String = raw.chars().take(cap).collect();
    text.push_str("\n... [truncated]");
    text
}
