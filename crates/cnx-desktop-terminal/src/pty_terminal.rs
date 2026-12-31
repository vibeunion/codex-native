use anyhow::Result;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

#[cfg(unix)]
const MAX_PTY_BYTES: usize = 256 * 1024;
const MAX_RENDER_LINES: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnsiSpan {
    pub text: String,
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    pub bold: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnsiLine {
    pub spans: Vec<AnsiSpan>,
}

#[derive(Clone, Debug)]
pub struct CachedPtyLine {
    pub text: gpui_kit::gpui::SharedString,
    pub highlights: Vec<(std::ops::Range<usize>, gpui_kit::gpui::HighlightStyle)>,
    pub file_ref: Option<(String, usize)>,
    pub url_ref: Option<String>,
}

fn sgr_color(code: u32, dark: bool) -> Option<u32> {
    match (code, dark) {
        (30, true) => Some(0x6b7280),
        (30, false) => Some(0x1f2937),
        (31, _) => Some(0xe03131),
        (32, _) => Some(0x16a34a),
        (33, true) => Some(0xf59e0b),
        (33, false) => Some(0xb45309),
        (34, true) => Some(0x60a5fa),
        (34, false) => Some(0x2563eb),
        (35, _) => Some(0xc026d3),
        (36, true) => Some(0x22d3ee),
        (36, false) => Some(0x0891b2),
        (37, true) => Some(0xe5e7eb),
        (37, false) => Some(0x4b5563),
        (90..=97, d) => sgr_color(code - 60, d),
        _ => None,
    }
}

fn xterm_256_color(idx: u8, dark: bool) -> u32 {
    match idx {
        0 => sgr_color(30, dark).unwrap_or(0x1f2937),
        1..=7 => sgr_color(30 + idx as u32, dark).unwrap_or(0xe5e7eb),
        8..=15 => sgr_color(90 + (idx - 8) as u32, dark).unwrap_or(0xe5e7eb),
        16..=231 => {
            let n = idx - 16;
            let r_i = n / 36;
            let g_i = (n % 36) / 6;
            let b_i = n % 6;
            let comp = |c: u8| -> u32 {
                if c == 0 {
                    0
                } else {
                    55 + (c as u32) * 40
                }
            };
            (comp(r_i) << 16) | (comp(g_i) << 8) | comp(b_i)
        }
        232..=255 => {
            let gray = 8 + ((idx - 232) as u32) * 10;
            (gray << 16) | (gray << 8) | gray
        }
    }
}

fn trim_ascii_whitespace_bytes(mut s: &[u8]) -> &[u8] {
    while let Some((&b, rest)) = s.split_first() {
        if b.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    while let Some((&b, rest)) = s.split_last() {
        if b.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    s
}

pub fn format_plain_text_from_raw(raw: &str, max_lines: usize) -> String {
    let parsed = parse_ansi_lines(raw, true, max_lines.max(1));
    let mut out = String::new();
    for (idx, line) in parsed.into_iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        for span in line.spans {
            out.push_str(&span.text);
        }
    }
    out
}

type AnsiSpanTuple = (String, Option<u32>, Option<u32>, bool);

#[derive(Clone, Debug)]
struct IncrementalAnsiParser {
    epoch: u64,
    parsed_offset: usize,
    dark: bool,
    max_lines: usize,
    fg: Option<u32>,
    bg: Option<u32>,
    bold: bool,
    pending: Vec<u8>,
    lines: VecDeque<Vec<AnsiSpanTuple>>,
    styled: VecDeque<CachedPtyLine>,
    dirty_from: usize,
}

impl IncrementalAnsiParser {
    fn new(epoch: u64, dark: bool, max_lines: usize) -> Self {
        let mut lines = VecDeque::with_capacity(max_lines.min(64).saturating_add(1));
        lines.push_back(Vec::new());
        Self {
            epoch,
            parsed_offset: 0,
            dark,
            max_lines: max_lines.max(1),
            fg: None,
            bg: None,
            bold: false,
            pending: Vec::new(),
            lines,
            styled: VecDeque::new(),
            dirty_from: 0,
        }
    }

    fn reset(&mut self, epoch: u64, dark: bool) {
        self.epoch = epoch;
        self.parsed_offset = 0;
        self.dark = dark;
        self.fg = None;
        self.bg = None;
        self.bold = false;
        self.pending.clear();
        self.lines.clear();
        self.lines.push_back(Vec::new());
        self.styled.clear();
        self.dirty_from = 0;
    }

    fn mark_last_dirty(&mut self) {
        let last = self.lines.len().saturating_sub(1);
        self.dirty_from = self.dirty_from.min(last);
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.mark_last_dirty();
        if let Some(last_line) = self.lines.back_mut() {
            if let Some(prev) = last_line.last_mut() {
                if prev.1 == self.fg && prev.2 == self.bg && prev.3 == self.bold {
                    prev.0.push_str(text);
                    return;
                }
            }
            last_line.push((text.to_string(), self.fg, self.bg, self.bold));
        }
    }

    fn push_newline(&mut self) {
        self.mark_last_dirty();
        self.lines.push_back(Vec::new());
        if self.lines.len() > self.max_lines {
            self.lines.pop_front();
            if !self.styled.is_empty() {
                self.styled.pop_front();
                self.dirty_from = self.dirty_from.saturating_sub(1);
            }
        }
    }

    fn feed_bytes(&mut self, chunk: &[u8], flush_eof: bool) {
        if chunk.is_empty() && self.pending.is_empty() {
            return;
        }
        let mut combined;
        let bytes: &[u8] = if self.pending.is_empty() {
            chunk
        } else {
            combined = Vec::with_capacity(self.pending.len() + chunk.len());
            combined.extend_from_slice(&self.pending);
            combined.extend_from_slice(chunk);
            self.pending.clear();
            &combined
        };

        let mut i = 0usize;
        let mut chunk_start = 0usize;

        while i < bytes.len() {
            match bytes[i] {
                b'\n' => {
                    let seg = cnx_runtime::decode_process_output(&bytes[chunk_start..i]);
                    self.push_text(&seg);
                    self.push_newline();
                    i += 1;
                    chunk_start = i;
                }
                b'\r' => {
                    let seg = cnx_runtime::decode_process_output(&bytes[chunk_start..i]);
                    self.push_text(&seg);
                    if i + 1 < bytes.len() {
                        if bytes[i + 1] == b'\n' {
                            self.push_newline();
                            i += 2;
                        } else {
                            // Bare \r resets current line (progress bars/prompts)
                            self.mark_last_dirty();
                            if let Some(cur) = self.lines.back_mut() {
                                cur.clear();
                            }
                            i += 1;
                        }
                        chunk_start = i;
                    } else if flush_eof {
                        self.mark_last_dirty();
                        if let Some(cur) = self.lines.back_mut() {
                            cur.clear();
                        }
                        i += 1;
                        chunk_start = i;
                    } else {
                        self.pending.extend_from_slice(&bytes[i..]);
                        chunk_start = bytes.len();
                        break;
                    }
                }
                0x1b => {
                    let seg = cnx_runtime::decode_process_output(&bytes[chunk_start..i]);
                    self.push_text(&seg);
                    if i + 1 >= bytes.len() {
                        if !flush_eof {
                            self.pending.extend_from_slice(&bytes[i..]);
                            chunk_start = bytes.len();
                            break;
                        }
                        i += 1;
                    } else if bytes[i + 1] == b'[' {
                        let mut j = i + 2;
                        while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                            j += 1;
                        }
                        if j >= bytes.len() {
                            if !flush_eof {
                                self.pending.extend_from_slice(&bytes[i..]);
                                chunk_start = bytes.len();
                                break;
                            }
                            i = bytes.len();
                            chunk_start = i;
                            break;
                        }
                        if bytes[j] == b'm' {
                            let param_bytes = &bytes[i + 2..j];
                            if param_bytes.is_empty() {
                                self.fg = None;
                                self.bg = None;
                                self.bold = false;
                            } else {
                                let mut nums = [0u32; 16];
                                let mut len = 0usize;
                                for seg in param_bytes.split(|&b| b == b';') {
                                    if len >= nums.len() {
                                        break;
                                    }
                                    if seg.is_empty() {
                                        nums[len] = 0;
                                        len += 1;
                                    } else if seg.iter().all(|b| b.is_ascii_digit()) {
                                        let mut val = 0u32;
                                        let mut ok = true;
                                        for &b in seg {
                                            if let Some(next) = val
                                                .checked_mul(10)
                                                .and_then(|v| v.checked_add((b - b'0') as u32))
                                            {
                                                val = next;
                                            } else {
                                                ok = false;
                                                break;
                                            }
                                        }
                                        if ok {
                                            nums[len] = val;
                                            len += 1;
                                        }
                                    }
                                }
                                let slice = &nums[..len];
                                let mut idx = 0usize;
                                while idx < slice.len() {
                                    match slice[idx] {
                                        0 => {
                                            self.fg = None;
                                            self.bg = None;
                                            self.bold = false;
                                        }
                                        1 => self.bold = true,
                                        22 => self.bold = false,
                                        39 => self.fg = None,
                                        49 => self.bg = None,
                                        30..=37 | 90..=97 => {
                                            self.fg = sgr_color(slice[idx], self.dark);
                                        }
                                        40..=47 | 100..=107 => {
                                            self.bg = sgr_color(slice[idx] - 10, self.dark);
                                        }
                                        38 | 48 => {
                                            let is_fg = slice[idx] == 38;
                                            match slice.get(idx + 1).copied() {
                                                Some(5) => {
                                                    if let Some(n) = slice.get(idx + 2).copied() {
                                                        let col = xterm_256_color(
                                                            n.min(255) as u8,
                                                            self.dark,
                                                        );
                                                        if is_fg {
                                                            self.fg = Some(col);
                                                        } else {
                                                            self.bg = Some(col);
                                                        }
                                                        idx += 2;
                                                    }
                                                }
                                                Some(2) => {
                                                    if let (Some(r), Some(g), Some(b)) = (
                                                        slice.get(idx + 2).copied(),
                                                        slice.get(idx + 3).copied(),
                                                        slice.get(idx + 4).copied(),
                                                    ) {
                                                        let col = (r.min(255) << 16)
                                                            | (g.min(255) << 8)
                                                            | b.min(255);
                                                        if is_fg {
                                                            self.fg = Some(col);
                                                        } else {
                                                            self.bg = Some(col);
                                                        }
                                                        idx += 4;
                                                    }
                                                }
                                                _ => {}
                                            }
                                        }
                                        _ => {}
                                    }
                                    idx += 1;
                                }
                            }
                        } else if bytes[j] == b'K' {
                            if trim_ascii_whitespace_bytes(&bytes[i + 2..j]) == b"2" {
                                self.mark_last_dirty();
                                if let Some(cur) = self.lines.back_mut() {
                                    cur.clear();
                                }
                            }
                        } else if bytes[j] == b'J'
                            && matches!(trim_ascii_whitespace_bytes(&bytes[i + 2..j]), b"2" | b"3")
                        {
                            self.lines.clear();
                            self.lines.push_back(Vec::new());
                            self.styled.clear();
                            self.dirty_from = 0;
                        }
                        i = (j + 1).min(bytes.len());
                    } else if bytes[i + 1] == b']' {
                        // OSC sequence terminated by BEL (0x07) or ST (\x1b\\)
                        let mut j = i + 2;
                        let mut terminated = false;
                        while j < bytes.len() {
                            if bytes[j] == 0x07 {
                                j += 1;
                                terminated = true;
                                break;
                            }
                            if bytes[j] == 0x1b && j + 1 < bytes.len() && bytes[j + 1] == b'\\' {
                                j += 2;
                                terminated = true;
                                break;
                            }
                            j += 1;
                        }
                        if !terminated && !flush_eof {
                            self.pending.extend_from_slice(&bytes[i..]);
                            chunk_start = bytes.len();
                            break;
                        }
                        i = j;
                    } else {
                        i += 1;
                    }
                    chunk_start = i;
                }
                0x08 => {
                    // Backspace
                    let seg = cnx_runtime::decode_process_output(&bytes[chunk_start..i]);
                    self.push_text(&seg);
                    self.mark_last_dirty();
                    if let Some(cur) = self.lines.back_mut() {
                        if let Some(last_span) = cur.last_mut() {
                            last_span.0.pop();
                            if last_span.0.is_empty() {
                                cur.pop();
                            }
                        }
                    }
                    i += 1;
                    chunk_start = i;
                }
                _ => i += 1,
            }
        }

        if chunk_start < bytes.len() {
            if !flush_eof {
                let tail = &bytes[chunk_start..];
                if let Err(err) = std::str::from_utf8(tail) {
                    if err.error_len().is_none() {
                        let valid = err.valid_up_to();
                        if valid > 0 {
                            if let Ok(ok_str) = std::str::from_utf8(&tail[..valid]) {
                                self.push_text(ok_str);
                            }
                        }
                        self.pending.extend_from_slice(&tail[valid..]);
                        return;
                    }
                    // Hold back a lone trailing GBK/GB18030 lead byte so multi-byte
                    // characters do not split across read buffers.
                    let trailing_high = tail.iter().rev().take_while(|&&b| b >= 0x80).count();
                    if trailing_high % 2 == 1 && *tail.last().unwrap_or(&0) >= 0x81 {
                        let cut = tail.len() - 1;
                        if cut > 0 {
                            let seg = cnx_runtime::decode_process_output(&tail[..cut]);
                            self.push_text(&seg);
                        }
                        self.pending.push(tail[cut]);
                        return;
                    }
                }
            }
            let seg = cnx_runtime::decode_process_output(&bytes[chunk_start..]);
            self.push_text(&seg);
        }
    }

    fn sync_styled(&mut self) {
        let start = self.dirty_from.min(self.styled.len()).min(self.lines.len());
        self.styled.truncate(start);
        for idx in start..self.lines.len() {
            let line = &self.lines[idx];
            let total_len: usize = line.iter().map(|s| s.0.len()).sum();
            let mut text = String::with_capacity(total_len);
            let mut highlights = Vec::new();
            for (span_text, fg, bg, bold) in line {
                let s_start = text.len();
                text.push_str(span_text);
                let s_end = text.len();
                if (fg.is_some() || bg.is_some() || *bold) && s_end > s_start {
                    highlights.push((
                        s_start..s_end,
                        gpui_kit::gpui::HighlightStyle {
                            color: fg.map(|hex| gpui_kit::gpui::rgb(hex).into()),
                            background_color: bg.map(|hex| gpui_kit::gpui::rgb(hex).into()),
                            font_weight: bold.then_some(gpui_kit::gpui::FontWeight::SEMIBOLD),
                            ..gpui_kit::gpui::HighlightStyle::default()
                        },
                    ));
                }
            }
            let file_ref = extract_file_line_ref(&text);
            let url_ref = extract_http_url(&text);
            self.styled.push_back(CachedPtyLine {
                text: text.into(),
                highlights,
                file_ref,
                url_ref,
            });
        }
        self.dirty_from = self.lines.len();
    }

    fn into_ansi_lines(self) -> Vec<AnsiLine> {
        self.lines
            .into_iter()
            .map(|spans| AnsiLine {
                spans: spans
                    .into_iter()
                    .map(|(text, fg, bg, bold)| AnsiSpan { text, fg, bg, bold })
                    .collect(),
            })
            .collect()
    }
}

struct IncrementalPtyCache {
    ver: Option<u64>,
    snapshot: Arc<Vec<CachedPtyLine>>,
    parser: IncrementalAnsiParser,
}

impl IncrementalPtyCache {
    fn new(dark: bool) -> Self {
        Self {
            ver: None,
            snapshot: Arc::new(Vec::new()),
            parser: IncrementalAnsiParser::new(0, dark, MAX_RENDER_LINES),
        }
    }
}

pub fn parse_ansi_lines(raw: &str, dark: bool, max_lines: usize) -> Vec<AnsiLine> {
    let mut parser = IncrementalAnsiParser::new(0, dark, max_lines);
    parser.feed_bytes(raw.as_bytes(), true);
    parser.into_ansi_lines()
}

/// Returns UTF-8 locale fallback pairs when GUI-launched macOS/Linux shells lack a UTF-8 `LANG`/`LC_CTYPE`.
#[cfg(any(unix, test))]
pub fn resolved_pty_locale_env(
    current_lang: Option<&str>,
    current_lc_ctype: Option<&str>,
) -> Vec<(&'static str, &'static str)> {
    let needs_utf8 = |val: Option<&str>| {
        val.map(str::trim).is_none_or(|v| {
            v.is_empty() || v.eq_ignore_ascii_case("C") || v.eq_ignore_ascii_case("POSIX")
        })
    };
    let mut pairs = Vec::new();
    if needs_utf8(current_lang) {
        pairs.push(("LANG", "en_US.UTF-8"));
    }
    if needs_utf8(current_lc_ctype) {
        pairs.push(("LC_CTYPE", "en_US.UTF-8"));
    }
    pairs
}

#[cfg(any(unix, test))]
fn trim_pty_buffer_high_watermark(buf: &mut String, max_bytes: usize) -> bool {
    let high_watermark = max_bytes.saturating_add(max_bytes / 4);
    if buf.len() <= high_watermark {
        return false;
    }
    let excess = buf.len() - max_bytes;
    let mut boundary = excess;
    while boundary < buf.len() && !buf.is_char_boundary(boundary) {
        boundary += 1;
    }
    if boundary < buf.len() {
        if let Some(rel_nl) = buf[boundary..].bytes().take(256).position(|b| b == b'\n') {
            let after_nl = boundary + rel_nl + 1;
            if after_nl <= buf.len() && buf.is_char_boundary(after_nl) {
                boundary = after_nl;
            }
        }
    }
    buf.drain(..boundary);
    true
}

pub struct PtyTab {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    tracked_cwd: Arc<Mutex<Option<PathBuf>>>,
    last_exit_code: Arc<Mutex<Option<i32>>>,
    last_command: Arc<Mutex<Option<String>>>,
    exit_seq: Arc<AtomicU64>,
    dismissed_exit_seq: AtomicU64,
    detected_preview_url: Arc<Mutex<Option<String>>>,
    dismissed_preview_url: Mutex<Option<String>>,
    buffer: Arc<Mutex<String>>,
    buffer_epoch: Arc<AtomicU64>,
    output_version: Arc<AtomicU64>,
    last_size: Mutex<(u16, u16)>,
    styled_cache: Mutex<IncrementalPtyCache>,
    #[cfg(unix)]
    writer: Option<Arc<Mutex<std::fs::File>>>,
    child: Arc<Mutex<Option<std::process::Child>>>,
}

#[cfg(any(unix, test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OscSignal {
    Cwd(PathBuf),
    CommandExit(i32),
}

