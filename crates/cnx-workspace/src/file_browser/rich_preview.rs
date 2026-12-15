//! Rich pure-Rust / non-WebKit file & artifact preview backends for `Work with Files`:
//! - In-place `ZIP` / `TAR` / `TAR.GZ` / `TGZ` archive tree & member text/image/hex preview (zero disk extraction)
//! - Structured Word `.docx` blocks (headings, bullet lists, paragraphs, rectangular tables)
//! - Tabular column sorting (`▲ / ▼`) & Unicode-aware fixed column pixel width calculation
//! - Non-WebKit PDF page rasterization (`pdftoppm` / OS `qlmanage` + `sips`) & per-page text search
//! - LaTeX `.tex` live compiler (`tectonic` / `pdflatex`) preserving last good PDF on syntax error
//! - Pure-Rust semantic `.html` / `.svg` DOM & vector structure preview + optional SVG rasterization

use super::*;
use flate2::read::{DeflateDecoder, GzDecoder};
use std::io::{Cursor, Read};
use std::time::Duration;

const MAX_ARCHIVE_SCAN_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MEMBER_DECOMPRESS_BYTES: usize = 4 * 1024 * 1024;

// ============================================================================
// 1. FILE KIND PREDICATES
// ============================================================================

pub fn is_pdf_path(rel_path: &str) -> bool {
    rel_path.trim().to_ascii_lowercase().ends_with(".pdf")
}

pub fn is_pptx_path(rel_path: &str) -> bool {
    rel_path.trim().to_ascii_lowercase().ends_with(".pptx")
}

pub fn is_docx_path(rel_path: &str) -> bool {
    rel_path.trim().to_ascii_lowercase().ends_with(".docx")
}

pub fn is_xlsx_path(rel_path: &str) -> bool {
    rel_path.trim().to_ascii_lowercase().ends_with(".xlsx")
}

pub fn is_archive_path(rel_path: &str) -> bool {
    let lower = rel_path.trim().to_ascii_lowercase();
    lower.ends_with(".zip")
        || lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
}

pub fn is_latex_path(rel_path: &str) -> bool {
    let lower = rel_path.trim().to_ascii_lowercase();
    lower.ends_with(".tex") || lower.ends_with(".latex")
}

pub fn is_html_or_svg_path(rel_path: &str) -> bool {
    let lower = rel_path.trim().to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".svg")
}

fn read_workspace_bytes_bounded(
    workspace: &Path,
    rel_path: &str,
    max_bytes: u64,
) -> anyhow::Result<Vec<u8>> {
    let target = resolve_safe_workspace_existing_path(workspace, rel_path)?;
    let meta = std::fs::metadata(&target)?;
    anyhow::ensure!(meta.is_file(), "Target is not a regular file: {}", rel_path);
    anyhow::ensure!(
        meta.len() <= max_bytes,
        "File exceeds {} MiB preview limit: {}",
        max_bytes / (1024 * 1024),
        rel_path
    );
    let mut file = std::fs::File::open(&target)?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(256 * 1024));
    (&mut file)
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;
    anyhow::ensure!(
        (buf.len() as u64) <= max_bytes,
        "File exceeds {} MiB preview limit",
        max_bytes / (1024 * 1024)
    );
    Ok(buf)
}

// ============================================================================
// 2. TABULAR SORTING & FIXED COLUMN PIXEL WIDTHS
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabularSortOrder {
    Asc,
    Desc,
}

impl TabularSortOrder {
    pub const fn toggle(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }

    pub const fn arrow(self) -> &'static str {
        match self {
            Self::Asc => "▲",
            Self::Desc => "▼",
        }
    }
}

/// Filters and sorts tabular rows with numeric-aware comparison (`f64::total_cmp` when both parse).
pub fn sort_and_filter_tabular_rows<'a>(
    preview: &'a TabularFilePreview,
    query: &str,
    sort_col: Option<usize>,
    order: TabularSortOrder,
) -> Vec<(usize, &'a Vec<String>)> {
    let mut matched = filter_tabular_rows(preview, query);
    let Some(col_idx) = sort_col.filter(|&c| c < preview.headers.len()) else {
        return matched;
    };
    matched.sort_by(|&(idx_a, row_a), &(idx_b, row_b)| {
        let a = row_a.get(col_idx).map(|s| s.trim()).unwrap_or("");
        let b = row_b.get(col_idx).map(|s| s.trim()).unwrap_or("");
        let num_a = a
            .replace(',', "")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite());
        let num_b = b
            .replace(',', "")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite());
        let ord = match (num_a, num_b) {
            (Some(na), Some(nb)) => na.total_cmp(&nb),
            _ => cmp_ignore_case(a, b),
        }
        .then_with(|| idx_a.cmp(&idx_b));
        match order {
            TabularSortOrder::Asc => ord,
            TabularSortOrder::Desc => ord.reverse(),
        }
    });
    matched
}

fn display_char_units(s: &str) -> usize {
    s.chars()
        .take(64)
        .map(|c| if (c as u32) > 0x7f { 2 } else { 1 })
        .sum()
}

/// Computes aligned pixel column widths (`96px..=320px`) shared by header and body rows.
pub fn compute_tabular_column_widths_px(preview: &TabularFilePreview) -> Vec<f32> {
    let col_count = preview.headers.len();
    if col_count == 0 {
        return Vec::new();
    }
    let mut max_units: Vec<usize> = preview
        .headers
        .iter()
        .map(|h| display_char_units(h).saturating_add(3))
        .collect();
    for row in preview.rows.iter().take(120) {
        for (i, cell) in row.iter().enumerate().take(col_count) {
            max_units[i] = max_units[i].max(display_char_units(cell));
        }
    }
    max_units
        .into_iter()
        .map(|u| ((u as f32) * 7.6 + 24.0).clamp(96.0, 320.0))
        .collect()
}

// ============================================================================
// 3. PURE-RUST IN-PLACE ARCHIVE BROWSER (ZIP / TAR / TAR.GZ / TGZ)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntryMeta {
    pub path: String,
    pub is_dir: bool,
    pub compressed_bytes: u64,
    pub uncompressed_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveMemberPreview {
    Text {
        text: String,
        truncated: bool,
    },
    Image {
        format: String,
        width: u32,
        height: u32,
        bytes: Vec<u8>,
    },
    BinaryHex {
        magic: String,
        byte_len: usize,
        hex_lines: Vec<String>,
    },
}

