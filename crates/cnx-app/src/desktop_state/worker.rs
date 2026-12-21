use super::storage::{SavedDesktopMeta, SessionSaveOp, Store};
use std::{
    collections::{HashMap, HashSet},
    sync::{mpsc, Arc, Mutex},
};

#[allow(clippy::large_enum_variant)]
enum SaveRequest {
    Delta {
        meta: Option<SavedDesktopMeta>,
        dirty_ops: HashMap<String, SessionSaveOp>,
        removed_sessions: HashSet<String>,
        reply: Option<mpsc::Sender<Result<(), String>>>,
    },
    #[allow(dead_code)]
    Flush(mpsc::Sender<()>),
}

fn merge_session_save_op(
    slot: &mut HashMap<String, SessionSaveOp>,
    id: String,
    incoming: SessionSaveOp,
) {
    match (slot.get_mut(&id), incoming) {
        (
            Some(SessionSaveOp::Full(existing)),
            SessionSaveOp::TailDelta {
                title,
                updated_at,
                tail_messages,
            },
        ) => {
            existing.title = title;
            existing.updated_at = existing.updated_at.max(updated_at);
            for (seq_index, msg) in tail_messages {
                if seq_index < existing.messages.len() {
                    existing.messages[seq_index] = msg;
                } else {
                    existing.messages.push(msg);
                }
            }
        }
        (
            Some(SessionSaveOp::TailDelta {
                title: ex_title,
                updated_at: ex_ts,
                tail_messages: ex_tail,
            }),
            SessionSaveOp::TailDelta {
                title,
                updated_at,
                tail_messages,
            },
        ) => {
            *ex_title = title;
            *ex_ts = (*ex_ts).max(updated_at);
            for (seq_index, msg) in tail_messages {
                if let Some(existing_entry) = ex_tail.iter_mut().find(|(ix, _)| *ix == seq_index) {
                    existing_entry.1 = msg;
                } else {
                    ex_tail.push((seq_index, msg));
                }
            }
        }
        (_, op) => {
            slot.insert(id, op);
        }
    }
}