#[cfg(any(unix, test))]
fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(any(unix, test))]
pub fn parse_osc_payload(payload: &str) -> Option<OscSignal> {
    if let Some(rest) = payload.strip_prefix("7;file://") {
        let path_part = rest
            .split_once('/')
            .map(|(_, p)| format!("/{p}"))
            .unwrap_or_else(|| "/".into());
        let decoded = percent_decode_path(path_part.trim());
        if !decoded.is_empty() {
            return Some(OscSignal::Cwd(PathBuf::from(decoded)));
        }
    } else if let Some(rest) = payload.strip_prefix("133;D") {
        let code = rest
            .strip_prefix(';')
            .and_then(|s| s.split(';').next())
            .and_then(|n| n.trim().parse::<i32>().ok())
            .unwrap_or(0);
        return Some(OscSignal::CommandExit(code));
    }
    None
}

#[cfg(any(unix, test))]
fn scan_osc_signals(text: &str) -> Vec<OscSignal> {
    let bytes = text.as_bytes();
    let mut signals = Vec::new();
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == 0x1b && bytes[i + 1] == b']' {
            let start = i + 2;
            let mut j = start;
            let mut end_payload = None;
            while j < bytes.len() {
                if bytes[j] == 0x07 {
                    end_payload = Some((j, j + 1));
                    break;
                }
                if bytes[j] == 0x1b && j + 1 < bytes.len() && bytes[j + 1] == b'\\' {
                    end_payload = Some((j, j + 2));
                    break;
                }
                j += 1;
            }
            if let Some((payload_end, next_i)) = end_payload {
                if let Ok(payload) = std::str::from_utf8(&bytes[start..payload_end]) {
                    if let Some(sig) = parse_osc_payload(payload) {
                        signals.push(sig);
                    }
                }
                i = next_i;
                continue;
            }
        }
        i += 1;
    }
    signals
}