pub fn inspect_archive_entries(
    workspace: &Path,
    rel_path: &str,
) -> anyhow::Result<Vec<ArchiveEntryMeta>> {
    let bytes = read_workspace_bytes_bounded(workspace, rel_path, MAX_ARCHIVE_SCAN_BYTES)?;
    let lower = rel_path.trim().to_ascii_lowercase();
    if lower.ends_with(".zip") {
        inspect_zip_entries_from_bytes(&bytes)
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let tar_bytes = gunzip_bounded(&bytes, MAX_ARCHIVE_SCAN_BYTES as usize)?;
        inspect_tar_entries_from_bytes(&tar_bytes)
    } else if lower.ends_with(".tar") {
        inspect_tar_entries_from_bytes(&bytes)
    } else {
        anyhow::bail!("Unsupported archive format: {rel_path}")
    }
}

pub fn preview_archive_member(
    workspace: &Path,
    rel_path: &str,
    member_path: &str,
    max_text_bytes: usize,
) -> anyhow::Result<ArchiveMemberPreview> {
    let bytes = read_workspace_bytes_bounded(workspace, rel_path, MAX_ARCHIVE_SCAN_BYTES)?;
    let lower = rel_path.trim().to_ascii_lowercase();
    let member_bytes = if lower.ends_with(".zip") {
        extract_zip_member_bytes(&bytes, member_path, MAX_MEMBER_DECOMPRESS_BYTES)?
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let tar_bytes = gunzip_bounded(&bytes, MAX_ARCHIVE_SCAN_BYTES as usize)?;
        extract_tar_member_bytes(&tar_bytes, member_path, MAX_MEMBER_DECOMPRESS_BYTES)?
    } else if lower.ends_with(".tar") {
        extract_tar_member_bytes(&bytes, member_path, MAX_MEMBER_DECOMPRESS_BYTES)?
    } else {
        anyhow::bail!("Unsupported archive format: {rel_path}");
    };

    if let Some((fmt, w, h)) = probe_image_dimensions(&member_bytes) {
        return Ok(ArchiveMemberPreview::Image {
            format: fmt.to_string(),
            width: w,
            height: h,
            bytes: member_bytes,
        });
    }

    let sample = &member_bytes[..member_bytes.len().min(2048)];
    let looks_binary = sample.contains(&0);
    if !looks_binary {
        if let Ok(full_utf8) = std::str::from_utf8(&member_bytes) {
            let cap = max_text_bytes.clamp(512, MAX_MEMBER_DECOMPRESS_BYTES);
            let truncated = full_utf8.len() > cap;
            let text = if truncated {
                let mut end = cap;
                while end > 0 && !full_utf8.is_char_boundary(end) {
                    end -= 1;
                }
                full_utf8[..end].to_string()
            } else {
                full_utf8.to_string()
            };
            return Ok(ArchiveMemberPreview::Text { text, truncated });
        }
    }

    Ok(ArchiveMemberPreview::BinaryHex {
        magic: detect_binary_magic(&member_bytes).to_string(),
        byte_len: member_bytes.len(),
        hex_lines: format_hex_dump(&member_bytes, 512),
    })
}

fn gunzip_bounded(bytes: &[u8], max_out: usize) -> anyhow::Result<Vec<u8>> {
    let decoder = GzDecoder::new(Cursor::new(bytes));
    let mut out = Vec::new();
    decoder.take(max_out as u64 + 1).read_to_end(&mut out)?;
    anyhow::ensure!(
        out.len() <= max_out,
        "Decompressed gzip archive exceeds {} MiB safety limit",
        max_out / (1024 * 1024)
    );
    Ok(out)
}

fn find_zip_eocd(bytes: &[u8]) -> Option<(usize, usize)> {
    let len = bytes.len();
    if len < 22 {
        return None;
    }
    let min_pos = len.saturating_sub(22 + 65_535);
    let mut pos = len - 22;
    loop {
        if bytes[pos..pos + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let cd_size = u32::from_le_bytes([
                bytes[pos + 12],
                bytes[pos + 13],
                bytes[pos + 14],
                bytes[pos + 15],
            ]) as usize;
            let cd_offset = u32::from_le_bytes([
                bytes[pos + 16],
                bytes[pos + 17],
                bytes[pos + 18],
                bytes[pos + 19],
            ]) as usize;
            if cd_offset.checked_add(cd_size).is_some_and(|end| end <= pos) {
                return Some((cd_offset, cd_offset + cd_size));
            }
        }
        if pos <= min_pos {
            break;
        }
        pos -= 1;
    }
    None
}

pub fn inspect_zip_entries_from_bytes(bytes: &[u8]) -> anyhow::Result<Vec<ArchiveEntryMeta>> {
    let mut entries = Vec::new();
    if let Some((cd_start, cd_end)) = find_zip_eocd(bytes) {
        let mut cur = cd_start;
        while cur + 46 <= cd_end && entries.len() < 2_000 {
            if bytes[cur..cur + 4] != [0x50, 0x4b, 0x01, 0x02] {
                break;
            }
            let comp_size = u32::from_le_bytes([
                bytes[cur + 20],
                bytes[cur + 21],
                bytes[cur + 22],
                bytes[cur + 23],
            ]) as u64;
            let uncomp_size = u32::from_le_bytes([
                bytes[cur + 24],
                bytes[cur + 25],
                bytes[cur + 26],
                bytes[cur + 27],
            ]) as u64;
            let name_len = u16::from_le_bytes([bytes[cur + 28], bytes[cur + 29]]) as usize;
            let extra_len = u16::from_le_bytes([bytes[cur + 30], bytes[cur + 31]]) as usize;
            let comment_len = u16::from_le_bytes([bytes[cur + 32], bytes[cur + 33]]) as usize;
            let name_start = cur + 46;
            let name_end = name_start + name_len;
            if name_end > cd_end {
                break;
            }
            let raw_name = String::from_utf8_lossy(&bytes[name_start..name_end]).replace('\\', "/");
            let is_dir = raw_name.ends_with('/');
            let clean_path = raw_name.trim_end_matches('/').to_string();
            if !clean_path.is_empty() {
                entries.push(ArchiveEntryMeta {
                    path: clean_path,
                    is_dir,
                    compressed_bytes: comp_size,
                    uncompressed_bytes: uncomp_size,
                });
            }
            cur = name_end + extra_len + comment_len;
        }
        entries.sort_by(|a, b| cmp_ignore_case(&a.path, &b.path));
        return Ok(entries);
    }

    // Fallback: sequential local headers
    let mut cur = 0usize;
    while cur + 30 <= bytes.len() && entries.len() < 2_000 {
        if bytes[cur..cur + 4] != [0x50, 0x4b, 0x03, 0x04] {
            break;
        }
        let comp_size = u32::from_le_bytes([
            bytes[cur + 18],
            bytes[cur + 19],
            bytes[cur + 20],
            bytes[cur + 21],
        ]) as usize;
        let uncomp_size = u32::from_le_bytes([
            bytes[cur + 22],
            bytes[cur + 23],
            bytes[cur + 24],
            bytes[cur + 25],
        ]) as u64;
        let name_len = u16::from_le_bytes([bytes[cur + 26], bytes[cur + 27]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[cur + 28], bytes[cur + 29]]) as usize;
        let name_start = cur + 30;
        let name_end = name_start + name_len;
        if name_end + extra_len + comp_size > bytes.len() {
            break;
        }
        let raw_name = String::from_utf8_lossy(&bytes[name_start..name_end]).replace('\\', "/");
        let is_dir = raw_name.ends_with('/');
        let clean_path = raw_name.trim_end_matches('/').to_string();
        if !clean_path.is_empty() {
            entries.push(ArchiveEntryMeta {
                path: clean_path,
                is_dir,
                compressed_bytes: comp_size as u64,
                uncompressed_bytes: uncomp_size,
            });
        }
        cur = name_end + extra_len + comp_size;
    }
    entries.sort_by(|a, b| cmp_ignore_case(&a.path, &b.path));
    Ok(entries)
}

