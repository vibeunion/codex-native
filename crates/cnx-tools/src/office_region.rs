//! Region-scoped Office/PDF citation tokens, >10-page PDF paged outline indexing
//! for on-demand reading, and GFM Markdown table to RFC-4180 CSV conversion.

use serde::{Deserialize, Serialize};

/// PDFs strictly above this page count default to compact outline indexing so the model
/// reads specific page ranges on demand rather than flooding the context window.
pub const PAGED_PDF_THRESHOLD_PAGES: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OfficeRegionRef {
    SpreadsheetRange {
        rel_path: String,
        sheet_name: String,
        cell_range: Option<String>,
    },
    DocumentSection {
        rel_path: String,
        section_index: usize,
        heading: Option<String>,
    },
    PdfPageRange {
        rel_path: String,
        start_page: usize,
        end_page: usize,
        total_pages: usize,
    },
    SlidePage {
        rel_path: String,
        slide_number: usize,
        total_slides: usize,
    },
}

impl OfficeRegionRef {
    /// Formats a deterministic `@file#region` token ready for composer insertion.
    pub fn format_composer_token(&self) -> String {
        match self {
            Self::SpreadsheetRange {
                rel_path,
                sheet_name,
                cell_range,
            } => {
                let sheet = sheet_name.trim();
                match cell_range
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(range) => format!("@{rel_path}#{sheet}!{range}"),
                    None => format!("@{rel_path}#{sheet}"),
                }
            }
            Self::DocumentSection {
                rel_path,
                section_index,
                heading,
            } => match heading.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(h) => {
                    let clean: String = h
                        .chars()
                        .filter(|c| !matches!(c, '\n' | '\r' | ')'))
                        .take(48)
                        .collect();
                    format!("@{rel_path}#Section-{section_index}({clean})")
                }
                None => format!("@{rel_path}#Section-{section_index}"),
            },
            Self::PdfPageRange {
                rel_path,
                start_page,
                end_page,
                total_pages,
            } => {
                let s = (*start_page).max(1);
                let e = (*end_page).max(s);
                if s == e {
                    format!("@{rel_path}#p{s}/{total_pages}")
                } else {
                    format!("@{rel_path}#p{s}-{e}/{total_pages}")
                }
            }
            Self::SlidePage {
                rel_path,
                slide_number,
                total_slides,
            } => format!("@{rel_path} (Slide {slide_number}/{total_slides})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PagedPdfOutline {
    pub rel_path: String,
    pub total_pages: usize,
    pub paged_mode_active: bool,
    pub outline_entries: Vec<(usize, String)>,
    pub prompt_payload: String,
}

/// Builds a prompt attachment payload for a PDF: full text when `<= 10` pages, or a compact
/// page-by-page heading index when `> 10` pages so the assistant reads pages on demand.
pub fn build_pdf_attachment_index(rel_path: &str, page_texts: &[String]) -> PagedPdfOutline {
    let total_pages = page_texts.len();
    let paged_mode_active = total_pages > PAGED_PDF_THRESHOLD_PAGES;
    let mut outline_entries = Vec::with_capacity(total_pages);

    for (idx, page) in page_texts.iter().enumerate() {
        let first_heading = page
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("(blank page)");
        let summary: String = first_heading.chars().take(90).collect();
        outline_entries.push((idx + 1, summary));
    }

    let prompt_payload = if !paged_mode_active {
        let mut full = format!("[PDF `{rel_path}` — {total_pages} page(s)]\n");
        for (idx, page) in page_texts.iter().enumerate() {
            full.push_str(&format!("\n--- Page {} ---\n{}\n", idx + 1, page.trim()));
        }
        full
    } else {
        let mut compact = format!(
            "[Paged PDF Index `{rel_path}` — {total_pages} pages (exceeds {PAGED_PDF_THRESHOLD_PAGES}-page inline threshold; read target page ranges on demand via `office` tool `pdf_pages`)]\n"
        );
        for (page_no, heading) in outline_entries.iter().take(60) {
            compact.push_str(&format!("- p.{page_no}: {heading}\n"));
        }
        if outline_entries.len() > 60 {
            compact.push_str(&format!(
                "- ... ({} additional pages omitted from index)\n",
                outline_entries.len() - 60
            ));
        }
        compact
    };

    PagedPdfOutline {
        rel_path: rel_path.to_string(),
        total_pages,
        paged_mode_active,
        outline_entries,
        prompt_payload,
    }
}

/// Converts a GFM Markdown pipe table into standard RFC-4180 CSV text.
pub fn markdown_table_to_csv(markdown_table: &str) -> Option<String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    for raw_line in markdown_table.lines() {
        let trimmed = raw_line.trim();
        if !trimmed.contains('|') {
            continue;
        }
        let inner = trimmed.trim_start_matches('|').trim_end_matches('|');
        let cells: Vec<String> = split_unescaped_pipes(inner)
            .into_iter()
            .map(|c| c.trim().replace("\\|", "|"))
            .collect();
        if cells.is_empty() {
            continue;
        }
        // Skip GFM alignment separator row (`| :--- | ---: |`)
        let is_sep = cells.iter().all(|c| {
            let s = c.trim_matches(':').trim();
            !s.is_empty() && s.chars().all(|ch| ch == '-')
        });
        if is_sep {
            continue;
        }
        rows.push(cells);
    }
    if rows.len() < 2 {
        return None;
    }
    let mut csv = String::new();
    for row in rows {
        let encoded: Vec<String> = row.iter().map(|cell| escape_csv_cell(cell)).collect();
        csv.push_str(&encoded.join(","));
        csv.push('\n');
    }
    Some(csv)
}