#[cfg(any(unix, test))]
struct Utf8StreamDecoder {
    pending: [u8; 4],
    pending_len: usize,
}

#[cfg(any(unix, test))]
impl Utf8StreamDecoder {
    fn new() -> Self {
        Self {
            pending: [0; 4],
            pending_len: 0,
        }
    }

    fn push(&mut self, bytes: &[u8], out: &mut String) {
        out.clear();
        if bytes.is_empty() {
            return;
        }
        let mut scratch;
        let input: &[u8] = if self.pending_len > 0 {
            scratch = Vec::with_capacity(self.pending_len + bytes.len());
            scratch.extend_from_slice(&self.pending[..self.pending_len]);
            scratch.extend_from_slice(bytes);
            self.pending_len = 0;
            &scratch
        } else {
            bytes
        };

        let mut rest = input;
        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    out.push_str(valid);
                    break;
                }
                Err(err) => {
                    let valid_len = err.valid_up_to();
                    if valid_len > 0 {
                        if let Ok(prefix) = std::str::from_utf8(&rest[..valid_len]) {
                            out.push_str(prefix);
                        }
                    }
                    match err.error_len() {
                        Some(bad_len) => {
                            out.push('\u{FFFD}');
                            rest = &rest[valid_len + bad_len..];
                        }
                        None => {
                            let rem = &rest[valid_len..];
                            let keep = rem.len().min(3);
                            self.pending[..keep].copy_from_slice(&rem[..keep]);
                            self.pending_len = keep;
                            break;
                        }
                    }
                }
            }
        }
    }
}

impl Drop for PtyTab {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut c) = guard.take() {
                #[cfg(unix)]
                {
                    let pid = c.id();
                    if pid > 0 && pid <= i32::MAX as u32 {
                        unsafe {
                            libc::kill(-(pid as i32), libc::SIGHUP);
                            libc::kill(-(pid as i32), libc::SIGKILL);
                        }
                    }
                }
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

impl PtyTab {
    /// Constructs an in-memory virtual PTY tab without opening an OS pseudo-terminal.
    pub fn new_virtual(id: String, title: String, cwd: PathBuf) -> Self {
        Self {
            id,
            title,
            cwd,
            tracked_cwd: Arc::new(Mutex::new(None)),
            last_exit_code: Arc::new(Mutex::new(None)),
            last_command: Arc::new(Mutex::new(None)),
            exit_seq: Arc::new(AtomicU64::new(0)),
            dismissed_exit_seq: AtomicU64::new(0),
            detected_preview_url: Arc::new(Mutex::new(None)),
            dismissed_preview_url: Mutex::new(None),
            buffer: Arc::new(Mutex::new(String::new())),
            buffer_epoch: Arc::new(AtomicU64::new(0)),
            output_version: Arc::new(AtomicU64::new(0)),
            last_size: Mutex::new((24, 100)),
            styled_cache: Mutex::new(IncrementalPtyCache::new(true)),
            #[cfg(unix)]
            writer: None,
            child: Arc::new(Mutex::new(None)),
        }
    }

