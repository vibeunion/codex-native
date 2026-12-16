//! Incremental SQLite FTS5 + optional local embedding hybrid RAG index for workspace codebases.

use anyhow::{bail, Context, Result};
use rusqlite::{params, params_from_iter, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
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
const EMBED_BATCH_SIZE: usize = 16;
const OLLAMA_EMBED_CONCURRENCY: usize = 4;

#[derive(Copy, Clone, Debug)]
struct MinScoredChunk(f32, i64);

impl PartialEq for MinScoredChunk {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits() && self.1 == other.1
    }
}

impl Eq for MinScoredChunk {}

impl PartialOrd for MinScoredChunk {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for MinScoredChunk {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse score ordering so BinaryHeap keeps the smallest top-k item on top.
        other
            .0
            .total_cmp(&self.0)
            .then_with(|| self.1.cmp(&other.1))
    }
}

#[cfg(unix)]
fn set_private_dir_perms(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[cfg(unix)]
fn set_private_db_perms(db_path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let perm = std::fs::Permissions::from_mode(0o600);
    let _ = std::fs::set_permissions(db_path, perm.clone());
    for suffix in ["-wal", "-shm"] {
        let mut os = db_path.as_os_str().to_os_string();
        os.push(suffix);
        let sidecar = PathBuf::from(os);
        if sidecar.exists() {
            let _ = std::fs::set_permissions(sidecar, perm.clone());
        }
    }
}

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
    conn: Arc<Mutex<Connection>>,
}

