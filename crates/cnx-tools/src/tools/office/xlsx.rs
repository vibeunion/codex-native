use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::docx::{character_reference, DocxReader};
use super::table::TableData;

const MAX_XLSX_FILE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct XlsxWorkbookPreview {
    pub sheet_names: Vec<String>,
    pub active_sheet: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub truncated: bool,
}

impl XlsxWorkbookPreview {
    pub fn to_table_data(&self) -> TableData {
        TableData::new(self.headers.clone(), self.rows.clone())
    }

    pub fn to_markdown_summary(&self) -> String {
        let mut out = String::new();
        if self.sheet_names.len() > 1 {
            out.push_str(&format!(
                "Sheets ({}): {}\nActive sheet: {}\n\n",
                self.sheet_names.len(),
                self.sheet_names.join(", "),
                self.active_sheet
            ));
        } else if !self.active_sheet.is_empty() {
            out.push_str(&format!("Sheet: {}\n\n", self.active_sheet));
        }
        if self.headers.is_empty() {
            out.push_str("(empty sheet)\n");
        } else {
            out.push_str(&self.to_table_data().to_markdown());
            if self.truncated {
                out.push_str(&format!(
                    "\n_(Showing {} of {} data rows)_\n",
                    self.rows.len(),
                    self.total_rows
                ));
            }
        }
        out
    }
}

pub struct XlsxReader;

impl XlsxReader {
    pub fn extract_preview_from_file(
        path: &Path,
        sheet_query: Option<&str>,
        max_rows: usize,
    ) -> Result<XlsxWorkbookPreview> {
        let mut file = File::open(path)
            .with_context(|| format!("Cannot open XLSX file: {}", path.display()))?;
        let meta = file
            .metadata()
            .with_context(|| format!("Cannot inspect XLSX file: {}", path.display()))?;
        if meta.len() > MAX_XLSX_FILE_BYTES {
            bail!("XLSX file exceeds 32 MiB limit: {}", path.display());
        }
        let mut buffer = Vec::with_capacity((meta.len() as usize).min(256 * 1024));
        (&mut file)
            .take(MAX_XLSX_FILE_BYTES.saturating_add(1))
            .read_to_end(&mut buffer)?;
        if buffer.len() as u64 > MAX_XLSX_FILE_BYTES {
            bail!("XLSX file exceeds 32 MiB limit: {}", path.display());
        }
        Self::extract_preview_from_bytes(&buffer, sheet_query, max_rows)
    }

    pub fn extract_markdown_summary(path: &Path, max_rows: usize) -> Result<String> {
        Ok(Self::extract_preview_from_file(path, None, max_rows)?.to_markdown_summary())
    }

    pub fn extract_preview_from_bytes(
        bytes: &[u8],
        sheet_query: Option<&str>,
        max_rows: usize,
    ) -> Result<XlsxWorkbookPreview> {
        let shared_strings = match DocxReader::extract_zip_entry(bytes, "xl/sharedStrings.xml") {
            Some(raw) => {
                let xml = String::from_utf8(raw).context("XLSX sharedStrings.xml is not UTF-8")?;
                parse_shared_strings_xml(&xml)
            }
            None => Vec::new(),
        };

        let sheets = discover_workbook_sheets(bytes);
        let sheet_names: Vec<String> = sheets.iter().map(|(name, _)| name.clone()).collect();

        let (active_sheet, entry_path) = select_sheet_entry(&sheets, sheet_query);
        let sheet_bytes = DocxReader::extract_zip_entry(bytes, &entry_path)
            .or_else(|| DocxReader::extract_zip_entry(bytes, "xl/worksheets/sheet1.xml"))
            .ok_or_else(|| {
                anyhow!("Invalid XLSX archive: worksheet XML '{entry_path}' not found")
            })?;
        let sheet_xml =
            String::from_utf8(sheet_bytes).context("XLSX worksheet XML is not UTF-8")?;

        let all_rows = parse_worksheet_rows(&sheet_xml, &shared_strings);
        if all_rows.is_empty() {
            return Ok(XlsxWorkbookPreview {
                sheet_names,
                active_sheet,
                headers: Vec::new(),
                rows: Vec::new(),
                total_rows: 0,
                truncated: false,
            });
        }

        let max_cols = all_rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let mut iter = all_rows.into_iter();
        let mut raw_headers = iter.next().unwrap_or_default();
        raw_headers.resize(max_cols, String::new());
        let headers: Vec<String> = raw_headers
            .into_iter()
            .enumerate()
            .map(|(idx, h)| {
                let trimmed = h.trim();
                if trimmed.is_empty() {
                    excel_col_label(idx)
                } else {
                    trimmed.to_string()
                }
            })
            .collect();

        let cap = max_rows.clamp(1, 2_000);
        let mut rows = Vec::new();
        let mut total_rows = 0usize;
        for mut row in iter {
            if row.iter().all(|c| c.trim().is_empty()) {
                continue;
            }
            total_rows += 1;
            if rows.len() < cap {
                row.resize(max_cols, String::new());
                rows.push(row);
            }
        }

        Ok(XlsxWorkbookPreview {
            sheet_names,
            active_sheet,
            headers,
            truncated: total_rows > rows.len(),
            rows,
            total_rows,
        })
    }
}

