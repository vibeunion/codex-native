//! Pure-Rust SQLite FTS5 (+ optional BYOK Embedding RRF) Reference Docs & Repo Wiki engine.
//!
//! Designed specifically for Coding Agents:
//! - Isolated from `CodebaseIndex` so third-party docs, PDFs/Office specs, saved deliverables,
//!   and `.codex/wiki/*.md` Knowledge Cards never pollute workspace code search.
//! - Zero WebView, zero bundled ONNX/Embedding model weights, zero UI-thread disk/SQLite I/O.
//! - Preserves API Prompt Caching by exposing only a compact static catalog (`<= 700` chars)
//!   while serving full sections on demand via `kb_list_sources`, `kb_search`, and `kb_read_section`.

pub mod chunker;
pub mod flywheel;
pub mod ingest;
pub mod inspect;
pub mod tools;

use crate::codebase_index::{
    cosine_similarity_blob, embeddings_endpoint_and_is_ollama, encode_f32_blob, request_embedding,
    request_embeddings_batch, EmbeddingConfig,
};
use anyhow::{Context, Result};
use chunker::chunk_document_by_headings;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_CHUNK_TARGET_CHARS: usize = 1_400;
const KB_EMBED_BATCH_SIZE: usize = 16;
const KB_OLLAMA_CONCURRENCY: usize = 4;

fn default_doc_kind() -> String {
    "web".into()
}

fn default_doc_scope() -> String {
    "global".into()
}

fn default_one() -> usize {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedDocEntry {
    pub slug: String,
    pub title: String,
    pub url: String,
    pub fetched_at: u64,
    pub char_count: usize,
    #[serde(default = "default_doc_kind")]
    pub kind: String,
    #[serde(default = "default_doc_scope")]
    pub scope: String,
    #[serde(default)]
    pub workspace_key: String,
    #[serde(default = "default_one")]
    pub doc_count: usize,
    #[serde(default = "default_one")]
    pub chunk_count: usize,
}

impl CachedDocEntry {
    pub fn kind_badge(&self) -> &'static str {
        match self.kind.as_str() {
            "llms_txt" => "llms.txt",
            "local_path" => "Local",
            "artifact" => "Artifact",
            "wiki" => "Wiki",
            _ => "Web",
        }
    }

    pub fn is_workspace_scoped(&self) -> bool {
        self.scope == "workspace"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnowledgeDocumentInput {
    pub doc_path: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeChunkHit {
    pub chunk_id: i64,
    pub source_slug: String,
    pub source_title: String,
    pub kind: String,
    pub doc_path: String,
    pub heading_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub snippet: String,
    pub score: f32,
    pub match_mode: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeSectionView {
    pub chunk_id: i64,
    pub source_slug: String,
    pub source_title: String,
    pub doc_path: String,
    pub heading_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub content: String,
    pub prev_chunk_id: Option<i64>,
    pub next_chunk_id: Option<i64>,
}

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
        other
            .0
            .total_cmp(&self.0)
            .then_with(|| self.1.cmp(&other.1))
    }
}

pub fn default_docs_cache_dir() -> PathBuf {
    cnx_protocol::paths::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("docs_cache")
}

pub fn default_knowledge_db_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("knowledge.sqlite")
}

pub fn sanitize_doc_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch.is_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let clean = out.trim_matches('-').to_string();
    if clean.is_empty() {
        "doc".into()
    } else {
        clean.chars().take(48).collect()
    }
}