    /// Appends raw ANSI or UTF-8 text into the tab buffer and advances `output_version`.
    pub fn push_virtual_output(&self, chunk: &str) {
        if let Ok(mut buf) = self.buffer.lock() {
            buf.push_str(chunk);
        }
        self.output_version.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(all(test, unix))]
    pub fn spawn(id: String, title: String, cwd: PathBuf) -> Result<Self> {
        Self::spawn_with_shell(id, title, cwd, None)
    }

    pub fn spawn_with_shell(
        id: String,
        title: String,
        cwd: PathBuf,
        preferred_shell: Option<&str>,
    ) -> Result<Self> {
        #[cfg(not(unix))]
        {
            let _ = (id, title, cwd, preferred_shell);
            anyhow::bail!(
                "Interactive PTY is currently supported on Unix (openpty); Windows ConPTY backend is not yet enabled"
            )
        }

        #[cfg(unix)]
        {
            use anyhow::Context as _;
            use std::io::Read;
            use std::os::unix::io::FromRawFd;
            use std::os::unix::process::CommandExt;

            let buffer = Arc::new(Mutex::new(String::new()));
            let buffer_epoch = Arc::new(AtomicU64::new(0));
            let output_version = Arc::new(AtomicU64::new(0));
            let child_slot = Arc::new(Mutex::new(None));
            let tracked_cwd = Arc::new(Mutex::new(None));
            let last_exit_code = Arc::new(Mutex::new(None));
            let last_command = Arc::new(Mutex::new(None));
            let exit_seq = Arc::new(AtomicU64::new(0));
            let detected_preview_url = Arc::new(Mutex::new(None));
            let shell = resolve_preferred_shell(preferred_shell);

            let mut master_fd: libc::c_int = -1;
            let mut slave_fd: libc::c_int = -1;
            let mut ws = libc::winsize {
                ws_row: 24,
                ws_col: 100,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            let rc = unsafe {
                libc::openpty(
                    &mut master_fd,
                    &mut slave_fd,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::addr_of_mut!(ws),
                )
            };
            anyhow::ensure!(rc == 0 && master_fd >= 0 && slave_fd >= 0, "openpty failed");

            let write_fd = unsafe { libc::dup(master_fd) };
            anyhow::ensure!(write_fd >= 0, "dup(master_fd) failed");
            unsafe {
                libc::fcntl(master_fd, libc::F_SETFD, libc::FD_CLOEXEC);
                libc::fcntl(slave_fd, libc::F_SETFD, libc::FD_CLOEXEC);
                libc::fcntl(write_fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }

            let master_read = unsafe { std::fs::File::from_raw_fd(master_fd) };
            let master_write =
                Arc::new(Mutex::new(unsafe { std::fs::File::from_raw_fd(write_fd) }));

            let mut cmd = std::process::Command::new(&shell);
            cmd.current_dir(&cwd)
                .env("TERM", "xterm-256color")
                .env("COLORTERM", "truecolor");
            for (k, v) in resolved_pty_locale_env(
                std::env::var("LANG").ok().as_deref(),
                std::env::var("LC_CTYPE").ok().as_deref(),
            ) {
                cmd.env(k, v);
            }

            unsafe {
                cmd.pre_exec(move || {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    #[allow(clippy::useless_conversion)]
                    let _ = libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0);
                    libc::dup2(slave_fd, libc::STDIN_FILENO);
                    libc::dup2(slave_fd, libc::STDOUT_FILENO);
                    libc::dup2(slave_fd, libc::STDERR_FILENO);
                    if slave_fd > libc::STDERR_FILENO {
                        libc::close(slave_fd);
                    }
                    Ok(())
                });
            }

            let child = match cmd.spawn() {
                Ok(child) => {
                    unsafe {
                        libc::close(slave_fd);
                    }
                    child
                }
                Err(err) => {
                    unsafe {
                        libc::close(slave_fd);
                    }
                    return Err(err).context("Failed to spawn PTY shell");
                }
            };
            *child_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);

            let buf_clone = buffer.clone();
            let epoch_clone = buffer_epoch.clone();
            let ver_clone = output_version.clone();
            let cwd_clone = tracked_cwd.clone();
            let code_clone = last_exit_code.clone();
            let exit_seq_clone = exit_seq.clone();
            let preview_url_clone = detected_preview_url.clone();
            std::thread::Builder::new()
                .name(format!("pty-read-{id}"))
                .spawn(move || {
                    let mut reader = master_read;
                    let mut chunk = [0u8; 4096];
                    let mut decoder = Utf8StreamDecoder::new();
                    let mut decoded = String::with_capacity(4096);
                    loop {
                        match reader.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                decoder.push(&chunk[..n], &mut decoded);
                                if let Some(local_url) = extract_listening_localhost_url(&decoded) {
                                    if let Ok(mut g) = preview_url_clone.lock() {
                                        *g = Some(local_url);
                                    }
                                }
                                for sig in scan_osc_signals(&decoded) {
                                    match sig {
                                        OscSignal::Cwd(p) => {
                                            if let Ok(mut g) = cwd_clone.lock() {
                                                *g = Some(p);
                                            }
                                        }
                                        OscSignal::CommandExit(c) => {
                                            if let Ok(mut g) = code_clone.lock() {
                                                *g = Some(c);
                                            }
                                            if c != 0 {
                                                exit_seq_clone.fetch_add(1, Ordering::AcqRel);
                                            }
                                        }
                                    }
                                }
                                if let Ok(mut buf) = buf_clone.lock() {
                                    buf.push_str(&decoded);
                                    if trim_pty_buffer_high_watermark(&mut buf, MAX_PTY_BYTES) {
                                        epoch_clone.fetch_add(1, Ordering::AcqRel);
                                    }
                                }
                                ver_clone.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                })?;

            Ok(Self {
                id,
                title,
                cwd,
                tracked_cwd,
                last_exit_code,
                last_command,
                exit_seq,
                dismissed_exit_seq: AtomicU64::new(0),
                detected_preview_url,
                dismissed_preview_url: Mutex::new(None),
                buffer,
                buffer_epoch,
                output_version,
                last_size: Mutex::new((0, 0)),
                styled_cache: Mutex::new(IncrementalPtyCache::new(true)),
                writer: Some(master_write),
                child: child_slot,
            })
        }
    }

    pub fn display_cwd(&self) -> PathBuf {
        self.tracked_cwd
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| self.cwd.clone())
    }

    pub fn last_exit_code(&self) -> Option<i32> {
        self.last_exit_code.lock().ok().and_then(|g| *g)
    }

    pub fn last_command(&self) -> Option<String> {
        self.last_command.lock().ok().and_then(|g| g.clone())
    }

    pub fn record_command_exit(&self, code: i32, command_hint: Option<&str>) {
        if let Some(cmd) = command_hint.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(mut g) = self.last_command.lock() {
                *g = Some(cmd.to_string());
            }
        }
        if let Ok(mut g) = self.last_exit_code.lock() {
            *g = Some(code);
        }
        if code != 0 {
            self.exit_seq.fetch_add(1, Ordering::AcqRel);
        }
    }

    pub fn active_failure_banner(&self) -> Option<(i32, Option<String>)> {
        let code = self.last_exit_code().filter(|&c| c != 0)?;
        let seq = self.exit_seq.load(Ordering::Acquire);
        let dismissed = self.dismissed_exit_seq.load(Ordering::Acquire);
        if seq == 0 || seq <= dismissed {
            return None;
        }
        Some((code, self.last_command()))
    }

