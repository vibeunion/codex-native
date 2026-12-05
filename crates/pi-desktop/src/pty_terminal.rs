use anyhow::{Context, Result};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

const MAX_PTY_BYTES: usize = 256 * 1024;
const MAX_RENDER_LINES: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnsiSpan {
    pub text: String,
    pub fg: Option<u32>,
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
    pub plain_lower: String,
    pub file_ref: Option<(String, usize)>,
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

pub fn parse_ansi_lines(raw: &str, dark: bool, max_lines: usize) -> Vec<AnsiLine> {
    let mut lines: VecDeque<Vec<(String, Option<u32>, bool)>> = VecDeque::new();
    lines.push_back(Vec::new());
    let mut fg: Option<u32> = None;
    let mut bold = false;

    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut chunk_start = 0usize;

    let push_text = |text: &str,
                     fg: Option<u32>,
                     bold: bool,
                     lines: &mut VecDeque<Vec<(String, Option<u32>, bool)>>| {
        if text.is_empty() {
            return;
        }
        if let Some(last_line) = lines.back_mut() {
            if let Some(prev) = last_line.last_mut() {
                if prev.1 == fg && prev.2 == bold {
                    prev.0.push_str(text);
                    return;
                }
            }
            last_line.push((text.to_string(), fg, bold));
        }
    };

    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                if let Ok(seg) = std::str::from_utf8(&bytes[chunk_start..i]) {
                    push_text(seg, fg, bold, &mut lines);
                }
                lines.push_back(Vec::new());
                if lines.len() > max_lines.max(1) {
                    lines.pop_front();
                }
                i += 1;
                chunk_start = i;
            }
            b'\r' => {
                if let Ok(seg) = std::str::from_utf8(&bytes[chunk_start..i]) {
                    push_text(seg, fg, bold, &mut lines);
                }
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    lines.push_back(Vec::new());
                    if lines.len() > max_lines.max(1) {
                        lines.pop_front();
                    }
                    i += 2;
                } else {
                    // Bare \r resets current line (progress bars/prompts)
                    if let Some(cur) = lines.back_mut() {
                        cur.clear();
                    }
                    i += 1;
                }
                chunk_start = i;
            }
            0x1b => {
                if let Ok(seg) = std::str::from_utf8(&bytes[chunk_start..i]) {
                    push_text(seg, fg, bold, &mut lines);
                }
                if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                    let mut j = i + 2;
                    while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] == b'm' {
                        let params = String::from_utf8_lossy(&bytes[i + 2..j]);
                        if params.is_empty() {
                            fg = None;
                            bold = false;
                        } else {
                            for p in params.split(';') {
                                match p.parse::<u32>() {
                                    Ok(0) => {
                                        fg = None;
                                        bold = false;
                                    }
                                    Ok(1) => bold = true,
                                    Ok(22) => bold = false,
                                    Ok(39) => fg = None,
                                    Ok(code) => {
                                        if let Some(c) = sgr_color(code, dark) {
                                            fg = Some(c);
                                        }
                                    }
                                    Err(_) => {}
                                }
                            }
                        }
                    }
                    i = (j + 1).min(bytes.len());
                } else if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                    // OSC sequence terminated by BEL (0x07) or ST (\x1b\\)
                    let mut j = i + 2;
                    while j < bytes.len() {
                        if bytes[j] == 0x07 {
                            j += 1;
                            break;
                        }
                        if bytes[j] == 0x1b && j + 1 < bytes.len() && bytes[j + 1] == b'\\' {
                            j += 2;
                            break;
                        }
                        j += 1;
                    }
                    i = j;
                } else {
                    i += 1;
                }
                chunk_start = i;
            }
            0x08 => {
                // Backspace
                if let Ok(seg) = std::str::from_utf8(&bytes[chunk_start..i]) {
                    push_text(seg, fg, bold, &mut lines);
                }
                if let Some(cur) = lines.back_mut() {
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
        let seg = String::from_utf8_lossy(&bytes[chunk_start..]);
        push_text(&seg, fg, bold, &mut lines);
    }

    lines
        .into_iter()
        .map(|spans| AnsiLine {
            spans: spans
                .into_iter()
                .map(|(text, fg, bold)| AnsiSpan { text, fg, bold })
                .collect(),
        })
        .collect()
}

