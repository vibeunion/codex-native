use super::*;

impl PiDesktopApp {
    pub(super) fn active_user_turn_id_for_session(&self, session_id: &str) -> Option<String> {
        self.session_ref(session_id)?
            .messages
            .iter()
            .rev()
            .find(|m| m.role == cnx_runtime::Role::User)
            .map(|m| m.id.clone())
    }

    pub(super) fn capture_tool_baseline_for_session(
        &mut self,
        session_id: &str,
        call: &cnx_runtime::ToolCall,
    ) {
        if !matches!(
            call.name.as_str(),
            "write_file" | "edit_file" | "apply_patch"
        ) {
            return;
        }
        let paths: Vec<String> = if call.name == "apply_patch" {
            call.arguments
                .get("patch")
                .or_else(|| call.arguments.get("input"))
                .and_then(|v| v.as_str())
                .map(cnx_runtime::extract_patch_paths)
                .unwrap_or_default()
        } else {
            call.arguments
                .get("path")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .into_iter()
                .collect()
        };
        if paths.is_empty() {
            return;
        }
        let Some(turn_id) = self.active_user_turn_id_for_session(session_id) else {
            return;
        };
        let session_ws = self.session_workspace_dir(session_id);
        let state = self.task_states.entry(session_id.to_string()).or_default();
        let record = state
            .rewind_records
            .entry(turn_id.clone())
            .or_insert_with(|| cnx_runtime::rewind::TurnRewindRecord {
                turn_id,
                files: Vec::new(),
                rewound: false,
            });
        for path in paths {
            if !record.files.iter().any(|existing| existing.path == path) {
                if let Ok(baseline) = cnx_runtime::rewind::capture_file_baseline(&session_ws, &path)
                {
                    record.files.push(baseline);
                }
            }
        }
    }

