//! Disk spooling and Head/Tail condensation for oversized tool outputs.
//!
//! When a tool (e.g. `bash`, `grep`, `exec_command`) produces more than
//! [`DEFAULT_TOOL_OUTPUT_INLINE_LIMIT`] bytes, the full raw transcript is saved to
//! `<managed_data_dir>/tool_outputs/<session>/<call_id>.log`, while the inline message
//! keeps UTF-8 boundary-safe Head (8 KiB) + Tail (12 KiB) sections plus the file path
//! so the model can still inspect middle segments via `read_file` without blowing up context.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const DEFAULT_TOOL_OUTPUT_INLINE_LIMIT: usize = 24 * 1024;
const HEAD_BYTES: usize = 8 * 1024;
const TAIL_BYTES: usize = 12 * 1024;
const SPOOL_RETENTION_SECS: u64 = 7 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpooledOutput {
    pub text: String,
    pub spool_path: Option<PathBuf>,
    pub original_bytes: usize,
    pub original_lines: usize,
    pub was_spooled: bool,
}

fn sanitize_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn slice_head_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

fn slice_tail_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = s.len().saturating_sub(max_bytes);
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    &s[idx..]
}

fn prune_stale_logs(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let cutoff = SystemTime::now().checked_sub(Duration::from_secs(SPOOL_RETENTION_SECS));
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if let (Some(limit), Ok(meta)) = (cutoff, entry.metadata()) {
            if let Ok(modified) = meta.modified() {
                if modified < limit {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
}

pub fn spool_large_tool_output(
    session_id: &str,
    tool_call_id: &str,
    tool_name: &str,
    raw: &str,
) -> SpooledOutput {
    let root = cnx_providers::codex_config::default_managed_data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("tool_outputs");
    spool_large_tool_output_in(&root, session_id, tool_call_id, tool_name, raw)
}

pub fn spool_large_tool_output_in(
    spool_root: &Path,
    session_id: &str,
    tool_call_id: &str,
    tool_name: &str,
    raw: &str,
) -> SpooledOutput {
    let original_bytes = raw.len();
    let original_lines = raw.lines().count();
    if original_bytes <= DEFAULT_TOOL_OUTPUT_INLINE_LIMIT {
        return SpooledOutput {
            text: raw.to_string(),
            spool_path: None,
            original_bytes,
            original_lines,
            was_spooled: false,
        };
    }

    let session_dir = spool_root.join(sanitize_segment(session_id, "session"));
    let call_file = format!("{}.log", sanitize_segment(tool_call_id, "call"));
    let dest = session_dir.join(call_file);

    let persisted_path = if std::fs::create_dir_all(&session_dir).is_ok()
        && std::fs::write(&dest, raw.as_bytes()).is_ok()
    {
        prune_stale_logs(&session_dir);
        Some(dest)
    } else {
        None
    };

    let head = slice_head_utf8(raw, HEAD_BYTES);
    let tail = slice_tail_utf8(raw, TAIL_BYTES);
    let omitted_bytes = original_bytes.saturating_sub(head.len() + tail.len());
    let omitted_lines = original_lines.saturating_sub(head.lines().count() + tail.lines().count());

    let path_note = match &persisted_path {
        Some(p) => format!(
            "Full output ({original_bytes} bytes, {original_lines} lines) saved to: {}\n\
             (Inspect middle sections with `read_file` if needed.)",
            p.display()
        ),
        None => format!(
            "Output truncated cleanly from {original_bytes} bytes ({original_lines} lines)."
        ),
    };

    let condensed = format!(
        "{head}\n\n\
         [... `{tool_name}` omitted ~{omitted_bytes} bytes / ~{omitted_lines} middle line(s). {path_note} ...]\n\n\
         {tail}"
    );

    SpooledOutput {
        text: condensed,
        spool_path: persisted_path,
        original_bytes,
        original_lines,
        was_spooled: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn small_output_passes_through_unmodified() {
        let dir = tempdir().unwrap();
        let out = spool_large_tool_output_in(dir.path(), "s1", "c1", "bash", "ok\n");
        assert!(!out.was_spooled);
        assert!(out.spool_path.is_none());
        assert_eq!(out.text, "ok\n");
    }

    #[test]
    fn oversized_multibyte_output_preserves_head_tail_and_writes_log() {
        let dir = tempdir().unwrap();
        let mut raw = String::from("HEAD_START_中文前缀\n");
        for i in 0..1600 {
            raw.push_str(&format!(
                "line {i:04}: 一些测试日志数据 payload=abcdef123456\n"
            ));
        }
        raw.push_str("TAIL_END_FINAL_STACKTRACE\n");

        let out = spool_large_tool_output_in(dir.path(), "sess/1", "call:9", "bash", &raw);
        assert!(out.was_spooled);
        let path = out.spool_path.expect("expected persisted log path");
        assert!(path.exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        assert!(out.text.contains("HEAD_START_"));
        assert!(out.text.contains("TAIL_END_FINAL_STACKTRACE"));
        assert!(out.text.contains("omitted"));
    }
}