impl CodebaseIndex {
    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| anyhow::anyhow!("CodebaseIndex SQLite mutex poisoned"))
    }

    pub fn db_path_for_workspace(workspace: &Path) -> PathBuf {
        let canon = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
        let mut hasher = Sha256::new();
        hasher.update(canon.to_string_lossy().as_bytes());
        let digest = hasher.finalize();
        let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        cnx_providers::codex_config::default_managed_data_dir()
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
            #[cfg(unix)]
            set_private_dir_perms(parent).with_context(|| {
                format!(
                    "Failed to set permissions on code index directory {}",
                    parent.display()
                )
            })?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open code index {}", db_path.display()))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 5000;
            PRAGMA temp_store = MEMORY;
            PRAGMA cache_size = -8000;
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
            CREATE INDEX IF NOT EXISTS idx_chunk_embeddings_model
                ON chunk_embeddings(model, chunk_id);
            ",
        )
        .context("Failed to initialize codebase index schema")?;
        #[cfg(unix)]
        set_private_db_perms(db_path);
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn sync_workspace(&mut self, workspace: &Path) -> Result<IndexSyncStats> {
        let mut stats = IndexSyncStats::default();
        let mut conn = self.lock_conn()?;
        let mut existing: HashMap<String, (i64, i64)> = HashMap::new();
        {
            let mut stmt =
                conn.prepare_cached("SELECT rel_path, mtime_secs, size_bytes FROM indexed_files")?;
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
        let mut seen = HashSet::with_capacity(existing.len());
        let mut stack = vec![workspace.to_path_buf()];
        let mut read_buf = Vec::with_capacity(64 * 1024);
        let mut probe = [0u8; 8192];

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if SKIP_DIRS.contains(&name) || (name.starts_with('.') && name != ".codex") {
                    continue;
                }
                let is_dir = ft.is_dir();
                if !is_dir && (!ft.is_file() || !is_source_file(&path)) {
                    continue;
                }
                let rel = path.strip_prefix(workspace).unwrap_or(&path);
                if ignore.is_ignored(rel, is_dir) {
                    continue;
                }
                if is_dir {
                    stack.push(path);
                    continue;
                }
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue;
                };
                if meta.len() > MAX_INDEX_FILE_BYTES {
                    continue;
                }
                stats.files_scanned += 1;
                let rel_lossy = rel.to_string_lossy();
                let rel_str = if rel_lossy.contains('\\') {
                    rel_lossy.replace('\\', "/")
                } else {
                    rel_lossy.into_owned()
                };
                let mtime_secs = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let size_bytes = meta.len() as i64;
                if existing.get(&rel_str) == Some(&(mtime_secs, size_bytes)) {
                    seen.insert(rel_str);
                    continue;
                }
                seen.insert(rel_str.clone());
                let Ok(mut file) = std::fs::File::open(&path) else {
                    continue;
                };
                use std::io::Read;
                let Ok(probe_n) = file.read(&mut probe) else {
                    continue;
                };
                if probe[..probe_n].contains(&0) {
                    continue;
                }
                read_buf.clear();
                read_buf.extend_from_slice(&probe[..probe_n]);
                if probe_n == probe.len() {
                    let remaining = MAX_INDEX_FILE_BYTES.saturating_sub(probe_n as u64);
                    if file.take(remaining).read_to_end(&mut read_buf).is_err() {
                        continue;
                    }
                }
                let Ok(content) = std::str::from_utf8(&read_buf) else {
                    continue;
                };

                delete_file_chunks(&tx, &rel_str)?;
                let chunks = split_into_code_chunks(&rel_str, content);
                {
                    let mut insert_chunk = tx.prepare_cached(
                        "INSERT INTO code_chunks (rel_path, start_line, end_line, symbol, content)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                    )?;
                    let mut insert_fts = tx.prepare_cached(
                        "INSERT INTO code_chunks_fts (rowid, rel_path, symbol, content)
                         VALUES (?1, ?2, ?3, ?4)",
                    )?;
                    for (start_line, end_line, symbol, body) in chunks {
                        insert_chunk.execute(params![
                            rel_str,
                            start_line as i64,
                            end_line as i64,
                            symbol,
                            body
                        ])?;
                        let rowid = tx.last_insert_rowid();
                        insert_fts.execute(params![rowid, rel_str, symbol, body])?;
                    }
                }
                tx.prepare_cached(
                    "INSERT INTO indexed_files (rel_path, mtime_secs, size_bytes)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(rel_path) DO UPDATE SET
                       mtime_secs = excluded.mtime_secs,
                       size_bytes = excluded.size_bytes",
                )?
                .execute(params![rel_str, mtime_secs, size_bytes])?;
                stats.files_indexed += 1;
            }
        }

        for rel_path in existing.keys() {
            if seen.contains(rel_path) {
                continue;
            }
            delete_file_chunks(&tx, rel_path)?;
            tx.prepare_cached("DELETE FROM indexed_files WHERE rel_path = ?1")?
                .execute(params![rel_path])?;
            stats.files_removed += 1;
        }
        tx.commit()?;

        let total_chunks: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM code_chunks")?
            .query_row([], |row| row.get(0))
            .unwrap_or(0);
        stats.total_chunks = total_chunks.max(0) as usize;
        Ok(stats)
    }

    pub fn stats(&self) -> IndexSyncStats {
        let Ok(conn) = self.lock_conn() else {
            return IndexSyncStats::default();
        };
        let files_scanned: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM indexed_files")
            .and_then(|mut s| s.query_row([], |row| row.get(0)))
            .unwrap_or(0);
        let total_chunks: i64 = conn
            .prepare_cached("SELECT COUNT(*) FROM code_chunks")
            .and_then(|mut s| s.query_row([], |row| row.get(0)))
            .unwrap_or(0);
        IndexSyncStats {
            files_scanned: files_scanned.max(0) as usize,
            files_indexed: 0,
            files_removed: 0,
            total_chunks: total_chunks.max(0) as usize,
        }
    }

    fn search_fts_on_conn(conn: &Connection, query: &str, limit: usize) -> Vec<CodeSearchHit> {
        let Some(fts_q) = build_fts_query(query) else {
            return Vec::new();
        };
        let lim = limit.clamp(1, 50) as i64;
        let Ok(mut stmt) = conn.prepare_cached(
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

    pub fn search_fts(&self, query: &str, limit: usize) -> Vec<CodeSearchHit> {
        let Ok(conn) = self.lock_conn() else {
            return Vec::new();
        };
        Self::search_fts_on_conn(&conn, query, limit)
    }

    pub async fn embed_missing_chunks(
        &mut self,
        cfg: &EmbeddingConfig,
        max_chunks: usize,
    ) -> Result<usize> {
        let conn_arc = Arc::clone(&self.conn);
        let model = cfg.model.clone();
        let limit = max_chunks.max(1) as i64;
        let missing: Vec<(i64, String, String)> =
            tokio::task::spawn_blocking(move || -> Result<_> {
                let conn = conn_arc
                    .lock()
                    .map_err(|_| anyhow::anyhow!("CodebaseIndex SQLite mutex poisoned"))?;
                let mut stmt = conn.prepare_cached(
                    "SELECT c.id, c.rel_path, c.content
                 FROM code_chunks c
                 LEFT JOIN chunk_embeddings e ON e.chunk_id = c.id AND e.model = ?1
                 WHERE e.chunk_id IS NULL
                 LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![model, limit], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
                Ok(rows.flatten().collect())
            })
            .await
            .context("embed_missing_chunks query task panicked")??;
        if missing.is_empty() {
            return Ok(0);
        }
        let client = cnx_providers::proxy::default_http_client(20, 10)?;
        let (_, is_ollama) = embeddings_endpoint_and_is_ollama(cfg);
        let mut fetched: Vec<(i64, Vec<f32>)> = Vec::new();
        for batch in missing.chunks(EMBED_BATCH_SIZE) {
            if !is_ollama {
                let inputs: Vec<String> = batch
                    .iter()
                    .map(|(_, rel_path, content)| format!("File: {rel_path}\n{content}"))
                    .collect();
                if let Ok(vecs) = request_embeddings_batch(&client, cfg, &inputs).await {
                    if vecs.len() == batch.len() {
                        for ((chunk_id, _, _), vec) in batch.iter().zip(vecs) {
                            if !vec.is_empty() {
                                fetched.push((*chunk_id, vec));
                            }
                        }
                        continue;
                    }
                }
            }
            for sub in batch.chunks(OLLAMA_EMBED_CONCURRENCY) {
                let mut join_set = tokio::task::JoinSet::new();
                for (chunk_id, rel_path, content) in sub {
                    let c = client.clone();
                    let cfg_c = cfg.clone();
                    let text = format!("File: {rel_path}\n{content}");
                    let id = *chunk_id;
                    join_set.spawn(async move {
                        let res = request_embedding(&c, &cfg_c, &text).await;
                        (id, res)
                    });
                }
                while let Some(joined) = join_set.join_next().await {
                    if let Ok((chunk_id, Ok(vec))) = joined {
                        if !vec.is_empty() {
                            fetched.push((chunk_id, vec));
                        }
                    }
                }
            }
        }
        if fetched.is_empty() {
            return Ok(0);
        }
        let conn_arc = Arc::clone(&self.conn);
        let model = cfg.model.clone();
        let count = tokio::task::spawn_blocking(move || -> Result<usize> {
            let mut conn = conn_arc
                .lock()
                .map_err(|_| anyhow::anyhow!("CodebaseIndex SQLite mutex poisoned"))?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut count = 0usize;
            {
                let mut insert_stmt = tx.prepare_cached(
                    "INSERT OR REPLACE INTO chunk_embeddings (chunk_id, model, dims, vector)
                     VALUES (?1, ?2, ?3, ?4)",
                )?;
                for (chunk_id, vec) in fetched {
                    let blob = encode_f32_blob(&vec);
                    insert_stmt.execute(params![chunk_id, model, vec.len() as i64, blob])?;
                    count += 1;
                }
            }
            tx.commit()?;
            Ok(count)
        })
        .await
        .context("embed_missing_chunks write task panicked")??;
        Ok(count)
    }

    fn top_vector_hits_on_conn(
        conn: &Connection,
        model: &str,
        query_vec: &[f32],
        top_k: usize,
    ) -> Vec<CodeSearchHit> {
        let query_norm = query_vec.iter().map(|x| x * x).sum::<f32>().sqrt();
        if query_norm == 0.0 || top_k == 0 {
            return Vec::new();
        }
        let mut heap: BinaryHeap<MinScoredChunk> =
            BinaryHeap::with_capacity(top_k.saturating_add(1));
        if let Ok(mut stmt) =
            conn.prepare_cached("SELECT chunk_id, vector FROM chunk_embeddings WHERE model = ?1")
        {
            if let Ok(mut rows) = stmt.query(params![model]) {
                while let Ok(Some(row)) = rows.next() {
                    let Ok(chunk_id) = row.get::<_, i64>(0) else {
                        continue;
                    };
                    let Some(blob) = row.get_ref(1).ok().and_then(|v| v.as_blob().ok()) else {
                        continue;
                    };
                    let sim = cosine_similarity_blob(query_vec, query_norm, blob);
                    if !sim.is_finite() || sim <= 0.1 {
                        continue;
                    }
                    if heap.len() < top_k {
                        heap.push(MinScoredChunk(sim, chunk_id));
                    } else if let Some(min_top) = heap.peek() {
                        if sim.total_cmp(&min_top.0) == Ordering::Greater {
                            heap.pop();
                            heap.push(MinScoredChunk(sim, chunk_id));
                        }
                    }
                }
            }
        }
        if heap.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(f32, i64)> = heap.into_iter().map(|m| (m.0, m.1)).collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));

        let placeholders = std::iter::repeat_n("?", scored.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT id, rel_path, start_line, end_line, symbol, content
             FROM code_chunks
             WHERE id IN ({placeholders})"
        );
        let mut by_id: HashMap<i64, (String, usize, usize, String, String)> =
            HashMap::with_capacity(scored.len());
        if let Ok(mut stmt) = conn.prepare(&sql) {
            if let Ok(rows) =
                stmt.query_map(params_from_iter(scored.iter().map(|(_, id)| *id)), |row| {
                    let id: i64 = row.get(0)?;
                    let rel_path: String = row.get(1)?;
                    let start_line = row.get::<_, i64>(2)?.max(1) as usize;
                    let end_line = row.get::<_, i64>(3)?.max(1) as usize;
                    let symbol: String = row.get(4)?;
                    let content: String = row.get(5)?;
                    Ok((id, rel_path, start_line, end_line, symbol, content))
                })
            {
                for (id, rel_path, start_line, end_line, symbol, content) in rows.flatten() {
                    by_id.insert(id, (rel_path, start_line, end_line, symbol, content));
                }
            }
        }

        let mut vec_hits = Vec::with_capacity(scored.len());
        for (sim, chunk_id) in scored {
            if let Some((rel_path, start_line, end_line, symbol, content)) = by_id.get(&chunk_id) {
                vec_hits.push(CodeSearchHit {
                    rel_path: rel_path.clone(),
                    start_line: *start_line,
                    end_line: *end_line,
                    symbol: symbol.clone(),
                    snippet: first_meaningful_lines(content, 6),
                    score: sim,
                    source: "embedding".into(),
                });
            }
        }
        vec_hits
    }

    #[cfg(test)]
    fn top_vector_hits(&self, model: &str, query_vec: &[f32], top_k: usize) -> Vec<CodeSearchHit> {
        let Ok(conn) = self.lock_conn() else {
            return Vec::new();
        };
        Self::top_vector_hits_on_conn(&conn, model, query_vec, top_k)
    }

    pub async fn search_hybrid(
        &mut self,
        query: &str,
        limit: usize,
        embed_cfg: Option<&EmbeddingConfig>,
    ) -> Vec<CodeSearchHit> {
        let fts_limit = limit.saturating_mul(2).max(12);
        let conn_arc = Arc::clone(&self.conn);
        let query_owned = query.to_string();
        let fts_hits = tokio::task::spawn_blocking(move || {
            let Ok(conn) = conn_arc.lock() else {
                return Vec::new();
            };
            Self::search_fts_on_conn(&conn, &query_owned, fts_limit)
        })
        .await
        .unwrap_or_default();

        let Some(cfg) = embed_cfg else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        let Ok(client) = cnx_providers::proxy::default_http_client(12, 10) else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        let Ok(query_vec) = request_embedding(&client, cfg, query).await else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        if query_vec.is_empty() {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        }

        let top_k = limit.saturating_mul(2).max(12);
        let conn_arc = Arc::clone(&self.conn);
        let model = cfg.model.clone();
        let vec_hits = tokio::task::spawn_blocking(move || {
            let Ok(conn) = conn_arc.lock() else {
                return Vec::new();
            };
            Self::top_vector_hits_on_conn(&conn, &model, &query_vec, top_k)
        })
        .await
        .unwrap_or_default();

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
    conn.prepare_cached(
        "DELETE FROM code_chunks_fts WHERE rowid IN (SELECT id FROM code_chunks WHERE rel_path = ?1)",
    )?
    .execute(params![rel_path])?;
    conn.prepare_cached(
        "DELETE FROM chunk_embeddings WHERE chunk_id IN (SELECT id FROM code_chunks WHERE rel_path = ?1)",
    )?
    .execute(params![rel_path])?;
    conn.prepare_cached("DELETE FROM code_chunks WHERE rel_path = ?1")?
        .execute(params![rel_path])?;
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

fn split_into_code_chunks(_rel_path: &str, content: &str) -> Vec<(usize, usize, String, String)> {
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

pub(crate) fn encode_f32_blob(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for &f in vec {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

#[cfg(test)]
fn decode_f32_blob(blob: &[u8]) -> Vec<f32> {
    let (chunks, _) = blob.as_chunks::<4>();
    chunks.iter().map(|&c| f32::from_le_bytes(c)).collect()
}

#[cfg(test)]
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

pub(crate) fn cosine_similarity_blob(query: &[f32], query_norm: f32, blob: &[u8]) -> f32 {
    if query.is_empty() || query_norm == 0.0 || blob.len() != query.len() * 4 {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut nb = 0.0f32;
    let (chunks, _) = blob.as_chunks::<4>();
    for (&q, &chunk) in query.iter().zip(chunks.iter()) {
        let v = f32::from_le_bytes(chunk);
        dot += q * v;
        nb += v * v;
    }
    let denom = query_norm * nb.sqrt();
    if denom > 0.0 {
        dot / denom
    } else {
        0.0
    }
}

pub(crate) fn embeddings_endpoint_and_is_ollama(cfg: &EmbeddingConfig) -> (String, bool) {
    let base = cfg.api_base.trim().trim_end_matches('/');
    let is_ollama = base.ends_with("/api/embeddings") || base.contains(":11434");
    let url = if base.ends_with("/embeddings") {
        base.to_string()
    } else if is_ollama {
        format!("{base}/api/embeddings")
    } else {
        format!("{base}/embeddings")
    };
    (url, is_ollama)
}

pub(crate) async fn request_embeddings_batch(
    client: &reqwest::Client,
    cfg: &EmbeddingConfig,
    inputs: &[String],
) -> Result<Vec<Vec<f32>>> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let (url, is_ollama) = embeddings_endpoint_and_is_ollama(cfg);
    if is_ollama {
        bail!("Ollama /api/embeddings does not support batch input array");
    }
    let body = serde_json::json!({ "model": cfg.model, "input": inputs });
    let mut req = client.post(url).json(&body);
    if let Some(key) = &cfg.api_key {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await?;
    if !resp.status().is_success() {
        bail!("Embedding batch API returned {}", resp.status());
    }
    let text = cnx_providers::proxy::read_response_text_bounded(resp, 32 * 1024 * 1024)
        .await
        .context("Failed to read embedding batch API response")?;
    let val: serde_json::Value =
        serde_json::from_str(&text).context("Invalid JSON from embedding batch API")?;
    let data = val
        .get("data")
        .and_then(|v| v.as_array())
        .context("Missing data array in batch embedding response")?;
    let mut indexed: Vec<(usize, Vec<f32>)> = Vec::with_capacity(data.len());
    for (pos, item) in data.iter().enumerate() {
        let idx = item
            .get("index")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(pos);
        let arr = item
            .get("embedding")
            .and_then(|v| v.as_array())
            .context("Missing embedding array in batch item")?;
        let vec: Vec<f32> = arr
            .iter()
            .filter_map(|v| v.as_f64().map(|f| f as f32))
            .collect();
        indexed.push((idx, vec));
    }
    indexed.sort_by_key(|(idx, _)| *idx);
    Ok(indexed.into_iter().map(|(_, vec)| vec).collect())
}

pub(crate) async fn request_embedding(
    client: &reqwest::Client,
    cfg: &EmbeddingConfig,
    input: &str,
) -> Result<Vec<f32>> {
    let (url, is_ollama) = embeddings_endpoint_and_is_ollama(cfg);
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
    let text = cnx_providers::proxy::read_response_text_bounded(resp, 16 * 1024 * 1024)
        .await
        .context("Failed to read embedding API response")?;
    let val: serde_json::Value =
        serde_json::from_str(&text).context("Invalid JSON from embedding API")?;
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

    #[test]
    fn two_stage_blob_cosine_matches_decoded_and_selects_top_k() {
        let q = [0.6f32, 0.8f32, 0.0f32];
        let v1 = [0.6f32, 0.8f32, 0.0f32];
        let v2 = [0.1f32, 0.2f32, 0.9f32];
        let b1 = encode_f32_blob(&v1);
        let q_norm = q.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!(
            (cosine_similarity_blob(&q, q_norm, &b1)
                - cosine_similarity(&q, &decode_f32_blob(&b1)))
            .abs()
                < 1e-5
        );

        let dir = tempdir().unwrap();
        let db = dir.path().join("vec.sqlite");
        let mut index = CodebaseIndex::open(&db).unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(ws.join("src/a.rs"), "pub fn best_match() {}\n").unwrap();
        std::fs::write(ws.join("src/b.rs"), "pub fn weaker_match() {}\n").unwrap();
        std::fs::write(ws.join("src/c.rs"), "pub fn mid_match() {}\n").unwrap();
        std::fs::write(ws.join("src/d.rs"), "pub fn noise_match() {}\n").unwrap();
        index.sync_workspace(&ws).unwrap();

        let id_of = |conn: &Connection, rel: &str| -> i64 {
            conn.query_row(
                "SELECT id FROM code_chunks WHERE rel_path = ?1",
                params![rel],
                |r| r.get(0),
            )
            .unwrap()
        };
        {
            let conn = index.conn.lock().unwrap();
            let has_idx: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_chunk_embeddings_model'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(has_idx, 1);

            let id_a = id_of(&conn, "src/a.rs");
            let id_b = id_of(&conn, "src/b.rs");
            let id_c = id_of(&conn, "src/c.rs");
            let id_d = id_of(&conn, "src/d.rs");
            let v_mid = [0.5f32, 0.7f32, 0.5f32];
            let v_noise = [0.0f32, 0.0f32, 1.0f32];
            for (id, blob) in [
                (id_a, b1),
                (id_b, encode_f32_blob(&v2)),
                (id_c, encode_f32_blob(&v_mid)),
                (id_d, encode_f32_blob(&v_noise)),
            ] {
                conn.execute(
                    "INSERT INTO chunk_embeddings (chunk_id, model, dims, vector) VALUES (?1, 'm', 3, ?2)",
                    params![id, blob],
                )
                .unwrap();
            }
        }

        let top = index.top_vector_hits("m", &q, 2);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].rel_path, "src/a.rs");
        assert_eq!(top[1].rel_path, "src/c.rs");
        assert!(top[0].score > top[1].score);
    }
}