pub fn extract_zip_member_bytes(
    bytes: &[u8],
    target_member: &str,
    max_out: usize,
) -> anyhow::Result<Vec<u8>> {
    let normalized_target = target_member.trim().trim_matches('/').replace('\\', "/");
    let decompress = |method: u16, slice: &[u8]| -> anyhow::Result<Vec<u8>> {
        match method {
            0 => {
                anyhow::ensure!(slice.len() <= max_out, "Archive member exceeds size cap");
                Ok(slice.to_vec())
            }
            8 => {
                let decoder = DeflateDecoder::new(Cursor::new(slice));
                let mut out = Vec::new();
                decoder.take(max_out as u64 + 1).read_to_end(&mut out)?;
                anyhow::ensure!(out.len() <= max_out, "Archive member exceeds size cap");
                Ok(out)
            }
            other => anyhow::bail!("Unsupported ZIP compression method {other}"),
        }
    };

    if let Some((cd_start, cd_end)) = find_zip_eocd(bytes) {
        let mut cur = cd_start;
        while cur + 46 <= cd_end {
            if bytes[cur..cur + 4] != [0x50, 0x4b, 0x01, 0x02] {
                break;
            }
            let method = u16::from_le_bytes([bytes[cur + 10], bytes[cur + 11]]);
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
            let raw_name = String::from_utf8_lossy(&bytes[name_start..name_end]).replace('\\', "/");
            if raw_name.trim_matches('/') == normalized_target
                && local_off + 30 <= bytes.len()
                && bytes[local_off..local_off + 4] == [0x50, 0x4b, 0x03, 0x04]
            {
                let lh_name =
                    u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]]) as usize;
                let lh_extra =
                    u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]]) as usize;
                let data_start = local_off + 30 + lh_name + lh_extra;
                let data_end = data_start
                    .checked_add(comp_size)
                    .ok_or_else(|| anyhow::anyhow!("Invalid ZIP offset"))?;
                anyhow::ensure!(data_end <= bytes.len(), "Truncated ZIP entry");
                return decompress(method, &bytes[data_start..data_end]);
            }
            cur = name_end + extra_len + comment_len;
        }
    }
    anyhow::bail!("Member '{target_member}' not found in ZIP archive")
}

fn parse_tar_octal(field: &[u8]) -> u64 {
    let s = String::from_utf8_lossy(field);
    let trimmed = s.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    u64::from_str_radix(trimmed, 8).unwrap_or(0)
}

fn parse_tar_header_path_and_size(block: &[u8; 512]) -> Option<(String, bool, u64, u8)> {
    if block.iter().all(|&b| b == 0) {
        return None;
    }
    let name_end = block[0..100].iter().position(|&b| b == 0).unwrap_or(100);
    let name = String::from_utf8_lossy(&block[0..name_end]).into_owned();
    let prefix_end = block[345..500].iter().position(|&b| b == 0).unwrap_or(155);
    let prefix = String::from_utf8_lossy(&block[345..345 + prefix_end]).into_owned();
    let full = if prefix.trim().is_empty() {
        name
    } else {
        format!("{}/{}", prefix.trim_end_matches('/'), name)
    }
    .replace('\\', "/");
    let size = parse_tar_octal(&block[124..136]);
    let typeflag = block[156];
    let is_dir = typeflag == b'5' || full.ends_with('/');
    Some((full, is_dir, size, typeflag))
}

pub fn inspect_tar_entries_from_bytes(bytes: &[u8]) -> anyhow::Result<Vec<ArchiveEntryMeta>> {
    let mut entries = Vec::new();
    let mut pos = 0usize;
    while pos + 512 <= bytes.len() && entries.len() < 2_000 {
        let mut hdr = [0u8; 512];
        hdr.copy_from_slice(&bytes[pos..pos + 512]);
        pos += 512;
        let Some((path, is_dir, size, typeflag)) = parse_tar_header_path_and_size(&hdr) else {
            break;
        };
        let clean = path
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_string();
        if !clean.is_empty() && !matches!(typeflag, b'x' | b'g' | b'L') {
            entries.push(ArchiveEntryMeta {
                path: clean,
                is_dir,
                compressed_bytes: size,
                uncompressed_bytes: size,
            });
        }
        let padded = (size as usize).div_ceil(512) * 512;
        pos = pos.saturating_add(padded);
    }
    entries.sort_by(|a, b| cmp_ignore_case(&a.path, &b.path));
    Ok(entries)
}

pub fn extract_tar_member_bytes(
    bytes: &[u8],
    target_member: &str,
    max_out: usize,
) -> anyhow::Result<Vec<u8>> {
    let norm = target_member
        .trim()
        .trim_start_matches("./")
        .trim_matches('/')
        .replace('\\', "/");
    let mut pos = 0usize;
    while pos + 512 <= bytes.len() {
        let mut hdr = [0u8; 512];
        hdr.copy_from_slice(&bytes[pos..pos + 512]);
        pos += 512;
        let Some((path, is_dir, size, _)) = parse_tar_header_path_and_size(&hdr) else {
            break;
        };
        let clean = path.trim_start_matches("./").trim_matches('/');
        let size_usize = size as usize;
        if !is_dir && clean == norm {
            anyhow::ensure!(size_usize <= max_out, "TAR member exceeds preview size cap");
            anyhow::ensure!(pos + size_usize <= bytes.len(), "Truncated TAR entry");
            return Ok(bytes[pos..pos + size_usize].to_vec());
        }
        let padded = size_usize.div_ceil(512) * 512;
        pos = pos.saturating_add(padded);
    }
    anyhow::bail!("Member '{target_member}' not found in TAR archive")
}