pub(super) fn decode_xml_entities_lenient(mut remaining: &str) -> String {
    let mut decoded = String::with_capacity(remaining.len());
    while let Some(start) = remaining.find('&') {
        decoded.push_str(&remaining[..start]);
        remaining = &remaining[start..];
        if let Some((ch, consumed)) = character_reference(remaining) {
            decoded.push(ch);
            remaining = &remaining[consumed..];
        } else {
            decoded.push('&');
            remaining = &remaining[1..];
        }
    }
    decoded.push_str(remaining);
    decoded
}

pub(super) fn extract_xml_attr(tag_raw: &str, attr_name: &str) -> Option<String> {
    let mut rest = tag_raw;
    while let Some(pos) = rest.find(attr_name) {
        let before_ok = pos == 0
            || rest.as_bytes()[pos - 1].is_ascii_whitespace()
            || matches!(rest.as_bytes()[pos - 1], b'"' | b'\'');
        let after = &rest[pos + attr_name.len()..];
        let after_trim = after.trim_start();
        if before_ok {
            if let Some(eq_rest) = after_trim.strip_prefix('=') {
                let val_trim = eq_rest.trim_start();
                if let Some(quote) = val_trim.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                    let inner = &val_trim[1..];
                    if let Some(end) = inner.find(quote) {
                        return Some(decode_xml_entities_lenient(&inner[..end]));
                    }
                }
            }
        }
        rest = after;
    }
    None
}

pub(super) fn local_tag_name(raw_name: &str) -> &str {
    let clean = raw_name.trim_end_matches('/');
    match clean.rsplit_once(':') {
        Some((prefix, local)) if prefix.starts_with('/') => {
            // Avoid allocations: caller checks `starts_with('/')` separately
            local
        }
        Some((_, local)) => local,
        None => clean.trim_start_matches('/'),
    }
}

fn parse_shared_strings_xml(xml: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut skip_depth = 0usize; // inside <rPh> phonetic pronunciation
    let mut cur_si = String::new();
    let mut cur_t = String::new();
    let mut pos = 0usize;

    while pos < xml.len() {
        let Some(rel_lt) = xml[pos..].find('<') else {
            if in_si && in_t && skip_depth == 0 {
                cur_t.push_str(&xml[pos..]);
            }
            break;
        };
        if in_si && in_t && skip_depth == 0 {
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
            ("si", false, false) => {
                in_si = true;
                cur_si.clear();
            }
            ("si", false, true) => {
                items.push(String::new());
                in_si = false;
            }
            ("si", true, _) => {
                items.push(std::mem::take(&mut cur_si));
                in_si = false;
                in_t = false;
                skip_depth = 0;
            }
            ("rPh", false, false) if in_si => {
                skip_depth += 1;
            }
            ("rPh", true, _) if in_si => {
                skip_depth = skip_depth.saturating_sub(1);
            }
            ("t", false, false) if in_si && skip_depth == 0 => {
                in_t = true;
                cur_t.clear();
            }
            ("t", true, _) if in_si && in_t => {
                cur_si.push_str(&decode_xml_entities_lenient(&cur_t));
                cur_t.clear();
                in_t = false;
            }
            _ => {}
        }
        pos = next_pos;
    }
    items
}

