//! Pure-Rust zero-dependency Word (.docx / ECMA-376 OpenXML) document writer.
//!
//! Compiles Markdown (headings, paragraphs, bold/italic/code/strikethrough/links,
//! ordered & unordered lists, task checkboxes, blockquotes, fenced code blocks,
//! horizontal rules, and bordered tables) as well as CSV/TSV/Report payloads
//! directly into a standards-compliant `.docx` ZIP archive using `flate2`.

use anyhow::{anyhow, bail, Context, Result};
use flate2::write::DeflateEncoder;
use flate2::Compression;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;

use super::docx::character_reference;
use super::slides::ReportInput;
use super::table::{unicode_width, TableData};
use super::{read_bounded_text_file, WorkspacePath, MAX_OFFICE_TEXT_FILE_BYTES};

/// Options controlling `.docx` generation metadata and optional title banner.
#[derive(Debug, Clone, Default)]
pub struct DocxWriteOptions {
    pub title: Option<String>,
    pub author: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColAlign {
    Left,
    Center,
    Right,
}

impl ColAlign {
    fn ooxml_jc(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

#[derive(Debug, Clone)]
#[allow(clippy::enum_variant_names)]
enum Block {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph(String),
    ListItem {
        level: usize,
        marker: String,
        text: String,
    },
    Quote(String),
    CodeBlock(String),
    HorizontalRule,
    Table {
        headers: Vec<String>,
        alignments: Vec<ColAlign>,
        rows: Vec<Vec<String>>,
    },
}

#[derive(Debug, Clone, Copy, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    code: bool,
    strike: bool,
}

#[derive(Debug, Clone)]
enum InlineToken {
    Text(String, InlineStyle),
    LineBreak,
    Tab,
}

pub struct DocxWriter;

impl DocxWriter {
    /// Render Markdown text into an in-memory `.docx` archive byte buffer.
    pub fn render_markdown_to_bytes(markdown: &str, options: &DocxWriteOptions) -> Result<Vec<u8>> {
        let blocks = parse_markdown_blocks(markdown);
        let document_xml = render_document_xml(&blocks, options.title.as_deref());
        let styles_xml = build_styles_xml();
        let title_meta = options
            .title
            .as_deref()
            .or_else(|| infer_first_heading(&blocks))
            .unwrap_or("Document");
        let author_meta = options
            .author
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Codex Native Office");
        let core_xml = build_core_props_xml(title_meta, author_meta);
        let app_xml = build_app_props_xml();

        let mut zip = SimpleZipWriter::new();
        zip.add_file("[Content_Types].xml", CONTENT_TYPES_XML.as_bytes())?;
        zip.add_file("_rels/.rels", ROOT_RELS_XML.as_bytes())?;
        zip.add_file("word/_rels/document.xml.rels", DOCUMENT_RELS_XML.as_bytes())?;
        zip.add_file("word/styles.xml", styles_xml.as_bytes())?;
        zip.add_file("word/document.xml", document_xml.as_bytes())?;
        zip.add_file("docProps/core.xml", core_xml.as_bytes())?;
        zip.add_file("docProps/app.xml", app_xml.as_bytes())?;
        Ok(zip.finish())
    }

    /// Render Markdown text and write the resulting `.docx` package to `output_path`.
    pub fn write_markdown_to_file(
        output_path: &Path,
        markdown: &str,
        options: &DocxWriteOptions,
    ) -> Result<usize> {
        ensure_docx_extension(output_path)?;
        let bytes = Self::render_markdown_to_bytes(markdown, options)?;
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).with_context(|| {
                    format!("Failed to create parent directory: {}", parent.display())
                })?;
            }
        }
        fs::write(output_path, &bytes)
            .with_context(|| format!("Failed to write DOCX file: {}", output_path.display()))?;
        Ok(bytes.len())
    }
}

pub(super) async fn execute_docx_write(
    workspace: &WorkspacePath,
    arguments: &Value,
) -> Result<String> {
    let raw_out = arguments
        .get("file_path")
        .and_then(|v| v.as_str())
        .or_else(|| arguments.get("output_path").and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing 'file_path' (target .docx path) for docx_write"))?
        .to_string();

    ensure_docx_extension(Path::new(&raw_out))?;
    let out_path = workspace.for_write(&raw_out)?;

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

    let delimiter_override = super::table_delimiter(arguments)?;

    tokio::task::spawn_blocking(move || {
        let markdown = resolve_markdown_payload(
            inline_content,
            source_path.as_deref(),
            report_input,
            delimiter_override,
        )?;
        if markdown.trim().is_empty() {
            bail!(
                "Document content is empty: provide non-empty 'content', 'source_path', or 'report'"
            );
        }
        let opts = DocxWriteOptions { title, author };
        let byte_len = DocxWriter::write_markdown_to_file(&out_path, &markdown, &opts)?;
        Ok(format!(
            "✅ Word document generated: {} ({} bytes)",
            raw_out, byte_len
        ))
    })
    .await
    .context("Office docx_write worker panicked")?
}

fn resolve_markdown_payload(
    inline_content: Option<String>,
    source_path: Option<&Path>,
    report_input: Option<ReportInput>,
    delimiter_override: char,
) -> Result<String> {
    if let Some(content) = inline_content {
        return Ok(content);
    }
    if let Some(report) = report_input {
        return report.render();
    }
    if let Some(src) = source_path {
        let raw = read_bounded_text_file(src, MAX_OFFICE_TEXT_FILE_BYTES)?;
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "csv" || ext == "tsv" {
            let delim = if ext == "tsv" && delimiter_override == ',' {
                '\t'
            } else {
                delimiter_override
            };
            let table = TableData::parse_csv(&raw, delim)?;
            return Ok(table.to_markdown());
        }
        return Ok(raw);
    }
    bail!(
        "Missing document content for docx_write: provide 'content' (Markdown), 'source_path', or 'report'"
    )
}

pub fn ensure_docx_extension(path: &Path) -> Result<()> {
    let is_docx = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("docx"));
    if !is_docx {
        bail!(
            "Target path '{}' for docx_write must end with '.docx' (use 'source_path' to read an input Markdown/CSV file)",
            path.display()
        );
    }
    Ok(())
}