pub fn workspace_scope_key(workspace: &Path) -> String {
    let canon = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canon.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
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

pub struct KnowledgeIndex {
    conn: Arc<Mutex<Connection>>,
    cache_dir: PathBuf,
}

impl KnowledgeIndex {
    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| anyhow::anyhow!("KnowledgeIndex SQLite mutex poisoned"))
    }

    pub fn open_default() -> Result<Self> {
        Self::open_in_cache_dir(&default_docs_cache_dir())
    }

    pub fn open_in_cache_dir(cache_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(cache_dir).with_context(|| {
            format!(
                "Failed to create knowledge cache dir {}",
                cache_dir.display()
            )
        })?;
        let db_path = default_knowledge_db_path(cache_dir);
        let conn = Connection::open(&db_path)
            .with_context(|| format!("Failed to open knowledge index {}", db_path.display()))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 5000;
            PRAGMA temp_store = MEMORY;
            PRAGMA cache_size = -8000;
            CREATE TABLE IF NOT EXISTS kb_sources (
                source_key TEXT PRIMARY KEY,
                slug TEXT NOT NULL,
                title TEXT NOT NULL,
                origin TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'web',
                scope TEXT NOT NULL DEFAULT 'global',
                workspace_key TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL,
                char_count INTEGER NOT NULL DEFAULT 0,
                doc_count INTEGER NOT NULL DEFAULT 1,
                chunk_count INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_kb_sources_slug ON kb_sources(slug);
            CREATE INDEX IF NOT EXISTS idx_kb_sources_scope ON kb_sources(scope, workspace_key);
            CREATE TABLE IF NOT EXISTS kb_chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_key TEXT NOT NULL,
                source_slug TEXT NOT NULL,
                doc_path TEXT NOT NULL,
                heading_path TEXT NOT NULL DEFAULT '',
                start_line INTEGER NOT NULL DEFAULT 1,
                end_line INTEGER NOT NULL DEFAULT 1,
                content TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_kb_chunks_source_key ON kb_chunks(source_key, id);
            CREATE INDEX IF NOT EXISTS idx_kb_chunks_slug ON kb_chunks(source_slug, id);
            CREATE VIRTUAL TABLE IF NOT EXISTS kb_chunks_fts USING fts5(
                source_slug,
                heading_path,
                doc_path,
                content,
                tokenize = 'unicode61 tokenchars ''_-:/'''
            );
            CREATE TABLE IF NOT EXISTS kb_chunk_embeddings (
                chunk_id INTEGER NOT NULL,
                model TEXT NOT NULL,
                dims INTEGER NOT NULL,
                vector BLOB NOT NULL,
                PRIMARY KEY (chunk_id, model)
            );
            CREATE INDEX IF NOT EXISTS idx_kb_chunk_embeddings_model
                ON kb_chunk_embeddings(model, chunk_id);
            ",
        )
        .context("Failed to initialize knowledge index schema")?;
        #[cfg(unix)]
        set_private_db_perms(&db_path);

        let idx = Self {
            conn: Arc::new(Mutex::new(conn)),
            cache_dir: cache_dir.to_path_buf(),
        };
        let _ = idx.migrate_legacy_json_docs();
        Ok(idx)
    }

    fn make_source_key(slug: &str, scope: &str, workspace_key: &str) -> String {
        if scope == "workspace" && !workspace_key.is_empty() {
            format!("ws:{workspace_key}:{slug}")
        } else {
            format!("global:{slug}")
        }
    }

    /// Seamlessly import any legacy `<slug>.json` + `<slug>.txt` files from `docs_cache`
    /// that have not yet been indexed into `knowledge.sqlite`.
    fn migrate_legacy_json_docs(&self) -> Result<usize> {
        let Ok(rd) = std::fs::read_dir(&self.cache_dir) else {
            return Ok(0);
        };
        let mut legacy = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw_json) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<CachedDocEntry>(&raw_json) else {
                continue;
            };
            let txt_path = self.cache_dir.join(format!("{}.txt", meta.slug));
            let Ok(raw_txt) = std::fs::read_to_string(&txt_path) else {
                continue;
            };
            legacy.push((meta, raw_txt));
        }
        if legacy.is_empty() {
            return Ok(0);
        }

        let existing_keys: std::collections::HashSet<String> = {
            let conn = self.lock_conn()?;
            let mut stmt = conn.prepare_cached("SELECT source_key FROM kb_sources")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.flatten().collect()
        };

        let mut migrated = 0usize;
        for (meta, raw_txt) in legacy {
            let slug = sanitize_doc_slug(&meta.slug);
            let key = Self::make_source_key(&slug, "global", "");
            if existing_keys.contains(&key) {
                continue;
            }
            let docs = vec![KnowledgeDocumentInput {
                doc_path: meta.url.clone(),
                content: raw_txt,
            }];
            let _ = self.upsert_source_documents_with_timestamp(
                &slug,
                &meta.title,
                &meta.url,
                "web",
                "global",
                None,
                &docs,
                Some(meta.fetched_at),
            )?;
            migrated += 1;
        }
        Ok(migrated)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_source_documents(
        &self,
        slug_raw: &str,
        title: &str,
        origin: &str,
        kind: &str,
        scope: &str,
        workspace: Option<&Path>,
        documents: &[KnowledgeDocumentInput],
    ) -> Result<CachedDocEntry> {
        self.upsert_source_documents_with_timestamp(
            slug_raw, title, origin, kind, scope, workspace, documents, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_source_documents_with_timestamp(
        &self,
        slug_raw: &str,
        title: &str,
        origin: &str,
        kind: &str,
        scope: &str,
        workspace: Option<&Path>,
        documents: &[KnowledgeDocumentInput],
        timestamp_override: Option<u64>,
    ) -> Result<CachedDocEntry> {
        let slug = sanitize_doc_slug(slug_raw);
        let normalized_scope = if scope == "workspace" && workspace.is_some() {
            "workspace"
        } else {
            "global"
        };
        let ws_key = if normalized_scope == "workspace" {
            workspace.map(workspace_scope_key).unwrap_or_default()
        } else {
            String::new()
        };
        let source_key = Self::make_source_key(&slug, normalized_scope, &ws_key);
        let clean_title = if title.trim().is_empty() {
            slug.clone()
        } else {
            title.trim().chars().take(140).collect()
        };
        let now = timestamp_override.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        });

        let mut all_chunks = Vec::new();
        let mut total_chars = 0usize;
        let mut non_empty_docs = 0usize;
        for doc in documents {
            let trimmed = doc.content.trim();
            if trimmed.is_empty() {
                continue;
            }
            non_empty_docs += 1;
            total_chars += trimmed.chars().count();
            let doc_chunks =
                chunk_document_by_headings(&doc.doc_path, trimmed, DEFAULT_CHUNK_TARGET_CHARS);
            all_chunks.extend(doc_chunks);
        }

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        delete_source_key_rows(&tx, &source_key)?;

        {
            let mut insert_chunk = tx.prepare_cached(
                "INSERT INTO kb_chunks (
                    source_key, source_slug, doc_path, heading_path, start_line, end_line, content
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut insert_fts = tx.prepare_cached(
                "INSERT INTO kb_chunks_fts (rowid, source_slug, heading_path, doc_path, content)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for ch in &all_chunks {
                insert_chunk.execute(params![
                    source_key,
                    slug,
                    ch.doc_path,
                    ch.heading_path,
                    ch.start_line as i64,
                    ch.end_line as i64,
                    ch.content
                ])?;
                let rowid = tx.last_insert_rowid();
                insert_fts.execute(params![
                    rowid,
                    slug,
                    ch.heading_path,
                    ch.doc_path,
                    ch.content
                ])?;
            }
        }

        let doc_count = non_empty_docs.max(1);
        let chunk_count = all_chunks.len();
        tx.prepare_cached(
            "INSERT INTO kb_sources (
                source_key, slug, title, origin, kind, scope, workspace_key,
                updated_at, char_count, doc_count, chunk_count
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(source_key) DO UPDATE SET
                slug = excluded.slug,
                title = excluded.title,
                origin = excluded.origin,
                kind = excluded.kind,
                scope = excluded.scope,
                workspace_key = excluded.workspace_key,
                updated_at = excluded.updated_at,
                char_count = excluded.char_count,
                doc_count = excluded.doc_count,
                chunk_count = excluded.chunk_count",
        )?
        .execute(params![
            source_key,
            slug,
            clean_title,
            origin.trim(),
            kind,
            normalized_scope,
            ws_key,
            now as i64,
            total_chars as i64,
            doc_count as i64,
            chunk_count as i64,
        ])?;
        tx.commit()?;

        Ok(CachedDocEntry {
            slug,
            title: clean_title,
            url: origin.trim().to_string(),
            fetched_at: now,
            char_count: total_chars,
            kind: kind.to_string(),
            scope: normalized_scope.to_string(),
            workspace_key: ws_key,
            doc_count,
            chunk_count,
        })
    }

    pub fn list_sources(&self, workspace: Option<&Path>) -> Vec<CachedDocEntry> {
        let Ok(conn) = self.lock_conn() else {
            return Vec::new();
        };
        let ws_key = workspace.map(workspace_scope_key).unwrap_or_default();
        let Ok(mut stmt) = conn.prepare_cached(
            "SELECT slug, title, origin, updated_at, char_count, kind, scope, workspace_key, doc_count, chunk_count
             FROM kb_sources
             WHERE scope = 'global' OR (scope = 'workspace' AND workspace_key = ?1)
             ORDER BY CASE WHEN scope = 'workspace' THEN 0 ELSE 1 END, updated_at DESC, slug ASC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![ws_key], |row| {
            Ok(CachedDocEntry {
                slug: row.get(0)?,
                title: row.get(1)?,
                url: row.get(2)?,
                fetched_at: row.get::<_, i64>(3)?.max(0) as u64,
                char_count: row.get::<_, i64>(4)?.max(0) as usize,
                kind: row.get(5)?,
                scope: row.get(6)?,
                workspace_key: row.get(7)?,
                doc_count: row.get::<_, i64>(8)?.max(1) as usize,
                chunk_count: row.get::<_, i64>(9)?.max(0) as usize,
            })
        }) else {
            return Vec::new();
        };
        // If both workspace and global have the same slug, keep both in UI or deduplicate?
        // Keeping both with scope badge lets users manage workspace override vs global cleanly.
        rows.flatten().collect()
    }

    pub fn delete_source(&self, slug_raw: &str, workspace: Option<&Path>) -> Result<bool> {
        let slug = sanitize_doc_slug(slug_raw);
        let ws_key = workspace.map(workspace_scope_key).unwrap_or_default();
        let mut conn = self.lock_conn()?;
        let keys: Vec<String> = {
            let mut stmt = conn.prepare_cached(
                "SELECT source_key FROM kb_sources
                 WHERE slug = ?1 AND (scope = 'global' OR (scope = 'workspace' AND workspace_key = ?2))",
            )?;
            let rows = stmt.query_map(params![slug, ws_key], |r| r.get::<_, String>(0))?;
            rows.flatten().collect()
        };
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut removed = false;
        for key in &keys {
            delete_source_key_rows(&tx, key)?;
            tx.prepare_cached("DELETE FROM kb_sources WHERE source_key = ?1")?
                .execute(params![key])?;
            removed = true;
        }
        tx.commit()?;

        // Clean up any legacy flat files in cache_dir as well.
        for ext in ["json", "txt"] {
            let p = self.cache_dir.join(format!("{slug}.{ext}"));
            if p.exists() {
                let _ = std::fs::remove_file(p);
                removed = true;
            }
        }
        Ok(removed)
    }

    pub fn load_source_text(
        &self,
        slug_raw: &str,
        workspace: Option<&Path>,
        max_chars: usize,
    ) -> Result<String> {
        let slug = sanitize_doc_slug(slug_raw);
        let ws_key = workspace.map(workspace_scope_key).unwrap_or_default();
        let conn = self.lock_conn()?;
        let source_key: Option<String> = conn
            .prepare_cached(
                "SELECT source_key FROM kb_sources
                 WHERE slug = ?1
                   AND (scope = 'global' OR (scope = 'workspace' AND workspace_key = ?2))
                 ORDER BY CASE WHEN scope = 'workspace' THEN 0 ELSE 1 END, updated_at DESC
                 LIMIT 1",
            )?
            .query_row(params![slug, ws_key], |r| r.get(0))
            .optional()?;
        let Some(key) = source_key else {
            anyhow::bail!("Knowledge source '{slug}' not found");
        };
        let mut stmt = conn.prepare_cached(
            "SELECT content FROM kb_chunks WHERE source_key = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![key], |r| r.get::<_, String>(0))?;
        let mut out = String::new();
        let mut count = 0usize;
        for chunk in rows.flatten() {
            if !out.is_empty() && count + 2 < max_chars {
                out.push_str("\n\n");
                count += 2;
            }
            for ch in chunk.chars() {
                if count >= max_chars {
                    return Ok(out);
                }
                out.push(ch);
                count += 1;
            }
        }
        Ok(out)
    }

    fn search_fts_on_conn(
        conn: &Connection,
        query: &str,
        source_slug: Option<&str>,
        kind_filter: Option<&str>,
        ws_key: &str,
        limit: usize,
    ) -> Vec<KnowledgeChunkHit> {
        let lim = limit.clamp(1, 50);
        let slug_filter = source_slug
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(sanitize_doc_slug);
        let kind_opt = kind_filter.map(str::trim).filter(|s| !s.is_empty());
        let mut hits: Vec<KnowledgeChunkHit> = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        if let Some(fts_q) = build_kb_fts_query(query) {
            if let Ok(mut stmt) = conn.prepare_cached(
                "SELECT c.id, c.source_slug, s.title, s.kind, c.doc_path, c.heading_path,
                        c.start_line, c.end_line, c.content,
                        bm25(kb_chunks_fts, 2.0, 10.0, 4.0, 1.0) AS rank
                 FROM kb_chunks_fts
                 JOIN kb_chunks c ON c.id = kb_chunks_fts.rowid
                 JOIN kb_sources s ON s.source_key = c.source_key
                 WHERE kb_chunks_fts MATCH ?1
                   AND (s.scope = 'global' OR (s.scope = 'workspace' AND s.workspace_key = ?2))
                   AND (?3 IS NULL OR c.source_slug = ?3)
                   AND (?4 IS NULL OR s.kind = ?4)
                 ORDER BY rank
                 LIMIT ?5",
            ) {
                if let Ok(rows) = stmt.query_map(
                    params![fts_q, ws_key, slug_filter, kind_opt, lim as i64],
                    |row| {
                        let content: String = row.get(8)?;
                        let rank: f64 = row.get(9).unwrap_or(0.0);
                        Ok(KnowledgeChunkHit {
                            chunk_id: row.get(0)?,
                            source_slug: row.get(1)?,
                            source_title: row.get(2)?,
                            kind: row.get(3)?,
                            doc_path: row.get(4)?,
                            heading_path: row.get(5)?,
                            start_line: row.get::<_, i64>(6)?.max(1) as usize,
                            end_line: row.get::<_, i64>(7)?.max(1) as usize,
                            snippet: summarize_chunk_snippet(&content, 520),
                            score: (1.0 / (1.0 + (-rank).max(0.0))) as f32,
                            match_mode: "fts5".into(),
                        })
                    },
                ) {
                    for hit in rows.flatten() {
                        seen_ids.insert(hit.chunk_id);
                        hits.push(hit);
                    }
                }
            }
        }

        // Substring / CJK fallback when FTS5 tokenization misses contiguous CJK phrases or symbols.
        if hits.len() < lim {
            let terms = extract_fallback_like_terms(query);
            for term in terms {
                if hits.len() >= lim {
                    break;
                }
                let pattern = format!("%{}%", escape_like(&term));
                let rem = (lim - hits.len()) as i64;
                let Ok(mut stmt) = conn.prepare_cached(
                    "SELECT c.id, c.source_slug, s.title, s.kind, c.doc_path, c.heading_path,
                            c.start_line, c.end_line, c.content
                     FROM kb_chunks c
                     JOIN kb_sources s ON s.source_key = c.source_key
                     WHERE (s.scope = 'global' OR (s.scope = 'workspace' AND s.workspace_key = ?1))
                       AND (?2 IS NULL OR c.source_slug = ?2)
                       AND (?3 IS NULL OR s.kind = ?3)
                       AND (c.heading_path LIKE ?4 ESCAPE '\\' OR c.content LIKE ?4 ESCAPE '\\' OR c.doc_path LIKE ?4 ESCAPE '\\')
                     ORDER BY CASE WHEN c.heading_path LIKE ?4 ESCAPE '\\' THEN 0 ELSE 1 END, c.id ASC
                     LIMIT ?5",
                ) else {
                    continue;
                };
                if let Ok(rows) = stmt.query_map(
                    params![ws_key, slug_filter, kind_opt, pattern, rem],
                    |row| {
                        let content: String = row.get(8)?;
                        Ok(KnowledgeChunkHit {
                            chunk_id: row.get(0)?,
                            source_slug: row.get(1)?,
                            source_title: row.get(2)?,
                            kind: row.get(3)?,
                            doc_path: row.get(4)?,
                            heading_path: row.get(5)?,
                            start_line: row.get::<_, i64>(6)?.max(1) as usize,
                            end_line: row.get::<_, i64>(7)?.max(1) as usize,
                            snippet: summarize_chunk_snippet(&content, 520),
                            score: 0.35,
                            match_mode: "substring".into(),
                        })
                    },
                ) {
                    for hit in rows.flatten() {
                        if seen_ids.insert(hit.chunk_id) {
                            hits.push(hit);
                        }
                    }
                };
            }
        }

        hits
    }

    pub fn search_fts(
        &self,
        query: &str,
        source_slug: Option<&str>,
        kind_filter: Option<&str>,
        workspace: Option<&Path>,
        limit: usize,
    ) -> Vec<KnowledgeChunkHit> {
        let Ok(conn) = self.lock_conn() else {
            return Vec::new();
        };
        let ws_key = workspace.map(workspace_scope_key).unwrap_or_default();
        Self::search_fts_on_conn(&conn, query, source_slug, kind_filter, &ws_key, limit)
    }

    pub async fn embed_missing_chunks(
        &self,
        cfg: &EmbeddingConfig,
        source_slug: Option<&str>,
        max_chunks: usize,
    ) -> Result<usize> {
        let conn_arc = Arc::clone(&self.conn);
        let model = cfg.model.clone();
        let slug_opt = source_slug
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(sanitize_doc_slug);
        let limit = max_chunks.max(1) as i64;
        let missing: Vec<(i64, String, String)> =
            tokio::task::spawn_blocking(move || -> Result<_> {
                let conn = conn_arc
                    .lock()
                    .map_err(|_| anyhow::anyhow!("KnowledgeIndex SQLite mutex poisoned"))?;
                let mut stmt = conn.prepare_cached(
                    "SELECT c.id, c.doc_path, c.content
                     FROM kb_chunks c
                     LEFT JOIN kb_chunk_embeddings e ON e.chunk_id = c.id AND e.model = ?1
                     WHERE e.chunk_id IS NULL
                       AND (?2 IS NULL OR c.source_slug = ?2)
                     LIMIT ?3",
                )?;
                let rows = stmt.query_map(params![model, slug_opt, limit], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                Ok(rows.flatten().collect())
            })
            .await
            .context("kb embed_missing_chunks query task panicked")??;
        if missing.is_empty() {
            return Ok(0);
        }

        let client = cnx_providers::proxy::default_http_client(20, 10)?;
        let (_, is_ollama) = embeddings_endpoint_and_is_ollama(cfg);
        let mut fetched: Vec<(i64, Vec<f32>)> = Vec::new();
        for batch in missing.chunks(KB_EMBED_BATCH_SIZE) {
            if !is_ollama {
                let inputs: Vec<String> = batch
                    .iter()
                    .map(|(_, doc_path, content)| format!("Doc: {doc_path}\n{content}"))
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
            for sub in batch.chunks(KB_OLLAMA_CONCURRENCY) {
                let mut join_set = tokio::task::JoinSet::new();
                for (chunk_id, doc_path, content) in sub {
                    let c = client.clone();
                    let cfg_c = cfg.clone();
                    let text = format!("Doc: {doc_path}\n{content}");
                    let id = *chunk_id;
                    join_set.spawn(async move { (id, request_embedding(&c, &cfg_c, &text).await) });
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
        tokio::task::spawn_blocking(move || -> Result<usize> {
            let mut conn = conn_arc
                .lock()
                .map_err(|_| anyhow::anyhow!("KnowledgeIndex SQLite mutex poisoned"))?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut count = 0usize;
            {
                let mut stmt = tx.prepare_cached(
                    "INSERT OR REPLACE INTO kb_chunk_embeddings (chunk_id, model, dims, vector)
                     VALUES (?1, ?2, ?3, ?4)",
                )?;
                for (chunk_id, vec) in fetched {
                    let blob = encode_f32_blob(&vec);
                    stmt.execute(params![chunk_id, model, vec.len() as i64, blob])?;
                    count += 1;
                }
            }
            tx.commit()?;
            Ok(count)
        })
        .await
        .context("kb embed_missing_chunks write task panicked")?
    }

    fn top_vector_hits_on_conn(
        conn: &Connection,
        model: &str,
        query_vec: &[f32],
        source_slug: Option<&str>,
        kind_filter: Option<&str>,
        ws_key: &str,
        top_k: usize,
    ) -> Vec<KnowledgeChunkHit> {
        let query_norm = query_vec.iter().map(|x| x * x).sum::<f32>().sqrt();
        if query_norm == 0.0 || top_k == 0 {
            return Vec::new();
        }
        let slug_opt = source_slug
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(sanitize_doc_slug);
        let kind_opt = kind_filter.map(str::trim).filter(|s| !s.is_empty());

        let mut heap: BinaryHeap<MinScoredChunk> =
            BinaryHeap::with_capacity(top_k.saturating_add(1));
        if let Ok(mut stmt) = conn.prepare_cached(
            "SELECT e.chunk_id, e.vector
             FROM kb_chunk_embeddings e
             JOIN kb_chunks c ON c.id = e.chunk_id
             JOIN kb_sources s ON s.source_key = c.source_key
             WHERE e.model = ?1
               AND (s.scope = 'global' OR (s.scope = 'workspace' AND s.workspace_key = ?2))
               AND (?3 IS NULL OR c.source_slug = ?3)
               AND (?4 IS NULL OR s.kind = ?4)",
        ) {
            if let Ok(mut rows) = stmt.query(params![model, ws_key, slug_opt, kind_opt]) {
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
            "SELECT c.id, c.source_slug, s.title, s.kind, c.doc_path, c.heading_path,
                    c.start_line, c.end_line, c.content
             FROM kb_chunks c
             JOIN kb_sources s ON s.source_key = c.source_key
             WHERE c.id IN ({placeholders})"
        );
        let mut by_id: HashMap<i64, KnowledgeChunkHit> = HashMap::with_capacity(scored.len());
        if let Ok(mut stmt) = conn.prepare(&sql) {
            if let Ok(rows) =
                stmt.query_map(params_from_iter(scored.iter().map(|(_, id)| *id)), |row| {
                    let content: String = row.get(8)?;
                    Ok(KnowledgeChunkHit {
                        chunk_id: row.get(0)?,
                        source_slug: row.get(1)?,
                        source_title: row.get(2)?,
                        kind: row.get(3)?,
                        doc_path: row.get(4)?,
                        heading_path: row.get(5)?,
                        start_line: row.get::<_, i64>(6)?.max(1) as usize,
                        end_line: row.get::<_, i64>(7)?.max(1) as usize,
                        snippet: summarize_chunk_snippet(&content, 520),
                        score: 0.0,
                        match_mode: "embedding".into(),
                    })
                })
            {
                for hit in rows.flatten() {
                    by_id.insert(hit.chunk_id, hit);
                }
            }
        }

        let mut out = Vec::with_capacity(scored.len());
        for (sim, id) in scored {
            if let Some(mut hit) = by_id.remove(&id) {
                hit.score = sim;
                out.push(hit);
            }
        }
        out
    }

    pub async fn search_hybrid(
        &self,
        query: &str,
        source_slug: Option<&str>,
        kind_filter: Option<&str>,
        workspace: Option<&Path>,
        limit: usize,
        embed_cfg: Option<&EmbeddingConfig>,
    ) -> Vec<KnowledgeChunkHit> {
        let fts_limit = limit.saturating_mul(2).max(10);
        let conn_arc = Arc::clone(&self.conn);
        let q_owned = query.to_string();
        let slug_owned = source_slug.map(str::to_string);
        let kind_owned = kind_filter.map(str::to_string);
        let ws_key = workspace.map(workspace_scope_key).unwrap_or_default();
        let ws_key_vec = ws_key.clone();

        let fts_hits = tokio::task::spawn_blocking(move || {
            let Ok(conn) = conn_arc.lock() else {
                return Vec::new();
            };
            Self::search_fts_on_conn(
                &conn,
                &q_owned,
                slug_owned.as_deref(),
                kind_owned.as_deref(),
                &ws_key,
                fts_limit,
            )
        })
        .await
        .unwrap_or_default();

        let Some(cfg) = embed_cfg else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        let Ok(client) = cnx_providers::proxy::default_http_client(12, 8) else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        let Ok(query_vec) = request_embedding(&client, cfg, query).await else {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        };
        if query_vec.is_empty() {
            return fts_hits.into_iter().take(limit.max(1)).collect();
        }

        let top_k = limit.saturating_mul(2).max(10);
        let conn_arc = Arc::clone(&self.conn);
        let model = cfg.model.clone();
        let slug_owned = source_slug.map(str::to_string);
        let kind_owned = kind_filter.map(str::to_string);
        let vec_hits = tokio::task::spawn_blocking(move || {
            let Ok(conn) = conn_arc.lock() else {
                return Vec::new();
            };
            Self::top_vector_hits_on_conn(
                &conn,
                &model,
                &query_vec,
                slug_owned.as_deref(),
                kind_owned.as_deref(),
                &ws_key_vec,
                top_k,
            )
        })
        .await
        .unwrap_or_default();

        fuse_kb_rrf(&fts_hits, &vec_hits, limit.max(1))
    }

    pub fn read_section(
        &self,
        chunk_id: Option<i64>,
        source_slug: Option<&str>,
        section_query: Option<&str>,
        workspace: Option<&Path>,
        include_neighbors: bool,
    ) -> Result<KnowledgeSectionView> {
        let ws_key = workspace.map(workspace_scope_key).unwrap_or_default();
        let resolved_id = if let Some(id) = chunk_id {
            id
        } else if let Some(q) = section_query.map(str::trim).filter(|s| !s.is_empty()) {
            let hits = self.search_fts(q, source_slug, None, workspace, 1);
            hits.first()
                .map(|h| h.chunk_id)
                .ok_or_else(|| anyhow::anyhow!("No matching section found for '{q}'"))?
        } else if let Some(slug) = source_slug.map(str::trim).filter(|s| !s.is_empty()) {
            let clean_slug = sanitize_doc_slug(slug);
            let conn = self.lock_conn()?;
            let first_id = conn
                .prepare_cached(
                    "SELECT c.id
                     FROM kb_chunks c
                     JOIN kb_sources s ON s.source_key = c.source_key
                     WHERE c.source_slug = ?1
                       AND (s.scope = 'global' OR (s.scope = 'workspace' AND s.workspace_key = ?2))
                     ORDER BY CASE WHEN s.scope = 'workspace' THEN 0 ELSE 1 END, c.id ASC
                     LIMIT 1",
                )?
                .query_row(params![clean_slug, ws_key], |r| r.get::<_, i64>(0))
                .with_context(|| {
                    format!("Knowledge source '{clean_slug}' has no indexed chunks")
                })?;
            first_id
        } else {
            anyhow::bail!("Provide either 'chunk_id' or 'source' / 'section'");
        };

        let conn = self.lock_conn()?;
        let (source_key, slug, title, doc_path, heading_path, start_line, end_line, center_body): (
            String,
            String,
            String,
            String,
            String,
            usize,
            usize,
            String,
        ) = conn
            .prepare_cached(
                "SELECT c.source_key, c.source_slug, s.title, c.doc_path, c.heading_path,
                        c.start_line, c.end_line, c.content
                 FROM kb_chunks c
                 JOIN kb_sources s ON s.source_key = c.source_key
                 WHERE c.id = ?1
                   AND (s.scope = 'global' OR (s.scope = 'workspace' AND s.workspace_key = ?2))",
            )?
            .query_row(params![resolved_id, ws_key], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get::<_, i64>(5)?.max(1) as usize,
                    r.get::<_, i64>(6)?.max(1) as usize,
                    r.get(7)?,
                ))
            })
            .with_context(|| format!("Chunk #{resolved_id} not found in visible knowledge base"))?;

        let prev_row: Option<(i64, usize, String)> = conn
            .prepare_cached(
                "SELECT id, start_line, content FROM kb_chunks
                 WHERE source_key = ?1 AND doc_path = ?2 AND id < ?3
                 ORDER BY id DESC LIMIT 1",
            )?
            .query_row(params![source_key, doc_path, resolved_id], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)?.max(1) as usize, r.get(2)?))
            })
            .optional()?;

        let next_row: Option<(i64, usize, String)> = conn
            .prepare_cached(
                "SELECT id, end_line, content FROM kb_chunks
                 WHERE source_key = ?1 AND doc_path = ?2 AND id > ?3
                 ORDER BY id ASC LIMIT 1",
            )?
            .query_row(params![source_key, doc_path, resolved_id], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)?.max(1) as usize, r.get(2)?))
            })
            .optional()?;

        let prev_chunk_id = prev_row.as_ref().map(|r| r.0);
        let next_chunk_id = next_row.as_ref().map(|r| r.0);

        let (merged_start, merged_end, content) = if include_neighbors {
            let mut parts = Vec::with_capacity(3);
            let mut s_line = start_line;
            let mut e_line = end_line;
            if let Some((pid, pstart, pbody)) = prev_row {
                s_line = pstart;
                parts.push(format!("--- [Prev Chunk #{pid}] ---\n{pbody}"));
            }
            parts.push(format!("--- [Chunk #{resolved_id}] ---\n{center_body}"));
            if let Some((nid, nend, nbody)) = next_row {
                e_line = nend;
                parts.push(format!("--- [Next Chunk #{nid}] ---\n{nbody}"));
            }
            (s_line, e_line, parts.join("\n\n"))
        } else {
            (start_line, end_line, center_body)
        };

        Ok(KnowledgeSectionView {
            chunk_id: resolved_id,
            source_slug: slug,
            source_title: title,
            doc_path,
            heading_path,
            start_line: merged_start,
            end_line: merged_end,
            content,
            prev_chunk_id,
            next_chunk_id,
        })
    }
}