fn discover_workbook_sheets(bytes: &[u8]) -> Vec<(String, String)> {
    let mut rel_map: HashMap<String, String> = HashMap::new();
    if let Some(rels_raw) = DocxReader::extract_zip_entry(bytes, "xl/_rels/workbook.xml.rels") {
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
                        let normalized = if let Some(stripped) = target.strip_prefix("/xl/") {
                            format!("xl/{stripped}")
                        } else if let Some(stripped) = target.strip_prefix('/') {
                            stripped.to_string()
                        } else if target.starts_with("xl/") {
                            target
                        } else {
                            format!("xl/{}", target.trim_start_matches("./"))
                        };
                        rel_map.insert(id, normalized);
                    }
                }
                pos = tag_start + rel_gt + 1;
            }
        }
    }

    let mut sheets = Vec::new();
    if let Some(wb_raw) = DocxReader::extract_zip_entry(bytes, "xl/workbook.xml") {
        if let Ok(wb_xml) = String::from_utf8(wb_raw) {
            let mut pos = 0usize;
            let mut idx = 1usize;
            while let Some(rel_lt) = wb_xml[pos..].find('<') {
                let tag_start = pos + rel_lt + 1;
                let Some(rel_gt) = wb_xml[tag_start..].find('>') else {
                    break;
                };
                let tag_raw = &wb_xml[tag_start..tag_start + rel_gt];
                let first_tok = tag_raw.split_whitespace().next().unwrap_or("");
                if !first_tok.starts_with('/') && local_tag_name(first_tok) == "sheet" {
                    let name =
                        extract_xml_attr(tag_raw, "name").unwrap_or_else(|| format!("Sheet{idx}"));
                    let rid = extract_xml_attr(tag_raw, "r:id")
                        .or_else(|| extract_xml_attr(tag_raw, "id"));
                    let entry = rid
                        .and_then(|r| rel_map.get(&r).cloned())
                        .unwrap_or_else(|| format!("xl/worksheets/sheet{idx}.xml"));
                    sheets.push((name, entry));
                    idx += 1;
                }
                pos = tag_start + rel_gt + 1;
            }
        }
    }

    if sheets.is_empty() {
        sheets.push(("Sheet1".to_string(), "xl/worksheets/sheet1.xml".to_string()));
    }
    sheets
}

fn select_sheet_entry(sheets: &[(String, String)], sheet_query: Option<&str>) -> (String, String) {
    if let Some(q) = sheet_query.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = sheets.iter().find(|(name, _)| name.eq_ignore_ascii_case(q)) {
            return found.clone();
        }
        if let Ok(one_based) = q.parse::<usize>() {
            if one_based >= 1 && one_based <= sheets.len() {
                return sheets[one_based - 1].clone();
            }
        }
    }
    sheets
        .first()
        .cloned()
        .unwrap_or_else(|| ("Sheet1".to_string(), "xl/worksheets/sheet1.xml".to_string()))
}

fn parse_excel_col_index(cell_ref: &str) -> Option<usize> {
    let letters: String = cell_ref
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    if letters.is_empty() {
        return None;
    }
    let mut acc = 0usize;
    for ch in letters.bytes() {
        let digit = (ch.to_ascii_uppercase() - b'A') as usize + 1;
        acc = acc.checked_mul(26)?.checked_add(digit)?;
    }
    Some(acc - 1)
}

pub(super) fn excel_col_label(mut zero_based: usize) -> String {
    let mut chars = Vec::new();
    loop {
        let rem = zero_based % 26;
        chars.push((b'A' + rem as u8) as char);
        if zero_based < 26 {
            break;
        }
        zero_based = (zero_based / 26) - 1;
    }
    chars.into_iter().rev().collect()
}

