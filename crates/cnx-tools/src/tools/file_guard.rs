use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use anyhow::{bail, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileReadStamp {
    mtime: Option<SystemTime>,
    len: u64,
    content_hash: u64,
}

/// Tracks files read/written by file tools during a session so external edits
/// or blind overwrites are caught before clobbering stale state.
#[derive(Debug, Default)]
pub struct FileReadTracker {
    stamps: Mutex<HashMap<PathBuf, FileReadStamp>>,
}

impl FileReadTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_read(&self, path: &Path, content: &str) {
        let key = canonicalize_best_effort(path);
        let mtime = std::fs::metadata(&key).ok().and_then(|m| m.modified().ok());
        let stamp = FileReadStamp {
            mtime,
            len: content.len() as u64,
            content_hash: hash_str(content),
        };
        if let Ok(mut guard) = self.stamps.lock() {
            guard.insert(key, stamp);
        }
    }

    pub fn record_write(&self, path: &Path, content: &str) {
        self.record_read(path, content);
    }

    pub fn check_before_modify(&self, path: &Path, require_prior_read: bool) -> Result<()> {
        if !path.exists() {
            return Ok(());
        }
        let key = canonicalize_best_effort(path);
        let recorded = self
            .stamps
            .lock()
            .ok()
            .and_then(|guard| guard.get(&key).cloned());

        let Some(prev) = recorded else {
            if require_prior_read {
                bail!(
                    "Existing file '{}' has not been read yet; call `read_file` first so you have current context before modifying it.",
                    path.display()
                );
            }
            return Ok(());
        };

        let meta = std::fs::metadata(&key).ok();
        let cur_mtime = meta.as_ref().and_then(|m| m.modified().ok());
        let cur_len = meta.as_ref().map(|m| m.len());

        // Fast check passed only if both mtime and len match; otherwise verify full content hash
        // to avoid false positives on filesystems with coarse mtime granularity.
        if cur_mtime == prev.mtime && cur_len == Some(prev.len) {
            return Ok(());
        }

        const MAX_GUARD_READ_BYTES: u64 = 16 * 1024 * 1024;
        if cur_len.is_some_and(|len| len <= MAX_GUARD_READ_BYTES) {
            use std::io::Read as _;
            if let Ok(file) = std::fs::File::open(&key) {
                let mut buf = Vec::with_capacity((cur_len.unwrap_or(0) as usize).min(64 * 1024));
                if file
                    .take(MAX_GUARD_READ_BYTES + 1)
                    .read_to_end(&mut buf)
                    .is_ok()
                    && (buf.len() as u64) <= MAX_GUARD_READ_BYTES
                {
                    if let Ok(disk_content) = String::from_utf8(buf) {
                        if hash_str(&disk_content) == prev.content_hash {
                            return Ok(());
                        }
                    }
                }
            }
        }

        bail!(
            "Stale file conflict: '{}' was modified externally since your last `read_file`. Call `read_file` again before editing.",
            path.display()
        );
    }
}

fn canonicalize_best_effort(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn hash_str(s: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish()
}

/// If a matching LSP server is already running for any modified path, refreshes the
/// document in LSP and collects concise `error` diagnostics within an 800ms budget.
pub async fn format_post_edit_diagnostics(
    lsp: &Option<Arc<crate::lsp::LspManager>>,
    paths: &[PathBuf],
) -> String {
    let Some(lsp_mgr) = lsp else {
        return String::new();
    };
    if paths.is_empty() {
        return String::new();
    }

    let mut error_lines = Vec::new();
    for path in paths {
        if !lsp_mgr.is_server_running_for_path(path).await {
            continue;
        }
        let target = path.to_string_lossy().to_string();
        let res = tokio::time::timeout(
            Duration::from_millis(800),
            lsp_mgr.refresh_and_diagnostics(&target),
        )
        .await;
        if let Ok(Ok(diags)) = res {
            for diag in diags.into_iter().filter(|d| d.severity == "error") {
                error_lines.push(format!(
                    "- {}:{}:{}: {}",
                    diag.file, diag.line, diag.col, diag.message
                ));
                if error_lines.len() >= 8 {
                    break;
                }
            }
        }
        if error_lines.len() >= 8 {
            break;
        }
    }

    if error_lines.is_empty() {
        String::new()
    } else {
        format!("\n\n[LSP Diagnostics]\n{}", error_lines.join("\n"))
    }
}
