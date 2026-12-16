//! Read-only summary inspection and full-text search for Codex long-term memories
//! (`~/.codex/memories` & `~/.codex/memories_v2`).

use anyhow::Result;
use cnx_providers::codex_config::{default_codex_dir, default_managed_data_dir};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_SUMMARY_EXCERPT_BYTES: usize = 4096;
const MAX_SEARCH_FILE_BYTES: usize = 512 * 1024;
const MAX_ROLLOUT_FILES: usize = 100;
const MAX_COPY_DEPTH: usize = 8;
const MAX_COPY_FILES: usize = 2000;
const MAX_COPY_FILE_BYTES: u64 = 4 * 1024 * 1024;

struct MemorySqliteTimeoutGuard {
    state: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MemorySqliteTimeoutGuard {
    fn arm(conn: &Connection, timeout: std::time::Duration) -> Self {
        let handle = conn.get_interrupt_handle();
        let state = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let thread_state = std::sync::Arc::clone(&state);
        let thread = std::thread::spawn(move || {
            let (lock, cvar) = &*thread_state;
            let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
            let started = std::time::Instant::now();
            while !*finished {
                let Some(remaining) = timeout.checked_sub(started.elapsed()) else {
                    handle.interrupt();
                    break;
                };
                if remaining.is_zero() {
                    handle.interrupt();
                    break;
                }
                let (guard, wait_res) = cvar
                    .wait_timeout(finished, remaining)
                    .unwrap_or_else(|e| e.into_inner());
                finished = guard;
                if wait_res.timed_out() && !*finished {
                    handle.interrupt();
                    break;
                }
            }
        });
        Self {
            state,
            thread: Some(thread),
        }
    }
}

impl Drop for MemorySqliteTimeoutGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.state;
        if let Ok(mut finished) = lock.lock() {
            *finished = true;
            cvar.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn remove_sqlite_wal_sidecars(db_path: &Path) {
    for suffix in ["-wal", "-shm"] {
        let mut side = db_path.as_os_str().to_os_string();
        side.push(suffix);
        let _ = fs::remove_file(PathBuf::from(side));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexMemorySource {
    #[default]
    ManagedLocal,
    ExternalCodexLive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexMemoryOverview {
    pub codex_home: PathBuf,
    pub summary_excerpt: String,
    pub summary_source: Option<PathBuf>,
    pub rollout_summary_count: usize,
    pub has_sqlite: bool,
    #[serde(default)]
    pub source: CodexMemorySource,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexMemoryMigrationReport {
    pub copied_markdown_files: usize,
    pub copied_sqlite_dbs: usize,
    pub summary_excerpt: Option<String>,
}

pub fn default_managed_codex_memories_dir() -> Option<PathBuf> {
    default_managed_data_dir().map(|d| d.join("codex-memories"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexMemoryHit {
    pub source: String,
    pub heading: String,
    pub snippet: String,
    pub score: usize,
}

fn truncate_utf8_bytes(raw: &str, max_bytes: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… [truncated]", trimmed[..end].trim_end())
}

fn read_bounded_utf8(path: &Path, max_bytes: usize) -> Option<String> {
    use std::io::Read as _;
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(max_bytes.min(64 * 1024));
    (&mut file)
        .take(max_bytes as u64)
        .read_to_end(&mut buf)
        .ok()?;
    let mut valid_len = buf.len();
    while valid_len > 0 && std::str::from_utf8(&buf[..valid_len]).is_err() {
        if buf.len().saturating_sub(valid_len) >= 3 {
            break;
        }
        valid_len -= 1;
    }
    let text = String::from_utf8_lossy(&buf[..valid_len])
        .trim()
        .to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn count_markdown_files(dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| {
            let p = e.path();
            e.file_type()
                .map(|ft| ft.is_file() && !ft.is_symlink())
                .unwrap_or(false)
                && p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        })
        .count()
}

fn count_markdown_files_recursive(dir: &Path, depth: usize, seen: &mut usize) -> usize {
    if depth > 5 || *seen >= MAX_COPY_FILES {
        return 0;
    }
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return 0;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return 0;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in rd.flatten() {
        if *seen >= MAX_COPY_FILES {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            count += count_markdown_files_recursive(&p, depth + 1, seen);
        } else if ft.is_file()
            && p.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            *seen += 1;
            count += 1;
        }
    }
    count
}

fn collect_markdown_files_recursive(
    dir: &Path,
    depth: usize,
    limit: usize,
    out: &mut Vec<(std::time::SystemTime, PathBuf)>,
) {
    if depth > 5 || out.len() >= limit {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        if out.len() >= limit {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            collect_markdown_files_recursive(&p, depth + 1, limit, out);
        } else if ft.is_file()
            && p.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            out.push((mtime, p));
        }
    }
}

pub fn inspect_codex_memories(codex_home: &Path) -> Option<CodexMemoryOverview> {
    inspect_codex_memories_with_source(codex_home, CodexMemorySource::ExternalCodexLive)
}

pub fn inspect_codex_memories_with_source(
    codex_home: &Path,
    source: CodexMemorySource,
) -> Option<CodexMemoryOverview> {
    let summary_candidates = [
        codex_home.join("memories_v2").join("memory_summary.md"),
        codex_home.join("memories").join("memory_summary.md"),
        codex_home.join("memories").join("MEMORY.md"),
    ];
    let mut summary_excerpt = String::new();
    let mut summary_source = None;
    for path in summary_candidates {
        if path.is_file() {
            if let Some(content) = read_bounded_utf8(&path, MAX_SUMMARY_EXCERPT_BYTES * 2) {
                summary_excerpt = truncate_utf8_bytes(&content, MAX_SUMMARY_EXCERPT_BYTES);
                summary_source = Some(path);
                break;
            }
        }
    }

    let mut ext_seen = 0usize;
    let extension_md_count = [
        codex_home.join("memories").join("extensions"),
        codex_home.join("memories_v2").join("extensions"),
        codex_home.join("memories_extensions"),
    ]
    .iter()
    .map(|dir| count_markdown_files_recursive(dir, 0, &mut ext_seen))
    .sum::<usize>();

    let rollout_summary_count =
        count_markdown_files(&codex_home.join("memories_v2").join("rollout_summaries"))
            + count_markdown_files(&codex_home.join("memories").join("rollout_summaries"))
            + extension_md_count;
    let has_sqlite = codex_home.join("memories_v2_1.sqlite").is_file()
        || codex_home.join("memories_1.sqlite").is_file();

    if summary_source.is_none() && rollout_summary_count == 0 && !has_sqlite {
        return None;
    }

    Some(CodexMemoryOverview {
        codex_home: codex_home.to_path_buf(),
        summary_excerpt,
        summary_source,
        rollout_summary_count,
        has_sqlite,
        source,
    })
}

pub fn inspect_effective_codex_memories(
    managed_dir: Option<&Path>,
    external_codex_home: Option<&Path>,
    include_external: bool,
) -> Option<CodexMemoryOverview> {
    if let Some(managed) = managed_dir {
        if let Some(overview) =
            inspect_codex_memories_with_source(managed, CodexMemorySource::ManagedLocal)
        {
            return Some(overview);
        }
    }
    if include_external {
        if let Some(ext) = external_codex_home {
            return inspect_codex_memories_with_source(ext, CodexMemorySource::ExternalCodexLive);
        }
    }
    None
}

fn copy_memory_dir_recursive_inner(
    src: &Path,
    dst: &Path,
    depth: usize,
    total_files: &mut usize,
) -> Result<usize> {
    if depth > MAX_COPY_DEPTH || *total_files >= MAX_COPY_FILES {
        return Ok(0);
    }
    let Ok(src_meta) = fs::symlink_metadata(src) else {
        return Ok(0);
    };
    if src_meta.file_type().is_symlink() || !src_meta.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(dst)?;
    let mut copied = 0usize;
    for entry in fs::read_dir(src)? {
        if *total_files >= MAX_COPY_FILES {
            break;
        }
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copied +=
                copy_memory_dir_recursive_inner(&entry.path(), &target, depth + 1, total_files)?;
        } else if file_type.is_file() {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if size > MAX_COPY_FILE_BYTES {
                continue;
            }
            fs::copy(entry.path(), &target)?;
            *total_files += 1;
            if target
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            {
                copied += 1;
            }
        }
    }
    Ok(copied)
}

fn copy_memory_dir_recursive(src: &Path, dst: &Path) -> Result<usize> {
    let mut total_files = 0usize;
    copy_memory_dir_recursive_inner(src, dst, 0, &mut total_files)
}

fn copy_sqlite_snapshot(src_db: &Path, dst_db: &Path) -> Result<()> {
    if let Some(parent) = dst_db.parent() {
        fs::create_dir_all(parent)?;
    }
    let stage = dst_db.with_extension("sqlite.staging");
    let _ = fs::remove_file(&stage);
    remove_sqlite_wal_sidecars(&stage);
    let vacuum_ok = Connection::open_with_flags(src_db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|conn| {
            let _ = conn.busy_timeout(std::time::Duration::from_secs(3));
            let _guard = MemorySqliteTimeoutGuard::arm(&conn, std::time::Duration::from_secs(5));
            let escaped = stage.to_string_lossy().replace('\'', "''");
            conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))
        })
        .is_ok();
    if vacuum_ok && stage.is_file() {
        remove_sqlite_wal_sidecars(dst_db);
        let _ = fs::remove_file(dst_db);
        fs::rename(&stage, dst_db)?;
        remove_sqlite_wal_sidecars(dst_db);
        return Ok(());
    }
    let _ = fs::remove_file(&stage);
    remove_sqlite_wal_sidecars(&stage);
    remove_sqlite_wal_sidecars(dst_db);
    fs::copy(src_db, dst_db)?;
    for suffix in ["-wal", "-shm"] {
        let mut src_side = src_db.as_os_str().to_os_string();
        src_side.push(suffix);
        let src_side_path = PathBuf::from(src_side);
        if src_side_path.is_file() {
            let mut dst_side = dst_db.as_os_str().to_os_string();
            dst_side.push(suffix);
            let _ = fs::copy(&src_side_path, PathBuf::from(dst_side));
        }
    }
    Ok(())
}

pub fn snapshot_codex_memories_to_managed(
    external_codex_home: &Path,
    managed_dir: &Path,
) -> Result<CodexMemoryMigrationReport> {
    let mut report = CodexMemoryMigrationReport::default();
    fs::create_dir_all(managed_dir)?;
    for sub in ["memories", "memories_v2", "memories_extensions"] {
        let src = external_codex_home.join(sub);
        if src.is_dir() {
            report.copied_markdown_files +=
                copy_memory_dir_recursive(&src, &managed_dir.join(sub))?;
        }
    }
    for db_name in ["memories_1.sqlite", "memories_v2_1.sqlite"] {
        let src_db = external_codex_home.join(db_name);
        if src_db.is_file() {
            copy_sqlite_snapshot(&src_db, &managed_dir.join(db_name))?;
            report.copied_sqlite_dbs += 1;
        }
    }
    if let Some(overview) =
        inspect_codex_memories_with_source(managed_dir, CodexMemorySource::ManagedLocal)
    {
        if !overview.summary_excerpt.trim().is_empty() {
            report.summary_excerpt = Some(overview.summary_excerpt);
        }
    }
    Ok(report)
}

pub fn inspect_default_codex_memories() -> Option<CodexMemoryOverview> {
    let dir = default_codex_dir()?;
    inspect_codex_memories(&dir)
}

fn score_text(text: &str, full_query_lower: &str, terms: &[String]) -> usize {
    let lower = text.to_ascii_lowercase();
    let mut score = 0usize;
    if !full_query_lower.is_empty() && lower.contains(full_query_lower) {
        score += 10;
    }
    for term in terms {
        if !term.is_empty() && lower.contains(term.as_str()) {
            score += 3;
        }
    }
    score
}

fn collect_markdown_chunks(
    source_label: &str,
    content: &str,
    full_query_lower: &str,
    terms: &[String],
    hits: &mut Vec<CodexMemoryHit>,
) {
    let mut current_heading = String::from("(root)");
    let mut current_body = String::new();

    let flush = |heading: &str, body: &str, out: &mut Vec<CodexMemoryHit>| {
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return;
        }
        let combined = format!("{heading}\n{trimmed}");
        let score = score_text(&combined, full_query_lower, terms);
        if score > 0 {
            let snippet: String = trimmed.chars().take(600).collect();
            out.push(CodexMemoryHit {
                source: source_label.to_string(),
                heading: heading.to_string(),
                snippet,
                score,
            });
        }
    };

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            flush(&current_heading, &current_body, hits);
            current_heading = trimmed.trim_start_matches('#').trim().to_string();
            current_body.clear();
        } else {
            if !current_body.is_empty() {
                current_body.push('\n');
            }
            current_body.push_str(line);
            if current_body.len() > 2400 {
                flush(&current_heading, &current_body, hits);
                current_body.clear();
            }
        }
    }
    flush(&current_heading, &current_body, hits);
}

fn search_sqlite_memories(
    db_path: &Path,
    db_label: &str,
    full_query_lower: &str,
    terms: &[String],
    hits: &mut Vec<CodexMemoryHit>,
) {
    let Ok(conn) = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return;
    };
    let _ = conn.busy_timeout(std::time::Duration::from_secs(3));
    let _guard = MemorySqliteTimeoutGuard::arm(&conn, std::time::Duration::from_secs(5));
    let Ok(mut stmt) = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
    else {
        return;
    };
    let tables: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .ok()
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default();