// ============================================================================
// 4. STRUCTURED DOCX BLOCK PARSER (HEADINGS / LISTS / PARAGRAPHS / TABLES)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocxPreviewBlock {
    Heading {
        level: u8,
        text: String,
    },
    BulletItem(String),
    Paragraph(String),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
}

fn decode_basic_xml_entities(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", "\n")
        .replace("&#13;", "")
        .replace("&#9;", "\t")
        .replace("&amp;", "&")
}

fn extract_attr_value(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=");
    let pos = tag.find(&needle)?;
    let rest = &tag[pos + needle.len()..];
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = &rest[1..];
    let end = inner.find(quote)?;
    Some(decode_basic_xml_entities(&inner[..end]))
}

pub fn parse_docx_structured_blocks(
    workspace: &Path,
    rel_path: &str,
) -> anyhow::Result<Vec<DocxPreviewBlock>> {
    let bytes = read_workspace_bytes_bounded(workspace, rel_path, 32 * 1024 * 1024)?;
    let xml_bytes = extract_zip_member_bytes(&bytes, "word/document.xml", 16 * 1024 * 1024)?;
    let xml = String::from_utf8(xml_bytes)?;
    Ok(parse_docx_xml_blocks(&xml))
}

pub fn parse_docx_xml_blocks(xml: &str) -> Vec<DocxPreviewBlock> {
    let mut blocks = Vec::new();
    let mut in_tbl = false;
    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_tc = false;
    let mut tc_parts: Vec<String> = Vec::new();

    let mut in_p = false;
    let mut p_heading_level: Option<u8> = None;
    let mut p_is_list = false;
    let mut cur_p = String::new();
    let mut in_t = false;
    let mut cur_t = String::new();

    let mut pos = 0usize;
    while pos < xml.len() && blocks.len() < 400 {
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
        let self_closing = tag_raw.trim_end().ends_with('/');

        match first_tok {
            "w:tbl" if !self_closing => {
                in_tbl = true;
                tbl_rows.clear();
            }
            "/w:tbl" if in_tbl => {
                if !tbl_rows.is_empty() {
                    let cols = tbl_rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    for r in &mut tbl_rows {
                        r.resize(cols, String::new());
                    }
                    let headers = tbl_rows.remove(0);
                    blocks.push(DocxPreviewBlock::Table {
                        headers,
                        rows: std::mem::take(&mut tbl_rows),
                    });
                }
                in_tbl = false;
            }
            "w:tr" if in_tbl && !self_closing => {
                cur_row.clear();
            }
            "/w:tr" if in_tbl => {
                tbl_rows.push(std::mem::take(&mut cur_row));
            }
            "w:tc" if in_tbl && !self_closing => {
                in_tc = true;
                tc_parts.clear();
            }
            "/w:tc" if in_tc => {
                cur_row.push(tc_parts.join(" "));
                tc_parts.clear();
                in_tc = false;
            }
            "w:p" if !self_closing => {
                in_p = true;
                p_heading_level = None;
                p_is_list = false;
                cur_p.clear();
            }
            "w:pStyle" if in_p => {
                if let Some(val) = extract_attr_value(tag_raw, "w:val")
                    .or_else(|| extract_attr_value(tag_raw, "val"))
                {
                    let lower = val.to_ascii_lowercase();
                    if let Some(d) = lower
                        .strip_prefix("heading")
                        .or_else(|| lower.strip_prefix("标题"))
                        .and_then(|s| s.trim().chars().next())
                        .and_then(|c| c.to_digit(10))
                    {
                        p_heading_level = Some((d as u8).clamp(1, 6));
                    } else if lower == "title" {
                        p_heading_level = Some(1);
                    } else if lower == "subtitle" {
                        p_heading_level = Some(2);
                    }
                }
            }
            "w:numPr" | "w:numPr/" if in_p => {
                p_is_list = true;
            }
            "/w:p" if in_p => {
                let text = cur_p.trim().to_string();
                if !text.is_empty() {
                    if in_tc {
                        tc_parts.push(text);
                    } else if let Some(level) = p_heading_level {
                        blocks.push(DocxPreviewBlock::Heading { level, text });
                    } else if p_is_list {
                        blocks.push(DocxPreviewBlock::BulletItem(text));
                    } else {
                        blocks.push(DocxPreviewBlock::Paragraph(text));
                    }
                }
                in_p = false;
            }
            "w:br" | "w:br/" if in_p => {
                cur_p.push('\n');
            }
            "w:tab" | "w:tab/" if in_p => {
                cur_p.push('\t');
            }
            "w:t" if in_p && !self_closing => {
                in_t = true;
                cur_t.clear();
            }
            "/w:t" if in_t => {
                cur_p.push_str(&decode_basic_xml_entities(&cur_t));
                cur_t.clear();
                in_t = false;
            }
            _ => {}
        }
        pos = next_pos;
    }
    blocks
}

// ============================================================================
// 5. NON-WEBKIT PDF PAGE RASTERIZER & PER-PAGE SEARCH
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfRasterPage {
    pub page_number: usize,
    pub total_pages: usize,
    pub png_path: Option<PathBuf>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub page_text: String,
    pub pages_text: Vec<String>,
    pub backend: String,
}