/// Returns UTF-8 locale fallback pairs when GUI-launched macOS/Linux shells lack a UTF-8 `LANG`/`LC_CTYPE`.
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

pub struct PtyTab {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    buffer: Arc<Mutex<String>>,
    output_version: Arc<AtomicU64>,
    last_size: Mutex<(u16, u16)>,
    ansi_cache: Mutex<Option<(u64, bool, Arc<Vec<AnsiLine>>)>>,
    styled_cache: Mutex<Option<(u64, bool, Arc<Vec<CachedPtyLine>>)>>,
    #[cfg(unix)]
    writer: Option<Arc<Mutex<std::fs::File>>>,
    child: Arc<Mutex<Option<std::process::Child>>>,
}

impl Drop for PtyTab {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut c) = guard.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

impl PtyTab {
    pub fn spawn(id: String, title: String, cwd: PathBuf) -> Result<Self> {
        let buffer = Arc::new(Mutex::new(String::new()));
        let output_version = Arc::new(AtomicU64::new(0));
        let child_slot = Arc::new(Mutex::new(None));

        #[cfg(unix)]
        {
            use std::io::Read;
            use std::os::unix::io::FromRawFd;
            use std::os::unix::process::CommandExt;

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
                    &mut ws,
                )
            };
            anyhow::ensure!(rc == 0 && master_fd >= 0 && slave_fd >= 0, "openpty failed");

            let write_fd = unsafe { libc::dup(master_fd) };
            anyhow::ensure!(write_fd >= 0, "dup(master_fd) failed");

            let master_read = unsafe { std::fs::File::from_raw_fd(master_fd) };
            let master_write = Arc::new(Mutex::new(unsafe { std::fs::File::from_raw_fd(write_fd) }));

            let shell = std::env::var("SHELL")
                .ok()
                .filter(|s| Path::new(s).exists())
                .unwrap_or_else(|| "/bin/sh".to_string());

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
            *child_slot.lock().unwrap() = Some(child);

