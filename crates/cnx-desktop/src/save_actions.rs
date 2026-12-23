//! Desktop-state save actions: delta/enqueue/sync persistence plus the storage-error
//! retry flow, split out of `interactions.rs` to keep that module under its line budget.

use super::*;

impl PiDesktopApp {
    fn record_pending_failed_save(&mut self, incoming: ui_state::PendingFailedSave) {
        if let Some(existing) = self.persistence.pending_failed_save.as_mut() {
            for (id, op) in incoming.dirty_ops {
                existing.removed_sessions.remove(&id);
                existing.dirty_ops.insert(id, op);
            }
            for id in incoming.removed_sessions {
                existing.dirty_ops.remove(&id);
                existing.removed_sessions.insert(id);
            }
        } else {
            self.persistence.pending_failed_save = Some(incoming);
        }
    }

    pub fn persist_session_deltas_only(&mut self) {
        if self.persistence.storage_read_failed {
            return;
        }
        let (dirty_ops, removed_sessions) = self.collect_dirty_session_ops();
        if dirty_ops.is_empty() && removed_sessions.is_empty() {
            return;
        }
        let snapshot = ui_state::PendingFailedSave {
            dirty_ops: dirty_ops.clone(),
            removed_sessions: removed_sessions.clone(),
        };
        self.persistence
            .save_worker
            .enqueue_session_ops_only(dirty_ops, removed_sessions);
        // SaveWorker runs asynchronously and retains its own retry_dirty/retry_removed across
        // failures. Only merge into pending_failed_save when an error is already reported, and
        // never clear pending_failed_save until a save actually completes without error.
        if let Some(error) = self.persistence.save_worker.last_error() {
            self.persistence.storage_error = format!("保存失败 / Save failed: {error}");
            self.record_pending_failed_save(snapshot);
        }
    }

    pub fn persist_active_session(&mut self) {
        if self.persistence.storage_read_failed {
            return;
        } // Never overwrite an unreadable history with a default document.
        let (meta, dirty_ops, removed_sessions) = self.build_save_delta_ops();
        let snapshot = ui_state::PendingFailedSave {
            dirty_ops: dirty_ops.clone(),
            removed_sessions: removed_sessions.clone(),
        };
        self.persistence
            .save_worker
            .enqueue_delta_ops(meta, dirty_ops, removed_sessions);
        if let Some(error) = self.persistence.save_worker.last_error() {
            self.persistence.storage_error = format!("保存失败 / Save failed: {error}");
            self.record_pending_failed_save(snapshot);
        }
    }

    pub fn sync_save_worker_error(&mut self) {
        if self.persistence.storage_read_failed {
            return;
        }
        match self.persistence.save_worker.last_error() {
            Some(error) => {
                self.persistence.storage_error = format!("保存失败 / Save failed: {error}");
            }
            None => {
                self.persistence.storage_error.clear();
                self.persistence.pending_failed_save = None;
            }
        }
    }

    pub fn retry_persist_active_session_action(&mut self, cx: &mut Context<Self>) {
        if self.persistence.storage_read_failed {
            return;
        }
        self.persistence.save_worker.clear_last_error();
        // Re-issue the exact ops that failed last time (the in-memory change signatures may
        // already have advanced, so collecting fresh ops alone would retry nothing), merged with
        // whatever changed since.
        let failed = self.persistence.pending_failed_save.take();
        let (meta, mut dirty_ops, mut removed_sessions) = self.build_save_delta_ops();
        if let Some(previous) = failed {
            for (id, op) in previous.dirty_ops {
                dirty_ops.entry(id).or_insert(op);
            }
            removed_sessions.extend(previous.removed_sessions);
        }
        let snapshot = ui_state::PendingFailedSave {
            dirty_ops: dirty_ops.clone(),
            removed_sessions: removed_sessions.clone(),
        };
        let outcome =
            self.persistence
                .save_worker
                .save_delta_ops_sync(meta, dirty_ops, removed_sessions);
        match outcome {
            Ok(()) => {
                self.persistence.storage_error.clear();
                self.persistence.pending_failed_save = None;
                self.push_toast(
                    crate::toast_stack::ToastKind::Success,
                    self.tr("保存已重试成功", "Retry save succeeded")
                        .to_string(),
                    None,
                    cx,
                );
            }
            Err(error) => {
                self.persistence.storage_error = format!("保存失败 / Save failed: {error}");
                self.persistence.pending_failed_save = Some(snapshot);
                self.push_toast(
                    crate::toast_stack::ToastKind::Error,
                    self.tr(
                        "保存重试仍失败：设置未保存，不影响当前对话",
                        "Retry save still failed: settings were not saved; your chat is unaffected",
                    )
                    .to_string(),
                    Some(error),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub fn dismiss_storage_warning_action(&mut self, cx: &mut Context<Self>) {
        self.persistence.save_worker.clear_last_error();
        self.persistence.storage_error.clear();
        self.persistence.storage_error_details_open = false;
        cx.notify();
    }

    pub fn persist_active_session_sync(&mut self) {
        if self.persistence.storage_read_failed {
            return;
        } // Never overwrite an unreadable history with a default document.
        let (meta, dirty_ops, removed_sessions) = self.build_save_delta_ops();
        let snapshot = ui_state::PendingFailedSave {
            dirty_ops: dirty_ops.clone(),
            removed_sessions: removed_sessions.clone(),
        };
        match self
            .persistence
            .save_worker
            .save_delta_ops_sync(meta, dirty_ops, removed_sessions)
        {
            Ok(()) => {
                self.persistence.storage_error.clear();
                self.persistence.pending_failed_save = None;
            }
            Err(error) => {
                self.persistence.storage_error = format!("保存失败 / Save failed: {error}");
                self.persistence.pending_failed_save = Some(snapshot);
            }
        }
    }
}