    pub(super) fn record_tool_diff_for_session(
        &mut self,
        session_id: &str,
        call_id: &str,
        name: &str,
    ) {
        if !matches!(name, "write_file" | "edit_file" | "apply_patch") {
            return;
        }
        let paths: Vec<String> = self
            .session_ref(session_id)
            .and_then(|session| {
                session.messages.iter().rev().find_map(|msg| {
                    let call = msg.tool_calls.as_ref()?.iter().find(|c| c.id == call_id)?;
                    if name == "apply_patch" {
                        call.arguments
                            .get("patch")
                            .or_else(|| call.arguments.get("input"))
                            .and_then(|v| v.as_str())
                            .map(cnx_runtime::extract_patch_paths)
                    } else {
                        call.arguments
                            .get("path")
                            .and_then(|v| v.as_str())
                            .map(|s| vec![s.trim().to_string()])
                    }
                })
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if paths.is_empty() {
            return;
        }
        let Some(turn_id) = self.active_user_turn_id_for_session(session_id) else {
            return;
        };
        let session_ws = self.session_workspace_dir(session_id);
        let state = self.task_states.entry(session_id.to_string()).or_default();
        for path in paths {
            let counts = state
                .rewind_records
                .get_mut(&turn_id)
                .and_then(|record| record.files.iter_mut().find(|f| f.path == path))
                .and_then(|baseline| {
                    cnx_runtime::rewind::record_after_state(&session_ws, baseline)
                        .ok()
                        .flatten()
                });
            let changes = state.file_changes.entry(turn_id.clone()).or_default();
            let (additions, deletions) = counts
                .map(|c| (Some(c.additions), Some(c.deletions)))
                .unwrap_or((None, None));
            if let Some(existing) = changes.items.iter_mut().find(|item| item.path == path) {
                existing.additions = additions;
                existing.deletions = deletions;
            } else {
                changes.items.push(crate::task_state::FileChangeItem {
                    path,
                    additions,
                    deletions,
                });
            }
        }
    }

    pub fn rewind_turn_files(&mut self, turn_id: &str, cx: &mut Context<Self>) {
        if self.is_executing {
            return;
        }
        let Some(record) = self
            .task_states
            .get(&self.session.id)
            .and_then(|state| state.rewind_records.get(turn_id))
            .cloned()
        else {
            self.run_error = Some(
                self.tr(
                    "该轮次没有可撤销的文件快照。",
                    "No file snapshot is available to rewind for this turn.",
                )
                .into(),
            );
            cx.notify();
            return;
        };
        if record.rewound {
            return;
        }

        let rewind_root = self.session_workspace_dir(&self.session.id);
        match cnx_runtime::rewind::rewind_turn(&rewind_root, &record, false) {
            Ok(cnx_runtime::rewind::RewindOutcome::Restored {
                restored_files,
                removed_files,
            }) => {
                if let Some(saved_record) = self
                    .task_states
                    .get_mut(&self.session.id)
                    .and_then(|state| state.rewind_records.get_mut(turn_id))
                {
                    saved_record.rewound = true;
                }
                self.run_error = None;
                let total = restored_files.len() + removed_files.len();
                self.status_message = if self.language == Language::Chinese {
                    format!("已撤销本轮变更（恢复/清理 {total} 个文件）")
                } else {
                    format!("Rewound turn changes ({total} file(s) restored/removed)")
                };
                self.capture_task_state();
                self.persist_active_session();
                if self.review_ui.review_visible {
                    self.refresh_review(cx);
                }
            }
            Ok(cnx_runtime::rewind::RewindOutcome::Conflict {
                modified_externally,
            }) => {
                self.run_error = Some(if self.language == Language::Chinese {
                    format!(
                        "无法自动撤销，以下文件在轮次后被外部修改：{}",
                        modified_externally.join(", ")
                    )
                } else {
                    format!(
                        "Cannot safely rewind because files changed externally: {}",
                        modified_externally.join(", ")
                    )
                });
            }
            Ok(cnx_runtime::rewind::RewindOutcome::Unrewoundable { reasons }) => {
                self.run_error = Some(reasons.join("; "));
            }
            Err(error) => {
                self.run_error = Some(error.to_string());
            }
        }
        cx.notify();
    }

    pub fn rewind_code_and_chat_to_turn(
        &mut self,
        turn_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_executing {
            return;
        }
        let Some(anchor) = self.session.messages.iter().position(|m| m.id == turn_id) else {
            return;
        };
        let user_anchor = (0..=anchor)
            .rev()
            .find(|&idx| self.session.messages[idx].role == cnx_runtime::Role::User)
            .unwrap_or(anchor);
        let recovered_prompt = if self.session.messages[user_anchor].role == cnx_runtime::Role::User
        {
            self.session.messages[user_anchor].content.clone()
        } else {
            String::new()
        };

        let candidate_turn_ids: Vec<String> = self.session.messages[user_anchor..]
            .iter()
            .map(|m| m.id.clone())
            .rev()
            .collect();
        let records_to_rewind: Vec<(String, cnx_runtime::rewind::TurnRewindRecord)> = self
            .task_states
            .get(&self.session.id)
            .map(|state| {
                candidate_turn_ids
                    .iter()
                    .filter_map(|tid| {
                        state
                            .rewind_records
                            .get(tid)
                            .filter(|rec| !rec.rewound && !rec.files.is_empty())
                            .cloned()
                            .map(|rec| (tid.clone(), rec))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let rewind_root = self.session_workspace_dir(&self.session.id);
        let mut restored_total = 0usize;
        let mut rewound_turn_ids = Vec::new();

        for (tid, record) in records_to_rewind {
            match cnx_runtime::rewind::rewind_turn(&rewind_root, &record, false) {
                Ok(cnx_runtime::rewind::RewindOutcome::Restored {
                    restored_files,
                    removed_files,
                }) => {
                    restored_total += restored_files.len() + removed_files.len();
                    rewound_turn_ids.push(tid);
                }
                Ok(cnx_runtime::rewind::RewindOutcome::Conflict {
                    modified_externally,
                }) => {
                    self.run_error = Some(if self.language == Language::Chinese {
                        format!(
                            "已中止时间旅行回溯，文件在检查点后被外部修改：{}",
                            modified_externally.join(", ")
                        )
                    } else {
                        format!(
                            "Time-travel rewind aborted; files modified externally: {}",
                            modified_externally.join(", ")
                        )
                    });
                    cx.notify();
                    return;
                }
                Ok(cnx_runtime::rewind::RewindOutcome::Unrewoundable { reasons }) => {
                    self.run_error = Some(reasons.join("; "));
                    cx.notify();
                    return;
                }
                Err(err) => {
                    self.run_error = Some(err.to_string());
                    cx.notify();
                    return;
                }
            }
        }

        if let Some(state) = self.task_states.get_mut(&self.session.id) {
            for tid in &rewound_turn_ids {
                if let Some(rec) = state.rewind_records.get_mut(tid) {
                    rec.rewound = true;
                }
            }
        }

        self.record_codex_thread_rollback_before_cut(user_anchor);
        let _ = self.session.fork_branch_at(user_anchor, Vec::new());
        let surviving_ids: std::collections::HashSet<String> =
            self.session.messages.iter().map(|m| m.id.clone()).collect();
        if let Some(live_q) = self.follow_up_queues.get_mut(&self.session.id) {
            live_q.retain(|item| match &item.enqueued_after_message_id {
                Some(anchor_id) => surviving_ids.contains(anchor_id),
                None => false,
            });
        }
        if let Some(st) = self.task_states.get_mut(&self.session.id) {
            let _ = st.prune_queued_prompts_after_rewind(&surviving_ids);
        }
        self.clear_session_ephemeral_ui_caches();
        if !recovered_prompt.trim().is_empty() {
            self.input_state.update(cx, |inp, cx| {
                inp.set_value(recovered_prompt, window, cx);
                inp.focus(window, cx);
            });
        }
        self.run_error = None;
        self.status_message = if self.language == Language::Chinese {
            format!("已同步回溯对话分支并恢复 {restored_total} 个文件（原分支已保留在分叉历史中）")
        } else {
            format!("Time-travel rewound chat & {restored_total} file(s) (branch preserved)")
        };
        self.capture_task_state();
        self.persist_active_session();
        if self.review_ui.review_visible {
            self.refresh_review(cx);
        }
        cx.notify();
    }

    pub(crate) fn record_codex_thread_rollback_before_cut(&mut self, cut_idx: usize) {
        if cut_idx == 0 {
            self.session.codex_thread_id = None;
            self.aux_ui.pending_codex_rollbacks.remove(&self.session.id);
            return;
        }
        if self.session.codex_thread_id.is_none() || cut_idx >= self.session.messages.len() {
            return;
        }
        let dropped_turns = self.session.messages[cut_idx..]
            .iter()
            .filter(|m| m.role == cnx_runtime::Role::User)
            .count() as u32;
        if dropped_turns > 0 {
            let entry = self
                .aux_ui
                .pending_codex_rollbacks
                .entry(self.session.id.clone())
                .or_insert(0);
            *entry = entry.saturating_add(dropped_turns);
        }
    }
}