fn infer_first_heading(blocks: &[Block]) -> Option<&str> {
    blocks.iter().find_map(|b| match b {
        Block::Heading { text, .. } if !text.trim().is_empty() => Some(text.trim()),
        _ => None,
    })
}

// ============================================================================
// 1. MARKDOWN BLOCK & TABLE PARSER
// ============================================================================

fn parse_markdown_blocks(markdown: &str) -> Vec<Block> {
    let normalized = markdown
        .strip_prefix('\u{feff}')
        .unwrap_or(markdown)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. Fenced code block (``` or ~~~)
        if let Some((fence_char, fence_len)) = detect_code_fence(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                let candidate = lines[i].trim();
                if is_closing_code_fence(candidate, fence_char, fence_len) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(Block::CodeBlock(code_lines.join("\n")));
            continue;
        }

        // 2. Markdown pipe table (header row + separator row)
        if i + 1 < lines.len()
            && trimmed.contains('|')
            && is_pipe_table_separator(lines[i + 1].trim())
        {
            let raw_headers = split_pipe_cells(trimmed);
            let mut alignments = parse_pipe_alignments(lines[i + 1].trim());
            i += 2;
            let mut raw_rows = Vec::new();
            while i < lines.len() {
                let row_trim = lines[i].trim();
                if row_trim.is_empty() || !row_trim.contains('|') {
                    break;
                }
                if detect_code_fence(row_trim).is_some() {
                    break;
                }
                raw_rows.push(split_pipe_cells(row_trim));
                i += 1;
            }
            let col_count = raw_headers
                .len()
                .max(alignments.len())
                .max(raw_rows.iter().map(Vec::len).max().unwrap_or(0))
                .max(1);
            let mut headers = raw_headers;
            headers.resize(col_count, String::new());
            alignments.resize(col_count, ColAlign::Left);
            let rows = raw_rows
                .into_iter()
                .map(|mut r| {
                    r.resize(col_count, String::new());
                    r
                })
                .collect();
            blocks.push(Block::Table {
                headers,
                alignments,
                rows,
            });
            continue;
        }

        // 3. ATX Heading (# .. ######)
        if let Some((level, heading_text)) = parse_atx_heading(trimmed) {
            blocks.push(Block::Heading {
                level,
                text: heading_text,
            });
            i += 1;
            continue;
        }

        // 4. Horizontal rule (---, ***, ___)
        if is_horizontal_rule(trimmed) {
            blocks.push(Block::HorizontalRule);
            i += 1;
            continue;
        }

        // 5. Blockquote (> ...)
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim();
                if let Some(rest) = qt.strip_prefix('>') {
                    quote_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(Block::Quote(quote_lines.join("\n")));
            continue;
        }

        // 6. Ordered / Unordered / Task List Item
        if let Some((level, marker, item_text)) = parse_list_item(line) {
            blocks.push(Block::ListItem {
                level,
                marker,
                text: item_text,
            });
            i += 1;
            continue;
        }

        // 7. Regular paragraph (collect until blank line or structural block start)
        let mut para_lines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next_raw = lines[i];
            let next_trim = next_raw.trim();
            if next_trim.is_empty()
                || detect_code_fence(next_trim).is_some()
                || parse_atx_heading(next_trim).is_some()
                || is_horizontal_rule(next_trim)
                || next_trim.starts_with('>')
                || parse_list_item(next_raw).is_some()
                || (i + 1 < lines.len()
                    && next_trim.contains('|')
                    && is_pipe_table_separator(lines[i + 1].trim()))
            {
                break;
            }
            para_lines.push(next_trim);
            i += 1;
        }
        blocks.push(Block::Paragraph(para_lines.join("\n")));
    }

    blocks
}

fn detect_code_fence(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count >= 3 {
        Some((first, count))
    } else {
        None
    }
}

fn is_closing_code_fence(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= min_len && trimmed[count * fence_char.len_utf8()..].trim().is_empty()
}

pub(super) fn parse_atx_heading(trimmed: &str) -> Option<(u8, String)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut content = rest.trim();
    // Strip optional trailing ATX closing hashes when preceded by whitespace (e.g. "## Title ##")
    let stripped_hashes = content.trim_end_matches('#');
    if stripped_hashes.len() < content.len()
        && (stripped_hashes.is_empty() || stripped_hashes.ends_with([' ', '\t']))
    {
        content = stripped_hashes.trim_end();
    }
    Some(((hashes as u8).min(4), content.to_string()))
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch == ' ' || ch == '\t' {
            continue;
        }
        if matches!(ch, '-' | '*' | '_') {
            if let Some(existing) = marker {
                if existing != ch {
                    return false;
                }
            } else {
                marker = Some(ch);
            }
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_list_item(line: &str) -> Option<(usize, String, String)> {
    let indent_spaces: usize = line
        .chars()
        .take_while(|&c| c == ' ' || c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let level = (indent_spaces / 2).min(4);
    let trimmed = line.trim_start();

    for prefix in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let body = rest.trim();
            if let Some(task) = body
                .strip_prefix("[ ] ")
                .or_else(|| body.strip_prefix("[] "))
            {
                return Some((level, "☐".to_string(), task.trim().to_string()));
            }
            if let Some(task) = body
                .strip_prefix("[x] ")
                .or_else(|| body.strip_prefix("[X] "))
            {
                return Some((level, "☑".to_string(), task.trim().to_string()));
            }
            let bullet = match level {
                0 => "•",
                1 => "◦",
                _ => "▪",
            };
            return Some((level, bullet.to_string(), body.to_string()));
        }
    }

    let digit_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=4).contains(&digit_len) {
        let after_digits = &trimmed[digit_len..];
        if let Some(rest) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
        {
            let marker = format!("{}.", &trimmed[..digit_len]);
            return Some((level, marker, rest.trim().to_string()));
        }
    }

    None
}

pub(super) fn is_pipe_table_separator(trimmed: &str) -> bool {
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return false;
    }
    let cells = split_raw_pipe_segments(trimmed);
    if cells.is_empty() {
        return false;
    }
    cells.iter().all(|c| {
        let t = c.trim();
        let inner = t.strip_prefix(':').unwrap_or(t);
        let inner = inner.strip_suffix(':').unwrap_or(inner);
        !inner.is_empty() && inner.chars().all(|ch| ch == '-')
    })
}

fn parse_pipe_alignments(trimmed: &str) -> Vec<ColAlign> {
    split_raw_pipe_segments(trimmed)
        .into_iter()
        .map(|cell| {
            let t = cell.trim();
            match (t.starts_with(':'), t.ends_with(':')) {
                (true, true) => ColAlign::Center,
                (false, true) => ColAlign::Right,
                _ => ColAlign::Left,
            }
        })
        .collect()
}

fn split_raw_pipe_segments(trimmed: &str) -> Vec<String> {
    let mut inner = trimmed;
    if let Some(s) = inner.strip_prefix('|') {
        inner = s;
    }
    let trailing_bs = inner.bytes().rev().take_while(|&b| b == b'\\').count();
    if trailing_bs % 2 == 0 {
        if let Some(s) = inner.strip_suffix('|') {
            inner = s;
        }
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if matches!(chars.peek(), Some('\\' | '|')) => {
                cur.push(chars.next().unwrap());
            }
            '|' => out.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    out.push(cur);
    out
}

pub(super) fn split_pipe_cells(trimmed: &str) -> Vec<String> {
    split_raw_pipe_segments(trimmed)
        .into_iter()
        .map(|raw| decode_cell_text(&raw))
        .collect()
}

fn decode_cell_text(cell: &str) -> String {
    let with_breaks = cell
        .trim()
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<BR>", "\n")
        .replace("<BR/>", "\n")
        .replace("<BR />", "\n");
    let mut remaining = with_breaks.as_str();
    let mut decoded = String::new();
    while let Some(ch) = remaining.chars().next() {
        if let Some((character, bytes)) = character_reference(remaining) {
            decoded.push(character);
            remaining = &remaining[bytes..];
        } else {
            decoded.push(ch);
            remaining = &remaining[ch.len_utf8()..];
        }
    }
    decoded
}

// ============================================================================
// 2. INLINE MARKDOWN TOKENIZER
// ============================================================================

fn tokenize_inline(input: &str, base_style: InlineStyle) -> Vec<InlineToken> {
    let normalized = input
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n");
    let mut out = Vec::new();
    tokenize_inline_inner(&normalized, base_style, &mut out);
    out
}

fn tokenize_inline_inner(text: &str, style: InlineStyle, out: &mut Vec<InlineToken>) {
    let mut buf = String::new();
    let mut pos = 0usize;
    let bytes = text.as_bytes();

    let flush = |buf: &mut String, out: &mut Vec<InlineToken>| {
        if !buf.is_empty() {
            out.push(InlineToken::Text(std::mem::take(buf), style));
        }
    };

    while pos < text.len() {
        let rest = &text[pos..];

        if rest.starts_with('\n') {
            flush(&mut buf, out);
            out.push(InlineToken::LineBreak);
            pos += 1;
            continue;
        }
        if rest.starts_with('\t') {
            flush(&mut buf, out);
            out.push(InlineToken::Tab);
            pos += 1;
            continue;
        }

        // Backslash escape for Markdown punctuation
        if rest.starts_with('\\') && rest.len() >= 2 {
            let next_ch = rest[1..].chars().next().unwrap();
            if matches!(
                next_ch,
                '\\' | '`' | '*' | '_' | '~' | '[' | ']' | '(' | ')' | '#' | '|'
            ) {
                buf.push(next_ch);
                pos += 1 + next_ch.len_utf8();
                continue;
            }
        }

        // Inline code span (`...`)
        if rest.starts_with('`') {
            let ticks = rest.bytes().take_while(|&b| b == b'`').count();
            let delimiter = &rest[..ticks];
            let after_open = &rest[ticks..];
            if let Some(close_rel) = after_open.find(delimiter) {
                flush(&mut buf, out);
                let code_content = &after_open[..close_rel];
                let mut code_style = style;
                code_style.code = true;
                for (idx, seg) in code_content.split('\n').enumerate() {
                    if idx > 0 {
                        out.push(InlineToken::LineBreak);
                    }
                    if !seg.is_empty() {
                        out.push(InlineToken::Text(seg.to_string(), code_style));
                    }
                }
                pos += ticks + close_rel + ticks;
                continue;
            }
        }

        // Bold + Italic (***...***)
        if let Some(after) = rest.strip_prefix("***") {
            if let Some(end) = after.find("***").filter(|&e| e > 0) {
                flush(&mut buf, out);
                let mut next_style = style;
                next_style.bold = true;
                next_style.italic = true;
                tokenize_inline_inner(&after[..end], next_style, out);
                pos += 3 + end + 3;
                continue;
            }
        }

        // Bold (**...** or __...__)
        for marker in ["**", "__"] {
            if let Some(after) = rest.strip_prefix(marker) {
                let boundary_ok =
                    marker == "**" || pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
                if boundary_ok {
                    if let Some(end) = after.find(marker).filter(|&e| e > 0) {
                        flush(&mut buf, out);
                        let mut next_style = style;
                        next_style.bold = true;
                        tokenize_inline_inner(&after[..end], next_style, out);
                        pos += 2 + end + 2;
                        // Jump to next loop iteration cleanly
                        buf.clear();
                        break;
                    }
                }
            }
        }
        if rest != &text[pos..] {
            continue;
        }

        // Strikethrough (~~...~~)
        if let Some(after) = rest.strip_prefix("~~") {
            if let Some(end) = after.find("~~").filter(|&e| e > 0) {
                flush(&mut buf, out);
                let mut next_style = style;
                next_style.strike = true;
                tokenize_inline_inner(&after[..end], next_style, out);
                pos += 2 + end + 2;
                continue;
            }
        }

        // Italic (*...*) — deliberately avoids mid-word snake_case underscores
        if let Some(after) = rest.strip_prefix('*') {
            if !after.starts_with(['*', ' ']) {
                if let Some(end) = after.find('*').filter(|&e| e > 0) {
                    flush(&mut buf, out);
                    let mut next_style = style;
                    next_style.italic = true;
                    tokenize_inline_inner(&after[..end], next_style, out);
                    pos += 1 + end + 1;
                    continue;
                }
            }
        }

        // Markdown link [label](url)
        if rest.starts_with('[') {
            if let Some((label, url, consumed)) = parse_markdown_link(rest) {
                flush(&mut buf, out);
                tokenize_inline_inner(label, style, out);
                let url_trim = url.trim();
                if !url_trim.is_empty() && !url_trim.starts_with('#') && url_trim != label.trim() {
                    out.push(InlineToken::Text(format!(" ({url_trim})"), style));
                }
                pos += consumed;
                continue;
            }
        }

        let ch = rest.chars().next().unwrap();
        buf.push(ch);
        pos += ch.len_utf8();
    }

    flush(&mut buf, out);
}