/// Build a compact, deterministic catalog (`<= max_chars`, sorted by `(scope, slug)`) for the
/// system prompt so API Prompt Caching stays 100% stable across turns while giving the Agent
/// immediate awareness of indexed Reference Docs, saved deliverables, and Repo Wiki cards.
pub fn format_knowledge_catalog_appendix(
    entries: &[CachedDocEntry],
    max_chars: usize,
) -> Option<String> {
    if entries.is_empty() || max_chars < 120 {
        return None;
    }
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| {
        let scope_ord = a
            .is_workspace_scoped()
            .cmp(&b.is_workspace_scoped())
            .reverse();
        scope_ord.then_with(|| a.slug.cmp(&b.slug))
    });

    let mut out = String::from(
        "[Indexed Reference Docs & Repo Wiki — query on demand via `kb_search` / `kb_read_section`]\n",
    );
    let mut included = 0usize;
    for e in &sorted {
        let scope_tag = if e.is_workspace_scoped() {
            "workspace"
        } else {
            "global"
        };
        let line = format!(
            "- @doc:{} ({}, {}, {} chunks): {}\n",
            e.slug,
            e.kind_badge(),
            scope_tag,
            e.chunk_count,
            e.title
        );
        if out.chars().count() + line.chars().count() + 48 > max_chars {
            let remaining = sorted.len().saturating_sub(included);
            if remaining > 0 {
                out.push_str(&format!(
                    "- ...and {remaining} more source(s); call `kb_list_sources` to inspect all.\n"
                ));
            }
            break;
        }
        out.push_str(&line);
        included += 1;
    }
    (included > 0).then_some(out.trim_end().to_string())
}

