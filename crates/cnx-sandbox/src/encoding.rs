//! Process output byte decoding with UTF-8 fast path, Windows ANSI/OEM codepage
//! fallback (GBK/GB18030, Big5, Shift_JIS, EUC-KR, Windows-1252), UTF-16 BOM support,
//! and multi-byte chunk-boundary buffering for live streaming.

use encoding_rs::{Encoding, BIG5, EUC_KR, GB18030, SHIFT_JIS, UTF_16BE, UTF_16LE, WINDOWS_1252};

#[cfg(target_os = "windows")]
fn windows_console_codepage() -> Option<u32> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetOEMCP() -> u32;
        fn GetACP() -> u32;
    }
    let oem = unsafe { GetOEMCP() };
    if oem != 0 && oem != 65001 {
        return Some(oem);
    }
    let acp = unsafe { GetACP() };
    if acp != 0 && acp != 65001 {
        return Some(acp);
    }
    None
}

fn map_codepage_to_encoding(cp: u32) -> &'static Encoding {
    match cp {
        936 | 54936 => GB18030,
        950 => BIG5,
        932 => SHIFT_JIS,
        949 => EUC_KR,
        1252 => WINDOWS_1252,
        _ => GB18030,
    }
}

fn platform_legacy_encoding() -> &'static Encoding {
    #[cfg(target_os = "windows")]
    {
        if let Some(cp) = windows_console_codepage() {
            return map_codepage_to_encoding(cp);
        }
        return GB18030;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = map_codepage_to_encoding;
        GB18030
    }
}

fn replacement_count(text: &str) -> usize {
    text.chars().filter(|&ch| ch == '\u{FFFD}').count()
}

fn decode_line_with_fallback(line: &[u8], out: &mut String) {
    if let Ok(utf8) = std::str::from_utf8(line) {
        out.push_str(utf8);
        return;
    }

    let mut best = String::from_utf8_lossy(line);
    let mut best_repl = replacement_count(&best);

    let primary = platform_legacy_encoding();
    let candidates: [&'static Encoding; 2] = [primary, GB18030];
    for (idx, enc) in candidates.iter().enumerate() {
        if idx > 0 && std::ptr::eq(*enc, primary) {
            continue;
        }
        let (decoded, _, _) = enc.decode(line);
        let repl = replacement_count(&decoded);
        if repl < best_repl {
            best_repl = repl;
            best = decoded;
        }
    }

    out.push_str(&best);
}

/// Decodes raw process stdout/stderr bytes into a `String`.
///
/// Handles UTF-16LE/BE BOMs, UTF-8 BOM, valid UTF-8 fast path, and line-by-line
/// hybrid UTF-8 / legacy codepage (CP936/GBK/GB18030) decoding so mixed-encoding
/// Windows console output does not produce garbled replacement characters.
pub fn decode_process_output(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }

    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (decoded, _, _) = UTF_16LE.decode(&bytes[2..]);
        return decoded.into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (decoded, _, _) = UTF_16BE.decode(&bytes[2..]);
        return decoded.into_owned();
    }

    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(utf8) = std::str::from_utf8(slice) {
        return utf8.to_owned();
    }

    let mut out = String::with_capacity(slice.len());
    for line in slice.split_inclusive(|&b| b == b'\n') {
        decode_line_with_fallback(line, &mut out);
    }
    out
}

/// Buffered streaming decoder that preserves incomplete multi-byte UTF-8 or
/// GBK/GB18030 character sequences across read chunk boundaries.
#[derive(Debug, Default)]
pub struct StreamingOutputDecoder {
    pending: Vec<u8>,
}

impl StreamingOutputDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a raw byte chunk and returns any safely decodable prefix.
    pub fn push(&mut self, chunk: &[u8]) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        self.pending.extend_from_slice(chunk);

        if let Some(last_nl) = self.pending.iter().rposition(|&b| b == b'\n') {
            let cut = last_nl + 1;
            let decoded = decode_process_output(&self.pending[..cut]);
            self.pending.drain(..cut);
            return decoded;
        }

        if self.pending.len() >= 256 {
            let cut = safe_prefix_cut(&self.pending);
            if cut > 0 {
                let decoded = decode_process_output(&self.pending[..cut]);
                self.pending.drain(..cut);
                return decoded;
            }
        }

        String::new()
    }

    /// Flushes and decodes any remaining buffered bytes at EOF.
    pub fn finish(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let bytes = std::mem::take(&mut self.pending);
        decode_process_output(&bytes)
    }
}