fn parse_markdown_link(s: &str) -> Option<(&str, &str, usize)> {
    let close_bracket = s.find("](")?;
    if close_bracket < 1 {
        return None;
    }
    let label = &s[1..close_bracket];
    if label.contains('\n') {
        return None;
    }
    let after_paren = &s[close_bracket + 2..];
    let close_paren = after_paren.find(')')?;
    let url = &after_paren[..close_paren];
    if url.contains('\n') {
        return None;
    }
    Some((label, url, close_bracket + 2 + close_paren + 1))
}

// ============================================================================
// 3. OOXML WORDPROCESSINGML RENDERER
// ============================================================================

fn render_document_xml(blocks: &[Block], explicit_title: Option<&str>) -> String {
    let mut body = String::with_capacity(8192);

    if let Some(title) = explicit_title.map(str::trim).filter(|t| !t.is_empty()) {
        let matches_leading_h1 = matches!(
            blocks.first(),
            Some(Block::Heading { level: 1, text }) if text.trim() == title
        );
        if !matches_leading_h1 {
            render_styled_paragraph(
                &mut body,
                Some("Title"),
                None,
                title,
                InlineStyle {
                    bold: true,
                    ..Default::default()
                },
            );
        }
    }

    if blocks.is_empty() && explicit_title.is_none() {
        body.push_str("<w:p/>");
    }

    for block in blocks {
        match block {
            Block::Heading { level, text } => {
                let style_id = match level {
                    1 => "Heading1",
                    2 => "Heading2",
                    3 => "Heading3",
                    _ => "Heading4",
                };
                render_styled_paragraph(
                    &mut body,
                    Some(style_id),
                    None,
                    text,
                    InlineStyle {
                        bold: true,
                        ..Default::default()
                    },
                );
            }
            Block::Paragraph(text) => {
                render_styled_paragraph(&mut body, None, None, text, InlineStyle::default());
            }
            Block::ListItem {
                level,
                marker,
                text,
            } => {
                let left_twips = 360 * (*level + 1);
                let extra_ppr = format!(
                    "<w:ind w:left=\"{left_twips}\" w:hanging=\"360\"/><w:spacing w:after=\"60\" w:line=\"276\" w:lineRule=\"auto\"/>"
                );
                body.push_str("<w:p><w:pPr>");
                body.push_str(&extra_ppr);
                body.push_str("</w:pPr>");
                append_text_run(
                    &mut body,
                    &format!("{marker} "),
                    InlineStyle {
                        bold: marker.ends_with('.'),
                        ..Default::default()
                    },
                );
                append_inline_runs(&mut body, text, InlineStyle::default());
                body.push_str("</w:p>");
            }
            Block::Quote(text) => {
                let extra_ppr = "<w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"12\" w:color=\"94A3B8\"/></w:pBdr>\
                    <w:ind w:left=\"360\"/><w:spacing w:before=\"80\" w:after=\"120\" w:line=\"276\" w:lineRule=\"auto\"/>";
                render_styled_paragraph(
                    &mut body,
                    Some("Quote"),
                    Some(extra_ppr),
                    text,
                    InlineStyle::default(),
                );
            }
            Block::CodeBlock(code) => {
                render_code_block(&mut body, code);
            }
            Block::HorizontalRule => {
                body.push_str(
                    "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"CBD5E1\"/></w:pBdr>\
                     <w:spacing w:before=\"120\" w:after=\"120\"/></w:pPr></w:p>",
                );
            }
            Block::Table {
                headers,
                alignments,
                rows,
            } => {
                render_table(&mut body, headers, alignments, rows);
            }
        }
    }

    // Standard A4 section properties (210mm x 297mm = 11906 x 16838 twips, 1-inch = 1440 twips margins)
    body.push_str(
        "<w:sectPr>\
           <w:pgSz w:w=\"11906\" w:h=\"16838\"/>\
           <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>\
         </w:sectPr>",
    );

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
                     xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
           <w:body>{body}</w:body>\
         </w:document>"
    )
}

