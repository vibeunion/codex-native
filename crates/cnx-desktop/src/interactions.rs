use super::*;
use cnx_runtime::agent_config::{self, ExportOptions, TrustMode};
use cnx_runtime::ModelConfig;
use desktop_state::{Automation, SavedDesktop};
use gpui_kit::component::notification::Notification;
use std::fs;
use std::time::Duration;
struct CodexConfigImportNotice;
mod automations_settings;
mod codex_workflows;
mod composer_workspace;
mod ecosystem_review;
mod gh_devops_actions;
mod git_mcp_arena;
mod github_files;
mod import_config;
mod lsp_ops;
pub(crate) mod parity_v12_actions;
mod remote_control;
mod terminal_voice_swarm;
mod thread_ext_actions;
mod workspace_tools;
#[cfg(test)]
pub(crate) use crate::ui_primitives::format_pasted_snippets_block;
pub(crate) use crate::ui_primitives::{
    apply_custom_keybindings, bind_keys, detect_shortcut_conflict, primary_key, session_change_sig,
    BUILTIN_AUTOMATION_TEMPLATES,
};

pub(super) fn read_text_file_bounded(
    path: &std::path::Path,
    max_bytes: u64,
) -> Result<String, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|err| format!("Read failed: {err}"))?;
    if let Ok(meta) = file.metadata() {
        if meta.len() > max_bytes {
            return Err(format!(
                "Read failed: file {} exceeds {} MiB limit",
                path.display(),
                (max_bytes / (1024 * 1024)).max(1)
            ));
        }
    }
    let mut raw = String::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_string(&mut raw)
        .map_err(|err| format!("Read failed: {err}"))?;
    if raw.len() as u64 > max_bytes {
        return Err(format!(
            "Read failed: file {} exceeds {} MiB limit",
            path.display(),
            (max_bytes / (1024 * 1024)).max(1)
        ));
    }
    Ok(raw)
}
async fn read_tokio_stream_bounded(
    mut stream: impl tokio::io::AsyncRead + Unpin,
    max_bytes: usize,
) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut out = Vec::with_capacity(max_bytes.min(8192));
    let mut buf = [0u8; 8192];
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if out.len() < max_bytes {
            let keep = n.min(max_bytes - out.len());
            out.extend_from_slice(&buf[..keep]);
        }
    }
    Ok(out)
}
pub(super) async fn run_tokio_command_bounded(
    cmd: &mut tokio::process::Command,
    label: &str,
    timeout: Duration,
    max_stream_bytes: usize,
) -> anyhow::Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    cnx_protocol::hide_tokio_console_window(cmd);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("{label} stdout unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| anyhow::anyhow!("{label} stderr unavailable"))?;
    tokio::time::timeout(timeout, async move {
        let (out_res, err_res, wait_res) = tokio::join!(
            read_tokio_stream_bounded(stdout, max_stream_bytes),
            read_tokio_stream_bounded(stderr, max_stream_bytes),
            child.wait(),
        );
        let status = wait_res?;
        Ok((status, out_res?, err_res?))
    })
    .await
    .map_err(|_| anyhow::anyhow!("{label} timed out after {:.0}s", timeout.as_secs_f32()))?
}
impl PiDesktopApp {
    pub(super) fn touch_session_lru(&mut self, id: &str) {
        self.session_lru.retain(|existing| existing != id);
        self.session_lru.push_back(id.to_string());
    }
    pub(super) fn insert_loaded_session(&mut self, id: &str, mut session: Session) {
        if !session.engine.is_compiled() {
            session.set_engine(cnx_runtime::EngineKind::default());
        }
        let has_sensenova_channel =
            crate::bootstrap::provider_init::registry_has_configured_sensenova_channel(
                &self.provider_ui.provider_registry,
            );
        let active_key_for_heal = self
            .provider_ui
            .provider_registry
            .active_model()
            .map(|m| m.key.clone());
        let healed_foreign_sensenova =
            crate::bootstrap::provider_init::sanitize_foreign_sensenova_session_fields(
                &mut session,
                has_sensenova_channel,
                active_key_for_heal.as_deref(),
            );
        cnx_app::task_state::reconcile_interrupted_tools(&mut session.messages);
        if !session.widget_states.is_empty() {
            self.aux_ui
                .widget_states
                .import_session_json(id, &session.widget_states);
        }
        if !healed_foreign_sensenova {
            self.persistence
                .last_saved_session_sigs
                .insert(id.to_string(), session_change_sig(&session));
        }
        self.persistence
            .last_saved_watermarks
            .insert(id.to_string(), SavedSessionWatermark::for_session(&session));
        self.persistence
            .externalized_session_ids
            .insert(id.to_string());
        self.session_summaries.insert(
            id.to_string(),
            desktop_state::SessionSummary::from_session(&session),
        );
        self.session_history.insert(id.to_string(), session);
        self.touch_session_lru(id);
        self.evict_cold_sessions();
    }
    pub(crate) fn ensure_session_loaded(&mut self, id: &str) -> bool {
        if self.session.id == id || self.session_history.contains_key(id) {
            self.touch_session_lru(id);
            return true;
        }
        if !self.session_summaries.contains_key(id) {
            return false;
        }
        match desktop_state::Store::load_session_from_dir(&self.persistence.store_sessions_dir, id)
        {
            Ok(Some(session)) => {
                self.insert_loaded_session(id, session);
                true
            }
            Ok(None) => false,
            Err(err) => {
                tracing::warn!("Failed lazy-loading session {id}: {err}");
                false
            }
        }
    }
    pub(super) fn evict_cold_sessions(&mut self) {
        const MAX_LOADED_INACTIVE_SESSIONS: usize = 6;
        while self.session_history.len() > MAX_LOADED_INACTIVE_SESSIONS + 1 {
            let candidate = self
                .session_lru
                .iter()
                .find(|id| {
                    let id_str = id.as_str();
                    id_str != self.session.id
                        && !self.active_runs.contains_key(id_str)
                        && self.persistence.externalized_session_ids.contains(id_str)
                        && self.session_history.get(id_str).is_some_and(|s| {
                            self.persistence
                                .last_saved_session_sigs
                                .get(id_str)
                                .copied()
                                == Some(session_change_sig(s))
                        })
                })
                .cloned();
            let Some(evict_id) = candidate else {
                break;
            };
            if let Some(removed) = self.session_history.remove(&evict_id) {
                self.session_summaries.insert(
                    evict_id.clone(),
                    desktop_state::SessionSummary::from_session(&removed),
                );
            }
            self.session_lru.retain(|id| id != &evict_id);
        }
    }
    pub(crate) fn desktop_meta_snapshot(&self) -> desktop_state::SavedDesktopMeta {
        let mut session_summaries = self.session_summaries.clone();
        let blank_ids = self.ephemeral_blank_ids();
        for id in &blank_ids {
            session_summaries.remove(id);
        }
        let mut session_files: HashMap<String, String> =
            HashMap::with_capacity(session_summaries.len() + self.session_history.len() + 1);
        for id in session_summaries.keys() {
            session_files.insert(id.clone(), desktop_state::Store::session_filename(id));
        }
        for (id, session) in &self.session_history {
            if id == &self.session.id || blank_ids.contains(id) {
                continue;
            }
            session_summaries
                .entry(id.clone())
                .or_insert_with(|| desktop_state::SessionSummary::from_session(session));
            session_files
                .entry(id.clone())
                .or_insert_with(|| desktop_state::Store::session_filename(id));
        }
        if !blank_ids.contains(&self.session.id) {
            session_summaries
                .entry(self.session.id.clone())
                .or_insert_with(|| desktop_state::SessionSummary::from_session(&self.session));
            session_files.insert(
                self.session.id.clone(),
                desktop_state::Store::session_filename(&self.session.id),
            );
        }
        let active_id = if blank_ids.contains(&self.session.id) {
            String::new()
        } else {
            self.session.id.clone()
        };
        let mut task_states = self.task_states.clone();
        for state in task_states.values_mut() {
            state.queued_prompts.clear();
        }
        for (sid, queue) in &self.follow_up_queues {
            if !queue.is_empty() {
                task_states.entry(sid.clone()).or_default().queued_prompts = queue.clone();
            }
        }
        desktop_state::SavedDesktopMeta {
            state_schema_version: desktop_state::CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
            preferences: self.preferences.clone(),
            session_summaries,
            session_files,
            task_states,
            active_id,
            drafts: self.draft_state.drafts.clone(),
            draft_skills: self.draft_state.draft_skills.clone(),
            draft_files: self.draft_state.draft_files.clone(),
            draft_images: self.draft_state.draft_images.clone(),
            plan_mode_sessions: self.plan_mode_sessions.clone(),
            expanded_tools: self.transcript_ui.expanded_tools.clone(),
            automations: self.auto_state.automations.clone(),
            automation_inbox: self.auto_state.automation_inbox.clone(),
            automation_runs: self.auto_state.automation_runs.clone(),
            project_overrides: self.project_overrides.clone(),
            approval_rules: self.policy_hooks.approval_rules.clone(),
            project_approval_rules: self.policy_hooks.project_approval_rules.clone(),
            lifecycle_hooks: self.policy_hooks.lifecycle_hooks.clone(),
            disabled_skills: self.skill_prompt.disabled_skills.clone(),
            usage_ledger: self.aux_ui.usage_ledger.clone(),
            agentconfig_configurations: self.agentconfig.agentconfig_configurations.clone(),
        }
    }
    pub(crate) fn collect_dirty_session_ops(
        &mut self,
    ) -> (
        HashMap<String, desktop_state::SessionSaveOp>,
        HashSet<String>,
    ) {
        const MAX_JOURNAL_ENTRIES_BEFORE_COMPACT: usize = 64;
        self.capture_task_state();
        let mut dirty_ops = HashMap::new();
        let blank_ids = self.ephemeral_blank_ids();
        for id in &blank_ids {
            self.session_summaries.remove(id);
        }
        let classify = |id: &str,
                        session: &Session,
                        sigs: &mut HashMap<String, u64>,
                        watermarks: &mut HashMap<String, SavedSessionWatermark>,
                        externalized: &mut HashSet<String>|
         -> Option<desktop_state::SessionSaveOp> {
            let sig = session_change_sig(session);
            let is_external = externalized.contains(id);
            if sigs.get(id).copied() == Some(sig) && is_external {
                return None;
            }
            let header_sig = session_header_sig(session);
            let msg_count = session.messages.len();
            let op = match watermarks.get(id) {
                Some(prev)
                    if is_external
                        && prev.header_sig == header_sig
                        && prev.msg_count > 0
                        && msg_count >= prev.msg_count
                        && prev.journal_entries < MAX_JOURNAL_ENTRIES_BEFORE_COMPACT
                        && session_prefix_sig(&session.messages[..prev.msg_count - 1])
                            == prev.prefix_sig
                        && (msg_count > prev.msg_count
                            || single_msg_sig(
                                prev.msg_count - 1,
                                &session.messages[prev.msg_count - 1],
                            ) != prev.last_msg_sig) =>
                {
                    let start = prev.msg_count - 1;
                    let tail_messages = (start..msg_count)
                        .map(|idx| (idx, session.messages[idx].clone()))
                        .collect();
                    let next_wm = SavedSessionWatermark::for_session_with_journal(
                        session,
                        prev.journal_entries + 1,
                    );
                    watermarks.insert(id.to_string(), next_wm);
                    desktop_state::SessionSaveOp::TailDelta {
                        title: session.title.clone(),
                        updated_at: session.updated_at,
                        tail_messages,
                    }
                }
                _ => {
                    watermarks.insert(
                        id.to_string(),
                        SavedSessionWatermark::for_session_with_journal(session, 0),
                    );
                    desktop_state::SessionSaveOp::Full(session.clone())
                }
            };
            sigs.insert(id.to_string(), sig);
            externalized.insert(id.to_string());
            Some(op)
        };
        let active_id = self.session.id.clone();
        if !blank_ids.contains(&active_id) {
            if let Some(op) = classify(
                &active_id,
                &self.session,
                &mut self.persistence.last_saved_session_sigs,
                &mut self.persistence.last_saved_watermarks,
                &mut self.persistence.externalized_session_ids,
            ) {
                self.session_summaries.insert(
                    active_id.clone(),
                    desktop_state::SessionSummary::from_session(&self.session),
                );
                dirty_ops.insert(active_id.clone(), op);
            } else if !self.session_summaries.contains_key(&active_id) {
                self.session_summaries.insert(
                    active_id.clone(),
                    desktop_state::SessionSummary::from_session(&self.session),
                );
            }
        }
        for (id, session) in &self.session_history {
            if id == &active_id || blank_ids.contains(id) {
                continue;
            }
            if let Some(op) = classify(
                id,
                session,
                &mut self.persistence.last_saved_session_sigs,
                &mut self.persistence.last_saved_watermarks,
                &mut self.persistence.externalized_session_ids,
            ) {
                self.session_summaries.insert(
                    id.clone(),
                    desktop_state::SessionSummary::from_session(session),
                );
                dirty_ops.insert(id.clone(), op);
            } else if !self.session_summaries.contains_key(id) {
                self.session_summaries.insert(
                    id.clone(),
                    desktop_state::SessionSummary::from_session(session),
                );
            }
        }
        let removed_sessions = std::mem::take(&mut self.persistence.removed_session_ids);
        for id in &removed_sessions {
            if !self.session_history.contains_key(id) && id != &active_id {
                self.persistence.last_saved_session_sigs.remove(id);
                self.persistence.last_saved_watermarks.remove(id);
                self.persistence.externalized_session_ids.remove(id);
            }
        }
        (dirty_ops, removed_sessions)
    }
    pub(crate) fn build_save_delta_ops(
        &mut self,
    ) -> (
        desktop_state::SavedDesktopMeta,
        HashMap<String, desktop_state::SessionSaveOp>,
        HashSet<String>,
    ) {
        self.snapshot_active_workspace_workbench_layout();
        let (dirty_ops, removed_sessions) = self.collect_dirty_session_ops();
        let meta = self.desktop_meta_snapshot();
        (meta, dirty_ops, removed_sessions)
    }

