use anyhow::{anyhow, bail, Context, Result};
use flate2::read::DeflateDecoder;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

const MAX_DOCX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DOCX_XML_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn character_reference(text: &str) -> Option<(char, usize)> {
    let entity = text.strip_prefix('&')?.split_once(';')?.0;
    let character = match entity {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let number = if let Some(hex) = entity.strip_prefix("#x") {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                entity.strip_prefix('#')?.parse().ok()?
            };
            char::from_u32(number)?
        }
    };
    Some((character, entity.len() + 2))
}

fn decode_xml_text(mut remaining: &str) -> Result<String> {
    let mut decoded = String::new();
    while let Some(start) = remaining.find('&') {
        decoded.push_str(&remaining[..start]);
        remaining = &remaining[start..];
        let (character, bytes) = character_reference(remaining)
            .filter(|(character, _)| {
                matches!(*character as u32, 9 | 10 | 13 | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
            })
            .ok_or_else(|| anyhow!("Invalid XML character reference in DOCX text"))?;
        decoded.push(character);
        remaining = &remaining[bytes..];
    }
    decoded.push_str(remaining);
    Ok(decoded)
}

// ============================================================================
// 2. PURE RUST DOCX & ZIP EXTRACTOR
// ============================================================================

pub struct DocxReader;

impl DocxReader {
    pub fn extract_text_from_file(path: &Path) -> Result<String> {
        let mut file = File::open(path)
            .with_context(|| format!("Cannot open DOCX file: {}", path.display()))?;
        let meta = file
            .metadata()
            .with_context(|| format!("Cannot inspect DOCX file: {}", path.display()))?;
        if meta.len() > MAX_DOCX_FILE_BYTES {
            bail!("DOCX file exceeds 32 MiB limit: {}", path.display());
        }
        let mut buffer = Vec::with_capacity((meta.len() as usize).min(256 * 1024));
        (&mut file)
            .take(MAX_DOCX_FILE_BYTES.saturating_add(1))
            .read_to_end(&mut buffer)?;
        if buffer.len() as u64 > MAX_DOCX_FILE_BYTES {
            bail!("DOCX file exceeds 32 MiB limit: {}", path.display());
        }
        Self::extract_text_from_bytes(&buffer)
    }

    pub fn extract_text_from_bytes(bytes: &[u8]) -> Result<String> {
        let xml_content = Self::extract_zip_entry(bytes, "word/document.xml").ok_or_else(|| {
            anyhow!("Invalid DOCX archive: 'word/document.xml' not found in package")
        })?;
        let xml_str = String::from_utf8(xml_content).context("DOCX document XML is not UTF-8")?;
        Self::parse_word_document_xml(&xml_str)
    }

    /// Extract a file entry from ZIP byte stream in pure Rust
    pub(super) fn extract_zip_entry(bytes: &[u8], target_name: &str) -> Option<Vec<u8>> {
        let mut cursor = 0;
        let len = bytes.len();

        while cursor + 30 <= len {
            // Check for Local File Header Signature: PK\x03\x04
            if bytes[cursor..cursor + 4] != [0x50, 0x4b, 0x03, 0x04] {
                // Not a local file header, advance by 1
                cursor += 1;
                continue;
            }

            let comp_method = u16::from_le_bytes([bytes[cursor + 8], bytes[cursor + 9]]);
            let comp_size = u32::from_le_bytes([
                bytes[cursor + 18],
                bytes[cursor + 19],
                bytes[cursor + 20],
                bytes[cursor + 21],
            ]) as usize;
            let file_name_len =
                u16::from_le_bytes([bytes[cursor + 26], bytes[cursor + 27]]) as usize;
            let extra_field_len =
                u16::from_le_bytes([bytes[cursor + 28], bytes[cursor + 29]]) as usize;

            let name_start = cursor + 30;
            let name_end = name_start + file_name_len;
            if name_end > len {
                break;
            }

            let file_name = String::from_utf8_lossy(&bytes[name_start..name_end]);
            let data_start = name_end + extra_field_len;
            let data_end = data_start + comp_size;

            if file_name == target_name && comp_size > 0 && data_end <= len {
                let comp_data = &bytes[data_start..data_end];
                if let Some(decoded) = Self::decompress_zip_slice(comp_method, comp_data) {
                    return Some(decoded);
                }
            } else if file_name == target_name
                && comp_method == 0
                && (u16::from_le_bytes([bytes[cursor + 6], bytes[cursor + 7]]) & 0x0008) == 0
                && data_end <= len
            {
                if let Some(decoded) =
                    Self::decompress_zip_slice(comp_method, &bytes[data_start..data_end])
                {
                    return Some(decoded);
                }
            }

            cursor = data_end;
        }

        // Fallback to Central Directory lookup (handles ZIP data descriptors where local comp_size == 0)
        Self::extract_zip_entry_central_dir(bytes, target_name)
    }

    fn decompress_zip_slice(comp_method: u16, comp_data: &[u8]) -> Option<Vec<u8>> {
        if comp_method == 0 {
            if comp_data.len() > MAX_DOCX_XML_BYTES {
                return None;
            }
            return Some(comp_data.to_vec());
        }
        if comp_method == 8 {
            let decoder = DeflateDecoder::new(Cursor::new(comp_data));
            let mut decompressed = Vec::new();
            if decoder
                .take(MAX_DOCX_XML_BYTES as u64 + 1)
                .read_to_end(&mut decompressed)
                .is_ok()
                && decompressed.len() <= MAX_DOCX_XML_BYTES
            {
                return Some(decompressed);
            }
        }
        None
    }

    fn extract_zip_entry_central_dir(bytes: &[u8], target_name: &str) -> Option<Vec<u8>> {
        let len = bytes.len();
        if len < 22 {
            return None;
        }
        let min_pos = len.saturating_sub(22 + 65_535);
        let mut eocd_pos = None;
        let mut pos = len - 22;
        loop {
            if bytes[pos] == 0x50
                && bytes[pos + 1] == 0x4b
                && bytes[pos + 2] == 0x05
                && bytes[pos + 3] == 0x06
            {
                eocd_pos = Some(pos);
                break;
            }
            if pos <= min_pos {
                break;
            }
            pos -= 1;
        }
        let eocd = eocd_pos?;
        let cd_size = u32::from_le_bytes([
            bytes[eocd + 12],
            bytes[eocd + 13],
            bytes[eocd + 14],
            bytes[eocd + 15],
        ]) as usize;
        let cd_offset = u32::from_le_bytes([
            bytes[eocd + 16],
            bytes[eocd + 17],
            bytes[eocd + 18],
            bytes[eocd + 19],
        ]) as usize;
        let cd_end = cd_offset.checked_add(cd_size)?;
        if cd_end > eocd {
            return None;
        }
        let mut cur = cd_offset;
        while cur + 46 <= cd_end {
            if !(bytes[cur] == 0x50
                && bytes[cur + 1] == 0x4b
                && bytes[cur + 2] == 0x01
                && bytes[cur + 3] == 0x02)
            {
                break;
            }
            let comp_method = u16::from_le_bytes([bytes[cur + 10], bytes[cur + 11]]);
            let comp_size = u32::from_le_bytes([
                bytes[cur + 20],
                bytes[cur + 21],
                bytes[cur + 22],
                bytes[cur + 23],
            ]) as usize;
            let name_len = u16::from_le_bytes([bytes[cur + 28], bytes[cur + 29]]) as usize;
            let extra_len = u16::from_le_bytes([bytes[cur + 30], bytes[cur + 31]]) as usize;
            let comment_len = u16::from_le_bytes([bytes[cur + 32], bytes[cur + 33]]) as usize;
            let local_off = u32::from_le_bytes([
                bytes[cur + 42],
                bytes[cur + 43],
                bytes[cur + 44],
                bytes[cur + 45],
            ]) as usize;
            let name_start = cur + 46;
            let name_end = name_start + name_len;
            if name_end > cd_end {
                break;
            }
            if &bytes[name_start..name_end] == target_name.as_bytes()
                && local_off + 30 <= len
                && bytes[local_off] == 0x50
                && bytes[local_off + 1] == 0x4b
                && bytes[local_off + 2] == 0x03
                && bytes[local_off + 3] == 0x04
            {
                let lh_name_len =
                    u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]]) as usize;
                let lh_extra_len =
                    u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]]) as usize;
                let data_start = local_off + 30 + lh_name_len + lh_extra_len;
                let data_end = data_start.checked_add(comp_size)?;
                if data_end <= len {
                    return Self::decompress_zip_slice(comp_method, &bytes[data_start..data_end]);
                }
            }
            cur = name_end + extra_len + comment_len;
        }
        None
    }

    /// Fast XML tag parsing to extract structured paragraphs and tables
    pub(super) fn parse_word_document_xml(xml: &str) -> Result<String> {
        let mut out = String::new();
        let mut current_text = String::new();
        let mut row_cells: Vec<String> = Vec::new();
        let mut in_cell = false;
        let mut pos = 0usize;

        while pos < xml.len() {
            let Some(rel_lt) = xml[pos..].find('<') else {
                current_text.push_str(&xml[pos..]);
                break;
            };
            current_text.push_str(&xml[pos..pos + rel_lt]);
            let tag_start = pos + rel_lt + 1;
            let (tag_raw, next_pos) = match xml[tag_start..].find('>') {
                Some(rel_gt) => (&xml[tag_start..tag_start + rel_gt], tag_start + rel_gt + 1),
                None => (&xml[tag_start..], xml.len()),
            };

            let tag_name = tag_raw.split_whitespace().next().unwrap_or("");
            let self_closing = tag_raw.trim_end().ends_with('/');
            if tag_name == "w:tc" && !self_closing {
                let outer = current_text.trim();
                if !outer.is_empty() && !in_cell {
                    out.push_str(outer);
                    out.push_str("\n\n");
                    current_text.clear();
                }
                in_cell = true;
            } else if tag_name == "/w:p"
                || (tag_name == "w:p/" || (tag_name == "w:p" && self_closing))
            {
                if in_cell {
                    if !current_text.is_empty() && !current_text.ends_with([' ', '\n', '\t']) {
                        current_text.push(' ');
                    }
                } else {
                    let trimmed = current_text.trim();
                    if !trimmed.is_empty() {
                        out.push_str(trimmed);
                        out.push_str("\n\n");
                    }
                    current_text.clear();
                }
            } else if tag_name == "w:tab" || tag_name == "w:tab/" {
                current_text.push('\t');
            } else if tag_name == "w:br" || tag_name == "w:br/" {
                current_text.push('\n');
            } else if tag_name == "/w:tc" {
                row_cells.push(current_text.trim().replace('\n', " "));
                current_text.clear();
                in_cell = false;
            } else if tag_name == "/w:tr" {
                if !row_cells.is_empty() {
                    out.push_str("| ");
                    out.push_str(&row_cells.join(" | "));
                    out.push_str(" |\n");
                    row_cells.clear();
                } else {
                    let trimmed = current_text.trim();
                    if !trimmed.is_empty() {
                        out.push_str("| ");
                        out.push_str(trimmed);
                        out.push('\n');
                        current_text.clear();
                    }
                }
                in_cell = false;
            }
            pos = next_pos;
        }

        let trailing = current_text.trim();
        if !trailing.is_empty() {
            out.push_str(trailing);
            out.push('\n');
        }

        decode_xml_text(&out)
    }

    pub fn compute_doc_stats(text: &str) -> Value {
        let chars_count = text.chars().count();
        let chars_no_space = text.chars().filter(|c| !c.is_whitespace()).count();
        let words_count = text.split_whitespace().count();
        let lines_count = text.lines().count();
        let paragraphs_count = text.split("\n\n").filter(|p| !p.trim().is_empty()).count();
        let reading_time_minutes = (words_count as f64) / 250.0; // Standard 250 wpm

        json!({
            "characters_total": chars_count,
            "characters_no_whitespace": chars_no_space,
            "words": words_count,
            "lines": lines_count,
            "paragraphs": paragraphs_count,
            "estimated_reading_time_min": format!("{:.1}", reading_time_minutes.max(0.5))
        })
    }
}