fn safe_prefix_cut(buf: &[u8]) -> usize {
    let len = buf.len();
    if len == 0 {
        return 0;
    }

    // Hold back up to 3 trailing bytes if they are part of an incomplete UTF-8 char.
    for back in 1..=len.min(3) {
        let idx = len - back;
        let b = buf[idx];
        if b < 0x80 {
            break;
        }
        // Check if buf[idx..] starts a multi-byte UTF-8 sequence that needs more bytes.
        let expected_len = if b & 0b1110_0000 == 0b1100_0000 {
            Some(2)
        } else if b & 0b1111_0000 == 0b1110_0000 {
            Some(3)
        } else if b & 0b1111_1000 == 0b1111_0000 {
            Some(4)
        } else {
            None
        };
        if let Some(needed) = expected_len {
            if back < needed {
                return idx;
            }
            break;
        }
    }

    // Also avoid splitting a trailing 2-byte GBK/GB18030 character when the very
    // last byte is a high lead byte (>= 0x81) and the buffer isn't already valid UTF-8.
    if std::str::from_utf8(buf).is_err() && *buf.last().unwrap_or(&0) >= 0x81 {
        // Walk backwards over contiguous high bytes (>= 0x80); if odd count of high
        // bytes at the tail, hold back 1 byte so a 2-byte GBK char isn't split.
        let trailing_high = buf.iter().rev().take_while(|&&b| b >= 0x80).count();
        if trailing_high % 2 == 1 {
            return len - 1;
        }
    }

    len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_valid_utf8_chinese_fast_path() {
        let sample = "目录 C:\\Users\\27852\\Desktop\\xigu-fa-交接\n完成";
        assert_eq!(decode_process_output(sample.as_bytes()), sample);
    }

    #[test]
    fn decodes_gbk_cp936_windows_console_messages() {
        let expected_cmd =
            "Microsoft Windows [版本 10.0.26300.9974]\r\n(c) Microsoft Corporation。保留所有权利。";
        let (gbk_cmd, _, had_err1) = encoding_rs::GB18030.encode(expected_cmd);
        assert!(!had_err1);
        assert_eq!(decode_process_output(&gbk_cmd), expected_cmd);

        let expected_ps =
            "Error: Windows PowerShell 5.1\r\n版权所有 (C) Microsoft Corporation。保留所有权利。\r\n[stderr]: 无法打开文件";
        let (gbk_ps, _, had_err2) = encoding_rs::GB18030.encode(expected_ps);
        assert!(!had_err2);
        assert_eq!(decode_process_output(&gbk_ps), expected_ps);
    }

    #[test]
    fn decodes_mixed_utf8_and_gbk_lines_without_corruption() {
        let utf8_line = "UTF8路径: C:\\Users\\27852\\Desktop\\xigu-fa-交接\n";
        let gbk_line_text = "GBK提示: 保留所有权利\r\n";
        let (gbk_line, _, _) = encoding_rs::GB18030.encode(gbk_line_text);

        let mut combined = Vec::new();
        combined.extend_from_slice(utf8_line.as_bytes());
        combined.extend_from_slice(&gbk_line);

        let decoded = decode_process_output(&combined);
        assert_eq!(decoded, format!("{utf8_line}{gbk_line_text}"));
    }

    #[test]
    fn streaming_decoder_preserves_split_utf8_and_gbk_chars() {
        // Split a 3-byte UTF-8 Chinese char across chunks without newline until end.
        let mut utf8_long = "A".repeat(255);
        utf8_long.push('交');
        utf8_long.push('接');
        let utf8_bytes = utf8_long.as_bytes();
        // Byte 255..258 is '交' (3 bytes); split at 257 so '交' spans the 256-byte boundary.
        let mut dec = StreamingOutputDecoder::new();
        let mut out = dec.push(&utf8_bytes[..257]);
        out.push_str(&dec.push(&utf8_bytes[257..]));
        out.push_str(&dec.finish());
        assert!(!out.contains('\u{FFFD}'));
        assert_eq!(out, utf8_long);

        // Split a 2-byte GBK Chinese char across chunks.
        let mut gbk_long = "B".repeat(255);
        gbk_long.push_str("版本权利");
        let (gbk_bytes, _, _) = encoding_rs::GB18030.encode(&gbk_long);
        let mut dec2 = StreamingOutputDecoder::new();
        // Byte 255..257 is '版' in GBK; split at 256.
        let mut out2 = dec2.push(&gbk_bytes[..256]);
        out2.push_str(&dec2.push(&gbk_bytes[256..]));
        out2.push_str(&dec2.finish());
        assert!(!out2.contains('\u{FFFD}'));
        assert_eq!(out2, gbk_long);
    }

    #[test]
    fn decodes_utf16le_with_bom() {
        let text = "中文输出测试";
        let mut bytes = vec![0xFFu8, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_process_output(&bytes), text);
    }
}