    #[allow(dead_code)]
    pub(crate) fn desktop_snapshot(&self) -> SavedDesktop {
        let preferences = self.preferences_with_workbench_layout();
        let mut sessions = self.session_history.clone();
        sessions.insert(self.session.id.clone(), self.session.clone());
        let mut task_states = self.task_states.clone();
        for state in task_states.values_mut() {
            state.queued_prompts.clear();
        }
        for (sid, queue) in &self.follow_up_queues {
            if !queue.is_empty() {
                task_states.entry(sid.clone()).or_default().queued_prompts = queue.clone();
            }
        }
        SavedDesktop {
            state_schema_version: desktop_state::CURRENT_DESKTOP_STATE_SCHEMA_VERSION,
            sessions,
            task_states,
            active_id: self.session.id.clone(),
            drafts: self.draft_state.drafts.clone(),
            draft_skills: self.draft_state.draft_skills.clone(),
            draft_files: self.draft_state.draft_files.clone(),
            draft_images: self.draft_state.draft_images.clone(),
            plan_mode_sessions: self.plan_mode_sessions.clone(),
            expanded_tools: self.transcript_ui.expanded_tools.clone(),
            preferences,
            automations: self.auto_state.automations.clone(),
            automation_inbox: self.auto_state.automation_inbox.clone(),
            automation_runs: self.auto_state.automation_runs.clone(),
            project_overrides: self.project_overrides.clone(),
            approval_rules: self.policy_hooks.approval_rules.clone(),
            project_approval_rules: self.policy_hooks.project_approval_rules.clone(),
            lifecycle_hooks: self.policy_hooks.lifecycle_hooks.clone(),
            disabled_skills: self.skill_prompt.disabled_skills.clone(),
            usage_ledger: self.aux_ui.usage_ledger.clone(),
            agentconfig_configurations: self.agentconfig.agentconfig_configurations.clone(),
        }
    }
    pub fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.any_session_executing() {
            self.schedule_save_throttled(Duration::from_millis(900), cx);
        }
        self.persistence.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.persistence.save_task = None;
                let prev_err = this.persistence.storage_error.clone();
                this.persist_active_session();
                if this.persistence.storage_error != prev_err {
                    cx.notify();
                }
            });
        }));
    }

    pub fn schedule_save_throttled(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if self.persistence.delta_save_task.is_some() {
            return;
        }
        self.persistence.delta_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                this.persistence.delta_save_task = None;
                let prev_err = this.persistence.storage_error.clone();
                if this.any_session_executing() {
                    this.persist_session_deltas_only();
                    cnx_app::crash_sentinel::update_active_context_in_root(
                        &desktop_state::state_root(),
                        Some(&this.workspace_dir),
                        Some(&this.session.id),
                        Some(&this.session.title),
                        true,
                        desktop_state::now(),
                    );
                } else {
                    this.persist_active_session();
                }
                if this.persistence.storage_error != prev_err {
                    cx.notify();
                }
            });
        }));
    }
    pub(crate) fn clear_session_ephemeral_ui_caches(&self) {
        self.caches.user_msg_height_cache.borrow_mut().clear();
        self.caches.assistant_segment_cache.borrow_mut().clear();
        self.scroll_ui.tool_output_scroll.borrow_mut().clear();
        self.scroll_ui.reasoning_scroll_follow.borrow_mut().clear();
        self.scroll_ui.workflow_scroll.borrow_mut().clear();
        self.scroll_ui.workflow_card_focus.borrow_mut().clear();
        self.scroll_ui.message_action_focus.borrow_mut().clear();
        self.scroll_ui.reasoning_summary_rolls.borrow_mut().clear();
        *self.caches.transcript_window_cache.borrow_mut() = None;
        *self.caches.context_xray_cache.borrow_mut() = None;
    }

    pub(super) fn save_active_session_draft(&mut self, cx: &Context<Self>) {
        let value = self.input_state.read(cx).value().to_string();
        if value.trim().is_empty() {
            self.draft_state.drafts.remove(&self.session.id);
        } else {
            self.draft_state
                .drafts
                .insert(self.session.id.clone(), value);
            if self.draft_state.drafts.len() > 100 {
                let active_ids: HashSet<&str> =
                    self.conversations.iter().map(|c| c.id.as_str()).collect();
                self.draft_state
                    .drafts
                    .retain(|k, v| !v.trim().is_empty() && active_ids.contains(k.as_str()));
            }
        }
    }

    pub fn new_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_active_session_draft(cx);
        self.sync_current_thread_note_from_input(cx);
        let pruned = self.prune_inactive_blank_skeletons();
        if self.session.is_ephemeral_blank_skeleton()
            && !self.session_has_unsent_draft_payload(&self.session.id)
            && !self.is_session_executing(&self.session.id)
        {
            self.settings_ui.show_settings = false;
            self.sidebar.selected_nav = "chat";
            self.input_state
                .update(cx, |input, cx| input.focus(window, cx));
            if pruned {
                self.persist_active_session();
                cx.emit(projects::ProjectEvent::RefreshTree);
            }
            cx.notify();
            return;
        }
        self.project_nav.project_navigation_generation = self
            .project_nav
            .project_navigation_generation
            .wrapping_add(1);
        self.persistence.session_switch_generation =
            self.persistence.session_switch_generation.wrapping_add(1);
        self.capture_task_state();
        self.remember_scroll();
        push_nav_history(&mut self.overlay_ui.nav_back_stack, &self.session.id);
        self.overlay_ui.nav_forward_stack.clear();
        self.workflow_pane = None;
        // Keep an unsent composer draft when the user clicks "New thread" while still on a
        // blank conversation (for example after hopping to another page and back).
        let carried_draft = if self.session.messages.is_empty() {
            let value = self.input_state.read(cx).value().to_string();
            (!value.trim().is_empty()).then_some(value)
        } else {
            None
        };
        let carry_from = if self.session.messages.is_empty() {
            Some(self.session.id.clone())
        } else {
            None
        };
        let mut fresh = Session::new(desktop_state::new_id(), self.t().new_conversation);
        fresh.set_engine(self.preferences.engine);
        let prev = std::mem::replace(&mut self.session, fresh);
        if prev.is_ephemeral_blank_skeleton()
            && !self.session_has_unsent_draft_payload(&prev.id)
            && !self.is_session_executing(&prev.id)
        {
            self.discard_session_from_sidebar(&prev.id);
        } else {
            self.session_summaries.insert(
                prev.id.clone(),
                desktop_state::SessionSummary::from_session(&prev),
            );
            self.session_history.insert(prev.id.clone(), prev);
        }
        self.session_summaries.insert(
            self.session.id.clone(),
            desktop_state::SessionSummary::from_session(&self.session),
        );
        self.touch_session_lru(&self.session.id.clone());
        self.evict_cold_sessions();
        self.unread_completed_sessions.remove(&self.session.id);
        self.session_always_approved_tools.remove(&self.session.id);
        self.scroll_ui.transcript_list = self.new_transcript_list(cx);
        self.scroll_ui.scroll_pinned = true;
        self.scroll_ui.transcript_visible_limit = workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
        self.scroll_ui.transcript_window_anchor = None;
        self.clear_session_ephemeral_ui_caches();
        for entry in &mut self.conversations {
            entry.is_active = false;
        }
        self.conversations.insert(
            0,
            ConversationItem {
                id: self.session.id.clone(),
                title: self.session.title.clone(),
                is_active: true,
            },
        );
        self.restore_task_state();
        if let Some(old_id) = carry_from {
            let new_id = self.session.id.clone();
            if let Some(v) = self.draft_state.draft_skills.remove(&old_id) {
                self.draft_state.draft_skills.insert(new_id.clone(), v);
            }
            if let Some(v) = self.draft_state.draft_files.remove(&old_id) {
                self.draft_state.draft_files.insert(new_id.clone(), v);
            }
            if let Some(v) = self.draft_state.draft_images.remove(&old_id) {
                self.draft_state.draft_images.insert(new_id.clone(), v);
            }
            if let Some(v) = self.draft_state.draft_pasted_snippets.remove(&old_id) {
                self.draft_state
                    .draft_pasted_snippets
                    .insert(new_id.clone(), v);
            }
        }
        if let Some(draft) = carried_draft {
            self.draft_state
                .drafts
                .insert(self.session.id.clone(), draft.clone());
            self.input_state.update(cx, |input, cx| {
                input.set_value(draft, window, cx);
                input.focus(window, cx);
            });
        } else {
            self.input_state.update(cx, |input, cx| {
                input.clean(window, cx);
                input.focus(window, cx);
            });
        }
        self.aux_ui
            .thread_notes_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.draft_state.expanded_pasted_snippet_id = None;
        self.project_nav.draft_execution_target = crate::ui_state::DraftExecutionTarget::Local;
        self.transcript_ui.thread_view_filter = ThreadViewFilter::All;
        self.settings_ui.show_settings = false;
        self.sidebar.selected_nav = "chat";
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }

    pub(super) fn switch_to_session(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.session.id == id {
            return true;
        }
        if !self.ensure_session_loaded(id) {
            return false;
        }
        if !self.session_history.contains_key(id) {
            return false;
        }
        self.save_active_session_draft(cx);
        self.sync_current_thread_note_from_input(cx);
        self.project_nav.project_navigation_generation = self
            .project_nav
            .project_navigation_generation
            .wrapping_add(1);
        self.persistence.session_switch_generation =
            self.persistence.session_switch_generation.wrapping_add(1);
        self.capture_task_state();
        self.remember_scroll();
        if !swap_active_session(
            &mut self.session,
            &mut self.session_history,
            &mut self.session_summaries,
            id,
        ) {
            return false;
        }
        if self.prune_inactive_blank_skeletons() {
            cx.emit(projects::ProjectEvent::RefreshTree);
        }
        if !self.session.engine.is_compiled() {
            self.session.set_engine(cnx_runtime::EngineKind::default());
        }
        // Navigating to an old thread must not silently rewrite global defaults
        // (engine/policy). Global defaults change only through explicit settings.
        self.workflow_pane = None;
        self.touch_session_lru(id);
        self.evict_cold_sessions();
        self.unread_completed_sessions.remove(id);
        (self.scroll_ui.transcript_list, self.scroll_ui.scroll_pinned) = self
            .scroll_ui
            .scroll_memory
            .remove(id)
            .unwrap_or_else(|| (self.new_transcript_list(cx), true));
        self.scroll_ui.transcript_visible_limit = workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
        self.scroll_ui.transcript_window_anchor = None;
        self.clear_session_ephemeral_ui_caches();
        for entry in &mut self.conversations {
            entry.is_active = entry.id == id;
        }
        let draft = self.draft_state.drafts.get(id).cloned().unwrap_or_default();
        self.input_state.update(cx, |input, cx| {
            input.set_value(draft, window, cx);
            input.focus(window, cx);
        });
        let next_note = self
            .preferences
            .thread_notes
            .get(id)
            .cloned()
            .unwrap_or_default();
        self.aux_ui.thread_notes_input.update(cx, |inp, cx| {
            inp.set_value(next_note, window, cx);
        });
        self.draft_state.expanded_pasted_snippet_id = None;
        self.transcript_ui.thread_view_filter = ThreadViewFilter::All;
        self.settings_ui.show_settings = false;
        self.sidebar.selected_nav = "chat";
        self.restore_task_state();
        self.persist_active_session();
        cx.notify();
        true
    }

    pub fn activate_conversation(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.id == id {
            self.return_to_active_chat(window, cx);
            return;
        }
        if !self.session_summaries.contains_key(id) && !self.session_history.contains_key(id) {
            return;
        }
        if self.session_history.contains_key(id) {
            let previous = self.session.id.clone();
            if self.switch_to_session(id, window, cx) {
                push_nav_history(&mut self.overlay_ui.nav_back_stack, &previous);
                self.overlay_ui.nav_forward_stack.clear();
            }
            return;
        }
        self.persistence.session_switch_generation =
            self.persistence.session_switch_generation.wrapping_add(1);
        let gen = self.persistence.session_switch_generation;
        let target_id = id.to_string();
        let sessions_dir = self.persistence.store_sessions_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            let target_for_bg = target_id.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    desktop_state::Store::load_session_from_dir(&sessions_dir, &target_for_bg)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.persistence.session_switch_generation != gen || this.session.id == target_id
                {
                    return;
                }
                match loaded {
                    Ok(Some(session)) => {
                        this.insert_loaded_session(&target_id, session);
                        let previous = this.session.id.clone();
                        if this.switch_to_session(&target_id, window, cx) {
                            push_nav_history(&mut this.overlay_ui.nav_back_stack, &previous);
                            this.overlay_ui.nav_forward_stack.clear();
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        tracing::warn!("Failed lazy-loading session {target_id}: {err}");
                    }
                }
            });
        })
        .detach();
    }

    pub fn navigate_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(target_id) = self.overlay_ui.nav_back_stack.pop() {
            if target_id == self.session.id
                || (!self.session_summaries.contains_key(&target_id)
                    && !self.session_history.contains_key(&target_id))
            {
                continue;
            }
            let current = self.session.id.clone();
            if self.switch_to_session(&target_id, window, cx) {
                push_nav_history(&mut self.overlay_ui.nav_forward_stack, &current);
            }
            break;
        }
    }

    pub fn navigate_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(target_id) = self.overlay_ui.nav_forward_stack.pop() {
            if target_id == self.session.id
                || (!self.session_summaries.contains_key(&target_id)
                    && !self.session_history.contains_key(&target_id))
            {
                continue;
            }
            let current = self.session.id.clone();
            if self.switch_to_session(&target_id, window, cx) {
                push_nav_history(&mut self.overlay_ui.nav_back_stack, &current);
            }
            break;
        }
    }

    pub fn fork_active_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active_id = self.session.id.clone();
        self.fork_conversation(&active_id, window, cx);
    }

    pub fn fork_conversation(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_session_executing(id) {
            return;
        }
        self.persist_active_session();
        if !self.ensure_session_loaded(id) {
            return;
        }
        let Some(source) = (if self.session.id == id {
            Some(self.session.clone())
        } else {
            self.session_history.get(id).cloned()
        }) else {
            return;
        };
        let new_id = desktop_state::new_id();
        let forked = self.prepare_forked_session(&source, &new_id, cx);
        if let Some(source_state) = self.task_states.get(id).cloned() {
            let mut cloned_state = source_state;
            cloned_state.error = None;
            cloned_state.queue_paused = false;
            self.task_states.insert(new_id.clone(), cloned_state);
        }
        self.session_summaries.insert(
            new_id.clone(),
            desktop_state::SessionSummary::from_session(&forked),
        );
        self.session_history.insert(new_id.clone(), forked.clone());
        self.conversations.insert(
            0,
            ConversationItem {
                id: new_id.clone(),
                title: forked.title.clone(),
                is_active: false,
            },
        );
        let previous = self.session.id.clone();
        if self.switch_to_session(&new_id, window, cx) {
            push_nav_history(&mut self.overlay_ui.nav_back_stack, &previous);
            self.overlay_ui.nav_forward_stack.clear();
            self.status_message = if self.language == Language::Chinese {
                format!("已创建分支会话：{}", forked.title)
            } else {
                format!("Forked conversation: {}", forked.title)
            };
            cx.emit(projects::ProjectEvent::RefreshTree);
            cx.notify();
        }
    }

    pub(crate) fn duplicate_active_session_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sid = self.session.id.clone();
        self.fork_conversation(&sid, window, cx);
    }

    pub(crate) fn import_session_json_from_path_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw_path = self
            .aux_ui
            .session_import_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if raw_path.is_empty() {
            self.aux_ui.session_import_notice = self
                .tr(
                    "请输入导出会话的 JSON 文件路径。",
                    "Enter path to an exported session JSON file.",
                )
                .into();
            cx.notify();
            return;
        }
        let path = PathBuf::from(&raw_path);
        let worker = cx.background_executor().spawn(async move {
            let raw = crate::execution::read_file_utf8_bounded(&path, 32 * 1024 * 1024)
                .map_err(|err| format!("Read failed: {err}"))?;
            github::import_session_from_json(&raw)
                .map_err(|err| format!("Invalid session JSON: {err:#}"))
        });
        cx.spawn_in(window, async move |this, cx| {
            let res = worker.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let mut imported = match res {
                    Ok(s) => s,
                    Err(msg) => {
                        this.aux_ui.session_import_notice = msg;
                        cx.notify();
                        return;
                    }
                };
                this.persist_active_session();
                while this.session.id == imported.id
                    || this.session_history.contains_key(&imported.id)
                {
                    imported.id = desktop_state::new_id();
                }
                let new_id = imported.id.clone();
                let title = imported.title.clone();
                this.session_summaries.insert(
                    new_id.clone(),
                    desktop_state::SessionSummary::from_session(&imported),
                );
                this.session_history.insert(new_id.clone(), imported);
                this.conversations.insert(
                    0,
                    ConversationItem {
                        id: new_id.clone(),
                        title: title.clone(),
                        is_active: false,
                    },
                );
                this.aux_ui
                    .session_import_path_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                let previous = this.session.id.clone();
                if this.switch_to_session(&new_id, window, cx) {
                    push_nav_history(&mut this.overlay_ui.nav_back_stack, &previous);
                    this.overlay_ui.nav_forward_stack.clear();
                    cx.emit(projects::ProjectEvent::RefreshTree);
                }
                this.aux_ui.session_import_notice = if this.language == Language::Chinese {
                    format!("已导入会话：{title}")
                } else {
                    format!("Imported session: {title}")
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn delete_conversation(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_session_executing(id) || self.block_delete_if_fork_parent(id, cx) {
            return;
        }
        let removed_hist = self.session_history.remove(id);
        self.session_summaries.remove(id);
        self.session_lru.retain(|entry| entry != id);
        self.persistence.removed_session_ids.insert(id.to_string());
        self.task_states.remove(id);
        self.follow_up_queues.remove(id);
        self.persistence.last_saved_session_sigs.remove(id);
        self.persistence.last_saved_watermarks.remove(id);
        self.persistence.externalized_session_ids.remove(id);
        self.aux_ui.session_linked_issues.remove(id);
        self.draft_state.drafts.remove(id);
        self.preferences.thread_notes.remove(id);
        self.draft_state.draft_skills.remove(id);
        self.draft_state.draft_files.remove(id);
        self.draft_state.draft_images.remove(id);
        self.draft_state.draft_pasted_snippets.remove(id);
        self.plan_mode_sessions.remove(id);
        self.unread_completed_sessions.remove(id);
        self.session_always_approved_tools.remove(id);
        self.scroll_ui.scroll_memory.remove(id);
        let key_prefix = format!("{id}:");
        self.transcript_ui
            .expanded_tools
            .retain(|k| !k.starts_with(&key_prefix));
        self.transcript_ui
            .expanded_compaction_ids
            .retain(|k| !k.starts_with(&key_prefix));
        self.scroll_ui
            .workflow_scroll
            .borrow_mut()
            .retain(|k, _| !k.starts_with(&key_prefix) && k != id);
        self.scroll_ui
            .workflow_card_focus
            .borrow_mut()
            .retain(|k, _| !k.starts_with(&key_prefix) && k != id);
        let mut msg_ids: Vec<String> = removed_hist
            .as_ref()
            .map(|s| s.messages.iter().map(|m| m.id.clone()).collect())
            .unwrap_or_default();
        if self.session.id == id {
            for m in &self.session.messages {
                msg_ids.push(m.id.clone());
            }
        }
        if !msg_ids.is_empty() {
            let feedback = &mut self.transcript_ui.message_feedback;
            let mut action_focus = self.scroll_ui.message_action_focus.borrow_mut();
            let mut rolls = self.scroll_ui.reasoning_summary_rolls.borrow_mut();
            let mut tool_scroll = self.scroll_ui.tool_output_scroll.borrow_mut();
            let mut reason_follow = self.scroll_ui.reasoning_scroll_follow.borrow_mut();
            let mut img_cache = self.caches.tool_image_cache.borrow_mut();
            let mut seg_cache = self.caches.assistant_segment_cache.borrow_mut();
            for mid in &msg_ids {
                feedback.remove(mid);
                action_focus.remove(mid);
                rolls.remove(mid);
                tool_scroll.remove(mid);
                reason_follow.remove(mid);
                seg_cache.remove(mid);
                let img_prefix = format!("{mid}:");
                img_cache.retain(|k, _| k != mid && !k.starts_with(&img_prefix));
            }
        }
        self.conversations.retain(|entry| entry.id != id);
        self.overlay_ui.nav_back_stack.retain(|entry| entry != id);
        self.overlay_ui
            .nav_forward_stack
            .retain(|entry| entry != id);

        if self.session.id == id {
            if let Some(next_id) = self.conversations.first().map(|entry| entry.id.clone()) {
                let _ = self.switch_to_session(&next_id, window, cx);
            } else {
                self.workflow_pane = None;
                self.session = Session::new(desktop_state::new_id(), self.t().new_conversation);
                self.session.set_engine(self.preferences.engine);
                self.session_history
                    .insert(self.session.id.clone(), self.session.clone());
                self.session_summaries.insert(
                    self.session.id.clone(),
                    desktop_state::SessionSummary::from_session(&self.session),
                );
                self.touch_session_lru(&self.session.id.clone());
                self.conversations.push(ConversationItem {
                    id: self.session.id.clone(),
                    title: self.session.title.clone(),
                    is_active: true,
                });
                self.scroll_ui.transcript_list = self.new_transcript_list(cx);
                self.scroll_ui.scroll_pinned = true;
                self.scroll_ui.transcript_visible_limit =
                    workbench::DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
                self.scroll_ui.transcript_window_anchor = None;
                self.clear_session_ephemeral_ui_caches();
                self.restore_task_state();
                self.input_state.update(cx, |input, cx| {
                    input.clean(window, cx);
                    input.focus(window, cx);
                });
                self.aux_ui.thread_notes_input.update(cx, |inp, cx| {
                    inp.set_value("", window, cx);
                });
            }
        }
        self.persist_active_session();
        cx.emit(projects::ProjectEvent::RefreshTree);
        cx.notify();
    }
}

pub(crate) fn mark_all_inbox_items_read(items: &mut [desktop_state::AutomationInboxItem]) -> usize {
    let mut changed = 0usize;
    for item in items.iter_mut() {
        if !item.archived && item.unread {
            item.unread = false;
            changed += 1;
        }
    }
    changed
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SavedSessionWatermark {
    pub(crate) header_sig: u64,
    pub(crate) msg_count: usize,
    pub(crate) prefix_sig: u64,
    pub(crate) last_msg_sig: u64,
    pub(crate) journal_entries: usize,
}

impl SavedSessionWatermark {
    pub(crate) fn for_session(s: &Session) -> Self {
        Self::for_session_with_journal(s, 0)
    }

    pub(crate) fn for_session_with_journal(s: &Session, journal_entries: usize) -> Self {
        let count = s.messages.len();
        let prefix_sig = if count > 1 {
            session_prefix_sig(&s.messages[..count - 1])
        } else {
            0
        };
        let last_msg_sig = s
            .messages
            .last()
            .map(|m| single_msg_sig(count - 1, m))
            .unwrap_or(0);
        Self {
            header_sig: session_header_sig(s),
            msg_count: count,
            prefix_sig,
            last_msg_sig,
            journal_entries,
        }
    }
}

fn single_msg_sig(idx: usize, m: &Message) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    idx.hash(&mut h);
    m.id.hash(&mut h);
    std::mem::discriminant(&m.role).hash(&mut h);
    m.semantic_kind.hash(&mut h);
    m.content.len().hash(&mut h);
    m.reasoning.as_ref().map(|r| r.len()).hash(&mut h);
    m.tool_calls.as_ref().map(|c| c.len()).hash(&mut h);
    m.tool_result
        .as_ref()
        .map(|r| (&r.tool_call_id, r.output.len(), r.is_error))
        .hash(&mut h);
    m.timestamp.hash(&mut h);
    h.finish()
}

fn session_prefix_sig(messages: &[Message]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    messages.len().hash(&mut h);
    for (idx, m) in messages.iter().enumerate() {
        single_msg_sig(idx, m).hash(&mut h);
    }
    h.finish()
}

fn session_header_sig(s: &Session) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.id.hash(&mut h);
    s.created_at.hash(&mut h);
    std::mem::discriminant(&s.engine).hash(&mut h);
    std::mem::discriminant(&s.source).hash(&mut h);
    (s.initiator, &s.initiator_label).hash(&mut h);
    s.codex_thread_id.hash(&mut h);
    s.parent_session_id.hash(&mut h);
    s.schema_version.hash(&mut h);
    s.raw_events.len().hash(&mut h);
    s.branch_points.len().hash(&mut h);
    if let Some(bp) = s.branch_points.last() {
        bp.anchor_index.hash(&mut h);
        bp.branches.len().hash(&mut h);
        bp.active_branch.hash(&mut h);
    }
    s.worktree_path.hash(&mut h);
    s.worktree_branch.hash(&mut h);
    s.base_branch.hash(&mut h);
    s.pinned.hash(&mut h);
    s.archived.hash(&mut h);
    s.remote_sandbox_id.hash(&mut h);
    s.remote_sandbox_endpoint.hash(&mut h);
    s.cwd.hash(&mut h);
    s.git_branch.hash(&mut h);
    s.model.hash(&mut h);
    s.model_provider.hash(&mut h);
    s.codex_project_id.hash(&mut h);
    h.finish()
}
#[cfg(test)]
pub(crate) use composer_workspace::archive_read_inbox_items_vec;
pub(crate) use composer_workspace::{
    push_nav_history, should_collapse_pasted_text, swap_active_session, thread_find_matching_ids,
};

#[cfg(test)]
mod tests {
    use super::{push_nav_history, swap_active_session};

    #[test]
    fn nav_history_deduplicates_consecutive_ids_and_caps_at_fifty() {
        let mut stack = Vec::new();
        push_nav_history(&mut stack, "s1");
        push_nav_history(&mut stack, "s1");
        assert_eq!(stack, vec!["s1"]);

        for i in 2..=60 {
            push_nav_history(&mut stack, &format!("s{i}"));
        }
        assert_eq!(stack.len(), 50);
        assert_eq!(stack.first().map(String::as_str), Some("s11"));
        assert_eq!(stack.last().map(String::as_str), Some("s60"));
    }

    #[test]
    fn batch_inbox_operations_mark_read_and_archive_only_eligible_items() {
        let mut items = vec![
            crate::desktop_state::AutomationInboxItem {
                id: "1".into(),
                automation_id: "a1".into(),
                automation_name: "Check".into(),
                session_id: "s1".into(),
                status: "completed".into(),
                summary: "ok".into(),
                created_at: 1,
                unread: true,
                archived: false,
                worktree_branch: None,
                worktree_path: None,
                base_branch: None,
            },
            crate::desktop_state::AutomationInboxItem {
                id: "2".into(),
                automation_id: "a2".into(),
                automation_name: "Lint".into(),
                session_id: "s2".into(),
                status: "completed".into(),
                summary: "clean".into(),
                created_at: 2,
                unread: false,
                archived: false,
                worktree_branch: None,
                worktree_path: None,
                base_branch: None,
            },
        ];
        assert_eq!(super::archive_read_inbox_items_vec(&mut items), 1);
        assert!(items[1].archived);
        assert!(!items[0].archived);
        assert_eq!(super::mark_all_inbox_items_read(&mut items), 1);
        assert!(!items[0].unread);
    }

    #[test]
    fn thread_find_matching_ids_searches_content_reasoning_and_tools() {
        let mut m1 = cnx_runtime::Message::user("Check Cargo.toml dependencies");
        m1.id = "m1".into();
        let mut m2 = cnx_runtime::Message::assistant("Done");
        m2.id = "m2".into();
        m2.reasoning = Some("Inspecting workspace".into());
        m2.tool_result = Some(cnx_runtime::ToolResult {
            tool_call_id: "c1".into(),
            name: "grep".into(),
            output: "Found cargo lock".into(),
            is_error: false,
            images: Vec::new(),
        });
        let messages = vec![m1, m2];
        assert_eq!(
            super::thread_find_matching_ids(&messages, "cargo"),
            vec!["m1".to_string(), "m2".to_string()]
        );
        assert_eq!(
            super::thread_find_matching_ids(&messages, "workspace"),
            vec!["m2".to_string()]
        );
        assert!(super::thread_find_matching_ids(&messages, "   ").is_empty());
    }

    #[test]
    fn zero_copy_swap_active_session_preserves_both_sessions() {
        let mut active = cnx_runtime::Session::new("s1", "First");
        active.messages.push(cnx_runtime::Message::user("hello s1"));
        let mut target = cnx_runtime::Session::new("s2", "Second");
        target.messages.push(cnx_runtime::Message::user("hello s2"));
        let mut history = std::collections::HashMap::new();
        history.insert(target.id.clone(), target);
        let mut summaries = std::collections::HashMap::new();

        assert!(swap_active_session(
            &mut active,
            &mut history,
            &mut summaries,
            "s2"
        ));
        assert_eq!(active.id, "s2");
        assert_eq!(active.messages.len(), 1);
        assert_eq!(active.messages[0].content, "hello s2");
        assert!(!history.contains_key("s2"));
        assert_eq!(history.get("s1").map(|s| s.messages.len()), Some(1));
        assert_eq!(summaries.get("s1").map(|sum| sum.message_count), Some(1));
    }

    #[test]
    fn pasted_snippets_collapse_threshold_and_block_formatting_work() {
        assert!(!super::should_collapse_pasted_text("short text\nline 2"));
        assert!(!super::should_collapse_pasted_text(&"a".repeat(4_999)));
        let long_lines = "x\n".repeat(125);
        assert!(super::should_collapse_pasted_text(&long_lines));
        assert!(super::should_collapse_pasted_text(&"a".repeat(5_001)));
        let formatted = super::format_pasted_snippets_block(&[
            crate::PastedSnippetChip {
                id: "p1".into(),
                title: "Pasted text.txt".into(),
                line_count: 3,
                byte_len: 18,
                content: "a\nb\nc".into(),
            },
            crate::PastedSnippetChip {
                id: "file-2".into(),
                title: "notes.log".into(),
                line_count: 2,
                byte_len: 10,
                content: "x\ny".into(),
            },
        ]);
        assert!(formatted.contains("[Pasted text: Pasted text.txt · 3 lines · 18 bytes]"));
        assert!(formatted.contains("[Attached file: notes.log · 2 lines · 10 bytes]"));
        assert!(formatted.contains("```\na\nb\nc\n```"));
    }
}