fn render_styled_paragraph(
    out: &mut String,
    style_id: Option<&str>,
    extra_ppr: Option<&str>,
    text: &str,
    base_style: InlineStyle,
) {
    out.push_str("<w:p>");
    if style_id.is_some() || extra_ppr.is_some() {
        out.push_str("<w:pPr>");
        if let Some(sid) = style_id {
            out.push_str("<w:pStyle w:val=\"");
            out.push_str(sid);
            out.push_str("\"/>");
        }
        if let Some(extra) = extra_ppr {
            out.push_str(extra);
        }
        out.push_str("</w:pPr>");
    }
    append_inline_runs(out, text, base_style);
    out.push_str("</w:p>");
}

fn render_code_block(out: &mut String, code: &str) {
    out.push_str(
        "<w:p><w:pPr>\
           <w:pStyle w:val=\"CodeBlock\"/>\
           <w:pBdr>\
             <w:top w:val=\"single\" w:sz=\"4\" w:space=\"6\" w:color=\"E2E8F0\"/>\
             <w:left w:val=\"single\" w:sz=\"4\" w:space=\"8\" w:color=\"E2E8F0\"/>\
             <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"6\" w:color=\"E2E8F0\"/>\
             <w:right w:val=\"single\" w:sz=\"4\" w:space=\"8\" w:color=\"E2E8F0\"/>\
           </w:pBdr>\
           <w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F8FAFC\"/>\
           <w:spacing w:before=\"100\" w:after=\"140\" w:line=\"240\" w:lineRule=\"auto\"/>\
         </w:pPr>",
    );
    let code_style = InlineStyle {
        code: true,
        ..Default::default()
    };
    for (idx, line) in code.split('\n').enumerate() {
        if idx > 0 {
            out.push_str("<w:r><w:br/></w:r>");
        }
        if !line.is_empty() {
            append_code_line_run(out, line, code_style);
        }
    }
    out.push_str("</w:p>");
}

