//! Incremental SQLite FTS5 + optional local embedding hybrid RAG index for workspace codebases.

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".next",
    "dist",
    "build",
    ".codex-native",
];
const MAX_INDEX_FILE_BYTES: u64 = 512 * 1024;
const CHUNK_LINES: usize = 60;
const CHUNK_OVERLAP: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddingConfig {
    pub api_base: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    pub model: String,
}

impl EmbeddingConfig {
    pub fn from_environment() -> Option<Self> {
        if let Ok(url) = std::env::var("CODEX_EMBEDDING_URL") {
            let trimmed = url.trim().to_string();
            if !trimmed.is_empty() {
                let model = std::env::var("CODEX_EMBEDDING_MODEL")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "nomic-embed-text".into());
                let api_key = std::env::var("CODEX_EMBEDDING_API_KEY")
                    .or_else(|_| std::env::var("OPENAI_API_KEY"))
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                return Some(Self {
                    api_base: trimmed,
                    api_key,
                    model,
                });
            }
        }
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSyncStats {
    pub files_scanned: usize,
    pub files_indexed: usize,
    pub files_removed: usize,
    pub total_chunks: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodeSearchHit {
    pub rel_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub symbol: String,
    pub snippet: String,
    pub score: f32,
    pub source: String,
}

pub struct CodebaseIndex {
    conn: Connection,
}

impl CodebaseIndex {
    pub fn db_path_for_workspace(workspace: &Path) -> PathBuf {
        let canon = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
        let mut hasher = Sha256::new();
        hasher.update(canon.to_string_lossy().as_bytes());
        let digest = hasher.finalize();
        let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        crate::codex_config::default_managed_data_dir()
            .unwrap_or_else(|| std::env::temp_dir().join("codex-native"))
            .join("code_index")
            .join(format!("{hex}.sqlite"))
    }

    pub fn open_for_workspace(workspace: &Path) -> Result<Self> {
        let db_path = Self::db_path_for_workspace(workspace);
        Self::open(&db_path)
    }

    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create code index directory {}", parent.display())
            })?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open code index {}", db_path.display()))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            CREATE TABLE IF NOT EXISTS indexed_files (
                rel_path TEXT PRIMARY KEY,
                mtime_secs INTEGER NOT NULL,
                size_bytes INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS code_chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                rel_path TEXT NOT NULL,
                start_line INTEGER NOT NULL,
                end_line INTEGER NOT NULL,
                symbol TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_code_chunks_rel_path ON code_chunks(rel_path);
            CREATE VIRTUAL TABLE IF NOT EXISTS code_chunks_fts USING fts5(
                rel_path,
                symbol,
                content,
                tokenize = 'unicode61 tokenchars ''_'''
            );
            CREATE TABLE IF NOT EXISTS chunk_embeddings (
                chunk_id INTEGER NOT NULL,
                model TEXT NOT NULL,
                dims INTEGER NOT NULL,
                vector BLOB NOT NULL,
                PRIMARY KEY (chunk_id, model)
            );
            ",
        )
        .context("Failed to initialize codebase index schema")?;
        Ok(Self { conn })
    }

    pub fn sync_workspace(&mut self, workspace: &Path) -> Result<IndexSyncStats> {
        let mut stats = IndexSyncStats::default();
        let mut existing: HashMap<String, (i64, i64)> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT rel_path, mtime_secs, size_bytes FROM indexed_files")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows.flatten() {
                existing.insert(row.0, (row.1, row.2));
            }
        }

        let ignore = crate::workspace_context::load_ignore_rules(workspace);
        let mut seen = HashSet::new();
        let mut stack = vec![workspace.to_path_buf()];
        let mut changed_files: Vec<(String, i64, i64, String)> = Vec::new();

        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if SKIP_DIRS.contains(&name) || (name.starts_with('.') && name != ".codex") {
                    continue;
                }
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let rel = path.strip_prefix(workspace).unwrap_or(&path);
                if ignore.is_ignored(rel, meta.is_dir()) {
                    continue;
                }
                if meta.is_dir() {
                    stack.push(path);
                    continue;
                }
                if !meta.is_file() || meta.len() > MAX_INDEX_FILE_BYTES || !is_source_file(&path) {
                    continue;
                }
                stats.files_scanned += 1;
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let mtime_secs = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let size_bytes = meta.len() as i64;
                seen.insert(rel_str.clone());
                if existing.get(&rel_str) == Some(&(mtime_secs, size_bytes)) {
                    continue;
                }
                if let Ok(bytes) = std::fs::read(&path) {
                    if bytes.contains(&0) {
                        continue;
                    }
                    if let Ok(text) = String::from_utf8(bytes) {
                        changed_files.push((rel_str, mtime_secs, size_bytes, text));
                    }
                }
            }
        }

        let removed_paths: Vec<String> = existing
            .keys()
            .filter(|k| !seen.contains(*k))
            .cloned()
            .collect();

        let tx = self.conn.transaction()?;
        for rel_path in &removed_paths {
            delete_file_chunks(&tx, rel_path)?;
            tx.execute(
                "DELETE FROM indexed_files WHERE rel_path = ?1",
                params![rel_path],
            )?;
            stats.files_removed += 1;
        }

        for (rel_path, mtime_secs, size_bytes, content) in changed_files {
            delete_file_chunks(&tx, &rel_path)?;
            let chunks = split_into_code_chunks(&rel_path, &content);
            for (start_line, end_line, symbol, body) in chunks {
                tx.execute(
                    "INSERT INTO code_chunks (rel_path, start_line, end_line, symbol, content)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![rel_path, start_line as i64, end_line as i64, symbol, body],
                )?;
                let rowid = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO code_chunks_fts (rowid, rel_path, symbol, content)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![rowid, rel_path, symbol, body],
                )?;
            }
            tx.execute(
                "INSERT INTO indexed_files (rel_path, mtime_secs, size_bytes)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(rel_path) DO UPDATE SET
                   mtime_secs = excluded.mtime_secs,
                   size_bytes = excluded.size_bytes",
                params![rel_path, mtime_secs, size_bytes],
            )?;
            stats.files_indexed += 1;
        }
        tx.commit()?;

        let total_chunks: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM code_chunks", [], |row| row.get(0))
            .unwrap_or(0);
        stats.total_chunks = total_chunks.max(0) as usize;
        Ok(stats)
    }

    pub fn stats(&self) -> IndexSyncStats {
        let files_scanned: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM indexed_files", [], |row| row.get(0))
            .unwrap_or(0);
        let total_chunks: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM code_chunks", [], |row| row.get(0))
            .unwrap_or(0);
        IndexSyncStats {
            files_scanned: files_scanned.max(0) as usize,
            files_indexed: 0,
            files_removed: 0,
            total_chunks: total_chunks.max(0) as usize,
        }
    }

    pub fn search_fts(&self, query: &str, limit: usize) -> Vec<CodeSearchHit> {
        let Some(fts_q) = build_fts_query(query) else {
            return Vec::new();
        };
        let lim = limit.clamp(1, 50) as i64;
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT c.rel_path, c.start_line, c.end_line, c.symbol, c.content, bm25(code_chunks_fts) AS rank
             FROM code_chunks_fts
             JOIN code_chunks c ON c.id = code_chunks_fts.rowid
             WHERE code_chunks_fts MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![fts_q, lim], |row| {
            let content: String = row.get(4)?;
            let rank: f64 = row.get(5).unwrap_or(0.0);
            Ok(CodeSearchHit {
                rel_path: row.get(0)?,
                start_line: row.get::<_, i64>(1)?.max(1) as usize,
                end_line: row.get::<_, i64>(2)?.max(1) as usize,
                symbol: row.get(3)?,
                snippet: first_meaningful_lines(&content, 6),
                score: (1.0 / (1.0 + (-rank).max(0.0))) as f32,
                source: "fts5".into(),
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub async fn embed_missing_chunks(
        &mut self,
        cfg: &EmbeddingConfig,
        max_chunks: usize,
    ) -> Result<usize> {
        let missing: Vec<(i64, String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT c.id, c.rel_path, c.content
                 FROM code_chunks c
                 LEFT JOIN chunk_embeddings e ON e.chunk_id = c.id AND e.model = ?1
                 WHERE e.chunk_id IS NULL
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![cfg.model, max_chunks.max(1) as i64], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            rows.flatten().collect()
        };
        if missing.is_empty() {
            return Ok(0);
        }
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(20))
            .build()?;
        let mut fetched: Vec<(i64, Vec<f32>)> = Vec::new();
        for (chunk_id, rel_path, content) in missing {
            let text = format!("File: {rel_path}\n{content}");
            if let Ok(vec) = request_embedding(&client, cfg, &text).await {
                if !vec.is_empty() {
                    fetched.push((chunk_id, vec));
                }
            }
        }
        let mut count = 0usize;
        if !fetched.is_empty() {
            let tx = self.conn.transaction()?;
            for (chunk_id, vec) in fetched {
                let blob = encode_f32_blob(&vec);
                tx.execute(
                    "INSERT OR REPLACE INTO chunk_embeddings (chunk_id, model, dims, vector)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![chunk_id, cfg.model, vec.len() as i64, blob],
                )?;
                count += 1;
            }
            tx.commit()?;
        }
        Ok(count)
    }

    pub async fn search_hybrid(
        &mut self,
        query: &str,
        limit: usize,
        embed_cfg: Option<&EmbeddingConfig>,
    ) -> Vec<CodeSearchHit> {
        let fts_hits = self.search_fts(query, limit.saturating_mul(2).max(12));
        let Some(cfg) = embed_cfg else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        let Ok(client) = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()
        else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        let Ok(query_vec) = request_embedding(&client, cfg, query).await else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        if query_vec.is_empty() {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        }

        let mut vec_candidates: Vec<(f32, CodeSearchHit)> = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT c.rel_path, c.start_line, c.end_line, c.symbol, c.content, e.vector
             FROM chunk_embeddings e
             JOIN code_chunks c ON c.id = e.chunk_id
             WHERE e.model = ?1",
        ) {
            if let Ok(rows) = stmt.query_map(params![cfg.model], |row| {
                let blob: Vec<u8> = row.get(5)?;
                let content: String = row.get(4)?;
                Ok((
                    blob,
                    CodeSearchHit {
                        rel_path: row.get(0)?,
                        start_line: row.get::<_, i64>(1)?.max(1) as usize,
                        end_line: row.get::<_, i64>(2)?.max(1) as usize,
                        symbol: row.get(3)?,
                        snippet: first_meaningful_lines(&content, 6),
                        score: 0.0,
                        source: "embedding".into(),
                    },
                ))
            }) {
                for (blob, mut hit) in rows.flatten() {
                    let vec = decode_f32_blob(&blob);
                    let sim = cosine_similarity(&query_vec, &vec);
                    if sim > 0.1 {
                        hit.score = sim;
                        vec_candidates.push((sim, hit));
                    }
                }
            }
        }
        vec_candidates.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let vec_hits: Vec<CodeSearchHit> = vec_candidates
            .into_iter()
            .take(limit.saturating_mul(2).max(12))
            .map(|(_, h)| h)
            .collect();

        fuse_rrf(&fts_hits, &vec_hits, limit.max(1))
    }
}

pub fn fuse_rrf(
    fts_hits: &[CodeSearchHit],
    vec_hits: &[CodeSearchHit],
    limit: usize,
) -> Vec<CodeSearchHit> {
    const K: f32 = 60.0;
    let mut by_key: HashMap<(String, usize), (f32, CodeSearchHit, bool, bool)> = HashMap::new();
    for (rank, hit) in fts_hits.iter().enumerate() {
        let key = (hit.rel_path.clone(), hit.start_line);
        let rrf = 1.0 / (K + rank as f32 + 1.0);
        let entry = by_key
            .entry(key)
            .or_insert_with(|| (0.0, hit.clone(), false, false));
        entry.0 += rrf;
        entry.2 = true;
    }
    for (rank, hit) in vec_hits.iter().enumerate() {
        let key = (hit.rel_path.clone(), hit.start_line);
        let rrf = 1.0 / (K + rank as f32 + 1.0);
        let entry = by_key
            .entry(key)
            .or_insert_with(|| (0.0, hit.clone(), false, false));
        entry.0 += rrf;
        entry.3 = true;
    }
    let mut merged: Vec<CodeSearchHit> = by_key
        .into_values()
        .map(|(score, mut hit, in_fts, in_vec)| {
            hit.score = score;
            hit.source = match (in_fts, in_vec) {
                (true, true) => "hybrid".into(),
                (true, false) => "fts5".into(),
                (false, true) => "embedding".into(),
                (false, false) => "unknown".into(),
            };
            hit
        })
        .collect();
    merged.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    merged.truncate(limit);
    merged
}

fn delete_file_chunks(conn: &Connection, rel_path: &str) -> Result<()> {
    let mut stmt = conn.prepare("SELECT id FROM code_chunks WHERE rel_path = ?1")?;
    let ids: Vec<i64> = stmt
        .query_map(params![rel_path], |row| row.get(0))?
        .flatten()
        .collect();
    for id in ids {
        conn.execute("DELETE FROM code_chunks_fts WHERE rowid = ?1", params![id])?;
        conn.execute("DELETE FROM chunk_embeddings WHERE chunk_id = ?1", params![id])?;
    }
    conn.execute("DELETE FROM code_chunks WHERE rel_path = ?1", params![rel_path])?;
    Ok(())
}

fn is_source_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "py"
            | "go"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "hpp"
            | "java"
            | "kt"
            | "swift"
            | "rb"
            | "toml"
            | "yaml"
            | "yml"
            | "json"
            | "md"
            | "sql"
            | "sh"
    )
}