pub struct SaveWorker {
    tx: Option<mpsc::Sender<SaveRequest>>,
    handle: Option<std::thread::JoinHandle<()>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl SaveWorker {
    #[allow(dead_code)]
    pub fn spawn(store: Arc<Mutex<Store>>) -> Self {
        Self::spawn_with_fts(store, None)
    }

    pub fn spawn_with_fts(
        store: Arc<Mutex<Store>>,
        fts: Option<Arc<crate::fts_index::FtsIndex>>,
    ) -> Self {
        Self::spawn_with_stores(store, fts, None)
    }

    pub fn spawn_with_stores(
        store: Arc<Mutex<Store>>,
        fts: Option<Arc<crate::fts_index::FtsIndex>>,
        session_store: Option<(Arc<crate::session_store::SessionStore>, String)>,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<SaveRequest>();
        let last_error = Arc::new(Mutex::new(None));
        let err_slot = last_error.clone();
        let handle = std::thread::Builder::new()
            .name("desktop-state-saver".to_string())
            .spawn(move || {
                let mut retry_dirty: HashMap<String, SessionSaveOp> = HashMap::new();
                let mut retry_removed: HashSet<String> = HashSet::new();

                while let Ok(first) = rx.recv() {
                    let mut latest_meta: Option<SavedDesktopMeta> = None;
                    let mut merged_dirty = std::mem::take(&mut retry_dirty);
                    let mut merged_removed = std::mem::take(&mut retry_removed);
                    let mut replies = Vec::new();
                    let mut flush_replies = Vec::new();

                    let mut absorb = |req: SaveRequest| match req {
                        SaveRequest::Delta {
                            meta,
                            dirty_ops,
                            removed_sessions,
                            reply,
                        } => {
                            if let Some(m) = meta {
                                latest_meta = Some(m);
                            }
                            for (id, op) in dirty_ops {
                                merged_removed.remove(&id);
                                merge_session_save_op(&mut merged_dirty, id, op);
                            }
                            for id in removed_sessions {
                                merged_dirty.remove(&id);
                                merged_removed.insert(id);
                            }
                            if let Some(r) = reply {
                                replies.push(r);
                            }
                        }
                        SaveRequest::Flush(r) => {
                            flush_replies.push(r);
                        }
                    };

                    absorb(first);
                    while let Ok(next) = rx.try_recv() {
                        absorb(next);
                    }

                    if latest_meta.is_some() || !merged_dirty.is_empty() || !merged_removed.is_empty()
                    {
                        let outcome = {
                            let locked = store.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(meta) = latest_meta.as_ref() {
                                locked.save_delta_ops(meta, &merged_dirty, &merged_removed)
                            } else {
                                locked.save_session_ops_only(&merged_dirty, &merged_removed)
                            }
                        }
                        .map_err(|e| format!("{e:#}"));
                        match &outcome {
                            Ok(()) => {
                                *err_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                if let Some(ref fts) = fts {
                                    for (id, op) in &merged_dirty {
                                        let res = match op {
                                            SessionSaveOp::Full(session) => {
                                                fts.upsert_session(session)
                                            }
                                            SessionSaveOp::TailDelta {
                                                title,
                                                updated_at,
                                                tail_messages,
                                            } => {
                                                let msgs: Vec<cnx_runtime::Message> =
                                                    tail_messages
                                                        .iter()
                                                        .map(|(_, m)| m.clone())
                                                        .collect();
                                                fts.upsert_session_messages(
                                                    id,
                                                    title,
                                                    *updated_at,
                                                    &msgs,
                                                )
                                            }
                                        };
                                        if let Err(err) = res {
                                            tracing::warn!(
                                                "FTS index upsert failed for {id}: {err}"
                                            );
                                        }
                                    }
                                    for id in &merged_removed {
                                        if let Err(err) = fts.remove_session(id) {
                                            tracing::warn!(
                                                "FTS index remove failed for {id}: {err}"
                                            );
                                        }
                                    }
                                }
                                if let Some((ref sql_store, ref ws_key)) = session_store {
                                    for (id, op) in &merged_dirty {
                                        match op {
                                            SessionSaveOp::Full(session) => {
                                                if let Err(err) =
                                                    sql_store.upsert_session(session, ws_key)
                                                {
                                                    tracing::warn!(
                                                        "SQLite session upsert failed for {id}: {err}"
                                                    );
                                                }
                                            }
                                            SessionSaveOp::TailDelta {
                                                title,
                                                updated_at,
                                                tail_messages,
                                            } => match sql_store.upsert_tail_delta(
                                                id,
                                                title,
                                                *updated_at,
                                                tail_messages,
                                            ) {
                                                Ok(true) => {}
                                                Ok(false) => {
                                                    let loaded = store
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner())
                                                        .load_session(id);
                                                    match loaded {
                                                        Ok(Some(session)) => {
                                                            if let Err(err) = sql_store
                                                                .upsert_session(&session, ws_key)
                                                            {
                                                                tracing::warn!(
                                                                    "SQLite fallback upsert failed for {id}: {err}"
                                                                );
                                                            }
                                                        }
                                                        Ok(None) => {}
                                                        Err(err) => {
                                                            tracing::warn!(
                                                                "SQLite fallback load failed for {id}: {err}"
                                                            );
                                                        }
                                                    }
                                                }
                                                Err(err) => {
                                                    tracing::warn!(
                                                        "SQLite tail delta upsert failed for {id}: {err}"
                                                    );
                                                }
                                            },
                                        }
                                    }
                                    for id in &merged_removed {
                                        if let Err(err) = sql_store.delete_session(id) {
                                            tracing::warn!(
                                                "SQLite session delete failed for {id}: {err}"
                                            );
                                        }
                                    }
                                }
                            }
                            Err(msg) => {
                                *err_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some(msg.clone());
                                retry_dirty = merged_dirty;
                                retry_removed = merged_removed;
                            }
                        }
                        for r in replies {
                            let _ = r.send(outcome.clone());
                        }
                    } else {
                        // Flush-only wakeup; preserve any pending retry buffers if we had no new meta.
                        retry_dirty = merged_dirty;
                        retry_removed = merged_removed;
                    }

                    for f in flush_replies {
                        let _ = f.send(());
                    }
                }
            })
            .expect("spawn desktop-state-saver");

        Self {
            tx: Some(tx),
            handle: Some(handle),
            last_error,
        }
    }

