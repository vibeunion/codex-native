use anyhow::Context;
use pi_agent_core::Session;
use rusqlite::{params, params_from_iter, Connection, TransactionBehavior};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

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

fn apply_tail_delta_row(
    session: &mut Session,
    seq_index: usize,
    updated_at: i64,
    title: &str,
    message_json: &str,
) {
    session.updated_at = session.updated_at.max(updated_at);
    if !title.is_empty() {
        session.title = title.to_string();
    }
    if let Ok(msg) = serde_json::from_str::<pi_agent_core::Message>(message_json) {
        if seq_index < session.messages.len() {
            session.messages[seq_index] = msg;
        } else {
            session.messages.push(msg);
        }
    }
}

fn replay_deltas_for_sessions(conn: &Connection, sessions: &mut [Session]) -> anyhow::Result<()> {
    if sessions.is_empty() {
        return Ok(());
    }
    let mut index_by_id: HashMap<String, usize> = HashMap::with_capacity(sessions.len());
    for (idx, s) in sessions.iter().enumerate() {
        index_by_id.insert(s.id.clone(), idx);
    }
    let ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
    for chunk in ids.chunks(500) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT session_id, seq_index, updated_at, title, message_json
             FROM session_tail_deltas
             WHERE session_id IN ({placeholders})
             ORDER BY session_id ASC, seq_index ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        for (sid, seq_raw, updated_at, title, message_json) in rows.flatten() {
            if let Some(&idx) = index_by_id.get(&sid) {
                if let Ok(seq_index) = usize::try_from(seq_raw) {
                    apply_tail_delta_row(
                        &mut sessions[idx],
                        seq_index,
                        updated_at,
                        &title,
                        &message_json,
                    );
                }
            }
        }
    }
    Ok(())
}

/// Incremental SQLite-backed session persistence store (WAL mode).
/// Stored at `<managed_data_dir>/sessions.sqlite` with per-workspace indexing.
pub struct SessionStore {
    conn: Mutex<Connection>,
}

impl SessionStore {
    pub fn open_default() -> anyhow::Result<Self> {
        let dir = pi_agent_core::default_managed_data_dir()
            .ok_or_else(|| anyhow::anyhow!("Managed data directory is unavailable"))?;
        Self::open_in_dir(&dir)
    }

