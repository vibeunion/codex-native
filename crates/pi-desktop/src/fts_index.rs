use anyhow::Context;
use pi_agent_core::{Role, Session, TranscriptSearchHit};
use rusqlite::{params, Connection};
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
    let lower = haystack.to_lowercase();
    let needle_lower = needle.to_lowercase();
    let char_offset = if let Some(byte_idx) = lower.find(&needle_lower) {
        lower[..byte_idx].chars().count()
    } else {
        0
    };
    let chars: Vec<char> = haystack.chars().collect();
    if chars.len() <= max_chars {
        return haystack.trim().to_string();
    }
    let start = char_offset.saturating_sub(max_chars / 3);
    let end = (start + max_chars).min(chars.len());
    let start = end.saturating_sub(max_chars);
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for ch in &chars[start..end] {
        out.push(*ch);
    }
    if end < chars.len() {
        out.push('…');
    }
    out.trim().to_string()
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

impl FtsIndex {
    pub fn open(state_dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(state_dir)
            .with_context(|| format!("create FTS index dir {}", state_dir.display()))?;
        let db_path = state_dir.join("search_fts.sqlite");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("open FTS SQLite db {}", db_path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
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
             );",
        )
        .context("initialize FTS5 schema")?;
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
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM session_messages_fts WHERE session_id = ?1",
            params![&session.id],
        )?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO session_messages_fts
                 (session_id, session_title, message_id, role, updated_at, content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for msg in &session.messages {
                if msg.role == Role::System {
                    continue;
                }
                let text = message_indexable_text(msg);
                if text.trim().is_empty() {
                    continue;
                }
                stmt.execute(params![
                    &session.id,
                    &session.title,
                    &msg.id,
                    role_label(&msg.role),
                    session.updated_at,
                    text,
                ])?;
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
        let tx = conn.transaction()?;
        {
            let mut del_stmt = tx.prepare_cached(
                "DELETE FROM session_messages_fts WHERE session_id = ?1 AND message_id = ?2",
            )?;
            let mut ins_stmt = tx.prepare_cached(
                "INSERT INTO session_messages_fts
                 (session_id, session_title, message_id, role, updated_at, content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for msg in messages {
                del_stmt.execute(params![session_id, &msg.id])?;
                if msg.role == Role::System {
                    continue;
                }
                let text = message_indexable_text(msg);
                if text.trim().is_empty() {
                    continue;
                }
                ins_stmt.execute(params![
                    session_id,
                    session_title,
                    &msg.id,
                    role_label(&msg.role),
                    updated_at,
                    text,
                ])?;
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
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM session_messages_fts WHERE session_id = ?1",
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
        // Fallback LIKE scan supports CJK substrings (e.g. unigrams/bigrams inside longer tokens).
        if hits.len() < limit {
            if let Some(primary) = tokens.iter().max_by_key(|t| t.len()) {
                let pattern = format!("%{}%", escape_like_pattern(primary));
                let token_lowers: Vec<String> =
                    tokens.iter().map(|t| t.to_lowercase()).collect();
                if let Ok(mut stmt) = conn.prepare_cached(
                    "SELECT session_id, session_title, message_id, role, updated_at, content
                     FROM session_messages_fts
                     WHERE content LIKE ?1 ESCAPE '\\' OR session_title LIKE ?1 ESCAPE '\\'
                     ORDER BY updated_at DESC
                     LIMIT ?2",
                ) {
                    if let Ok(rows) =
                        stmt.query_map(params![pattern, (limit * 4) as i64], |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                                row.get::<_, String>(3)?,
                                row.get::<_, i64>(4)?,
                                row.get::<_, String>(5)?,
                            ))
                        })
                    {
                        for (session_id, session_title, message_id, role, updated_at, content) in
                            rows.flatten()
                        {
                            if hits.len() >= limit {
                                break;
                            }
                            let title_lower = session_title.to_lowercase();
                            let content_lower = content.to_lowercase();
                            if !token_lowers
                                .iter()
                                .all(|t| title_lower.contains(t) || content_lower.contains(t))
                            {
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
}