fn pdf_raster_cache_dir() -> PathBuf {
    let dir = std::env::temp_dir().join("codex-native-pdf-cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn extract_pdf_pages_text(pdf_path: &Path, raw_bytes: &[u8]) -> (usize, Vec<String>) {
    // 1. Try `pdftotext` which separates pages with `\x0c` (Form Feed)
    if let Ok(out) = run_command_bounded(
        "pdftotext",
        &[
            "-enc",
            "UTF-8",
            "-layout",
            "--",
            &pdf_path.to_string_lossy(),
            "-",
        ],
        None,
        Duration::from_secs(8),
        4 * 1024 * 1024,
    ) {
        if out.status.success() && !out.stdout.is_empty() {
            let full = String::from_utf8_lossy(&out.stdout);
            let mut pages: Vec<String> = full
                .split('\u{000c}')
                .map(|p| p.trim().to_string())
                .collect();
            if pages.last().is_some_and(|last| last.is_empty()) && pages.len() > 1 {
                pages.pop();
            }
            if !pages.is_empty() {
                return (pages.len(), pages);
            }
        }
    }

    // 2. Pure-Rust page count + literal text fallback
    let text_lossy = String::from_utf8_lossy(raw_bytes);
    let mut page_count = 0usize;
    let mut idx = 0usize;
    while let Some(pos) = text_lossy[idx..].find("/Type") {
        let after = text_lossy[idx + pos + 5..].trim_start();
        if let Some(rest) = after.strip_prefix("/Page") {
            let next_is_pages = rest.starts_with('s');
            let next_is_boundary = rest
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric());
            if !next_is_pages && next_is_boundary {
                page_count += 1;
            }
        }
        idx += pos + 5;
    }
    let total = page_count.max(1);
    let mut literals = Vec::new();
    let mut i = 0usize;
    while i < raw_bytes.len() && literals.len() < 400 {
        if raw_bytes[i] == b'(' {
            let start = i + 1;
            let mut j = start;
            let mut depth = 1usize;
            while j < raw_bytes.len() && depth > 0 {
                if raw_bytes[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if raw_bytes[j] == b'(' {
                    depth += 1;
                } else if raw_bytes[j] == b')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if depth == 0 && j > start {
                let s = String::from_utf8_lossy(&raw_bytes[start..j])
                    .trim()
                    .to_string();
                if !s.is_empty() && s.chars().all(|c| !c.is_control() || c == '\n' || c == '\t') {
                    literals.push(s);
                }
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    let mut pages = vec![String::new(); total];
    if !literals.is_empty() {
        let per_page = literals.len().div_ceil(total).max(1);
        for (p_idx, chunk) in literals.chunks(per_page).enumerate().take(total) {
            pages[p_idx] = chunk.join(" ");
        }
    }
    (total, pages)
}

pub fn search_pdf_pages(pages_text: &[String], query: &str) -> Vec<(usize, String)> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (idx, page) in pages_text.iter().enumerate() {
        for line in page.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && cnx_protocol::util::contains_ignore_case(trimmed, q) {
                let excerpt: String = trimmed.chars().take(120).collect();
                hits.push((idx + 1, excerpt));
                if hits.len() >= 50 {
                    return hits;
                }
                break;
            }
        }
    }
    hits
}

/// Rasterizes a 1-based PDF page into a cached PNG using non-WebKit native backends
/// (`pdftoppm` -> OS `qlmanage`/`sips` for page 1 -> pure-Rust text page fallback).
pub fn rasterize_pdf_page_abs(
    pdf_path: &Path,
    page_1based: usize,
    dpi: u32,
) -> anyhow::Result<PdfRasterPage> {
    let meta = std::fs::metadata(pdf_path)?;
    anyhow::ensure!(
        meta.is_file() && meta.len() <= 32 * 1024 * 1024,
        "PDF file unavailable or exceeds 32 MiB"
    );
    let raw_bytes = std::fs::read(pdf_path)?;
    anyhow::ensure!(
        raw_bytes[..raw_bytes.len().min(1024)]
            .windows(5)
            .any(|w| w == b"%PDF-"),
        "Invalid PDF header"
    );

    let (total_pages, pages_text) = extract_pdf_pages_text(pdf_path, &raw_bytes);
    let target_page = page_1based.clamp(1, total_pages.max(1));
    let page_text = pages_text.get(target_page - 1).cloned().unwrap_or_default();

    let hash = sha256_hex(&raw_bytes[..raw_bytes.len().min(65_536)]);
    let clamped_dpi = dpi.clamp(96, 220);
    let cache_dir = pdf_raster_cache_dir();
    let out_png = cache_dir.join(format!(
        "pdf-{}-len{}-p{}-dpi{}.png",
        &hash[..16],
        meta.len(),
        target_page,
        clamped_dpi
    ));

    if out_png.is_file() {
        if let Ok(png_bytes) = std::fs::read(&out_png) {
            let dims = probe_image_dimensions(&png_bytes);
            return Ok(PdfRasterPage {
                page_number: target_page,
                total_pages,
                png_path: Some(out_png),
                width: dims.map(|(_, w, _)| w),
                height: dims.map(|(_, _, h)| h),
                page_text,
                pages_text,
                backend: "cache".into(),
            });
        }
    }

    // Backend 1: Poppler `pdftoppm -png -singlefile -f P -l P -r DPI`
    let prefix = out_png.with_extension("");
    let page_str = target_page.to_string();
    let dpi_str = clamped_dpi.to_string();
    if let Ok(res) = run_command_bounded(
        "pdftoppm",
        &[
            "-png",
            "-singlefile",
            "-r",
            &dpi_str,
            "-f",
            &page_str,
            "-l",
            &page_str,
            &pdf_path.to_string_lossy(),
            &prefix.to_string_lossy(),
        ],
        None,
        Duration::from_secs(10),
        512 * 1024,
    ) {
        if res.status.success() && out_png.is_file() {
            let dims = std::fs::read(&out_png)
                .ok()
                .and_then(|b| probe_image_dimensions(&b));
            return Ok(PdfRasterPage {
                page_number: target_page,
                total_pages,
                png_path: Some(out_png),
                width: dims.map(|(_, w, _)| w),
                height: dims.map(|(_, _, h)| h),
                page_text,
                pages_text,
                backend: "pdftoppm".into(),
            });
        }
    }

    // Backend 2 (macOS CoreGraphics / QuickLook, non-WebKit): `sips` / `qlmanage` for page 1
    #[cfg(target_os = "macos")]
    if target_page == 1 {
        let px_edge = ((clamped_dpi as u64) * 11).clamp(900, 1800).to_string();
        if let Ok(res) = run_command_bounded(
            "qlmanage",
            &[
                "-t",
                "-s",
                &px_edge,
                "-o",
                &cache_dir.to_string_lossy(),
                &pdf_path.to_string_lossy(),
            ],
            None,
            Duration::from_secs(8),
            256 * 1024,
        ) {
            if res.status.success() {
                if let Some(fname) = pdf_path.file_name().and_then(|n| n.to_str()) {
                    let ql_out = cache_dir.join(format!("{fname}.png"));
                    if ql_out.is_file() {
                        let _ = std::fs::rename(&ql_out, &out_png);
                        if out_png.is_file() {
                            let dims = std::fs::read(&out_png)
                                .ok()
                                .and_then(|b| probe_image_dimensions(&b));
                            return Ok(PdfRasterPage {
                                page_number: target_page,
                                total_pages,
                                png_path: Some(out_png),
                                width: dims.map(|(_, w, _)| w),
                                height: dims.map(|(_, _, h)| h),
                                page_text,
                                pages_text,
                                backend: "qlmanage".into(),
                            });
                        }
                    }
                }
            }
        }
        if let Ok(res) = run_command_bounded(
            "sips",
            &[
                "-s",
                "format",
                "png",
                &pdf_path.to_string_lossy(),
                "--out",
                &out_png.to_string_lossy(),
            ],
            None,
            Duration::from_secs(8),
            256 * 1024,
        ) {
            if res.status.success() && out_png.is_file() {
                let dims = std::fs::read(&out_png)
                    .ok()
                    .and_then(|b| probe_image_dimensions(&b));
                return Ok(PdfRasterPage {
                    page_number: target_page,
                    total_pages,
                    png_path: Some(out_png),
                    width: dims.map(|(_, w, _)| w),
                    height: dims.map(|(_, _, h)| h),
                    page_text,
                    pages_text,
                    backend: "sips".into(),
                });
            }
        }
    }

    Ok(PdfRasterPage {
        page_number: target_page,
        total_pages,
        png_path: None,
        width: None,
        height: None,
        page_text,
        pages_text,
        backend: "pure-rust-page-card".into(),
    })
}

pub fn rasterize_pdf_page_non_webkit(
    workspace: &Path,
    rel_path: &str,
    page_1based: usize,
    dpi: u32,
) -> anyhow::Result<PdfRasterPage> {
    let target = resolve_safe_workspace_existing_path(workspace, rel_path)?;
    rasterize_pdf_page_abs(&target, page_1based, dpi)
}

// ============================================================================
// 6. LATEX (.TEX) LIVE COMPILER PRESERVING LAST GOOD PDF
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatexCompilePreview {
    pub success: bool,
    pub compiler: String,
    pub pdf_path: Option<PathBuf>,
    pub preserved_previous_pdf: bool,
    pub diagnostics: Vec<(Option<usize>, String)>,
    pub log_excerpt: String,
}

fn parse_latex_log_diagnostics(log: &str) -> Vec<(Option<usize>, String)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = log.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        let t = line.trim();
        if let Some(err_msg) = t.strip_prefix("! ") {
            let mut line_no = None;
            for next in lines.iter().skip(idx + 1).take(5) {
                let nt = next.trim();
                if let Some(rest) = nt.strip_prefix("l.") {
                    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                    if let Ok(n) = digits.parse::<usize>() {
                        line_no = Some(n);
                        break;
                    }
                }
            }
            out.push((line_no, err_msg.to_string()));
        } else if t.starts_with("error:") {
            out.push((None, t.to_string()));
        }
        if out.len() >= 12 {
            break;
        }
    }
    out
}