fn fuse_kb_rrf(
    fts_hits: &[KnowledgeChunkHit],
    vec_hits: &[KnowledgeChunkHit],
    limit: usize,
) -> Vec<KnowledgeChunkHit> {
    const K: f32 = 60.0;
    let mut by_id: HashMap<i64, (f32, KnowledgeChunkHit, bool, bool)> = HashMap::new();
    for (rank, hit) in fts_hits.iter().enumerate() {
        let rrf = 1.0 / (K + rank as f32 + 1.0);
        let entry = by_id
            .entry(hit.chunk_id)
            .or_insert_with(|| (0.0, hit.clone(), false, false));
        entry.0 += rrf;
        entry.2 = true;
    }
    for (rank, hit) in vec_hits.iter().enumerate() {
        let rrf = 1.0 / (K + rank as f32 + 1.0);
        let entry = by_id
            .entry(hit.chunk_id)
            .or_insert_with(|| (0.0, hit.clone(), false, false));
        entry.0 += rrf;
        entry.3 = true;
    }
    let mut merged: Vec<KnowledgeChunkHit> = by_id
        .into_values()
        .map(|(score, mut hit, in_fts, in_vec)| {
            hit.score = score;
            hit.match_mode = match (in_fts, in_vec) {
                (true, true) => "hybrid".into(),
                (true, false) => hit.match_mode,
                (false, true) => "embedding".into(),
                (false, false) => "unknown".into(),
            };
            hit
        })
        .collect();
    merged.sort_by(|a, b| b.score.total_cmp(&a.score));
    merged.truncate(limit);
    merged
}