fn split_unescaped_pipes(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'|' && (i == 0 || bytes[i - 1] != b'\\') {
            parts.push(&s[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    parts.push(&s[start..]);
    parts
}

fn escape_csv_cell(cell: &str) -> String {
    if cell.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_region_scoped_tokens_and_paged_pdf_outline() {
        let xlsx_tok = OfficeRegionRef::SpreadsheetRange {
            rel_path: "finance/q4.xlsx".into(),
            sheet_name: "Revenue".into(),
            cell_range: Some("B2:F18".into()),
        }
        .format_composer_token();
        assert_eq!(xlsx_tok, "@finance/q4.xlsx#Revenue!B2:F18");

        let docx_tok = OfficeRegionRef::DocumentSection {
            rel_path: "docs/rfc.docx".into(),
            section_index: 3,
            heading: Some("Threat Model".into()),
        }
        .format_composer_token();
        assert_eq!(docx_tok, "@docs/rfc.docx#Section-3(Threat Model)");

        let pdf_tok = OfficeRegionRef::PdfPageRange {
            rel_path: "spec.pdf".into(),
            start_page: 12,
            end_page: 15,
            total_pages: 48,
        }
        .format_composer_token();
        assert_eq!(pdf_tok, "@spec.pdf#p12-15/48");

        let short_pdf = build_pdf_attachment_index("short.pdf", &["Intro".into(), "Body".into()]);
        assert!(!short_pdf.paged_mode_active);

        let pages: Vec<String> = (1..=14)
            .map(|n| format!("Chapter {n}: System Architecture\nDetailed prose body..."))
            .collect();
        let long_pdf = build_pdf_attachment_index("long.pdf", &pages);
        assert!(long_pdf.paged_mode_active);
        assert!(long_pdf.prompt_payload.contains("p.14: Chapter 14"));
        assert!(!long_pdf.prompt_payload.contains("Detailed prose body"));
    }

    #[test]
    fn converts_gfm_markdown_table_to_rfc4180_csv() {
        let md = "| Metric | Value, USD | Notes |\n| :--- | ---: | :--- |\n| Cost | $1,240.50 | \"Quoted\" \\| Fast |\n";
        let csv = markdown_table_to_csv(md).unwrap();
        assert_eq!(
            csv,
            "Metric,\"Value, USD\",Notes\nCost,\"$1,240.50\",\"\"\"Quoted\"\" | Fast\"\n"
        );
    }
}
