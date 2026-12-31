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

const MAX_PROVENANCE_ENTRIES: usize = 512;

/// Tracks files read/written by file tools during a session (plus bounded cross-session
/// provenance for files authored by the agent itself) so external human files are protected
/// without forcing `xx2.py`/`xx3.py` proliferation when updating earlier agent scripts.
#[derive(Debug, Default)]
pub struct FileReadTracker {
    stamps: Mutex<HashMap<String, FileReadStamp>>,
    provenance_path: Option<PathBuf>,
    authored_hashes: Mutex<HashMap<String, u64>>,
}

impl FileReadTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn for_workspace(workspace_dir: &Path) -> Self {
        let ws_key = normalize_guard_path_key(workspace_dir);
        let ws_hash = hash_str(&ws_key);
        let ledger_path = cnx_protocol::paths::default_managed_data_dir().map(|dir| {
            dir.join("agent_file_stamps")
                .join(format!("{ws_hash:016x}.json"))
        });
        let loaded: HashMap<String, u64> = ledger_path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            stamps: Mutex::new(HashMap::new()),
            provenance_path: ledger_path,
            authored_hashes: Mutex::new(loaded),
        }
    }

    pub fn record_read(&self, path: &Path, content: &str) {
        let canon = canonicalize_best_effort(path);
        let key = normalize_guard_path_key(&canon);
        let mtime = std::fs::metadata(&canon)
            .ok()
            .and_then(|m| m.modified().ok());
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
        let canon = canonicalize_best_effort(path);
        let key = normalize_guard_path_key(&canon);
        let h = hash_str(content);
        if let Ok(mut authored) = self.authored_hashes.lock() {
            if authored.len() >= MAX_PROVENANCE_ENTRIES && !authored.contains_key(&key) {
                if let Some(first_key) = authored.keys().next().cloned() {
                    authored.remove(&first_key);
                }
            }
            authored.insert(key, h);
            if let Some(ref ledger_path) = self.provenance_path {
                if let Some(parent) = ledger_path.parent() {
                    if std::fs::create_dir_all(parent).is_ok() {
                        if let Ok(encoded) = serde_json::to_vec(&*authored) {
                            let _ = cnx_protocol::paths::atomic_replace_bytes(
                                parent,
                                ledger_path,
                                &encoded,
                                false,
                            );
                        }
                    }
                }
            }
        }
    }

    pub fn check_before_modify(&self, path: &Path, require_prior_read: bool) -> Result<()> {
        if !path.exists() {
            return Ok(());
        }
        let canon = canonicalize_best_effort(path);
        let key = normalize_guard_path_key(&canon);
        let recorded = self
            .stamps
            .lock()
            .ok()
            .and_then(|guard| guard.get(&key).cloned());

        let Some(prev) = recorded else {
            let authored_hash = self
                .authored_hashes
                .lock()
                .ok()
                .and_then(|guard| guard.get(&key).copied());
            if let Some(expected_hash) = authored_hash {
                if let Some(disk_content) = read_utf8_for_guard(&canon) {
                    if hash_str(&disk_content) == expected_hash {
                        self.record_read(path, &disk_content);
                        return Ok(());
                    }
                }
            }
            if require_prior_read {
                let clean_disp = strip_windows_verbatim_display(path);
                bail!(
                    "Existing file '{}' has not been read yet; call `read_file` on '{}' first and update it in place rather than creating numbered duplicate files.",
                    clean_disp,
                    clean_disp
                );
            }
            return Ok(());
        };

        let meta = std::fs::metadata(&canon).ok();
        let cur_mtime = meta.as_ref().and_then(|m| m.modified().ok());
        let cur_len = meta.as_ref().map(|m| m.len());

        // Fast check passed only if both mtime and len match; otherwise verify full content hash
        // to avoid false positives on filesystems with coarse mtime granularity.
        if cur_mtime == prev.mtime && cur_len == Some(prev.len) {
            return Ok(());
        }

        if let Some(disk_content) = read_utf8_for_guard(&canon) {
            if hash_str(&disk_content) == prev.content_hash {
                return Ok(());
            }
        }

        bail!(
            "Stale file conflict: '{}' was modified externally since your last `read_file`. Call `read_file` again before editing.",
            strip_windows_verbatim_display(path)
        );
    }
}

fn read_utf8_for_guard(path: &Path) -> Option<String> {
    const MAX_GUARD_READ_BYTES: u64 = 16 * 1024 * 1024;
    let len = std::fs::metadata(path).ok()?.len();
    if len > MAX_GUARD_READ_BYTES {
        return None;
    }
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity((len as usize).min(64 * 1024));
    file.take(MAX_GUARD_READ_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if (buf.len() as u64) > MAX_GUARD_READ_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn strip_windows_verbatim_display(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    }
}

fn normalize_guard_path_key(path: &Path) -> String {
    let mut s = strip_windows_verbatim_display(path);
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