fn extract_leading_symbol(lines: &[&str]) -> String {
    for line in lines {
        let trimmed = line.trim();
        for kw in [
            "pub fn ",
            "pub async fn ",
            "fn ",
            "async fn ",
            "pub struct ",
            "struct ",
            "pub enum ",
            "enum ",
            "impl ",
            "trait ",
            "export function ",
            "export class ",
            "function ",
            "class ",
            "def ",
            "func ",
        ] {
            if let Some(rest) = trimmed.strip_prefix(kw) {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    return name;
                }
            }
        }
    }
    String::new()
}

fn split_into_code_chunks(
    _rel_path: &str,
    content: &str,
) -> Vec<(usize, usize, String, String)> {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let step = CHUNK_LINES.saturating_sub(CHUNK_OVERLAP).max(1);
    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < lines.len() {
        let end = (start + CHUNK_LINES).min(lines.len());
        let slice = &lines[start..end];
        let symbol = extract_leading_symbol(slice);
        let body = slice.join("\n");
        chunks.push((start + 1, end, symbol, body));
        if end >= lines.len() {
            break;
        }
        start += step;
    }
    chunks
}

fn first_meaningful_lines(content: &str, max_lines: usize) -> String {
    content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(max_lines)
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_fts_query(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::trim)
        .filter(|s| s.len() >= 2)
        .take(12)
        .map(|s| format!("\"{}\"", s.replace('"', "")))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

fn encode_f32_blob(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for &f in vec {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

fn decode_f32_blob(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom > 0.0 {
        dot / denom
    } else {
        0.0
    }
}

async fn request_embedding(
    client: &reqwest::Client,
    cfg: &EmbeddingConfig,
    input: &str,
) -> Result<Vec<f32>> {
    let base = cfg.api_base.trim().trim_end_matches('/');
    let is_ollama = base.ends_with("/api/embeddings") || base.contains(":11434");
    let url = if base.ends_with("/embeddings") {
        base.to_string()
    } else if is_ollama {
        format!("{base}/api/embeddings")
    } else {
        format!("{base}/embeddings")
    };
    let body = if is_ollama {
        serde_json::json!({ "model": cfg.model, "prompt": input })
    } else {
        serde_json::json!({ "model": cfg.model, "input": input })
    };
    let mut req = client.post(url).json(&body);
    if let Some(key) = &cfg.api_key {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await?;
    if !resp.status().is_success() {
        bail!("Embedding API returned {}", resp.status());
    }
    let val: serde_json::Value = resp.json().await?;
    let arr = val
        .get("embedding")
        .or_else(|| val.pointer("/data/0/embedding"))
        .and_then(|v| v.as_array())
        .context("Missing embedding vector in response")?;
    Ok(arr
        .iter()
        .filter_map(|v| v.as_f64().map(|f| f as f32))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn codebase_index_syncs_searches_updates_and_removes() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("idx.sqlite");
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(
            ws.join("src/auth.rs"),
            "pub fn refresh_oauth_token() -> bool { true }\n",
        )
        .unwrap();

        let mut index = CodebaseIndex::open(&db).unwrap();
        let s1 = index.sync_workspace(&ws).unwrap();
        assert_eq!(s1.files_scanned, 1);
        assert_eq!(s1.files_indexed, 1);
        let hits = index.search_fts("refresh_oauth_token", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel_path, "src/auth.rs");
        assert_eq!(hits[0].symbol, "refresh_oauth_token");

        std::fs::remove_file(ws.join("src/auth.rs")).unwrap();
        let s2 = index.sync_workspace(&ws).unwrap();
        assert_eq!(s2.files_removed, 1);
        assert!(index.search_fts("refresh_oauth_token", 10).is_empty());
    }

    #[test]
    fn rrf_fusion_prefers_overlapping_hits() {
        let h1 = CodeSearchHit {
            rel_path: "a.rs".into(),
            start_line: 1,
            end_line: 20,
            symbol: "foo".into(),
            snippet: "fn foo()".into(),
            score: 0.9,
            source: "fts5".into(),
        };
        let h2 = CodeSearchHit {
            rel_path: "b.rs".into(),
            start_line: 10,
            end_line: 40,
            symbol: "bar".into(),
            snippet: "fn bar()".into(),
            score: 0.8,
            source: "embedding".into(),
        };
        let mut h1_vec = h1.clone();
        h1_vec.source = "embedding".into();
        let fused = fuse_rrf(&[h1], &[h2, h1_vec], 5);
        assert_eq!(fused[0].rel_path, "a.rs");
        assert_eq!(fused[0].source, "hybrid");
    }
}