fn append_code_line_run(out: &mut String, line: &str, style: InlineStyle) {
    for (idx, seg) in line.split('\t').enumerate() {
        if idx > 0 {
            append_text_run(out, "    ", style);
        }
        if !seg.is_empty() {
            append_text_run(out, seg, style);
        }
    }
}

fn render_table(
    out: &mut String,
    headers: &[String],
    alignments: &[ColAlign],
    rows: &[Vec<String>],
) {
    let col_count = headers.len().max(1);
    let col_widths = compute_grid_column_twips(headers, rows, col_count);

    out.push_str(
        "<w:tbl>\
           <w:tblPr>\
             <w:tblW w:w=\"5000\" w:type=\"pct\"/>\
             <w:tblBorders>\
               <w:top w:val=\"single\" w:sz=\"6\" w:space=\"0\" w:color=\"94A3B8\"/>\
               <w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CBD5E1\"/>\
               <w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"0\" w:color=\"94A3B8\"/>\
               <w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CBD5E1\"/>\
               <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CBD5E1\"/>\
               <w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CBD5E1\"/>\
             </w:tblBorders>\
             <w:tblLayout w:type=\"autofit\"/>\
             <w:tblCellMar>\
               <w:top w:w=\"100\" w:type=\"dxa\"/>\
               <w:left w:w=\"140\" w:type=\"dxa\"/>\
               <w:bottom w:w=\"100\" w:type=\"dxa\"/>\
               <w:right w:w=\"140\" w:type=\"dxa\"/>\
             </w:tblCellMar>\
           </w:tblPr>\
           <w:tblGrid>",
    );

    for width in &col_widths {
        out.push_str(&format!("<w:gridCol w:w=\"{width}\"/>"));
    }
    out.push_str("</w:tblGrid>");

    // Header row (repeats across page breaks)
    render_table_row(out, headers, alignments, &col_widths, true, Some("F1F5F9"));

    // Data rows (subtle alternating shading for readability)
    for (row_idx, row) in rows.iter().enumerate() {
        let fill = if row_idx % 2 == 1 {
            Some("F8FAFC")
        } else {
            None
        };
        render_table_row(out, row, alignments, &col_widths, false, fill);
    }

    out.push_str("</w:tbl>");
    // Trailing spacer paragraph so consecutive tables do not fuse in Word
    out.push_str("<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"80\"/></w:pPr></w:p>");
}

fn compute_grid_column_twips(
    headers: &[String],
    rows: &[Vec<String>],
    col_count: usize,
) -> Vec<usize> {
    const PRINTABLE_WIDTH_TWIPS: usize = 9026; // A4 11906 - 2 * 1440 margins
    const MIN_COL_TWIPS: usize = 720;

    let mut weights = vec![4usize; col_count];
    for (i, h) in headers.iter().enumerate().take(col_count) {
        weights[i] = weights[i].max(unicode_width(h).clamp(4, 48));
    }
    for row in rows.iter().take(64) {
        for (i, cell) in row.iter().enumerate().take(col_count) {
            let longest_line = cell.lines().map(unicode_width).max().unwrap_or(0);
            weights[i] = weights[i].max(longest_line.clamp(4, 48));
        }
    }

    let total_weight: usize = weights.iter().sum::<usize>().max(1);
    let min_floor = MIN_COL_TWIPS.min(PRINTABLE_WIDTH_TWIPS / col_count.max(1));
    let mut widths: Vec<usize> = weights
        .iter()
        .map(|w| ((w * PRINTABLE_WIDTH_TWIPS) / total_weight).max(min_floor))
        .collect();

    let sum: usize = widths.iter().sum();
    if sum != PRINTABLE_WIDTH_TWIPS && !widths.is_empty() {
        if sum < PRINTABLE_WIDTH_TWIPS {
            if let Some(last) = widths.last_mut() {
                *last += PRINTABLE_WIDTH_TWIPS - sum;
            }
        } else {
            let scale = PRINTABLE_WIDTH_TWIPS as f64 / sum as f64;
            for w in &mut widths {
                *w = ((*w as f64) * scale).round().max(360.0) as usize;
            }
        }
    }
    widths
}

fn render_table_row(
    out: &mut String,
    cells: &[String],
    alignments: &[ColAlign],
    col_widths: &[usize],
    is_header: bool,
    fill_hex: Option<&str>,
) {
    out.push_str("<w:tr><w:trPr><w:cantSplit/>");
    if is_header {
        out.push_str("<w:tblHeader/>");
    }
    out.push_str("</w:trPr>");

    for (idx, &col_w) in col_widths.iter().enumerate() {
        let cell_text = cells.get(idx).map(String::as_str).unwrap_or("");
        let align = alignments.get(idx).copied().unwrap_or(ColAlign::Left);

        out.push_str("<w:tc><w:tcPr>");
        out.push_str(&format!("<w:tcW w:w=\"{col_w}\" w:type=\"dxa\"/>"));
        out.push_str("<w:vAlign w:val=\"center\"/>");
        if let Some(fill) = fill_hex {
            out.push_str(&format!(
                "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{fill}\"/>"
            ));
        }
        out.push_str("</w:tcPr><w:p><w:pPr>");
        out.push_str(&format!("<w:jc w:val=\"{}\"/>", align.ooxml_jc()));
        out.push_str(
            "<w:spacing w:before=\"20\" w:after=\"20\" w:line=\"252\" w:lineRule=\"auto\"/>",
        );
        out.push_str("</w:pPr>");
        append_inline_runs(
            out,
            cell_text,
            InlineStyle {
                bold: is_header,
                ..Default::default()
            },
        );
        out.push_str("</w:p></w:tc>");
    }

    out.push_str("</w:tr>");
}