    pub fn record_detected_preview_url(&self, url: impl Into<String>) {
        let clean = url.into().trim().to_string();
        if !clean.is_empty() {
            if let Ok(mut g) = self.detected_preview_url.lock() {
                *g = Some(clean);
            }
        }
    }

    pub fn active_detected_preview_url(&self) -> Option<String> {
        let cur = self.detected_preview_url.lock().ok()?.clone()?;
        let dismissed = self
            .dismissed_preview_url
            .lock()
            .ok()
            .and_then(|g| g.clone());
        if dismissed.as_deref() == Some(cur.as_str()) {
            return None;
        }
        Some(cur)
    }

    pub fn dismiss_detected_preview_url(&self) {
        let cur = self
            .detected_preview_url
            .lock()
            .ok()
            .and_then(|g| g.clone());
        if let Ok(mut g) = self.dismissed_preview_url.lock() {
            *g = cur;
        }
    }

    pub fn dismiss_failure_banner(&self) {
        let seq = self.exit_seq.load(Ordering::Acquire);
        self.dismissed_exit_seq.store(seq, Ordering::Release);
    }

    pub fn build_redacted_terminal_triage_prompt(&self, max_lines: usize, chinese: bool) -> String {
        let code = self.last_exit_code().unwrap_or(1);
        let cmd = self
            .last_command()
            .unwrap_or_else(|| "(interactive shell command)".into());
        let cwd_str = self.display_cwd().display().to_string();
        let raw_tail = self.tail_plain_text(max_lines.max(10));
        let dlp = cnx_runtime::DlpConfig::default();
        let (clean_tail, _) = cnx_runtime::dlp::redact_outbound_text(raw_tail.trim(), &dlp);
        if chinese {
            format!(
                "终端命令 `{cmd}` 在目录 `{cwd_str}` 中执行失败（退出码 {code}）。请分析以下已脱敏的终端输出尾部，定位根因并给出修复方案：
```text
{clean_tail}
```"
            )
        } else {
            format!(
                "Terminal command `{cmd}` exited with status {code} in `{cwd_str}`. Diagnose the root cause from the redacted terminal output below and fix it:
```text
{clean_tail}
```"
            )
        }
    }

    pub fn write_line(&self, line: &str) -> Result<()> {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            if let Ok(mut g) = self.last_command.lock() {
                *g = Some(trimmed.to_string());
            }
        }
        let mut payload = line.to_string();
        if !payload.ends_with('\n') {
            payload.push('\n');
        }
        self.write_bytes(payload.as_bytes())
    }

    pub fn send_ctrl_c(&self) -> Result<()> {
        self.write_bytes(&[0x03])
    }

    pub fn send_ctrl_d(&self) -> Result<()> {
        self.write_bytes(&[0x04])
    }

    pub fn send_ctrl_l(&self) -> Result<()> {
        self.write_bytes(&[0x0c])
    }

    pub fn send_tab(&self) -> Result<()> {
        self.write_bytes(b"\t")
    }

    pub fn send_up_arrow(&self) -> Result<()> {
        self.write_bytes(b"\x1b[A")
    }

    pub fn send_down_arrow(&self) -> Result<()> {
        self.write_bytes(b"\x1b[B")
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        let clamped = (rows.max(4), cols.max(20));
        if let Ok(mut guard) = self.last_size.lock() {
            if *guard == clamped {
                return Ok(());
            }
            *guard = clamped;
        }
        #[cfg(unix)]
        if let Some(writer) = &self.writer {
            use std::os::unix::io::AsRawFd;
            let file = writer
                .lock()
                .map_err(|_| anyhow::anyhow!("PTY writer mutex poisoned"))?;
            let ws = libc::winsize {
                ws_row: clamped.0,
                ws_col: clamped.1,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            unsafe {
                libc::ioctl(file.as_raw_fd(), libc::TIOCSWINSZ, &ws);
            }
        }
        #[cfg(not(unix))]
        let _ = (rows, cols);
        Ok(())
    }

    pub fn clone_raw_buffer(&self) -> String {
        self.buffer.lock().map(|b| b.clone()).unwrap_or_default()
    }

    pub fn tail_plain_text(&self, max_lines: usize) -> String {
        let raw = self.clone_raw_buffer();
        format_plain_text_from_raw(&raw, max_lines)
    }

    pub fn write_bytes(&self, bytes: &[u8]) -> Result<()> {
        #[cfg(unix)]
        if let Some(writer) = &self.writer {
            use std::io::Write;
            let mut file = writer
                .lock()
                .map_err(|_| anyhow::anyhow!("PTY writer mutex poisoned"))?;
            file.write_all(bytes)?;
            file.flush()?;
            return Ok(());
        }
        #[cfg(not(unix))]
        {
            let _ = bytes;
            anyhow::bail!(
                "PTY write unavailable on non-Unix platforms (Windows ConPTY backend is not yet enabled)"
            )
        }
        #[cfg(unix)]
        {
            let _ = bytes;
            Ok(())
        }
    }

    pub fn clear(&self) {
        if let Ok(mut buf) = self.buffer.lock() {
            buf.clear();
        }
        let next_epoch = self.buffer_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(mut guard) = self.styled_cache.lock() {
            let dark = guard.parser.dark;
            guard.ver = None;
            guard.snapshot = Arc::new(Vec::new());
            guard.parser.reset(next_epoch, dark);
        }
        self.output_version.fetch_add(1, Ordering::Relaxed);
    }

    pub fn output_version(&self) -> u64 {
        self.output_version.load(Ordering::Relaxed)
    }

    #[cfg(all(test, unix))]
    pub fn snapshot_lines(&self, dark: bool) -> Vec<AnsiLine> {
        let raw = self.buffer.lock().map(|b| b.clone()).unwrap_or_default();
        parse_ansi_lines(&raw, dark, MAX_RENDER_LINES)
    }

    pub fn snapshot_styled_lines_cached(&self, dark: bool) -> Arc<Vec<CachedPtyLine>> {
        let ver = self.output_version();
        let mut guard = match self.styled_cache.lock() {
            Ok(g) => g,
            Err(_) => return Arc::new(Vec::new()),
        };
        if guard.ver == Some(ver) && guard.parser.dark == dark {
            return Arc::clone(&guard.snapshot);
        }

        enum BufferDelta {
            Delta(Vec<u8>, usize),
            Full(u64, Vec<u8>, usize),
        }

        let delta = {
            let epoch = self.buffer_epoch.load(Ordering::Acquire);
            match self.buffer.lock() {
                Ok(buf) => {
                    if guard.parser.epoch == epoch
                        && guard.parser.dark == dark
                        && buf.len() >= guard.parser.parsed_offset
                    {
                        let slice = buf.as_bytes()[guard.parser.parsed_offset..].to_vec();
                        BufferDelta::Delta(slice, buf.len())
                    } else {
                        BufferDelta::Full(epoch, buf.as_bytes().to_vec(), buf.len())
                    }
                }
                Err(_) => return Arc::clone(&guard.snapshot),
            }
        };

        match delta {
            BufferDelta::Delta(bytes, new_len) => {
                guard.parser.parsed_offset = new_len;
                guard.parser.feed_bytes(&bytes, false);
            }
            BufferDelta::Full(epoch, bytes, new_len) => {
                guard.parser.reset(epoch, dark);
                guard.parser.parsed_offset = new_len;
                guard.parser.feed_bytes(&bytes, false);
            }
        }
        guard.parser.sync_styled();
        let cached = Arc::new(guard.parser.styled.iter().cloned().collect());
        guard.ver = Some(ver);
        guard.snapshot = Arc::clone(&cached);
        cached
    }

    pub fn has_output(&self) -> bool {
        self.buffer.lock().map(|b| !b.is_empty()).unwrap_or(false)
    }

    #[allow(dead_code)]
    pub fn is_exited(&self) -> bool {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(child) = guard.as_mut() {
                return matches!(child.try_wait(), Ok(Some(_)));
            }
        }
        false
    }
}

