use anyhow::{bail, Context, Result};
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

pub(super) const MAX_PDF_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PDF_STREAM_DECOMPRESSED_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOTAL_FLATE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PdfPreview {
    pub page_count: Option<usize>,
    pub file_size_bytes: u64,
    pub text: String,
    pub method: String,
    pub truncated: bool,
}

fn estimate_pdf_page_count(bytes: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(bytes);
    let mut count = 0usize;
    let mut idx = 0usize;
    while let Some(pos) = text[idx..].find("/Type") {
        let after = &text[idx + pos + 5..];
        let trimmed = after.trim_start();
        if let Some(rest) = trimmed.strip_prefix("/Page") {
            let next_is_pages = rest.starts_with('s');
            let next_is_boundary = rest
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric());
            if !next_is_pages && next_is_boundary {
                count += 1;
            }
        }
        idx += pos + 5;
    }
    (count > 0).then_some(count)
}

fn decode_pdf_literal(raw: &[u8]) -> String {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'\\' && i + 1 < raw.len() {
            match raw[i + 1] {
                b'n' => {
                    out.push(b'\n');
                    i += 2;
                    continue;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 2;
                    continue;
                }
                b't' => {
                    out.push(b'\t');
                    i += 2;
                    continue;
                }
                b'(' | b')' | b'\\' => {
                    out.push(raw[i + 1]);
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn push_tracked_char(out: &mut String, char_count: &mut usize, ch: char) {
    out.push(ch);
    *char_count += 1;
}

fn push_tracked_str(out: &mut String, char_count: &mut usize, s: &str) {
    out.push_str(s);
    *char_count += s.chars().count();
}

fn extract_text_operators(
    content: &[u8],
    out: &mut String,
    char_count: &mut usize,
    max_chars: usize,
) {
    let mut i = 0;
    while i < content.len() && *char_count < max_chars {
        if content[i] == b'(' {
            let start = i + 1;
            let mut j = start;
            let mut depth = 1usize;
            while j < content.len() && depth > 0 {
                if content[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if content[j] == b'(' {
                    depth += 1;
                } else if content[j] == b')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if depth == 0 && j > start {
                let decoded = decode_pdf_literal(&content[start..j]);
                let cleaned = decoded.trim();
                if !cleaned.is_empty()
                    && cleaned
                        .chars()
                        .all(|c| !c.is_control() || c == '\n' || c == '\t')
                {
                    if !out.is_empty() && !out.ends_with('\n') && !out.ends_with(' ') {
                        push_tracked_char(out, char_count, ' ');
                    }
                    push_tracked_str(out, char_count, cleaned);
                }
            }
            i = j + 1;
        } else {
            if out.ends_with(' ')
                && i + 1 < content.len()
                && ((content[i] == b'T' && (content[i + 1] == b'd' || content[i + 1] == b'D'))
                    || (content[i] == b'T' && content[i + 1] == b'*'))
                && !out.ends_with('\n')
            {
                push_tracked_char(out, char_count, '\n');
            }
            i += 1;
        }
    }
}

fn extract_pdf_text_pure_rust(bytes: &[u8], max_chars: usize) -> String {
    let mut out = String::new();
    let mut char_count = 0usize;
    let mut total_decompressed = 0usize;
    let mut pos = 0usize;
    let stream_tag = b"stream";
    let end_tag = b"endstream";

    while pos < bytes.len() && char_count < max_chars {
        let Some(rel) = bytes[pos..]
            .windows(stream_tag.len())
            .position(|w| w == stream_tag)
        else {
            break;
        };
        let mut data_start = pos + rel + stream_tag.len();
        if bytes.get(data_start) == Some(&b'\r') {
            data_start += 1;
        }
        if bytes.get(data_start) == Some(&b'\n') {
            data_start += 1;
        }
        let Some(end_rel) = bytes[data_start..]
            .windows(end_tag.len())
            .position(|w| w == end_tag)
        else {
            break;
        };
        let stream_slice = &bytes[data_start..data_start + end_rel];
        let remaining_budget = MAX_TOTAL_FLATE_BYTES.saturating_sub(total_decompressed);
        let stream_cap = MAX_PDF_STREAM_DECOMPRESSED_BYTES.min(remaining_budget);
        let mut decompressed = Vec::new();
        let flate_ok = if stream_cap > 0 {
            let z = ZlibDecoder::new(Cursor::new(stream_slice));
            z.take(stream_cap as u64 + 1)
                .read_to_end(&mut decompressed)
                .is_ok()
        } else {
            false
        };
        if flate_ok && !decompressed.is_empty() && decompressed.len() <= stream_cap {
            total_decompressed = total_decompressed.saturating_add(decompressed.len());
            extract_text_operators(&decompressed, &mut out, &mut char_count, max_chars);
        } else if decompressed.is_empty() {
            extract_text_operators(stream_slice, &mut out, &mut char_count, max_chars);
        } else {
            total_decompressed = total_decompressed.saturating_add(decompressed.len());
        }
        if !out.is_empty() && !out.ends_with('\n') {
            push_tracked_char(&mut out, &mut char_count, '\n');
        }
        pos = data_start + end_rel + end_tag.len();
    }

    if out.trim().is_empty() {
        extract_text_operators(bytes, &mut out, &mut char_count, max_chars);
    }
    out.trim().to_string()
}

fn clamp_chars(raw: String, max_chars: usize) -> (String, bool) {
    let cap = max_chars.max(200);
    if raw.chars().count() > cap {
        let clamped: String = raw.chars().take(cap).collect();
        (clamped, true)
    } else {
        (raw, false)
    }
}

fn run_pdftotext_with_timeout(path: &Path, timeout: Duration, max_bytes: usize) -> Option<String> {
    let mut pdf_cmd = std::process::Command::new("pdftotext");
    cnx_protocol::process::hide_std_console_window(&mut pdf_cmd);
    let mut child = pdf_cmd
        .args(["-enc", "UTF-8", "-layout", "--"])
        .arg(path)
        .arg("-")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::with_capacity(max_bytes.min(64 * 1024));
        let mut chunk = [0u8; 8192];
        while let Ok(n) = stdout.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if buf.len() < max_bytes {
                let keep = n.min(max_bytes - buf.len());
                buf.extend_from_slice(&chunk[..keep]);
            }
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let bytes = reader.join().ok()?;
    let status = status?;
    if !status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&bytes).trim().to_string();
    (!txt.is_empty()).then_some(txt)
}

/// Extracts a safe local preview (page count + text) from a PDF file using `pdftotext` when available
/// and a pure-Rust content/FlateDecode fallback otherwise.
pub fn extract_pdf_preview(path: &Path, max_chars: usize) -> Result<PdfPreview> {
    let mut file =
        File::open(path).with_context(|| format!("PDF file is unavailable: {}", path.display()))?;
    let meta = file
        .metadata()
        .with_context(|| format!("PDF file is unavailable: {}", path.display()))?;
    let file_size_bytes = meta.len();
    if file_size_bytes > MAX_PDF_FILE_BYTES {
        bail!("PDF file exceeds 32 MiB limit: {}", path.display());
    }
    let mut bytes = Vec::with_capacity((file_size_bytes as usize).min(256 * 1024));
    (&mut file)
        .take(MAX_PDF_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("Failed to read PDF file: {}", path.display()))?;
    if bytes.len() as u64 > MAX_PDF_FILE_BYTES {
        bail!("PDF file exceeds 32 MiB limit: {}", path.display());
    }

    let header_slice = &bytes[..bytes.len().min(1024)];
    if !header_slice.windows(5).any(|w| w == b"%PDF-") {
        bail!("File is not a valid PDF document: {}", path.display());
    }

    let page_count = estimate_pdf_page_count(&bytes);

    if let Some(txt) = run_pdftotext_with_timeout(
        path,
        Duration::from_secs(10),
        MAX_PDF_STREAM_DECOMPRESSED_BYTES,
    ) {
        let (text, truncated) = clamp_chars(txt, max_chars);
        return Ok(PdfPreview {
            page_count,
            file_size_bytes,
            text,
            method: "pdftotext".into(),
            truncated,
        });
    }

    let fallback = extract_pdf_text_pure_rust(&bytes, max_chars.saturating_add(16));
    if fallback.trim().chars().count() < 16 {
        if let Ok(ocr) = crate::tools::ocr::ocr_pdf_file(path, max_chars) {
            if !ocr.text.trim().is_empty() {
                let (text, truncated) = clamp_chars(ocr.text, max_chars);
                return Ok(PdfPreview {
                    page_count,
                    file_size_bytes,
                    text,
                    method: format!("ocr:{}", ocr.backend),
                    truncated,
                });
            }
        }
    }
    let (text, truncated) = clamp_chars(fallback, max_chars);
    Ok(PdfPreview {
        page_count,
        file_size_bytes,
        text,
        method: "rust-fallback".into(),
        truncated,
    })
}