fn append_inline_runs(out: &mut String, text: &str, base_style: InlineStyle) {
    let tokens = tokenize_inline(text, base_style);
    for token in tokens {
        match token {
            InlineToken::Text(content, style) => append_text_run(out, &content, style),
            InlineToken::LineBreak => out.push_str("<w:r><w:br/></w:r>"),
            InlineToken::Tab => out.push_str("<w:r><w:tab/></w:r>"),
        }
    }
}

fn append_text_run(out: &mut String, raw: &str, style: InlineStyle) {
    if raw.is_empty() {
        return;
    }
    out.push_str("<w:r>");
    if style.bold || style.italic || style.code || style.strike {
        out.push_str("<w:rPr>");
        if style.code {
            out.push_str(
                "<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:eastAsia=\"Microsoft YaHei\" w:cs=\"Consolas\"/>",
            );
        }
        if style.bold {
            out.push_str("<w:b/><w:bCs/>");
        }
        if style.italic {
            out.push_str("<w:i/><w:iCs/>");
        }
        if style.strike {
            out.push_str("<w:strike/>");
        }
        if style.code {
            out.push_str(
                "<w:color w:val=\"0F172A\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/>\
                 <w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F1F5F9\"/>",
            );
        }
        out.push_str("</w:rPr>");
    }
    let preserve_space = raw.starts_with(' ') || raw.ends_with(' ') || raw.contains("  ");
    if preserve_space {
        out.push_str("<w:t xml:space=\"preserve\">");
    } else {
        out.push_str("<w:t>");
    }
    escape_xml_into(out, raw);
    out.push_str("</w:t></w:r>");
}

pub(super) fn escape_xml_into(out: &mut String, raw: &str) {
    for ch in raw.chars() {
        let code = ch as u32;
        // Filter out illegal XML 1.0 control characters so arbitrary OCR output cannot corrupt Word XML.
        if !matches!(code, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
        {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}

// ============================================================================
// 4. STATIC OOXML PACKAGE PARTS
// ============================================================================

const CONTENT_TYPES_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
  <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
  <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
  <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
  <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
  <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
  <Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\
</Types>";

const ROOT_RELS_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
  <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
  <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
</Relationships>";

const DOCUMENT_RELS_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
</Relationships>";

fn build_styles_xml() -> &'static str {
    "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
  <w:docDefaults>\
    <w:rPrDefault>\
      <w:rPr>\
        <w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Microsoft YaHei\" w:cs=\"Calibri\"/>\
        <w:color w:val=\"1F2328\"/>\
        <w:sz w:val=\"22\"/>\
        <w:szCs w:val=\"22\"/>\
        <w:lang w:val=\"en-US\" w:eastAsia=\"zh-CN\"/>\
      </w:rPr>\
    </w:rPrDefault>\
    <w:pPrDefault>\
      <w:pPr>\
        <w:spacing w:after=\"120\" w:line=\"276\" w:lineRule=\"auto\"/>\
      </w:pPr>\
    </w:pPrDefault>\
  </w:docDefaults>\
  <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\">\
    <w:name w:val=\"Normal\"/>\
    <w:qFormat/>\
  </w:style>\
  <w:style w:type=\"paragraph\" w:styleId=\"Title\">\
    <w:name w:val=\"Title\"/>\
    <w:basedOn w:val=\"Normal\"/>\
    <w:next w:val=\"Normal\"/>\
    <w:qFormat/>\
    <w:pPr>\
      <w:keepNext/>\
      <w:spacing w:before=\"80\" w:after=\"220\" w:line=\"288\" w:lineRule=\"auto\"/>\
    </w:pPr>\
    <w:rPr>\
      <w:b/><w:bCs/>\
      <w:color w:val=\"0F172A\"/>\
      <w:sz w:val=\"40\"/><w:szCs w:val=\"40\"/>\
    </w:rPr>\
  </w:style>\
  <w:style w:type=\"paragraph\" w:styleId=\"Heading1\">\
    <w:name w:val=\"heading 1\"/>\
    <w:basedOn w:val=\"Normal\"/>\
    <w:next w:val=\"Normal\"/>\
    <w:qFormat/>\
    <w:pPr>\
      <w:keepNext/>\
      <w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"4\" w:color=\"CBD5E1\"/></w:pBdr>\
      <w:spacing w:before=\"280\" w:after=\"140\" w:line=\"288\" w:lineRule=\"auto\"/>\
      <w:outlineLvl w:val=\"0\"/>\
    </w:pPr>\
    <w:rPr>\
      <w:b/><w:bCs/>\
      <w:color w:val=\"0F172A\"/>\
      <w:sz w:val=\"32\"/><w:szCs w:val=\"32\"/>\
    </w:rPr>\
  </w:style>\
  <w:style w:type=\"paragraph\" w:styleId=\"Heading2\">\
    <w:name w:val=\"heading 2\"/>\
    <w:basedOn w:val=\"Normal\"/>\
    <w:next w:val=\"Normal\"/>\
    <w:qFormat/>\
    <w:pPr>\
      <w:keepNext/>\
      <w:spacing w:before=\"220\" w:after=\"100\" w:line=\"276\" w:lineRule=\"auto\"/>\
      <w:outlineLvl w:val=\"1\"/>\
    </w:pPr>\
    <w:rPr>\
      <w:b/><w:bCs/>\
      <w:color w:val=\"1E293B\"/>\
      <w:sz w:val=\"27\"/><w:szCs w:val=\"27\"/>\
    </w:rPr>\
  </w:style>\
  <w:style w:type=\"paragraph\" w:styleId=\"Heading3\">\
    <w:name w:val=\"heading 3\"/>\
    <w:basedOn w:val=\"Normal\"/>\
    <w:next w:val=\"Normal\"/>\
    <w:qFormat/>\
    <w:pPr>\
      <w:keepNext/>\
      <w:spacing w:before=\"160\" w:after=\"80\" w:line=\"276\" w:lineRule=\"auto\"/>\
      <w:outlineLvl w:val=\"2\"/>\
    </w:pPr>\
    <w:rPr>\
      <w:b/><w:bCs/>\
      <w:color w:val=\"334155\"/>\
      <w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/>\
    </w:rPr>\
  </w:style>\
  <w:style w:type=\"paragraph\" w:styleId=\"Heading4\">\
    <w:name w:val=\"heading 4\"/>\
    <w:basedOn w:val=\"Normal\"/>\
    <w:next w:val=\"Normal\"/>\
    <w:qFormat/>\
    <w:pPr>\
      <w:keepNext/>\
      <w:spacing w:before=\"120\" w:after=\"60\" w:line=\"276\" w:lineRule=\"auto\"/>\
      <w:outlineLvl w:val=\"3\"/>\
    </w:pPr>\
    <w:rPr>\
      <w:b/><w:bCs/>\
      <w:color w:val=\"475569\"/>\
      <w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/>\
    </w:rPr>\
  </w:style>\
  <w:style w:type=\"paragraph\" w:styleId=\"Quote\">\
    <w:name w:val=\"Quote\"/>\
    <w:basedOn w:val=\"Normal\"/>\
    <w:rPr><w:color w:val=\"475569\"/></w:rPr>\
  </w:style>\
  <w:style w:type=\"paragraph\" w:styleId=\"CodeBlock\">\
    <w:name w:val=\"Code Block\"/>\
    <w:basedOn w:val=\"Normal\"/>\
    <w:rPr>\
      <w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:eastAsia=\"Microsoft YaHei\" w:cs=\"Consolas\"/>\
      <w:sz w:val=\"19\"/><w:szCs w:val=\"19\"/>\
    </w:rPr>\
  </w:style>\
</w:styles>"
}

pub(super) fn build_core_props_xml(title: &str, author: &str) -> String {
    let mut escaped_title = String::new();
    escape_xml_into(&mut escaped_title, title);
    let mut escaped_author = String::new();
    escape_xml_into(&mut escaped_author, author);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
                            xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
                            xmlns:dcterms=\"http://purl.org/dc/terms/\" \
                            xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
           <dc:title>{escaped_title}</dc:title>\
           <dc:creator>{escaped_author}</dc:creator>\
           <cp:lastModifiedBy>{escaped_author}</cp:lastModifiedBy>\
         </cp:coreProperties>"
    )
}

pub(super) fn build_app_props_xml() -> &'static str {
    "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\">\
  <Application>Codex Native Office</Application>\
</Properties>"
}