#[derive(Default)]
pub struct PtyManager {
    pub tabs: Vec<PtyTab>,
    pub active_tab_id: Option<String>,
    pub show_agent_logs: bool,
    pub preferred_shell: Option<String>,
    next_seq: usize,
}

fn default_fallback_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("ComSpec")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "cmd.exe".to_string())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/bin/sh".to_string())
    }
}

pub fn normalize_shell_identity_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let resolved = std::fs::canonicalize(trimmed)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| trimmed.to_string());
    let mut s = if let Some(unc) = resolved.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = resolved.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        resolved
    };
    let is_win = (s.as_bytes().get(1) == Some(&b':')
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic))
        || s.starts_with(r"\\")
        || cfg!(windows);
    if is_win {
        s = s.replace('/', "\\").to_ascii_lowercase();
    } else if cfg!(target_os = "macos") {
        s = s.to_lowercase();
    }
    s
}

fn clean_display_shell_path(raw: &str) -> String {
    let resolved = std::fs::canonicalize(raw)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| raw.trim().to_string());
    if let Some(unc) = resolved.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = resolved.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        resolved
    }
}

pub fn detect_available_shells() -> Vec<String> {
    let mut out = Vec::new();
    let mut seen_keys = std::collections::HashSet::new();
    let mut push_unique = |path: String| {
        if path.trim().is_empty() || !Path::new(&path).exists() {
            return;
        }
        let key = normalize_shell_identity_key(&path);
        if !key.is_empty() && seen_keys.insert(key) {
            out.push(clean_display_shell_path(&path));
        }
    };
    #[cfg(windows)]
    {
        if let Ok(comspec) = std::env::var("ComSpec") {
            push_unique(comspec);
        }
        if let Ok(sys_root) = std::env::var("SYSTEMROOT") {
            let root = Path::new(&sys_root);
            push_unique(
                root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
                    .to_string_lossy()
                    .into_owned(),
            );
            push_unique(
                root.join(r"System32\cmd.exe")
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        for candidate in [
            r"C:\Program Files\PowerShell\7\pwsh.exe",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            r"C:\Windows\System32\cmd.exe",
        ] {
            push_unique(candidate.to_string());
        }
        if out.is_empty() {
            out.push(default_fallback_shell());
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(env_shell) = std::env::var("SHELL") {
            push_unique(env_shell);
        }
        for candidate in [
            "/bin/zsh",
            "/bin/bash",
            "/opt/homebrew/bin/fish",
            "/usr/local/bin/fish",
            "/usr/bin/fish",
            "/opt/homebrew/bin/nu",
            "/bin/sh",
        ] {
            push_unique(candidate.to_string());
        }
    }
    out
}

type ShellsCache = Mutex<(Option<std::time::Instant>, Vec<String>)>;

fn shells_cache_slot() -> &'static ShellsCache {
    static CACHE: std::sync::OnceLock<ShellsCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new((None, Vec::new())))
}

fn spawn_shells_refresh() {
    static REFRESHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if REFRESHING
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("detect-shells".into())
        .spawn(move || {
            let detected = detect_available_shells();
            if let Ok(mut guard) = shells_cache_slot().lock() {
                *guard = (Some(std::time::Instant::now()), detected);
            }
            REFRESHING.store(false, std::sync::atomic::Ordering::Release);
        });
    if spawned.is_err() {
        REFRESHING.store(false, std::sync::atomic::Ordering::Release);
    }
}

pub fn cached_available_shells() -> Vec<String> {
    const TTL: std::time::Duration = std::time::Duration::from_secs(60);
    if let Ok(guard) = shells_cache_slot().lock() {
        if let Some(ts) = guard.0 {
            if ts.elapsed() < TTL {
                return guard.1.clone();
            }
            let stale = guard.1.clone();
            drop(guard);
            spawn_shells_refresh();
            return stale;
        }
    }
    spawn_shells_refresh();
    vec![default_fallback_shell()]
}

#[cfg(any(unix, test))]
pub fn resolve_preferred_shell(preferred: Option<&str>) -> String {
    if let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        if Path::new(pref).exists() {
            return pref.to_string();
        }
    }
    #[cfg(windows)]
    {
        if let Some(comspec) = std::env::var("ComSpec")
            .ok()
            .filter(|s| Path::new(s).exists())
        {
            return comspec;
        }
        detect_available_shells()
            .into_iter()
            .next()
            .unwrap_or_else(default_fallback_shell)
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL")
            .ok()
            .filter(|s| Path::new(s).exists())
            .unwrap_or_else(|| "/bin/sh".to_string())
    }
}

impl PtyManager {
    pub fn set_preferred_shell(&mut self, shell: Option<String>) {
        self.preferred_shell = shell
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }

    pub fn ensure_tab(&mut self, cwd: &Path) -> Result<&PtyTab> {
        if self
            .active_tab_id
            .as_ref()
            .is_some_and(|id| self.tabs.iter().any(|t| &t.id == id))
        {
            let active = self.active_tab_id.as_ref().unwrap();
            return Ok(self.tabs.iter().find(|t| &t.id == active).unwrap());
        }
        self.open_tab(cwd)
    }

    pub fn open_tab(&mut self, cwd: &Path) -> Result<&PtyTab> {
        let shell = self.preferred_shell.clone();
        self.open_tab_with_shell(cwd, shell.as_deref())
    }

    pub fn open_tab_with_shell(
        &mut self,
        cwd: &Path,
        preferred_shell: Option<&str>,
    ) -> Result<&PtyTab> {
        self.next_seq += 1;
        let id = format!("pty-{}", self.next_seq);
        let title = format!("Shell {}", self.next_seq);
        let tab = PtyTab::spawn_with_shell(id.clone(), title, cwd.to_path_buf(), preferred_shell)?;
        self.tabs.push(tab);
        self.active_tab_id = Some(id.clone());
        Ok(self.tabs.iter().find(|t| t.id == id).unwrap())
    }

    pub fn close_tab(&mut self, id: &str) {
        self.tabs.retain(|t| t.id != id);
        if self.active_tab_id.as_deref() == Some(id) {
            self.active_tab_id = self.tabs.first().map(|t| t.id.clone());
        }
    }

    pub fn active_tab(&self) -> Option<&PtyTab> {
        let id = self.active_tab_id.as_deref()?;
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active_tab_cwd(&self, fallback: &Path) -> PathBuf {
        self.active_tab()
            .map(|t| t.display_cwd())
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| fallback.to_path_buf())
    }