fn delete_source_key_rows(conn: &Connection, source_key: &str) -> Result<()> {
    conn.prepare_cached(
        "DELETE FROM kb_chunks_fts WHERE rowid IN (SELECT id FROM kb_chunks WHERE source_key = ?1)",
    )?
    .execute(params![source_key])?;
    conn.prepare_cached(
        "DELETE FROM kb_chunk_embeddings WHERE chunk_id IN (SELECT id FROM kb_chunks WHERE source_key = ?1)",
    )?
    .execute(params![source_key])?;
    conn.prepare_cached("DELETE FROM kb_chunks WHERE source_key = ?1")?
        .execute(params![source_key])?;
    Ok(())
}

fn summarize_chunk_snippet(content: &str, max_chars: usize) -> String {
    let trimmed = content.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let prefix: String = trimmed.chars().take(max_chars).collect();
    format!("{prefix}…")
}

fn build_kb_fts_query(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-' | ':' | '/'))
        .map(|s| s.trim_matches(|c: char| matches!(c, '-' | ':' | '/')))
        .filter(|s| s.chars().count() >= 2)
        .take(14)
        .map(|s| format!("\"{}\"", s.replace('"', "")))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

fn extract_fallback_like_terms(raw: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for part in raw.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | '，' | '。' | '?' | '？' | '!' | '！' | ';' | '；' | '(' | ')' | '（' | '）'
            )
    }) {
        let t = part.trim();
        let char_len = t.chars().count();
        if (2..=36).contains(&char_len) && !terms.iter().any(|e| e == t) {
            terms.push(t.to_string());
        }
        if terms.len() >= 6 {
            break;
        }
    }
    terms
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knowledge_index_supports_dual_scope_fts_cjk_neighbors_and_legacy_migration() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().join("docs_cache");
        std::fs::create_dir_all(&cache_dir).unwrap();

        // Seed a legacy flat JSON + TXT doc before opening KnowledgeIndex.
        std::fs::write(
            cache_dir.join("legacy-gpui.json"),
            r#"{"slug":"legacy-gpui","title":"Legacy GPUI","url":"https://gpui.rs","fetched_at":100,"char_count":24}"#,
        )
        .unwrap();
        std::fs::write(
            cache_dir.join("legacy-gpui.txt"),
            "# GPUI\nPure Rust GPU UI framework.",
        )
        .unwrap();

        let ws_a = dir.path().join("ws_a");
        let ws_b = dir.path().join("ws_b");
        std::fs::create_dir_all(&ws_a).unwrap();
        std::fs::create_dir_all(&ws_b).unwrap();

        let idx = KnowledgeIndex::open_in_cache_dir(&cache_dir).unwrap();
        // Legacy doc was migrated automatically as global.
        let global_list = idx.list_sources(None);
        assert_eq!(global_list.len(), 1);
        assert_eq!(global_list[0].slug, "legacy-gpui");

        // Upsert a workspace-scoped spec with Chinese + fenced Rust code for ws_a only.
        let spec_md = "\
# 网关鉴权规范