// ============================================================================
// 5. PURE-RUST PKZIP + CRC32 + DEFLATE ARCHIVE WRITER
// ============================================================================

struct ZipCentralEntry {
    name: String,
    crc32: u32,
    comp_size: u32,
    uncomp_size: u32,
    local_header_offset: u32,
}

pub(super) struct SimpleZipWriter {
    buf: Vec<u8>,
    entries: Vec<ZipCentralEntry>,
}

impl SimpleZipWriter {
    pub(super) fn new() -> Self {
        Self {
            buf: Vec::with_capacity(16 * 1024),
            entries: Vec::with_capacity(8),
        }
    }

    pub(super) fn add_file(&mut self, name: &str, raw_bytes: &[u8]) -> Result<()> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(raw_bytes)?;
        let comp_bytes = encoder.finish()?;

        let crc = crc32_ieee(raw_bytes);
        let comp_size =
            u32::try_from(comp_bytes.len()).context("ZIP entry compressed size > 4GiB")?;
        let uncomp_size =
            u32::try_from(raw_bytes.len()).context("ZIP entry uncompressed size > 4GiB")?;
        let local_header_offset =
            u32::try_from(self.buf.len()).context("ZIP archive offset > 4GiB")?;
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).context("ZIP entry name too long")?;

        // Valid MS-DOS date (2026-01-01 00:00:00) so strict archive utilities never reject zero dates.
        const DOS_TIME: u16 = 0x0000;
        const DOS_DATE: u16 = ((2026 - 1980) << 9) | (1 << 5) | 1;
        const UTF8_FLAG: u16 = 0x0800;

        // Local File Header (PK\x03\x04)
        self.buf.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
        self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
        self.buf.extend_from_slice(&UTF8_FLAG.to_le_bytes());
        self.buf.extend_from_slice(&8u16.to_le_bytes()); // method 8 = Deflate
        self.buf.extend_from_slice(&DOS_TIME.to_le_bytes());
        self.buf.extend_from_slice(&DOS_DATE.to_le_bytes());
        self.buf.extend_from_slice(&crc.to_le_bytes());
        self.buf.extend_from_slice(&comp_size.to_le_bytes());
        self.buf.extend_from_slice(&uncomp_size.to_le_bytes());
        self.buf.extend_from_slice(&name_len.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
        self.buf.extend_from_slice(name_bytes);
        self.buf.extend_from_slice(&comp_bytes);

        self.entries.push(ZipCentralEntry {
            name: name.to_string(),
            crc32: crc,
            comp_size,
            uncomp_size,
            local_header_offset,
        });
        Ok(())
    }

    pub(super) fn finish(mut self) -> Vec<u8> {
        const DOS_TIME: u16 = 0x0000;
        const DOS_DATE: u16 = ((2026 - 1980) << 9) | (1 << 5) | 1;
        const UTF8_FLAG: u16 = 0x0800;

        let cd_offset = self.buf.len() as u32;
        for entry in &self.entries {
            let name_bytes = entry.name.as_bytes();
            let name_len = name_bytes.len() as u16;
            // Central Directory File Header (PK\x01\x02)
            self.buf.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version made by
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
            self.buf.extend_from_slice(&UTF8_FLAG.to_le_bytes());
            self.buf.extend_from_slice(&8u16.to_le_bytes()); // method 8 = Deflate
            self.buf.extend_from_slice(&DOS_TIME.to_le_bytes());
            self.buf.extend_from_slice(&DOS_DATE.to_le_bytes());
            self.buf.extend_from_slice(&entry.crc32.to_le_bytes());
            self.buf.extend_from_slice(&entry.comp_size.to_le_bytes());
            self.buf.extend_from_slice(&entry.uncomp_size.to_le_bytes());
            self.buf.extend_from_slice(&name_len.to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            self.buf.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            self.buf
                .extend_from_slice(&entry.local_header_offset.to_le_bytes());
            self.buf.extend_from_slice(name_bytes);
        }
        let cd_size = (self.buf.len() as u32) - cd_offset;
        let entry_count = self.entries.len() as u16;

        // End of Central Directory Record (PK\x05\x06)
        self.buf.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
        self.buf.extend_from_slice(&entry_count.to_le_bytes());
        self.buf.extend_from_slice(&entry_count.to_le_bytes());
        self.buf.extend_from_slice(&cd_size.to_le_bytes());
        self.buf.extend_from_slice(&cd_offset.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

        self.buf
    }
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::office::DocxReader;

    #[test]
    fn crc32_matches_standard_check_value() {
        // IEEE 802.3 standard check value for "123456789" is 0xCBF43926
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn renders_headings_lists_quotes_code_and_bordered_tables_and_roundtrips() {
        let md = "\
# 电子元器件委托单识别结果

委托单位：**芯谷半导体检测中心**
样品批次：`LOT-2026-1215_rev_b`（含特殊符号 R&D <10Ω ±5%）

## 一、检测项目清单

- [x] 外观与丝印核验
- [ ] X-Ray 内部键合线检查
1. 首件抽检
2. 全温区老化

> 备注：请按 ECMA-376 标准归档留存。

| 序号 | 器件型号 | 封装规格 | 数量 | 状态 |
| :---: | :--- | :--- | ---: | :---: |
| 1 | `STM32F407VGT6` | LQFP-100 | 120 | **合格** |
| 2 | TPS5430DDAR | SOP-8<br>带散热焊盘 | 45 | 待复检 |

```json
{\"lot\": \"LOT-2026-1215\", \"pass\": true}
```
";

        let bytes = DocxWriter::render_markdown_to_bytes(
            md,
            &DocxWriteOptions {
                title: Some("电子元器件委托单识别结果".into()),
                author: Some("Codex Native".into()),
            },
        )
        .unwrap();

        // Verify required OOXML parts exist in generated ZIP
        for entry in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/_rels/document.xml.rels",
            "word/styles.xml",
            "word/document.xml",
            "docProps/core.xml",
            "docProps/app.xml",
        ] {
            assert!(
                DocxReader::extract_zip_entry(&bytes, entry).is_some(),
                "missing ZIP entry: {entry}"
            );
        }

        let doc_xml =
            String::from_utf8(DocxReader::extract_zip_entry(&bytes, "word/document.xml").unwrap())
                .unwrap();
        // Verify Heading styles, table borders, header repeat, bold runs, and snake_case preservation
        assert!(doc_xml.contains("w:val=\"Heading1\""));
        assert!(doc_xml.contains("w:val=\"Heading2\""));
        assert!(doc_xml.contains("<w:tblBorders>"));
        assert!(doc_xml.contains("<w:tblHeader/>"));
        assert!(doc_xml.contains("<w:b/>"));
        assert!(doc_xml.contains("LOT-2026-1215_rev_b"));
        // Leading title matches H1, so it must not be duplicated twice
        assert_eq!(doc_xml.matches("电子元器件委托单识别结果").count(), 1);

        // Round-trip extraction via DocxReader
        let extracted = DocxReader::extract_text_from_bytes(&bytes).unwrap();
        assert!(extracted.contains("电子元器件委托单识别结果"));
        assert!(extracted.contains("芯谷半导体检测中心"));
        assert!(extracted.contains("R&D <10Ω ±5%"));
        assert!(extracted.contains("☑ 外观与丝印核验"));
        assert!(extracted.contains("☐ X-Ray 内部键合线检查"));
        assert!(extracted.contains("| 1 | STM32F407VGT6 | LQFP-100 | 120 | 合格 |"));
        assert!(extracted.contains("SOP-8 带散热焊盘"));
    }

    #[test]
    fn normalizes_ragged_table_rows_and_strips_illegal_xml_control_chars() {
        let md = "\
| A | B | C |
| - | - |
| cell\u{0000}\u{0007}1 | cell2 |
| r1 | r2 | r3 | r4 |
";
        let bytes = DocxWriter::render_markdown_to_bytes(md, &DocxWriteOptions::default()).unwrap();
        let doc_xml =
            String::from_utf8(DocxReader::extract_zip_entry(&bytes, "word/document.xml").unwrap())
                .unwrap();
        assert!(!doc_xml.contains('\u{0000}'));
        assert!(!doc_xml.contains('\u{0007}'));
        // Widest row has 4 cells, so tblGrid must have 4 gridCol entries and every row 4 w:tc cells
        assert_eq!(doc_xml.matches("<w:gridCol ").count(), 4);
        assert_eq!(doc_xml.matches("<w:tr>").count(), 3);
        assert_eq!(doc_xml.matches("<w:tc>").count(), 12);
    }

    #[test]
    fn rejects_non_docx_target_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("notes.md");
        let err = DocxWriter::write_markdown_to_file(&bad, "# Hello", &DocxWriteOptions::default())
            .unwrap_err();
        assert!(format!("{err:#}").contains(".docx"));
        assert!(!bad.exists());
    }
}