    #[allow(dead_code)]
    pub fn rename_tab(&mut self, id: &str, new_title: &str) -> bool {
        let clean = new_title.trim();
        if clean.is_empty() {
            return false;
        }
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.title = clean.chars().take(40).collect();
            return true;
        }
        false
    }

    pub fn duplicate_active_tab(&mut self, fallback_cwd: &Path) -> Result<&PtyTab> {
        let cwd = self.active_tab_cwd(fallback_cwd);
        let shell = self.preferred_shell.clone();
        self.open_tab_with_shell(&cwd, shell.as_deref())
    }

    pub fn restart_active_tab(&mut self, fallback_cwd: &Path) -> Result<()> {
        let Some(active_id) = self.active_tab_id.clone() else {
            self.open_tab(fallback_cwd)?;
            return Ok(());
        };
        let Some(pos) = self.tabs.iter().position(|t| t.id == active_id) else {
            self.open_tab(fallback_cwd)?;
            return Ok(());
        };
        let old = &self.tabs[pos];
        let cwd = {
            let tracked = old.display_cwd();
            if tracked.is_dir() {
                tracked
            } else {
                fallback_cwd.to_path_buf()
            }
        };
        let title = old.title.clone();
        let shell = self.preferred_shell.clone();
        let fresh = PtyTab::spawn_with_shell(active_id, title, cwd, shell.as_deref())?;
        self.tabs[pos] = fresh;
        Ok(())
    }

    pub fn broadcast_command(&self, command: &str) -> usize {
        let trimmed = command.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return 0;
        }
        let mut count = 0usize;
        for tab in &self.tabs {
            if tab.write_line(trimmed).is_ok() {
                count += 1;
            }
        }
        count
    }

    pub fn broadcast_ctrl_c(&self) -> usize {
        let mut count = 0usize;
        for tab in &self.tabs {
            if tab.send_ctrl_c().is_ok() {
                count += 1;
            }
        }
        count
    }

    pub fn sync_active_tab_cwd(&self, dir: &Path) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        let cmd = format_cd_command(dir);
        tab.write_line(&cmd).is_ok()
    }

    pub fn output_version(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.tabs.len().hash(&mut h);
        self.active_tab_id.hash(&mut h);
        self.show_agent_logs.hash(&mut h);
        for tab in &self.tabs {
            tab.id.hash(&mut h);
            tab.title.hash(&mut h);
            tab.output_version().hash(&mut h);
        }
        h.finish()
    }
}

pub fn format_cd_command(dir: &Path) -> String {
    let sanitized = dir.to_string_lossy().replace(['\r', '\n', '\0'], "");
    #[cfg(windows)]
    {
        // Escape single quotes for PowerShell / double quotes for cmd while stripping control chars.
        let clean = sanitized.replace('%', "%%").replace('"', "\"\"");
        format!("cd /d \"{clean}\"")
    }
    #[cfg(not(windows))]
    {
        format!("cd '{}'", sanitized.replace('\'', "'\\''"))
    }
}

/// Extracts and normalizes a local dev-server URL (`localhost`, `127.0.0.1`, or `0.0.0.0`)
/// emitted in PTY output so the workbench can offer a 1-click live preview pill.
pub fn extract_listening_localhost_url(text: &str) -> Option<String> {
    let plain = format_plain_text_from_raw(text, 64);
    for line in plain.lines().rev() {
        let Some(url) = extract_http_url(line) else {
            continue;
        };
        let normalized = url
            .replace("://0.0.0.0:", "://localhost:")
            .replace("://127.0.0.1:", "://localhost:")
            .replace("://[::1]:", "://localhost:");
        if let Some(after_host) = normalized
            .strip_prefix("http://localhost:")
            .or_else(|| normalized.strip_prefix("https://localhost:"))
        {
            let port_digits: String = after_host
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(port) = port_digits.parse::<u16>() {
                if port >= 80 {
                    return Some(normalized);
                }
            }
        }
    }
    None
}

pub fn extract_http_url(line: &str) -> Option<String> {
    let start = line.find("https://").or_else(|| line.find("http://"))?;
    let rest = &line[start..];
    let end = rest
        .find(|c: char| {
            c.is_whitespace() || matches!(c, ')' | ']' | '"' | '\'' | '<' | '>' | ',' | ';')
        })
        .unwrap_or(rest.len());
    let candidate = rest[..end].trim_end_matches('.');
    if candidate.len() > "http://".len() {
        Some(candidate.to_string())
    } else {
        None
    }
}