pub fn compile_latex_preview(
    workspace: &Path,
    rel_path: &str,
    previous_good_pdf: Option<&Path>,
) -> anyhow::Result<LatexCompilePreview> {
    let tex_abs = resolve_safe_workspace_existing_path(workspace, rel_path)?;
    let tex_dir = tex_abs.parent().unwrap_or(workspace);
    let stem = tex_abs
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("document");
    let out_dir = pdf_raster_cache_dir().join(format!(
        "latex-{}",
        &sha256_hex(tex_abs.to_string_lossy().as_bytes())[..16]
    ));
    std::fs::create_dir_all(&out_dir)?;
    let candidate_pdf = out_dir.join(format!("{stem}.pdf"));
    let preserved_good = out_dir.join(format!("{stem}.last_good.pdf"));

    // Try `tectonic` first, then `pdflatex`
    let attempts: &[(&str, Vec<String>)] = &[
        (
            "tectonic",
            vec![
                "-X".into(),
                "compile".into(),
                tex_abs.to_string_lossy().into_owned(),
                "--outdir".into(),
                out_dir.to_string_lossy().into_owned(),
            ],
        ),
        (
            "pdflatex",
            vec![
                "-interaction=nonstopmode".into(),
                "-halt-on-error".into(),
                format!("-output-directory={}", out_dir.display()),
                tex_abs.to_string_lossy().into_owned(),
            ],
        ),
    ];

    let mut last_log = String::new();
    let mut used_compiler = String::from("unavailable");
    for (bin, owned_args) in attempts {
        let arg_refs: Vec<&str> = owned_args.iter().map(String::as_str).collect();
        match run_command_bounded(
            bin,
            &arg_refs,
            Some(tex_dir),
            Duration::from_secs(20),
            512 * 1024,
        ) {
            Ok(res) => {
                used_compiler = (*bin).to_string();
                let combined = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&res.stdout),
                    String::from_utf8_lossy(&res.stderr)
                );
                if res.status.success() && candidate_pdf.is_file() {
                    let _ = std::fs::copy(&candidate_pdf, &preserved_good);
                    return Ok(LatexCompilePreview {
                        success: true,
                        compiler: used_compiler,
                        pdf_path: Some(preserved_good),
                        preserved_previous_pdf: false,
                        diagnostics: Vec::new(),
                        log_excerpt: String::new(),
                    });
                }
                last_log = combined;
                break;
            }
            Err(err) => {
                if last_log.is_empty() {
                    last_log = err.to_string();
                }
            }
        }
    }

    let fallback_pdf = previous_good_pdf
        .filter(|p| p.is_file())
        .map(Path::to_path_buf)
        .or_else(|| preserved_good.is_file().then_some(preserved_good));
    let diagnostics = parse_latex_log_diagnostics(&last_log);
    let excerpt: String = last_log
        .lines()
        .rev()
        .take(18)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n");

    Ok(LatexCompilePreview {
        success: false,
        compiler: used_compiler,
        preserved_previous_pdf: fallback_pdf.is_some(),
        pdf_path: fallback_pdf,
        diagnostics,
        log_excerpt: excerpt,
    })
}

