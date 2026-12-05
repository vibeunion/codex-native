use anyhow::Context;
use pi_agent_core::Session;
use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::Mutex;

/// Incremental SQLite-backed session persistence store (WAL mode).
/// Stored at `<managed_data_dir>/sessions.sqlite` with per-workspace indexing.
pub struct SessionStore {
    conn: Mutex<Connection>,
}

impl SessionStore {
    pub fn open_default() -> anyhow::Result<Self> {
        let dir = pi_agent_core::default_managed_data_dir()
            .unwrap_or_else(|| std::env::temp_dir().join("codex-native"));
        Self::open_in_dir(&dir)
    }

    pub fn open_in_dir(dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("create session store dir {}", dir.display()))?;
        let db_path = dir.join("sessions.sqlite");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("open SQLite session store {}", db_path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS sessions (
                 id TEXT PRIMARY KEY,
                 workspace TEXT NOT NULL DEFAULT '',
                 title TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 payload_json TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_sessions_ws_updated
                 ON sessions(workspace, updated_at DESC);",
        )
        .context("initialize SQLite session store schema")?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert_session(&self, session: &Session, fallback_workspace: &str) -> anyhow::Result<()> {
        let workspace = session
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_workspace);
        let payload_json = serde_json::to_string(session)
            .context("serialize session for SQLite store")?;
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        conn.execute(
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
        Ok(())
    }

    pub fn delete_session(&self, id: &str) -> anyhow::Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        conn.execute("DELETE FROM sessions WHERE id = ?1", params![id])
            .context("delete session from SQLite store")?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn load_all_sessions(&self) -> anyhow::Result<Vec<Session>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM sessions ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for json in rows.flatten() {
            if let Ok(session) = serde_json::from_str::<Session>(&json) {
                out.push(session);
            }
        }
        Ok(out)
    }

    pub fn load_workspace_sessions(&self, workspace: &str) -> anyhow::Result<Vec<Session>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SessionStore mutex poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM sessions
             WHERE workspace = ?1 OR workspace = ''
             ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map(params![workspace], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for json in rows.flatten() {
            if let Ok(session) = serde_json::from_str::<Session>(&json) {
                out.push(session);
            }
        }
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
        let existing_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sessions WHERE workspace = ?1",
            params![fallback_workspace],
            |row| row.get(0),
        )?;
        if existing_count > 0 {
            return Ok(0);
        }

        let tx = conn.transaction()?;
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
                    if stmt
                        .execute(params![&s.id, ws, &s.title, s.updated_at, json])
                        .is_ok()
                    {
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
            .migrate_if_empty(&[s1.clone()], "/tmp/ws-a")
            .unwrap();
        assert_eq!(migrated, 1);
        // Second call is idempotent when workspace is non-empty.
        assert_eq!(store.migrate_if_empty(&[s1], "/tmp/ws-a").unwrap(), 0);

        let mut s2 = Session::new("s2", "Second");
        s2.title = "Updated Title".into();
        store.upsert_session(&s2, "/tmp/ws-a").unwrap();

        let loaded = store.load_workspace_sessions("/tmp/ws-a").unwrap();
        assert_eq!(loaded.len(), 2);
        assert!(loaded.iter().any(|s| s.id == "s2" && s.title == "Updated Title"));

        store.delete_session("s1").unwrap();
        let after_del = store.load_workspace_sessions("/tmp/ws-a").unwrap();
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].id, "s2");
    }
}