    pub fn open_in_dir(dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("create session store dir {}", dir.display()))?;
        #[cfg(unix)]
        set_private_dir_perms(dir)
            .with_context(|| format!("chmod 0700 session store dir {}", dir.display()))?;
        let db_path = dir.join("sessions.sqlite");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("open SQLite session store {}", db_path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;
             CREATE TABLE IF NOT EXISTS sessions (
                 id TEXT PRIMARY KEY,
                 workspace TEXT NOT NULL DEFAULT '',
                 title TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 payload_json TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_sessions_ws_updated
                 ON sessions(workspace, updated_at DESC);
             CREATE INDEX IF NOT EXISTS idx_sessions_updated
                 ON sessions(updated_at DESC);
             CREATE TABLE IF NOT EXISTS session_tail_deltas (
                 session_id TEXT NOT NULL,
                 seq_index INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 title TEXT NOT NULL,
                 message_json TEXT NOT NULL,
                 PRIMARY KEY (session_id, seq_index)
             );
             CREATE INDEX IF NOT EXISTS idx_session_tail_deltas_session
                 ON session_tail_deltas(session_id, seq_index ASC);",
        )
        .context("initialize SQLite session store schema")?;
        #[cfg(unix)]
        set_private_db_perms(&db_path);
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert_session(
        &self,
        session: &Session,
        fallback_workspace: &str,
    ) -> anyhow::Result<()> {
        let workspace = session
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_workspace);
        let payload_json =
            serde_json::to_string(session).context("serialize session for SQLite store")?;
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO sessions (id, workspace, title, updated_at, payload_json)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                 workspace = excluded.workspace,
                 title = excluded.title,
                 updated_at = excluded.updated_at,
                 payload_json = excluded.payload_json",
            params![
                &session.id,
                workspace,
                &session.title,
                session.updated_at,
                payload_json
            ],
        )
        .context("upsert session into SQLite store")?;
        tx.execute(
            "DELETE FROM session_tail_deltas WHERE session_id = ?1",
            params![&session.id],
        )
        .context("clear compacted tail deltas")?;
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_tail_delta(
        &self,
        session_id: &str,
        title: &str,
        updated_at: i64,
        tail_messages: &[(usize, pi_agent_core::Message)],
    ) -> anyhow::Result<bool> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            "UPDATE sessions
             SET title = ?2, updated_at = MAX(updated_at, ?3)
             WHERE id = ?1",
            params![session_id, title, updated_at],
        )?;
        if updated == 0 {
            return Ok(false);
        }
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO session_tail_deltas
                 (session_id, seq_index, updated_at, title, message_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(session_id, seq_index) DO UPDATE SET
                     updated_at = excluded.updated_at,
                     title = excluded.title,
                     message_json = excluded.message_json",
            )?;
            for (seq_index, msg) in tail_messages {
                let message_json =
                    serde_json::to_string(msg).context("serialize tail message delta")?;
                stmt.execute(params![
                    session_id,
                    *seq_index as i64,
                    updated_at,
                    title,
                    message_json
                ])?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn delete_session(&self, id: &str) -> anyhow::Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM session_tail_deltas WHERE session_id = ?1",
            params![id],
        )
        .context("delete session tail deltas from SQLite store")?;
        tx.execute("DELETE FROM sessions WHERE id = ?1", params![id])
            .context("delete session from SQLite store")?;
        tx.commit()?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn load_all_sessions(&self) -> anyhow::Result<Vec<Session>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let mut out = Vec::new();
        {
            let mut stmt =
                conn.prepare("SELECT payload_json FROM sessions ORDER BY updated_at DESC")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for json in rows.flatten() {
                if let Ok(session) = serde_json::from_str::<Session>(&json) {
                    out.push(session);
                }
            }
        }
        replay_deltas_for_sessions(&conn, &mut out)?;
        Ok(out)
    }

    pub fn load_session(&self, id: &str) -> anyhow::Result<Option<Session>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let json_opt: Option<String> = {
            let mut stmt = conn.prepare("SELECT payload_json FROM sessions WHERE id = ?1")?;
            let mut rows = stmt.query(params![id])?;
            if let Some(row) = rows.next()? {
                Some(row.get(0)?)
            } else {
                None
            }
        };
        let Some(json) = json_opt else {
            return Ok(None);
        };
        let Ok(mut session) = serde_json::from_str::<Session>(&json) else {
            return Ok(None);
        };
        let mut stmt = conn.prepare_cached(
            "SELECT seq_index, updated_at, title, message_json
             FROM session_tail_deltas
             WHERE session_id = ?1
             ORDER BY seq_index ASC",
        )?;
        let rows = stmt.query_map(params![id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        for (seq_raw, updated_at, title, message_json) in rows.flatten() {
            if let Ok(seq_index) = usize::try_from(seq_raw) {
                apply_tail_delta_row(&mut session, seq_index, updated_at, &title, &message_json);
            }
        }
        Ok(Some(session))
    }

    #[allow(dead_code)]
    pub fn load_workspace_sessions(&self, workspace: &str) -> anyhow::Result<Vec<Session>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let mut out = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT payload_json FROM sessions
                 WHERE workspace = ?1
                 ORDER BY updated_at DESC",
            )?;
            let rows = stmt.query_map(params![workspace], |row| row.get::<_, String>(0))?;
            for json in rows.flatten() {
                if let Ok(session) = serde_json::from_str::<Session>(&json) {
                    out.push(session);
                }
            }
        }
        replay_deltas_for_sessions(&conn, &mut out)?;
        Ok(out)
    }

    pub fn migrate_if_empty(
        &self,
        legacy_sessions: &[Session],
        fallback_workspace: &str,
    ) -> anyhow::Result<usize> {
        if legacy_sessions.is_empty() {
            return Ok(0);
        }
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: i64 = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE workspace = ?1)",
            params![fallback_workspace],
            |row| row.get(0),
        )?;
        if exists != 0 {
            return Ok(0);
        }

        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO sessions (id, workspace, title, updated_at, payload_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO NOTHING",
            )?;
            for s in legacy_sessions {
                let ws = s
                    .cwd
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .unwrap_or(fallback_workspace);
                if let Ok(json) = serde_json::to_string(s) {
                    if stmt.execute(params![&s.id, ws, &s.title, s.updated_at, json]) == Ok(1) {
                        inserted += 1;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(inserted)
    }
}

#[cfg(test)]
mod tests {
    use super::SessionStore;
    use pi_agent_core::Session;
    use tempfile::tempdir;

    #[test]
    fn sqlite_session_store_upserts_migrates_and_deletes() {
        let dir = tempdir().unwrap();
        let store = SessionStore::open_in_dir(dir.path()).unwrap();

        let s1 = Session::new("s1", "First");
        let migrated = store
            .migrate_if_empty(std::slice::from_ref(&s1), "/tmp/ws-a")
            .unwrap();
        assert_eq!(migrated, 1);
        // Second call is idempotent when workspace is non-empty.
        assert_eq!(store.migrate_if_empty(&[s1], "/tmp/ws-a").unwrap(), 0);

        let mut s2 = Session::new("s2", "Second");
        s2.title = "Updated Title".into();
        store.upsert_session(&s2, "/tmp/ws-a").unwrap();

        let loaded = store.load_workspace_sessions("/tmp/ws-a").unwrap();
        assert_eq!(loaded.len(), 2);
        assert!(loaded
            .iter()
            .any(|s| s.id == "s2" && s.title == "Updated Title"));
        assert_eq!(
            store.load_session("s2").unwrap().map(|s| s.title),
            Some("Updated Title".to_string())
        );

        store.delete_session("s1").unwrap();
        assert!(store.load_session("s1").unwrap().is_none());
        let after_del = store.load_workspace_sessions("/tmp/ws-a").unwrap();
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].id, "s2");
    }

    #[test]
    fn sqlite_session_store_tail_deltas_and_workspace_isolation() {
        let dir = tempdir().unwrap();
        let store = SessionStore::open_in_dir(dir.path()).unwrap();

        let tail = vec![(0, pi_agent_core::Message::user("early"))];
        assert!(!store.upsert_tail_delta("missing", "T", 10, &tail).unwrap());

        let mut base = Session::new("s-tail", "Init");
        base.updated_at = 100;
        base.messages.push(pi_agent_core::Message::user("u0"));
        store.upsert_session(&base, "/tmp/ws-a").unwrap();

        let empty_ws_sess = Session::new("s-empty-ws", "Other");
        store.upsert_session(&empty_ws_sess, "").unwrap();
        let ws_b_sess = Session::new("s-ws-b", "B");
        store.upsert_session(&ws_b_sess, "/tmp/ws-b").unwrap();

        assert!(store
            .upsert_tail_delta(
                "s-tail",
                "Renamed",
                200,
                &[(1, pi_agent_core::Message::assistant("a1"))],
            )
            .unwrap());

        let loaded = store.load_session("s-tail").unwrap().unwrap();
        assert_eq!(loaded.title, "Renamed");
        assert_eq!(loaded.updated_at, 200);
        assert_eq!(loaded.messages.len(), 2);
        assert_eq!(loaded.messages[1].content, "a1");

        // Workspace isolation: empty workspace & ws-b must not leak into ws-a
        let ws_a = store.load_workspace_sessions("/tmp/ws-a").unwrap();
        assert_eq!(ws_a.len(), 1);
        assert_eq!(ws_a[0].id, "s-tail");
        assert_eq!(ws_a[0].messages.len(), 2);

        // Full upsert clears deltas
        store.upsert_session(&loaded, "/tmp/ws-a").unwrap();
        let delta_count: i64 = store
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM session_tail_deltas WHERE session_id = 's-tail'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(delta_count, 0);
    }
}