// ============================================================================
// 7. PURE-RUST SEMANTIC HTML & SVG PREVIEW (ZERO WEBVIEW)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HtmlPreviewNode {
    Heading { level: u8, text: String },
    Paragraph(String),
    ListItem(String),
    Link { label: String, href: String },
    Interactive { kind: String, label: String },
    CodeBlock(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HtmlSvgPreview {
    pub is_svg: bool,
    pub title: String,
    pub svg_view_box: Option<String>,
    pub svg_element_counts: Vec<(String, usize)>,
    pub svg_text_labels: Vec<String>,
    pub raster_png_path: Option<PathBuf>,
    pub nodes: Vec<HtmlPreviewNode>,
}

fn strip_tags_preserve_text(fragment: &str) -> String {
    let mut out = String::with_capacity(fragment.len());
    let mut in_tag = false;
    for ch in fragment.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_basic_xml_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_html_or_svg_preview(
    workspace: Option<&Path>,
    rel_path: &str,
    content: &str,
) -> HtmlSvgPreview {
    let lower_path = rel_path.trim().to_ascii_lowercase();
    let is_svg = lower_path.ends_with(".svg") || content.trim_start().starts_with("<svg");

    if is_svg {
        let mut view_box = None;
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut labels = Vec::new();
        let mut title = String::new();

        let mut pos = 0usize;
        let mut active_text_tag: Option<&str> = None;
        let mut text_start = 0usize;
        while let Some(rel_lt) = content[pos..].find('<') {
            let lt = pos + rel_lt;
            if let Some(tag_kind) = active_text_tag {
                let txt = decode_basic_xml_entities(content[text_start..lt].trim());
                if !txt.is_empty() {
                    if tag_kind == "title" && title.is_empty() {
                        title = txt;
                    } else if labels.len() < 32 {
                        labels.push(txt);
                    }
                }
                active_text_tag = None;
            }
            let Some(rel_gt) = content[lt + 1..].find('>') else {
                break;
            };
            let tag_raw = &content[lt + 1..lt + 1 + rel_gt];
            let first = tag_raw
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('/');
            let local = first.rsplit(':').next().unwrap_or(first);
            if !first.starts_with('/') && !first.starts_with('!') && !first.starts_with('?') {
                let lower_tag = local.to_ascii_lowercase();
                if lower_tag == "svg" && view_box.is_none() {
                    view_box = extract_attr_value(tag_raw, "viewBox").or_else(|| {
                        let w = extract_attr_value(tag_raw, "width")?;
                        let h = extract_attr_value(tag_raw, "height")?;
                        Some(format!("0 0 {w} {h}"))
                    });
                } else if matches!(
                    lower_tag.as_str(),
                    "path"
                        | "rect"
                        | "circle"
                        | "ellipse"
                        | "line"
                        | "polyline"
                        | "polygon"
                        | "g"
                        | "text"
                ) {
                    *counts.entry(lower_tag.clone()).or_insert(0) += 1;
                }
                if !tag_raw.trim_end().ends_with('/') {
                    if lower_tag == "title" {
                        active_text_tag = Some("title");
                        text_start = lt + 1 + rel_gt + 1;
                    } else if lower_tag == "text" || lower_tag == "tspan" {
                        active_text_tag = Some("text");
                        text_start = lt + 1 + rel_gt + 1;
                    }
                }
            }
            pos = lt + 1 + rel_gt + 1;
        }

        let mut raster_png_path = None;
        if let Some(ws) = workspace {
            if let Ok(svg_abs) = resolve_safe_workspace_existing_path(ws, rel_path) {
                let hash = sha256_hex(content.as_bytes());
                let out_png = pdf_raster_cache_dir().join(format!("svg-{}.png", &hash[..16]));
                let _raster_ready = out_png.is_file()
                    || run_command_bounded(
                        "rsvg-convert",
                        &[
                            "-w",
                            "960",
                            &svg_abs.to_string_lossy(),
                            "-o",
                            &out_png.to_string_lossy(),
                        ],
                        None,
                        Duration::from_secs(5),
                        128 * 1024,
                    )
                    .is_ok_and(|r| r.status.success() && out_png.is_file());
                #[cfg(target_os = "macos")]
                if !_raster_ready
                    && run_command_bounded(
                        "qlmanage",
                        &[
                            "-t",
                            "-s",
                            "960",
                            "-o",
                            &pdf_raster_cache_dir().to_string_lossy(),
                            &svg_abs.to_string_lossy(),
                        ],
                        None,
                        Duration::from_secs(5),
                        128 * 1024,
                    )
                    .is_ok_and(|r| r.status.success())
                {
                    if let Some(fname) = svg_abs.file_name().and_then(|n| n.to_str()) {
                        let ql = pdf_raster_cache_dir().join(format!("{fname}.png"));
                        if ql.is_file() {
                            let _ = std::fs::rename(&ql, &out_png);
                        }
                    }
                }
                if out_png.is_file() {
                    raster_png_path = Some(out_png);
                }
            }
        }

        return HtmlSvgPreview {
            is_svg: true,
            title,
            svg_view_box: view_box,
            svg_element_counts: counts.into_iter().collect(),
            svg_text_labels: labels,
            raster_png_path,
            nodes: Vec::new(),
        };
    }

    // Semantic HTML extractor (skips <script> and <style>)
    let lower = content.to_ascii_lowercase();
    let title = lower
        .find("<title")
        .and_then(|s| {
            let open_end = content[s..].find('>')? + s + 1;
            let close = lower[open_end..].find("</title>")? + open_end;
            Some(strip_tags_preserve_text(&content[open_end..close]))
        })
        .unwrap_or_default();

    // Remove <script>...</script> and <style>...</style> blocks
    let mut cleaned = String::with_capacity(content.len());
    let mut idx = 0usize;
    while idx < content.len() {
        let rem_lower = &lower[idx..];
        let next_script = rem_lower.find("<script");
        let next_style = rem_lower.find("<style");
        let next_skip = match (next_script, next_style) {
            (Some(a), Some(b)) => {
                if a <= b {
                    Some((a, "</script>"))
                } else {
                    Some((b, "</style>"))
                }
            }
            (Some(a), None) => Some((a, "</script>")),
            (None, Some(b)) => Some((b, "</style>")),
            (None, None) => None,
        };
        if let Some((rel, close_tag)) = next_skip {
            cleaned.push_str(&content[idx..idx + rel]);
            let after = idx + rel;
            if let Some(end_rel) = lower[after..].find(close_tag) {
                idx = after + end_rel + close_tag.len();
            } else {
                break;
            }
        } else {
            cleaned.push_str(&content[idx..]);
            break;
        }
    }

    let cleaned_lower = cleaned.to_ascii_lowercase();
    let mut nodes = Vec::new();
    let mut pos = 0usize;
    while let Some(rel_lt) = cleaned[pos..].find('<') {
        if nodes.len() >= 160 {
            break;
        }
        let lt = pos + rel_lt;
        let Some(rel_gt) = cleaned[lt + 1..].find('>') else {
            break;
        };
        let tag_raw = &cleaned[lt + 1..lt + 1 + rel_gt];
        let tok = tag_raw
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_ascii_lowercase();
        let after_open = lt + 1 + rel_gt + 1;

        let capture_until = |close: &str| -> Option<(String, usize)> {
            let rel_end = cleaned_lower[after_open..].find(close)?;
            let frag = &cleaned[after_open..after_open + rel_end];
            Some((
                strip_tags_preserve_text(frag),
                after_open + rel_end + close.len(),
            ))
        };

        match tok.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let lvl = tok[1..].parse::<u8>().unwrap_or(2);
                let close = format!("</{tok}>");
                if let Some((txt, next)) = capture_until(&close) {
                    if !txt.is_empty() {
                        nodes.push(HtmlPreviewNode::Heading {
                            level: lvl,
                            text: txt,
                        });
                    }
                    pos = next;
                    continue;
                }
            }
            "p" => {
                if let Some((txt, next)) = capture_until("</p>") {
                    if !txt.is_empty() {
                        nodes.push(HtmlPreviewNode::Paragraph(txt));
                    }
                    pos = next;
                    continue;
                }
            }
            "li" => {
                if let Some((txt, next)) = capture_until("</li>") {
                    if !txt.is_empty() {
                        nodes.push(HtmlPreviewNode::ListItem(txt));
                    }
                    pos = next;
                    continue;
                }
            }
            "pre" => {
                if let Some((txt, next)) = capture_until("</pre>") {
                    if !txt.is_empty() {
                        nodes.push(HtmlPreviewNode::CodeBlock(txt));
                    }
                    pos = next;
                    continue;
                }
            }
            "a" => {
                let href = extract_attr_value(tag_raw, "href").unwrap_or_default();
                if let Some((txt, next)) = capture_until("</a>") {
                    if !txt.is_empty() || !href.is_empty() {
                        nodes.push(HtmlPreviewNode::Link {
                            label: if txt.is_empty() { href.clone() } else { txt },
                            href,
                        });
                    }
                    pos = next;
                    continue;
                }
            }
            "button" => {
                if let Some((txt, next)) = capture_until("</button>") {
                    if !txt.is_empty() {
                        nodes.push(HtmlPreviewNode::Interactive {
                            kind: "button".into(),
                            label: txt,
                        });
                    }
                    pos = next;
                    continue;
                }
            }
            "input" => {
                let kind =
                    extract_attr_value(tag_raw, "type").unwrap_or_else(|| "text".to_string());
                let label = extract_attr_value(tag_raw, "placeholder")
                    .or_else(|| extract_attr_value(tag_raw, "aria-label"))
                    .or_else(|| extract_attr_value(tag_raw, "name"))
                    .unwrap_or_else(|| kind.clone());
                nodes.push(HtmlPreviewNode::Interactive {
                    kind: format!("input:{kind}"),
                    label,
                });
            }
            _ => {}
        }
        pos = after_open;
    }

    if nodes.is_empty() {
        let plain = strip_tags_preserve_text(&cleaned);
        if !plain.is_empty() {
            nodes.push(HtmlPreviewNode::Paragraph(plain));
        }
    }

    HtmlSvgPreview {
        is_svg: false,
        title,
        nodes,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_minimal_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = Vec::new();
        let mut cd = Vec::new();
        for &(name, payload) in entries {
            let local_off = zip.len() as u32;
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
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(nb);
        }
        let cd_off = zip.len() as u32;
        let cd_sz = cd.len() as u32;
        let cnt = entries.len() as u16;
        zip.extend_from_slice(&cd);
        zip.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&cnt.to_le_bytes());
        zip.extend_from_slice(&cnt.to_le_bytes());
        zip.extend_from_slice(&cd_sz.to_le_bytes());
        zip.extend_from_slice(&cd_off.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip
    }

    #[test]
    fn sorts_tabular_columns_numerically_and_computes_aligned_widths() {
        let csv = parse_tabular_preview(
            "scores.csv",
            "name,score\nAlice,9.5\nBob,100\nCarol,42\n",
            50,
        );
        let desc = sort_and_filter_tabular_rows(&csv, "", Some(1), TabularSortOrder::Desc);
        assert_eq!(desc[0].1[0], "Bob");
        assert_eq!(desc[1].1[0], "Carol");
        assert_eq!(desc[2].1[0], "Alice");
        let widths = compute_tabular_column_widths_px(&csv);
        assert_eq!(widths.len(), 2);
        assert!(widths[0] >= 96.0 && widths[1] >= 96.0);
    }

    #[test]
    fn inspects_zip_and_docx_blocks_and_html_svg_without_webview() {
        let dir = tempfile::tempdir().unwrap();
        let zip_bytes = build_minimal_zip(&[
            ("README.md", b"# Archive Hello\n"),
            (
                "word/document.xml",
                br#"<w:document><w:body>
                    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Spec Title</w:t></w:r></w:p>
                    <w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t>First item</w:t></w:r></w:p>
                    <w:tbl><w:tr><w:tc><w:p><w:r><w:t>ColA</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>ColB</w:t></w:r></w:p></w:tc></w:tr>
                    <w:tr><w:tc><w:p><w:r><w:t>1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
                </w:body></w:document>"#,
            ),
        ]);
        std::fs::write(dir.path().join("bundle.zip"), &zip_bytes).unwrap();
        std::fs::write(dir.path().join("spec.docx"), &zip_bytes).unwrap();

        let entries = inspect_archive_entries(dir.path(), "bundle.zip").unwrap();
        assert_eq!(entries.len(), 2);
        let member = preview_archive_member(dir.path(), "bundle.zip", "README.md", 4096).unwrap();
        assert!(
            matches!(member, ArchiveMemberPreview::Text { ref text, .. } if text.contains("Archive Hello"))
        );

        let blocks = parse_docx_structured_blocks(dir.path(), "spec.docx").unwrap();
        assert!(
            matches!(blocks[0], DocxPreviewBlock::Heading { level: 1, ref text } if text == "Spec Title")
        );
        assert!(matches!(blocks[1], DocxPreviewBlock::BulletItem(ref t) if t == "First item"));
        assert!(
            matches!(blocks[2], DocxPreviewBlock::Table { ref headers, .. } if headers == &vec!["ColA", "ColB"])
        );

        let html = parse_html_or_svg_preview(
            None,
            "index.html",
            "<html><head><title>App</title><script>evil()</script></head><body><h1>Dashboard</h1><p>Ready</p><button>Deploy</button></body></html>",
        );
        assert_eq!(html.title, "App");
        assert!(html.nodes.iter().any(
            |n| matches!(n, HtmlPreviewNode::Heading { level: 1, text } if text == "Dashboard")
        ));
        assert!(html.nodes.iter().any(|n| matches!(n, HtmlPreviewNode::Interactive { kind, label } if kind == "button" && label == "Deploy")));

        let svg = parse_html_or_svg_preview(
            None,
            "arch.svg",
            r#"<svg viewBox="0 0 400 200"><title>Flow</title><rect width="100" height="50"/><text>GPUI Core</text></svg>"#,
        );
        assert!(svg.is_svg);
        assert_eq!(svg.title, "Flow");
        assert_eq!(svg.svg_view_box.as_deref(), Some("0 0 400 200"));
        assert_eq!(svg.svg_text_labels, vec!["GPUI Core"]);
    }
}