## Token 刷新状态机

刷新窗口必须在过期前 120 秒触发：

```rust
pub async fn refresh_gateway_token( skew_secs: u64 ) -> Result<Token> {
    assert!(skew_secs >= 120);
    fetch_new_token().await
}
```

## 错误码映射表

401 触发账号轮换，429 触发指数退避。
";
        let entry = idx
            .upsert_source_documents(
                "gateway-auth-spec",
                "网关鉴权设计规范",
                "docs/gateway-auth.md",
                "local_path",
                "workspace",
                Some(&ws_a),
                &[KnowledgeDocumentInput {
                    doc_path: "docs/gateway-auth.md".into(),
                    content: spec_md.into(),
                }],
            )
            .unwrap();
        assert_eq!(entry.scope, "workspace");
        assert!(entry.chunk_count >= 1);

        // Visible in ws_a, hidden in ws_b!
        assert_eq!(idx.list_sources(Some(&ws_a)).len(), 2);
        assert_eq!(idx.list_sources(Some(&ws_b)).len(), 1);

        // Search by CJK phrase and Rust identifier in ws_a.
        let cjk_hits = idx.search_fts("账号轮换", None, None, Some(&ws_a), 5);
        assert!(!cjk_hits.is_empty(), "CJK search should match");
        assert_eq!(cjk_hits[0].source_slug, "gateway-auth-spec");

        let code_hits = idx.search_fts("refresh_gateway_token", None, None, Some(&ws_a), 5);
        assert!(!code_hits.is_empty());
        let section = idx
            .read_section(Some(code_hits[0].chunk_id), None, None, Some(&ws_a), true)
            .unwrap();
        assert!(section.content.contains("refresh_gateway_token"));

        let catalog = format_knowledge_catalog_appendix(&idx.list_sources(Some(&ws_a)), 650)
            .expect("catalog appendix");
        assert!(catalog.contains("@doc:gateway-auth-spec"));
        assert!(catalog.contains("@doc:legacy-gpui"));
    }
}