pub fn extract_file_line_ref(line: &str) -> Option<(String, usize)> {
    for tok in line.split_whitespace() {
        let clean =
            tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ',' | '\'' | '"' | '`'));
        let parts: Vec<&str> = clean.split(':').collect();
        if parts.len() >= 2 {
            let path = parts[0].trim();
            if let Ok(ln) = parts[1].trim().parse::<usize>() {
                if !path.is_empty()
                    && !path.contains("://")
                    && (path.contains('/') || path.contains('.'))
                    && ln > 0
                {
                    return Some((path.to_string(), ln));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ansi_lines_parses_sgr_colors_and_carriage_return() {
        let raw = "\x1b[32mPASS\x1b[0m \x1b[1;31mFAIL\x1b[0m\nstep 1\rstep 2\n";
        let lines = parse_ansi_lines(raw, true, 50);
        assert!(lines.len() >= 2);
        assert_eq!(lines[0].spans[0].text, "PASS");
        assert_eq!(lines[0].spans[0].fg, Some(0x16a34a));
        assert_eq!(lines[0].spans[2].text, "FAIL");
        assert!(lines[0].spans[2].bold);
        assert_eq!(lines[1].spans[0].text, "step 2");
    }

    #[cfg(unix)]
    #[test]
    fn pty_tab_spawns_and_executes_command_in_cwd() {
        let dir = tempfile::tempdir().unwrap();
        let tab = PtyTab::spawn("t1".into(), "Shell 1".into(), dir.path().to_path_buf()).unwrap();
        tab.write_line("echo PTY_HELLO_MARKER").unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut saw_marker = false;
        while std::time::Instant::now() < deadline {
            let lines = tab.snapshot_lines(true);
            if lines
                .iter()
                .any(|l| l.spans.iter().any(|s| s.text.contains("PTY_HELLO_MARKER")))
            {
                saw_marker = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(saw_marker);
    }

    #[test]
    fn extracts_file_line_references_from_compiler_output() {
        assert_eq!(
            extract_file_line_ref(" --> crates/cnx-desktop/src/main.rs:42:10"),
            Some(("crates/cnx-desktop/src/main.rs".into(), 42))
        );
        assert_eq!(extract_file_line_ref("https://example.com:8080/api"), None);
    }

    #[test]
    fn resolves_utf8_locale_fallbacks_only_when_missing_or_c() {
        assert_eq!(
            resolved_pty_locale_env(None, Some("C")),
            vec![("LANG", "en_US.UTF-8"), ("LC_CTYPE", "en_US.UTF-8")]
        );
        assert_eq!(
            resolved_pty_locale_env(Some("zh_CN.UTF-8"), Some("UTF-8")),
            Vec::<(&str, &str)>::new()
        );
    }

    #[test]
    fn high_watermark_trim_batches_drain_and_aligns_lines() {
        let mut buf = "a\n".repeat(60); // 120 bytes
        trim_pty_buffer_high_watermark(&mut buf, 100);
        // Under high watermark (125 bytes), zero drain occurs
        assert_eq!(buf.len(), 120);

        buf.push_str(&"中\n".repeat(10)); // +40 -> 160 bytes (> 125)
        trim_pty_buffer_high_watermark(&mut buf, 100);
        assert!(buf.len() <= 100);
        assert!(buf.starts_with("a\n") || buf.starts_with("中\n"));
    }

    #[test]
    fn parses_256_truecolor_bg_clear_and_extracts_urls() {
        let raw = "\x1b[38;5;196;48;2;10;20;30mALERT\x1b[0m\nold\x1b[2Jfresh http://localhost:3000/dashboard)";
        let lines = parse_ansi_lines(raw, true, 50);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0].spans[0].text,
            "fresh http://localhost:3000/dashboard)"
        );

        let colored = parse_ansi_lines("\x1b[38;5;196;48;2;10;20;30mALERT\x1b[0m", true, 50);
        assert_eq!(colored[0].spans[0].fg, Some(0xff0000));
        assert_eq!(colored[0].spans[0].bg, Some(0x0a141e));
        assert_eq!(
            extract_http_url("Visit http://localhost:3000/dashboard) now."),
            Some("http://localhost:3000/dashboard".to_string())
        );
    }

    #[test]
    fn parses_osc7_cwd_and_osc133_exit_status() {
        let sigs =
            scan_osc_signals("\x1b]7;file://localhost/Users/dev/my%20repo\x07ok\x1b]133;D;2\x1b\\");
        assert_eq!(
            sigs,
            vec![
                OscSignal::Cwd(PathBuf::from("/Users/dev/my repo")),
                OscSignal::CommandExit(2),
            ]
        );
        assert_eq!(parse_osc_payload("133;D"), Some(OscSignal::CommandExit(0)));
    }

    #[test]
    fn detects_shells_and_falls_back_cleanly() {
        let shells = detect_available_shells();
        #[cfg(unix)]
        {
            let sh_key = normalize_shell_identity_key("/bin/sh");
            assert!(shells
                .iter()
                .any(|s| normalize_shell_identity_key(s) == sh_key));
            assert_eq!(resolve_preferred_shell(Some("/bin/sh")), "/bin/sh");
            let fallback = resolve_preferred_shell(Some("/nonexistent/shell/binary"));
            assert!(Path::new(&fallback).exists() || fallback == "/bin/sh");
        }
        #[cfg(windows)]
        {
            assert!(!shells.is_empty());
            let first = shells[0].clone();
            assert_eq!(resolve_preferred_shell(Some(&first)), first);
            let fallback = resolve_preferred_shell(Some(r"Z:\nonexistent\shell\binary.exe"));
            assert!(Path::new(&fallback).exists() || fallback.eq_ignore_ascii_case("cmd.exe"));
        }

        let mut mgr = PtyManager::default();
        let fb = std::env::temp_dir();
        assert_eq!(mgr.active_tab_cwd(&fb), fb);
        mgr.tabs.push(PtyTab {
            id: "pty-1".into(),
            title: "Shell 1".into(),
            cwd: fb.clone(),
            tracked_cwd: Arc::new(Mutex::new(None)),
            last_exit_code: Arc::new(Mutex::new(None)),
            last_command: Arc::new(Mutex::new(None)),
            exit_seq: Arc::new(AtomicU64::new(0)),
            dismissed_exit_seq: AtomicU64::new(0),
            detected_preview_url: Arc::new(Mutex::new(None)),
            dismissed_preview_url: Mutex::new(None),
            buffer: Arc::new(Mutex::new(String::new())),
            buffer_epoch: Arc::new(AtomicU64::new(0)),
            output_version: Arc::new(AtomicU64::new(0)),
            last_size: Mutex::new((24, 100)),
            styled_cache: Mutex::new(IncrementalPtyCache::new(true)),
            #[cfg(unix)]
            writer: None,
            child: Arc::new(Mutex::new(None)),
        });
        assert!(!mgr.rename_tab("pty-1", "   "));
        assert!(mgr.rename_tab("pty-1", "Dev Server"));
        assert_eq!(mgr.tabs[0].title, "Dev Server");
    }

    #[test]
    fn stack_sgr_handles_compound_reset_and_format_plain_text() {
        let raw = "\x1b[1;38;5;196;48;2;10;20;30mBOLD\x1b[0m\nline two\x1b[2K";
        let lines = parse_ansi_lines(raw, true, 50);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].spans[0].bold);
        assert_eq!(lines[0].spans[0].fg, Some(0xff0000));
        assert_eq!(lines[0].spans[0].bg, Some(0x0a141e));
        assert!(lines[1].spans.is_empty());
        assert_eq!(
            format_plain_text_from_raw("\x1b[32mhi\x1b[0m\nworld", 10),
            "hi\nworld"
        );
    }

    #[test]
    fn format_cd_command_escapes_spaces_and_single_quotes() {
        let p = Path::new("/tmp/dev/bob's repo/app");
        let cmd = format_cd_command(p);
        #[cfg(not(windows))]
        assert_eq!(cmd, "cd '/tmp/dev/bob'\\''s repo/app'");
        #[cfg(windows)]
        let _ = cmd;

        let injected = Path::new("/tmp/a\nrm -rf /\r");
        let safe = format_cd_command(injected);
        assert!(!safe.contains('\n') && !safe.contains('\r'));
    }

    #[test]
    fn utf8_stream_decoder_preserves_multibyte_cjk_and_emoji_across_splits() {
        let sample = "你好世界 🚀 ok";
        let bytes = sample.as_bytes();
        let mut dec1 = Utf8StreamDecoder::new();
        let mut out1 = String::new();
        let mut acc1 = String::new();
        for b in bytes.chunks(1) {
            dec1.push(b, &mut out1);
            acc1.push_str(&out1);
        }
        assert_eq!(acc1, sample);

        let mut dec2 = Utf8StreamDecoder::new();
        let mut out2 = String::new();
        let mut acc2 = String::new();
        for b in bytes.chunks(2) {
            dec2.push(b, &mut out2);
            acc2.push_str(&out2);
        }
        assert_eq!(acc2, sample);

        let mut dec_bad = Utf8StreamDecoder::new();
        let mut out_bad = String::new();
        dec_bad.push(&[0xff, b'a'], &mut out_bad);
        assert_eq!(out_bad, "\u{FFFD}a");
    }

    #[test]
    fn incremental_ansi_parser_matches_oneshot_across_split_csi_and_progress_cr() {
        let sample = "\x1b[1;32mcompiling\x1b[0m\nstep 1\rstep 2 http://localhost:3000/hi\n\x1b[38;5;196;48;2;1;2;3merr\x1b[0m at src/lib.rs:12\n";
        let oneshot = parse_ansi_lines(sample, true, 50);

        for chunk_len in [1usize, 3, 7] {
            let mut inc = IncrementalAnsiParser::new(0, true, 50);
            for chunk in sample.as_bytes().chunks(chunk_len) {
                inc.feed_bytes(chunk, false);
                inc.sync_styled();
            }
            inc.feed_bytes(&[], true);
            inc.sync_styled();

            let styled_lines: Vec<_> = inc
                .styled
                .iter()
                .map(|l| (l.text.to_string(), l.file_ref.clone(), l.url_ref.clone()))
                .collect();
            let got = inc.into_ansi_lines();
            assert_eq!(got, oneshot, "chunk_len={chunk_len}");
            assert_eq!(
                styled_lines[1].2.as_deref(),
                Some("http://localhost:3000/hi")
            );
            assert_eq!(styled_lines[2].1, Some(("src/lib.rs".into(), 12)));
        }
    }

    #[cfg(unix)]
    #[test]
    fn pty_failure_banner_and_redacted_triage_prompt_work() {
        let dir = tempfile::tempdir().unwrap();
        let tab = PtyTab::spawn("t-fail".into(), "term".into(), dir.path().to_path_buf()).unwrap();
        assert!(tab.active_failure_banner().is_none());

        if let Ok(mut buf) = tab.buffer.lock() {
            buf.push_str("\x1b[31mError:\x1b[0m auth failed with token sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz123456\n");
        }
        tab.record_command_exit(101, Some("cargo test --all"));
        let (code, cmd) = tab.active_failure_banner().expect("failure banner active");
        assert_eq!(code, 101);
        assert_eq!(cmd.as_deref(), Some("cargo test --all"));

        let prompt = tab.build_redacted_terminal_triage_prompt(40, false);
        assert!(prompt.contains("cargo test --all"));
        assert!(prompt.contains("101"));
        assert!(!prompt.contains("sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz123456"));

        tab.dismiss_failure_banner();
        assert!(tab.active_failure_banner().is_none());
    }

    #[test]
    fn sniffs_and_normalizes_localhost_preview_urls_from_ansi_pty_output() {
        assert_eq!(
            extract_listening_localhost_url(
                "\x1b[32mVITE v6.1\x1b[0m ready\n  Local: http://127.0.0.1:5173/dashboard\n"
            ),
            Some("http://localhost:5173/dashboard".to_string())
        );
        assert_eq!(
            extract_listening_localhost_url("Binding 0.0.0.0 -> http://0.0.0.0:8080/health"),
            Some("http://localhost:8080/health".to_string())
        );
        assert_eq!(
            extract_listening_localhost_url("Fetching https://example.com:8443/api"),
            None
        );
    }
}