fn parse_worksheet_rows(xml: &str, shared_strings: &[String]) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_row = false;
    let mut in_cell = false;
    let mut cell_col: usize = 0;
    let mut cell_type = String::new();
    let mut in_v = false;
    let mut in_is_t = false;
    let mut cur_val = String::new();
    let mut cur_inline = String::new();
    let mut pos = 0usize;

    while pos < xml.len() {
        let Some(rel_lt) = xml[pos..].find('<') else {
            if in_cell && in_v {
                cur_val.push_str(&xml[pos..]);
            } else if in_cell && in_is_t {
                cur_inline.push_str(&xml[pos..]);
            }
            break;
        };
        if in_cell && in_v {
            cur_val.push_str(&xml[pos..pos + rel_lt]);
        } else if in_cell && in_is_t {
            cur_inline.push_str(&xml[pos..pos + rel_lt]);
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
            ("row", false, false) => {
                in_row = true;
                cur_row.clear();
            }
            ("row", true, _) if in_row => {
                rows.push(std::mem::take(&mut cur_row));
                in_row = false;
            }
            ("c", false, sc) if in_row => {
                let next_default_col = cur_row.len();
                cell_col = extract_xml_attr(tag_raw, "r")
                    .as_deref()
                    .and_then(parse_excel_col_index)
                    .unwrap_or(next_default_col)
                    .min(512);
                cell_type = extract_xml_attr(tag_raw, "t").unwrap_or_default();
                cur_val.clear();
                cur_inline.clear();
                if sc {
                    if cur_row.len() <= cell_col {
                        cur_row.resize(cell_col + 1, String::new());
                    }
                    in_cell = false;
                } else {
                    in_cell = true;
                }
            }
            ("c", true, _) if in_cell => {
                let resolved = match cell_type.as_str() {
                    "s" => cur_val
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| shared_strings.get(idx).cloned())
                        .unwrap_or_else(|| decode_xml_entities_lenient(cur_val.trim())),
                    "inlineStr" => cur_inline.clone(),
                    "b" => match cur_val.trim() {
                        "1" | "true" | "TRUE" => "TRUE".to_string(),
                        "0" | "false" | "FALSE" => "FALSE".to_string(),
                        other => decode_xml_entities_lenient(other),
                    },
                    _ => decode_xml_entities_lenient(cur_val.trim()),
                };
                if cur_row.len() <= cell_col {
                    cur_row.resize(cell_col + 1, String::new());
                }
                cur_row[cell_col] = resolved;
                in_cell = false;
                in_v = false;
                in_is_t = false;
            }
            ("v", false, false) if in_cell => {
                in_v = true;
                cur_val.clear();
            }
            ("v", true, _) if in_cell => {
                in_v = false;
            }
            ("t", false, false) if in_cell && cell_type == "inlineStr" => {
                in_is_t = true;
            }
            ("t", true, _) if in_cell && in_is_t => {
                cur_inline = decode_xml_entities_lenient(&cur_inline);
                in_is_t = false;
            }
            _ => {}
        }
        pos = next_pos;
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = Vec::new();
        let mut cd = Vec::new();

        for &(name, payload) in entries {
            let local_offset = zip.len() as u32;
            let name_bytes = name.as_bytes();
            // Local file header
            zip.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            zip.extend_from_slice(&20u16.to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes()); // stored
            zip.extend_from_slice(&0u32.to_le_bytes());
            zip.extend_from_slice(&0u32.to_le_bytes());
            zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(name_bytes);
            zip.extend_from_slice(payload);

            // Central directory record
            cd.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_offset = zip.len() as u32;
        let cd_size = cd.len() as u32;
        let count = entries.len() as u16;
        zip.extend_from_slice(&cd);

        // EOCD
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
    fn parses_multisheet_xlsx_with_shared_strings_sparse_cols_inline_and_booleans() {
        let workbook_xml = br#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Metrics" sheetId="1" r:id="rId1"/><sheet name="Notes" sheetId="2" r:id="rId2"/></sheets></workbook>"#;
        let rels_xml = br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/></Relationships>"#;
        let shared_xml = br#"<sst><si><t>Service</t></si><si><t>Latency &amp; p95</t></si><si><r><t>Active</t><t> Flag</t></r><rPh><t>akutibu</t></rPh></si><si><t>gateway</t></si></sst>"#;
        let sheet1_xml = br#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row><row r="2"><c r="A2" t="s"><v>3</v></c><c r="C2" t="b"><v>1</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>worker</t></is></c><c r="B3"><v>42.5</v></c><c r="C3" t="b"><v>0</v></c></row></sheetData></worksheet>"#;
        let sheet2_xml = br#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Key</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>OK</t></is></c></row></sheetData></worksheet>"#;

        let xlsx_bytes = build_stored_zip(&[
            ("xl/workbook.xml", workbook_xml),
            ("xl/_rels/workbook.xml.rels", rels_xml),
            ("xl/sharedStrings.xml", shared_xml),
            ("xl/worksheets/sheet1.xml", sheet1_xml),
            ("xl/worksheets/sheet2.xml", sheet2_xml),
        ]);

        let p1 = XlsxReader::extract_preview_from_bytes(&xlsx_bytes, None, 50).unwrap();
        assert_eq!(p1.sheet_names, vec!["Metrics", "Notes"]);
        assert_eq!(p1.active_sheet, "Metrics");
        assert_eq!(p1.headers, vec!["Service", "Latency & p95", "Active Flag"]);
        assert_eq!(p1.total_rows, 2);
        assert_eq!(p1.rows[0], vec!["gateway", "", "TRUE"]);
        assert_eq!(p1.rows[1], vec!["worker", "42.5", "FALSE"]);

        let p2 = XlsxReader::extract_preview_from_bytes(&xlsx_bytes, Some("Notes"), 50).unwrap();
        assert_eq!(p2.active_sheet, "Notes");
        assert_eq!(p2.headers, vec!["Key"]);
        assert_eq!(p2.rows, vec![vec!["OK".to_string()]]);
    }
}