    pub fn enqueue_delta_ops(
        &self,
        meta: SavedDesktopMeta,
        dirty_ops: HashMap<String, SessionSaveOp>,
        removed_sessions: HashSet<String>,
    ) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(SaveRequest::Delta {
                meta: Some(meta),
                dirty_ops,
                removed_sessions,
                reply: None,
            });
        }
    }

    pub fn enqueue_session_ops_only(
        &self,
        dirty_ops: HashMap<String, SessionSaveOp>,
        removed_sessions: HashSet<String>,
    ) {
        if dirty_ops.is_empty() && removed_sessions.is_empty() {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(SaveRequest::Delta {
                meta: None,
                dirty_ops,
                removed_sessions,
                reply: None,
            });
        }
    }

    pub fn save_delta_ops_sync(
        &self,
        meta: SavedDesktopMeta,
        dirty_ops: HashMap<String, SessionSaveOp>,
        removed_sessions: HashSet<String>,
    ) -> Result<(), String> {
        let Some(tx) = &self.tx else {
            return Err("Save worker is shut down".into());
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx
            .send(SaveRequest::Delta {
                meta: Some(meta),
                dirty_ops,
                removed_sessions,
                reply: Some(reply_tx),
            })
            .is_err()
        {
            return Err("Save worker channel closed".into());
        }
        reply_rx
            .recv()
            .unwrap_or_else(|_| Err("Save worker terminated before replying".into()))
    }

    #[allow(dead_code)]
    pub fn flush(&self) {
        if let Some(tx) = &self.tx {
            let (done_tx, done_rx) = mpsc::channel();
            if tx.send(SaveRequest::Flush(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn clear_last_error(&self) {
        *self.last_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl Drop for SaveWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SaveWorker;
    use crate::desktop_state::storage::{SavedDesktop, SavedDesktopMeta, SessionSaveOp, Store};
    use crate::session_store::SessionStore;
    use cnx_runtime::{Message, Session};
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex};
    use tempfile::tempdir;

    #[test]
    fn enqueue_session_ops_only_writes_tail_delta_without_bumping_revision_or_dropping_meta() {
        let dir = tempdir().unwrap();
        let store_path = dir.path().join("desktop.json");
        let ws_key = dir.path().display().to_string();
        let mut session = Session::new("s-worker-test", "Init");
        session.messages.push(Message::user("hi"));
        let session_id = session.id.clone();

        let store = Arc::new(Mutex::new(Store::for_path(store_path.clone())));
        let mut init_meta = SavedDesktopMeta {
            active_id: session_id.clone(),
            ..SavedDesktopMeta::default()
        };
        init_meta
            .session_files
            .insert(session_id.clone(), Store::session_filename(&session_id));
        let mut full_ops = HashMap::new();
        full_ops.insert(session_id.clone(), SessionSaveOp::Full(session.clone()));
        store
            .lock()
            .unwrap()
            .save_delta_ops(&init_meta, &full_ops, &HashSet::new())
            .unwrap();
        let initial_rev = store.lock().unwrap().disk_revision().unwrap();
        assert_eq!(initial_rev, Some(1));

        let sql_store = Arc::new(SessionStore::open_in_dir(dir.path()).unwrap());
        sql_store.upsert_session(&session, &ws_key).unwrap();

        let worker = SaveWorker::spawn_with_stores(
            Arc::clone(&store),
            None,
            Some((Arc::clone(&sql_store), ws_key)),
        );

        let mut msg2 = Message::assistant("streaming reply");
        msg2.id = "m-stream".to_string();
        let mut delta_ops = HashMap::new();
        delta_ops.insert(
            session_id.clone(),
            SessionSaveOp::TailDelta {
                title: "Init".to_string(),
                updated_at: session.updated_at + 10,
                tail_messages: vec![(1, msg2)],
            },
        );
        worker.enqueue_session_ops_only(delta_ops, HashSet::new());
        worker.flush();
        assert!(worker.last_error().is_none());

        // Revision stays 1 (no desktop.json rewrite), while .jsonl + SQLite receive the tail delta.
        assert_eq!(store.lock().unwrap().disk_revision().unwrap(), Some(1));
        let loaded = store
            .lock()
            .unwrap()
            .load_session(&session_id)
            .unwrap()
            .unwrap();
        assert_eq!(loaded.messages.len(), 2);
        assert_eq!(loaded.messages[1].content, "streaming reply");

        let sql_loaded = sql_store.load_session(&session_id).unwrap().unwrap();
        assert_eq!(sql_loaded.messages.len(), 2);
        assert_eq!(sql_loaded.messages[1].content, "streaming reply");

        // Coalescing check: Some(meta) followed immediately by None must still write meta & bump rev.
        let mut next_meta = init_meta.clone();
        next_meta
            .drafts
            .insert(session_id.clone(), "draft".to_string());
        worker.enqueue_delta_ops(next_meta, HashMap::new(), HashSet::new());
        let mut delta_ops_2 = HashMap::new();
        delta_ops_2.insert(
            session_id.clone(),
            SessionSaveOp::TailDelta {
                title: "Init".to_string(),
                updated_at: session.updated_at + 20,
                tail_messages: vec![(1, Message::assistant("streaming done"))],
            },
        );
        worker.enqueue_session_ops_only(delta_ops_2, HashSet::new());
        worker.flush();

        assert_eq!(store.lock().unwrap().disk_revision().unwrap(), Some(2));
        let final_doc: SavedDesktop = store.lock().unwrap().load().unwrap();
        assert_eq!(
            final_doc.drafts.get(&session_id).map(String::as_str),
            Some("draft")
        );
    }
}