    for table in tables.into_iter().take(10) {
        let safe_table = table.replace('"', "\"\"");
        let pragma_sql = format!("PRAGMA table_info(\"{safe_table}\")");
        let Ok(mut col_stmt) = conn.prepare(&pragma_sql) else {
            continue;
        };
        let cols: Vec<String> = col_stmt
            .query_map([], |row| {
                let name: String = row.get(1)?;
                let col_type: String = row.get(2)?;
                Ok((name, col_type))
            })
            .ok()
            .map(|rows| {
                rows.flatten()
                    .filter(|(_, ty)| {
                        let up = ty.to_ascii_uppercase();
                        up.is_empty() || up.contains("TEXT") || up.contains("CHAR")
                    })
                    .map(|(n, _)| n)
                    .collect()
            })
            .unwrap_or_default();
        if cols.is_empty() {
            continue;
        }
        let select_cols = cols
            .iter()
            .take(4)
            .map(|c| format!("COALESCE(CAST(\"{}\" AS TEXT), '')", c.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" || ' | ' || ");
        let query_sql = format!("SELECT {select_cols} FROM \"{safe_table}\" LIMIT 400");
        let Ok(mut qstmt) = conn.prepare(&query_sql) else {
            continue;
        };
        let Ok(rows) = qstmt.query_map([], |row| row.get::<_, String>(0)) else {
            continue;
        };
        for (idx, row_res) in rows.enumerate() {
            let Ok(text) = row_res else {
                continue;
            };
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let score = score_text(trimmed, full_query_lower, terms);
            if score > 0 {
                hits.push(CodexMemoryHit {
                    source: format!("{db_label}:{table}"),
                    heading: format!("row #{idx}"),
                    snippet: trimmed.chars().take(600).collect(),
                    score,
                });
            }
        }
    }
}

pub fn search_codex_memories(
    codex_home: &Path,
    query: &str,
    max_hits: usize,
) -> Vec<CodexMemoryHit> {
    let trimmed_query = query.trim();
    if trimmed_query.is_empty() {
        return Vec::new();
    }
    let full_query_lower = trimmed_query.to_ascii_lowercase();
    let terms: Vec<String> = full_query_lower
        .split_whitespace()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let mut hits = Vec::new();
    let primary_files = [
        (
            "memories_v2/memory_summary.md",
            codex_home.join("memories_v2/memory_summary.md"),
        ),
        (
            "memories/memory_summary.md",
            codex_home.join("memories/memory_summary.md"),
        ),
        ("memories/MEMORY.md", codex_home.join("memories/MEMORY.md")),
        (
            "memories/raw_memories.md",
            codex_home.join("memories/raw_memories.md"),
        ),
    ];
    for (label, path) in primary_files {
        if let Some(content) = read_bounded_utf8(&path, MAX_SEARCH_FILE_BYTES) {
            collect_markdown_chunks(label, &content, &full_query_lower, &terms, &mut hits);
        }
    }

    for sub_rel in [
        "memories_v2/rollout_summaries",
        "memories/rollout_summaries",
    ] {
        let dir = codex_home.join(sub_rel);
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                {
                    let mtime = e
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    Some((mtime, p))
                } else {
                    None
                }
            })
            .collect();
        files.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_, path) in files.into_iter().take(MAX_ROLLOUT_FILES) {
            if let Some(content) = read_bounded_utf8(&path, 128 * 1024) {
                let fname = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("summary.md");
                let label = format!("{sub_rel}/{fname}");
                collect_markdown_chunks(&label, &content, &full_query_lower, &terms, &mut hits);
            }
        }
    }

    for ext_rel in [
        "memories/extensions",
        "memories_v2/extensions",
        "memories_extensions",
    ] {
        let ext_root = codex_home.join(ext_rel);
        if !ext_root.is_dir() {
            continue;
        }
        let mut ext_files = Vec::new();
        collect_markdown_files_recursive(&ext_root, 0, MAX_ROLLOUT_FILES, &mut ext_files);
        ext_files.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_, path) in ext_files.into_iter().take(MAX_ROLLOUT_FILES) {
            if let Some(content) = read_bounded_utf8(&path, 128 * 1024) {
                let rel_label = path
                    .strip_prefix(codex_home)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| {
                        format!(
                            "{ext_rel}/{}",
                            path.file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("extension.md")
                        )
                    });
                collect_markdown_chunks(&rel_label, &content, &full_query_lower, &terms, &mut hits);
            }
        }
    }

    for (label, db_path) in [
        (
            "memories_v2_1.sqlite",
            codex_home.join("memories_v2_1.sqlite"),
        ),
        ("memories_1.sqlite", codex_home.join("memories_1.sqlite")),
    ] {
        if db_path.is_file() {
            search_sqlite_memories(&db_path, label, &full_query_lower, &terms, &mut hits);
        }
    }

    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.source.cmp(&b.source)));
    hits.truncate(max_hits.clamp(1, 20));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_and_searches_codex_memories_markdown_rollouts_and_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let mem_v2 = dir.path().join("memories_v2");
        let rollouts = mem_v2.join("rollout_summaries");
        let skysight = dir.path().join("memories/extensions/skysight");
        let chronicle = dir.path().join("memories_extensions/chronicle/2026-12");
        fs::create_dir_all(&rollouts).unwrap();
        fs::create_dir_all(&skysight).unwrap();
        fs::create_dir_all(&chronicle).unwrap();

        fs::write(
            mem_v2.join("memory_summary.md"),
            "# Architecture\nProject uses GPUI and pure Rust runtime.\n# Preferences\nAlways run cargo test.",
        )
        .unwrap();
        fs::write(
            rollouts.join("thread-42.md"),
            "# Deployment\nStaging cluster runs on port 18080 with systemd.",
        )
        .unwrap();
        fs::write(
            skysight.join("activity-01.md"),
            "# Browser Workflow\nInspected Grafana dashboard on port 3100.",
        )
        .unwrap();
        fs::write(
            chronicle.join("day.md"),
            "# Editor Session\nEdited Cargo.toml workspace dependencies.",
        )
        .unwrap();

        let overview = inspect_codex_memories(dir.path()).unwrap();
        assert!(overview.summary_excerpt.contains("GPUI"));
        assert_eq!(overview.rollout_summary_count, 3);

        let hits = search_codex_memories(dir.path(), "GPUI runtime", 5);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].heading, "Architecture");

        let rollout_hits = search_codex_memories(dir.path(), "18080 systemd", 5);
        assert!(!rollout_hits.is_empty());
        assert!(rollout_hits[0].source.contains("thread-42.md"));

        let ext_hits = search_codex_memories(dir.path(), "Grafana 3100", 5);
        assert!(!ext_hits.is_empty());
        assert!(ext_hits[0].source.contains("memories/extensions/skysight"));

        let chron_hits = search_codex_memories(dir.path(), "Cargo.toml workspace", 5);
        assert!(!chron_hits.is_empty());
        assert!(chron_hits[0]
            .source
            .contains("memories_extensions/chronicle"));
    }

    #[test]
    fn snapshots_memories_extensions_and_sqlite_to_managed_and_survives_source_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let src_home = tmp.path().join("codex-home");
        let managed_dir = tmp.path().join("managed-memories");
        let rollouts = src_home.join("memories_v2/rollout_summaries");
        let chron = src_home.join("memories_extensions/chronicle");
        fs::create_dir_all(&rollouts).unwrap();
        fs::create_dir_all(&chron).unwrap();

        fs::write(
            src_home.join("memories_v2/memory_summary.md"),
            "# Stack\nUses Rust and GPUI desktop.",
        )
        .unwrap();
        fs::write(rollouts.join("r1.md"), "# Build\nVerify with cargo test.").unwrap();
        fs::write(chron.join("c1.md"), "# Workflow\nRan cargo clippy.").unwrap();

        let db_path = src_home.join("memories_v2_1.sqlite");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE mem_items (topic TEXT, detail TEXT);
                 INSERT INTO mem_items VALUES ('deploy', 'bluegreen port 9090');",
            )
            .unwrap();
        }

        let report = snapshot_codex_memories_to_managed(&src_home, &managed_dir).unwrap();
        assert_eq!(report.copied_markdown_files, 3);
        assert_eq!(report.copied_sqlite_dbs, 1);
        assert!(report
            .summary_excerpt
            .as_deref()
            .is_some_and(|s| s.contains("GPUI")));

        fs::remove_dir_all(&src_home).unwrap();
        assert!(!src_home.exists());

        let overview =
            inspect_effective_codex_memories(Some(&managed_dir), Some(&src_home), true).unwrap();
        assert_eq!(overview.source, CodexMemorySource::ManagedLocal);
        assert_eq!(overview.codex_home, managed_dir);
        assert!(overview.has_sqlite);

        let md_hits = search_codex_memories(&overview.codex_home, "GPUI", 5);
        assert!(!md_hits.is_empty());

        let chron_hits = search_codex_memories(&overview.codex_home, "clippy", 5);
        assert!(!chron_hits.is_empty());

        let db_hits = search_codex_memories(&overview.codex_home, "bluegreen 9090", 5);
        assert!(!db_hits.is_empty());
    }
}