            let buf_clone = buffer.clone();
            let ver_clone = output_version.clone();
            std::thread::Builder::new()
                .name(format!("pty-read-{id}"))
                .spawn(move || {
                    let mut reader = master_read;
                    let mut chunk = [0u8; 4096];
                    loop {
                        match reader.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let text = String::from_utf8_lossy(&chunk[..n]);
                                if let Ok(mut buf) = buf_clone.lock() {
                                    buf.push_str(&text);
                                    if buf.len() > MAX_PTY_BYTES {
                                        let excess = buf.len() - MAX_PTY_BYTES;
                                        let mut boundary = excess;
                                        while !buf.is_char_boundary(boundary) && boundary < buf.len()
                                        {
                                            boundary += 1;
                                        }
                                        buf.drain(..boundary);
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
                buffer,
                output_version,
                last_size: Mutex::new((0, 0)),
                ansi_cache: Mutex::new(None),
                styled_cache: Mutex::new(None),
                writer: Some(master_write),
                child: child_slot,
            })
        }

        #[cfg(not(unix))]
        {
            Ok(Self {
                id,
                title,
                cwd,
                buffer,
                output_version,
                last_size: Mutex::new((0, 0)),
                ansi_cache: Mutex::new(None),
                styled_cache: Mutex::new(None),
                child: child_slot,
            })
        }
    }

    pub fn write_line(&self, line: &str) -> Result<()> {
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

    pub fn tail_plain_text(&self, max_lines: usize) -> String {
        let raw = self.buffer.lock().map(|b| b.clone()).unwrap_or_default();
        let parsed = parse_ansi_lines(&raw, true, max_lines.max(1));
        parsed
            .into_iter()
            .map(|l| {
                l.spans
                    .into_iter()
                    .map(|s| s.text)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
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
        let _ = bytes;
        Ok(())
    }

    pub fn clear(&self) {
        if let Ok(mut buf) = self.buffer.lock() {
            buf.clear();
        }
        self.output_version.fetch_add(1, Ordering::Relaxed);
    }

    pub fn output_version(&self) -> u64 {
        self.output_version.load(Ordering::Relaxed)
    }

    pub fn snapshot_lines(&self, dark: bool) -> Vec<AnsiLine> {
        let raw = self.buffer.lock().map(|b| b.clone()).unwrap_or_default();
        parse_ansi_lines(&raw, dark, MAX_RENDER_LINES)
    }

    pub fn snapshot_lines_cached(&self, dark: bool) -> Arc<Vec<AnsiLine>> {
        let ver = self.output_version();
        if let Ok(guard) = self.ansi_cache.lock() {
            if let Some((cached_ver, cached_dark, cached_lines)) = guard.as_ref() {
                if *cached_ver == ver && *cached_dark == dark {
                    return cached_lines.clone();
                }
            }
        }
        let parsed = Arc::new(self.snapshot_lines(dark));
        if let Ok(mut guard) = self.ansi_cache.lock() {
            *guard = Some((ver, dark, parsed.clone()));
        }
        parsed
    }

    pub fn snapshot_styled_lines_cached(&self, dark: bool) -> Arc<Vec<CachedPtyLine>> {
        let ver = self.output_version();
        if let Ok(guard) = self.styled_cache.lock() {
            if let Some((cached_ver, cached_dark, cached_lines)) = guard.as_ref() {
                if *cached_ver == ver && *cached_dark == dark {
                    return cached_lines.clone();
                }
            }
        }
        let ansi = self.snapshot_lines_cached(dark);
        let styled: Vec<CachedPtyLine> = ansi
            .iter()
            .map(|line| {
                let total_len: usize = line.spans.iter().map(|s| s.text.len()).sum();
                let mut text = String::with_capacity(total_len);
                let mut highlights = Vec::new();
                for span in &line.spans {
                    let start = text.len();
                    text.push_str(&span.text);
                    let end = text.len();
                    if (span.fg.is_some() || span.bold) && end > start {
                        highlights.push((
                            start..end,
                            gpui_kit::gpui::HighlightStyle {
                                color: span.fg.map(|hex| gpui_kit::gpui::rgb(hex).into()),
                                font_weight: span
                                    .bold
                                    .then_some(gpui_kit::gpui::FontWeight::SEMIBOLD),
                                ..gpui_kit::gpui::HighlightStyle::default()
                            },
                        ));
                    }
                }
                let plain_lower = text.to_lowercase();
                let file_ref = extract_file_line_ref(&text);
                CachedPtyLine {
                    text: text.into(),
                    highlights,
                    plain_lower,
                    file_ref,
                }
            })
            .collect();
        let cached = Arc::new(styled);
        if let Ok(mut guard) = self.styled_cache.lock() {
            *guard = Some((ver, dark, cached.clone()));
        }
        cached
    }

    pub fn has_output(&self) -> bool {
        self.buffer
            .lock()
            .map(|b| !b.is_empty())
            .unwrap_or(false)
    }
}

#[derive(Default)]
pub struct PtyManager {
    pub tabs: Vec<PtyTab>,
    pub active_tab_id: Option<String>,
    pub show_agent_logs: bool,
    next_seq: usize,
}

impl PtyManager {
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
        self.next_seq += 1;
        let id = format!("pty-{}", self.next_seq);
        let title = format!("Shell {}", self.next_seq);
        let tab = PtyTab::spawn(id.clone(), title, cwd.to_path_buf())?;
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

    pub fn output_version(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.tabs.len().hash(&mut h);
        self.active_tab_id.hash(&mut h);
        self.show_agent_logs.hash(&mut h);
        for tab in &self.tabs {
            tab.id.hash(&mut h);
            tab.output_version().hash(&mut h);
        }
        h.finish()
    }
}

pub fn extract_file_line_ref(line: &str) -> Option<(String, usize)> {
    for tok in line.split_whitespace() {
        let clean = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ',' | '\'' | '"' | '`'));
        let parts: Vec<&str> = clean.split(':').collect();
        if parts.len() >= 2 {
            let path = parts[0].trim();
            if let Ok(ln) = parts[1].trim().parse::<usize>() {
                if !path.is_empty() && !path.contains("://") && (path.contains('/') || path.contains('.')) && ln > 0 {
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
            extract_file_line_ref(" --> crates/pi-desktop/src/main.rs:42:10"),
            Some(("crates/pi-desktop/src/main.rs".into(), 42))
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
}
