use anyhow::Context;
use pi_agent_core::{Role, Session, TranscriptSearchHit};
use rusqlite::{params, Connection, TransactionBehavior};
use std::path::Path;
use std::sync::Mutex;

const MAX_INDEXED_TOOL_CHARS: usize = 8192;

pub struct FtsIndex {
    conn: Mutex<Connection>,
}

fn role_label(role: &Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn clean_query_tokens(raw: &str) -> Vec<String> {
    raw.split_whitespace()
        .filter_map(|tok| {
            let cleaned: String = tok
                .chars()
                .filter(|c| !matches!(c, '"' | '(' | ')' | '*' | ':' | '^' | '\0' | '\r' | '\n'))
                .collect();
            let trimmed = cleaned.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .collect()
}

fn build_fts_query(tokens: &[String]) -> Option<String> {
    if tokens.is_empty() {
        None
    } else {
        Some(
            tokens
                .iter()
                .map(|t| format!("\"{t}\"*"))
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

fn escape_like_pattern(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn centered_snippet(haystack: &str, needle: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if haystack.len() <= max_chars || haystack.chars().nth(max_chars).is_none() {
        return haystack.trim().to_string();
    }
    let needle_lower = needle.to_lowercase();
    let mut match_byte = if needle_lower.is_empty() {
        0
    } else if haystack.is_ascii() && needle_lower.is_ascii() {
        haystack
            .as_bytes()
            .windows(needle_lower.len())
            .position(|w| w.eq_ignore_ascii_case(needle_lower.as_bytes()))
            .unwrap_or(0)
    } else {
        let lower = haystack.to_lowercase();
        if let Some(byte_idx) = lower.find(&needle_lower) {
            let char_offset = lower[..byte_idx].chars().count();
            haystack
                .char_indices()
                .nth(char_offset)
                .map(|(i, _)| i)
                .unwrap_or(0)
        } else {
            0
        }
    };
    while match_byte > 0 && !haystack.is_char_boundary(match_byte) {
        match_byte -= 1;
    }

    let mut start_byte = haystack[..match_byte]
        .char_indices()
        .rev()
        .take(max_chars / 3)
        .last()
        .map(|(i, _)| i)
        .unwrap_or(match_byte);

    let mut end_byte = haystack[start_byte..]
        .char_indices()
        .nth(max_chars)
        .map(|(i, _)| start_byte + i)
        .unwrap_or(haystack.len());

    if end_byte == haystack.len() && start_byte > 0 {
        start_byte = haystack
            .char_indices()
            .rev()
            .take(max_chars)
            .last()
            .map(|(i, _)| i)
            .unwrap_or(0);
        end_byte = haystack.len();
    }

    let slice = haystack[start_byte..end_byte].trim();
    let mut out = String::with_capacity(slice.len() + 6);
    if start_byte > 0 {
        out.push('…');
    }
    out.push_str(slice);
    if end_byte < haystack.len() {
        out.push('…');
    }
    out
}

fn message_indexable_text(msg: &pi_agent_core::Message) -> String {
    let mut parts = Vec::new();
    if !msg.content.trim().is_empty() {
        parts.push(msg.content.as_str());
    }
    if let Some(reasoning) = &msg.reasoning {
        if !reasoning.trim().is_empty() {
            parts.push(reasoning.as_str());
        }
    }
    let mut combined = parts.join("\n");
    if let Some(tr) = &msg.tool_result {
        let trimmed = tr.output.trim();
        if !trimmed.is_empty() && trimmed != msg.content.trim() {
            if !combined.is_empty() {
                combined.push('\n');
            }
            if trimmed.len() <= MAX_INDEXED_TOOL_CHARS {
                combined.push_str(trimmed);
            } else {
                let mut end = MAX_INDEXED_TOOL_CHARS;
                while !trimmed.is_char_boundary(end) && end > 0 {
                    end -= 1;
                }
                combined.push_str(&trimmed[..end]);
            }
        }
    }
    combined
}

fn needs_substring_fallback(tokens: &[String]) -> bool {
    tokens.iter().any(|t| !t.is_ascii())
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
        let sidecar = std::path::PathBuf::from(os);
        if sidecar.exists() {
            let _ = std::fs::set_permissions(sidecar, perm.clone());
        }
    }
}

impl FtsIndex {
    pub fn open(state_dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(state_dir)
            .with_context(|| format!("create FTS index dir {}", state_dir.display()))?;
        #[cfg(unix)]
        set_private_dir_perms(state_dir)
            .with_context(|| format!("chmod 0700 FTS index dir {}", state_dir.display()))?;
        let db_path = state_dir.join("search_fts.sqlite");
        let mut conn = Connection::open(&db_path)
            .with_context(|| format!("open FTS SQLite db {}", db_path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;
             CREATE VIRTUAL TABLE IF NOT EXISTS session_messages_fts USING fts5(
                 session_id UNINDEXED,
                 session_title,
                 message_id UNINDEXED,
                 role UNINDEXED,
                 updated_at UNINDEXED,
                 content,
                 tokenize='unicode61'
             );
             CREATE TABLE IF NOT EXISTS indexed_sessions (
                 session_id TEXT PRIMARY KEY,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS session_message_fts_map (
                 session_id TEXT NOT NULL,
                 message_id TEXT NOT NULL,
                 fts_rowid INTEGER NOT NULL,
                 PRIMARY KEY (session_id, message_id)
             );
             CREATE INDEX IF NOT EXISTS idx_fts_map_session
                 ON session_message_fts_map(session_id);",
        )
        .context("initialize FTS5 schema")?;
        let user_version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap_or(0);
        if user_version < 2 {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute("DELETE FROM session_message_fts_map", [])?;
            tx.execute(
                "INSERT OR REPLACE INTO session_message_fts_map (session_id, message_id, fts_rowid)
                 SELECT session_id, message_id, rowid FROM session_messages_fts",
                [],
            )?;
            tx.pragma_update(None, "user_version", 2)?;
            tx.commit()?;
        }
        #[cfg(unix)]
        set_private_db_perms(&db_path);
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn is_session_current(&self, session_id: &str, updated_at: i64) -> bool {
        let Ok(conn) = self.conn.lock() else {
            return false;
        };
        conn.query_row(
            "SELECT updated_at FROM indexed_sessions WHERE session_id = ?1",
            params![session_id],
            |row| row.get::<_, i64>(0),
        )
        .map(|ts| ts >= updated_at)
        .unwrap_or(false)
    }

    pub fn upsert_session(&self, session: &Session) -> anyhow::Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("FTS index mutex poisoned"))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM session_messages_fts
             WHERE rowid IN (
                 SELECT fts_rowid FROM session_message_fts_map WHERE session_id = ?1
             )",
            params![&session.id],
        )?;
        tx.execute(
            "DELETE FROM session_message_fts_map WHERE session_id = ?1",
            params![&session.id],
        )?;
        {
            let mut ins_fts = tx.prepare_cached(
                "INSERT INTO session_messages_fts
                 (session_id, session_title, message_id, role, updated_at, content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut del_single_fts =
                tx.prepare_cached("DELETE FROM session_messages_fts WHERE rowid = ?1")?;
            let mut ins_map = tx.prepare_cached(
                "INSERT OR REPLACE INTO session_message_fts_map (session_id, message_id, fts_rowid)
                 VALUES (?1, ?2, ?3)",
            )?;
            let mut inserted_rowids: std::collections::HashMap<&str, i64> =
                std::collections::HashMap::new();
            for msg in &session.messages {
                if msg.role == Role::System {
                    continue;
                }
                let text = message_indexable_text(msg);
                if text.trim().is_empty() {
                    continue;
                }
                if let Some(prev_rowid) = inserted_rowids.remove(msg.id.as_str()) {
                    del_single_fts.execute(params![prev_rowid])?;
                }
                ins_fts.execute(params![
                    &session.id,
                    &session.title,
                    &msg.id,
                    role_label(&msg.role),
                    session.updated_at,
                    text,
                ])?;
                let rowid = tx.last_insert_rowid();
                ins_map.execute(params![&session.id, &msg.id, rowid])?;
                inserted_rowids.insert(msg.id.as_str(), rowid);
            }
        }
        tx.execute(
            "INSERT INTO indexed_sessions (session_id, updated_at) VALUES (?1, ?2)
             ON CONFLICT(session_id) DO UPDATE SET updated_at = excluded.updated_at",
            params![&session.id, session.updated_at],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_session_messages(
        &self,
        session_id: &str,
        session_title: &str,
        updated_at: i64,
        messages: &[pi_agent_core::Message],
    ) -> anyhow::Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("FTS index mutex poisoned"))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut sel_map = tx.prepare_cached(
                "SELECT fts_rowid FROM session_message_fts_map
                 WHERE session_id = ?1 AND message_id = ?2",
            )?;
            let mut del_fts =
                tx.prepare_cached("DELETE FROM session_messages_fts WHERE rowid = ?1")?;
            let mut del_map = tx.prepare_cached(
                "DELETE FROM session_message_fts_map WHERE session_id = ?1 AND message_id = ?2",
            )?;
            let mut ins_fts = tx.prepare_cached(
                "INSERT INTO session_messages_fts
                 (session_id, session_title, message_id, role, updated_at, content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut ins_map = tx.prepare_cached(
                "INSERT OR REPLACE INTO session_message_fts_map (session_id, message_id, fts_rowid)
                 VALUES (?1, ?2, ?3)",
            )?;
            for msg in messages {
                let old_rowid: Option<i64> =
                    match sel_map.query_row(params![session_id, &msg.id], |row| row.get(0)) {
                        Ok(rowid) => Some(rowid),
                        Err(rusqlite::Error::QueryReturnedNoRows) => None,
                        Err(err) => return Err(err.into()),
                    };
                if let Some(rowid) = old_rowid {
                    del_fts.execute(params![rowid])?;
                    del_map.execute(params![session_id, &msg.id])?;
                }
                if msg.role == Role::System {
                    continue;
                }
                let text = message_indexable_text(msg);
                if text.trim().is_empty() {
                    continue;
                }
                ins_fts.execute(params![
                    session_id,
                    session_title,
                    &msg.id,
                    role_label(&msg.role),
                    updated_at,
                    text,
                ])?;
                let rowid = tx.last_insert_rowid();
                ins_map.execute(params![session_id, &msg.id, rowid])?;
            }
        }
        tx.execute(
            "INSERT INTO indexed_sessions (session_id, updated_at) VALUES (?1, ?2)
             ON CONFLICT(session_id) DO UPDATE SET updated_at = excluded.updated_at",
            params![session_id, updated_at],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_session(&self, session_id: &str) -> anyhow::Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("FTS index mutex poisoned"))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM session_messages_fts
             WHERE rowid IN (
                 SELECT fts_rowid FROM session_message_fts_map WHERE session_id = ?1
             )",
            params![session_id],
        )?;
        tx.execute(
            "DELETE FROM session_message_fts_map WHERE session_id = ?1",
            params![session_id],
        )?;
        tx.execute(
            "DELETE FROM indexed_sessions WHERE session_id = ?1",
            params![session_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<TranscriptSearchHit> {
        if limit == 0 {
            return Vec::new();
        }
        let tokens = clean_query_tokens(query);
        let Some(fts_query) = build_fts_query(&tokens) else {
            return Vec::new();
        };
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let mut hits: Vec<TranscriptSearchHit> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if let Ok(mut stmt) = conn.prepare_cached(
            "SELECT session_id, session_title, message_id, role, updated_at,
                    snippet(session_messages_fts, 5, '', '', '…', 20)
             FROM session_messages_fts
             WHERE session_messages_fts MATCH ?1
             ORDER BY updated_at DESC, rank
             LIMIT ?2",
        ) {
            if let Ok(rows) = stmt.query_map(params![fts_query, limit as i64], |row| {
                Ok(TranscriptSearchHit {
                    session_id: row.get(0)?,
                    session_title: row.get(1)?,
                    message_id: row.get(2)?,
                    role: row.get(3)?,
                    updated_at: row.get(4)?,
                    snippet: row.get(5)?,
                })
            }) {
                for hit in rows.flatten() {
                    if seen.insert((hit.session_id.clone(), hit.message_id.clone())) {
                        hits.push(hit);
                    }
                }
            }
        }
        // Fallback LIKE scan supports CJK / non-ASCII substrings without scanning on ASCII misses.
        if hits.len() < limit && needs_substring_fallback(&tokens) {
            if let Some(primary) = tokens.iter().max_by_key(|t| t.len()) {
                let pattern = format!("%{}%", escape_like_pattern(primary));
                let token_lowers: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
                if let Ok(mut stmt) = conn.prepare_cached(
                    "SELECT session_id, session_title, message_id, role, updated_at, content
                     FROM session_messages_fts
                     WHERE content LIKE ?1 ESCAPE '\\' OR session_title LIKE ?1 ESCAPE '\\'
                     ORDER BY updated_at DESC
                     LIMIT ?2",
                ) {
                    if let Ok(rows) = stmt.query_map(params![pattern, (limit * 4) as i64], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, i64>(4)?,
                            row.get::<_, String>(5)?,
                        ))
                    }) {
                        for (session_id, session_title, message_id, role, updated_at, content) in
                            rows.flatten()
                        {
                            if hits.len() >= limit {
                                break;
                            }
                            if !token_lowers.iter().all(|t| {
                                pi_protocol::util::contains_ignore_case(&session_title, t)
                                    || pi_protocol::util::contains_ignore_case(&content, t)
                            }) {
                                continue;
                            }
                            if seen.insert((session_id.clone(), message_id.clone())) {
                                let snippet = centered_snippet(&content, primary, 120);
                                hits.push(TranscriptSearchHit {
                                    session_id,
                                    session_title,
                                    message_id,
                                    role,
                                    updated_at,
                                    snippet,
                                });
                            }
                        }
                    }
                }
            }
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_agent_core::Message;

    #[test]
    fn fts_index_upserts_searches_updates_and_removes_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fts = FtsIndex::open(dir.path()).expect("open FTS5 index");

        let mut sess = Session::new("cold-sess-1", "Database Migration");
        sess.updated_at = 1000;
        let mut m1 = Message::user("How should we optimize sqlite fts5 indexing?");
        m1.id = "m1".to_string();
        let mut m2 = Message::assistant("Use WAL mode and batch inserts inside a transaction.");
        m2.id = "m2".to_string();
        sess.messages = vec![m1, m2];

        assert!(!fts.is_session_current(&sess.id, sess.updated_at));
        fts.upsert_session(&sess).expect("upsert session");
        assert!(fts.is_session_current(&sess.id, sess.updated_at));

        let hits = fts.search("fts5 transaction", 10);
        assert_eq!(hits.len(), 0);
        let hits = fts.search("wal mode", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, "cold-sess-1");
        assert_eq!(hits[0].message_id, "m2");
        assert!(!hits[0].snippet.is_empty());

        // CJK substring + special character query must not error or panic
        let mut sess2 = Session::new("cold-sess-2", "性能优化调试");
        sess2.updated_at = 2000;
        let mut m3 = Message::assistant("虚拟列表与离线全文索引测试完成。");
        m3.id = "m3".to_string();
        sess2.messages = vec![m3];
        fts.upsert_session(&sess2).expect("upsert chinese session");
        let cjk_sub = fts.search("虚拟列表", 10);
        assert_eq!(cjk_sub.len(), 1);
        assert_eq!(cjk_sub[0].session_id, "cold-sess-2");
        let special = fts.search("\"性能优化\" (调试)", 10);
        assert_eq!(special.len(), 1);
        assert_eq!(special[0].session_id, "cold-sess-2");

        // Update session replaces old message text
        sess.updated_at = 3000;
        let mut m_new = Message::assistant("Switched to incremental background backfill.");
        m_new.id = "m_new".to_string();
        sess.messages = vec![m_new];
        fts.upsert_session(&sess).expect("update session");
        assert!(fts.search("wal", 10).is_empty());
        assert_eq!(fts.search("backfill", 10).len(), 1);

        // Incremental tail-message upsert replaces only target message_id without scanning history
        let mut m4 = Message::assistant("Incremental O(1) tail upsert token: delta_fts_keyword.");
        m4.id = "m4".to_string();
        fts.upsert_session_messages("cold-sess-2", "性能优化调试", 2500, &[m4.clone()])
            .expect("upsert tail message");
        assert_eq!(fts.search("delta_fts_keyword", 10).len(), 1);
        assert_eq!(fts.search("虚拟列表", 10).len(), 1);
        m4.content = "Replaced incremental text: updated_tail_keyword.".to_string();
        fts.upsert_session_messages("cold-sess-2", "性能优化调试", 2600, &[m4])
            .expect("update tail message");
        assert!(fts.search("delta_fts_keyword", 10).is_empty());
        assert_eq!(fts.search("updated_tail_keyword", 10).len(), 1);

        // Remove clears hits
        fts.remove_session(&sess.id).expect("remove session");
        assert!(fts.search("backfill", 10).is_empty());
        assert!(!fts.is_session_current(&sess.id, 1));
    }

    #[test]
    fn fts_map_stays_synced_and_ascii_skips_like_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fts = FtsIndex::open(dir.path()).expect("open FTS5 index");

        let mut sess = Session::new("map-sess", "Mapping Sync");
        sess.updated_at = 100;
        let mut m1 = Message::user("sqlite token verification");
        m1.id = "m1".to_string();
        let mut m2 = Message::assistant("虚拟列表滚动优化");
        m2.id = "m2".to_string();
        sess.messages = vec![m1, m2];
        fts.upsert_session(&sess).expect("upsert");

        let count_rows = |fts: &FtsIndex| -> (i64, i64) {
            let conn = fts.conn.lock().unwrap();
            let fts_n: i64 = conn
                .query_row("SELECT COUNT(*) FROM session_messages_fts", [], |r| {
                    r.get(0)
                })
                .unwrap();
            let map_n: i64 = conn
                .query_row("SELECT COUNT(*) FROM session_message_fts_map", [], |r| {
                    r.get(0)
                })
                .unwrap();
            (fts_n, map_n)
        };
        assert_eq!(count_rows(&fts), (2, 2));

        // ASCII non-prefix substring must NOT fall back to full-table LIKE scan
        assert!(fts.search("qlite", 10).is_empty());
        // CJK non-prefix substring still uses LIKE fallback
        assert_eq!(fts.search("拟列", 10).len(), 1);

        // Replacing an indexed message with empty text drops its FTS + map row cleanly
        let mut m1_empty = Message::user("   ");
        m1_empty.id = "m1".to_string();
        fts.upsert_session_messages("map-sess", "Mapping Sync", 110, &[m1_empty])
            .expect("clear m1");
        assert_eq!(count_rows(&fts), (1, 1));

        fts.remove_session("map-sess").expect("remove");
        assert_eq!(count_rows(&fts), (0, 0));
    }
}
